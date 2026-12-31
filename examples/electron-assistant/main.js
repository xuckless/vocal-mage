import { app, BrowserWindow, ipcMain, session } from "electron";
import { fileURLToPath } from "node:url";
import { loadModel } from "vocal-mage";

const LANGUAGE = "en";
const LISTEN_MODEL = "tinyasr-en-es-it-pt";
const SPEAK_MODEL = "pocket-tts-english";

let window;
let models; // Promise of [listener, speaker], shared by every start.
let listening; // The session being fed by the microphone.
let speaking; // The session producing the current reply.

const send = (message) => window?.webContents.send("assistant", message);
const fail = (error) => send({ type: "error", message: error.message });
const text = (words) => words.map((word) => (word.join ? word.text : ` ${word.text}`)).join("");

// Stand-in for your assistant: call your own logic or language model here.
const answer = (heard) => `You said: ${heard}`;

function interrupt() {
  speaking?.cancel();
  speaking = undefined;
  send({ type: "silence" });
}

async function speak(speaker, reply) {
  interrupt();
  const current = speaker.speak({ language: LANGUAGE });
  speaking = current;
  current.push(reply);
  current.finish();
  send({ type: "reply", text: reply });
  for await (const event of current) {
    if (event.type === "audio") send(event);
    if (event.type === "error") fail(event.error);
  }
}

async function converse(speaker, heardBy) {
  let heard = "";
  for await (const event of heardBy) {
    switch (event.type) {
      case "speech_start":
        interrupt();
        break;
      case "partial":
        send({ type: "partial", text: text(event.words) });
        break;
      case "commit":
        heard += text(event.words);
        send({ type: "commit", text: text(event.words) });
        break;
      case "end_of_turn":
        if (heard) speak(speaker, answer(heard.trim())).catch(fail);
        heard = "";
        break;
      case "error":
        fail(event.error);
        break;
    }
  }
}

function stop() {
  listening?.cancel();
  listening = undefined;
  interrupt();
}

ipcMain.handle("start", async (_event, sampleRate) => {
  const onProgress = ({ done, total }) => send({ type: "progress", done, total });
  models ??= Promise.all([loadModel(LISTEN_MODEL, { onProgress }), loadModel(SPEAK_MODEL, { onProgress })]);
  // A failed download must not stick: the next start tries again.
  models.catch(() => (models = undefined));
  const [listener, speaker] = await models;
  stop();
  listening = listener.listen({ language: LANGUAGE, sampleRate });
  converse(speaker, listening).catch(fail);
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
