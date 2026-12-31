# vocal-mage for Python

On-device speech to text and text to speech. Python 3.10 or newer.

```
pip install vocal-mage
```

Your app keeps its microphone and speakers: audio or text goes in, results come out. Every option is required; there
are no defaults and no environment variables.

## One call

```python
import vocal_mage as vm

folder = vm.fetch_model(id="tinyasr-en-es-it-pt", cache_dir="models", proxy=None, on_progress=None)

with vm.load_model(id="tinyasr-en-es-it-pt", dir=folder, threads=4) as model:
    result = model.transcribe(pcm=pcm, language="en", sample_rate=16000, context=[])
    print(" ".join(w.text for w in result.words), result.warnings)

folder = vm.fetch_model(id="phonon-31m-en", cache_dir="models", proxy=None, on_progress=None)
info = next(m for m in vm.catalogue() if m.id == "phonon-31m-en")

with vm.load_model(id=info.id, dir=folder, threads=4) as model:
    speech = model.synthesize(text="Hello there.", language="en", voice=info.voices[0].id, seed=1)
    play(speech.samples, speech.sample_rate)  # mono float32; numpy.asarray(speech.samples) works
```

`fetch_model` is the only call that uses the network. `load_model` reads a folder. `pcm` is a mono buffer of float32
or int16: `array.array`, `memoryview` or a one-dimensional numpy array.

## Live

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

Speaking is the same with `model.speak(language=..., voice=..., seed=...)`: push text, finish, and play each
`vm.Audio` event. With asyncio, use `async for event in session`.

Leaving a loop neither cancels nor closes. To interrupt, call `session.cancel()` and open a new session. The `with`
statement closes; an object collected without being closed is released with a `ResourceWarning` (Python hides these
unless you run with `-W default` or `-X dev`).

## Errors and warnings

Failures raise `vm.VocalMageError`, including from iteration when a session fails; `.code` is one of `would_block`,
`invalid_argument`, `invalid_state`, `unsupported`, `model_error`, `network_error`, `internal`. `push` raises
`would_block`, having taken nothing, when the input queue is full: read events, then push again.

Warning codes are `clipped_input`, `dropped_speech`, `skipped_text`, `kept_original` and `download_restarted`. They
arrive as `vm.WarningEvent` in sessions and in `.warnings` on one-call results; `fetch_model`, which returns only the
folder, issues them through `warnings.warn`.

## Models and credits

`vm.catalogue()` lists every model with its languages, voices, licence and credit text. Show the credits of the
models and voices you ship.

## Building from the repository

The library is only loaded from inside the package folder, so copy it there (`.dylib` on macOS, `vocal_mage.dll` on
Windows):

```
cargo build --release -p vocal-mage-ffi
cp target/release/libvocal_mage.so bindings/python/src/vocal_mage/
pip install -e "bindings/python[test]"
pytest bindings/python                 # VOCAL_MAGE_MODELS=<folder> adds the model tests
```

To build a wheel, name the library to bundle:

```
python scripts/notices.py > NOTICES.txt   # the licenses of the crates inside
VOCAL_MAGE_LIB=$PWD/target/release/libvocal_mage.so pip wheel --no-deps -w dist ./bindings/python
```

Build wheels only: an sdist cannot carry the library. On Linux, the release workflow runs
`auditwheel repair` to get the `manylinux` tag PyPI requires.
