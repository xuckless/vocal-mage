//! One module per engine. To add one: a module implementing [`Engine`], an [`EngineKind`], and a row in [`load`].

use crate::catalogue::{EngineKind, ModelInfo};
use crate::task::Task;
use crate::{CleanOptions, Error, ErrorCode, ListenOptions, Result, SpeakOptions};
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
