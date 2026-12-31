# Wrapper behaviour suite

Every wrapper tests the same cases.

Rows marked "yes" run only when `VOCAL_MAGE_MODELS` points at the models folder; each model is in `<folder>/<model id>`.
The clip is `crates/vocal-mage/tests/data/en.wav` (16 kHz).

| Case | Expected | Models |
|---|---|---|
| Version | Matches the header | no |
| Catalogue | Not empty; every speak model has a voice | no |
| Unknown model id | `invalid_argument` | no |
| Missing model folder | `model_error` | no |
| Any error | Has a message | no |
| Close twice | Fine | yes (needs an object) |
| Use a closed object | Error, never a crash | yes (needs an object) |
| `en.wav` in 100 ms pieces, `tinyasr-en-es-it-pt` | Expected words in the commits, one `done`, then the end | yes |
| Push after finish | `invalid_state` | yes |
| Speak "Hello there. How are you?", `phonon-31m-en` | Non-silent 24 kHz audio, then `done` | yes |
| Cancel speech | Ends with `cancelled` | yes |
| Push text to a listening session | `invalid_argument` | yes |
| Unknown language | `invalid_argument` | yes |
