//! Translates types between JavaScript and the core. The worker drives each task itself: there are no threads here.

use js_sys::{Array, Float32Array, Object, Reflect};
use std::collections::HashMap;
use vocal_mage::task::{Input, Step, Task};
use vocal_mage::{Error, ErrorCode, Event, ListenOptions, Model, SpeakOptions, Warning, WarningCode, Word};
use wasm_bindgen::prelude::*;

fn object<const N: usize>(fields: [(&str, JsValue); N]) -> JsValue {
    let object = Object::new();
    for (key, value) in fields {
        // Setting a property of a fresh plain object cannot fail.
        let _ = Reflect::set(&object, &key.into(), &value);
    }
    object.into()
}

/// A JavaScript `Error` carrying the `code` string every wrapper uses.
fn thrown(error: Error) -> JsValue {
    let code = match error.code {
        ErrorCode::WouldBlock => "would_block",
        ErrorCode::InvalidArgument => "invalid_argument",
        ErrorCode::InvalidState => "invalid_state",
        ErrorCode::Unsupported => "unsupported",
        ErrorCode::Model => "model_error",
        ErrorCode::Network => "network_error",
        ErrorCode::Internal => "internal",
    };
    let thrown = js_sys::Error::new(&error.message);
    let _ = Reflect::set(&thrown, &"code".into(), &code.into());
    thrown.into()
}

fn words(words: Vec<Word>) -> JsValue {
    words
        .into_iter()
        .map(|w| {
            object([("text", w.text.into()), ("start", w.start.into()), ("end", w.end.into()), ("join", w.join.into())])
        })
        .collect::<Array>()
        .into()
}

/// The files of one model, by their catalogue path.
#[wasm_bindgen]
#[derive(Default)]
pub struct Files(HashMap<String, Vec<u8>>);

#[wasm_bindgen]
impl Files {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Files {
        Files::default()
    }

    pub fn add(&mut self, path: String, data: Vec<u8>) {
        self.0.insert(path, data);
    }
}

#[wasm_bindgen]
pub struct Engine(Model);

#[wasm_bindgen]
impl Engine {
    #[wasm_bindgen(constructor)]
    pub fn new(id: &str, files: Files, threads: usize) -> Result<Engine, JsValue> {
        Model::from_files(id, files.0, threads).map(Engine).map_err(thrown)
    }

    pub fn listen(&self, language: String, sample_rate: u32, context: Vec<String>) -> Result<Session, JsValue> {
        let options = ListenOptions { language, sample_rate, context };
        self.0.listen_task(&options).map(Session).map_err(thrown)
    }

    /// `seed` arrives as a JavaScript number; the page has checked that it is a safe integer of 0 or more.
    pub fn speak(&self, language: String, voice: String, seed: f64) -> Result<Session, JsValue> {
        let options = SpeakOptions { language, voice, seed: seed as u64 };
        self.0.speak_task(&options).map(Session).map_err(thrown)
    }

    /// `{ language, probability }`, or null when nobody speaks.
    pub fn detect(&self, pcm: &[f32], sample_rate: u32, allowed: Vec<String>) -> Result<JsValue, JsValue> {
        let allowed: Vec<&str> = allowed.iter().map(String::as_str).collect();
        let found = self.0.detect_language(pcm, sample_rate, &allowed).map_err(thrown)?;
        Ok(found.map_or(JsValue::NULL, |(language, probability)| {
            object([("language", language.into()), ("probability", probability.into())])
        }))
    }
}

#[wasm_bindgen]
pub struct Session(Box<dyn Task>);

#[wasm_bindgen]
impl Session {
    #[wasm_bindgen(js_name = pushAudio)]
    pub fn push_audio(&mut self, pcm: Vec<f32>) -> Result<(), JsValue> {
        self.0.push(Input::Audio(pcm)).map_err(thrown)
    }

    #[wasm_bindgen(js_name = pushText)]
    pub fn push_text(&mut self, text: String) -> Result<(), JsValue> {
        self.0.push(Input::Text(text)).map_err(thrown)
    }

    pub fn finish(&mut self) -> Result<(), JsValue> {
        self.0.finish().map_err(thrown)
    }

    /// One short piece of work: an event, `undefined` if it worked without one, or `null` if it needs input.
    pub fn step(&mut self) -> Result<JsValue, JsValue> {
        let event = match self.0.step().map_err(thrown)? {
            Step::Working => return Ok(JsValue::UNDEFINED),
            Step::Idle => return Ok(JsValue::NULL),
            Step::Done => Event::Done,
            Step::Event(event) => event,
        };
        Ok(match event {
            Event::SpeechStart { time } => object([("type", "speechStart".into()), ("time", time.into())]),
            Event::Partial { words: w } => object([("type", "partial".into()), ("words", words(w))]),
            Event::Commit { words: w } => object([("type", "commit".into()), ("words", words(w))]),
            Event::EndOfTurn { time, probability } => object([
                ("type", "endOfTurn".into()),
                ("time", time.into()),
                ("probability", probability.map_or(JsValue::NULL, JsValue::from)),
            ]),
            Event::Audio { samples, sample_rate } => object([
                ("type", "audio".into()),
                ("samples", Float32Array::from(samples.as_slice()).into()),
                ("sampleRate", sample_rate.into()),
            ]),
            Event::Done => object([("type", "done".into())]),
            Event::Warning(Warning { code, message }) => {
                let code = match code {
                    WarningCode::ClippedInput => "clipped_input",
                    WarningCode::DroppedSpeech => "dropped_speech",
                    WarningCode::SkippedText => "skipped_text",
                    WarningCode::KeptOriginal => "kept_original",
                    WarningCode::DownloadRestarted => "download_restarted",
                };
                object([("type", "warning".into()), ("code", code.into()), ("message", message.into())])
            }
            other => {
                let message = format!("unexpected event {other:?}");
                return Err(thrown(Error::new(ErrorCode::Internal, message)));
            }
        })
    }
}
