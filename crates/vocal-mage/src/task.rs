//! What an engine implements for one session.
//!
//! A task is synchronous and never waits, so a worker thread ([`crate::Session`]) and a browser worker can both drive it:
//! push input, then call `step` until it answers [`Step::Idle`].

use crate::{Error, ErrorCode, Event, Result, WarningCode};
use std::panic::{self, AssertUnwindSafe};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputKind {
    Audio,
    Text,
    /// Takes no input: the session starts out finishing.
    None,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    /// Mono, at the sample rate given in the session's options.
    Audio(Vec<f32>),
    Text(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    /// Never a final event: whoever drives the task adds those.
    Event(Event),
    /// Progress was made without an event; call again.
    Working,
    /// Nothing to do until more input or `finish`.
    Idle,
    /// Only after `finish`.
    Done,
}

pub trait Task: Send {
    fn input_kind(&self) -> InputKind;
    /// Store input; the work happens in `step`.
    fn push(&mut self, input: Input) -> Result<()>;
    /// No more input will come.
    fn finish(&mut self) -> Result<()>;
    /// Do one short piece of work. Cancelling takes effect between steps.
    fn step(&mut self) -> Result<Step>;
}

/// Run engine code. One that panics, on a damaged model say, gives an error like any other failure.
pub(crate) fn guard<T>(call: impl FnOnce() -> Result<T>) -> Result<T> {
    panic::catch_unwind(AssertUnwindSafe(call)).unwrap_or_else(|payload| {
        let cause = payload.downcast_ref::<&str>().copied().or(payload.downcast_ref::<String>().map(String::as_str));
        let message = format!("the engine panicked: {}", cause.unwrap_or("unknown cause"));
        Err(Error::new(ErrorCode::Internal, message))
    })
}

/// Audio that is not a number has no meaning to any engine.
pub(crate) fn check_audio(pcm: &[f32]) -> Result<()> {
    match pcm.iter().position(|sample| !sample.is_finite()) {
        None => Ok(()),
        Some(at) => Err(Error::new(ErrorCode::InvalidArgument, format!("sample {at} is {}", pcm[at]))),
    }
}

/// Checks the audio on its way to a listening task.
pub(crate) struct Checked {
    task: Box<dyn Task>,
    clipping: Clipping,
}

enum Clipping {
    Unseen,
    Seen(Event),
    Reported,
}

impl Checked {
    pub fn new(task: Box<dyn Task>) -> Self {
        Self { task, clipping: Clipping::Unseen }
    }
}

impl Task for Checked {
    fn input_kind(&self) -> InputKind {
        self.task.input_kind()
    }

    fn push(&mut self, input: Input) -> Result<()> {
        if let Input::Audio(pcm) = &input {
            check_audio(pcm)?;
            let loudest = pcm.iter().fold(0.0f32, |max, sample| max.max(sample.abs()));
            if loudest > 1.0 && matches!(self.clipping, Clipping::Unseen) {
                let message =
                    format!("samples reach {loudest}, outside [-1, 1]; this is reported once for each session");
                self.clipping = Clipping::Seen(Event::warning(WarningCode::ClippedInput, message));
            }
        }
        self.task.push(input)
    }

    fn finish(&mut self) -> Result<()> {
        self.task.finish()
    }

    fn step(&mut self) -> Result<Step> {
        if let Clipping::Seen(event) = &self.clipping {
            let event = event.clone();
            self.clipping = Clipping::Reported;
            return Ok(Step::Event(event));
        }
        self.task.step()
    }
}
