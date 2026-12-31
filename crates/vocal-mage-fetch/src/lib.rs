//! Downloads for catalogue models. The only code in the project that uses the network.
#![forbid(unsafe_code)]

use std::path::PathBuf;
use vocal_mage::{Error, ErrorCode, Result, Session};

#[derive(Clone, Debug)]
pub struct FetchOptions {
    pub model: String,
    /// Holds one folder per model. `None`: [`default_cache_dir`].
    pub cache_dir: Option<PathBuf>,
}

/// The per-user cache folder: `<user cache>/vocal-mage/models`.
pub fn default_cache_dir() -> Result<PathBuf> {
    Err(Error::new(ErrorCode::Internal, "downloads are not built yet"))
}

/// Where a model lives once fetched; pass it to `Model::load`.
pub fn model_dir(options: &FetchOptions) -> Result<PathBuf> {
    Ok(match &options.cache_dir {
        Some(dir) => dir.clone(),
        None => default_cache_dir()?,
    }
    .join(&options.model))
}

/// Download what is missing. Emits `Progress`, then a final event.
pub fn fetch(_options: &FetchOptions) -> Result<Session> {
    Err(Error::new(ErrorCode::Internal, "downloads are not built yet"))
}
