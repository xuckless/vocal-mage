"""On-device speech to text and text to speech."""

from ._api import Model, ModelInfo, Session, Voice, catalogue, load_model
from ._events import (
    Audio,
    Cancelled,
    Commit,
    Done,
    EndOfTurn,
    ErrorEvent,
    Event,
    Partial,
    Progress,
    SpeechStart,
    Text,
    Word,
)
from ._ffi import VocalMageError

__all__ = [
    "Audio",
    "Cancelled",
    "Commit",
    "Done",
    "EndOfTurn",
    "ErrorEvent",
    "Event",
    "Model",
    "ModelInfo",
    "Partial",
    "Progress",
    "Session",
    "SpeechStart",
    "Text",
    "VocalMageError",
    "Voice",
    "Word",
    "catalogue",
    "load_model",
]
