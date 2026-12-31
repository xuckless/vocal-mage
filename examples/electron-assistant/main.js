import { app, BrowserWindow, ipcMain, session } from "electron";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { fetchModel, loadModel } from "vocal-mage";

// Everything the library is told. It has no defaults and reads no environment variables.
const CACHE_DIR = join(app.getPath("userData"), "models");
const PROXY = null; // "http://host:port", or null to connect directly.
const THREADS = 4; // Per model.
const LANGUAGE = "en";
const LISTEN_MODEL = "tinyasr-en-es-it-pt";
const SPEAK_MODEL = "pocket-tts-english";
const VOICE = "alba";
const SEED = 0; // The same seed, text and voice give the same speech.
const CONTEXT = []; // Names and terms to favour; LISTEN_MODEL takes none.

let window;
let listener; // Loaded models, kept until the app quits.
let speaker;
let listening; // The session being fed by the microphone.
let speaking; // The session producing the current reply.
const sessions = new Set(); // Every session not closed yet.

const send = (message) => window?.webContents.send("assistant", message);
const fail = (error) => send({ type: "error", message: error.message });
const warn = ({ code, message }) => send({ type: "warning", message: code ? `${code}: ${message}` : message });
const text = (words) => words.map((word) => (word.join ? word.text : ` ${word.text}`)).join("");

// fetchModel's warnings, and anything collected without close(), arrive as process warnings.
process.on("warning", (warning) => {
  if (warning.name === "VocalMageWarning") warn(warning);
});

// Stand-in for your assistant: call your own logic or language model here.
const answer = (heard) => `You said: ${heard}`;

function open(created) {
  sessions.add(created);
  return created;
}

function close(ended) {
  sessions.delete(ended);
  ended.close();
}

async function load(id) {
  const onProgress = ({ bytesDone, bytesTotal }) => send({ type: "progress", id, bytesDone, bytesTotal });
  const dir = await fetchModel({ id, cacheDir: CACHE_DIR, proxy: PROXY, onProgress });
  send({ type: "loading", id });
  return loadModel({ id, dir, threads: THREADS });
}

function interrupt() {
  speaking?.cancel();
  speaking = undefined;
  send({ type: "silence" });
}

async function speak(reply) {
  interrupt();
  const current = open(speaker.speak({ language: LANGUAGE, voice: VOICE, seed: SEED }));
  speaking = current;
  send({ type: "reply", text: reply });
  try {
    current.push(reply);
    current.finish();
    for await (const event of current) {
      if (event.type === "audio") send(event);
      if (event.type === "warning") warn(event);
    }
  } finally {
    if (speaking === current) speaking = undefined;
    close(current);
  }
}

async function converse(current) {
  let heard = "";
  try {
    for await (const event of current) {
      switch (event.type) {
        case "speechStart":
          interrupt();
          break;
        case "partial":
          send({ type: "partial", text: text(event.words) });
          break;
        case "commit":
          heard += text(event.words);
          send({ type: "commit", text: text(event.words) });
          break;
        case "endOfTurn":
          if (heard) speak(answer(heard.trim())).catch(fail);
          heard = "";
          break;
        case "warning":
          warn(event);
          break;
      }
    }
  } finally {
    if (listening === current) listening = undefined;
    close(current);
  }
}

// Cancelled sessions are closed by the loop reading them.
function stop() {
  listening?.cancel();
  listening = undefined;
  interrupt();
}

ipcMain.handle("start", async (_event, sampleRate) => {
  // A failed download or load leaves the model unset, so the next start tries again.
  listener ??= await load(LISTEN_MODEL);
  speaker ??= await load(SPEAK_MODEL);
  if (!window) return;
  stop();
  listening = open(listener.listen({ language: LANGUAGE, sampleRate, context: CONTEXT }));
  converse(listening).catch(fail);
});

ipcMain.on("audio", (_event, pcm) => {
  try {
    listening?.push(pcm);
  } catch (error) {
    fail(error);
  }
});

ipcMain.on("stop", stop);

app.whenReady().then(() => {
  // The microphone is the only permission the page gets.
  session.defaultSession.setPermissionRequestHandler((_contents, permission, allow, details) => {
    allow(permission === "media" && details.mediaTypes?.every((type) => type === "audio"));
  });
  window = new BrowserWindow({
    width: 640,
    height: 480,
    webPreferences: {
      preload: fileURLToPath(new URL("preload.cjs", import.meta.url)),
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: true,
    },
  });
  window.webContents.setWindowOpenHandler(() => ({ action: "deny" }));
  window.webContents.on("will-navigate", (event) => event.preventDefault());
  window.on("closed", () => {
    window = undefined;
    stop();
  });
  window.loadFile("index.html");
});

app.on("window-all-closed", () => app.quit());

app.on("will-quit", () => {
  sessions.forEach(close);
  listener?.close();
  speaker?.close();
});
