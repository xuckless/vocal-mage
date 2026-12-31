# Choosing a model

Switching models means changing an ID. What differs is listed in the catalogue as capabilities, so read it instead of
hard-coding model names.

## Speech to text

| If you need | Use | Why | Cost |
|---|---|---|---|
| Live captions, voice assistants, small apps | TinyASR (default) | Partial words while the user talks; context phrases for names | One language per session; 30-38 MB per pack plus a 2 MB voice detector |
| Many languages in one file, or a larger model | Whisper base, small or large-v3-turbo | About 99 languages | No partials: text arrives after each pause; 59 to 574 MB upstream |
| To find out which language is spoken | tinylid | 78 languages | 4 MB; detects only, no transcript |

TinyASR packs cover different languages: `tinyasr-en-es-it-pt`, `tinyasr-fr-de`, `tinyasr-nl-sv-no-da-is-af` and more
in the catalogue.

## Text to speech

| If you need | Use | Why | Cost |
|---|---|---|---|
| A natural voice in several languages | Pocket TTS (default) | 7 languages | About 220 MB per language, plus voices; credit Kyutai |
| A light English-only app | Phonon 31M | Small | 64.5 MB plus voices; English only |

## Languages

English, French, German, Spanish, Portuguese, Italian and Dutch are the languages both TinyASR and Pocket TTS cover.
Other languages load but are untested.

## Before you decide

Speed and memory on a 4-core laptop have not been measured yet, so try your model on the slowest machine you support.
Check [model licenses](model-licenses.md): some models require credit in your app.
