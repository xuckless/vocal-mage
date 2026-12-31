# Choosing a model

Switching models means changing an ID, and the language and voice if the new model names them differently. There is no
default model or voice: you always say which. What differs is listed in the catalogue as capabilities, so read it
instead of hard-coding model names. Loading does not download; fetch the model first.

## Speech to text

| If you need | Use | Why | Cost |
|---|---|---|---|
| Live captions, voice assistants, small apps | TinyASR | Partial words while the user talks; context phrases for names | One language per session; 32 to 42 MB per language pack, voice detector included |
| Many languages in one file, or a larger model | Whisper base, small or large-v3-turbo | About 99 languages | No partials: text arrives after each pause; 295 MB to 1.6 GB |
| To find out which language is spoken | tinylid | 78 languages | 6 MB; detects only, no transcript |

TinyASR packs cover different languages: `tinyasr-en-es-it-pt`, `tinyasr-fr-de`, `tinyasr-nl-sv-no-da-is-af` and more
in the catalogue.

## Text to speech

| If you need | Use | Why | Cost |
|---|---|---|---|
| A natural voice in several languages | Pocket TTS | 7 languages | About 250 MB per language; credit Kyutai |
| A light English-only app | Phonon 31M | Small | 76 MB; English only |

All speaking models in one process must be loaded with the same thread count.

## Languages

English, French, German, Spanish, Portuguese, Italian and Dutch are the languages both TinyASR and Pocket TTS cover.
Other languages load but are untested.

## Before you decide

Speed and memory on a 4-core laptop have not been measured yet, so try your model on the slowest machine you support.
Check [model licenses](model-licenses.md): some models require credit in your app.
