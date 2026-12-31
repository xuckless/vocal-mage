const $ = (id) => document.getElementById(id);

// What the button says, and whether it can be pressed, in each state.
const BUTTON = {
  idle: ["Start", false],
  starting: ["Starting…", true],
  listening: ["Stop", false],
};
let state = "idle";
let stream;
let input; // AudioContext for the microphone.
let output; // AudioContext for replies; replaced to silence it.
let playAt = 0;

function enter(next) {
  state = next;
  [$("toggle").textContent, $("toggle").disabled] = BUTTON[next];
}

function silence() {
  output?.close();
  output = undefined;
  playAt = 0;
}

function release() {
  stream?.getTracks().forEach((track) => track.stop());
  input?.close();
  stream = input = undefined;
  window.assistant.stop();
}

function fail(error) {
  $("status").textContent = error.message ?? String(error);
  release();
  enter("idle");
}

// Queue each chunk to start where the previous one ends.
function play({ samples, sampleRate }) {
  output ??= new AudioContext();
  const buffer = output.createBuffer(1, samples.length, sampleRate);
  buffer.copyToChannel(samples, 0);
  const source = new AudioBufferSourceNode(output, { buffer });
  source.connect(output.destination);
  playAt = Math.max(playAt, output.currentTime);
  source.start(playAt);
  playAt += buffer.duration;
}

const ON_EVENT = {
  progress: ({ done, total }) => ($("status").textContent = `Downloading ${Math.floor((100 * done) / total)}%`),
  partial: ({ text }) => ($("draft").textContent = text),
  commit: ({ text }) => {
    $("final").textContent += text;
    $("draft").textContent = "";
  },
  reply: ({ text }) => ($("reply").textContent = text),
  audio: play,
  silence,
  error: fail,
};

async function start() {
  enter("starting");
  $("status").textContent = "";
  try {
    // Echo cancellation keeps the assistant from hearing, and interrupting, itself.
    stream = await navigator.mediaDevices.getUserMedia({
      audio: { echoCancellation: true, noiseSuppression: true, channelCount: 1 },
    });
    input = new AudioContext();
    await input.audioWorklet.addModule("mic-worklet.js");
    await window.assistant.start(input.sampleRate);
    const mic = new AudioWorkletNode(input, "mic", { numberOfOutputs: 0 });
    mic.port.onmessage = ({ data }) => window.assistant.push(data);
    input.createMediaStreamSource(stream).connect(mic);
    $("status").textContent = "Listening";
    enter("listening");
  } catch (error) {
    fail(error);
  }
}

window.assistant.onEvent((message) => ON_EVENT[message.type](message));

$("toggle").onclick = () => {
  if (state === "idle") return start();
  release();
  $("status").textContent = "";
  enter("idle");
};
