"""The C library, and the few things needed to call it safely."""

from __future__ import annotations

import contextlib
import os
import re
import sys
import threading
import warnings
import weakref
from collections.abc import Callable, Iterator
from pathlib import Path
from typing import Any

from cffi import FFI

_PACKAGE = Path(__file__).resolve().parent
_BUNDLED_HEADER = _PACKAGE / "vocal_mage.h"
# A wheel carries a copy of the header; a source checkout reads the original, so the two cannot drift.
HEADER = (
    _BUNDLED_HEADER
    if _BUNDLED_HEADER.exists()
    else _PACKAGE.parents[3] / "crates/vocal-mage-ffi/include/vocal_mage.h"
)
_LIBRARY = {"win32": "vocal_mage.dll", "darwin": "libvocal_mage.dylib"}.get(sys.platform, "libvocal_mage.so")


def _cdef(header: str) -> str:
    """The header without what cffi cannot parse."""
    header = re.sub(r"#ifdef __cplusplus.*?#endif", "", header, flags=re.DOTALL)
    header = re.sub(r"^[ \t]*#(?!define VM_ABI_VERSION).*$", "", header, flags=re.MULTILINE)
    return header.replace("VM_API ", "")


ffi = FFI()
ffi.cdef(_cdef(HEADER.read_text(encoding="utf-8")))
# Only ever the copy inside the package: no search path or environment variable can swap it.
lib: Any = ffi.dlopen(str(_PACKAGE / _LIBRARY))
if lib.vm_abi_version() != lib.VM_ABI_VERSION:
    raise ImportError(f"vocal-mage library has ABI {lib.vm_abi_version()}, expected {lib.VM_ABI_VERSION}")

CODES: dict[int, str] = {
    lib.VM_WOULD_BLOCK: "would_block",
    lib.VM_INVALID_ARGUMENT: "invalid_argument",
    lib.VM_INVALID_STATE: "invalid_state",
    lib.VM_UNSUPPORTED: "unsupported",
    lib.VM_MODEL_ERROR: "model_error",
    lib.VM_NETWORK_ERROR: "network_error",
    lib.VM_INTERNAL: "internal",
}


class VocalMageError(Exception):
    """`code` is one of would_block, invalid_argument, invalid_state, unsupported, model_error, network_error,
    internal."""

    def __init__(self, code: str, message: str) -> None:
        super().__init__(message)
        self.code = code
        self.message = message


def invalid(message: str) -> VocalMageError:
    return VocalMageError("invalid_argument", message)


def string(pointer: Any) -> str:
    # A message cut short may end inside a character: show the bytes rather than fail or hide them.
    return "" if pointer == ffi.NULL else ffi.string(pointer).decode("utf-8", "backslashreplace")


def call(function: Callable[..., int], *args: Any) -> int:
    """Call a fallible C function, raising what it reports. Returns VM_OK, VM_TIMEOUT or VM_END."""
    error = ffi.new("vm_error *")
    status = function(*args, error)
    if status < lib.VM_OK or status == lib.VM_WOULD_BLOCK:
        raise VocalMageError(CODES[status], string(error.message))
    return status


def new(kind: str, make: Callable[..., int], *args: Any) -> Any:
    out = ffi.new(f"{kind} **")
    call(make, *args, out)
    return out[0]


def c_string(name: str, value: Any) -> Any:
    if not isinstance(value, str):
        raise invalid(f"{name} must be a str")
    return ffi.new("char[]", value.encode())


def c_strings(name: str, values: Any) -> tuple[Any, list[Any]]:
    """A C array of strings, and the strings that must stay alive while it is read."""
    if not isinstance(values, (list, tuple)):
        raise invalid(f"{name} must be a list or tuple of str")
    items = [c_string(name, value) for value in values]
    return (ffi.new("char *[]", items) if items else ffi.NULL), items


def config(kind: str, **fields: Any) -> tuple[Any, list[Any]]:
    """A config struct, and the values that must stay alive while it is read. A wrong type names its field."""
    struct = ffi.new(f"{kind} *", {"struct_size": ffi.sizeof(kind)})
    alive = []
    for name, value in fields.items():
        if isinstance(value, (str, os.PathLike)):
            value = ffi.new("char[]", os.fsdecode(value).encode())
        try:
            setattr(struct, name, value)
        except (TypeError, OverflowError) as error:
            raise invalid(f"{name}: {error}") from None
        alive.append(value)
    return struct, alive


def _collected(free: Callable[[Any], None], pointer: Any, kind: str) -> None:
    free(pointer)
    warnings.warn(f"unclosed vocal-mage {kind}: call close() or use a with statement", ResourceWarning, stacklevel=2)


class Handle:
    """A C object, freed once it is closed and no call is using it."""

    def __init__(self, pointer: Any, free: Callable[[Any], None], kind: str) -> None:
        self._pointer = pointer
        self._free = free
        self._collector = weakref.finalize(self, _collected, free, pointer, kind)
        # At exit a daemon thread may still be inside a call; the process takes the memory back anyway.
        self._collector.atexit = False
        self._open = True
        self._users = 0
        self._lock = threading.Lock()

    @contextlib.contextmanager
    def use(self) -> Iterator[Any]:
        with self._lock:
            if not self._open:
                raise VocalMageError("invalid_state", "the object is closed")
            self._users += 1
        try:
            yield self._pointer
        finally:
            self._release()

    def close(self, before: Callable[[Any], object] = lambda pointer: None) -> None:
        """Run `before` on the object, then free it as soon as no call is using it. Closing again does nothing."""
        with self._lock:
            if not self._open:
                return
            self._open = False
            self._users += 1
        try:
            before(self._pointer)
        finally:
            self._release()

    def _release(self) -> None:
        with self._lock:
            self._users -= 1
            idle = not self._open and self._users == 0
        if idle and self._collector.detach():
            self._free(self._pointer)
