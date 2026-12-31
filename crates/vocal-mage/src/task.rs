//! What an engine implements for one session.
//!
//! A task is synchronous and never waits, so a worker thread ([`crate::Session`]) and a browser worker can both drive it:
//! push input, then call `step` until it answers [`Step::Idle`].

use crate::{Event, Result};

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
