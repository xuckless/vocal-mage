//! The library as an app uses it, with nothing prepared: fetch three small models, speak a text, hear it back and tell
//! its language. `just e2e` runs it.

use std::path::Path;
use vocal_mage::{Event, ListenOptions, Model, SpeakOptions};
use vocal_mage_fetch::{FetchOptions, fetch, model_dir};

const TEXT: &str = "The weather is lovely this morning. We will have lunch in the garden.";
const MAX_WORD_ERROR_RATE: f64 = 0.1;

fn load(id: &str) -> Model {
    let cache_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models");
    let options = FetchOptions { model: id.into(), cache_dir, proxy: None };
    println!("fetching {id}");
    for event in fetch(&options).unwrap().events() {
        assert!(matches!(event, Event::Progress { .. } | Event::Done), "{id}: {event:?}");
    }
    Model::load(id, model_dir(&options).unwrap(), 4).unwrap()
}

fn words(text: &str) -> Vec<String> {
    let text = text.to_lowercase();
    text.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()).map(str::to_owned).collect()
}

/// Edit distance over words, per expected word.
fn word_error_rate(expected: &[String], heard: &[String]) -> f64 {
    let mut row: Vec<usize> = (0..=heard.len()).collect();
    for (i, want) in expected.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, got) in heard.iter().enumerate() {
            let substituted = diagonal + usize::from(want != got);
            diagonal = row[j + 1];
            row[j + 1] = substituted.min(row[j] + 1).min(diagonal + 1);
        }
    }
    row[heard.len()] as f64 / expected.len() as f64
}

#[test]
#[ignore = "downloads about 110 MB"]
fn what_is_spoken_is_heard() {
    let speak = SpeakOptions { language: "en".into(), voice: "reuben".into(), seed: 1 };
    let speech = load("phonon-31m-en").synthesize(TEXT, &speak).unwrap();
    assert_eq!(speech.warnings, []);

    let listen = ListenOptions { language: "en".into(), sample_rate: speech.sample_rate, context: Vec::new() };
    let transcript = load("tinyasr-en-es-it-pt").transcribe(&speech.samples, &listen).unwrap();
    assert_eq!(transcript.warnings, []);
    let heard: Vec<String> = transcript.words.iter().flat_map(|word| words(&word.text)).collect();
    println!("said:  {TEXT}\nheard: {}", heard.join(" "));
    assert!(word_error_rate(&words(TEXT), &heard) <= MAX_WORD_ERROR_RATE);

    let found = load("tinylid").detect_language(&speech.samples, speech.sample_rate, &[]).unwrap();
    assert_eq!(found.expect("somebody speaks").0, "en");
}
