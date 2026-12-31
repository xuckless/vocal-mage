//! Live listening with TinyASR. The model folder holds `model.tzf` and `silero_vad.onnx`.

use super::Engine;
use crate::audio::Resampler;
use crate::task::{Input, InputKind, Step, Task};
use crate::vad::{Detector, Turn};
use crate::{Error, ErrorCode, Event, ListenOptions, Result, Word};
use std::collections::VecDeque;
use std::fmt::Display;
use std::path::Path;
use std::sync::Arc;

/// One TinyASR frame (40 ms at 16 kHz): what one step hears, so that cancelling takes effect soon.
const FRAME: usize = 640;
/// Beyond the four cores of the hardware floor a live stream gains nothing: see [`threads`].
const MAX_THREADS: usize = 4;

/// Threads for one model's passes, shared by its sessions.
pub(super) fn threads() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get().min(MAX_THREADS))
}

/// The model in `dir` cannot be used.
pub(super) fn broken(dir: &Path, why: impl Display) -> Error {
    Error::new(ErrorCode::Model, format!("{}: {why}", dir.display()))
}

pub(super) fn read(dir: &Path, name: &str) -> Result<Vec<u8>> {
    std::fs::read(dir.join(name)).map_err(|e| broken(dir, format!("{name}: {e}")))
}

struct TinyAsr {
    models: Arc<tinyasr::Models>,
    vad: Arc<tinyasr::Vad>,
}

pub(super) fn load(dir: &Path) -> Result<Arc<dyn Engine>> {
    let mut models =
        tinyasr::Models::load_file(dir.join("model.tzf"), dir.join("silero_vad.onnx")).map_err(|e| broken(dir, e))?;
    models.set_threads(threads());
    let vad = tinyasr::Vad::from_onnx(&read(dir, "silero_vad.onnx")?).map_err(|e| broken(dir, e))?;
    Ok(Arc::new(TinyAsr { models: Arc::new(models), vad: Arc::new(vad) }))
}

impl Engine for TinyAsr {
    fn listen(self: Arc<Self>, options: &ListenOptions) -> Result<Box<dyn Task>> {
        let resampler = Resampler::new(options.sample_rate)?;
        // The default options time re-decodes with the system's monotonic clock (none on wasm, where they are
        // estimated from the audio instead).
        let mut session = tinyasr::Session::shared(self.models.clone(), &options.language, Default::default())
            .map_err(|_| {
                let choices = self.models.langs().join(", ");
                let message = format!("this model cannot hear {:?}; it has: {choices}", options.language);
                Error::new(ErrorCode::InvalidArgument, message)
            })?;
        let phrases: Vec<&str> = options.context.iter().map(String::as_str).collect();
        session.set_context_phrases(&phrases, tinyasr::DEFAULT_CONTEXT_SCORE);
        Ok(Box::new(Listen {
            session,
            detector: Detector::new(self.vad.clone()),
            resampler,
            audio: Vec::new(),
            events: VecDeque::new(),
            phase: Phase::Open,
        }))
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Open,
    Finishing,
    Done,
}

struct Listen {
    session: tinyasr::Session<'static>,
    detector: Detector,
    resampler: Resampler,
    /// 16 kHz audio not yet heard.
    audio: Vec<f32>,
    events: VecDeque<Event>,
    phase: Phase,
}

fn words(words: Vec<tinyasr::Word>) -> impl Iterator<Item = Word> {
    words.into_iter().map(|w| Word { text: w.text, start: w.start, end: w.end, join: w.join })
}

fn event(event: tinyasr::Event) -> Option<Event> {
    match event {
        tinyasr::Event::Commit(committed) => Some(Event::Commit { words: words(committed).collect() }),
        tinyasr::Event::Partial { open, tail } => {
            Some(Event::Partial { words: words(open).chain(words(tail)).collect() })
        }
        tinyasr::Event::Eou { at, p } => (p > 0.5).then_some(Event::EndOfTurn { time: at, probability: Some(p) }),
        // The speaker stopped without sounding finished: the turn is still over.
        tinyasr::Event::Silence { at } => Some(Event::EndOfTurn { time: at, probability: None }),
        // Only the paragraph model sends this, and it is not loaded.
        tinyasr::Event::Replace(_) => None,
    }
}

impl Task for Listen {
    fn input_kind(&self) -> InputKind {
        InputKind::Audio
    }

    fn push(&mut self, input: Input) -> Result<()> {
        match (self.phase, input) {
            (Phase::Open, Input::Audio(pcm)) => {
                self.audio.extend(self.resampler.push(&pcm));
                Ok(())
            }
            (Phase::Open, Input::Text(_)) => {
                Err(Error::new(ErrorCode::InvalidArgument, "listening takes audio, not text"))
            }
            (Phase::Finishing | Phase::Done, _) => Err(Error::new(ErrorCode::InvalidState, "listening has finished")),
        }
    }

    fn finish(&mut self) -> Result<()> {
        if self.phase == Phase::Open {
            self.audio.extend(self.resampler.finish());
            self.phase = Phase::Finishing;
        }
        Ok(())
    }

    fn step(&mut self) -> Result<Step> {
        if let Some(event) = self.events.pop_front() {
            return Ok(Step::Event(event));
        }
        match (self.phase, self.audio.len().min(FRAME)) {
            (Phase::Open, 0) => return Ok(Step::Idle),
            (Phase::Done, _) => return Ok(Step::Done),
            (Phase::Finishing, 0) => {
                self.events.extend(self.session.finish().into_iter().filter_map(event));
                self.phase = Phase::Done;
            }
            (Phase::Open | Phase::Finishing, n) => {
                let frame: Vec<f32> = self.audio.drain(..n).collect();
                // Speech starting is told first: it is the cue to stop talking over the user.
                self.events.extend(self.detector.push(&frame).into_iter().filter_map(|turn| match turn {
                    Turn::Start(time) => Some(Event::SpeechStart { time }),
                    Turn::End(_) => None,
                }));
                self.events.extend(self.session.push(&frame).into_iter().filter_map(event));
            }
        }
        Ok(Step::Working)
    }
}

/// Shared by the model tests of both TinyASR engines.
#[cfg(all(test, feature = "model-tests"))]
pub(super) mod fixtures {
    use std::path::PathBuf;

    pub fn model_dir(name: &str) -> PathBuf {
        std::env::var_os("VOCAL_MAGE_MODELS")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../models")))
            .join(name)
    }

    /// A clip of `tests/data` (16 kHz mono; sources in its README), resampled to `rate`.
    pub fn clip(name: &str, rate: u32) -> Vec<f32> {
        let path = format!("{}/tests/data/{name}.wav", env!("CARGO_MANIFEST_DIR"));
        let mut wav = hound::WavReader::open(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
        let pcm: Vec<f32> = wav.samples::<i16>().map(|s| f32::from(s.unwrap()) / 32768.0).collect();
        tinyasr::lid::resample(&pcm, 16_000, rate)
    }
}

#[cfg(all(test, feature = "model-tests"))]
mod tests {
    use super::fixtures::{clip, model_dir};
    use super::*;
    use std::time::{Duration, Instant};

    const EN: &str = "tinyasr-en-es-it-pt";
    const FR: &str = "tinyasr-fr-de";
    const NL: &str = "tinyasr-nl-sv-no-da-is-af";

    struct Heard {
        events: Vec<Event>,
        /// Seconds of audio pushed when the first words showed.
        first_partial: Option<f32>,
        /// Time spent working: in all, in the step that produced the first words, and in the slowest step.
        busy: Duration,
        first_step: Duration,
        worst_step: Duration,
    }

    impl Heard {
        fn text(&self) -> String {
            let committed = self.events.iter().filter_map(|e| match e {
                Event::Commit { words } => Some(words),
                _ => None,
            });
            committed.flatten().map(|w| format!("{}{}", if w.join { "" } else { " " }, w.text)).collect()
        }
    }

    fn options(language: &str, sample_rate: u32, context: &[&str]) -> ListenOptions {
        let context = context.iter().map(|s| s.to_string()).collect();
        ListenOptions { language: language.into(), sample_rate, context }
    }

    /// Push `pcm` in pieces of 10 ms, stepping until idle after each, as a live session would.
    fn hear(engine: &Arc<dyn Engine>, options: &ListenOptions, pcm: &[f32]) -> Heard {
        let mut task = engine.clone().listen(options).unwrap();
        let zero = Duration::ZERO;
        let mut heard =
            Heard { events: Vec::new(), first_partial: None, busy: zero, first_step: zero, worst_step: zero };
        let mut worked = zero;
        let rate = options.sample_rate as usize;
        let pieces = pcm.chunks(rate / 100).map(Some).chain([None]);
        let mut pushed = 0;
        for piece in pieces {
            match piece {
                Some(piece) => {
                    pushed += piece.len();
                    task.push(Input::Audio(piece.to_vec())).unwrap();
                }
                None => task.finish().unwrap(),
            }
            loop {
                let start = Instant::now();
                let step = task.step().unwrap();
                let took = start.elapsed();
                heard.busy += took;
                match step {
                    Step::Event(event) => {
                        let shows = matches!(&event, Event::Partial { words } if !words.is_empty());
                        if shows && heard.first_partial.is_none() {
                            heard.first_partial = Some(pushed as f32 / rate as f32);
                            heard.first_step = worked;
                        }
                        heard.events.push(event);
                    }
                    Step::Working => {
                        worked = took;
                        heard.worst_step = heard.worst_step.max(took);
                    }
                    Step::Idle | Step::Done => break,
                }
            }
        }
        assert_eq!(task.step().unwrap(), Step::Done);
        heard
    }

    /// Word errors per reference word, ignoring case and punctuation.
    fn word_error_rate(reference: &str, heard: &str) -> f32 {
        let words = |s: &str| -> Vec<String> {
            let plain = |w: &str| w.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect();
            s.split_whitespace().map(plain).filter(|w: &String| !w.is_empty()).collect()
        };
        let (reference, heard) = (words(reference), words(heard));
        // Levenshtein distance, one row at a time.
        let mut row: Vec<usize> = (0..=heard.len()).collect();
        for (i, r) in reference.iter().enumerate() {
            let mut diagonal = row[0];
            row[0] = i + 1;
            for (j, h) in heard.iter().enumerate() {
                let next = (diagonal + usize::from(r != h)).min(row[j] + 1).min(row[j + 1] + 1);
                diagonal = row[j + 1];
                row[j + 1] = next;
            }
        }
        row[heard.len()] as f32 / reference.len() as f32
    }

    /// (model, language, reference sentence)
    const SENTENCES: [(&str, &str, &str); 7] = [
        (EN, "en", "When you call someone who is thousands of miles away, you are using a satellite."),
        (EN, "es", "Milenios atrás, un hombre llamado Aristarco comentó que el Sistema Solar giraba en torno al Sol."),
        (EN, "it", "Nel giro di due ore sono esplose altre tre bombe nelle vicinanze degli edifici governativi."),
        (EN, "pt", "No começo, as vestimentas foram muito influenciadas pela cultura bizantina na região leste."),
        (
            FR,
            "fr",
            "Il n'avait pas non plus le pouvoir de déroger aux lois fiscales ni à celles sur les droits de douane entre les États.",
        ),
        (FR, "de", "Drei weitere Bomben detonierten binnen zwei Stunden unweit von Regierungsgebäuden."),
        (
            NL,
            "nl",
            "Maaltijden uit de Romeinse oudheid bevatten geen voedsel dat in latere eeuwen uit Amerika of Azië naar Europa is gekomen.",
        ),
    ];

    #[test]
    fn hears_every_tested_language() {
        for model in [EN, FR, NL] {
            let engine = load(&model_dir(model)).unwrap();
            for (_, language, reference) in SENTENCES.iter().filter(|(m, ..)| *m == model) {
                for rate in [16_000, 48_000] {
                    let mut pcm = clip(language, rate);
                    let speech = pcm.len() as f32 / rate as f32;
                    pcm.resize(pcm.len() + 4 * rate as usize, 0.0);
                    let heard = hear(&engine, &options(language, rate, &[]), &pcm);
                    let name = format!("{language} {rate} Hz {:?}", heard.text());
                    let error = word_error_rate(reference, &heard.text());
                    assert!(error <= 0.2, "{name}: word error rate {error}");

                    let mut last = 0.0;
                    let mut draft = 0;
                    let mut turn = None;
                    for event in &heard.events {
                        match event {
                            Event::Commit { words } => {
                                for w in words {
                                    assert!(w.start >= last - 0.05 && w.end >= w.start, "{name}: {w:?}");
                                    assert!(w.end <= speech + 0.5, "{name}: {w:?}");
                                    last = w.end;
                                }
                            }
                            Event::Partial { words } => draft = words.len(),
                            Event::EndOfTurn { time, probability } => {
                                assert!(probability.is_none_or(|p| p > 0.5), "{name}: {event:?}");
                                turn = Some(*time);
                            }
                            Event::SpeechStart { .. } => {}
                            _ => panic!("{name}: {event:?}"),
                        }
                    }
                    assert_eq!(draft, 0, "{name}: words left in the last partial");
                    let turn = turn.unwrap_or_else(|| panic!("{name}: the turn never ended"));
                    assert!(turn >= last - 0.2, "{name}: the turn ended at {turn} s, the words at {last} s");

                    let onset = heard.events.iter().find_map(|e| match e {
                        Event::Commit { words } => words.first().map(|w| w.start),
                        _ => None,
                    });
                    let first = heard.first_partial.unwrap_or_else(|| panic!("{name}: no partial"));
                    assert!(first < speech, "{name}: the first words showed only at {first} s");
                    eprintln!(
                        "{name}: wer {error:.3}, first partial {:.0} ms of audio after speech began + {:.0} ms \
                         to compute, slowest step {:.0} ms, {:.1}x real time",
                        (first - onset.unwrap()) * 1000.0,
                        heard.first_step.as_secs_f64() * 1000.0,
                        heard.worst_step.as_secs_f64() * 1000.0,
                        pcm.len() as f64 / f64::from(rate) / heard.busy.as_secs_f64(),
                    );
                }
            }
        }
    }

    #[test]
    fn context_phrases_favour_a_term_it_would_miss() {
        // (model, language, term)
        let rows = [(FR, "de", "binnen"), (NL, "nl", "maaltijden")];
        for (model, language, term) in rows {
            let engine = load(&model_dir(model)).unwrap();
            let pcm = clip(language, 16_000);
            for (context, favoured) in [(&[][..], false), (&[term][..], true)] {
                let text = hear(&engine, &options(language, 16_000, context), &pcm).text();
                assert_eq!(text.to_lowercase().contains(term), favoured, "{language} with {context:?}: {text}");
            }
        }
    }

    #[test]
    fn silence_says_nothing() {
        let engine = load(&model_dir(EN)).unwrap();
        let heard = hear(&engine, &options("en", 16_000, &[]), &[0.0; 16_000 * 5]);
        assert_eq!(heard.events, []);
    }

    #[test]
    fn a_turn_ends_even_when_the_speaker_sounds_unfinished() {
        let engine = load(&model_dir(EN)).unwrap();
        // The first three seconds stop mid-sentence.
        let mut pcm = clip("en", 16_000);
        pcm.truncate(16_000 * 3);
        pcm.resize(16_000 * 7, 0.0);
        let heard = hear(&engine, &options("en", 16_000, &[]), &pcm);
        let ends: Vec<&Event> = heard.events.iter().filter(|e| matches!(e, Event::EndOfTurn { .. })).collect();
        assert!(matches!(ends[..], [Event::EndOfTurn { probability: None, .. }]), "{:?}: {ends:?}", heard.text());
    }

    #[test]
    #[ignore = "needs the voice detector of vad.rs; remove this line once it is merged"]
    fn speech_start_comes_once_and_before_the_words() {
        let engine = load(&model_dir(EN)).unwrap();
        let mut pcm = vec![0.0; 16_000];
        pcm.extend(clip("en", 16_000));
        let heard = hear(&engine, &options("en", 16_000, &[]), &pcm);
        let starts = heard.events.iter().filter(|e| matches!(e, Event::SpeechStart { .. })).count();
        assert_eq!(starts, 1, "{:?}", heard.events);
        let worded = heard.events.iter().find(|e| !matches!(e, Event::Partial { words } if words.is_empty()));
        let word = heard.events.iter().find_map(|e| match e {
            Event::Commit { words } => words.first(),
            _ => None,
        });
        let at = word.expect("words").start;
        assert!(matches!(worded, Some(Event::SpeechStart { time }) if (time - at).abs() < 0.5), "{worded:?}, {at}");
    }

    #[test]
    fn rejects_what_it_cannot_do() {
        let engine = load(&model_dir(EN)).unwrap();
        let rows = [
            ("unknown language", "de", 16_000),
            ("no language", "", 16_000),
            ("two", "en,es", 16_000),
            ("rate", "en", 0),
        ];
        for (name, language, rate) in rows {
            let error = engine.clone().listen(&options(language, rate, &[])).err().unwrap();
            assert_eq!(error.code, ErrorCode::InvalidArgument, "{name}: {error}");
            assert!(rate == 0 || error.message.contains("en, es, it, pt"), "{name}: {error}");
        }

        let mut task = engine.clone().listen(&options("en", 16_000, &[])).unwrap();
        assert_eq!(task.input_kind(), InputKind::Audio);
        let code = |r: Result<()>| r.map_err(|e| e.code);
        assert_eq!(code(task.push(Input::Text("hi".into()))), Err(ErrorCode::InvalidArgument));
        assert_eq!(code(task.finish()), Ok(()));
        assert_eq!(code(task.finish()), Ok(()));
        assert_eq!(code(task.push(Input::Audio(vec![0.0]))), Err(ErrorCode::InvalidState));
    }

    #[test]
    fn a_folder_without_the_model_is_a_model_error() {
        let error = load(&model_dir("absent")).err().unwrap();
        assert_eq!(error.code, ErrorCode::Model, "{error}");
    }
}
