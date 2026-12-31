//! Reading what the caller passed. Every failure here is `InvalidArgument`.

use crate::types::{vm_clean_config, vm_fetch_config, vm_model_config, vm_stt_config, vm_tts_config};
use std::ffi::{CStr, c_char};
use std::mem::{MaybeUninit, offset_of};
use std::{ptr, slice};
use vocal_mage::{Error, ErrorCode, Result};

pub fn invalid(message: impl Into<String>) -> Error {
    Error::new(ErrorCode::InvalidArgument, message)
}

/// The object behind a handle.
///
/// # Safety
/// `ptr` is NULL or a live handle that outlives `'a`.
pub unsafe fn object<'a, T>(ptr: *const T, what: &str) -> Result<&'a T> {
    // SAFETY: the caller's handle is NULL or live, and only ever borrowed shared until freed.
    unsafe { ptr.as_ref() }.ok_or_else(|| invalid(format!("{what} is NULL")))
}

/// # Safety
/// `ptr` is NULL or a NUL-terminated string that outlives `'a`.
pub unsafe fn text<'a>(ptr: *const c_char, what: &str) -> Result<&'a str> {
    if ptr.is_null() {
        return Err(invalid(format!("{what} is NULL")));
    }
    // SAFETY: not NULL, so the caller says it is NUL-terminated.
    unsafe { CStr::from_ptr(ptr) }.to_str().map_err(|_| invalid(format!("{what} is not UTF-8")))
}

/// # Safety
/// As [`text`].
pub unsafe fn optional_text<'a>(ptr: *const c_char, what: &str) -> Result<Option<&'a str>> {
    // SAFETY: passed on from the caller.
    (!ptr.is_null()).then(|| unsafe { text(ptr, what) }).transpose()
}

/// # Safety
/// `ptr` is NULL or points to `len` readable values that outlive `'a`.
pub unsafe fn list<'a, T>(ptr: *const T, len: usize, what: &str) -> Result<&'a [T]> {
    if len == 0 {
        return Ok(&[]);
    }
    if ptr.is_null() {
        return Err(invalid(format!("{what} is NULL")));
    }
    if len > isize::MAX as usize / size_of::<T>() {
        return Err(invalid(format!("{what} is longer than memory")));
    }
    // SAFETY: not NULL, a size that fits in memory, and the caller says that many values are there.
    Ok(unsafe { slice::from_raw_parts(ptr, len) })
}

/// # Safety
/// `ptr` is NULL or points to `len` pointers, each NULL or a NUL-terminated string, all of which outlive `'a`.
pub unsafe fn texts<'a>(ptr: *const *const c_char, len: usize, what: &str) -> Result<Vec<&'a str>> {
    // SAFETY: passed on from the caller.
    unsafe { list(ptr, len, what) }?
        .iter()
        // SAFETY: passed on from the caller.
        .map(|&item| unsafe { text(item, what) })
        .collect()
}

/// Copy `value` and a NUL into the caller's buffer.
///
/// # Safety
/// `out` is NULL or points to `cap` writable bytes.
pub unsafe fn write_text(value: &str, out: *mut c_char, cap: usize) -> Result<()> {
    if out.is_null() || cap <= value.len() {
        return Err(invalid(format!("the buffer is too small for {} bytes and a NUL", value.len())));
    }
    // SAFETY: `out` holds `cap > len` bytes, and cannot overlap a string of ours.
    unsafe {
        ptr::copy_nonoverlapping(value.as_ptr().cast::<c_char>(), out, value.len());
        out.add(value.len()).write(0);
    }
    Ok(())
}

/// Larger than any config will ever be, so a wild `struct_size` is caught before it is read.
const MAX_SIZE: usize = 4096;

/// A config struct of the header.
///
/// # Safety
/// It starts with `struct_size: usize`, and all zero bytes are a valid value.
pub unsafe trait Config {
    /// Its size in the first version of the ABI. Appending a field does not change this.
    const FIRST_SIZE: usize;
}

/// The end of a struct's last first-version field.
macro_rules! config {
    ($($name:ident ends with $last:ident: $type:ty,)*) => {$(
        // SAFETY: `repr(C)`, `struct_size` first, and only integers and raw pointers.
        unsafe impl Config for $name {
            const FIRST_SIZE: usize = (offset_of!($name, $last) + size_of::<$type>()).next_multiple_of(align_of::<$name>());
        }
    )*};
}

config! {
    vm_model_config ends with threads: u32,
    vm_stt_config ends with context_len: usize,
    vm_tts_config ends with seed: u64,
    vm_clean_config ends with language: *const c_char,
    vm_fetch_config ends with proxy: *const c_char,
}

/// The caller's config in this version's layout. A shorter one is padded with zeros. A longer one comes from a later
/// version: whatever it sets that this version does not know is an error, never passed over.
///
/// # Safety
/// `ptr` is NULL or an aligned struct whose first `struct_size` bytes are readable.
pub unsafe fn config<T: Config>(ptr: *const T) -> Result<T> {
    if ptr.is_null() {
        return Err(invalid("config is NULL"));
    }
    // SAFETY: not NULL, and every config starts with its `struct_size`.
    let size = unsafe { ptr.cast::<usize>().read() };
    if size < T::FIRST_SIZE {
        return Err(invalid(format!("struct_size is {size}, less than {}", T::FIRST_SIZE)));
    }
    if size > MAX_SIZE {
        return Err(invalid(format!("struct_size is {size}, more than any config")));
    }
    // SAFETY: the caller's struct holds `size` bytes.
    let mut unknown = (size_of::<T>()..size).map(|at| unsafe { ptr.cast::<u8>().add(at).read() });
    if unknown.any(|byte| byte != 0) {
        return Err(invalid("the config sets a field that this version of the library does not know"));
    }
    let mut out = MaybeUninit::<T>::zeroed();
    // SAFETY: the caller's struct holds `size` bytes and ours `size_of::<T>()`; no more than the smaller is copied.
    unsafe {
        ptr::copy_nonoverlapping(ptr.cast::<u8>(), out.as_mut_ptr().cast::<u8>(), size.min(size_of::<T>()));
    }
    // SAFETY: `Config` promises that zeros, and any integer or pointer copied over them, are a valid value.
    Ok(unsafe { out.assume_init() })
}
