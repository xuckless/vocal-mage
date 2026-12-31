//! Downloads for catalogue models. The only code in the project that uses the network.
#![forbid(unsafe_code)]

mod download;
#[cfg(test)]
mod tests;

use download::FetchTask;
use std::path::{Component, Path, PathBuf};
use vocal_mage::{Error, ErrorCode, Result, Session, catalogue};

#[derive(Clone, Debug)]
pub struct FetchOptions {
    pub model: String,
    /// Holds one folder per model.
    pub cache_dir: PathBuf,
    /// `http://host:port`. `None` connects directly: the environment is never consulted.
    pub proxy: Option<String>,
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
    Ok(options.cache_dir.join(&options.model))
}

/// Download what is missing. Emits `Progress`, then a final event.
///
/// A file counts as present when the note written beside it after verification still matches the catalogue checksum
/// and the file's size; nothing is rehashed. A partial download is resumed. While
/// another process downloads the same model, this waits for it.
pub fn fetch(options: &FetchOptions) -> Result<Session> {
    let info = catalogue::find(&options.model)
        .ok_or_else(|| Error::new(ErrorCode::InvalidArgument, format!("unknown model {:?}", options.model)))?;
    let task = FetchTask::new(model_dir(options)?, info.files.clone(), options.proxy.as_deref())?;
    Ok(Session::spawn(Box::new(task)))
}
