"""Catalogue, models and sessions."""

from __future__ import annotations

import asyncio
import contextlib
import os
import threading
from array import array
from collections.abc import Callable, Sequence
from dataclasses import dataclass
from typing import Any

from ._events import FINAL, ErrorEvent, Event, Progress, read
from ._ffi import Handle, VocalMageError, c_value, check, config, ffi, lib, new, string

# Waits are cut into slices so that Ctrl-C is seen between them.
_WAIT_SLICE_MS = 100
# Async iteration polls, so cancelling a task never leaves a thread holding an event.
_POLL_S = 0.01
_PATH_CAP = 4096

_JOBS = {
    lib.VM_JOB_LISTEN: "listen",
    lib.VM_JOB_SPEAK: "speak",
    lib.VM_JOB_DETECT_LANGUAGE: "detect_language",
    lib.VM_JOB_CLEAN: "clean",
}
_CAPABILITIES = {
    lib.VM_CAP_PARTIALS: "partials",
    lib.VM_CAP_END_OF_TURN_PROBABILITY: "end_of_turn_probability",
    lib.VM_CAP_CONTEXT: "context",
}
# Buffer format of the samples: C array type and push function.
_PCM = {"f": ("float[]", lib.vm_push_f32), "h": ("int16_t[]", lib.vm_push_i16)}


@dataclass(frozen=True)
class Voice:
    id: str
    name: str
    language: str
    license: str
    credit: str


@dataclass(frozen=True)
class ModelInfo:
    id: str
    name: str
    job: str
    """listen, speak, detect_language or clean."""
    capabilities: frozenset[str]
    """Of partials, end_of_turn_probability and context."""
    languages: tuple[str, ...]
    tested_languages: tuple[str, ...]
    voices: tuple[Voice, ...]
    license: str
    credit: str
    source: str
    download_size: int


def catalogue() -> tuple[ModelInfo, ...]:
    """The models this library knows."""
    rows = (lib.vm_catalogue_get(i) for i in range(lib.vm_catalogue_len()))
    return tuple(
        ModelInfo(
            id=string(m.id),
            name=string(m.name),
            job=_JOBS[m.job],
            capabilities=frozenset(name for bit, name in _CAPABILITIES.items() if m.capabilities & bit),
            languages=tuple(string(m.languages[i]) for i in range(m.languages_len)),
            tested_languages=tuple(string(m.tested_languages[i]) for i in range(m.tested_languages_len)),
            voices=tuple(
                Voice(string(v.id), string(v.name), string(v.language), string(v.license), string(v.credit))
                for v in (m.voices[i] for i in range(m.voices_len))
            ),
            license=string(m.license),
            credit=string(m.credit),
            source=string(m.source),
            download_size=m.download_size,
        )
        for m in rows
    )


def _samples(pcm: Any) -> memoryview:
    view = memoryview(pcm)
    if view.ndim != 1 or not view.c_contiguous or view.format.lstrip("@=<") not in _PCM:
        raise VocalMageError("invalid_argument", "audio must be a contiguous mono buffer of float32 or int16")
    return view


class Session:
    """One listening stretch or one spoken reply. Iterate it, or `async for` it, to read its events."""

    def __init__(self, pointer: Any) -> None:
        self._handle = Handle(pointer, lib.vm_session_free)
        self._reading = threading.Lock()
        self._ended = False

    def push(self, data: Any) -> None:
        """Queue text (str) or mono float32 or int16 audio (any buffer). The input is copied; never waits.

        Raises `would_block`, having taken nothing, when the queue is full: read events, then push again.
        """
        with self._handle.use() as pointer:
            if isinstance(data, str):
                utf8 = data.encode()
                check(lib.vm_push_text(pointer, utf8, len(utf8)))
                return
            view = _samples(data)
            kind, push = _PCM[view.format.lstrip("@=<")]
            check(push(pointer, ffi.from_buffer(kind, view), len(view)))

    def finish(self) -> None:
        """No more input."""
        with self._handle.use() as pointer:
            check(lib.vm_finish(pointer))

    def cancel(self) -> None:
        with self._handle.use() as pointer:
            check(lib.vm_cancel(pointer))

    def close(self) -> None:
        """Cancel if still running and release. A thread or task waiting for an event gets `Cancelled`."""
        with contextlib.suppress(VocalMageError):  # closed already
            self.cancel()
        self._handle.close()

    def _read(self, pointer: Any, timeout_ms: int) -> Event | None:
        """The next event, or None if there is none yet. `_ended` is set once there never will be."""
        # The C side allows one reader, and an event is only valid until the next read.
        if not self._reading.acquire(blocking=timeout_ms > 0):
            return None
        try:
            out = ffi.new("vm_event **")
            status = lib.vm_next(pointer, timeout_ms, out)
            if status == lib.VM_TIMEOUT:
                return None
            if status == lib.VM_END:
                self._ended = True
                return None
            check(status)
            event = read(out[0])
            self._ended = isinstance(event, FINAL)
            return event
        finally:
            self._reading.release()

    def __iter__(self) -> Session:
        return self

    def __next__(self) -> Event:
        if not self._ended:
            with self._handle.use() as pointer:
                while not self._ended:
                    if event := self._read(pointer, _WAIT_SLICE_MS):
                        return event
        raise StopIteration

    def __aiter__(self) -> Session:
        return self

    async def __anext__(self) -> Event:
        if not self._ended:
            with self._handle.use() as pointer:
                delay = 0.0
                while not self._ended:
                    # Sleep before reading: a task cancelled here has not taken an event yet.
                    await asyncio.sleep(delay)
                    if event := self._read(pointer, 0):
                        return event
                    delay = _POLL_S
        raise StopAsyncIteration

    def __enter__(self) -> Session:
        return self

    def __exit__(self, *exc: object) -> None:
        self.close()


class Model:
    """A loaded model, shared by any number of sessions. Get one from `load_model`."""

    def __init__(self, pointer: Any) -> None:
        self._handle = Handle(pointer, lib.vm_model_free)

    def listen(self, language: str, sample_rate: int, context: Sequence[str] = ()) -> Session:
        """Speech to text. `context` holds names and terms to favour."""
        terms = [c_value(term) for term in context]
        cfg, _alive = config(
            "vm_stt_config",
            language=language,
            sample_rate=sample_rate,
            context=ffi.new("char *[]", terms) if terms else None,
            context_len=len(terms),
        )
        with self._handle.use() as pointer:
            return Session(new("vm_session", lib.vm_stt_new, pointer, cfg))

    def speak(self, language: str, voice: str | None = None) -> Session:
        """Text to speech. Without a voice, the model's first."""
        cfg, _alive = config("vm_tts_config", language=language, voice=voice)
        with self._handle.use() as pointer:
            return Session(new("vm_session", lib.vm_tts_new, pointer, cfg))

    def clean(self, language: str) -> Session:
        """Turn rambling dictation into clean text."""
        cfg, _alive = config("vm_clean_config", language=language)
        with self._handle.use() as pointer:
            return Session(new("vm_session", lib.vm_clean_new, pointer, cfg))

    def detect_language(self, pcm: Any, sample_rate: int, allowed: Sequence[str] = ()) -> tuple[str, float] | None:
        """The spoken language and its probability, or None when nobody speaks. Blocks."""
        view = _samples(pcm)
        if view.format.lstrip("@=<") == "h":
            view = memoryview(array("f", (sample / 32768 for sample in view.tolist())))
        codes = [c_value(code) for code in allowed]
        language = ffi.new("char[]", 32)
        probability = ffi.new("float *")
        with self._handle.use() as pointer:
            check(
                lib.vm_detect_language(
                    pointer,
                    ffi.from_buffer("float[]", view),
                    len(view),
                    sample_rate,
                    ffi.new("char *[]", codes) if codes else ffi.NULL,
                    len(codes),
                    language,
                    len(language),
                    probability,
                )
            )
        code = string(language)
        return (code, probability[0]) if code else None

    def close(self) -> None:
        """Release the model. Sessions already open keep working."""
        self._handle.close()

    def __enter__(self) -> Model:
        return self

    def __exit__(self, *exc: object) -> None:
        self.close()


def load_model(
    id: str,
    dir: str | os.PathLike[str] | None = None,
    cache_dir: str | os.PathLike[str] | None = None,
    on_progress: Callable[[int, int], object] | None = None,
) -> Model:
    """Load a catalogue model from `dir`. Without `dir`, first download what is missing into `cache_dir`
    (by default a per-user folder), calling `on_progress(bytes_done, bytes_total)`."""
    if dir is None:
        fetch, _alive = config("vm_fetch_config", id=id, cache_dir=cache_dir)
        with Session(new("vm_session", lib.vm_fetch_new, fetch)) as download:
            for event in download:
                match event:
                    case Progress(done, total) if on_progress:
                        on_progress(done, total)
                    case ErrorEvent(code, message):
                        raise VocalMageError(code, message)
        path = ffi.new("char[]", _PATH_CAP)
        check(lib.vm_fetch_dir(fetch, path, _PATH_CAP, ffi.new("size_t *")))
        dir = string(path)
    cfg, _alive = config("vm_model_config", id=id, dir=dir)
    return Model(new("vm_model", lib.vm_model_load, cfg))
