//! C ABI. The contract, and every pointer's ownership and lifetime, is `include/vocal_mage.h`.
//!
//! Handles are only ever borrowed shared, so calls from different threads cannot alias. The one thing `vm_next` writes,
//! the event, sits behind its own lock beside the session.
#![deny(unsafe_op_in_unsafe_fn)]
#![allow(non_camel_case_types)]
// The safety contract of every export is the header's, not repeated on each.
#![allow(clippy::missing_safety_doc)]

mod args;
#[cfg(test)]
mod tests;
mod types;

pub use types::*;

use args::{config, invalid, list, object, optional_text, text, texts, write_text};
use std::cell::RefCell;
use std::ffi::{CString, c_char};
use std::panic::{self, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;
use std::{ptr, str};
use vocal_mage::{CleanOptions, ListenOptions, Model, Next, Result, Session, SpeakOptions};
use vocal_mage_fetch::FetchOptions;

pub struct vm_model(Model);

pub struct vm_session {
    session: Session,
    /// The last event handed out.
    event: Mutex<EventView>,
}

/// Handles are shared between threads, as the header allows.
const _: () = {
    const fn shared<T: Send + Sync>() {}
    shared::<vm_model>();
    shared::<vm_session>();
};

impl From<Session> for vm_session {
    fn from(session: Session) -> Self {
        Self { session, event: Mutex::default() }
    }
}

thread_local! {
    static LAST_ERROR: RefCell<CString> = RefCell::default();
}

fn set_last_error(message: &str) {
    // Fails only while the thread is being torn down, when nobody can ask any more.
    let _ = LAST_ERROR.try_with(|last| *last.borrow_mut() = c_string(message));
}

/// No panic crosses the boundary.
fn shield<T>(fallback: T, call: impl FnOnce() -> T) -> T {
    panic::catch_unwind(AssertUnwindSafe(call)).unwrap_or_else(|payload| {
        let cause = payload.downcast_ref::<&str>().copied().or(payload.downcast_ref::<String>().map(String::as_str));
        set_last_error(&format!("vocal-mage panicked: {}", cause.unwrap_or("unknown cause")));
        fallback
    })
}

fn status(call: impl FnOnce() -> Result<vm_status>) -> vm_status {
    shield(VM_INTERNAL, || {
        call().unwrap_or_else(|error| {
            set_last_error(&error.message);
            status_of(error.code)
        })
    })
}

/// Hand a new handle to `out`, which holds NULL if that fails.
///
/// # Safety
/// `out` is NULL or writable.
unsafe fn create<T>(out: *mut *mut T, make: impl FnOnce() -> Result<T>) -> Result<vm_status> {
    if out.is_null() {
        return Err(invalid("out is NULL"));
    }
    // SAFETY: not NULL, so writable.
    unsafe { out.write(ptr::null_mut()) };
    let handle = Box::new(make()?);
    // SAFETY: as above.
    unsafe { out.write(Box::into_raw(handle)) };
    Ok(VM_OK)
}

/// # Safety
/// `handle` is NULL or came from [`create`] and is not used again.
unsafe fn release<T>(handle: *mut T) {
    shield((), || {
        if !handle.is_null() {
            // SAFETY: `create` made it with `Box::into_raw`, and the caller gives it up.
            drop(unsafe { Box::from_raw(handle) });
        }
    });
}

/// # Safety
/// As [`config`], with its strings.
unsafe fn fetch_options(ptr: *const vm_fetch_config) -> Result<FetchOptions> {
    // SAFETY: passed on from the caller.
    let config = unsafe { config(ptr) }?;
    // SAFETY: as above.
    let (id, cache_dir) = unsafe { (text(config.id, "id")?, optional_text(config.cache_dir, "cache_dir")?) };
    Ok(FetchOptions { model: id.to_owned(), cache_dir: cache_dir.map(PathBuf::from) })
}

#[unsafe(no_mangle)]
pub extern "C" fn vm_abi_version() -> u32 {
    shield(0, || VM_ABI_VERSION)
}

#[unsafe(no_mangle)]
pub extern "C" fn vm_last_error() -> *const c_char {
    shield(c"".as_ptr(), || LAST_ERROR.try_with(|last| last.borrow().as_ptr()).unwrap_or(c"".as_ptr()))
}

#[unsafe(no_mangle)]
pub extern "C" fn vm_catalogue_len() -> usize {
    shield(0, || CATALOGUE.0.len())
}

#[unsafe(no_mangle)]
pub extern "C" fn vm_catalogue_get(i: usize) -> *const vm_model_info {
    shield(ptr::null(), || CATALOGUE.0.get(i).map_or(ptr::null(), ptr::from_ref))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vm_model_load(cfg: *const vm_model_config, out: *mut *mut vm_model) -> vm_status {
    status(|| {
        // SAFETY: the header's contract for `out`, `cfg` and the strings in it.
        unsafe {
            create(out, || {
                let config = config(cfg)?;
                Model::load(text(config.id, "id")?, text(config.dir, "dir")?).map(vm_model)
            })
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vm_model_free(model: *mut vm_model) {
    // SAFETY: the header's contract: NULL or a model not used again.
    unsafe { release(model) };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vm_stt_new(
    model: *const vm_model,
    cfg: *const vm_stt_config,
    out: *mut *mut vm_session,
) -> vm_status {
    status(|| {
        // SAFETY: the header's contract for every pointer here and in the config.
        unsafe {
            create(out, || {
                let model = object(model, "model")?;
                let config = config(cfg)?;
                let context = texts(config.context, config.context_len, "context")?;
                let options = ListenOptions {
                    language: text(config.language, "language")?.to_owned(),
                    sample_rate: config.sample_rate,
                    context: context.into_iter().map(str::to_owned).collect(),
                };
                model.0.listen(&options).map(vm_session::from)
            })
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vm_tts_new(
    model: *const vm_model,
    cfg: *const vm_tts_config,
    out: *mut *mut vm_session,
) -> vm_status {
    status(|| {
        // SAFETY: the header's contract for every pointer here and in the config.
        unsafe {
            create(out, || {
                let model = object(model, "model")?;
                let config = config(cfg)?;
                let voice = optional_text(config.voice, "voice")?;
                let options = SpeakOptions {
                    language: text(config.language, "language")?.to_owned(),
                    voice: voice.map(str::to_owned),
                };
                model.0.speak(&options).map(vm_session::from)
            })
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vm_clean_new(
    model: *const vm_model,
    cfg: *const vm_clean_config,
    out: *mut *mut vm_session,
) -> vm_status {
    status(|| {
        // SAFETY: the header's contract for every pointer here and in the config.
        unsafe {
            create(out, || {
                let model = object(model, "model")?;
                let config = config(cfg)?;
                let options = CleanOptions { language: text(config.language, "language")?.to_owned() };
                model.0.clean(&options).map(vm_session::from)
            })
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vm_fetch_new(cfg: *const vm_fetch_config, out: *mut *mut vm_session) -> vm_status {
    status(|| {
        // SAFETY: the header's contract for `out`, `cfg` and the strings in it.
        unsafe { create(out, || vocal_mage_fetch::fetch(&fetch_options(cfg)?).map(vm_session::from)) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vm_fetch_dir(
    cfg: *const vm_fetch_config,
    path: *mut c_char,
    cap: usize,
    len: *mut usize,
) -> vm_status {
    status(|| {
        // SAFETY: the header's contract for `cfg` and the strings in it.
        let options = unsafe { fetch_options(cfg) }?;
        if len.is_null() {
            return Err(invalid("len is NULL"));
        }
        let dir = vocal_mage_fetch::model_dir(&options)?;
        let dir = dir.to_str().ok_or_else(|| invalid("the cache folder's path is not UTF-8"))?;
        // SAFETY: `len` is not NULL; `path` is NULL or holds `cap` bytes.
        unsafe {
            len.write(dir.len());
            write_text(dir, path, cap)?;
        }
        Ok(VM_OK)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vm_push_f32(session: *const vm_session, pcm: *const f32, n: usize) -> vm_status {
    status(|| {
        // SAFETY: the header's contract: a live session and `n` samples.
        let (handle, pcm) = unsafe { (object(session, "session")?, list(pcm, n, "pcm")?) };
        handle.session.push_f32(pcm).map(|()| VM_OK)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vm_push_i16(session: *const vm_session, pcm: *const i16, n: usize) -> vm_status {
    status(|| {
        // SAFETY: the header's contract: a live session and `n` samples.
        let (handle, pcm) = unsafe { (object(session, "session")?, list(pcm, n, "pcm")?) };
        handle.session.push_i16(pcm).map(|()| VM_OK)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vm_push_text(session: *const vm_session, utf8: *const c_char, n: usize) -> vm_status {
    status(|| {
        // SAFETY: the header's contract: a live session and `n` bytes.
        let (handle, bytes) = unsafe { (object(session, "session")?, list(utf8.cast::<u8>(), n, "utf8")?) };
        let text = str::from_utf8(bytes).map_err(|_| invalid("the text is not UTF-8"))?;
        handle.session.push_text(text).map(|()| VM_OK)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vm_finish(session: *const vm_session) -> vm_status {
    status(|| {
        // SAFETY: the header's contract: NULL or a live session.
        let handle = unsafe { object(session, "session") }?;
        handle.session.finish().map(|()| VM_OK)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vm_cancel(session: *const vm_session) -> vm_status {
    status(|| {
        // SAFETY: the header's contract: NULL or a live session.
        let handle = unsafe { object(session, "session") }?;
        handle.session.cancel().map(|()| VM_OK)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vm_next(session: *const vm_session, timeout_ms: i32, out: *mut *const vm_event) -> vm_status {
    status(|| {
        if out.is_null() {
            return Err(invalid("out is NULL"));
        }
        // SAFETY: not NULL, so writable.
        unsafe { out.write(ptr::null()) };
        // SAFETY: the header's contract: NULL or a live session.
        let handle = unsafe { object(session, "session") }?;
        let timeout = match timeout_ms {
            -1 => None,
            ms => {
                let ms = u64::try_from(ms).map_err(|_| invalid("timeout_ms is below -1"))?;
                Some(Duration::from_millis(ms))
            }
        };
        Ok(match handle.session.next(timeout)? {
            Next::Event(event) => {
                let view = EventView::from(event);
                // Nothing panics while this is locked.
                let mut slot = handle.event.lock().unwrap();
                *slot = view;
                // SAFETY: `out` is writable. The event stays put inside the session until the next write.
                unsafe { out.write(&raw const slot.raw) };
                VM_OK
            }
            Next::TimedOut => VM_TIMEOUT,
            Next::End => VM_END,
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vm_session_free(session: *mut vm_session) {
    // SAFETY: the header's contract: NULL or a session not used again, with no other call running on it.
    unsafe { release(session) };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vm_detect_language(
    model: *const vm_model,
    pcm: *const f32,
    n: usize,
    sample_rate: u32,
    allowed: *const *const c_char,
    allowed_len: usize,
    language: *mut c_char,
    cap: usize,
    probability: *mut f32,
) -> vm_status {
    status(|| {
        if language.is_null() || cap == 0 || probability.is_null() {
            return Err(invalid("language, cap or probability is missing"));
        }
        // SAFETY: the header's contract for the model, the `n` samples and the `allowed_len` strings.
        let (model, pcm, allowed) =
            unsafe { (object(model, "model")?, list(pcm, n, "pcm")?, texts(allowed, allowed_len, "allowed")?) };
        // Nobody speaking is the empty code and 0.
        let (code, score) = model.0.detect_language(pcm, sample_rate, &allowed)?.unwrap_or_default();
        // SAFETY: `language` holds `cap` bytes and `probability` is writable.
        unsafe {
            write_text(&code, language, cap)?;
            probability.write(score);
        }
        Ok(VM_OK)
    })
}
