# vocal-mage

On-device speech to text and text to speech for Node 20+ and Bun.

```sh
npm install vocal-mage
```

Every option is required, and an unknown one is an error. Nothing is downloaded unless you call `fetchModel`.

## Get a model

```js
import { catalogue, fetchModel, loadModel } from 'vocal-mage';

const id = 'tinyasr-en-es-it-pt';
const dir = await fetchModel({
  id,
  cacheDir: './models',
  proxy: null,
  onProgress: ({ bytesDone, bytesTotal }) => console.log(bytesDone, bytesTotal),
});
const model = await loadModel({ id, dir, threads: 2 });
```

## Transcribe

```js
const { words, warnings } = await model.transcribe(pcm, { language: 'en', sampleRate: 16000, context: [] });
```

`pcm` is mono audio in a `Float32Array` or an `Int16Array`.

## Synthesize

```js
const ttsId = 'phonon-31m-en';
const tts = await loadModel({
  id: ttsId,
  dir: await fetchModel({ id: ttsId, cacheDir: './models', proxy: null, onProgress: null }),
  threads: 2,
});
const voice = catalogue().find((m) => m.id === ttsId).voices[0].id;
const { samples, sampleRate, warnings } = await tts.synthesize('Hello there.', { language: 'en', voice, seed: 1 });
```

## Live sessions

```js
const session = model.listen({ language: 'en', sampleRate: 48000, context: [] });
mic.on('data', (data) => session.push(data));
mic.on('end', () => session.finish());

for await (const event of session) {
  if (event.type === 'partial') showDraft(event.words);
  if (event.type === 'commit') appendFinal(event.words);
  if (event.type === 'warning') showWarning(event.code, event.message);
}
session.close();
```

`tts.speak({ language, voice, seed })` gives a session that takes text with `push` and yields `audio` events.

To interrupt, call `session.cancel()`. Leaving the loop with `break` neither cancels nor closes: you can read on later.

## When push throws `would_block`

The input queue is full and nothing was taken. Keep reading events in one place, and retry the same data a little later:

```js
import { setTimeout } from 'node:timers/promises';

async function push(session, data) {
  for (;;) {
    try {
      return session.push(data);
    } catch (error) {
      if (error.code !== 'would_block') throw error;
      await setTimeout(10);
    }
  }
}
```

If nothing reads the events, the queue never drains.

## Errors, warnings and lifetime

- Errors carry `code`: `would_block`, `invalid_argument`, `invalid_state`, `unsupported`, `model_error`,
  `network_error` or `internal`. A session that fails makes the loop throw.
- Warnings carry `code` and `message`: events in a session, a `warnings` list on `transcribe` and `synthesize`.
  `fetchModel` returns only the folder, so its warnings go to `process.emitWarning`.
- Call `close()` (or use `using`) on models and sessions. One collected without it is released with a process warning.
- After `close()`, calls and reads throw `invalid_state`.
- To stop a download, throw from `onProgress`.
- Credits and licences of each model and voice are in `catalogue()`.

## How waiting works

Events are polled from timers, between 1 and 10 ms apart, and only while you await one. No thread waits, so the libuv
pool stays free for your app and the process can exit whenever nothing is awaited. Loading, the one-call functions and
language detection run on the pool.

## Build from source

From the repository root:

```sh
cargo build --release -p vocal-mage-ffi
cd bindings/node
npm install
npm run build
npm test            # or: npm run test:bun
```

`VOCAL_MAGE_LIB_DIR` points the build at another folder holding the library. Set `VOCAL_MAGE_MODELS` to a folder of
models to run the tests that need them. Both are read by the build and the tests only, never by the library.

## Publishing

The release workflow builds and packs every platform; the Publish workflow puts those files on npm.
