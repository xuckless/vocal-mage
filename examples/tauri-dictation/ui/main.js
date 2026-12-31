const { invoke, Channel } = window.__TAURI__.core;
const $ = (id) => document.getElementById(id);

// What the button says, and whether it can be pressed, in each state.
const BUTTON = {
  idle: ["Start", false],
  loading: ["Loading…", true],
  listening: ["Stop", false],
  stopping: ["Finishing…", true],
};
let state = "idle";
let stream;
let audio;

function enter(next) {
  state = next;
  [$("toggle").textContent, $("toggle").disabled] = BUTTON[next];
}

function release() {
  stream?.getTracks().forEach((track) => track.stop());
  audio?.close();
  stream = audio = undefined;
}

function fail(error) {
  $("status").textContent = String(error);
  release();
  enter("idle");
}

const ON_EVENT = {
  progress: ({ done, total }) => ($("status").textContent = `Downloading ${Math.floor((100 * done) / total)}%`),
  partial: ({ text }) => ($("draft").textContent = text),
  commit: ({ text }) => {
    $("final").textContent += text;
    $("draft").textContent = "";
  },
  done: () => enter("idle"),
  error: ({ message }) => fail(message),
};

async function start() {
  enter("loading");
  $("status").textContent = "";
  try {
    stream = await navigator.mediaDevices.getUserMedia({
      audio: { echoCancellation: true, noiseSuppression: true, channelCount: 1 },
    });
    audio = new AudioContext();
    await audio.audioWorklet.addModule("mic-worklet.js");
    const events = new Channel();
    events.onmessage = (event) => ON_EVENT[event.type](event);
    await invoke("start", { model: $("model").value, language: $("language").value, sampleRate: audio.sampleRate, events });
    const mic = new AudioWorkletNode(audio, "mic", { numberOfOutputs: 0 });
    mic.port.onmessage = ({ data }) => invoke("push_audio", data.buffer).catch((e) => ($("status").textContent = e));
    audio.createMediaStreamSource(stream).connect(mic);
    $("status").textContent = "Listening";
    enter("listening");
  } catch (error) {
    fail(error);
  }
}

function stop() {
  enter("stopping");
  release();
  $("status").textContent = "";
  invoke("stop").catch(fail);
}

$("toggle").onclick = () => (state === "idle" ? start() : stop());

invoke("models").then((models) => {
  const showLanguages = () => {
    const { languages } = models.find((model) => model.id === $("model").value);
    $("language").replaceChildren(...languages.map((code) => new Option(code)));
  };
  $("model").replaceChildren(...models.map((model) => new Option(model.name, model.id)));
  $("model").onchange = showLanguages;
  showLanguages();
});
