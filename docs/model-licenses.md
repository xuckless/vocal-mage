# Model and voice licenses

Model weights are not part of this repository or its packages. They are downloaded separately and keep their own
licenses. The catalogue records each model's license, credit text, source and pinned revision; show the credit text in
your About screen.

## Models

| Model | License | What you owe |
|---|---|---|
| [TinyASR and tinylid](https://huggingface.co/TelegramMessenger/TinyASR) | Apache-2.0 | Keep the license notice |
| [Whisper base, small](https://github.com/openai/whisper) | Apache-2.0 | Keep the license notice |
| Whisper large-v3-turbo | MIT | Keep the license notice |
| [Pocket TTS](https://huggingface.co/kyutai/pocket-tts-without-voice-cloning) | CC-BY-4.0 | Credit Kyutai |
| [Phonon 31M](https://huggingface.co/gradium/phonon-31m-en) | Apache-2.0 | Keep the license notice |

Other Phonon models are CC BY-NC and are not in the catalogue.

One open point before any release: TinyASR moved from GPL to Apache-2.0 on 2026-12-29, and
[upstream issue 143](https://github.com/dkaraush/tinyasr/issues/143) asks whether three outside contributors agreed.

## Voices

Only voices cleared for commercial use are listed. See [the voice repository](https://huggingface.co/kyutai/tts-voices).

| Voice source | License | Shipped |
|---|---|---|
| Alba MacKenna, VCTK, CML-TTS | CC BY 4.0 | Yes, with credit |
| Voice donations, Voice-Zero | CC0 | Yes |
| Phonon voices | Apache-2.0 per repository tag | After checking the model card |
| Expresso (`cosette`), EARS (`jean`) | CC BY-NC 4.0 | No |
| `giovanni`, `lola`, `juergen`, `rafael` | Not confirmed | No |

## Code

vocal-mage is Apache-2.0. CI rejects dependencies under licenses outside the allow list in
[`.github/deny.toml`](../.github/deny.toml), which has no GPL, AGPL, LGPL or non-commercial entry. Vendored TinyASR
source is Apache-2.0; see [`third_party/tinyasr`](../third_party/tinyasr/VENDORED.md).
