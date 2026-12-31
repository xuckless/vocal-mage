use crate::catalogue::{self, ModelInfo};
use crate::engines::{self, Engine, Files};
use crate::task::{Checked, Input, Step, Task};
use crate::{Error, ErrorCode, Event, Result, Session, Warning, Word};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub struct ListenOptions {
    /// Exactly as in [`ModelInfo::languages`].
    pub language: String,
    /// Of the audio the caller pushes. Any rate; it is resampled inside.
    pub sample_rate: u32,
    /// Names and terms to favour. Must be empty for a model without the capability.
    pub context: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct SpeakOptions {
    pub language: String,
    /// A [`catalogue::Voice::id`].
    pub voice: String,
    /// The same seed, text and voice give the same speech, up to rounding.
    pub seed: u64,
}

#[derive(Clone, Debug)]
pub struct CleanOptions {
    pub language: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Transcript {
    pub words: Vec<Word>,
    pub warnings: Vec<Warning>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Speech {
    /// Mono.
    pub samples: Vec<f32>,
    pub sample_rate: u32,
    pub warnings: Vec<Warning>,
}

/// Give `task` its whole input, a piece at a time so that none piles up, and hand each event to `take`, on this thread.
fn run(mut task: Box<dyn Task>, inputs: impl Iterator<Item = Input>, mut take: impl FnMut(Event)) -> Result<()> {
    let mut drain = |task: &mut Box<dyn Task>| loop {
        match task.step()? {
            Step::Event(event) => take(event),
            Step::Working => {}
            end @ (Step::Idle | Step::Done) => return Result::Ok(end),
        }
    };
    for input in inputs {
        task.push(input)?;
        drain(&mut task)?;
    }
    task.finish()?;
    match drain(&mut task)? {
        Step::Done => Ok(()),
        _ => Err(Error::new(ErrorCode::Internal, "the engine stalled")),
    }
}

/// A loaded model. Cheap to clone; sessions keep it alive.
#[derive(Clone)]
pub struct Model {
    info: &'static ModelInfo,
    engine: Arc<dyn Engine>,
}

impl Model {
    /// Load catalogue model `id` from the folder holding its files. Blocks while reading; never uses the network.
    /// `threads`: how many its work may use at once.
    pub fn load(id: &str, dir: impl AsRef<Path>, threads: usize) -> Result<Self> {
        Self::open(id, Files::Folder(dir.as_ref().to_owned()), threads)
    }

    /// Load catalogue model `id` from its files' contents, by [`catalogue::File::path`]. For browsers; not every engine
    /// can.
    pub fn from_files(id: &str, files: HashMap<String, Vec<u8>>, threads: usize) -> Result<Self> {
        Self::open(id, Files::Memory(files), threads)
    }

    fn open(id: &str, files: Files, threads: usize) -> Result<Self> {
        if threads == 0 {
            return Err(Error::new(ErrorCode::InvalidArgument, "threads must be 1 or more"));
        }
        let info = catalogue::find(id)
            .ok_or_else(|| Error::new(ErrorCode::InvalidArgument, format!("unknown model {id:?}")))?;
        Ok(Self { info, engine: engines::load(info, &files, threads)? })
    }

    pub fn info(&self) -> &'static ModelInfo {
        self.info
    }

    /// Words from a whole recording. Blocks until done.
    pub fn transcribe(&self, pcm: &[f32], options: &ListenOptions) -> Result<Transcript> {
        let mut transcript = Transcript { words: Vec::new(), warnings: Vec::new() };
        let task = self.listen_task(options)?;
        let seconds = pcm.chunks(options.sample_rate as usize).map(|second| Input::Audio(second.to_vec()));
        run(task, seconds, |event| match event {
            Event::Commit { words } => transcript.words.extend(words),
            Event::Warning(warning) => transcript.warnings.push(warning),
            // Only of use live.
            _ => {}
        })?;
        Ok(transcript)
    }

    /// Audio for a whole text. Blocks until done.
    pub fn synthesize(&self, text: &str, options: &SpeakOptions) -> Result<Speech> {
        let mut speech = Speech { samples: Vec::new(), sample_rate: 0, warnings: Vec::new() };
        run(self.speak_task(options)?, std::iter::once(Input::Text(text.to_owned())), |event| match event {
            Event::Audio { samples, sample_rate } => {
                speech.samples.extend(samples);
                speech.sample_rate = sample_rate;
            }
            Event::Warning(warning) => speech.warnings.push(warning),
            _ => {}
        })?;
        if speech.samples.is_empty() {
            return Err(Error::new(ErrorCode::InvalidArgument, "the text has nothing to say in it"));
        }
        Ok(speech)
    }

    pub fn listen(&self, options: &ListenOptions) -> Result<Session> {
        Ok(Session::spawn(self.listen_task(options)?))
    }

    /// As [`Self::listen`], for callers without threads: drive the task yourself.
    pub fn listen_task(&self, options: &ListenOptions) -> Result<Box<dyn Task>> {
        if !options.context.is_empty() && !self.info.capabilities.context_phrases {
            let message = format!("{} takes no context phrases", self.info.name);
            return Err(Error::new(ErrorCode::Unsupported, message));
        }
        Ok(Box::new(Checked::new(self.engine.clone().listen(options)?)))
    }

    pub fn speak(&self, options: &SpeakOptions) -> Result<Session> {
        Ok(Session::spawn(self.speak_task(options)?))
    }

    /// As [`Self::speak`], for callers without threads: drive the task yourself.
    pub fn speak_task(&self, options: &SpeakOptions) -> Result<Box<dyn Task>> {
        self.engine.clone().speak(options)
    }

    pub fn clean(&self, options: &CleanOptions) -> Result<Session> {
        Ok(Session::spawn(self.engine.clone().clean(options)?))
    }

    /// The most likely language among `allowed` (empty: any) and its probability; `None` when nobody speaks.
    pub fn detect_language(&self, pcm: &[f32], sample_rate: u32, allowed: &[&str]) -> Result<Option<(String, f32)>> {
        crate::task::check_audio(pcm)?;
        self.engine.detect_language(pcm, sample_rate, allowed)
    }
}
