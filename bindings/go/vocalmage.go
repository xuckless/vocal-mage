// Package vocalmage is on-device speech to text and text to speech, over the vocal-mage C library.
//
// Nothing is implicit: every option is required, loading never downloads, every failure and warning reaches the
// caller, and the caller closes what it opens.
package vocalmage

/*
#cgo CFLAGS: -I${SRCDIR}
#cgo !vocalmage_pkgconfig LDFLAGS: -lvocal_mage
#cgo vocalmage_pkgconfig pkg-config: vocal_mage
#include <stdlib.h>
#include "vocal_mage.h"
*/
import "C"

import (
	"fmt"
	"os"
	"runtime"
	"strings"
	"sync"
	"unsafe"
)

// ABIVersion is the C ABI version this package was built against.
const ABIVersion = C.VM_ABI_VERSION

// LibraryABIVersion is the C ABI version of the linked library.
func LibraryABIVersion() uint32 { return uint32(C.vm_abi_version()) }

// Code classifies an [Error].
type Code string

const (
	CodeWouldBlock      Code = "would_block"
	CodeInvalidArgument Code = "invalid_argument"
	CodeInvalidState    Code = "invalid_state"
	CodeUnsupported     Code = "unsupported"
	CodeModelError      Code = "model_error"
	CodeNetworkError    Code = "network_error"
	CodeInternal        Code = "internal"
)

var codes = map[C.vm_status]Code{
	C.VM_WOULD_BLOCK:      CodeWouldBlock,
	C.VM_INVALID_ARGUMENT: CodeInvalidArgument,
	C.VM_INVALID_STATE:    CodeInvalidState,
	C.VM_UNSUPPORTED:      CodeUnsupported,
	C.VM_MODEL_ERROR:      CodeModelError,
	C.VM_NETWORK_ERROR:    CodeNetworkError,
	C.VM_INTERNAL:         CodeInternal,
}

// Error is every failure of the library. Match it with errors.Is and the Err values below.
type Error struct {
	Code    Code
	Message string
}

func (e *Error) Error() string { return "vocalmage: " + string(e.Code) + ": " + e.Message }

// Is matches any Error with the same code.
func (e *Error) Is(target error) bool {
	t, ok := target.(*Error)
	return ok && t.Code == e.Code
}

var (
	ErrWouldBlock      = &Error{CodeWouldBlock, "the input queue is full"}
	ErrInvalidArgument = &Error{CodeInvalidArgument, "invalid argument"}
	ErrInvalidState    = &Error{CodeInvalidState, "invalid state"}
	ErrUnsupported     = &Error{CodeUnsupported, "unsupported by this model"}
	ErrModel           = &Error{CodeModelError, "model error"}
	ErrNetwork         = &Error{CodeNetworkError, "network error"}
	ErrInternal        = &Error{CodeInternal, "internal error"}
)

func newError(status C.vm_status, message string) *Error {
	code, ok := codes[status]
	if !ok {
		code = CodeInternal
	}
	return &Error{code, message}
}

func invalid(message string) *Error { return &Error{CodeInvalidArgument, message} }

type field struct{ name, value string }

// required rejects a string that says nothing, or that C would silently cut short.
func required(fields ...field) error {
	for _, f := range fields {
		if f.value == "" {
			return invalid(f.name + " is empty")
		}
		if strings.ContainsRune(f.value, 0) {
			return invalid(f.name + " holds a NUL byte")
		}
	}
	return nil
}

// listed requires a list to be written out, even when empty.
func listed(name string, items []string) error {
	if items == nil {
		return invalid(name + " is nil: write []string{} for none")
	}
	for _, item := range items {
		if err := required(field{name, item}); err != nil {
			return err
		}
	}
	return nil
}

// check runs one library call.
func check(call func(*C.vm_error) C.vm_status) error {
	var failure C.vm_error
	switch status := call(&failure); status {
	case C.VM_OK, C.VM_TIMEOUT, C.VM_END:
		return nil
	default:
		return newError(status, C.GoString(&failure.message[0]))
	}
}

// handle owns a C object. Calls share the lock and freeing takes it alone, so a free never races a call.
type handle struct {
	mu      sync.RWMutex
	ptr     unsafe.Pointer // nil once closed
	free    func(unsafe.Pointer)
	cleanup runtime.Cleanup
}

func newHandle(what string, ptr unsafe.Pointer, free func(unsafe.Pointer)) *handle {
	h := &handle{ptr: ptr, free: free}
	h.cleanup = runtime.AddCleanup(h, func(p unsafe.Pointer) {
		fmt.Fprintf(os.Stderr, "vocalmage: a %s was collected without Close; releasing it\n", what)
		// Freeing may wait for a worker, which must not hold up other cleanups.
		go free(p)
	}, ptr)
	return h
}

func (h *handle) use(call func(unsafe.Pointer, *C.vm_error) C.vm_status) error {
	h.mu.RLock()
	defer h.mu.RUnlock()
	if h.ptr == nil {
		return &Error{CodeInvalidState, "already closed"}
	}
	return check(func(failure *C.vm_error) C.vm_status { return call(h.ptr, failure) })
}

func (h *handle) close() {
	h.mu.Lock()
	defer h.mu.Unlock()
	if h.ptr == nil {
		return
	}
	h.cleanup.Stop()
	h.free(h.ptr)
	h.ptr = nil
}

// arena collects the C memory of one call's arguments.
type arena []unsafe.Pointer

func (a *arena) string(s string) *C.char {
	c := C.CString(s)
	*a = append(*a, unsafe.Pointer(c))
	return c
}

func (a *arena) strings(items []string) (**C.char, C.size_t) {
	if len(items) == 0 {
		return nil, 0
	}
	p := C.malloc(C.size_t(len(items)) * C.size_t(unsafe.Sizeof((*C.char)(nil))))
	*a = append(*a, p)
	array := unsafe.Slice((**C.char)(p), len(items))
	for i, item := range items {
		array[i] = a.string(item)
	}
	return (**C.char)(p), C.size_t(len(items))
}

func (a *arena) free() {
	for _, p := range *a {
		C.free(p)
	}
}
