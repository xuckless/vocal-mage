# vocal-mage

Speech to text and text to speech for GUI apps, on the user's own machine. Rust core, C ABI, wrappers for Node and Bun,
Python and Go, and a browser package.

Two functions do most of the work:

- **transcribe**: audio in, words out.
- **synthesize**: text in, audio out.

Sessions do the same piece by piece, for live use. Models are downloaded by a separate call that you make.

Nothing is implicit and nothing is silent. See [the promise](#the-promise).

## Install

| For | Command |
|---|---|
| [Node and Bun](bindings/node/README.md) | `npm install vocal-mage` |
| [Python](bindings/python/README.md) | `pip install vocal-mage` |
| [Browser](bindings/web/README.md) | `npm install vocal-mage-web` |
| Rust | `cargo add vocal-mage vocal-mage-fetch` |
| [Go](bindings/go/README.md) | `go get github.com/xuckless/vocal-mage/bindings/go`, and the C library to link |
| C | An archive from the [release page](https://github.com/xuckless/vocal-mage/releases) |

A version that a registry does not have yet is on the release page, as the same files.

Rust on x86-64: build your app with `-C target-cpu=x86-64-v3`. The speaking models choose their fast code when they are
compiled, and without that flag they get the slow code. The other packages are built with it.

## One call

These load a model from a folder that already holds its files. [Fetching](#fetching-models) gets them. In the samples,
`asrDir` and `ttsDir` (or `asr_dir` and `tts_dir`) are those folders.

Audio in is mono. Audio out is mono, 32-bit float, at the sample rate returned with it.

### Node and Bun

```js
import { loadModel } from 'vocal-mage';

const stt = await loadModel({ id: 'tinyasr-en-es-it-pt', dir: asrDir, threads: 4 });
const { words, warnings } = await stt.transcribe(pcm, { language: 'en', sampleRate: 16000, context: [] });
stt.close();

const tts = await loadModel({ id: 'phonon-31m-en', dir: ttsDir, threads: 4 });
const speech = await tts.synthesize('Hello there.', { language: 'en', voice: 'reuben', seed: 1 });
// speech.samples, speech.sampleRate, speech.warnings
tts.close();
```

`pcm` is a `Float32Array` or an `Int16Array`.

### Python

```python
import vocal_mage as vm

with vm.load_model(id="tinyasr-en-es-it-pt", dir=asr_dir, threads=4) as model:
    result = model.transcribe(pcm=pcm, language="en", sample_rate=16000, context=[])
    print(" ".join(w.text for w in result.words), result.warnings)

with vm.load_model(id="phonon-31m-en", dir=tts_dir, threads=4) as model:
    speech = model.synthesize(text="Hello there.", language="en", voice="reuben", seed=1)
    play(speech.samples, speech.sample_rate)
    print(speech.warnings)
```

`pcm` is a mono buffer of float32 or int16.

### Go

```go
import vocalmage "github.com/xuckless/vocal-mage/bindings/go"

stt, err := vocalmage.LoadModel(vocalmage.LoadOptions{ID: "tinyasr-en-es-it-pt", Dir: asrDir, Threads: 4})
if err != nil {
	return err
}
defer stt.Close()

transcript, err := stt.Transcribe(pcm, vocalmage.ListenOptions{Language: "en", SampleRate: 16000, Context: []string{}})
if err != nil {
	return err
}
show(transcript.Words, transcript.Warnings)

tts, err := vocalmage.LoadModel(vocalmage.LoadOptions{ID: "phonon-31m-en", Dir: ttsDir, Threads: 4})
if err != nil {
	return err
}
defer tts.Close()

speech, err := tts.Synthesize("Hello there.", vocalmage.SpeakOptions{Language: "en", Voice: "reuben", Seed: 1})
if err != nil {
	return err
}
report(speech.Warnings)
play(speech.Samples, speech.SampleRate)
```

`pcm` is a `[]float32`.

### Rust

```rust
use vocal_mage::{ListenOptions, Model, SpeakOptions};

let stt = Model::load("tinyasr-en-es-it-pt", asr_dir, 4)?;
let listen = ListenOptions { language: "en".into(), sample_rate: 16_000, context: Vec::new() };
let transcript = stt.transcribe(&pcm, &listen)?;
// transcript.words, transcript.warnings

let tts = Model::load("phonon-31m-en", tts_dir, 4)?;
let speak = SpeakOptions { language: "en".into(), voice: "reuben".into(), seed: 1 };
let speech = tts.synthesize("Hello there.", &speak)?;
// speech.samples, speech.sample_rate, speech.warnings
```

`pcm` is a `&[f32]`.

### C

The contract is [`vocal_mage.h`](crates/vocal-mage-ffi/include/vocal_mage.h).

```c
vm_error error;
vm_model *stt = NULL, *tts = NULL;
vm_result *result = NULL;

vm_model_config load = {.struct_size = sizeof load, .id = "tinyasr-en-es-it-pt", .dir = asr_dir, .threads = 4};
if (vm_model_load(&load, &stt, &error) != VM_OK) fail(error.message);

vm_stt_config listen = {.struct_size = sizeof listen, .language = "en", .sample_rate = 16000,
                        .context = NULL, .context_len = 0};
if (vm_transcribe(stt, &listen, pcm, n, &result, &error) != VM_OK) fail(error.message);
for (size_t i = 0; i < result->words_len; i++)
    printf("%s%s", i == 0 || result->words[i].join ? "" : " ", result->words[i].text);
for (size_t i = 0; i < result->warnings_len; i++)
    fprintf(stderr, "%s\n", result->warnings[i].message);
vm_result_free(result);
vm_model_free(stt);

load.id = "phonon-31m-en";
load.dir = tts_dir;
if (vm_model_load(&load, &tts, &error) != VM_OK) fail(error.message);

vm_tts_config speak = {.struct_size = sizeof speak, .language = "en", .voice = "reuben", .seed = 1};
const char *text = "Hello there.";
if (vm_speak(tts, &speak, text, strlen(text), &result, &error) != VM_OK) fail(error.message);
play(result->samples, result->samples_len, result->sample_rate);
for (size_t i = 0; i < result->warnings_len; i++)
    fprintf(stderr, "%s\n", result->warnings[i].message);
vm_result_free(result);
vm_model_free(tts);
```

### Browser

TinyASR for listening, Phonon 31M for speaking. `fetchedAsr` and `fetchedTts` are what `fetchModel` returns, below.

```js
import { loadModel } from 'vocal-mage-web';

const stt = await loadModel({ ...fetchedAsr, threads: 1 });
const { words, warnings } = await stt.transcribe(pcm, { language: 'en', sampleRate: 16000, context: [] });

const tts = await loadModel({ ...fetchedTts, threads: 1 });
const speech = await tts.synthesize('Hello there.', { language: 'en', voice: 'reuben', seed: 1 });
```

## Live sessions

Push input as it arrives, read events as they come. A listening session takes audio and gives `speechStart`,
`partial`, `commit` and `endOfTurn`. A speaking session takes text and gives `audio`. Names follow each language's
style.

- A push never waits. When the queue is full it takes nothing and fails with `would_block`: read events, then push the
  same input again.
- Leaving a loop neither cancels nor closes. To interrupt, cancel the speaking session and open a new one.
- A session that fails does not end quietly. The iterator throws or returns the error. In Rust and C it is the final
  event.

### Node and Bun

```js
const session = stt.listen({ language: 'en', sampleRate: 48000, context: [] });
mic.on('data', (data) => session.push(data));
mic.on('end', () => session.finish());

for await (const event of session) {
  if (event.type === 'partial') showDraft(event.words);
  if (event.type === 'commit') appendFinal(event.words);
  if (event.type === 'warning') showWarning(event.code, event.message);
}
session.close();
```

Speaking is `tts.speak({ language, voice, seed })`: push text, call `finish()`, play each `audio` event.

### Python

```python
with model.listen(language="en", sample_rate=48000, context=[]) as session:
    # In your audio callback: session.push(pcm). Call session.finish() at the end.
    for event in session:
        match event:
            case vm.Partial(words):
                show_draft(words)
            case vm.Commit(words):
                append_final(words)
            case vm.WarningEvent(code, message):
                show_warning(code, message)
```

Speaking is `model.speak(language=..., voice=..., seed=...)`. With asyncio, use `async for`.

### Go

```go
session, err := stt.Listen(vocalmage.ListenOptions{Language: "en", SampleRate: 48000, Context: []string{}})
if err != nil {
	return err
}
defer session.Close()

// Elsewhere, as audio arrives: session.PushFloat32(pcm), then session.Finish().
for event, err := range session.Events(ctx) {
	if err != nil {
		return err
	}
	switch e := event.(type) {
	case vocalmage.Partial:
		showDraft(e.Words)
	case vocalmage.Commit:
		appendFinal(e.Words)
	case vocalmage.Warning:
		report([]vocalmage.Warning{e})
	}
}
```

Speaking is `tts.Speak(options)` with `PushText`.

### Rust

```rust
use vocal_mage::{Event, ListenOptions};

let listen = ListenOptions { language: "en".into(), sample_rate: 48_000, context: Vec::new() };
let session = stt.listen(&listen)?;
// Elsewhere, as audio arrives: session.push_f32(pcm), then session.finish().
for event in session.events() {
    match event {
        Event::Partial { words } => show_draft(words),
        Event::Commit { words } => append_final(words),
        Event::Warning(warning) => show_warning(warning),
        Event::Error(error) => return Err(error.into()),
        _ => {}
    }
}
```

Speaking is `tts.speak(&options)` with `push_text`. Dropping a session cancels it.

### C

`vm_stt_new` or `vm_tts_new`, then `vm_push_f32`, `vm_push_i16` or `vm_push_text`, `vm_finish`, and `vm_next` until it
returns `VM_END`. Free with `vm_session_free`. A failure arrives as `VM_EVENT_ERROR`, a warning as `VM_EVENT_WARNING`.

### Browser

```js
const session = stt.listen({ language: 'en', sampleRate: audioContext.sampleRate, context: [] });
microphone.onmessage = ({ data }) => session.push(data);

for await (const event of session) {
  if (event.type === 'partial') showDraft(event.words);
  if (event.type === 'commit') appendFinal(event.words);
  if (event.type === 'warning') showWarning(event.code, event.message);
}
session.close();
```

## Fetching models

This is the only step that uses the network. Loading never downloads. You name the model, the cache folder and the
proxy, or say there is none. Files are checked against pinned SHA-256 sums, and a partial download is resumed. The
result is the model's folder, to load from.

### Node and Bun

```js
import { fetchModel } from 'vocal-mage';

const asrDir = await fetchModel({
  id: 'tinyasr-en-es-it-pt',
  cacheDir: './models',
  proxy: null, // or 'http://host:port'
  onProgress: ({ bytesDone, bytesTotal }) => showProgress(bytesDone / bytesTotal),
});
```

Warnings go to `process.emitWarning`.

### Python

```python
asr_dir = vm.fetch_model(id="tinyasr-en-es-it-pt", cache_dir="models", proxy=None, on_progress=None)
```

`on_progress` gets `(bytes_done, bytes_total)`. Warnings go through `warnings.warn`.

### Go

```go
asrDir, warnings, err := vocalmage.FetchModel(ctx, vocalmage.FetchOptions{
	ID:         "tinyasr-en-es-it-pt",
	CacheDir:   "models",
	Proxy:      vocalmage.Direct, // or vocalmage.Proxy("http://host:port")
	OnProgress: nil,
})
report(warnings)
if err != nil {
	return err
}
```

### Rust

Downloads live in their own crate, `vocal-mage-fetch`. A download is a session.

```rust
use vocal_mage::Event;
use vocal_mage_fetch::{FetchOptions, fetch, model_dir};

let options = FetchOptions { model: "tinyasr-en-es-it-pt".into(), cache_dir: "models".into(), proxy: None };
for event in fetch(&options)?.events() {
    match event {
        Event::Progress { done, total } => show_progress(done, total),
        Event::Warning(warning) => show_warning(warning),
        Event::Error(error) => return Err(error.into()),
        _ => {}
    }
}
let asr_dir = model_dir(&options)?;
```

### C

```c
vm_fetch_config fetch = {.struct_size = sizeof fetch, .id = "tinyasr-en-es-it-pt",
                         .cache_dir = "models", .proxy = NULL};
vm_session *download = NULL;
if (vm_fetch_new(&fetch, &download, &error) != VM_OK) fail(error.message);

const vm_event *event;
vm_status status;
while ((status = vm_next(download, -1, &event, &error)) == VM_OK) {
    if (event->type == VM_EVENT_ERROR) fail(event->text);
    if (event->type == VM_EVENT_WARNING) fprintf(stderr, "%s\n", event->text);
}
if (status != VM_END) fail(error.message);
vm_session_free(download);

char asr_dir[4096];
size_t len;
if (vm_fetch_dir(&fetch, asr_dir, sizeof asr_dir, &len, &error) != VM_OK) fail(error.message);
```

### Browser

Files go into a named Cache. There is no proxy option in a page.

```js
import { fetchModel } from 'vocal-mage-web';

const fetchedAsr = await fetchModel({
  id: 'tinyasr-en-es-it-pt',
  cacheName: 'my-app-models',
  baseUrl: null, // upstream, or your mirror
  onProgress: ({ done, total }) => showProgress(done / total),
  signal: null,
});
```

## The promise

**Nothing implicit.** No global settings, no environment variables, no defaults, no logs, no surprise network use.
Every option is required. A missing, unknown or wrongly typed one is `invalid_argument`. "None" is written out: an
empty context list, a null proxy.

**Nothing silent.** A failure is an error. Anything short of failure that changed the result is a warning:
`clipped_input`, `dropped_speech`, `skipped_text`, `kept_original` or `download_restarted`. Sessions send them as
events; one-call results list them. An object collected without being closed is released with a warning.

The honest exceptions:

1. All speaking models in a process share one set of threads, fixed by the first one loaded. A model that asks for a
   different number is refused with an error.
2. The math runtime under the speaking models picks its CPU kernels itself. It has developer switches for that in
   environment variables starting `XN_`. They do not change what is asked for.
3. A loaded model keeps a voice prepared after its first use.
4. The math runtime under Whisper also reads developer switches from the environment: variables starting `CANDLE_`,
   and `RAYON_NUM_THREADS`.
5. On Linux, a download trusts the system's certificates. The certificate loader lets `SSL_CERT_FILE` and
   `SSL_CERT_DIR` point it elsewhere.

## Frozen

1.1 is meant to be left alone.

- **The interface does not change.** CI compares the C header with the latest release and fails on any incompatible
  change.
- **The build does not drift.** The compiler, every dependency, every tool and every model revision is pinned. Each
  release carries a source archive with all Rust dependencies inside, which builds without a package registry.
- **Damage is caught.** Downloads are checked against pinned checksums. Loading checks that every file is there, and
  checks its checksum too, except for the few files stored unpacked (TinyASR, the voice detector, tinylid). An engine
  that panics gives an error, not a crash.
- **Platforms:** Linux x86_64 (AVX2) and arm64 with glibc 2.39 or later, macOS 14 or later on Apple Silicon, Windows
  x86_64 (AVX2), and current Chromium and Firefox.

What no library can freeze: the site that hosts the models. Keep a copy of the model folders you ship; loading needs
nothing else. Security fixes in the TLS library reach you only through a new build, and only downloads use it.

## Models

| Job | Models |
|---|---|
| Speech to text | TinyASR (one language per session, live partial words), Whisper (no partials) |
| Text to speech | Pocket TTS (7 languages), Phonon 31M (English) |
| Language detection | tinylid |

`catalogue()` lists every model with its languages, voices, capabilities, size, license and credit text. Text cleanup
is unfinished and off by default: no catalogue model offers it.

## More

- [Choosing a model](docs/choosing-a-model.md)
- [Threading and sessions](docs/threading.md)
- [Echo cancellation](docs/echo-cancellation.md)
- [Model and voice licenses](docs/model-licenses.md) and [credits](THIRD_PARTY.md)
- [Roadmap](ROADMAP.md) and [contributing](CONTRIBUTING.md)

Code is Apache-2.0. Models and voices keep their own licenses.
