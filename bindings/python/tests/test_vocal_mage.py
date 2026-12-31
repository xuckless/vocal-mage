"""The behaviour suite every wrapper runs. Model rows need VOCAL_MAGE_MODELS."""

import asyncio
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


def load(model):
    return vm.load_model(model, dir=Path(MODELS) / model)


def test_version_matches_the_header():
    declared = re.search(r"#define VM_ABI_VERSION (\d+)u", HEADER.read_text(encoding="utf-8"))
    assert declared and lib.vm_abi_version() == int(declared[1])


def test_catalogue():
    models = vm.catalogue()
    assert models
    assert all(m.voices for m in models if m.job == "speak")


@pytest.mark.parametrize(
    ("model", "code"),
    [("no-such-model", "invalid_argument"), (TTS, "model_error")],
    ids=["unknown model id", "missing model folder"],
)
def test_load_errors(tmp_path, model, code):
    with pytest.raises(vm.VocalMageError) as error:
        vm.load_model(model, dir=tmp_path / "missing")
    assert error.value.code == code
    assert str(error.value)


def test_a_handle_is_freed_once_and_never_while_in_use():
    freed = []
    handle = Handle("pointer", freed.append)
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


@needs_models
def test_transcribe():
    with wave.open(str(CLIP)) as clip:
        rate = clip.getframerate()
        pcm = array("h", clip.readframes(clip.getnframes()))
    events = []
    with load(STT) as model, model.listen("en", rate) as session:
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
    words = [w for e in events if isinstance(e, vm.Commit) for w in e.words]
    text = "".join(("" if w.join else " ") + w.text for w in words).lower()
    assert all(word in text for word in ("thousands", "miles", "satellite")), text
    assert [e for e in events if isinstance(e, vm.Done)] == [events[-1]]


@needs_models
def test_speak():
    with load(TTS) as model, model.speak("en") as session:
        session.push("Hello there. How are you?")
        session.finish()
        events = list(session)
    audio = [e for e in events if isinstance(e, vm.Audio)]
    assert {e.sample_rate for e in audio} == {24000}
    assert max(abs(s) for e in audio for s in e.samples) > 0.01
    assert events[-1] == vm.Done()


@needs_models
def test_cancel_speech():
    with load(TTS) as model, model.speak("en") as session:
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

    with load(TTS) as model, model.speak("en") as session:
        assert asyncio.run(run(session))[-1] == vm.Done()


@needs_models
def test_close_while_another_thread_waits():
    events = []
    with load(TTS) as model:
        session = model.speak("en")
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
        with model.listen(language, 16000) as session:
            session.push(data)
    assert error.value.code == code
    assert str(error.value)


@needs_models
def test_closed_objects():
    model = load(TTS)
    session = model.speak("en")
    model.close()
    model.close()
    session.close()
    session.close()
    uses = [lambda: model.speak("en"), lambda: session.push("hi"), session.finish, session.cancel, lambda: next(session)]
    for use in uses:
        with pytest.raises(vm.VocalMageError) as error:
            use()
        assert error.value.code == "invalid_state"
        assert str(error.value)
