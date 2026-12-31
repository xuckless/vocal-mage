"""The behaviour suite every wrapper runs. Model rows need VOCAL_MAGE_MODELS."""

import asyncio
import gc
import os
import re
import threading
import time
import wave
from array import array
from pathlib import Path

import pytest

import vocal_mage as vm
from vocal_mage._ffi import HEADER, Handle, lib

MODELS = os.environ.get("VOCAL_MAGE_MODELS")
needs_models = pytest.mark.skipif(not MODELS, reason="VOCAL_MAGE_MODELS is not set")
CLIP = Path(__file__).resolve().parents[3] / "crates/vocal-mage/tests/data/en.wav"
STT = "tinyasr-en-es-it-pt"
TTS = "phonon-31m-en"
WORDS = ("thousands", "miles", "satellite")


def load(model):
    return vm.load_model(id=model, dir=Path(MODELS) / model, threads=4)


def speech():
    voice = next(m for m in vm.catalogue() if m.id == TTS).voices[0].id
    return {"language": "en", "voice": voice, "seed": 1}


def clip():
    with wave.open(str(CLIP)) as audio:
        return array("h", audio.readframes(audio.getnframes())), audio.getframerate()


def joined(words):
    return "".join(("" if w.join else " ") + w.text for w in words).lower()


def test_version_matches_the_header():
    declared = re.search(r"#define VM_ABI_VERSION (\d+)u", HEADER.read_text(encoding="utf-8"))
    assert declared and lib.vm_abi_version() == int(declared[1])


def test_catalogue():
    models = vm.catalogue()
    assert models
    assert all(m.voices for m in models if m.job == "speak")


@pytest.mark.parametrize(
    ("call", "code", "names"),
    [
        (lambda d: vm.load_model(id="no-such-model", dir=d, threads=1), "invalid_argument", "no-such-model"),
        (lambda d: vm.load_model(id=TTS, dir=d / "missing", threads=1), "model_error", ""),
        (lambda d: vm.load_model(id=TTS, dir=d), "invalid_argument", "threads"),
        (lambda d: vm.load_model(id=TTS, dir=d, threads=1, extra=1), "invalid_argument", "extra"),
        (lambda d: vm.load_model(id=TTS, dir=d, threads="4"), "invalid_argument", "threads"),
        (lambda d: vm.load_model(id=TTS, dir=None, threads=1), "invalid_argument", "dir"),
        (
            lambda d: vm.fetch_model(id="no-such-model", cache_dir=d, proxy=None, on_progress=None),
            "invalid_argument",
            "no-such-model",
        ),
    ],
    ids=[
        "unknown model id",
        "missing model folder",
        "missing option",
        "unknown option",
        "wrong type",
        "None where a value is required",
        "fetching an unknown model",
    ],
)
def test_errors_without_models(tmp_path, call, code, names):
    with pytest.raises(vm.VocalMageError) as error:
        call(tmp_path)
    assert error.value.code == code
    assert str(error.value)
    assert names in str(error.value)


def test_a_handle_is_freed_once_and_never_while_in_use():
    freed = []
    handle = Handle("pointer", freed.append, "model")
    with handle.use():
        handle.close()
        handle.close()
        assert freed == []
    assert freed == ["pointer"]
    handle.close()
    assert freed == ["pointer"]
    with pytest.raises(vm.VocalMageError) as error, handle.use():
        pass
    assert error.value.code == "invalid_state"
    assert str(error.value)


def test_a_handle_collected_unclosed_is_freed_with_a_warning():
    freed = []
    handle = Handle("pointer", freed.append, "model")
    with pytest.warns(ResourceWarning, match="unclosed"):
        del handle
        gc.collect()
    assert freed == ["pointer"]


@needs_models
def test_transcribe_live():
    pcm, rate = clip()
    events = []
    with load(STT) as model, model.listen(language="en", sample_rate=rate, context=[]) as session:
        reader = threading.Thread(target=lambda: events.extend(session))
        reader.start()
        for start in range(0, len(pcm), rate // 10):
            while True:
                try:
                    session.push(pcm[start : start + rate // 10])
                    break
                except vm.VocalMageError as error:
                    assert error.code == "would_block"
                    time.sleep(0.01)
        session.finish()
        with pytest.raises(vm.VocalMageError) as error:
            session.push(pcm[:160])
        assert error.value.code == "invalid_state"
        reader.join(60)
        assert not reader.is_alive()
        assert next(session, None) is None
    text = joined(w for e in events if isinstance(e, vm.Commit) for w in e.words)
    assert all(word in text for word in WORDS), text
    assert [e for e in events if isinstance(e, vm.Done)] == [events[-1]]


@needs_models
def test_transcribe():
    pcm, rate = clip()
    with load(STT) as model:
        result = model.transcribe(pcm=pcm, language="en", sample_rate=rate, context=[])
        loud = model.transcribe(pcm=array("f", [2.0] * rate), language="en", sample_rate=rate, context=[])
    text = joined(result.words)
    assert all(word in text for word in WORDS), text
    assert "clipped_input" in [w.code for w in loud.warnings]


@needs_models
def test_synthesize():
    with load(TTS) as model:
        result = model.synthesize(text="Hello there. How are you?", **speech())
    assert result.sample_rate == 24000
    assert max(map(abs, result.samples)) > 0.01
    assert result.warnings == ()


@needs_models
def test_speak_and_leave_a_loop():
    with load(TTS) as model, model.speak(**speech()) as session:
        session.push("Hello there. How are you?")
        session.finish()
        for first in session:
            break
        # Leaving the loop neither cancelled nor closed.
        events = [first, *session]
    audio = [e for e in events if isinstance(e, vm.Audio)]
    assert {e.sample_rate for e in audio} == {24000}
    assert max(abs(s) for e in audio for s in e.samples) > 0.01
    assert events[-1] == vm.Done()


@needs_models
def test_cancel_speech():
    with load(TTS) as model, model.speak(**speech()) as session:
        session.push("Hello there. How are you? " * 20)
        session.cancel()
        assert list(session)[-1] == vm.Cancelled()


@needs_models
def test_async_iteration_survives_a_cancelled_wait():
    async def run(session):
        # Nothing has been pushed, so this wait can only end by being cancelled.
        with pytest.raises(asyncio.TimeoutError):
            await asyncio.wait_for(session.__anext__(), 0.05)
        session.push("Hello there.")
        session.finish()
        return [event async for event in session]

    with load(TTS) as model, model.speak(**speech()) as session:
        assert asyncio.run(run(session))[-1] == vm.Done()


@needs_models
def test_close_while_another_thread_waits():
    events = []
    with load(TTS) as model:
        session = model.speak(**speech())
        reader = threading.Thread(target=lambda: events.append(next(session)))
        reader.start()
        time.sleep(0.2)
        session.close()
        reader.join(10)
    assert events == [vm.Cancelled()]


@needs_models
@pytest.mark.parametrize(
    ("language", "data", "code"),
    [("en", "hello", "invalid_argument"), ("xx", None, "invalid_argument")],
    ids=["text to a listening session", "unknown language"],
)
def test_listen_errors(language, data, code):
    with load(STT) as model, pytest.raises(vm.VocalMageError) as error:
        with model.listen(language=language, sample_rate=16000, context=[]) as session:
            session.push(data)
    assert error.value.code == code
    assert str(error.value)


@needs_models
def test_closed_objects():
    model = load(TTS)
    session = model.speak(**speech())
    model.close()
    model.close()
    session.close()
    session.close()
    uses = [
        lambda: model.speak(**speech()),
        lambda: session.push("hi"),
        session.finish,
        session.cancel,
        lambda: next(session),
    ]
    for use in uses:
        with pytest.raises(vm.VocalMageError) as error:
            use()
        assert error.value.code == "invalid_state"
        assert str(error.value)
