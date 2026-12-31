import { fetchModel, loadModel } from '../src/index.js';

const $ = (id) => document.getElementById(id);
// ?mirror=/mirror fetches from the local server instead of upstream.
const baseUrl = new URLSearchParams(location.search).get('mirror');
const load = async (id) => {
  const fetched = await fetchModel({
    id,
    cacheName: 'vocal-mage-demo',
    baseUrl,
    onProgress: ({ done, total }) => ($('status').textContent = `${id}: ${Math.round((100 * done) / total)}%`),
    signal: null,
  });
  return loadModel({ ...fetched, threads: 1 });
};
const join = (words) => words.map((w) => (w.join ? '' : ' ') + w.text).join('');
const show = (error) => ($('status').textContent = `${error.code ?? error.name}: ${error.message}`);

$('start').onclick = async () => {
  $('start').disabled = true;
  try {
    // Audio contexts have to be created from the click.
    const input = new AudioContext();
    const output = new AudioContext({ sampleRate: 24000 });
    await Promise.all([input, output].map((c) => c.audioWorklet.addModule('worklets.js')));
    const stream = await navigator.mediaDevices.getUserMedia({
      audio: { echoCancellation: true, noiseSuppression: true },
    });
    const listener = await load('tinyasr-en-es-it-pt');
    const speaker = await load('phonon-31m-en');

    const playback = new AudioWorkletNode(output, 'playback', { numberOfInputs: 0, outputChannelCount: [1] });
    playback.connect(output.destination);

    let reply;
    const interrupt = () => {
      reply?.close();
      playback.port.postMessage(null);
    };
    const say = async (text) => {
      interrupt();
      reply = speaker.speak({ language: 'en', voice: speaker.info.voices[0].id, seed: 1 });
      reply.push(text);
      reply.finish();
      for await (const event of reply) {
        if (event.type === 'audio') playback.port.postMessage(event.samples, [event.samples.buffer]);
        if (event.type === 'warning') show({ name: event.code, message: event.message });
      }
    };
    $('say').onclick = () => say($('text').value).catch(show);
    $('say').disabled = false;

    const session = listener.listen({ language: 'en', sampleRate: input.sampleRate, context: [] });
    const capture = new AudioWorkletNode(input, 'capture', { numberOfOutputs: 0 });
    capture.port.onmessage = ({ data }) => {
      try {
        session.push(data);
      } catch (error) {
        // A machine that cannot keep up loses live audio rather than falling ever further behind, and says so.
        show(error);
        if (error.code !== 'would_block') capture.port.onmessage = null;
      }
    };
    input.createMediaStreamSource(stream).connect(capture);
    $('status').textContent = 'Listening';

    let turn = '';
    for await (const event of session) {
      if (event.type === 'speechStart') interrupt();
      if (event.type === 'partial') $('draft').textContent = join(event.words);
      if (event.type === 'commit') {
        const text = join(event.words);
        turn += text;
        $('final').textContent += text;
        $('draft').textContent = '';
      }
      if (event.type === 'endOfTurn' && turn.trim()) {
        say(`You said: ${turn}`).catch(show);
        turn = '';
      }
      if (event.type === 'warning') show({ name: event.code, message: event.message });
    }
  } catch (error) {
    show(error);
    $('start').disabled = false;
  }
};
