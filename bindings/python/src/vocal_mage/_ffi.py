"""The C library, and the few things needed to call it safely."""

from __future__ import annotations

import contextlib
import os
import re
import sys
import threading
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
lib: Any = ffi.dlopen(os.environ.get("VOCAL_MAGE_LIB") or str(_PACKAGE / _LIBRARY))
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


def string(pointer: Any) -> str:
    return "" if pointer == ffi.NULL else ffi.string(pointer).decode("utf-8", "replace")


def check(status: int) -> None:
    if status != lib.VM_OK:
        raise VocalMageError(CODES.get(status, "internal"), string(lib.vm_last_error()))


def c_value(value: Any) -> Any:
    if value is None:
        return ffi.NULL
    if isinstance(value, (str, os.PathLike)):
        return ffi.new("char[]", os.fspath(value).encode())
    return value


def config(kind: str, **fields: Any) -> tuple[Any, dict[str, Any]]:
    """A config struct, and the values that must stay alive while it is read."""
    values = {name: c_value(value) for name, value in fields.items()}
    return ffi.new(f"{kind} *", {"struct_size": ffi.sizeof(kind), **values}), values


def new(kind: str, make: Callable[..., int], *args: Any) -> Any:
    out = ffi.new(f"{kind} **")
    check(make(*args, out))
    return out[0]


class Handle:
    """A C object, freed once it is closed and no call is using it."""

    def __init__(self, pointer: Any, free: Callable[[Any], None]) -> None:
        self._pointer = pointer
        self._free = weakref.finalize(self, free, pointer)
        # At exit a daemon thread may still be inside a call; the process takes the memory back anyway.
        self._free.atexit = False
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
            self._release(1)

    def close(self) -> None:
        with self._lock:
            self._open = False
        self._release(0)

    def _release(self, finished: int) -> None:
        with self._lock:
            self._users -= finished
            idle = not self._open and self._users == 0
        if idle:
            self._free()  # a finalizer runs only once
