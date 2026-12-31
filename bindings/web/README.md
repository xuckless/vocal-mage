# vocal-mage-web

Speech to text and text to speech in a web page. Everything runs in a Web Worker on the user's machine; there is no
server. Listening and language detection use TinyASR, speaking uses Phonon 31M (English).

## Quickstart

Fetching and loading are separate calls. Every option is required, and an unknown one is an error.

```js
import { fetchModel, loadModel } from 'vocal-mage-web';

const fetched = await fetchModel({
  id: 'tinyasr-en-es-it-pt',
  cacheName: 'my-app-models',
  baseUrl: null, // upstream
  onProgress: ({ done, total }) => console.log(done / total),
  signal: null,
});
const stt = await loadModel({ ...fetched, threads: 1 }); // reads the cache only; 1 is the only count in a browser

const { words, warnings } = await stt.transcribe(pcm, { language: 'en', sampleRate: 16000, context: [] });
```

```js
const fetchedVoice = await fetchModel({
  id: 'phonon-31m-en', cacheName: 'my-app-models', baseUrl: null, onProgress: null, signal: null,
});
const tts = await loadModel({ ...fetchedVoice, threads: 1 });
const voice = tts.info.voices[0].id;
const { samples, sampleRate, warnings } = await tts.synthesize('Hello there.', { language: 'en', voice, seed: 1 });
```

Sessions are for live use:

```js
const session = stt.listen({ language: 'en', sampleRate: audioContext.sampleRate, context: [] });
microphone.onmessage = ({ data }) => session.push(data); // Float32Array or Int16Array, mono

for await (const event of session) {
  if (event.type === 'partial') showDraft(event.words);
  if (event.type === 'commit') appendFinal(event.words);
  if (event.type === 'warning') report(event.code, event.message);
}
session.close();
```

- **Errors throw.** A session that fails makes the iterator throw a `VocalMageError` with a `code`.
- **You end things.** Leaving a loop does not cancel or close. Call `cancel()` or `close()`; an object collected
  without `close()` is released with a `console.warn`.
- **Interrupting:** on `speechStart`, call `reply.close()`, drop the audio you have queued, and open a new session for
  the next reply. The model stays loaded.
- **Microphone and playback** belong to the page. Ask `getUserMedia` for `echoCancellation: true`, or the reply will
  interrupt itself. `demo/` shows both with AudioWorklets.
- **`push` never blocks.** When 10 seconds of audio or 65536 characters are waiting it takes nothing and throws
  `would_block` (a push into an empty queue is always taken).
- **Read the events.** A session with 64 unread events pauses until they are read.
- **Files** are checked against pinned SHA-256 sums, both when fetched and when loaded. A `baseUrl` mirror holds the
  files as published: `<model id>/<file path>`, with `.gz` added for those that are gzipped upstream. There is no proxy
  option in a page.
- **Requirements:** a secure context (https or localhost) with the Cache API, WebAssembly SIMD, module workers and JSON
  module imports.

## Build, demo, test

Needs the `wasm32-unknown-unknown` target and `wasm-pack`.

```sh
npm install
npx playwright install chromium firefox
npm run build
npm run demo    # http://localhost:4173/demo/  (add ?mirror=/mirror with VOCAL_MAGE_MIRROR set)
VOCAL_MAGE_MIRROR=upstream npm test   # or a mirror folder
```

Without `VOCAL_MAGE_MIRROR` the tests that need models are skipped.

## Licenses

The package is Apache-2.0. Each model carries its own license and credit text: show those from `catalogue()`.
