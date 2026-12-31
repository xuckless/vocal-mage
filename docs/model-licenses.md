# Model and voice licenses

Model weights are not part of this repository or its packages. They are downloaded on request and keep their own
licenses. The full list of models, voices, sources and credit texts is [THIRD_PARTY.md](../THIRD_PARTY.md), generated
from the same catalogue the library reads.

## What your app owes

| Model | License | What to do |
|---|---|---|
| TinyASR and tinylid | Apache-2.0; trained on YODAS v3 (CC BY 3.0) | Show the model's credit text |
| Whisper base, small | Apache-2.0 | Keep the license notice |
| Whisper large-v3-turbo | MIT | Keep the license notice |
| Pocket TTS | CC-BY-4.0 | Credit Kyutai |
| Phonon 31M | Apache-2.0 | Keep the license notice |
| Silero voice detector, downloaded with the speech models | MIT | Keep the license notice |

Each model and voice carries its license and credit text in the catalogue. Read them at run time and put them on your
About screen; that stays right when you change models.

## Voices

Only voices whose source states a license allowing commercial use are in the catalogue. Voices under non-commercial
terms (Expresso, EARS) and voices with no stated license are left out. Voice cloning is not offered.

Other Phonon models are CC BY-NC and are not in the catalogue.

## Before the first release

TinyASR moved from GPL to Apache-2.0 on 2026-12-29, and
[upstream issue 143](https://github.com/dkaraush/tinyasr/issues/143) asks whether three outside contributors agreed.
That must be settled before anything is published.

## Code

vocal-mage is Apache-2.0. CI rejects dependencies under licenses outside the allow list in [`deny.toml`](../deny.toml),
which has no GPL, AGPL, LGPL or non-commercial entry.
