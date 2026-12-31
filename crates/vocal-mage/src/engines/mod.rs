//! One module per engine. To add one: a module implementing [`Engine`], an [`EngineKind`], and a row in [`load`].

use crate::catalogue::{EngineKind, File, ModelInfo};
use crate::task::Task;
use crate::{CleanOptions, Error, ErrorCode, ListenOptions, Result, SpeakOptions};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[cfg(feature = "cleanup")]
mod cleanup;
#[cfg(feature = "ptts")]
mod ptts;
#[cfg(feature = "tinyasr")]
mod tinyasr;
#[cfg(feature = "tinyasr")]
mod tinylid;
#[cfg(feature = "whisper")]
mod whisper;

/// Where a model's files are.
pub(crate) enum Files {
    Folder(PathBuf),
    /// Contents by [`crate::catalogue::File::path`]; browsers have no folders.
    Memory(HashMap<String, Vec<u8>>),
}

fn refused(file: &File, why: &str) -> Error {
    Error::new(ErrorCode::Model, format!("{}: {why}: fetch the model again", file.path))
}

#[allow(dead_code)] // Unused when every engine is compiled out.
impl Files {
    fn read(&self, name: &str) -> Result<Vec<u8>> {
        let missing = |why: String| Error::new(ErrorCode::Model, format!("{name}: {why}"));
        match self {
            Files::Folder(dir) => {
                std::fs::read(dir.join(name)).map_err(|e| missing(format!("{e} in {}", dir.display())))
            }
            Files::Memory(files) => files.get(name).cloned().ok_or_else(|| missing("not given".into())),
        }
    }

    /// Every file the catalogue lists must be there and be the one listed. A parser given damaged bytes can take the
    /// whole process down, so none is.
    pub fn check(&self, info: &ModelInfo) -> Result<()> {
        for file in &info.files {
            let found = match self {
                Files::Folder(dir) => std::fs::metadata(dir.join(&file.path)).map(|found| found.len()),
                Files::Memory(files) => match files.get(&file.path) {
                    Some(bytes) => Ok(bytes.len() as u64),
                    None => Err(std::io::ErrorKind::NotFound.into()),
                },
            };
            let wrong = match found {
                Err(error) => error.to_string(),
                // The catalogue knows only the packed size of these.
                Ok(size) if size == file.size || file.gzip && size > 0 => continue,
                Ok(size) => format!("{size} bytes, not {}", file.size),
            };
            return Err(refused(file, &wrong));
        }
        // In memory the caller has checked them, as the browser package does.
        let Files::Folder(dir) = self else { return Ok(()) };
        for file in info.files.iter().filter(|file| !file.gzip) {
            let mut hasher = Sha256::new();
            std::fs::File::open(dir.join(&file.path))
                .and_then(|mut found| std::io::copy(&mut found, &mut hasher))
                .map_err(|error| refused(file, &error.to_string()))?;
            if format!("{:x}", hasher.finalize()) != file.sha256 {
                return Err(refused(file, "its checksum is wrong"));
            }
        }
        Ok(())
    }

    /// For engines that only load from disk.
    fn folder(&self) -> Result<&Path> {
        match self {
            Files::Folder(dir) => Ok(dir),
            Files::Memory(_) => unsupported("load from memory"),
        }
    }
}

fn unsupported<T>(what: &str) -> Result<T> {
    Err(Error::new(ErrorCode::Unsupported, format!("this model cannot {what}")))
}

/// A loaded model, shared by its sessions. Engines implement only what they can do.
pub(crate) trait Engine: Send + Sync {
    fn listen(self: Arc<Self>, _options: &ListenOptions) -> Result<Box<dyn Task>> {
        unsupported("listen")
    }
    fn speak(self: Arc<Self>, _options: &SpeakOptions) -> Result<Box<dyn Task>> {
        unsupported("speak")
    }
    fn clean(self: Arc<Self>, _options: &CleanOptions) -> Result<Box<dyn Task>> {
        unsupported("clean text")
    }
    fn detect_language(&self, _pcm: &[f32], _rate: u32, _allowed: &[&str]) -> Result<Option<(String, f32)>> {
        unsupported("detect languages")
    }
}

pub(crate) fn load(info: &'static ModelInfo, files: &Files, threads: usize) -> Result<Arc<dyn Engine>> {
    match info.engine {
        #[cfg(feature = "tinyasr")]
        EngineKind::TinyAsr => tinyasr::load(files, threads),
        #[cfg(feature = "tinyasr")]
        EngineKind::TinyLid => tinylid::load(files, threads),
        #[cfg(feature = "whisper")]
        EngineKind::Whisper => whisper::load(files.folder()?, threads),
        #[cfg(feature = "ptts")]
        EngineKind::Phonon => ptts::load_phonon(info, files, threads),
        #[cfg(feature = "ptts")]
        EngineKind::PocketTts => ptts::load_pocket(info, files, threads),
        #[cfg(feature = "cleanup")]
        EngineKind::Cleanup => cleanup::load(info, files.folder()?, threads),
        #[allow(unreachable_patterns)] // Reached when an engine is compiled out.
        _ => Err(Error::new(ErrorCode::Unsupported, format!("{} is not in this build", info.name))),
    }
}
