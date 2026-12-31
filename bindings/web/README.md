# vocal-mage-web

Speech to text and text to speech in a web page. Everything runs in a Web Worker on the user's machine; there is no
server. Listening and language detection use TinyASR, speaking uses Phonon 31M (English).

## Quickstart

```js
import { loadModel } from 'vocal-mage-web';

const stt = await loadModel('tinyasr-en-es-it-pt', {
  onProgress: ({ done, total }) => console.log(done / total),
});
const session = stt.listen({ language: 'en', sampleRate: audioContext.sampleRate });

microphone.onmessage = ({ data }) => session.push(data); // Float32Array or Int16Array, mono

for await (const event of session) {
  if (event.type === 'partial') showDraft(event.words);
  if (event.type === 'commit') appendFinal(event.words);
}
```

```js
const tts = await loadModel('phonon-31m-en');
const reply = tts.speak({ language: 'en' });
reply.push('Hello there. How are you?');
reply.finish();
for await (const event of reply) {
  if (event.type === 'audio') play(event.samples, event.sampleRate);
}
```

- **Interrupting:** on `speechStart`, call `reply.cancel()`, drop the audio you have queued, and open a new session for
  the next reply. The model stays loaded.
- **Microphone and playback** belong to the page. Ask `getUserMedia` for `echoCancellation: true`, or the reply will
  interrupt itself. `demo/` shows both with AudioWorklets.
- **`push` never blocks.** When too much input is waiting it takes nothing and throws `would_block`: keep reading events
  and push again later, or drop live audio.
- **Read the events.** A session with many unread events pauses until they are read.
- **Downloads** are checked against pinned SHA-256 sums and kept with the Cache API. `baseUrl` loads from your own
  mirror holding `<model id>/<file path>`, unpacked; files that are gzipped upstream cannot be checked there.
- **Requirements:** a secure context (https or localhost), WebAssembly SIMD, module workers and JSON module imports.

## Build, demo, test

Needs the `wasm32-unknown-unknown` target and `wasm-pack`.

```sh
npm install
npx playwright install chromium firefox
npm run build
npm run demo    # http://localhost:4173/demo/  (add ?models=/models with VOCAL_MAGE_MODELS set)
VOCAL_MAGE_MODELS=/path/to/models npm test
```

Without `VOCAL_MAGE_MODELS` the tests that need models are skipped.

## Licenses

The package is Apache-2.0. Each model carries its own license and credit text: show those from `catalogue()`.
