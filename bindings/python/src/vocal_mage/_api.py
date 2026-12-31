"""Catalogue, models and sessions.

Every option is required and written out. A missing, unknown or wrongly typed one is `invalid_argument`.
"""

from __future__ import annotations

import asyncio
import functools
import inspect
import os
import threading
import warnings
from array import array
from collections.abc import Callable, Sequence
from dataclasses import dataclass
from typing import Any, ParamSpec, TypeVar

from ._events import (
    FINAL,
    Event,
    Progress,
    Speech,
    Transcription,
    WarningEvent,
    read_event,
    read_speech,
    read_transcription,
)
from ._ffi import CODES, Handle, VocalMageError, c_strings, call, config, ffi, invalid, lib, new, string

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

_Params = ParamSpec("_Params")
_Result = TypeVar("_Result")


def _explicit(function: Callable[_Params, _Result]) -> Callable[_Params, _Result]:
    """Report a missing or unknown option as `invalid_argument`, like any other bad one."""
    signature = inspect.signature(function)

    @functools.wraps(function)
    def checked(*args: _Params.args, **kwargs: _Params.kwargs) -> _Result:
        try:
            signature.bind(*args, **kwargs)
        except TypeError as error:
            raise invalid(f"{function.__name__}: {error}") from None
        return function(*args, **kwargs)

    return checked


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


def _view(pcm: Any) -> tuple[memoryview, str]:
    try:
        view = memoryview(pcm)
    except TypeError:
        raise invalid("pcm must be a buffer of float32 or int16") from None
    kind = view.format.lstrip("@=<")
    if view.ndim != 1 or not view.c_contiguous or kind not in _PCM:
        raise invalid("pcm must be a contiguous mono buffer of float32 or int16")
    return view, kind


def _float32(pcm: Any) -> tuple[Any, int]:
    """For the calls that take only float32: int16 is scaled to [-1, 1)."""
    view, kind = _view(pcm)
    if kind == "h":
        view = memoryview(array("f", (sample / 32768 for sample in view.tolist())))
    return ffi.from_buffer("float[]", view), len(view)


def _utf8(name: str, text: Any) -> bytes:
    if not isinstance(text, str):
        raise invalid(f"{name} must be a str")
    return text.encode()


def _stt_config(language: str, sample_rate: int, context: Sequence[str]) -> tuple[Any, Any]:
    terms, strings = c_strings("context", context)
    cfg, alive = config(
        "vm_stt_config", language=language, sample_rate=sample_rate, context=terms, context_len=len(strings)
    )
    return cfg, (alive, strings)


class Session:
    """One listening stretch or one spoken reply. Iterate it, or `async for` it, to read its events.

    A failed session raises `VocalMageError` from the iteration. Leaving a loop neither cancels nor closes: call
    `cancel()` or `close()`, or use a `with` statement.
    """

    def __init__(self, pointer: Any) -> None:
        self._handle = Handle(pointer, lib.vm_session_free, "session")
        self._reading = threading.Lock()
        self._ended = False

    def push(self, data: Any) -> None:
        """Queue text (str) or mono float32 or int16 audio (any buffer). The input is copied; never waits.

        Raises `would_block`, having taken nothing, when the queue is full: read events, then push again.
        """
        with self._handle.use() as pointer:
            if isinstance(data, str):
                utf8 = data.encode()
                call(lib.vm_push_text, pointer, utf8, len(utf8))
                return
            view, kind = _view(data)
            array_type, push = _PCM[kind]
            call(push, pointer, ffi.from_buffer(array_type, view), len(view))

    def finish(self) -> None:
        """No more input."""
        with self._handle.use() as pointer:
            call(lib.vm_finish, pointer)

    def cancel(self) -> None:
        """Discard queued input and unread events."""
        with self._handle.use() as pointer:
            call(lib.vm_cancel, pointer)

    def close(self) -> None:
        """Cancel if still running and release. A thread or task waiting for an event gets `Cancelled`."""
        self._handle.close(lambda pointer: call(lib.vm_cancel, pointer))

    def _read(self, pointer: Any, timeout_ms: int) -> Event | None:
        """The next event, or None if there is none yet. `_ended` is set once there never will be."""
        # The C side allows one reader, and an event is only valid until the next read.
        if not self._reading.acquire(blocking=timeout_ms > 0):
            return None
        try:
            out = ffi.new("vm_event **")
            status = call(lib.vm_next, pointer, timeout_ms, out)
            if status == lib.VM_TIMEOUT:
                return None
            if status == lib.VM_END:
                self._ended = True
                return None
            if out[0].type == lib.VM_EVENT_ERROR:
                self._ended = True
                raise VocalMageError(CODES[out[0].code], string(out[0].text))
            event = read_event(out[0])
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
        self._handle = Handle(pointer, lib.vm_model_free, "model")

    @_explicit
    def listen(self, *, language: str, sample_rate: int, context: Sequence[str]) -> Session:
        """Live speech to text. `context` holds names and terms to favour, empty for none."""
        cfg, _alive = _stt_config(language, sample_rate, context)
        with self._handle.use() as pointer:
            return Session(new("vm_session", lib.vm_stt_new, pointer, cfg))

    @_explicit
    def transcribe(self, *, pcm: Any, language: str, sample_rate: int, context: Sequence[str]) -> Transcription:
        """Speech to text in one call. Blocks until done."""
        cfg, _alive = _stt_config(language, sample_rate, context)
        samples, count = _float32(pcm)
        with self._handle.use() as pointer:
            result = new("vm_result", lib.vm_transcribe, pointer, cfg, samples, count)
        try:
            return read_transcription(result)
        finally:
            lib.vm_result_free(result)

    @_explicit
    def speak(self, *, language: str, voice: str, seed: int) -> Session:
        """Live text to speech."""
        cfg, _alive = config("vm_tts_config", language=language, voice=voice, seed=seed)
        with self._handle.use() as pointer:
            return Session(new("vm_session", lib.vm_tts_new, pointer, cfg))

    @_explicit
    def synthesize(self, *, text: str, language: str, voice: str, seed: int) -> Speech:
        """Text to speech in one call. Blocks until done."""
        cfg, _alive = config("vm_tts_config", language=language, voice=voice, seed=seed)
        utf8 = _utf8("text", text)
        with self._handle.use() as pointer:
            result = new("vm_result", lib.vm_speak, pointer, cfg, utf8, len(utf8))
        try:
            return read_speech(result)
        finally:
            lib.vm_result_free(result)

    @_explicit
    def clean(self, *, language: str) -> Session:
        """Turn rambling dictation into clean text."""
        cfg, _alive = config("vm_clean_config", language=language)
        with self._handle.use() as pointer:
            return Session(new("vm_session", lib.vm_clean_new, pointer, cfg))

    @_explicit
    def detect_language(self, *, pcm: Any, sample_rate: int, allowed: Sequence[str]) -> tuple[str, float] | None:
        """The spoken language and its probability, or None when nobody speaks. `allowed` is empty for any. Blocks."""
        samples, count = _float32(pcm)
        codes, strings = c_strings("allowed", allowed)
        try:
            rate = ffi.new("uint32_t *", sample_rate)[0]
        except (TypeError, OverflowError) as error:
            raise invalid(f"sample_rate: {error}") from None
        language = ffi.new("char[]", 32)
        probability = ffi.new("float *")
        with self._handle.use() as pointer:
            call(
                lib.vm_detect_language,
                pointer,
                samples,
                count,
                rate,
                codes,
                len(strings),
                language,
                len(language),
                probability,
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


@_explicit
def fetch_model(
    *,
    id: str,
    cache_dir: str | os.PathLike[str],
    proxy: str | None,
    on_progress: Callable[[int, int], object] | None,
) -> str:
    """Download what is missing of a catalogue model into `cache_dir` and return the model's folder. The only call
    that uses the network. `proxy` is "http://host:port" or None to connect directly. `on_progress` gets
    `(bytes_done, bytes_total)`. Anything that went wrong short of failing is raised through `warnings.warn`."""
    if on_progress is not None and not callable(on_progress):
        raise invalid("on_progress must be callable or None")
    cfg, _alive = config(
        "vm_fetch_config", id=id, cache_dir=cache_dir, proxy=ffi.NULL if proxy is None else proxy
    )
    with Session(new("vm_session", lib.vm_fetch_new, cfg)) as download:
        for event in download:
            match event:
                case Progress(done, total) if on_progress:
                    on_progress(done, total)
                case WarningEvent(code, message):
                    # The return value is the folder, so Python's warning channel carries these.
                    warnings.warn(f"{code}: {message}", stacklevel=3)
    path = ffi.new("char[]", _PATH_CAP)
    call(lib.vm_fetch_dir, cfg, path, _PATH_CAP, ffi.new("size_t *"))
    return string(path)


@_explicit
def load_model(*, id: str, dir: str | os.PathLike[str], threads: int) -> Model:
    """Load a catalogue model from the folder holding its files, to use at most `threads` threads at once. Never
    downloads."""
    cfg, _alive = config("vm_model_config", id=id, dir=dir, threads=threads)
    return Model(new("vm_model", lib.vm_model_load, cfg))
