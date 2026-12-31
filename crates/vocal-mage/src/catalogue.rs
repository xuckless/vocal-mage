//! Every model the library knows, as data. Pickers, loading, downloads and credits all read it.
//!
//! To add a model, add a row through `scripts/catalogue.py`; do not special-case it in code.

use serde::Deserialize;
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Job {
    Listen,
    Speak,
    DetectLanguage,
    Clean,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineKind {
    TinyAsr,
    TinyLid,
    Whisper,
    Phonon,
    PocketTts,
    Cleanup,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Capabilities {
    pub partials: bool,
    pub end_of_turn_probability: bool,
    pub context_phrases: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct File {
    /// Relative to the model's own folder.
    pub path: String,
    /// Pinned to an upstream revision.
    pub url: String,
    /// Of the bytes at `url`.
    pub sha256: String,
    /// Bytes at `url`.
    pub size: u64,
    /// The download is gzipped; `path` holds the unpacked file.
    #[serde(default)]
    pub gzip: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Voice {
    pub id: String,
    pub name: String,
    /// The language it sounds native in.
    pub language: String,
    pub license: String,
    pub credit: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelInfo {
    pub id: String,
    pub name: String,
    pub job: Job,
    pub engine: EngineKind,
    pub languages: Vec<String>,
    /// The languages covered by our tests.
    pub tested_languages: Vec<String>,
    #[serde(default)]
    pub capabilities: Capabilities,
    #[serde(default)]
    pub voices: Vec<Voice>,
    pub license: String,
    pub credit: String,
    pub source: String,
    pub files: Vec<File>,
}

static MODELS: LazyLock<Vec<ModelInfo>> =
    LazyLock::new(|| serde_json::from_str(include_str!("catalogue.json")).expect("catalogue.json is checked by tests"));

pub fn models() -> &'static [ModelInfo] {
    &MODELS
}

pub fn find(id: &str) -> Option<&'static ModelInfo> {
    models().iter().find(|m| m.id == id)
}
