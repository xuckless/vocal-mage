use crate::Error;

#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub text: String,
    /// Seconds from the start of the session.
    pub start: f32,
    pub end: f32,
    /// Written without a space before it (Chinese, Khmer).
    pub join: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// The user began to talk: the cue to stop speaking.
    SpeechStart {
        time: f32,
    },
    /// Words that may still change. Replaces the previous `Partial`.
    Partial {
        words: Vec<Word>,
    },
    /// Final words, following all earlier commits.
    Commit {
        words: Vec<Word>,
    },
    /// `probability` is `None` when the model gives none.
    EndOfTurn {
        time: f32,
        probability: Option<f32>,
    },
    Audio {
        samples: Vec<f32>,
        sample_rate: u32,
    },
    /// A piece of cleaned text, following all earlier pieces.
    Text {
        text: String,
    },
    Progress {
        done: u64,
        total: u64,
    },
    // Exactly one of these ends every session.
    Done,
    Cancelled,
    Error(Error),
}

impl Event {
    pub fn is_final(&self) -> bool {
        matches!(self, Event::Done | Event::Cancelled | Event::Error(_))
    }
}
