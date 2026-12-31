//! Phonon and Pocket TTS, both on the `ptts` crate.
//!
//! `ptts::synth` generates on threads of its own and cannot take Pocket TTS's voices, so this drives the crate's
//! streaming primitives instead: each [`Task::step`] does at most one 80 ms frame on the caller's thread.

#[cfg(all(test, feature = "model-tests", feature = "tinyasr"))]
mod model_tests;
mod pocket;
mod sentences;

use super::Engine;
use crate::catalogue::ModelInfo;
use crate::task::{Input, InputKind, Step, Task};
use crate::{Error, ErrorCode, Event, Result, SpeakOptions};
use ptts::flow_lm::{FlowLMState, NormalRng, StepInput};
use ptts::mimi::MimiDecoderState;
use ptts::plan::{self, Chunk, EosPolicy, FadeIn};
use ptts::preprocess::{Lang, Normalize};
use ptts::tok::Tok;
use ptts::transformer::{LayerAttentionState, StreamingTransformerState};
use ptts::tts_model::{MAX_TOKENS_PER_CHUNK, TTSConfig, TTSModel, TTSState};
use sentences::Splitter;
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use xn::{CpuDevice, Tensor};

/// Int8 flow LM: what Phonon's published weights are, and for Pocket TTS half the memory and twice the speed of f32.
type Q = xn::quantized::Q80F32;
/// The flow LM's attention cache.
type State = StreamingTransformerState<f32, CpuDevice>;

/// `ptts`'s own defaults. The seed is fixed and drawn from once per session, so a reply repeats (up to the rounding of
/// the thread pool) while a sentence said twice within it still differs.
const TEMPERATURE: f32 = 0.3;
const SEED: u64 = 4242424242424242;

/// What differs between the two models.
struct Flavor {
    /// Turns a voice file into the state every chunk starts from.
    prime: fn(&TTSModel<Q>, &TTSConfig, &Path) -> Result<State>,
    /// Spell out numbers and symbols before tokenizing; Phonon was trained on such text.
    normalize: bool,
    rewrites: pocket::Rewrites,
    extra_tail_frames: usize,
    /// End of speech is ignored before this: some Pocket TTS voices signal it before the first word.
    min_frames_before_end: usize,
}

struct Voice {
    path: PathBuf,
    /// Filled by the first session that uses the voice.
    primed: Mutex<Option<Arc<State>>>,
}

struct Ptts {
    model: TTSModel<Q>,
    config: TTSConfig,
    flavor: Flavor,
    info: &'static ModelInfo,
    voices: BTreeMap<String, Voice>,
}

fn failed(error: impl std::fmt::Display) -> Error {
    Error::new(ErrorCode::Model, error.to_string())
}

pub(super) fn load_phonon(info: &'static ModelInfo, dir: &Path) -> Result<Arc<dyn Engine>> {
    // Not `ptts::checkpoint`: the browser build has no such module.
    let path = dir.join("config.json");
    let unreadable = |e: &dyn std::fmt::Display| failed(format!("{}: {e}", path.display()));
    let config = std::fs::read_to_string(&path).map_err(|e| unreadable(&e))?;
    let config = serde_json::from_str(&config).map_err(|e| unreadable(&e))?;
    let flavor =
        Flavor { prime: prompt_voice, normalize: true, rewrites: &[], extra_tail_frames: 0, min_frames_before_end: 0 };
    let voices = ptts::loader::checkpoint_voices(dir);
    Ptts::load(info, dir, config, &dir.join("model.q8.gguf"), voices, flavor)
}

pub(super) fn load_pocket(info: &'static ModelInfo, dir: &Path) -> Result<Arc<dyn Engine>> {
    let language = info.languages.first().map(String::as_str).unwrap_or_default();
    let Some(&(_, rewrites)) = pocket::LANGUAGES.iter().find(|(code, _)| *code == language) else {
        return Err(failed(format!("no Pocket TTS model exists for language {language:?}")));
    };
    let config = serde_json::from_str(pocket::CONFIG).map_err(failed)?;
    let flavor = Flavor {
        prime: |_, config, path| pocket::load_voice(config, path),
        normalize: false,
        rewrites,
        extra_tail_frames: 2,
        min_frames_before_end: 6,
    };
    let voices = ptts::loader::checkpoint_voices(dir);
    Ptts::load(info, dir, config, &dir.join("model.safetensors"), voices, flavor)
}

/// Phonon's voice files are embeddings: run one through the flow LM.
fn prompt_voice(model: &TTSModel<Q>, config: &TTSConfig, path: &Path) -> Result<State> {
    let accepted = config.embeddings_ext.as_deref();
    let embedding = ptts::loader::load_voice_emb(path, accepted, model.speaker_proj(), &CpuDevice).map_err(failed)?;
    let frames = embedding.dim(1usize).map_err(failed)?;
    let mut state = model.init_flow_lm_state(1, model.voice_prompt_len(frames)).map_err(failed)?;
    model.prompt_audio(&mut state, &embedding).map_err(failed)?;
    Ok(state.flow_lm_state.transformer_state)
}

/// The error for a `what` that is not among `choices`.
fn unknown<'a>(what: &str, got: &str, choices: impl IntoIterator<Item = &'a String>) -> Error {
    let choices: Vec<&str> = choices.into_iter().map(String::as_str).collect();
    let message = format!("unknown {what} {got:?}; choose one of: {}", choices.join(", "));
    Error::new(ErrorCode::InvalidArgument, message)
}

impl Ptts {
    fn load(
        info: &'static ModelInfo,
        dir: &Path,
        config: TTSConfig,
        weights: &Path,
        voices: Vec<(String, PathBuf)>,
        flavor: Flavor,
    ) -> Result<Arc<dyn Engine>> {
        if voices.is_empty() {
            return Err(failed(format!("no voices in {}; expected voices/<id>.safetensors", dir.display())));
        }
        let voices = voices.into_iter().map(|(id, path)| (id, Voice { path, primed: Mutex::new(None) })).collect();
        let tokenizer = Tok::open(&dir.join("tokenizer.json")).map_err(failed)?;
        let vb = ptts::loader::load_weights::<Q>(weights, &CpuDevice).map_err(failed)?;
        let mut model = TTSModel::load(&vb, Box::new(tokenizer), &config, &Default::default()).map_err(failed)?;
        // Decoding the audio is the larger cost; int8 makes it about three times faster with the same words.
        model.quantize_mimi().map_err(failed)?;
        Ok(Arc::new(Self { model, config, flavor, info, voices }))
    }

    fn primed(&self, voice: &str) -> Result<Arc<State>> {
        let voice = &self.voices[voice];
        // Held while priming, so sessions that start together prime once.
        let mut primed = voice.primed.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(state) = &*primed {
            return Ok(state.clone());
        }
        let state = Arc::new((self.flavor.prime)(&self.model, &self.config, &voice.path)?);
        *primed = Some(state.clone());
        Ok(state)
    }

    /// Tokenizes one sentence, cut into pieces the model can say in one go.
    fn plan(&self, sentence: &str, normalize: Normalize) -> Result<VecDeque<Chunk>> {
        let text: String = sentence
            .chars()
            .map(|c| {
                let rewrite = self.flavor.rewrites.iter().find(|(from, _)| *from == c);
                rewrite.map_or_else(|| c.to_string(), |(_, to)| to.to_string())
            })
            .collect();
        if !text.chars().any(char::is_alphanumeric) {
            return Ok(VecDeque::new());
        }
        let tokenizer = self.model.flow_lm.conditioner.tokenizer.as_deref().ok_or_else(|| failed("no tokenizer"))?;
        let frame_rate = self.config.mimi.frame_rate;
        let chunks = plan::chunks(tokenizer, &text, normalize, MAX_TOKENS_PER_CHUNK, frame_rate).map_err(failed)?;
        let chunks = plan::fit_or_error(chunks, plan::MAX_FIT_TOKENS, tokenizer, frame_rate).map_err(failed)?;
        Ok(chunks.into())
    }

    /// Prompts the flow LM with one chunk of text, ready to generate its frames.
    fn start(&self, voice: &str, chunk: Chunk) -> Result<Utterance> {
        let primed = self.primed(voice)?;
        let voice_len = match primed.layer_states.first() {
            Some(LayerAttentionState::FlowLm(layer)) => layer.current_end,
            _ => 0,
        };
        let budget = voice_len + chunk.tokens.len() + chunk.frame_budget;
        let transformer_state = primed.with_seq_budget(budget).map_err(failed)?;
        let mut state = TTSState { flow_lm_state: FlowLMState::new(transformer_state, None) };
        self.model.prompt_text_and_bos(&mut state, &chunk.tokens).map_err(failed)?;
        Ok(Utterance {
            state,
            mimi: self.model.init_mimi_state(1).map_err(failed)?,
            latent: None,
            end: EosPolicy::new(chunk.frames_after_eos + self.flavor.extra_tail_frames),
            fade: FadeIn::new(self.model.sample_rate()),
            frame: 0,
            max_frames: chunk.frame_budget,
        })
    }
}

impl Engine for Ptts {
    fn speak(self: Arc<Self>, options: &SpeakOptions) -> Result<Box<dyn Task>> {
        let language = &options.language;
        if !self.info.languages.contains(language) {
            return Err(unknown("language", language, &self.info.languages));
        }
        let listed = self.info.voices.iter().map(|v| &v.id).find(|id| self.voices.contains_key(*id));
        let voice = match options.voice.as_ref().or(listed).or_else(|| self.voices.keys().next()) {
            Some(voice) if self.voices.contains_key(voice) => voice.clone(),
            voice => return Err(unknown("voice", voice.map_or("", String::as_str), self.voices.keys())),
        };
        let normalize = match self.flavor.normalize {
            true => Normalize::for_lang(language.parse::<Lang>().map_err(failed)?),
            false => Normalize::OFF,
        };
        Ok(Box::new(Speech {
            voice,
            normalize,
            splitter: Some(Splitter::new(language)),
            sentences: VecDeque::new(),
            chunks: VecDeque::new(),
            current: None,
            rng: NormalRng::new(TEMPERATURE, SEED).map_err(failed)?,
            engine: self,
        }))
    }
}

/// One chunk being generated.
struct Utterance {
    state: TTSState<Q>,
    mimi: MimiDecoderState<f32, CpuDevice>,
    latent: Option<Tensor<f32, CpuDevice>>,
    end: EosPolicy,
    fade: FadeIn,
    frame: usize,
    max_frames: usize,
}

impl Utterance {
    /// The next frame of audio, and whether it was the chunk's last.
    fn next_frame(&mut self, engine: &Ptts, rng: &mut NormalRng) -> Result<(Vec<f32>, bool)> {
        let input = match &self.latent {
            None => StepInput::Bos { batch: 1 },
            Some(latent) => StepInput::Latent(latent),
        };
        let (latent, at_end) = engine.model.generate_step(&mut self.state, input, rng).map_err(failed)?;
        let audio = engine.model.decode_latent(&latent, &mut self.mimi).map_err(failed)?;
        let mut samples: Vec<f32> = audio.to_vec().map_err(failed)?;
        self.fade.apply(&mut samples);
        let at_end = at_end && self.frame >= engine.flavor.min_frames_before_end;
        self.latent = Some(latent);
        self.frame += 1;
        let last = self.end.should_stop(at_end) || self.frame >= self.max_frames;
        Ok((samples, last))
    }
}

struct Speech {
    engine: Arc<Ptts>,
    voice: String,
    normalize: Normalize,
    /// `None` once the input has finished.
    splitter: Option<Splitter>,
    // Work moves from each of these to the next.
    sentences: VecDeque<String>,
    chunks: VecDeque<Chunk>,
    current: Option<Utterance>,
    rng: NormalRng,
}

impl Task for Speech {
    fn input_kind(&self) -> InputKind {
        InputKind::Text
    }

    fn push(&mut self, input: Input) -> Result<()> {
        let Input::Text(text) = input else {
            return Err(Error::new(ErrorCode::InvalidArgument, "a speaking session takes text, not audio"));
        };
        let Some(splitter) = &mut self.splitter else {
            return Err(Error::new(ErrorCode::InvalidState, "the text is already finished"));
        };
        self.sentences.extend(splitter.push(&text));
        Ok(())
    }

    fn finish(&mut self) -> Result<()> {
        self.sentences.extend(self.splitter.take().and_then(Splitter::finish));
        Ok(())
    }

    fn step(&mut self) -> Result<Step> {
        if let Some(utterance) = &mut self.current {
            let (samples, last) = utterance.next_frame(&self.engine, &mut self.rng)?;
            if last {
                self.current = None;
            }
            let sample_rate = self.engine.model.sample_rate() as u32;
            return Ok(Step::Event(Event::Audio { samples, sample_rate }));
        }
        if let Some(chunk) = self.chunks.pop_front() {
            self.current = Some(self.engine.start(&self.voice, chunk)?);
        } else if let Some(sentence) = self.sentences.pop_front() {
            self.chunks = self.engine.plan(&sentence, self.normalize)?;
        } else if self.splitter.is_some() {
            return Ok(Step::Idle);
        } else {
            return Ok(Step::Done);
        }
        Ok(Step::Working)
    }
}
