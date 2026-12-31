//! The header's types and constants, and how core values become them.

use std::ffi::{CString, c_char};
use std::sync::LazyLock;
use vocal_mage::catalogue::{self, Job, ModelInfo};
use vocal_mage::{ErrorCode, Event, Speech, Transcript, Warning, WarningCode, Word};

pub type vm_status = i32;
pub const VM_OK: vm_status = 0;
pub const VM_TIMEOUT: vm_status = 1;
pub const VM_END: vm_status = 2;
pub const VM_WOULD_BLOCK: vm_status = 3;
pub const VM_INVALID_ARGUMENT: vm_status = -1;
pub const VM_INVALID_STATE: vm_status = -2;
pub const VM_UNSUPPORTED: vm_status = -3;
pub const VM_MODEL_ERROR: vm_status = -4;
pub const VM_NETWORK_ERROR: vm_status = -5;
pub const VM_INTERNAL: vm_status = -6;

pub const VM_ABI_VERSION: u32 = 1;

pub type vm_job = i32;
pub const VM_JOB_LISTEN: vm_job = 0;
pub const VM_JOB_SPEAK: vm_job = 1;
pub const VM_JOB_DETECT_LANGUAGE: vm_job = 2;
pub const VM_JOB_CLEAN: vm_job = 3;

pub const VM_CAP_PARTIALS: u32 = 1;
pub const VM_CAP_END_OF_TURN_PROBABILITY: u32 = 2;
pub const VM_CAP_CONTEXT: u32 = 4;

pub type vm_event_type = i32;
pub const VM_EVENT_SPEECH_START: vm_event_type = 0;
pub const VM_EVENT_PARTIAL: vm_event_type = 1;
pub const VM_EVENT_COMMIT: vm_event_type = 2;
pub const VM_EVENT_END_OF_TURN: vm_event_type = 3;
pub const VM_EVENT_AUDIO: vm_event_type = 4;
pub const VM_EVENT_TEXT: vm_event_type = 5;
pub const VM_EVENT_PROGRESS: vm_event_type = 6;
pub const VM_EVENT_DONE: vm_event_type = 7;
pub const VM_EVENT_CANCELLED: vm_event_type = 8;
pub const VM_EVENT_ERROR: vm_event_type = 9;
pub const VM_EVENT_WARNING: vm_event_type = 10;

pub type vm_warning_code = i32;
pub const VM_WARNING_CLIPPED_INPUT: vm_warning_code = 0;
pub const VM_WARNING_DROPPED_SPEECH: vm_warning_code = 1;
pub const VM_WARNING_SKIPPED_TEXT: vm_warning_code = 2;
pub const VM_WARNING_KEPT_ORIGINAL: vm_warning_code = 3;
pub const VM_WARNING_DOWNLOAD_RESTARTED: vm_warning_code = 4;

#[repr(C)]
pub struct vm_error {
    pub code: vm_status,
    pub message: [c_char; 1020],
}

#[repr(C)]
pub struct vm_warning {
    pub code: vm_warning_code,
    pub message: *const c_char,
}

#[repr(C)]
pub struct vm_word {
    pub text: *const c_char,
    pub start: f32,
    pub end: f32,
    pub join: i32,
}

#[repr(C)]
#[derive(Default)]
pub struct vm_event {
    pub r#type: vm_event_type,
    pub code: vm_status,
    pub time: f32,
    pub probability: f32,
    pub words: *const vm_word,
    pub words_len: usize,
    pub samples: *const f32,
    pub samples_len: usize,
    pub sample_rate: u32,
    pub text: *const c_char,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub warning: vm_warning_code,
}

#[repr(C)]
#[derive(Default)]
pub struct vm_result {
    pub words: *const vm_word,
    pub words_len: usize,
    pub samples: *const f32,
    pub samples_len: usize,
    pub sample_rate: u32,
    pub warnings: *const vm_warning,
    pub warnings_len: usize,
}

#[repr(C)]
pub struct vm_voice {
    pub id: *const c_char,
    pub name: *const c_char,
    pub language: *const c_char,
    pub license: *const c_char,
    pub credit: *const c_char,
}

#[repr(C)]
pub struct vm_model_info {
    pub id: *const c_char,
    pub name: *const c_char,
    pub job: vm_job,
    pub capabilities: u32,
    pub languages: *const *const c_char,
    pub languages_len: usize,
    pub tested_languages: *const *const c_char,
    pub tested_languages_len: usize,
    pub voices: *const vm_voice,
    pub voices_len: usize,
    pub license: *const c_char,
    pub credit: *const c_char,
    pub source: *const c_char,
    pub download_size: u64,
}

#[repr(C)]
pub struct vm_model_config {
    pub struct_size: usize,
    pub id: *const c_char,
    pub dir: *const c_char,
    pub threads: u32,
}

#[repr(C)]
pub struct vm_stt_config {
    pub struct_size: usize,
    pub language: *const c_char,
    pub sample_rate: u32,
    pub context: *const *const c_char,
    pub context_len: usize,
}

#[repr(C)]
pub struct vm_tts_config {
    pub struct_size: usize,
    pub language: *const c_char,
    pub voice: *const c_char,
    pub seed: u64,
}

#[repr(C)]
pub struct vm_clean_config {
    pub struct_size: usize,
    pub language: *const c_char,
}

#[repr(C)]
pub struct vm_fetch_config {
    pub struct_size: usize,
    pub id: *const c_char,
    pub cache_dir: *const c_char,
    pub proxy: *const c_char,
}

pub fn status_of(code: ErrorCode) -> vm_status {
    match code {
        ErrorCode::WouldBlock => VM_WOULD_BLOCK,
        ErrorCode::InvalidArgument => VM_INVALID_ARGUMENT,
        ErrorCode::InvalidState => VM_INVALID_STATE,
        ErrorCode::Unsupported => VM_UNSUPPORTED,
        ErrorCode::Model => VM_MODEL_ERROR,
        ErrorCode::Network => VM_NETWORK_ERROR,
        ErrorCode::Internal => VM_INTERNAL,
    }
}

fn warning_of(code: WarningCode) -> vm_warning_code {
    match code {
        WarningCode::ClippedInput => VM_WARNING_CLIPPED_INPUT,
        WarningCode::DroppedSpeech => VM_WARNING_DROPPED_SPEECH,
        WarningCode::SkippedText => VM_WARNING_SKIPPED_TEXT,
        WarningCode::KeptOriginal => VM_WARNING_KEPT_ORIGINAL,
        WarningCode::DownloadRestarted => VM_WARNING_DOWNLOAD_RESTARTED,
    }
}

/// C strings end at the first NUL, so one inside is shown as U+FFFD. No input has any: `vm_push_text` rejects them.
pub fn c_string(text: &str) -> CString {
    CString::new(text.replace('\0', "\u{fffd}")).expect("every NUL was replaced")
}

fn leak_str(text: &str) -> *const c_char {
    c_string(text).into_raw()
}

fn leak_list<T>(items: impl Iterator<Item = T>) -> (*const T, usize) {
    let items = Vec::leak(items.collect());
    (items.as_ptr(), items.len())
}

/// The catalogue as C data. Everything it points to is leaked: it lives as long as the process.
pub struct Catalogue(pub Vec<vm_model_info>);

// SAFETY: built once and never written again, and every pointer in it aims at leaked data that is never written.
unsafe impl Send for Catalogue {}
// SAFETY: as above.
unsafe impl Sync for Catalogue {}

pub static CATALOGUE: LazyLock<Catalogue> =
    LazyLock::new(|| Catalogue(catalogue::models().iter().map(model_info).collect()));

pub fn model_info(model: &ModelInfo) -> vm_model_info {
    let (languages, languages_len) = leak_list(model.languages.iter().map(|code| leak_str(code)));
    let (tested_languages, tested_languages_len) = leak_list(model.tested_languages.iter().map(|code| leak_str(code)));
    let (voices, voices_len) = leak_list(model.voices.iter().map(|voice| vm_voice {
        id: leak_str(&voice.id),
        name: leak_str(&voice.name),
        language: leak_str(&voice.language),
        license: leak_str(&voice.license),
        credit: leak_str(&voice.credit),
    }));
    let capabilities = [
        (model.capabilities.partials, VM_CAP_PARTIALS),
        (model.capabilities.end_of_turn_probability, VM_CAP_END_OF_TURN_PROBABILITY),
        (model.capabilities.context_phrases, VM_CAP_CONTEXT),
    ];
    vm_model_info {
        id: leak_str(&model.id),
        name: leak_str(&model.name),
        job: match model.job {
            Job::Listen => VM_JOB_LISTEN,
            Job::Speak => VM_JOB_SPEAK,
            Job::DetectLanguage => VM_JOB_DETECT_LANGUAGE,
            Job::Clean => VM_JOB_CLEAN,
        },
        capabilities: capabilities.iter().filter(|(has, _)| *has).map(|(_, bit)| bit).sum(),
        languages,
        languages_len,
        tested_languages,
        tested_languages_len,
        voices,
        voices_len,
        license: leak_str(&model.license),
        credit: leak_str(&model.credit),
        source: leak_str(&model.source),
        download_size: model.files.iter().map(|file| file.size).sum(),
    }
}

/// The texts that the words point to, and the words.
fn c_words(words: &[Word]) -> (Vec<CString>, Vec<vm_word>) {
    let texts: Vec<CString> = words.iter().map(|word| c_string(&word.text)).collect();
    let words = words
        .iter()
        .zip(&texts)
        .map(|(word, text)| vm_word { text: text.as_ptr(), start: word.start, end: word.end, join: word.join.into() })
        .collect();
    (texts, words)
}

/// A one-call result, owning everything `raw` points to. `raw` is first, so a pointer to one is a pointer to the other.
#[repr(C)]
pub struct ResultView {
    raw: vm_result,
    words: Vec<vm_word>,
    texts: Vec<CString>,
    samples: Vec<f32>,
    warnings: Vec<vm_warning>,
}

impl ResultView {
    fn new(words: &[Word], samples: Vec<f32>, sample_rate: u32, warnings: &[Warning]) -> Self {
        let (mut texts, words) = c_words(words);
        let messages: Vec<CString> = warnings.iter().map(|warning| c_string(&warning.message)).collect();
        let warnings: Vec<vm_warning> = warnings
            .iter()
            .zip(&messages)
            .map(|(warning, message)| vm_warning { code: warning_of(warning.code), message: message.as_ptr() })
            .collect();
        // The strings' own buffers stay where they are.
        texts.extend(messages);
        let raw = vm_result {
            words: words.as_ptr(),
            words_len: words.len(),
            samples: samples.as_ptr(),
            samples_len: samples.len(),
            sample_rate,
            warnings: warnings.as_ptr(),
            warnings_len: warnings.len(),
        };
        Self { raw, words, texts, samples, warnings }
    }
}

impl From<Transcript> for ResultView {
    fn from(transcript: Transcript) -> Self {
        Self::new(&transcript.words, Vec::new(), 0, &transcript.warnings)
    }
}

impl From<Speech> for ResultView {
    fn from(speech: Speech) -> Self {
        Self::new(&[], speech.samples, speech.sample_rate, &speech.warnings)
    }
}

/// One event as C sees it, owning everything `raw` points to.
#[derive(Default)]
pub struct EventView {
    pub raw: vm_event,
    words: Vec<vm_word>,
    texts: Vec<CString>,
    samples: Vec<f32>,
}

// SAFETY: the pointers in `raw` and `words` aim only at this value's own heap buffers, which move with it.
unsafe impl Send for EventView {}

impl EventView {
    fn set_words(&mut self, words: Vec<Word>) {
        (self.texts, self.words) = c_words(&words);
        self.raw.words = self.words.as_ptr();
        self.raw.words_len = self.words.len();
    }

    fn set_text(&mut self, text: &str) {
        self.texts = vec![c_string(text)];
        self.raw.text = self.texts[0].as_ptr();
    }
}

impl From<Event> for EventView {
    /// Fields an event's type does not name stay zero.
    fn from(event: Event) -> Self {
        let mut view = Self::default();
        view.raw.r#type = match event {
            Event::SpeechStart { time } => {
                view.raw.time = time;
                VM_EVENT_SPEECH_START
            }
            Event::Partial { words } => {
                view.set_words(words);
                VM_EVENT_PARTIAL
            }
            Event::Commit { words } => {
                view.set_words(words);
                VM_EVENT_COMMIT
            }
            Event::EndOfTurn { time, probability } => {
                view.raw.time = time;
                view.raw.probability = probability.unwrap_or(-1.0);
                VM_EVENT_END_OF_TURN
            }
            Event::Audio { samples, sample_rate } => {
                view.samples = samples;
                view.raw.samples = view.samples.as_ptr();
                view.raw.samples_len = view.samples.len();
                view.raw.sample_rate = sample_rate;
                VM_EVENT_AUDIO
            }
            Event::Text { text } => {
                view.set_text(&text);
                VM_EVENT_TEXT
            }
            Event::Progress { done, total } => {
                view.raw.bytes_done = done;
                view.raw.bytes_total = total;
                VM_EVENT_PROGRESS
            }
            Event::Warning(warning) => {
                view.raw.warning = warning_of(warning.code);
                view.set_text(&warning.message);
                VM_EVENT_WARNING
            }
            Event::Done => VM_EVENT_DONE,
            Event::Cancelled => VM_EVENT_CANCELLED,
            Event::Error(error) => {
                view.raw.code = status_of(error.code);
                view.set_text(&error.message);
                VM_EVENT_ERROR
            }
        };
        view
    }
}
