"""Events and results, copied out of the library so they stay valid."""

from __future__ import annotations

from array import array
from collections.abc import Callable
from dataclasses import dataclass
from typing import Any, Union

from ._ffi import ffi, lib, string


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
class WarningEvent:
    """Something short of a failure that changed the result."""

    code: str
    """clipped_input, dropped_speech, skipped_text, kept_original or download_restarted."""
    message: str


@dataclass(frozen=True)
class Done:
    pass


@dataclass(frozen=True)
class Cancelled:
    pass


@dataclass(frozen=True)
class Transcription:
    words: tuple[Word, ...]
    warnings: tuple[WarningEvent, ...]


@dataclass(frozen=True)
class Speech:
    samples: array[float]
    """Mono float32."""
    sample_rate: int
    warnings: tuple[WarningEvent, ...]


Event = Union[
    SpeechStart, Partial, Commit, EndOfTurn, Audio, Text, Progress, WarningEvent, Done, Cancelled
]
FINAL = (Done, Cancelled)

_WARNINGS = {
    lib.VM_WARNING_CLIPPED_INPUT: "clipped_input",
    lib.VM_WARNING_DROPPED_SPEECH: "dropped_speech",
    lib.VM_WARNING_SKIPPED_TEXT: "skipped_text",
    lib.VM_WARNING_KEPT_ORIGINAL: "kept_original",
    lib.VM_WARNING_DOWNLOAD_RESTARTED: "download_restarted",
}


def _words(source: Any) -> tuple[Word, ...]:
    words = (source.words[i] for i in range(source.words_len))
    return tuple(Word(string(w.text), w.start, w.end, bool(w.join)) for w in words)


def _samples(source: Any) -> array[float]:
    samples = array("f")
    if source.samples_len:
        samples.frombytes(ffi.buffer(source.samples, source.samples_len * ffi.sizeof("float")))
    return samples


_READERS: dict[int, Callable[[Any], Event]] = {
    lib.VM_EVENT_SPEECH_START: lambda e: SpeechStart(e.time),
    lib.VM_EVENT_PARTIAL: lambda e: Partial(_words(e)),
    lib.VM_EVENT_COMMIT: lambda e: Commit(_words(e)),
    lib.VM_EVENT_END_OF_TURN: lambda e: EndOfTurn(e.time, None if e.probability < 0 else e.probability),
    lib.VM_EVENT_AUDIO: lambda e: Audio(_samples(e), e.sample_rate),
    lib.VM_EVENT_TEXT: lambda e: Text(string(e.text)),
    lib.VM_EVENT_PROGRESS: lambda e: Progress(e.bytes_done, e.bytes_total),
    lib.VM_EVENT_WARNING: lambda e: WarningEvent(_WARNINGS[e.warning], string(e.text)),
    lib.VM_EVENT_DONE: lambda e: Done(),
    lib.VM_EVENT_CANCELLED: lambda e: Cancelled(),
}


def read_event(event: Any) -> Event:
    """Not for VM_EVENT_ERROR, which is raised rather than returned."""
    return _READERS[event.type](event)


def _warnings(result: Any) -> tuple[WarningEvent, ...]:
    rows = (result.warnings[i] for i in range(result.warnings_len))
    return tuple(WarningEvent(_WARNINGS[w.code], string(w.message)) for w in rows)


def read_transcription(result: Any) -> Transcription:
    return Transcription(_words(result), _warnings(result))


def read_speech(result: Any) -> Speech:
    return Speech(_samples(result), result.sample_rate, _warnings(result))
