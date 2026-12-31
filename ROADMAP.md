# vocal-mage roadmap

**One library that gives any GUI app a voice.** Add one package, pick a model, and the app can listen and speak. It runs on the user's own machine, on an ordinary laptop CPU.

Status: in development, version 1.1.0 in the source. Nothing is on a package registry yet. Upstream facts checked 2026-12-30.

## 1. What we are building

Adding voice to an app today means choosing models, reading their licenses, wiring up several runtimes, resampling audio, handling threads, and doing it again for each language. vocal-mage does that once.

| An app wants to | It uses | Release |
|---|---|---|
| Show words while the user speaks | Live speech to text | v1.0 |
| Hold a conversation the user can interrupt | Live speech to text, streaming speech, instant cancel | v1.0 |
| Read text aloud | Text to speech | v1.0 |
| Offer model, language and voice pickers | Built-in catalogue | v1.0 |
| Download a model with a progress bar | Downloader, a call of its own | v1.0 |
| Transcribe a recording or voice a text in one call | `transcribe`, `synthesize` | v1.0 |
| Do all of this in a web page | Browser package | v1.1 |
| Turn rambling dictation into clean text | On-device cleanup | v1.2 |

The app keeps its microphone, speakers, echo cancellation and UI. We take audio or text in and hand results or events back.

What it feels like:

```js
const id = "tinyasr-en-es-it-pt";
const dir = await fetchModel({ id, cacheDir: "./models", proxy: null, onProgress: null });
const stt = await loadModel({ id, dir, threads: 2 });

// A whole recording.
const { words, warnings } = await stt.transcribe(recording, { language: "en", sampleRate: 16000, context: [] });

// Live.
const session = stt.listen({ language: "en", sampleRate: 48000, context: [] });
mic.on("data", (pcm) => session.push(pcm));
for await (const event of session) {
  if (event.type === "partial") showDraft(event.words);
  if (event.type === "commit") appendFinal(event.words);
  if (event.type === "warning") showWarning(event.code, event.message);
}
session.close();
```

### Which package a GUI app uses

| App built with | Package |
|---|---|
| Electron | Node |
| Tauri, egui, Slint, Iced | Rust |
| PySide, PyQt, Tkinter, GTK for Python | Python |
| Wails, Fyne | Go |
| Qt, GTK or other C and C++ | C ABI |
| Web page | Browser, from v1.1 |
| .NET, Flutter, SwiftUI, Android | C ABI by hand; own packages later |

## 2. Principles

- **On device.** The core never touches the network. No telemetry.
- **Nothing implicit.** No global settings, environment variables, defaults or logs, and no surprise network use. Every option is required. Loading never downloads.
- **Nothing silent.** A failure is an error. Anything short of failure that changed the result is a warning.
- **Same API for every model.** Switching model means changing an ID, and the options that name a language or voice. Real differences are reported as capabilities, never hidden.
- **Never freeze the UI.** Sessions run on our threads and the app reads their events; the core never calls into it. The one-call functions block, so wrappers and apps run them off the UI thread.
- **Safe to ship.** Our code is Apache-2.0. Nothing GPL or non-commercial gets in, whether code, weights or voices.
- **Small by default.** Models download separately, and apps take only the ones they use.

## 3. Models

### Speech to text

| Model | Good for | Live partials | Languages | Download | License | Release |
|---|---|---|---|---|---|---|
| **TinyASR** | Live use, small apps | Yes | 75, one per session | 30-38 MB per pack, plus 2 MB voice detector | Apache-2.0 | v1.0 |
| **Whisper** base, small, large-v3-turbo | More languages in one file, larger models | No, text arrives after each pause | About 99 | 59, 190 or 574 MB * | Apache-2.0; turbo MIT | v1.0 |
| Parakeet TDT 0.6B v3 | Bigger European-language model | To check | 25 | about 660 MB (ONNX int8) | CC-BY-4.0 | Later, needs ONNX |

\* whisper.cpp's quantized files. Our size depends on the runtime chosen in M0.

TinyASR also supplies `tinylid`, a 4 MB language detector covering 78 languages.

### Text to speech

| Model | Good for | Languages | Download | License | Release |
|---|---|---|---|---|---|
| **Pocket TTS** | Natural voice, several languages | 7 | 219 MB per language checked, plus voices | CC-BY-4.0, credit Kyutai | v1.0 |
| **Phonon 31M** | Light English apps, browser | English | 64.5 MB, plus voices | Apache-2.0 | v1.0 |
| KittenTTS 2 nano | Very small apps | 8 | 17 MB per language, plus voices | Apache-2.0 | Later, needs ONNX |
| Kokoro 82M | Well-known alternative | English first | 92 MB | Apache-2.0 | Later, needs ONNX |

Only voices cleared for commercial use ship:

| Voice source | License | Ship |
|---|---|---|
| Alba MacKenna, VCTK, CML-TTS | CC BY 4.0 | Yes, with credit |
| Voice donations, Voice-Zero | CC0 | Yes |
| Phonon voices | Apache-2.0 per repo tag | Yes, after checking the model card |
| Expresso (`cosette`), EARS (`jean`) | CC BY-NC 4.0 | **No** |
| `giovanni`, `lola`, `juergen`, `rafael` | Not confirmed | No, until confirmed |

Other Phonon models are CC BY-NC and must not ship.

### Wispr Flow

We cannot add Wispr Flow today:

- **Models:** we found no published weights for its speech models, including Canto-2.
- **API:** its docs describe streaming speech to text with cleanup, but carry this notice: "We currently aren't offering the API service", with no new partnerships.

What we do instead:

| Flow feature | Our on-device version | Release |
|---|---|---|
| Fast dictation | TinyASR, or Whisper for a larger model | v1.0 |
| Getting names right | Context phrases (TinyASR) | v1.0 |
| Removing "um", fixing restarts, making lists | Cleanup model | v1.2 |
| Flow itself | Optional cloud engine, using the app's own Wispr access | Blocked until Wispr reopens its API |

A cloud engine would be a separate opt-in package that says plainly that audio leaves the device.

**Cleanup candidates.** Open models built for this exist under Apache-2.0: Utter cleanup (Qwen3 1.7B, 1.42 GB, English and Hindi) and Herald cleanup (Qwen3 1.7B, 1.83 GB, English). They are large for an ordinary laptop, so smaller ones get tested first. Cleanup is always optional, and the original words stay available.

### Languages promised in v1

English, French, German, Spanish, Portuguese, Italian and Dutch: the seven that both TinyASR and Pocket TTS cover. Other languages load, marked untested.

## 4. How it works

```
 GUI app: microphone, speakers, echo cancellation, screens
        |  audio or text        ^  events
 Node+Bun | Python | Go         |
        +------ C ABI ----------+     Rust apps skip this layer
                  |
     +------------+-------------+
     |                          |
   core                       fetch
   catalogue, sessions,       optional downloads
   resampling, sentences
     |          |        |
  TinyASR    Whisper    ptts          later: cleanup, ONNX
                        (Pocket, Phonon)
```

| Path | Holds |
|---|---|
| `crates/vocal-mage` | Core and Rust API |
| `crates/vocal-mage-fetch` | Downloader; the only code that uses the network |
| `crates/vocal-mage-ffi` | C ABI, its header, all of our `unsafe` |
| `third_party/tinyasr` | Vendored source, no weights |
| `bindings/{node,python,go}` | Wrappers |

**Why Rust without ONNX.** TinyASR and `ptts` are already native Rust, and Whisper runs on Candle, also Rust. That avoids shipping ONNX Runtime for every platform. ONNX comes later as an optional feature, when a model we want needs it.

**Catalogue.** One data table lists every model: ID, engine, files, checksums, languages, voices, capabilities, license and credit text. Pickers, downloads and license notices all read from it.

**Model.** Loaded once from a folder, with a thread count the caller gives, then shared by many calls and sessions. Sessions keep it alive.

**Threads.** All speaking models in a process share one set of threads, fixed by the first one loaded. A model that asks for a different number is refused with an error. The math runtimes have developer switches in environment variables (`XN_`, `CANDLE_`, `RAYON_NUM_THREADS`); they are the runtimes' own, not options of ours.

**Voices.** A loaded model keeps a voice prepared after its first use.

**One-call functions.** `transcribe` takes a whole recording and returns words and warnings. `synthesize` takes a whole text and returns samples, sample rate and warnings. They block and run on the calling thread. A text with nothing to say in it is `INVALID_ARGUMENT`.

**Options.** Every option is required, and "none" is written out: an empty context list, a null proxy. There is no default voice, cache folder or thread count, and the environment is not consulted.

| Call | Options, all required |
|---|---|
| Fetch | model ID, cache folder, proxy (or none), progress callback (or none) where the call takes one |
| Load | model ID, folder, threads |
| Listen, transcribe | language, sample rate, context |
| Speak, synthesize | language, voice, seed |
| Clean | language |
| Detect language | sample rate, allowed languages (empty for any) |

**Fetching.** A separate call that the app makes. It puts one folder per model in the cache folder. The proxy is given explicitly or not used.

**Session.** For live use: one listening stretch or one spoken reply, with its own worker thread and bounded queues. `push` copies its input and returns at once. If the queue is full it takes nothing and returns `WOULD_BLOCK`. If the app reads slowly, the worker waits; nothing is dropped.

**Ending.** The caller ends things. Leaving a loop neither cancels nor closes. Wrappers with a garbage collector release an unclosed object with a warning.

**Interrupting.** When the user talks over the app, cancel the speech session and open a new one for the next reply. The model stays loaded.

**Audio.** In: mono f32 or i16 at any sample rate. Out: mono f32 at the model's rate, 24 kHz for both v1 models.

**Text for speech.** Accepted in pieces, so LLM output can be piped straight in. Speaking starts at the first complete sentence.

### Session states

Every session uses this table. Downloads use it too, starting in Finishing because they take no input.

| State | push | finish | cancel | worker done | worker error |
|---|---|---|---|---|---|
| Open | Open, queue input | Finishing | Cancelling | not possible | Failed |
| Finishing | reject | no-op | Cancelling | Done | Failed |
| Cancelling | reject | no-op | no-op | Cancelled | Cancelled |
| Done / Cancelled / Failed | reject | no-op | no-op | not possible | not possible |

- `reject` returns `INVALID_STATE`.
- Cancelling discards queued input and unread events.
- Every session ends with exactly one of `done`, `cancelled` or `error`.
- Freeing works in any state: it cancels, waits for the worker, then releases.

### Events

| From | Event | Data |
|---|---|---|
| Listening | `speech_start` | Time. The cue to stop talking |
| Listening | `partial` | Words that may still change; replaces the last partial |
| Listening | `commit` | Final words with times |
| Listening | `end_of_turn` | Time and, when the model gives one, probability |
| Cleanup | `text` | The next piece of cleaned text |
| Speaking | `audio` | Samples and sample rate |
| Download | `progress` | Bytes done and total |
| All | `warning` | Code and message |
| All | `done`, `cancelled`, `error` | Error has a code and message |

Whisper sends no `partial`. Its `speech_start` and `end_of_turn` come from the shared voice detector.

In the C ABI and Rust, `error` is the final event. In the other wrappers the iterator throws or returns it.

Warning codes: `clipped_input`, `dropped_speech`, `skipped_text`, `kept_original`, `download_restarted`.

## 5. C ABI

A sketch; `crates/vocal-mage-ffi/include/vocal_mage.h` is the real one. M3 freezes it. It covers everything the wrappers need, so no wrapper needs its own logic.

```c
uint32_t vm_abi_version(void);

/* Catalogue: static data, for pickers and credits */
size_t               vm_catalogue_len(void);
const vm_model_info *vm_catalogue_get(size_t i);

/* Models: reads a folder, never downloads */
vm_status vm_model_load(const vm_model_config *cfg, vm_model **out, vm_error *error);
void      vm_model_free(vm_model *m);

/* One call, one result; these block */
vm_status vm_transcribe(const vm_model *m, const vm_stt_config *cfg, const float *pcm, size_t n,
                        vm_result **out, vm_error *error);
vm_status vm_speak(const vm_model *m, const vm_tts_config *cfg, const char *utf8, size_t n,
                   vm_result **out, vm_error *error);
void      vm_result_free(vm_result *result);

/* Sessions */
vm_status vm_stt_new  (const vm_model *m, const vm_stt_config *cfg, vm_session **out, vm_error *error);
vm_status vm_tts_new  (const vm_model *m, const vm_tts_config *cfg, vm_session **out, vm_error *error);
vm_status vm_clean_new(const vm_model *m, const vm_clean_config *cfg, vm_session **out, vm_error *error);
vm_status vm_fetch_new(const vm_fetch_config *cfg, vm_session **out, vm_error *error);
vm_status vm_fetch_dir(const vm_fetch_config *cfg, char *path, size_t cap, size_t *len, vm_error *error);

vm_status vm_push_f32 (vm_session *s, const float *pcm, size_t n, vm_error *error);
vm_status vm_push_i16 (vm_session *s, const int16_t *pcm, size_t n, vm_error *error);
vm_status vm_push_text(vm_session *s, const char *utf8, size_t n, vm_error *error);
vm_status vm_finish(vm_session *s, vm_error *error);
vm_status vm_cancel(vm_session *s, vm_error *error);
vm_status vm_next(vm_session *s, int32_t timeout_ms, const vm_event **out, vm_error *error);  /* 0 polls, -1 waits */
void      vm_session_free(vm_session *s);

/* Needs a language-detection model */
vm_status vm_detect_language(const vm_model *m, const float *pcm, size_t n, uint32_t sample_rate,
                             const char *const *allowed, size_t allowed_len,
                             char *language, size_t cap, float *probability, vm_error *error);
```

- Statuses: `OK`, `TIMEOUT`, `WOULD_BLOCK`, `END`, `INVALID_ARGUMENT`, `INVALID_STATE`, `UNSUPPORTED`, `MODEL_ERROR`, `NETWORK_ERROR`, `INTERNAL`.
- Every call that can fail takes a `vm_error` to fill with a code and message. It is required. There is no last-error global.
- `vm_next` returns `END` once the final event has been read.
- Input is copied. An event is borrowed until the next `vm_next` or free on that session.
- Different threads may push, finish, cancel and read. Only one reads at a time, and free must not race another call.
- Config structs start with `struct_size`, so new fields don't break old callers.

### Wrappers

| Target | Built with | Feels like | Ships as |
|---|---|---|---|
| Rust | Core crates directly | Blocking iterator | crates.io |
| Node + Bun | One Node-API addon | `for await` | npm, prebuilt |
| Python | cffi | Iterator and async iterator | PyPI wheels |
| Go | cgo | `Next(ctx)` | Go module plus library archive |
| Browser (v1.1) | WASM in a Web Worker | `for await` | npm |

The rules every wrapper follows are in `bindings/EXPLICIT.md`.

Loading and waiting must never block the Node event loop or hold Python's GIL.

## 6. v1.0 targets

**Platforms:** Linux x86_64 and arm64, macOS Apple Silicon, Windows x86_64.
**Hardware floor:** 4 cores with AVX2, or Apple Silicon. No GPU.

These numbers are proposals until M0 measures them on a 4-core laptop. They apply to TinyASR and Pocket TTS.

| Measure | Target |
|---|---|
| Speech to first partial | 500 ms or less |
| First audio after a complete first sentence | 300 ms or less |
| Cancel to the last audio event | 100 ms or less |
| Speech to text, live | 5x real time or better |
| Text to speech | 2x real time or better |
| Listening and speaking together | No audio gaps |
| Accuracy | Within 1 point of TinyASR's published FLEURS word error rate |
| 1-hour live session | Flat memory |

## 7. Milestones

A checked item is in the code. It does not mean section 6 has been measured or anything published.

### v1.0: native apps

**M0. Prove the engines**
- [x] One Rust program that listens with TinyASR and speaks with Pocket TTS and Phonon
- [x] Check that the published `ptts` crate loads Pocket TTS; Kyutai's own binary uses a fork
- [x] Run Whisper on Candle
- [ ] If Whisper is too slow on the hardware floor, compare whisper.cpp as an optional feature
- [x] Get `speech_start` from the voice detector
- [ ] Measure section 6, and memory per model and session
- [ ] Listen to all seven languages with cleared voices
- [x] Build on every v1.0 platform, and compile the engines to WASM

*Done when targets are confirmed and every risk in section 8 has an answer or an owner.*

**M1. Listen and speak**
- [x] Workspace, tests and CI on all platforms, including a WASM compile check
- [x] Sessions, state table, queues, cancel
- [x] TinyASR: resampling, events, context phrases, language detection
- [x] Pocket TTS and Phonon: incremental text, streaming, voices

*Done when a Rust app can hold an interruptible conversation.*

**M2. Many models, one API**
- [x] Catalogue with capabilities, licenses and credits
- [x] Whisper
- [x] Downloads: pinned revision, SHA-256, resume, progress, cancel, cache folder and proxy given by the caller
- [x] CI license check for crates, weights and voices

*Done when changing a model ID is all it takes to switch, and a clean machine can fetch and run any v1.0 model.*

**M3. C ABI**
- [x] Everything in section 5, a header checked against the Rust side, ownership docs
- [x] C test program under address and thread sanitizers
- [x] CI check that blocks breaking changes

*Done when a C program can download, listen, speak and interrupt.*

**M4. Wrappers**
- [x] Node + Bun, Python, Go
- [x] One shared behaviour suite, run against all of them

*Done when each passes the suite, and only Go needs a C compiler to install.*

**M5. Release 1.0**
- [ ] Example GUI apps: Electron voice assistant, Tauri dictation, PySide read-aloud (written, but not yet moved to the explicit API)
- [x] Docs: quickstart per package, choosing a model, echo cancellation, credits
- [ ] Section 6 met on real laptops
- [ ] Publish. `vocal-mage` was free on crates.io, npm and PyPI on 2026-12-30

*Done when all packages are published and the C ABI is frozen for 1.x.*

### v1.1: browser
- [x] TinyASR and Phonon 31M, both of which already run in WASM
- [ ] Trial Pocket TTS's small English models
- [x] Web Worker, on one thread
- [ ] Threads when the page allows them
- [x] Same events and async iterator as the Node package

*Done when the conversation example runs in current Chrome, Firefox and Safari with no server.*

### v1.2: clean dictation

Unfinished, and off by default: it is behind the `cleanup` Cargo feature and no catalogue model uses it. Known problems:

- Concurrent cleanup sessions wait on each other without fairness.
- An unbroken string longer than a chunk is not split.
- Facts can be lost on long input.

- [ ] Compare cleanup models by size, speed and how often they change meaning
- [ ] Cleanup session: text in, cleaned text out, same states and events
- [ ] Dictation example with a raw/clean switch

*Done when one model passes on the hardware floor. If none does, it ships with a stated higher requirement or waits.*

### Later, not promised
- Packages for .NET, Flutter, Swift and Kotlin; iOS and Android builds
- ONNX engine, then Parakeet, KittenTTS or Kokoro. The last two need a phonemizer that isn't GPL
- GPU builds
- Echo cancellation
- Wispr Flow cloud engine, if its API reopens

## 8. Risks

| Risk | Plan |
|---|---|
| **TinyASR license.** Moved from GPL to Apache-2.0 on 2026-12-29. Upstream issue #143 asks whether three outside contributors agreed | Watch for the maintainer's answer. Must be settled before we publish |
| **TinyASR packaging.** crates.io 0.1.0 is still GPL, the git repo carries about 1.3 GB of weights, and crates.io rejects git dependencies | Vendor source from commit `c2e03f2`. At release, use a new upstream crate or publish the vendored source inside ours |
| **`ptts` changes often** | Pin the exact version, keep it inside one engine module |
| **Whisper on Candle may be slow** | Measured in M0, with whisper.cpp as the fallback |
| **CPU support.** Kyutai's Rust port picks int8 kernels at compile time | Build for AVX2, return a clear error on older CPUs |
| **Voices.** Native-sounding Italian, Spanish, German and Portuguese presets are unconfirmed | Use cleared voices, judge accents in M0, find replacements if needed |
| **Mixed model licenses.** Pocket TTS needs credit | Credits come from the catalogue, ready for an About screen |

## 9. Not planned

Voice cloning, audio file decoding, speaker identification, translation, a shared background service, telemetry.

## 10. Sources

- TinyASR: https://github.com/dkaraush/tinyasr, https://huggingface.co/TelegramMessenger/TinyASR
- Whisper: https://github.com/openai/whisper, https://huggingface.co/ggerganov/whisper.cpp, https://github.com/huggingface/candle
- Pocket TTS: https://github.com/kyutai-labs/pocket-tts, https://huggingface.co/kyutai/pocket-tts-without-voice-cloning
- `ptts` and Phonon: https://github.com/gradium-ai/xn-ptts, https://huggingface.co/gradium/phonon-31m-en
- Voice licenses: https://huggingface.co/kyutai/tts-voices
- Parakeet: https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3
- Wispr Flow: https://api-docs.wisprflow.ai/, https://wisprflow.ai/canto-2
- Cleanup models: https://huggingface.co/hpal007/utter-dictation-cleanup-GGUF, https://huggingface.co/herald-dictation/herald-cleanup-1.7B-GGUF
