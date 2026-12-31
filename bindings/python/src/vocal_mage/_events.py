"""Events, copied out of the library so they stay valid."""

from __future__ import annotations

from array import array
from collections.abc import Callable
from dataclasses import dataclass
from typing import Any, Union

from ._ffi import CODES, ffi, lib, string


@dataclass(frozen=True)
class Word:
    text: str
    start: float
    end: float
    join: bool
    """Written without a space before it."""


@dataclass(frozen=True)
class SpeechStart:
    time: float


@dataclass(frozen=True)
class Partial:
    words: tuple[Word, ...]


@dataclass(frozen=True)
class Commit:
    words: tuple[Word, ...]


@dataclass(frozen=True)
class EndOfTurn:
    time: float
    probability: float | None


@dataclass(frozen=True)
class Audio:
    samples: array[float]
    """Mono float32."""
    sample_rate: int


@dataclass(frozen=True)
class Text:
    text: str


@dataclass(frozen=True)
class Progress:
    bytes_done: int
    bytes_total: int


@dataclass(frozen=True)
class Done:
    pass


@dataclass(frozen=True)
class Cancelled:
    pass


@dataclass(frozen=True)
class ErrorEvent:
    code: str
    message: str


Event = Union[
    SpeechStart, Partial, Commit, EndOfTurn, Audio, Text, Progress, Done, Cancelled, ErrorEvent
]
FINAL = (Done, Cancelled, ErrorEvent)


def _words(event: Any) -> tuple[Word, ...]:
    words = (event.words[i] for i in range(event.words_len))
    return tuple(Word(string(w.text), w.start, w.end, bool(w.join)) for w in words)


def _audio(event: Any) -> Audio:
    samples = array("f")
    if event.samples_len:
        samples.frombytes(ffi.buffer(event.samples, event.samples_len * ffi.sizeof("float")))
    return Audio(samples, event.sample_rate)


_READERS: dict[int, Callable[[Any], Event]] = {
    lib.VM_EVENT_SPEECH_START: lambda e: SpeechStart(e.time),
    lib.VM_EVENT_PARTIAL: lambda e: Partial(_words(e)),
    lib.VM_EVENT_COMMIT: lambda e: Commit(_words(e)),
    lib.VM_EVENT_END_OF_TURN: lambda e: EndOfTurn(e.time, None if e.probability < 0 else e.probability),
    lib.VM_EVENT_AUDIO: _audio,
    lib.VM_EVENT_TEXT: lambda e: Text(string(e.text)),
    lib.VM_EVENT_PROGRESS: lambda e: Progress(e.bytes_done, e.bytes_total),
    lib.VM_EVENT_DONE: lambda e: Done(),
    lib.VM_EVENT_CANCELLED: lambda e: Cancelled(),
    lib.VM_EVENT_ERROR: lambda e: ErrorEvent(CODES.get(e.code, "internal"), string(e.text)),
}


def read(event: Any) -> Event:
    return _READERS[event.type](event)
