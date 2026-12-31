# The explicit API

Every wrapper follows this. The C contract is `crates/vocal-mage-ffi/include/vocal_mage.h`.

1. **Functions first.** `transcribe(audio, options)` returns `{ words, warnings }`. `synthesize(text, options)` returns `{ samples, sampleRate, warnings }`. They call `vm_transcribe` and `vm_speak`. Sessions are for live use.
2. **No defaults.** Every option is required. A missing, unknown or wrongly typed option is `invalid_argument`, naming it. "None" is written out: an empty context list, a null proxy.
3. **No hidden work.** Loading never downloads. `fetchModel({ id, cacheDir, proxy, onProgress })` is its own call and returns the model's folder. `loadModel({ id, dir, threads })` only reads it. No environment variables, no logging, no global state.
4. **Nothing is quiet.** A session that fails makes the iterator throw (or return) the error; it is never just another event. Warnings are `warning` events with `code` and `message`, and a list on one-call results.
5. **The caller ends things.** Leaving a loop does not cancel or close. Call `cancel()` or `close()`, or use the language's scope statement. An object collected without `close()` is released with a visible warning (`ResourceWarning`, `process.emitWarning`, a line on standard error).

| Call | Options, all required |
|---|---|
| `fetchModel` | `id`, `cacheDir`, `proxy` (or null), `onProgress` (or null) |
| `loadModel` | `id`, `dir`, `threads` |
| `listen`, `transcribe` | `language`, `sampleRate`, `context` |
| `speak`, `synthesize` | `language`, `voice`, `seed` |
| `clean` | `language` |
| `detectLanguage` | `sampleRate`, `allowed` (empty for any) |

Warning codes: `clipped_input`, `dropped_speech`, `skipped_text`, `kept_original`, `download_restarted`.
