# Wrapper behaviour suite

Every wrapper tests the same cases. The API they follow is `EXPLICIT.md`.

Rows marked "yes" run only when `VOCAL_MAGE_MODELS` points at the models folder; each model is in `<folder>/<model id>`.
The clip is `crates/vocal-mage/tests/data/en.wav` (16 kHz).

| Case | Expected | Models |
|---|---|---|
| Version | Matches the header | no |
| Catalogue | Not empty; every speak model has a voice | no |
| Unknown model id, load or fetch | `invalid_argument` | no |
| Missing model folder | `model_error` | no |
| Missing, unknown or wrongly typed option | `invalid_argument`, naming it | no |
| Any error | Has a message | no |
| Close twice | Fine | yes (needs an object) |
| Use or read a closed object | `invalid_state`, never a crash | yes (needs an object) |
| Transcribe `en.wav` in one call, `tinyasr-en-es-it-pt` | Expected words and a warnings list | yes |
| Samples outside [-1, 1] | A `clipped_input` warning | yes |
| `en.wav` in 100 ms pieces | Expected words in the commits, one `done`, then the end | yes |
| Push after finish | `invalid_state` | yes |
| Synthesize "Hello there. How are you?" in one call, `phonon-31m-en` | Non-silent 24 kHz audio | yes |
| Speak it in a session | Non-silent 24 kHz audio, then `done` | yes |
| Leave the event loop early, then read again | Not cancelled or closed; ends with `done` | yes |
| Cancel speech | Ends with `cancelled` | yes |
| Push text to a listening session | `invalid_argument` | yes |
| Unknown language | `invalid_argument` | yes |
