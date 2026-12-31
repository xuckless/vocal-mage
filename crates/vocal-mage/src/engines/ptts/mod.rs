//! Phonon and Pocket TTS, both on the `ptts` crate.
//!
//! `ptts::synth` generates on threads of its own and cannot take Pocket TTS's voices, so this drives the crate's
//! streaming primitives instead: each [`Task::step`] does at most one 80 ms frame on the caller's thread.

#[cfg(all(test, feature = "model-tests", feature = "tinyasr"))]
mod model_tests;
mod pocket;
mod sentences;

use super::{Engine, Files};
use crate::catalogue::ModelInfo;
use crate::task::{Input, InputKind, Step, Task};
use crate::{Error, ErrorCode, Event, Result, SpeakOptions, WarningCode};
use ptts::flow_lm::{FlowLMState, NormalRng, StepInput};
use ptts::mimi::MimiDecoderState;
use ptts::plan::{self, Chunk, EosPolicy, FadeIn};
use ptts::preprocess::{Lang, Normalize};
use ptts::tok::Tok;
use ptts::transformer::{LayerAttentionState, StreamingTransformerState};
use ptts::tts_model::{MAX_TOKENS_PER_CHUNK, TTSConfig, TTSModel, TTSState};
use sentences::Splitter;
use std::collections::{BTreeMap, VecDeque};
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use xn::nn::VB;
use xn::{CpuDevice, Tensor};

/// Int8 flow LM: what Phonon's published weights are, and for Pocket TTS half the memory and twice the speed of f32.
type Q = xn::quantized::Q80F32;
type Weights = xn::nn::Path<CpuDevice>;
/// The flow LM's attention cache.
type State = StreamingTransformerState<f32, CpuDevice>;

/// How much delivery varies, as `ptts` recommends.
const TEMPERATURE: f32 = 0.3;

/// The runtime under `ptts` has one set of threads for the whole process, fixed when first used. So the first model
/// decides, and one that asks for another number is refused rather than given what it did not ask for.
fn claim_threads(threads: usize) -> Result<()> {
    static CLAIMED: OnceLock<usize> = OnceLock::new();
    let claimed = *CLAIMED.get_or_init(|| {
        #[cfg(not(target_arch = "wasm32"))]
        xn::threadpool::start_pool_with(
            // The runtime's own spin budget, given so that it is not looked up in the environment.
            xn::threadpool::PoolConfig { workers: threads - 1, spin_budget: Some(5_000) },
            |work| {
                std::thread::spawn(work);
            },
        );
        threads
    });
    if claimed == threads {
        return Ok(());
    }
    let message = format!(
        "speaking models share one set of threads in a process, and it already has {claimed}: load this with {claimed} too"
    );
    Err(Error::new(ErrorCode::InvalidArgument, message))
}

/// What differs between the two models.
struct Flavor {
    /// Turns a voice file into the state every chunk starts from.
    prime: fn(&TTSModel<Q>, &TTSConfig, &[u8]) -> Result<State>,
    /// Spell out numbers and symbols before tokenizing; Phonon was trained on such text.
    normalize: bool,
    rewrites: pocket::Rewrites,
    extra_tail_frames: usize,
    /// End of speech is ignored before this: some Pocket TTS voices signal it before the first word.
    min_frames_before_end: usize,
}

enum VoiceFile {
    Path(PathBuf),
    Bytes(Vec<u8>),
}

struct Voice {
    file: VoiceFile,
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

pub(super) fn load_phonon(info: &'static ModelInfo, files: &Files, threads: usize) -> Result<Arc<dyn Engine>> {
    // Not `ptts::checkpoint`: the browser build has no such module.
    let config =
        serde_json::from_slice(&files.read("config.json")?).map_err(|e| failed(format!("config.json: {e}")))?;
    let flavor =
        Flavor { prime: prompt_voice, normalize: true, rewrites: &[], extra_tail_frames: 0, min_frames_before_end: 0 };
    let weights = Cursor::new(files.read("model.q8.gguf")?);
    let weights = VB::load_gguf_with_key_map(weights, CpuDevice, ptts::loader::remap_key).map_err(failed)?.root();
    claim_threads(threads)?;
    Ptts::load(info, files, config, weights, flavor)
}

pub(super) fn load_pocket(info: &'static ModelInfo, files: &Files, threads: usize) -> Result<Arc<dyn Engine>> {
    let language = info.languages.first().map(String::as_str).unwrap_or_default();
    let Some(&(_, rewrites)) = pocket::LANGUAGES.iter().find(|(code, _)| *code == language) else {
        return Err(failed(format!("no Pocket TTS model exists for language {language:?}")));
    };
    let config = serde_json::from_str(pocket::CONFIG).map_err(failed)?;
    let flavor = Flavor {
        prime: |_, config, file| pocket::load_voice(config, file),
        normalize: false,
        rewrites,
        extra_tail_frames: 2,
        min_frames_before_end: 6,
    };
    let weights = files.folder()?.join("model.safetensors");
    let weights = ptts::loader::load_weights::<Q>(&weights, &CpuDevice).map_err(failed)?;
    claim_threads(threads)?;
    Ptts::load(info, files, config, weights, flavor)
}

/// Phonon's voice files are embeddings: run one through the flow LM.
fn prompt_voice(model: &TTSModel<Q>, config: &TTSConfig, file: &[u8]) -> Result<State> {
    let accepted = config.embeddings_ext.as_deref();
    let embedding = ptts::loader::load_voice_emb_from_bytes(file, accepted, model.speaker_proj(), &CpuDevice);
    let embedding = embedding.map_err(failed)?;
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
        files: &Files,
        config: TTSConfig,
        weights: Weights,
        flavor: Flavor,
    ) -> Result<Arc<dyn Engine>> {
        let voices: Vec<(String, VoiceFile)> = match files {
            Files::Folder(dir) => {
                ptts::loader::checkpoint_voices(dir).into_iter().map(|(id, path)| (id, VoiceFile::Path(path))).collect()
            }
            Files::Memory(files) => files
                .iter()
                .filter_map(|(path, bytes)| {
                    let id = path.strip_prefix("voices/")?.strip_suffix(".safetensors")?;
                    Some((id.to_owned(), VoiceFile::Bytes(bytes.clone())))
                })
                .collect(),
        };
        if voices.is_empty() {
            return Err(failed("no voices; expected voices/<id>.safetensors"));
        }
        let voices = voices.into_iter().map(|(id, file)| (id, Voice { file, primed: Mutex::new(None) })).collect();
        let tokenizer = Tok::from_bytes(&files.read("tokenizer.json")?).map_err(failed)?;
        let mut model = TTSModel::load(&weights, Box::new(tokenizer), &config, &Default::default()).map_err(failed)?;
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
        let read;
        let file = match &voice.file {
            VoiceFile::Bytes(bytes) => bytes,
            VoiceFile::Path(path) => {
                read = std::fs::read(path).map_err(|e| failed(format!("{}: {e}", path.display())))?;
                &read
            }
        };
        let state = Arc::new((self.flavor.prime)(&self.model, &self.config, file)?);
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
            overran: false,
        })
    }
}

impl Engine for Ptts {
    fn speak(self: Arc<Self>, options: &SpeakOptions) -> Result<Box<dyn Task>> {
        let language = &options.language;
        if !self.info.languages.contains(language) {
            return Err(unknown("language", language, &self.info.languages));
        }
        if !self.voices.contains_key(&options.voice) {
            return Err(unknown("voice", &options.voice, self.voices.keys()));
        }
        let normalize = match self.flavor.normalize {
            true => Normalize::for_lang(language.parse::<Lang>().map_err(failed)?),
            false => Normalize::OFF,
        };
        Ok(Box::new(Speech {
            voice: options.voice.clone(),
            normalize,
            splitter: Some(Splitter::new(language)),
            sentences: VecDeque::new(),
            chunks: VecDeque::new(),
            current: None,
            rng: NormalRng::new(TEMPERATURE, options.seed).map_err(failed)?,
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
    /// Cut off at `max_frames` before the model said it was done; to be reported.
    overran: bool,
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
        let ended = self.end.should_stop(at_end);
        self.overran = !ended && self.frame >= self.max_frames;
        Ok((samples, ended || self.overran))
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
            if utterance.overran {
                self.current = None;
                let message = "a sentence ran past the length the model allows; its end may be missing";
                return Ok(Step::Event(Event::warning(WarningCode::SkippedText, message)));
            }
            let (samples, last) = utterance.next_frame(&self.engine, &mut self.rng)?;
            if last && !utterance.overran {
                self.current = None;
            }
            let sample_rate = self.engine.model.sample_rate() as u32;
            return Ok(Step::Event(Event::Audio { samples, sample_rate }));
        }
        if let Some(chunk) = self.chunks.pop_front() {
            self.current = Some(self.engine.start(&self.voice, chunk)?);
        } else if let Some(sentence) = self.sentences.pop_front() {
            self.chunks = self.engine.plan(&sentence, self.normalize)?;
            if self.chunks.is_empty() {
                let message = format!("nothing to say in {sentence:?}");
                return Ok(Step::Event(Event::warning(WarningCode::SkippedText, message)));
            }
        } else if self.splitter.is_some() {
            return Ok(Step::Idle);
        } else {
            return Ok(Step::Done);
        }
        Ok(Step::Working)
    }
}
