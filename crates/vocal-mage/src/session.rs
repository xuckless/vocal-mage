use crate::task::Task;
use crate::{Error, ErrorCode, Event, Result};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub enum Next {
    Event(Event),
    TimedOut,
    /// The final event has been read.
    End,
}

/// One stretch of listening, one spoken reply, one download or one text to clean. States: ROADMAP section 4.
pub struct Session {}

impl Session {
    /// Run `task` on its own thread.
    pub fn spawn(_task: Box<dyn Task>) -> Self {
        Self {}
    }

    /// Copies `pcm` and returns at once.
    pub fn push_f32(&self, _pcm: &[f32]) -> Result<()> {
        not_built()
    }

    pub fn push_i16(&self, _pcm: &[i16]) -> Result<()> {
        not_built()
    }

    pub fn push_text(&self, _text: &str) -> Result<()> {
        not_built()
    }

    pub fn finish(&self) -> Result<()> {
        not_built()
    }

    pub fn cancel(&self) -> Result<()> {
        not_built()
    }

    /// Wait up to `timeout` (`None`: for ever) for the next event.
    pub fn next(&self, _timeout: Option<Duration>) -> Result<Next> {
        not_built()
    }

    /// Every remaining event, the final one included. Blocks between them.
    pub fn events(&self) -> impl Iterator<Item = Event> + '_ {
        std::iter::from_fn(|| match self.next(None) {
            Ok(Next::Event(event)) => Some(event),
            _ => None,
        })
    }
}

fn not_built<T>() -> Result<T> {
    Err(Error::new(ErrorCode::Internal, "sessions are not built yet"))
}
