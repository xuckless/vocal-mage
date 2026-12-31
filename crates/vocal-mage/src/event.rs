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

/// Something short of failure that changed the result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WarningCode {
    /// Samples outside [-1, 1] were pushed; they are used as they are.
    ClippedInput,
    /// Speech was heard but its transcript was not trustworthy and is left out, whole or in part.
    DroppedSpeech,
    /// Text was not spoken, whole or in part.
    SkippedText,
    /// Cleanup was not trustworthy; the text comes back as it was given.
    KeptOriginal,
    /// A partial download could not be continued and began again.
    DownloadRestarted,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Warning {
    pub code: WarningCode,
    pub message: String,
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
    Warning(Warning),
    // Exactly one of these ends every session.
    Done,
    Cancelled,
    Error(Error),
}

impl Event {
    pub fn warning(code: WarningCode, message: impl Into<String>) -> Self {
        Event::Warning(Warning { code, message: message.into() })
    }

    pub fn is_final(&self) -> bool {
        matches!(self, Event::Done | Event::Cancelled | Event::Error(_))
    }
}
