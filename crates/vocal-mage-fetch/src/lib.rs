//! Downloads for catalogue models. The only code in the project that uses the network.
#![forbid(unsafe_code)]

mod download;
#[cfg(test)]
mod tests;

use download::FetchTask;
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};
use vocal_mage::{Error, ErrorCode, Result, Session, catalogue};

#[derive(Clone, Debug)]
pub struct FetchOptions {
    pub model: String,
    /// Holds one folder per model. `None`: [`default_cache_dir`].
    pub cache_dir: Option<PathBuf>,
}

/// The per-user cache folder: `<user cache>/vocal-mage/models`. The `VOCAL_MAGE_CACHE` variable replaces it whole.
pub fn default_cache_dir() -> Result<PathBuf> {
    cache_dir(std::env::consts::OS, |name| std::env::var_os(name))
}

fn cache_dir(os: &str, env: impl Fn(&str) -> Option<OsString>) -> Result<PathBuf> {
    let set = |name: &str| env(name).filter(|value| !value.is_empty()).map(PathBuf::from);
    if let Some(dir) = set("VOCAL_MAGE_CACHE") {
        return Ok(dir);
    }
    // (variable, folder below it), first one set wins. A relative value is ignored, as the XDG rules ask.
    let homes: &[(&str, &str)] = match os {
        "macos" => &[("HOME", "Library/Caches")],
        "windows" => &[("LOCALAPPDATA", "")],
        _ => &[("XDG_CACHE_HOME", ""), ("HOME", ".cache")],
    };
    homes
        .iter()
        .find_map(|(name, below)| {
            let root = set(name).filter(|root| root.is_absolute())?;
            Some(root.join(below).join("vocal-mage").join("models"))
        })
        .ok_or_else(|| Error::new(ErrorCode::InvalidArgument, "no user cache folder: set VOCAL_MAGE_CACHE"))
}

/// Whether `path`, joined to a folder, stays inside it on every OS.
fn stays_inside(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(['\\', ':'])
        && Path::new(path).components().all(|part| matches!(part, Component::Normal(_)))
}

/// Where a model lives once fetched; pass it to `Model::load`.
pub fn model_dir(options: &FetchOptions) -> Result<PathBuf> {
    if !stays_inside(&options.model) {
        return Err(Error::new(ErrorCode::InvalidArgument, format!("not a model id: {:?}", options.model)));
    }
    Ok(match &options.cache_dir {
        Some(dir) => dir.clone(),
        None => default_cache_dir()?,
    }
    .join(&options.model))
}

/// Download what is missing. Emits `Progress`, then a final event.
///
/// A file counts as present when the note written beside it after verification still matches the catalogue checksum
/// and the file's size; nothing is rehashed. A partial download is resumed. Proxies come from `HTTPS_PROXY`,
/// `ALL_PROXY` and `NO_PROXY`, and on Windows from the system settings.
pub fn fetch(options: &FetchOptions) -> Result<Session> {
    let info = catalogue::find(&options.model)
        .ok_or_else(|| Error::new(ErrorCode::InvalidArgument, format!("unknown model {:?}", options.model)))?;
    let task = FetchTask::new(model_dir(options)?, info.files.clone())?;
    Ok(Session::spawn(Box::new(task)))
}
