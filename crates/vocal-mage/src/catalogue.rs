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

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    /// Licenses that allow commercial use and can sit beside Apache-2.0.
    const LICENSES: [&str; 4] = ["Apache-2.0", "MIT", "CC-BY-4.0", "CC0-1.0"];
    const FORBIDDEN_VOICES: [&str; 6] = ["cosette", "jean", "giovanni", "lola", "juergen", "rafael"];
    /// Primary subtags any model may name (ISO 639).
    const LANGUAGES: &str = "af am ar as az ba be bg bn bo br bs ca cs cy da de el en es et eu fa fi fo fr gl gu ha haw \
        he hi hr ht hu hy id is it ja jw ka kk km kn ko ku ky la lb ln lo lt lv mg mi mk ml mn mr ms mt my ne nl nn no \
        oc or pa pl ps pt ro ru sa sd si sk sl sn so sq sr su sv sw ta te tg th tk tl tr tt uk ur uz vi yi yo yue zh";
    const PROMISED: [&str; 7] = ["en", "fr", "de", "es", "pt", "it", "nl"];

    fn pinned(url: &str, kind: &str) -> bool {
        url.strip_prefix("https://huggingface.co/")
            .and_then(|rest| rest.split_once(&format!("/{kind}/")))
            .is_some_and(|(_, rest)| is_hex(rest.split('/').next().unwrap(), 40))
    }

    fn is_hex(text: &str, len: usize) -> bool {
        text.len() == len && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    }

    fn known(code: &str) -> bool {
        let primary = code.split(['-', '_']).next().unwrap();
        LANGUAGES.split_whitespace().any(|l| l == primary)
    }

    /// The fixed folder layout, voices aside.
    fn layout(m: &ModelInfo) -> &'static [&'static str] {
        match m.engine {
            EngineKind::TinyAsr => &["model.tzf", "silero_vad.onnx"],
            EngineKind::TinyLid => &["tinylid.bin", "silero_vad.onnx"],
            EngineKind::Whisper => &["config.json", "tokenizer.json", "model.safetensors", "silero_vad.onnx"],
            EngineKind::Phonon => &["config.json", "tokenizer.json", "model.q8.gguf"],
            EngineKind::PocketTts => &["model.safetensors", "tokenizer.json"],
            EngineKind::Cleanup => &[],
        }
    }

    type Rule = (&'static str, fn(&ModelInfo) -> bool);

    const RULES: &[Rule] = &[
        ("license allows commercial use", |m| LICENSES.contains(&m.license.as_str())),
        ("credit is given", |m| !m.credit.is_empty()),
        ("source is pinned", |m| pinned(&m.source, "tree")),
        ("urls are pinned", |m| m.files.iter().all(|f| pinned(&f.url, "resolve"))),
        ("sha256 shape", |m| m.files.iter().all(|f| is_hex(&f.sha256, 64))),
        ("sizes are set", |m| m.files.iter().all(|f| f.size > 0)),
        ("paths are unique", |m| m.files.iter().map(|f| &f.path).collect::<HashSet<_>>().len() == m.files.len()),
        ("gzip matches the url", |m| m.files.iter().all(|f| f.gzip == f.url.ends_with(".gz"))),
        ("layout is complete", |m| {
            let others = m.files.iter().filter(|f| !f.path.starts_with("voices/")).map(|f| f.path.as_str());
            others.collect::<HashSet<_>>() == layout(m).iter().copied().collect()
        }),
        ("languages are known", |m| !m.languages.is_empty() && m.languages.iter().all(|l| known(l))),
        ("tested languages are promised and listed", |m| {
            m.tested_languages.iter().all(|l| PROMISED.contains(&l.as_str()) && m.languages.contains(l))
        }),
        ("only speech models have voices", |m| m.voices.is_empty() != (m.job == Job::Speak)),
        ("voices and voice files match", |m| {
            let listed: HashSet<_> = m.voices.iter().map(|v| format!("voices/{}.safetensors", v.id)).collect();
            let files = m.files.iter().filter(|f| f.path.starts_with("voices/")).map(|f| f.path.clone());
            listed.len() == m.voices.len() && files.collect::<HashSet<_>>() == listed
        }),
        ("voice licenses allow commercial use", |m| {
            m.voices.iter().all(|v| LICENSES.contains(&v.license.as_str()) && !v.credit.is_empty())
        }),
        ("voice languages are known", |m| m.voices.iter().all(|v| known(&v.language))),
        ("no forbidden voice", |m| {
            !FORBIDDEN_VOICES.iter().any(|bad| {
                m.voices.iter().any(|v| v.id == *bad) || m.files.iter().any(|f| f.url.contains(&format!("/{bad}.")))
            })
        }),
    ];

    #[test]
    fn every_row_follows_the_rules() {
        let broken: Vec<_> = models()
            .iter()
            .flat_map(|m| RULES.iter().filter(|(_, holds)| !holds(m)).map(|(rule, _)| (&m.id, *rule)))
            .collect();
        assert_eq!(broken, []);
    }

    #[test]
    fn ids_are_unique() {
        assert_eq!(models().iter().map(|m| &m.id).collect::<HashSet<_>>().len(), models().len());
    }

    #[test]
    fn the_promised_models_are_listed() {
        let count = |engine| models().iter().filter(|m| m.engine == engine).count();
        let rows = [
            ("TinyASR packs", EngineKind::TinyAsr, 38),
            ("language detector", EngineKind::TinyLid, 1),
            ("Whisper sizes", EngineKind::Whisper, 3),
            ("Pocket TTS languages", EngineKind::PocketTts, 7),
            ("Phonon", EngineKind::Phonon, 1),
            ("cleanup, decided later", EngineKind::Cleanup, 0),
        ];
        for (name, engine, expected) in rows {
            assert_eq!(count(engine), expected, "{name}");
        }
    }

    #[test]
    fn every_promised_language_can_listen_and_speak() {
        for language in PROMISED {
            for job in [Job::Listen, Job::Speak] {
                let tested = models().iter().any(|m| m.job == job && m.tested_languages.iter().any(|l| l == language));
                assert!(tested, "{language} {job:?}");
            }
        }
    }

    #[test]
    fn a_language_with_a_native_voice_leads_with_it() {
        let rows = [("pocket-tts-french", "estelle"), ("pocket-tts-dutch", "daan"), ("pocket-tts-english", "alba")];
        for (model, voice) in rows {
            assert_eq!(find(model).unwrap().voices[0].id, voice, "{model}");
        }
    }
}
