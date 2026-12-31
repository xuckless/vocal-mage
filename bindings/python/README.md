# vocal-mage for Python

On-device speech to text and text to speech. Python 3.10 or newer.

```
pip install vocal-mage
```

Your app keeps its microphone and speakers: audio or text goes in, events come out.

## Listen

```python
import vocal_mage as vm

model = vm.load_model("tinyasr-en-es-it-pt", on_progress=lambda done, total: print(done, "/", total))

with model.listen("en", sample_rate=48000) as session:
    # In your audio callback: session.push(pcm), a mono float32 or int16 buffer
    # (array.array, memoryview or a one-dimensional numpy array). Call session.finish() at the end.
    for event in session:
        match event:
            case vm.Partial(words):
                show_draft(words)
            case vm.Commit(words):
                append_final(words)
            case vm.ErrorEvent(code, message):
                raise RuntimeError(f"{code}: {message}")
```

## Speak

```python
voice_model = vm.load_model("phonon-31m-en")

with voice_model.speak("en") as session:
    session.push("Hello there. How are you?")
    session.finish()
    for event in session:
        if isinstance(event, vm.Audio):
            play(event.samples, event.sample_rate)  # mono float32; numpy.asarray(event.samples) works
```

With asyncio, use `async for event in session`. To interrupt, call `session.cancel()` and open a new session.

## Models and credits

`vm.catalogue()` lists every model with its languages, voices, licence and credit text. Show the credits of the
models and voices you ship. `load_model(id, dir=...)` loads from a folder of your own and never uses the network;
without `dir` it downloads what is missing into `cache_dir`.

## Errors

Failures raise `vm.VocalMageError`; `.code` is one of `would_block`, `invalid_argument`, `invalid_state`,
`unsupported`, `model_error`, `network_error`, `internal`. `push` raises `would_block`, having taken nothing, when the
input queue is full: read events, then push again.

## Building from the repository

```
cargo build --release -p vocal-mage-ffi
export VOCAL_MAGE_LIB=$PWD/target/release/libvocal_mage.so   # .dylib on macOS, vocal_mage.dll on Windows
pip install -e "bindings/python[test]"
pytest bindings/python                                       # VOCAL_MAGE_MODELS=<folder> adds the model tests
pip wheel --no-deps -w dist ./bindings/python                # bundles the library named by VOCAL_MAGE_LIB
```

Build wheels only: an sdist cannot carry the library. On Linux, run `auditwheel repair` on the wheel to get the
`manylinux` tag PyPI requires.
