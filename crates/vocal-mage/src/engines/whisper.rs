//! Whisper on Candle.
//!
//! Speech is cut at its pauses and each utterance is decoded once the pause is heard, so there are no partials.
//! Times are segment times, taken from Whisper's own timestamp tokens (0.02 s steps): a `Commit` holds one `Word` per
//! segment, with the whole phrase as its text. Word times would have to be guessed, so none are given.
//! Decoding follows openai/whisper `decoding.py` and `transcribe.py`, greedy with temperature fallback.

use super::Engine;
use crate::audio::Resampler;
use crate::task::{Input, InputKind, Step, Task};
use crate::vad::{Detector, Turn};
use crate::{Error, ErrorCode, Event, ListenOptions, Result, WarningCode, Word};
use candle_core::{D, DType, Device, Tensor};
use candle_nn::VarBuilder;
use candle_transformers::models::whisper::{Config, audio, model};
use std::collections::VecDeque;
use std::fmt::Display;
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;
use tokenizers::Tokenizer;

const RATE: usize = 16_000;
/// How much audio the voice detector gets per step.
const FEED: usize = RATE;
/// Kept while nobody speaks: a turn is noticed a little after it began.
const KEEP: usize = RATE;
/// Added around an utterance, as the detector hears soft onsets and endings late.
const PADDING: usize = RATE * 3 / 10;
/// Longer speech is cut at a quiet moment between these two, to fit Whisper's 30 s window.
const LONG_UTTERANCE: usize = 29 * RATE;
const EARLIEST_CUT: usize = 10 * RATE;
/// The mel transform needs some audio, and a forced cut can leave next to none.
const SHORTEST_UTTERANCE: usize = RATE / 10;
/// Mel frames in Whisper's 30 s window.
const FRAMES: usize = 3000;
/// Seconds between two timestamp tokens.
const TICK: f32 = 0.02;
/// Upstream `max_initial_timestamp`: the first segment starts within 1 s.
const LATEST_START: usize = 50;
/// Upstream `sample_len`: half the decoder's context.
const MAX_TOKENS: usize = 224;
/// Upstream's fallback ladder and the two signs that a decoding went wrong.
const TEMPERATURES: [f32; 6] = [0.0, 0.2, 0.4, 0.6, 0.8, 1.0];
const LOGPROB_FLOOR: f32 = -1.0;
const REPETITIVE: f32 = 2.4;
const NO_SPEECH: f32 = 0.6;

fn broken(error: impl Display) -> Error {
    Error::new(ErrorCode::Model, format!("whisper: {error}"))
}

struct Ids {
    sot: u32,
    eot: u32,
    transcribe: u32,
    translate: u32,
    no_speech: u32,
    /// The first timestamp token, `<|0.00|>`.
    timestamp: u32,
    suppress: Vec<u32>,
}

struct Whisper {
    /// Its own threads, as many as the caller allows.
    pool: rayon::ThreadPool,
    /// Cloned by each session: the weights are shared, the attention cache is not.
    model: model::Whisper,
    tokenizer: Tokenizer,
    vad: Arc<tinyasr::Vad>,
    filters: Vec<f32>,
    ids: Ids,
}

pub(super) fn load(dir: &Path, threads: usize) -> Result<Arc<dyn Engine>> {
    let read = |name: &str| std::fs::read(dir.join(name)).map_err(|e| broken(format!("{name}: {e}")));
    let config: Config = serde_json::from_slice(&read("config.json")?).map_err(broken)?;
    let tokenizer = Tokenizer::from_bytes(read("tokenizer.json")?).map_err(broken)?;
    let vad = tinyasr::Vad::from_onnx(&read("silero_vad.onnx")?).map_err(broken)?;
    let weights = candle_core::safetensors::load(dir.join("model.safetensors"), &Device::Cpu).map_err(broken)?;
    let model = model::Whisper::load(&VarBuilder::from_tensors(weights, DType::F32, &Device::Cpu), config.clone())
        .map_err(broken)?;

    let id = |token: &str| tokenizer.token_to_id(token).ok_or_else(|| broken(format!("tokenizer lacks {token}")));
    let (sot, no_timestamps) = (id("<|startoftranscript|>")?, id("<|notimestamps|>")?);
    let mut suppress = config.suppress_tokens.clone();
    // Every control token between them: languages, tasks, no-speech.
    suppress.extend(sot..=no_timestamps);
    let ids = Ids {
        sot,
        eot: id("<|endoftext|>")?,
        transcribe: id("<|transcribe|>")?,
        translate: id("<|translate|>")?,
        no_speech: id("<|nospeech|>").or_else(|_| id("<|nocaptions|>"))?,
        timestamp: no_timestamps + 1,
        suppress,
    };
    let filters = mel_filters(config.num_mel_bins);
    let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().map_err(broken)?;
    Ok(Arc::new(Whisper { model, tokenizer, vad: Arc::new(vad), filters, ids, pool }))
}

impl Engine for Whisper {
    fn listen(self: Arc<Self>, options: &ListenOptions) -> Result<Box<dyn Task>> {
        let ids = &self.ids;
        // Language tokens sit between start-of-transcript and the task tokens.
        let language = self
            .tokenizer
            .token_to_id(&format!("<|{}|>", options.language))
            .filter(|id| (ids.sot + 1..ids.translate).contains(id))
            .ok_or_else(|| {
                let message = format!("Whisper has no language {:?}", options.language);
                Error::new(ErrorCode::InvalidArgument, message)
            })?;
        Ok(Box::new(Listener {
            model: self.model.clone(),
            prompt: [ids.sot, language, ids.transcribe],
            resampler: Resampler::new(options.sample_rate)?,
            detector: Detector::new(self.vad.clone()),
            engine: self,
            audio: VecDeque::new(),
            base: 0,
            fed: 0,
            finished: false,
            speaking: None,
            floor: 0,
            waiting: VecDeque::new(),
            decode: Decode::Idle,
            events: VecDeque::new(),
        }))
    }
}

struct Utterance {
    samples: Vec<f32>,
    /// Where it begins, in samples of the session.
    start: usize,
    /// Set when a pause ended it, not a forced cut.
    end_of_turn: Option<f32>,
}

/// One decoding attempt at one temperature.
#[derive(Default)]
struct Pass {
    attempt: usize,
    tokens: Vec<u32>,
    sum_logprob: f32,
    no_speech: f32,
}

/// The work on one utterance. Each arm of [`Listener::decode_some`] is one step.
#[derive(Default)]
enum Decode {
    #[default]
    Idle,
    Encode(Utterance, Tensor),
    Sample {
        utterance: Utterance,
        features: Tensor,
        pass: Pass,
        seed: u64,
    },
}

struct Listener {
    engine: Arc<Whisper>,
    model: model::Whisper,
    prompt: [u32; 3],
    resampler: Resampler,
    detector: Detector,
    /// 16 kHz audio still needed; its first sample is sample `base` of the session.
    audio: VecDeque<f32>,
    base: usize,
    /// Samples of the session the detector has heard.
    fed: usize,
    finished: bool,
    /// Where the utterance being heard begins.
    speaking: Option<usize>,
    /// Where the last one ended: padding never reaches back past it.
    floor: usize,
    waiting: VecDeque<Utterance>,
    decode: Decode,
    events: VecDeque<Event>,
}

impl Listener {
    fn end(&self) -> usize {
        self.base + self.audio.len()
    }

    fn slice(&self, from: usize, to: usize) -> Vec<f32> {
        self.audio.range(from - self.base..to - self.base).copied().collect()
    }

    /// Queue the open utterance up to `end`.
    fn cut(&mut self, end: usize, end_of_turn: Option<f32>) {
        if let Some(start) = self.speaking.take() {
            let end = end.clamp(start, self.end());
            let mut samples = self.slice(start, end);
            samples.resize(samples.len().max(SHORTEST_UTTERANCE), 0.0);
            self.waiting.push_back(Utterance { samples, start, end_of_turn });
            self.floor = end;
        }
    }

    fn detect(&mut self) {
        let to = self.end().min(self.fed + FEED);
        let chunk = self.slice(self.fed, to);
        self.fed = to;
        for turn in self.detector.push(&chunk) {
            let sample = |time: f32| (time * RATE as f32) as usize;
            match turn {
                Turn::Start(time) => {
                    self.speaking = Some(sample(time).saturating_sub(PADDING).max(self.floor));
                    self.events.push_back(Event::SpeechStart { time });
                }
                Turn::End(time) => self.cut(sample(time) + PADDING, Some(time)),
            }
        }
        if let Some(start) = self.speaking.filter(|start| self.fed - start > LONG_UTTERANCE) {
            let at = start + EARLIEST_CUT + quiet_point(&self.slice(start + EARLIEST_CUT, start + LONG_UTTERANCE));
            self.cut(at, None);
            self.speaking = Some(at);
        }
        let keep = self.speaking.unwrap_or(usize::MAX).min(self.fed.saturating_sub(KEEP));
        self.audio.drain(..keep.saturating_sub(self.base));
        self.base = self.base.max(keep);
    }

    fn warn(&mut self, utterance: &Utterance, why: &str) {
        let seconds = |samples: usize| samples as f32 / RATE as f32;
        let (start, end) = (seconds(utterance.start), seconds(utterance.start + utterance.samples.len()));
        let message = format!("speech from {start:.1} s to {end:.1} s: {why}");
        self.events.push_back(Event::warning(WarningCode::DroppedSpeech, message));
    }

    /// One short piece of decoding; the encoder is the longest.
    fn decode_some(&mut self) -> candle_core::Result<()> {
        let config = &self.model.config;
        self.decode = match std::mem::take(&mut self.decode) {
            Decode::Idle => match self.waiting.pop_front() {
                None => Decode::Idle,
                Some(utterance) => {
                    let mel = audio::pcm_to_mel(config, &utterance.samples, &self.engine.filters);
                    let bins = config.num_mel_bins;
                    let frames = mel.len() / bins;
                    let mel = Tensor::from_vec(mel, (1, bins, frames), &Device::Cpu)?.narrow(2, 0, FRAMES)?;
                    Decode::Encode(utterance, mel.contiguous()?)
                }
            },
            Decode::Encode(utterance, mel) => {
                self.model.reset_kv_cache();
                let features = self.model.encoder.forward(&mel, true)?;
                Decode::Sample { utterance, features, pass: Pass::default(), seed: 0 }
            }
            Decode::Sample { utterance, features, mut pass, mut seed } => {
                let tokens: Vec<u32> = self.prompt.iter().chain(&pass.tokens).copied().collect();
                let length = tokens.len();
                let tokens = Tensor::from_vec(tokens, (1, length), &Device::Cpu)?;
                let hidden = self.model.decoder.forward(&tokens, &features, false)?;
                let logits = |at: usize| self.model.decoder.final_linear(&hidden.narrow(1, at, 1)?)?.flatten_all();
                let ids = &self.engine.ids;
                if pass.tokens.is_empty() {
                    let at_start = candle_nn::ops::softmax(&logits(0)?, D::Minus1)?;
                    pass.no_speech = at_start.get(ids.no_speech as usize)?.to_scalar()?;
                }
                let mut next = logits(length - 1)?.to_vec1::<f32>()?;
                let temperature = TEMPERATURES[pass.attempt];
                let (token, logprob) = choose(&mut next, &pass.tokens, ids, temperature, &mut seed);
                pass.sum_logprob += logprob;
                if token != ids.eot {
                    pass.tokens.push(token);
                }
                if token != ids.eot && pass.tokens.len() < MAX_TOKENS {
                    Decode::Sample { utterance, features, pass, seed }
                } else {
                    self.judge_pass(utterance, features, pass, seed)?
                }
            }
        };
        Ok(())
    }

    fn judge_pass(
        &mut self,
        utterance: Utterance,
        features: Tensor,
        pass: Pass,
        seed: u64,
    ) -> candle_core::Result<Decode> {
        let engine = self.engine.clone();
        let Whisper { tokenizer, ids, .. } = &*engine;
        let decode = |tokens: &[u32]| tokenizer.decode(tokens, true).map_err(candle_core::Error::msg);
        let text: Vec<u32> = pass.tokens.iter().copied().filter(|&t| t < ids.eot).collect();
        let text = decode(&text)?;
        let logprob = pass.sum_logprob / (pass.tokens.len() + 1) as f32;
        let last = pass.attempt + 1 == TEMPERATURES.len();
        let mut words = Vec::new();
        match verdict(pass.no_speech, logprob, compression_ratio(&text), last) {
            Verdict::Retry => {
                let pass = Pass { attempt: pass.attempt + 1, ..Pass::default() };
                return Ok(Decode::Sample { utterance, features, pass, seed });
            }
            Verdict::Drop => self.warn(&utterance, "no trustworthy transcript, so it is left out"),
            Verdict::Keep => {
                if pass.tokens.len() == MAX_TOKENS {
                    self.warn(&utterance, "more words than the model can write; the last ones are missing");
                }
                let offset = utterance.start as f32 / RATE as f32;
                let duration = utterance.samples.len() as f32 / RATE as f32;
                for (start, end, tokens) in segments(&pass.tokens, ids.timestamp, duration) {
                    let text = decode(tokens)?;
                    if !text.trim().is_empty() {
                        words.push(Word {
                            join: !text.starts_with(' '),
                            text: text.trim().into(),
                            start: offset + start,
                            end: offset + end,
                        });
                    }
                }
            }
        }
        if !words.is_empty() {
            self.events.push_back(Event::Commit { words });
        }
        if let Some(time) = utterance.end_of_turn {
            self.events.push_back(Event::EndOfTurn { time, probability: None });
        }
        Ok(Decode::Idle)
    }
}

impl Task for Listener {
    fn input_kind(&self) -> InputKind {
        InputKind::Audio
    }

    fn push(&mut self, input: Input) -> Result<()> {
        let Input::Audio(pcm) = input else {
            return Err(Error::new(ErrorCode::InvalidArgument, "listening takes audio, not text"));
        };
        if self.finished {
            return Err(Error::new(ErrorCode::InvalidState, "the session is finishing"));
        }
        self.audio.extend(self.resampler.push(&pcm));
        Ok(())
    }

    fn finish(&mut self) -> Result<()> {
        if !self.finished {
            self.audio.extend(self.resampler.finish());
            self.finished = true;
        }
        Ok(())
    }

    fn step(&mut self) -> Result<Step> {
        if let Some(event) = self.events.pop_front() {
            return Ok(Step::Event(event));
        }
        // Listening comes before decoding, so `SpeechStart` is prompt even while an earlier utterance is decoded.
        if self.fed < self.end() {
            self.detect();
        } else if !matches!(self.decode, Decode::Idle) || !self.waiting.is_empty() {
            let engine = self.engine.clone();
            engine.pool.install(|| self.decode_some()).map_err(broken)?;
        } else if !self.finished {
            return Ok(Step::Idle);
        } else if self.speaking.is_some() {
            self.cut(self.end(), Some(self.end() as f32 / RATE as f32));
        } else {
            return Ok(Step::Done);
        }
        Ok(Step::Working)
    }
}

#[derive(Debug, PartialEq)]
enum Verdict {
    Keep,
    /// Silence or a loop: say nothing rather than something made up.
    Drop,
    Retry,
}

fn verdict(no_speech: f32, avg_logprob: f32, compression: f32, last_attempt: bool) -> Verdict {
    let unsure = avg_logprob < LOGPROB_FLOOR;
    let looping = compression > REPETITIVE;
    match (no_speech > NO_SPEECH && unsure, looping || unsure) {
        (true, _) => Verdict::Drop,
        (false, false) => Verdict::Keep,
        (false, true) if !last_attempt => Verdict::Retry,
        (false, true) if looping => Verdict::Drop,
        (false, true) => Verdict::Keep,
    }
}

/// Repeated text compresses well.
fn compression_ratio(text: &str) -> f32 {
    text.len() as f32 / miniz_oxide::deflate::compress_to_vec_zlib(text.as_bytes(), 6).len() as f32
}

fn log_sum_exp(values: &[f32]) -> f32 {
    let max = values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    max + values.iter().map(|v| (v - max).exp()).sum::<f32>().ln()
}

/// Upstream `ApplyTimestampRules`: timestamps (ids from `first` up) come in pairs around text and never go back.
fn timestamp_rules(logits: &mut [f32], sampled: &[u32], eot: u32, first: u32) {
    let is_timestamp = |token: &&u32| **token >= first;
    let (eot, first, end) = (eot as usize, first as usize, logits.len());
    let mut ban = |range: Range<usize>| logits[range].fill(f32::NEG_INFINITY);
    let last = sampled.last().filter(is_timestamp).is_some();
    let before_last = sampled.len() < 2 || sampled[..sampled.len() - 1].last().filter(is_timestamp).is_some();
    match (last, before_last) {
        // A pair was just completed by one timestamp: text or the end must follow.
        (true, true) => ban(first..end),
        // A segment was just closed: the next one's opening timestamp or the end must follow.
        (true, false) => ban(0..eot),
        (false, _) => {}
    }
    if let Some(&latest) = sampled.iter().rev().find(is_timestamp) {
        // A segment has a length: it closes after it opened, and the next opens no earlier than it closed.
        let closed = last && !before_last;
        ban(first..latest as usize + usize::from(!closed));
    }
    if sampled.is_empty() {
        ban(0..first);
        ban(first + LATEST_START + 1..end);
    }
}

/// The next token and its log-probability under Whisper's rules. Temperature 0 takes the likeliest.
fn choose(logits: &mut [f32], sampled: &[u32], ids: &Ids, temperature: f32, seed: &mut u64) -> (u32, f32) {
    for &token in &ids.suppress {
        logits[token as usize] = f32::NEG_INFINITY;
    }
    timestamp_rules(logits, sampled, ids.eot, ids.timestamp);
    // Upstream: when the timestamps together outweigh every text token, a timestamp it is.
    let (text, times) = logits.split_at(ids.timestamp as usize);
    if log_sum_exp(times) > text.iter().copied().fold(f32::NEG_INFINITY, f32::max) {
        logits[..ids.timestamp as usize].fill(f32::NEG_INFINITY);
    }
    let total = log_sum_exp(logits);
    let likeliest = || (0..logits.len()).max_by(|&a, &b| logits[a].total_cmp(&logits[b])).unwrap_or(0);
    let token = if temperature == 0.0 {
        likeliest()
    } else {
        // SplitMix64: a repeatable stream is all sampling needs.
        *seed = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut x = *seed;
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        let uniform = ((x ^ (x >> 31)) >> 40) as f32 / (1u64 << 24) as f32;
        let scaled: Vec<f32> = logits.iter().map(|l| l / temperature).collect();
        let norm = log_sum_exp(&scaled);
        let mut mass = 0.0;
        scaled
            .iter()
            .position(|l| {
                mass += (l - norm).exp();
                mass > uniform
            })
            .unwrap_or_else(likeliest)
    };
    (token as u32, logits[token] - total)
}

/// The segments in one decoding: `(start, end, tokens)`, in seconds of the utterance.
fn segments(tokens: &[u32], first: u32, duration: f32) -> Vec<(f32, f32, &[u32])> {
    let mut segments = Vec::new();
    let (mut start, mut text) = (0.0, 0);
    for (i, &token) in tokens.iter().enumerate() {
        if token >= first {
            let time = ((token - first) as f32 * TICK).min(duration);
            if text < i {
                segments.push((start, time, &tokens[text..i]));
            }
            (start, text) = (time, i + 1);
        }
    }
    if text < tokens.len() {
        segments.push((start, duration, &tokens[text..]));
    }
    segments
}

/// Where to cut speech that never pauses: the middle of its longest quiet stretch, the later one on a tie.
fn quiet_point(samples: &[f32]) -> usize {
    const WINDOW: usize = 512;
    let loudness: Vec<f32> =
        samples.chunks(WINDOW).map(|w| (w.iter().map(|s| s * s).sum::<f32>() / w.len() as f32).sqrt()).collect();
    let floor = loudness.iter().copied().fold(f32::INFINITY, f32::min);
    let mean = loudness.iter().sum::<f32>() / loudness.len() as f32;
    let quiet = (2.0 * floor).max(0.1 * mean);
    let (mut run, mut longest, mut end) = (0, 0, 0);
    for (i, &level) in loudness.iter().enumerate() {
        run = if level <= quiet { run + 1 } else { 0 };
        if run >= longest {
            (longest, end) = (run, i + 1);
        }
    }
    (end * WINDOW - longest * WINDOW / 2).min(samples.len())
}

/// The mel filter bank Whisper was trained with: librosa's Slaney scale and area normalization over 0-8 kHz,
/// one row of 201 FFT bins per filter.
fn mel_filters(filters: usize) -> Vec<f32> {
    // Linear to 1 kHz (mel 15), logarithmic above.
    const HZ_PER_MEL: f64 = 200.0 / 3.0;
    let step = 6.4f64.ln() / 27.0;
    let top = 15.0 + 8.0f64.ln() / step;
    let points: Vec<f64> = (0..filters + 2)
        .map(|i| {
            let mel = top * i as f64 / (filters + 1) as f64;
            if mel < 15.0 { mel * HZ_PER_MEL } else { 1000.0 * ((mel - 15.0) * step).exp() }
        })
        .collect();
    points
        .windows(3)
        .flat_map(|w| {
            let (low, peak, high) = (w[0], w[1], w[2]);
            (0..=200).map(move |bin| {
                let hz = f64::from(bin) * 40.0;
                let weight = ((hz - low) / (peak - low)).min((high - hz) / (high - peak)).max(0.0);
                (weight * 2.0 / (high - low)) as f32
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamp_tokens_pair_around_text() {
        // Vocabulary: text 0-1, end 2, then 60 timestamps from 3.
        let (eot, first) = (2, 3);
        let end = first + 60;
        let at = |i: u32| first + i;
        let rows: [(&str, &[u32], Vec<u32>); 6] = [
            ("opens with a timestamp within 1 s", &[], (at(0)..=at(50)).collect()),
            ("text or the end after an opening", &[at(0)], vec![0, 1, eot]),
            ("after text, more or a later timestamp", &[at(5), 0], [0, 1, eot].into_iter().chain(at(6)..end).collect()),
            (
                "after a closing, the next opening or the end",
                &[at(0), 0, at(5)],
                [eot].into_iter().chain(at(5)..end).collect(),
            ),
            ("text or the end after the next opening", &[at(0), 0, at(5), at(5)], vec![0, 1, eot]),
            (
                "the new segment closes after it opened",
                &[at(0), 0, at(5), at(5), 1],
                [0, 1, eot].into_iter().chain(at(6)..end).collect(),
            ),
        ];
        for (name, sampled, allowed) in rows {
            let mut logits = vec![0.0; end as usize];
            timestamp_rules(&mut logits, sampled, eot, first);
            let left: Vec<u32> = (0..end).filter(|&t| logits[t as usize] == 0.0).collect();
            assert_eq!(left, allowed, "{name}");
        }
    }

    #[test]
    fn choosing_a_token() {
        // Vocabulary: text 0-1, end 2, suppressed control 3, then timestamps from 4. After `[4, 0]`, 5 and 6 may follow.
        let ids = Ids { sot: 3, eot: 2, transcribe: 3, translate: 3, no_speech: 3, timestamp: 4, suppress: vec![3] };
        let rows: [(&str, [f32; 7], u32); 3] = [
            ("the likeliest text, never a suppressed one", [1.0, 3.0, 0.0, 9.0, 0.0, 0.0, 0.0], 1),
            ("a clear text token beats spread-out timestamps", [5.0, 0.0, 0.0, 0.0, 0.0, 4.0, 4.0], 0),
            ("timestamps that outweigh it together win", [5.0, 0.0, 0.0, 0.0, 0.0, 4.5, 4.6], 6),
        ];
        for (name, logits, token) in rows {
            let (chosen, logprob) = choose(&mut logits.clone(), &[4, 0], &ids, 0.0, &mut 0);
            assert_eq!(chosen, token, "{name}");
            assert!(logprob <= 0.0 && logprob.is_finite(), "{name}: {logprob}");
        }
        // Sampling is repeatable and never takes a banned token.
        let draw = |mut seed: u64| {
            (0..50).map(|_| choose(&mut [1.0, 1.0, 1.0, 9.0, 0.0, 0.0, 0.0], &[4, 0], &ids, 1.0, &mut seed).0).collect()
        };
        let (a, b): (Vec<u32>, Vec<u32>) = (draw(7), draw(7));
        assert_eq!(a, b);
        assert!(!a.contains(&3) && a.iter().any(|&t| t != a[0]), "{a:?}");
    }

    #[test]
    fn verdicts() {
        use Verdict::*;
        let rows = [
            ("good", (0.1, -0.3, 1.5, false), Keep),
            ("silence", (0.9, -1.4, 1.0, false), Drop),
            ("confident words despite a silence signal", (0.9, -0.3, 1.5, false), Keep),
            ("a loop", (0.1, -0.3, 3.0, false), Retry),
            ("unsure", (0.1, -1.4, 1.5, false), Retry),
            ("still looping at the last temperature", (0.1, -0.3, 3.0, true), Drop),
            ("still unsure at the last temperature", (0.1, -1.4, 1.5, true), Keep),
        ];
        for (name, (no_speech, logprob, compression, last), expected) in rows {
            assert_eq!(verdict(no_speech, logprob, compression, last), expected, "{name}");
        }
        assert!(compression_ratio("Thank you. ".repeat(20).as_str()) > REPETITIVE);
        assert!(compression_ratio("The quick brown fox jumps over the lazy dog.") < REPETITIVE);
    }

    #[test]
    fn segment_times() {
        // Text ids are below 100; 100 + n is the time n * 0.02 s.
        type Segments = Vec<(f32, f32, &'static [u32])>;
        let rows: [(&str, &[u32], Segments); 5] = [
            ("nothing", &[], vec![]),
            ("two", &[100, 1, 2, 150, 150, 3, 200], vec![(0.0, 1.0, &[1, 2]), (1.0, 2.0, &[3])]),
            ("unclosed ends with the audio", &[150, 1], vec![(1.0, 3.0, &[1])]),
            ("times past the audio are clamped", &[100, 1, 1100], vec![(0.0, 3.0, &[1])]),
            ("timestamps alone say nothing", &[100, 150], vec![]),
        ];
        for (name, tokens, expected) in rows {
            assert_eq!(segments(tokens, 100, 3.0), expected, "{name}");
        }
    }

    #[test]
    fn cuts_at_the_quietest_stretch() {
        // Speech of level 0.5 with quiet gaps given in windows of 512 samples.
        let speech = |gaps: &[(usize, usize)]| -> Vec<f32> {
            let quiet = |window| gaps.iter().any(|&(from, to)| (from..to).contains(&window));
            (0..100 * 512).map(|i| if quiet(i / 512) { 0.001 } else { 0.5 }).collect()
        };
        let rows: [(&str, Vec<f32>, usize); 4] = [
            ("one gap", speech(&[(20, 24)]), 22 * 512),
            ("the longest gap", speech(&[(20, 30), (60, 64)]), 25 * 512),
            ("the later of equals", speech(&[(20, 24), (60, 64)]), 62 * 512),
            ("no gap still cuts inside", speech(&[]), 50 * 512),
        ];
        for (name, samples, expected) in rows {
            assert_eq!(quiet_point(&samples), expected, "{name}");
        }
    }

    /// Spot values of `mel_filters.npz` from openai/whisper.
    #[test]
    fn mel_filters_match_upstream() {
        let filters = mel_filters(80);
        assert_eq!(filters.len(), 80 * 201);
        for (filter, bin, value) in [(0, 0, 0.0), (0, 1, 0.024_862_59), (1, 1, 0.001_990_82), (1, 2, 0.022_871_77)] {
            let got = filters[filter * 201 + bin];
            assert!((got - value).abs() < 1e-6, "filter {filter} bin {bin}: {got}");
        }
    }

    #[cfg(feature = "model-tests")]
    mod real {
        use super::*;
        use crate::vad::fixtures::{clip, models_dir};
        use std::sync::OnceLock;
        use std::time::Instant;

        fn engine() -> Arc<dyn Engine> {
            static ENGINE: OnceLock<Arc<dyn Engine>> = OnceLock::new();
            ENGINE.get_or_init(|| load(&models_dir().join("whisper-base"), 4).unwrap()).clone()
        }

        fn listen(language: &str) -> Result<Box<dyn Task>> {
            engine().listen(&ListenOptions { language: language.into(), sample_rate: 16_000, context: Vec::new() })
        }

        fn drain(task: &mut dyn Task, until: Step, events: &mut Vec<Event>) {
            loop {
                match task.step().unwrap() {
                    Step::Event(event) => events.push(event),
                    Step::Working => {}
                    step => return assert_eq!(step, until),
                }
            }
        }

        /// Push `audio` in pieces, as a microphone would, and collect every event.
        fn transcribe(language: &str, audio: &[f32], piece: usize) -> Vec<Event> {
            let mut task = listen(language).unwrap();
            let mut events = Vec::new();
            for chunk in audio.chunks(piece) {
                task.push(Input::Audio(chunk.to_vec())).unwrap();
                drain(&mut *task, Step::Idle, &mut events);
            }
            task.finish().unwrap();
            drain(&mut *task, Step::Done, &mut events);
            events
        }

        fn words(events: &[Event]) -> Vec<&Word> {
            events
                .iter()
                .filter_map(|e| if let Event::Commit { words } = e { Some(words) } else { None })
                .flatten()
                .collect()
        }

        fn normalize(text: &str) -> Vec<String> {
            text.to_lowercase()
                .split(|c: char| !(c.is_alphanumeric() || c == '\''))
                .filter(|w| !w.is_empty())
                .map(String::from)
                .collect()
        }

        /// Word edits over reference words.
        fn word_error_rate(heard: &[&Word], reference: &str) -> f32 {
            let heard = normalize(&heard.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" "));
            let reference = normalize(reference);
            let mut row: Vec<usize> = (0..=heard.len()).collect();
            for (i, word) in reference.iter().enumerate() {
                let mut diagonal = row[0];
                row[0] = i + 1;
                for (j, other) in heard.iter().enumerate() {
                    let substitution = diagonal + usize::from(word != other);
                    diagonal = row[j + 1];
                    row[j + 1] = substitution.min(row[j] + 1).min(diagonal + 1);
                }
            }
            row[heard.len()] as f32 / reference.len() as f32
        }

        /// Language, clip, what is said.
        const CLIPS: [(&str, &str, &str); 5] = [
            (
                "en",
                "en-necessary",
                "he could arrange that satisfactorily for carrie would be glad to wait if necessary",
            ),
            (
                "en",
                "en-danger",
                "while the danger had not lessened it had not as yet materialised and with him no news was good news",
            ),
            (
                "en",
                "en-scanned",
                "for some reason he felt as if something might come that way and was relieved when all the envelopes had \
                 been scanned and nothing suspicious noticed",
            ),
            ("de", "de-fair", "das erschien mir nicht sinnvoll es war ganz gewiss nicht fair"),
            (
                "fr",
                "fr-police",
                "la police a déclaré qu'il semblerait que le corps se trouvait là depuis un jour environ",
            ),
        ];

        #[test]
        fn transcribes_speech() {
            for (language, name, reference) in CLIPS {
                let audio = clip(name);
                let events = transcribe(language, &audio, 1600);
                println!("{name}: {events:?}");
                let heard = words(&events);
                let rate = word_error_rate(&heard, reference);
                assert!(rate <= 0.2, "{name}: WER {rate}: {heard:?}");
                let duration = audio.len() as f32 / RATE as f32;
                assert!(matches!(events[0], Event::SpeechStart { time } if time < duration), "{name}: {events:?}");
                assert!(matches!(events.last(), Some(Event::EndOfTurn { probability: None, .. })), "{name}");
                assert!(!events.iter().any(|e| matches!(e, Event::Partial { .. })), "{name}");
                let mut before = 0.0;
                for word in heard {
                    assert!(before <= word.start && word.start <= word.end && word.end <= duration, "{name}: {word:?}");
                    before = word.end;
                }
            }
        }

        #[test]
        fn turns_and_times_over_one_session() {
            let pause = vec![0.0; 2 * RATE];
            let first = clip("en-necessary");
            let second_at = (first.len() + pause.len()) as f32 / RATE as f32;
            let audio = [first, pause.clone(), clip("en-danger"), pause].concat();
            let events = transcribe("en", &audio, 320);
            let ends = events.iter().filter(|e| matches!(e, Event::EndOfTurn { .. })).count();
            let starts: Vec<f32> = events
                .iter()
                .filter_map(|e| if let Event::SpeechStart { time } = e { Some(*time) } else { None })
                .collect();
            assert_eq!((starts.len(), ends), (2, 2), "{events:?}");
            assert!((second_at..second_at + 1.0).contains(&starts[1]), "{starts:?}");
            assert!(words(&events).last().unwrap().start > second_at - 1.0, "{events:?}");
            assert_eq!(words(&events), words(&transcribe("en", &audio, audio.len())), "push size changes the words");
        }

        #[test]
        fn speech_without_pauses_is_cut_before_30_seconds() {
            // Clips trimmed of their own silence and butted together, so no pause reaches 600 ms.
            let trimmed = |name: &str| {
                let samples = clip(name);
                let loud = |s: &f32| s.abs() > 0.02;
                let from = samples.iter().position(loud).unwrap();
                let to = samples.iter().rposition(loud).unwrap();
                samples[from..=to].to_vec()
            };
            let mut audio = Vec::new();
            let mut reference = String::new();
            while audio.len() < 30 * RATE {
                // Each sentence twice at most: more, and honest speech would look like a repetition loop.
                for (_, name, text) in &CLIPS[..3] {
                    audio.extend(trimmed(name));
                    audio.extend([0.0; RATE / 10]);
                    reference = format!("{reference} {text}");
                }
            }
            let events = transcribe("en", &audio, RATE);
            println!("{events:?}");
            let commits = events.iter().filter(|e| matches!(e, Event::Commit { .. })).count();
            let turns =
                events.iter().filter(|e| matches!(e, Event::SpeechStart { .. } | Event::EndOfTurn { .. })).count();
            assert_eq!((commits, turns), (2, 2), "{events:?}");
            let rate = word_error_rate(&words(&events), &reference);
            assert!(rate <= 0.2, "WER {rate}: {events:?}");
        }

        #[test]
        fn says_nothing_about_silence_or_noise() {
            let mut seed = 1u32;
            let noise: Vec<f32> = (0..5 * RATE)
                .map(|_| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (seed >> 16) as f32 / 65536.0 - 0.5
                })
                .collect();
            let tone: Vec<f32> = (0..5 * RATE).map(|i| (i as f32 * 0.17).sin() * 0.5).collect();
            for (name, audio) in [("silence", vec![0.0; 5 * RATE]), ("noise", noise), ("tone", tone)] {
                let events = transcribe("en", &audio, 1600);
                assert!(words(&events).is_empty(), "{name}: {events:?}");
            }
        }

        #[test]
        fn sessions_share_the_model() {
            let audio = clip("de-fair");
            let alone = transcribe("de", &audio, 1600);
            std::thread::scope(|scope| {
                let both = [0, 1].map(|_| scope.spawn(|| transcribe("de", &audio, 1600)));
                for session in both {
                    assert_eq!(session.join().unwrap(), alone);
                }
            });
        }

        #[test]
        fn rejects_bad_calls() {
            for language in ["xx", "", "transcribe", "nospeech", "EN"] {
                let code = listen(language).err().map(|e| e.code);
                assert_eq!(code, Some(ErrorCode::InvalidArgument), "{language:?}");
            }
            assert!(["en", "de", "haw", "su"].iter().all(|language| listen(language).is_ok()));
            let mut task = listen("en").unwrap();
            assert_eq!(task.input_kind(), InputKind::Audio);
            assert_eq!(task.push(Input::Text("hi".into())).unwrap_err().code, ErrorCode::InvalidArgument);
            assert_eq!(task.step().unwrap(), Step::Idle);
            task.finish().unwrap();
            task.finish().unwrap();
            assert_eq!(task.push(Input::Audio(vec![0.0])).unwrap_err().code, ErrorCode::InvalidState);
            assert_eq!(task.step().unwrap(), Step::Done);
            let missing = load(Path::new("no-such-folder"), 1).err().map(|e| e.code);
            assert_eq!(missing, Some(ErrorCode::Model));
        }

        /// Also prints the real-time factor and the longest steps; `--release` under `taskset` measures them.
        #[test]
        fn decoding_is_split_into_steps() {
            for (language, name, _) in CLIPS {
                let audio = clip(name);
                let mut task = listen(language).unwrap();
                let start = Instant::now();
                task.push(Input::Audio(audio.clone())).unwrap();
                task.finish().unwrap();
                let mut steps = Vec::new();
                while {
                    let at = Instant::now();
                    let step = task.step().unwrap();
                    steps.push(at.elapsed());
                    step != Step::Done
                } {}
                let spent = start.elapsed();
                let rtf = spent.as_secs_f32() / (audio.len() as f32 / RATE as f32);
                steps.sort();
                let longest = &steps[steps.len() - 3..];
                println!("{name}: RTF {rtf:.3} in {spent:?}, {} steps, longest {longest:?}", steps.len());
                // Cancelling waits for one step at most: tokens come one per step.
                assert!(steps.len() > 20 && longest[2] < spent * 2 / 3, "{name}: {longest:?} of {spent:?}");
            }
        }
    }
}
