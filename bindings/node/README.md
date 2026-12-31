# vocal-mage

On-device speech to text and text to speech for Node 20+ and Bun.

```sh
npm install vocal-mage
```

## Listen

```js
import { loadModel } from 'vocal-mage';

const model = await loadModel('tinyasr-en-es-it-pt', {
  onProgress: ({ bytesDone, bytesTotal }) => console.log(bytesDone, bytesTotal),
});
const session = model.listen({ language: 'en', sampleRate: 48000 });

mic.on('data', (pcm) => session.push(pcm)); // Float32Array or Int16Array, mono
mic.on('end', () => session.finish());

for await (const event of session) {
  if (event.type === 'partial') showDraft(event.words);
  if (event.type === 'commit') appendFinal(event.words);
}
session.close();
```

## Speak

```js
const tts = await loadModel('phonon-31m-en');
const speech = tts.speak({ language: 'en' });
speech.push('Hello there. How are you?');
speech.finish();

for await (const event of speech) {
  if (event.type === 'audio') play(event.samples, event.sampleRate);
}
speech.close();
```

To interrupt, call `speech.cancel()` or leave the loop with `break`, then open a new session.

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

## Errors and lifetime

- Errors carry `code`: `would_block`, `invalid_argument`, `invalid_state`, `unsupported`, `model_error`,
  `network_error` or `internal`. A session that fails later ends with an `error` event.
- Call `close()` (or use `using`) on models and sessions. Garbage collection is only a backstop.
- After `close()`, calls throw `invalid_state` and iteration simply ends.
- Pass `dir` to `loadModel` to use files you already have; nothing is downloaded then.
- Credits and licences of each model and voice are in `catalogue()`.

## How waiting works

Events are polled from timers, between 1 and 10 ms apart, and only while you await one. No thread waits, so the libuv
pool stays free for your app and the process can exit whenever nothing is awaited. Loading and language detection run on
the pool.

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
models to run the tests that need them.

## Publishing

Build on each platform, publish its folder under `npm/`, then publish this package.
