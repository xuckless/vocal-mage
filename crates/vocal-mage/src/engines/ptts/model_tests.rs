//! Speaks with real models and checks, by transcribing the audio with TinyASR, that the words are there.
//!
//! Run with `cargo nextest run -p vocal-mage --release --features model-tests --no-capture`, which also prints speed
//! and memory; those two only mean something with nextest's process per test.

use super::*;
use std::path::Path;
use std::time::{Duration, Instant};

/// (model folder, engine, language, TinyASR folder that hears it)
type Setup = (&'static str, &'static str, &'static str, &'static str);
const PHONON: Setup = ("phonon-31m-en", "phonon", "en", "tinyasr-en-es-it-pt");
const ENGLISH: Setup = ("pocket-tts-english", "pocket_tts", "en", "tinyasr-en-es-it-pt");
const FRENCH: Setup = ("pocket-tts-french", "pocket_tts", "fr", "tinyasr-fr-de");
const GERMAN: Setup = ("pocket-tts-german", "pocket_tts", "de", "tinyasr-fr-de");
const SPANISH: Setup = ("pocket-tts-spanish", "pocket_tts", "es", "tinyasr-en-es-it-pt");
const ITALIAN: Setup = ("pocket-tts-italian", "pocket_tts", "it", "tinyasr-en-es-it-pt");
const PORTUGUESE: Setup = ("pocket-tts-portuguese", "pocket_tts", "pt", "tinyasr-en-es-it-pt");
const DUTCH: Setup = ("pocket-tts-dutch", "pocket_tts", "nl", "tinyasr-nl-sv-no-da-is-af");

/// [`difference`] stays well under this for one voice and text, and near 1 for two voices.
const SAME: f32 = 0.3;

const ENGLISH_TEXT: &str = "The weather is lovely this morning. We are going to walk down to the river, and then \
                            we will have lunch in the garden.";
const FRENCH_TEXT: &str = "Il fait très beau ce matin. Nous allons marcher jusqu'à la rivière, puis nous \
                           déjeunerons dans le jardin.";
const GERMAN_TEXT: &str = "Heute Morgen ist das Wetter sehr schön. Wir gehen zum Fluss hinunter, und dann essen \
                           wir im Garten zu Mittag.";
const SPANISH_TEXT: &str = "Hace muy buen tiempo esta mañana. Vamos a caminar hasta el río, y después comeremos \
                            en el jardín.";
const ITALIAN_TEXT: &str = "Questa mattina il tempo è molto bello. Andiamo a camminare fino al fiume, e poi \
                            pranzeremo in giardino.";
const PORTUGUESE_TEXT: &str = "O tempo está muito bonito esta manhã. Vamos caminhar até ao rio, e depois vamos \
                               almoçar no jardim.";
const DUTCH_TEXT: &str = "Het is vanochtend heel mooi weer. We gaan naar de rivier wandelen, en daarna eten we \
                          in de tuin.";

fn models() -> PathBuf {
    std::env::var_os("VOCAL_MAGE_MODELS")
        .map_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models"), PathBuf::from)
}

/// Loads a model as its catalogue row would, with `voices` listed in the row.
fn load((folder, engine, language, _): Setup, voices: &[&str]) -> Arc<dyn Engine> {
    let voices: Vec<_> = voices
        .iter()
        .map(|id| serde_json::json!({"id": id, "name": id, "language": language, "license": "", "credit": ""}))
        .collect();
    let info = serde_json::from_value(serde_json::json!({
        "id": folder, "name": folder, "job": "speak", "engine": engine, "languages": [language],
        "tested_languages": [], "voices": voices, "license": "", "credit": "", "source": "", "files": []
    }));
    let info = Box::leak(Box::new(info.unwrap()));
    crate::engines::load(info, &crate::engines::Files::Folder(models().join(folder)), 4).unwrap()
}

fn session(engine: &Arc<dyn Engine>, language: &str, voice: &str) -> Result<Box<dyn Task>> {
    engine.clone().speak(&SpeakOptions { language: language.into(), voice: voice.into(), seed: 1 })
}

/// Steps until the task wants input or is done, collecting the audio.
fn drain(task: &mut Box<dyn Task>, pcm: &mut Vec<f32>) -> Step {
    loop {
        match task.step().unwrap() {
            Step::Event(Event::Audio { samples, sample_rate }) => {
                assert_eq!(sample_rate, 24000);
                pcm.extend(samples);
            }
            Step::Working => {}
            step => return step,
        }
    }
}

fn say(engine: &Arc<dyn Engine>, language: &str, voice: &str, pieces: &[&str]) -> Vec<f32> {
    let mut task = session(engine, language, voice).unwrap();
    let mut pcm = Vec::new();
    for piece in pieces {
        task.push(Input::Text(piece.to_string())).unwrap();
        assert_eq!(drain(&mut task, &mut pcm), Step::Idle);
    }
    task.finish().unwrap();
    assert_eq!(drain(&mut task, &mut pcm), Step::Done);
    pcm
}

/// How far apart two recordings are, from 0 (the same) to about 1 (unrelated). Never exactly 0 for one voice and text:
/// sessions that run at once share the thread pool, which moves the rounding.
fn difference(a: &[f32], b: &[f32]) -> f32 {
    let at = |pcm: &[f32], i: usize| pcm.get(i).copied().unwrap_or(0.0);
    let apart: f32 = (0..a.len().max(b.len())).map(|i| (at(a, i) - at(b, i)).abs()).sum();
    apart / a.iter().chain(b).map(|s| s.abs()).sum::<f32>()
}

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(String::from)
        .collect()
}

/// Word error rate: edit distance over words, per expected word.
fn error_rate(expected: &str, heard: &str) -> f32 {
    let (expected, heard) = (words(expected), words(heard));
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
    row[heard.len()] as f32 / expected.len() as f32
}

fn transcribe(folder: &str, language: &str, pcm: &[f32]) -> String {
    let dir = models().join(folder);
    let asr = tinyasr::Models::load_file(dir.join("model.tzf"), dir.join("silero_vad.onnx")).unwrap();
    let mut transcription = tinyasr::Transcription::new(&asr, language, tinyasr::DEFAULT_BEAM).unwrap();
    // 24 kHz to 16 kHz by linear interpolation, then a second of silence to close the last sentence.
    let resampled: Vec<f32> = (0..pcm.len() * 2 / 3)
        .map(|i| {
            let at = i * 3 / 2;
            let next = pcm[(at + 1).min(pcm.len() - 1)];
            pcm[at] + (next - pcm[at]) * (i * 3 % 2) as f32 / 2.0
        })
        .collect();
    transcription.push(&resampled);
    transcription.push(&[0.0; 16000]);
    transcription.finish();
    transcription.flatten().map(|word| word.text).collect::<Vec<_>>().join(" ")
}

/// A line of `/proc/self/status` in MiB; 0 where there is none.
fn memory(field: &str) -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = status.lines().find_map(|line| line.strip_prefix(field));
    line.and_then(|rest| rest.split_whitespace().nth(1)?.parse::<u64>().ok()).unwrap_or(0) / 1024
}

/// Speaks `text` and checks the audio.
fn round_trip(setup: Setup, voice: &str, text: &str) {
    let (folder, _, language, hearing) = setup;
    let started = Instant::now();
    let engine = load(setup, &[]);
    let (loaded, model_memory) = (started.elapsed(), memory("VmRSS"));

    // The first run primes the voice; the second shows the latency of every later reply.
    for run in ["cold", "warm"] {
        let mut task = session(&engine, language, voice).unwrap();
        let started = Instant::now();
        task.push(Input::Text(text.into())).unwrap();
        task.finish().unwrap();
        let (mut pcm, mut first_audio, mut longest) = (Vec::new(), None, Duration::ZERO);
        loop {
            let before = Instant::now();
            let step = task.step().unwrap();
            longest = longest.max(before.elapsed());
            match step {
                Step::Event(Event::Audio { samples, .. }) => {
                    // One 80 ms frame a step.
                    assert_eq!(samples.len(), 1920);
                    first_audio.get_or_insert(started.elapsed());
                    pcm.extend(samples);
                }
                Step::Done => break,
                _ => {}
            }
        }
        let seconds = pcm.len() as f32 / 24000.0;
        // Cancelling takes effect between steps, so no step may hold a large part of the work. A ratio, to hold on
        // any machine.
        let total = started.elapsed();
        assert!(longest < total / 4, "one step took {longest:?} of {total:?}");
        println!(
            "{folder} {run}: load {loaded:.0?}, first audio {:.0?}, {seconds:.1} s at {:.2}x real time, longest step \
             {longest:.0?}, memory {model_memory} MiB loaded, {} MiB now, {} MiB peak, {} threads",
            first_audio.unwrap(),
            seconds / total.as_secs_f32(),
            memory("VmRSS"),
            memory("VmHWM"),
            xn::get_num_threads(),
        );

        assert!(pcm.iter().all(|s| s.is_finite() && s.abs() < 1.5));
        let loudness = (pcm.iter().map(|s| s * s).sum::<f32>() / pcm.len() as f32).sqrt();
        assert!(loudness > 0.02, "nearly silent: {loudness}");
        // Speech runs at one to five words a second.
        let count = words(text).len() as f32;
        assert!(seconds > count / 5.0 && seconds < count, "{seconds} s for {count} words");
        let heard = transcribe(hearing, language, &pcm);
        let rate = error_rate(text, &heard);
        println!("{folder} {run}: word error rate {rate:.2}: {heard}");
        assert!(rate <= 0.2, "heard {heard:?}");
    }
}

#[test]
fn phonon_speaks_english() {
    round_trip(PHONON, "reuben", ENGLISH_TEXT);
}

#[test]
fn pocket_speaks_english() {
    round_trip(ENGLISH, "alba", ENGLISH_TEXT);
}

#[test]
fn pocket_speaks_french() {
    round_trip(FRENCH, "alba", FRENCH_TEXT);
}

#[test]
fn pocket_speaks_german() {
    round_trip(GERMAN, "alba", GERMAN_TEXT);
}

#[test]
fn pocket_speaks_spanish() {
    round_trip(SPANISH, "alba", SPANISH_TEXT);
}

#[test]
fn pocket_speaks_italian() {
    round_trip(ITALIAN, "alba", ITALIAN_TEXT);
}

#[test]
fn pocket_speaks_portuguese() {
    round_trip(PORTUGUESE, "alba", PORTUGUESE_TEXT);
}

#[test]
fn pocket_speaks_dutch() {
    round_trip(DUTCH, "daan", DUTCH_TEXT);
}

#[test]
fn text_in_pieces_speaks_at_the_first_sentence() {
    let engine = load(ENGLISH, &[]);
    let mut task = session(&engine, "en", "alba").unwrap();
    let mut pcm = Vec::new();
    let push = |task: &mut Box<dyn Task>, piece: &str, pcm: &mut Vec<f32>| {
        task.push(Input::Text(piece.into())).unwrap();
        assert_eq!(drain(task, pcm), Step::Idle);
        pcm.len()
    };
    assert_eq!(push(&mut task, "Good morn", &mut pcm), 0);
    assert_eq!(push(&mut task, "ing.", &mut pcm), 0);
    let first = push(&mut task, " How ar", &mut pcm);
    assert!(first > 0, "the first sentence is complete");
    assert_eq!(push(&mut task, "e you today", &mut pcm), first);
    task.finish().unwrap();
    assert_eq!(drain(&mut task, &mut pcm), Step::Done);
    assert!(pcm.len() > first, "finish speaks the rest");
    let whole = say(&engine, "en", "alba", &["Good morning. How are you today"]);
    assert!(difference(&pcm, &whole) < SAME, "pieces change nothing");
    assert!(task.push(Input::Text("more".into())).is_err_and(|e| e.code == ErrorCode::InvalidState));
}

#[test]
fn nothing_to_say_is_silent_and_said_so() {
    // (pieces, warnings)
    let rows: [(&[&str], usize); 5] = [(&[], 0), (&[""], 0), (&[" \n\t "], 0), (&["... "], 1), (&["«»!"], 1)];
    for (setup, voice) in [(PHONON, "reuben"), (FRENCH, "alba")] {
        let engine = load(setup, &[]);
        for (pieces, expected) in rows {
            let mut task = session(&engine, setup.2, voice).unwrap();
            for piece in pieces {
                task.push(Input::Text(piece.to_string())).unwrap();
            }
            task.finish().unwrap();
            let mut warnings = 0;
            loop {
                match task.step().unwrap() {
                    Step::Event(Event::Warning(warning)) => {
                        assert_eq!(warning.code, WarningCode::SkippedText);
                        warnings += 1;
                    }
                    Step::Done => break,
                    Step::Working => {}
                    step => panic!("{} {pieces:?}: {step:?}", setup.0),
                }
            }
            assert_eq!(warnings, expected, "{} {pieces:?}", setup.0);
        }
    }
}

#[test]
fn voices_seeds_and_languages() {
    let text = "Hello there.";
    let unlisted = load(ENGLISH, &[]);
    let alba = say(&unlisted, "en", "alba", &[text]);
    assert!(difference(&alba, &say(&unlisted, "en", "alba", &[text])) < SAME, "one seed, one delivery");
    assert!(difference(&alba, &say(&unlisted, "en", "marius", &[text])) > SAME);

    let error = claim_threads(5).unwrap_err();
    assert!(error.code == ErrorCode::InvalidArgument && error.message.contains('4'), "{error}");

    // (language, voice, what the message names)
    let voices: &[&str] = &["alba", "anna", "marius"];
    for (language, voice, named) in
        [("en", "bob", voices), ("en", "", voices), ("en", "../alba", voices), ("fr", "alba", &["en"])]
    {
        let error = session(&unlisted, language, voice).err().unwrap();
        assert_eq!(error.code, ErrorCode::InvalidArgument);
        // A downloaded folder may hold more voices than these.
        let (_, choices) = error.message.split_once("choose one of: ").unwrap();
        let choices: Vec<&str> = choices.split(", ").collect();
        assert!(named.iter().all(|name| choices.contains(name)), "{error}");
    }
    let mut task = session(&unlisted, "en", "alba").unwrap();
    assert!(task.push(Input::Audio(vec![0.0])).is_err_and(|e| e.code == ErrorCode::InvalidArgument));
}

#[test]
fn downloaded_phonon_voices() {
    let engine = load(PHONON, &[]);
    for voice in ["zoey", "easton"] {
        let text = "The train leaves the station at nine tonight.";
        let pcm = say(&engine, "en", voice, &[text]);
        let heard = transcribe(PHONON.3, "en", &pcm);
        assert!(error_rate(text, &heard) <= 0.2, "{voice}: heard {heard:?}");
    }
}

#[test]
fn sessions_on_one_model_run_at_once() {
    let engine = load(PHONON, &[]);
    let texts = ["The first session talks about mountains.", "Another one talks about the sea."];
    // Both also race to prime the voice.
    let spoken: Vec<_> = std::thread::scope(|scope| {
        let threads = texts.map(|text| {
            let engine = &engine;
            scope.spawn(move || say(engine, "en", "reuben", &[text]))
        });
        threads.into_iter().map(|thread| thread.join().unwrap()).collect()
    });
    for (text, pcm) in texts.iter().zip(spoken) {
        let heard = transcribe(PHONON.3, "en", &pcm);
        assert!(error_rate(text, &heard) <= 0.2, "{text:?}: heard {heard:?}");
    }
}
