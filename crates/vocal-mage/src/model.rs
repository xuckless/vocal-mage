use crate::catalogue::{self, ModelInfo};
use crate::engines::{self, Engine};
use crate::{Error, ErrorCode, Result, Session};
use std::path::Path;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub struct ListenOptions {
    pub language: String,
    /// Of the audio the caller pushes. Any rate; it is resampled inside.
    pub sample_rate: u32,
    /// Names and terms to favour. Ignored by models without the capability.
    pub context: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct SpeakOptions {
    pub language: String,
    /// A [`catalogue::Voice::id`]. `None`: the model's first voice.
    pub voice: Option<String>,
}

#[derive(Clone, Debug)]
pub struct CleanOptions {
    pub language: String,
}

/// A loaded model. Cheap to clone; sessions keep it alive.
#[derive(Clone)]
pub struct Model {
    info: &'static ModelInfo,
    engine: Arc<dyn Engine>,
}

impl Model {
    /// Load catalogue model `id` from the folder holding its files. Blocks while reading; never uses the network.
    pub fn load(id: &str, dir: impl AsRef<Path>) -> Result<Self> {
        let info = catalogue::find(id)
            .ok_or_else(|| Error::new(ErrorCode::InvalidArgument, format!("unknown model {id:?}")))?;
        Ok(Self { info, engine: engines::load(info, dir.as_ref())? })
    }

    pub fn info(&self) -> &'static ModelInfo {
        self.info
    }

    pub fn listen(&self, options: &ListenOptions) -> Result<Session> {
        Ok(Session::spawn(self.engine.clone().listen(options)?))
    }

    pub fn speak(&self, options: &SpeakOptions) -> Result<Session> {
        Ok(Session::spawn(self.engine.clone().speak(options)?))
    }

    pub fn clean(&self, options: &CleanOptions) -> Result<Session> {
        Ok(Session::spawn(self.engine.clone().clean(options)?))
    }

    /// The most likely language among `allowed` (empty: any) and its probability; `None` when nobody speaks.
    pub fn detect_language(&self, pcm: &[f32], sample_rate: u32, allowed: &[&str]) -> Result<Option<(String, f32)>> {
        self.engine.detect_language(pcm, sample_rate, allowed)
    }
}
