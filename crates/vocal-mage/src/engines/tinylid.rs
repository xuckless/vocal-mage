//! Spoken language detection with tinylid. The model folder holds `tinylid.bin` and `silero_vad.onnx`.

use super::Engine;
use super::tinyasr::{broken, read, threads};
use crate::audio::Resampler;
use crate::{Error, ErrorCode, Result};
use std::path::Path;
use std::sync::Arc;
use tinyasr::lid;

struct TinyLid(lid::Model);

pub(super) fn load(dir: &Path) -> Result<Arc<dyn Engine>> {
    let mut model = lid::Model::from_bytes(&read(dir, "tinylid.bin")?).map_err(|e| broken(dir, e))?;
    model.set_vad(&read(dir, "silero_vad.onnx")?).map_err(|e| broken(dir, e))?;
    model.set_threads(threads());
    Ok(Arc::new(TinyLid(model)))
}

impl Engine for TinyLid {
    fn detect_language(&self, pcm: &[f32], rate: u32, allowed: &[&str]) -> Result<Option<(String, f32)>> {
        let known = self.0.languages();
        // Codes the model lacks are passed over, so a host can list every language it ships; a list with none it
        // has would otherwise read as "nobody speaks".
        if !allowed.is_empty() && !allowed.iter().any(|a| known.iter().any(|k| lid::allows(a, k))) {
            let choices: Vec<&str> =
                known.iter().map(String::as_str).filter(|k| !matches!(*k, "other" | "nospeech")).collect();
            let message = format!("none of {allowed:?} can be detected; this model has: {}", choices.join(", "));
            return Err(Error::new(ErrorCode::InvalidArgument, message));
        }
        let mut resampler = Resampler::new(rate)?;
        let mut audio = resampler.push(pcm);
        audio.extend(resampler.finish());
        Ok(self.0.detect(&audio, allowed))
    }
}

#[cfg(all(test, feature = "model-tests"))]
mod tests {
    use super::super::tinyasr::fixtures::{clip, model_dir};
    use super::*;

    #[test]
    fn names_the_language_spoken() {
        let engine = load(&model_dir("tinylid")).unwrap();
        for language in ["en", "fr", "de", "es", "pt", "it", "nl"] {
            for rate in [8_000, 16_000, 44_100, 48_000] {
                let found = engine.detect_language(&clip(language, rate), rate, &[]).unwrap();
                assert!(matches!(&found, Some((l, p)) if l == language && *p > 0.5), "{language} {rate}: {found:?}");
            }
        }
    }

    #[test]
    fn answers_only_from_the_allowed_languages() {
        let engine = load(&model_dir("tinylid")).unwrap();
        let german = clip("de", 16_000);
        // (name, allowed, answer)
        let rows: [(&str, &[&str], &str); 3] = [
            ("the one spoken", &["en", "de"], "de"),
            ("unknown codes are passed over", &["xx", "de", "fr"], "de"),
            ("not the one spoken", &["es"], "es"),
        ];
        for (name, allowed, want) in rows {
            let found = engine.detect_language(&german, 16_000, allowed).unwrap();
            assert_eq!(found.map(|f| f.0).as_deref(), Some(want), "{name}");
        }
        let error = engine.detect_language(&german, 16_000, &["xx", "yy"]).unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidArgument);
        assert!(error.message.contains("en, ") && !error.message.contains("other"), "{error}");
        assert_eq!(engine.detect_language(&german, 0, &[]).unwrap_err().code, ErrorCode::InvalidArgument);
    }

    #[test]
    fn nobody_speaking_is_no_language() {
        let engine = load(&model_dir("tinylid")).unwrap();
        let hum: Vec<f32> = (0..48_000 * 3).map(|i| (i as f32 * 0.0065).sin() * 0.3).collect();
        for (name, pcm) in [("nothing", Vec::new()), ("silence", vec![0.0; 48_000 * 3]), ("a 50 Hz hum", hum)] {
            assert_eq!(engine.detect_language(&pcm, 48_000, &[]).unwrap(), None, "{name}");
        }
    }
}
