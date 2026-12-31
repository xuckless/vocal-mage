//! One module per engine. To add one: a module implementing [`Engine`], an [`EngineKind`], and a row in [`load`].

use crate::catalogue::{EngineKind, ModelInfo};
use crate::task::Task;
use crate::{CleanOptions, Error, ErrorCode, ListenOptions, Result, SpeakOptions};
use std::path::Path;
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

pub(crate) fn load(info: &'static ModelInfo, dir: &Path) -> Result<Arc<dyn Engine>> {
    match info.engine {
        #[cfg(feature = "tinyasr")]
        EngineKind::TinyAsr => tinyasr::load(dir),
        #[cfg(feature = "tinyasr")]
        EngineKind::TinyLid => tinylid::load(dir),
        #[cfg(feature = "whisper")]
        EngineKind::Whisper => whisper::load(dir),
        #[cfg(feature = "ptts")]
        EngineKind::Phonon => ptts::load_phonon(info, dir),
        #[cfg(feature = "ptts")]
        EngineKind::PocketTts => ptts::load_pocket(info, dir),
        #[cfg(feature = "cleanup")]
        EngineKind::Cleanup => cleanup::load(info, dir),
        #[allow(unreachable_patterns)] // Reached when an engine is compiled out.
        _ => Err(Error::new(ErrorCode::Unsupported, format!("{} is not in this build", info.name))),
    }
}
