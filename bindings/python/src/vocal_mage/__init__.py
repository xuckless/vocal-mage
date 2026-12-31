"""On-device speech to text and text to speech."""

from ._api import Model, ModelInfo, Session, Voice, catalogue, fetch_model, load_model
from ._events import (
    Audio,
    Cancelled,
    Commit,
    Done,
    EndOfTurn,
    Event,
    Partial,
    Progress,
    Speech,
    SpeechStart,
    Text,
    Transcription,
    WarningEvent,
    Word,
)
from ._ffi import VocalMageError

__all__ = [
    "Audio",
    "Cancelled",
    "Commit",
    "Done",
    "EndOfTurn",
    "Event",
    "Model",
    "ModelInfo",
    "Partial",
    "Progress",
    "Session",
    "Speech",
    "SpeechStart",
    "Text",
    "Transcription",
    "VocalMageError",
    "Voice",
    "WarningEvent",
    "Word",
    "catalogue",
    "fetch_model",
    "load_model",
]
