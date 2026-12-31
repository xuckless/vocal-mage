use crate::args::{Config, config};
use crate::*;
use std::ffi::CStr;
use std::io::Write;
use std::mem::offset_of;
use std::process::{Command, Stdio};
use std::thread;
use vocal_mage::catalogue::{self, ModelInfo};
use vocal_mage::task::{Input, InputKind, Step, Task};
use vocal_mage::{Error, ErrorCode, Event, Word};

/// `(C expression, what Rust says it is)`.
macro_rules! layout {
    ($rows:ident: $($type:ident { $($field:ident),* })*) => {$(
        $rows.push((format!("sizeof({})", stringify!($type)), size_of::<$type>() as i64));
        $($rows.push((
            format!("offsetof({}, {})", stringify!($type), stringify!($field).trim_start_matches("r#")),
            offset_of!($type, $field) as i64,
        ));)*
    )*};
}

macro_rules! values {
    ($rows:ident: $($name:ident)*) => {
        $($rows.push((stringify!($name).to_owned(), i64::from($name)));)*
    };
}

/// Every struct's size and field offsets and every constant, asserted by a C compiler against the header.
#[test]
fn rust_matches_the_header() {
    let mut rows: Vec<(String, i64)> = Vec::new();
    layout! { rows:
        vm_word { text, start, end, join }
        vm_event {
            r#type, code, time, probability, words, words_len, samples, samples_len, sample_rate, text, bytes_done,
            bytes_total, warning
        }
        vm_error { code, message }
        vm_warning { code, message }
        vm_result { words, words_len, samples, samples_len, sample_rate, warnings, warnings_len }
        vm_voice { id, name, language, license, credit }
        vm_model_info {
            id, name, job, capabilities, languages, languages_len, tested_languages, tested_languages_len, voices,
            voices_len, license, credit, source, download_size
        }
        vm_model_config { struct_size, id, dir, threads }
        vm_stt_config { struct_size, language, sample_rate, context, context_len }
        vm_tts_config { struct_size, language, voice, seed }
        vm_clean_config { struct_size, language }
        vm_fetch_config { struct_size, id, cache_dir, proxy }
    }
    values! { rows:
        VM_ABI_VERSION
        VM_OK VM_TIMEOUT VM_END VM_WOULD_BLOCK VM_INVALID_ARGUMENT VM_INVALID_STATE VM_UNSUPPORTED VM_MODEL_ERROR
        VM_NETWORK_ERROR VM_INTERNAL
        VM_JOB_LISTEN VM_JOB_SPEAK VM_JOB_DETECT_LANGUAGE VM_JOB_CLEAN
        VM_CAP_PARTIALS VM_CAP_END_OF_TURN_PROBABILITY VM_CAP_CONTEXT
        VM_EVENT_SPEECH_START VM_EVENT_PARTIAL VM_EVENT_COMMIT VM_EVENT_END_OF_TURN VM_EVENT_AUDIO VM_EVENT_TEXT
        VM_EVENT_PROGRESS VM_EVENT_DONE VM_EVENT_CANCELLED VM_EVENT_ERROR VM_EVENT_WARNING
        VM_WARNING_CLIPPED_INPUT VM_WARNING_DROPPED_SPEECH VM_WARNING_SKIPPED_TEXT VM_WARNING_KEPT_ORIGINAL
        VM_WARNING_DOWNLOAD_RESTARTED
    }
    let mut source = String::from("#include <vocal_mage.h>\n");
    for (expression, value) in rows {
        source += &format!("_Static_assert(({expression}) == {value}, \"Rust has {expression} = {value}\");\n");
    }
    let mut clang = Command::new("clang")
        .args(["-fsyntax-only", "-std=c11", "-x", "c", "-I"])
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/include"))
        .arg("-")
        .stdin(Stdio::piped())
        .spawn()
        .expect("clang is needed to check the header");
    clang.stdin.take().unwrap().write_all(source.as_bytes()).unwrap();
    assert!(clang.wait().unwrap().success(), "the Rust side and the header disagree (see clang's output)");
}

/// Run `call` as an export would: its status, and what it says went wrong.
fn outcome(call: impl FnOnce() -> Result<vm_status>) -> (vm_status, vm_status, String) {
    let mut error = vm_error { code: 99, message: [1; 1020] };
    // SAFETY: writable.
    let status = unsafe { status(&mut error, call) };
    (status, error.code, read(error.message.as_ptr()))
}

/// Somewhere for a call that is not expected to fail to say why.
fn no_error() -> vm_error {
    vm_error { code: 0, message: [0; 1020] }
}

fn read(ptr: *const std::ffi::c_char) -> String {
    // SAFETY: every caller passes a string of the library's that is still alive.
    unsafe { CStr::from_ptr(ptr) }.to_str().unwrap().to_owned()
}

#[test]
fn every_error_code_has_its_status() {
    let rows = [
        (ErrorCode::WouldBlock, VM_WOULD_BLOCK),
        (ErrorCode::InvalidArgument, VM_INVALID_ARGUMENT),
        (ErrorCode::InvalidState, VM_INVALID_STATE),
        (ErrorCode::Unsupported, VM_UNSUPPORTED),
        (ErrorCode::Model, VM_MODEL_ERROR),
        (ErrorCode::Network, VM_NETWORK_ERROR),
        (ErrorCode::Internal, VM_INTERNAL),
    ];
    for (code, want) in rows {
        let name = format!("{code:?}");
        assert_eq!(outcome(|| Err(Error::new(code, name.clone()))), (want, want, name));
    }
}

#[test]
fn a_panic_stays_inside_and_is_reported() {
    type Call = fn() -> Result<vm_status>;
    let rows: [(&str, Call, &str); 2] =
        [("str", || panic!("boom"), "boom"), ("formatted", || panic!("boom {}", 2), "boom 2")];
    for (name, call, message) in rows {
        assert_eq!(outcome(call), (VM_INTERNAL, VM_INTERNAL, format!("vocal-mage panicked: {message}")), "{name}");
    }
}

#[test]
fn an_error_says_all_it_can_hold() {
    let long = |message: &str| outcome(|| Err(Error::new(ErrorCode::Model, message))).2;
    let rows = [
        ("short", "a\0b".to_owned(), "a\u{fffd}b".to_owned()),
        ("just fits", "a".repeat(1019), "a".repeat(1019)),
        ("one too many", "a".repeat(1020), "a".repeat(1016) + "..."),
        ("never half a character", "é".repeat(600), "é".repeat(508) + "..."),
    ];
    for (name, message, want) in rows {
        assert_eq!(long(&message), want, "{name}");
    }
    assert_eq!(outcome(|| Ok(VM_TIMEOUT)), (VM_TIMEOUT, VM_OK, String::new()), "success leaves nothing behind");
    // SAFETY: NULL is allowed, and refused.
    assert_eq!(unsafe { status(ptr::null_mut(), || panic!("not called")) }, VM_INVALID_ARGUMENT);
}

/// A config as a later version would see it: `added` came after the first version.
#[repr(C)]
struct Grown {
    struct_size: usize,
    first: usize,
    added: usize,
}

// SAFETY: `repr(C)`, `struct_size` first, only integers.
unsafe impl Config for Grown {
    const FIRST_SIZE: usize = offset_of!(Grown, added);
}

#[test]
fn struct_size_decides_what_is_read() {
    const WORD: usize = size_of::<usize>();
    // (name, struct_size, what `added` reads as; None: rejected)
    let rows = [
        ("zero", 0, None),
        ("only struct_size", WORD, None),
        ("one byte short of the first version", 2 * WORD - 1, None),
        ("the first version: the tail is zero", 2 * WORD, Some(0)),
        ("this version", 3 * WORD, Some(7)),
        ("a later version, with a field this one does not know", 4 * WORD, None),
        ("absurdly large", usize::MAX, None),
    ];
    for (name, struct_size, want) in rows {
        // The fourth word stands for a field this version does not know.
        let caller = [struct_size, 5, 7, 9];
        // SAFETY: aligned, and as many bytes are readable as any accepted size makes `config` copy.
        let got = unsafe { config::<Grown>(caller.as_ptr().cast()) };
        assert_eq!(got.ok().map(|c| (c.first, c.added)), want.map(|added| (5, added)), "{name}");
    }
}

#[test]
fn the_first_version_of_each_config_is_the_whole_of_it() {
    let rows = [
        ("model", vm_model_config::FIRST_SIZE, size_of::<vm_model_config>()),
        ("stt", vm_stt_config::FIRST_SIZE, size_of::<vm_stt_config>()),
        ("tts", vm_tts_config::FIRST_SIZE, size_of::<vm_tts_config>()),
        ("clean", vm_clean_config::FIRST_SIZE, size_of::<vm_clean_config>()),
        ("fetch", vm_fetch_config::FIRST_SIZE, size_of::<vm_fetch_config>()),
    ];
    for (name, first, now) in rows {
        assert_eq!(first, now, "{name}");
    }
}

/// Gives back every input as an event, then ends.
#[derive(Default)]
struct Echo {
    kind: Option<InputKind>,
    pending: Option<Event>,
    finished: bool,
}

impl Task for Echo {
    fn input_kind(&self) -> InputKind {
        self.kind.unwrap_or(InputKind::Text)
    }
    fn push(&mut self, input: Input) -> Result<()> {
        self.pending = Some(match input {
            Input::Audio(samples) => Event::Audio { samples, sample_rate: 24_000 },
            Input::Text(text) => Event::Text { text },
        });
        Ok(())
    }
    fn finish(&mut self) -> Result<()> {
        self.finished = true;
        Ok(())
    }
    fn step(&mut self) -> Result<Step> {
        Ok(match self.pending.take() {
            Some(event) => Step::Event(event),
            None if self.finished => Step::Done,
            None => Step::Idle,
        })
    }
}

fn echo(kind: InputKind) -> vm_session {
    Session::spawn(Box::new(Echo { kind: Some(kind), ..Echo::default() })).unwrap().into()
}

fn next(session: &vm_session, timeout_ms: i32) -> (vm_status, Option<&vm_event>) {
    let mut event = ptr::null();
    // SAFETY: a live session and a writable pointer.
    let status = unsafe { vm_next(session, timeout_ms, &mut event, &mut no_error()) };
    // SAFETY: NULL, or valid until the next read, and every caller is done with it by then.
    (status, unsafe { event.as_ref() })
}

/// The event's samples, as bits so that NaN compares.
fn bits(event: &vm_event) -> Vec<u32> {
    // SAFETY: an audio event's samples.
    unsafe { std::slice::from_raw_parts(event.samples, event.samples_len) }.iter().map(|s| s.to_bits()).collect()
}

#[test]
fn audio_passes_through_and_what_is_not_a_number_is_refused() {
    let session = echo(InputKind::Audio);
    let floats = [0.5, f32::MAX, -0.0];
    let ints = [i16::MIN, 0, 16384];
    // SAFETY: live session, and the lengths of the arrays.
    unsafe {
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(vm_push_f32(&session, [0.0, bad].as_ptr(), 2, &mut no_error()), VM_INVALID_ARGUMENT);
        }
        assert_eq!(vm_push_f32(&session, floats.as_ptr(), floats.len(), &mut no_error()), VM_OK);
        assert_eq!(vm_push_f32(&session, ptr::null(), 0, &mut no_error()), VM_OK, "no samples need no pointer");
        assert_eq!(vm_push_i16(&session, ints.as_ptr(), ints.len(), &mut no_error()), VM_OK);
        assert_eq!(vm_finish(&session, &mut no_error()), VM_OK);
    }
    for want in [&floats[..], &[-1.0, 0.0, 0.5]] {
        let (status, event) = next(&session, -1);
        let event = event.unwrap();
        assert_eq!((status, event.r#type, event.sample_rate), (VM_OK, VM_EVENT_AUDIO, 24_000));
        assert_eq!(bits(event), want.iter().map(|s| s.to_bits()).collect::<Vec<_>>());
        assert!(event.words.is_null() && event.text.is_null() && event.words_len == 0 && event.time == 0.0);
    }
    assert_eq!(next(&session, -1).1.unwrap().r#type, VM_EVENT_DONE);
    let (status, event) = next(&session, -1);
    assert!(status == VM_END && event.is_none());
}

#[test]
fn text_comes_back_and_the_session_moves_on() {
    let session = echo(InputKind::Text);
    let (status, event) = next(&session, 0);
    assert!(status == VM_TIMEOUT && event.is_none(), "nothing to read yet");
    let push = |text: &[u8]| {
        // SAFETY: live session and the slice's length.
        unsafe { vm_push_text(&session, text.as_ptr().cast(), text.len(), &mut no_error()) }
    };
    assert_eq!(push("héllo".as_bytes()), VM_OK);
    let (status, event) = next(&session, 5000);
    assert_eq!(status, VM_OK);
    assert_eq!(read(event.unwrap().text), "héllo");
    // (name, call, status)
    let rows: [(&str, &dyn Fn() -> vm_status, vm_status); 8] = [
        ("a NUL inside", &|| push(b"a\0b"), VM_INVALID_ARGUMENT),
        ("half a character", &|| push(&"é".as_bytes()[..1]), VM_INVALID_ARGUMENT),
        // SAFETY: rejected before the pointer is read.
        (
            "endless text",
            &|| unsafe { vm_push_text(&session, c"".as_ptr(), usize::MAX, &mut no_error()) },
            VM_INVALID_ARGUMENT,
        ),
        // SAFETY: live session and one sample.
        ("audio into text", &|| unsafe { vm_push_f32(&session, &0.0, 1, &mut no_error()) }, VM_INVALID_ARGUMENT),
        ("timeout below -1", &|| next(&session, -2).0, VM_INVALID_ARGUMENT),
        // SAFETY: live session.
        ("finish", &|| unsafe { vm_finish(&session, &mut no_error()) }, VM_OK),
        ("push after finish", &|| push(b"late"), VM_INVALID_STATE),
        ("read the end", &|| next(&session, -1).0, VM_OK),
    ];
    for (name, call, want) in rows {
        assert_eq!(call(), want, "{name}");
    }
    assert_eq!(next(&session, -1).0, VM_END);
    // SAFETY: live session.
    assert_eq!(unsafe { vm_cancel(&session, &mut no_error()) }, VM_OK, "cancel after the end is a no-op");
    assert_eq!(next(&session, 0).0, VM_END);
}

#[test]
fn every_event_becomes_its_c_view() {
    let word = |text: &str, start, join| Word { text: text.into(), start, end: start + 0.5, join };
    let words = vec![word("ni", 1.0, false), word("hao", 2.0, true)];
    let view = EventView::from(Event::Partial { words: words.clone() });
    assert_eq!(view.raw.r#type, VM_EVENT_PARTIAL);
    // Moving the view must not move what it points to.
    let view = Box::new(EventView::from(Event::Commit { words }));
    assert_eq!((view.raw.r#type, view.raw.words_len), (VM_EVENT_COMMIT, 2));
    // SAFETY: the view's own words.
    let got = unsafe { std::slice::from_raw_parts(view.raw.words, view.raw.words_len) };
    let got: Vec<_> = got.iter().map(|w| (read(w.text), w.start, w.end, w.join)).collect();
    assert_eq!(got, [("ni".to_owned(), 1.0, 1.5, 0), ("hao".to_owned(), 2.0, 2.5, 1)]);

    let error = Event::Error(Error::new(ErrorCode::Model, "broken"));
    // (event, type, code, time, probability, bytes done, bytes total, text)
    let rows = [
        (Event::SpeechStart { time: 1.5 }, VM_EVENT_SPEECH_START, 0, 1.5, 0.0, 0, 0, None),
        (Event::EndOfTurn { time: 2.0, probability: Some(0.25) }, VM_EVENT_END_OF_TURN, 0, 2.0, 0.25, 0, 0, None),
        (Event::EndOfTurn { time: 2.0, probability: None }, VM_EVENT_END_OF_TURN, 0, 2.0, -1.0, 0, 0, None),
        (Event::Text { text: "hi".into() }, VM_EVENT_TEXT, 0, 0.0, 0.0, 0, 0, Some("hi")),
        (Event::Progress { done: 3, total: 9 }, VM_EVENT_PROGRESS, 0, 0.0, 0.0, 3, 9, None),
        (Event::Done, VM_EVENT_DONE, 0, 0.0, 0.0, 0, 0, None),
        (Event::Cancelled, VM_EVENT_CANCELLED, 0, 0.0, 0.0, 0, 0, None),
        (error, VM_EVENT_ERROR, VM_MODEL_ERROR, 0.0, 0.0, 0, 0, Some("broken")),
    ];
    for (event, kind, code, time, probability, done, total, text) in rows {
        let name = format!("{event:?}");
        let raw = &EventView::from(event);
        let raw = &raw.raw;
        assert_eq!((raw.r#type, raw.code, raw.time, raw.probability), (kind, code, time, probability), "{name}");
        assert_eq!((raw.bytes_done, raw.bytes_total), (done, total), "{name}");
        assert_eq!((!raw.text.is_null()).then(|| read(raw.text)).as_deref(), text, "{name}");
        assert!(raw.words.is_null() && raw.samples.is_null(), "{name}");
        assert_eq!((raw.words_len, raw.samples_len, raw.sample_rate), (0, 0, 0), "{name}");
    }
}

#[test]
fn a_model_becomes_c_data() {
    let model: ModelInfo = serde_json::from_str(
        r#"{"id": "m", "name": "M", "job": "speak", "engine": "phonon", "languages": ["en", "fr"],
            "tested_languages": ["en"], "capabilities": {"partials": true, "context_phrases": true},
            "voices": [{"id": "v", "name": "V", "language": "fr", "license": "CC0", "credit": "someone"}],
            "license": "Apache-2.0", "credit": "us", "source": "https://example.invalid",
            "files": [{"path": "a", "url": "u", "sha256": "s", "size": 40},
                      {"path": "b", "url": "u", "sha256": "s", "size": 2}]}"#,
    )
    .unwrap();
    let info = model_info(&model);
    // SAFETY: leaked by `model_info`, with these lengths.
    let (languages, tested, voices) = unsafe {
        (
            std::slice::from_raw_parts(info.languages, info.languages_len),
            std::slice::from_raw_parts(info.tested_languages, info.tested_languages_len),
            std::slice::from_raw_parts(info.voices, info.voices_len),
        )
    };
    assert_eq!(
        [info.id, info.name, info.license, info.credit, info.source].map(read),
        ["m", "M", "Apache-2.0", "us", "https://example.invalid"]
    );
    assert_eq!((info.job, info.capabilities, info.download_size), (VM_JOB_SPEAK, VM_CAP_PARTIALS | VM_CAP_CONTEXT, 42));
    assert_eq!(languages.iter().map(|&code| read(code)).collect::<Vec<_>>(), ["en", "fr"]);
    assert_eq!(tested.iter().map(|&code| read(code)).collect::<Vec<_>>(), ["en"]);
    let [voice] = voices else { panic!("one voice") };
    assert_eq!(
        [voice.id, voice.name, voice.language, voice.license, voice.credit].map(read),
        ["v", "V", "fr", "CC0", "someone"]
    );
}

#[test]
fn the_catalogue_is_the_cores_built_once() {
    assert_eq!(vm_catalogue_len(), catalogue::models().len());
    for (i, model) in catalogue::models().iter().enumerate() {
        let info = vm_catalogue_get(i);
        assert_eq!(info, vm_catalogue_get(i), "{}", model.id);
        // SAFETY: in range, so a static entry.
        assert_eq!(read(unsafe { &*info }.id), model.id);
    }
    assert!(vm_catalogue_get(vm_catalogue_len()).is_null());
    assert!(vm_catalogue_get(usize::MAX).is_null());
}

/// Run under thread sanitizer with `just tsan`.
#[test]
fn push_next_finish_and_cancel_race_safely() {
    for round in 0..200u64 {
        let session = echo(InputKind::Text);
        let cancel = round % 2 == 0;
        let (accepted, events) = thread::scope(|scope| {
            let pusher = scope.spawn(|| {
                let mut accepted = 0;
                loop {
                    // SAFETY: a live session and the literal's length.
                    match unsafe { vm_push_text(&session, c"word".as_ptr(), 4, &mut no_error()) } {
                        VM_OK => accepted += 1,
                        VM_WOULD_BLOCK => thread::yield_now(),
                        status => {
                            assert_eq!(status, VM_INVALID_STATE);
                            return accepted;
                        }
                    }
                }
            });
            let reader = scope.spawn(|| {
                let mut events = Vec::new();
                loop {
                    match next(&session, -1) {
                        (VM_OK, Some(event)) => {
                            if event.r#type == VM_EVENT_TEXT {
                                assert_eq!(read(event.text), "word");
                            }
                            events.push(event.r#type);
                        }
                        (status, _) => {
                            assert_eq!(status, VM_END);
                            return events;
                        }
                    }
                }
            });
            thread::sleep(Duration::from_micros(round * 5));
            // SAFETY: a live session.
            let status = unsafe {
                if cancel { vm_cancel(&session, &mut no_error()) } else { vm_finish(&session, &mut no_error()) }
            };
            assert_eq!(status, VM_OK);
            (pusher.join().unwrap(), reader.join().unwrap())
        });
        let (last, before) = events.split_last().expect("a final event");
        assert!(before.iter().all(|&kind| kind == VM_EVENT_TEXT), "round {round}");
        if cancel {
            assert_eq!(*last, VM_EVENT_CANCELLED, "round {round}");
        } else {
            assert_eq!((*last, before.len()), (VM_EVENT_DONE, accepted), "round {round}");
        }
    }
}

#[test]
fn a_session_is_freed_in_any_state() {
    type Leave = fn(&vm_session);
    let rows: [Leave; 4] = [
        |_| {},
        // SAFETY: live session and one byte.
        |s| assert_eq!(unsafe { vm_push_text(s, c"a".as_ptr(), 1, &mut no_error()) }, VM_OK),
        // SAFETY: live session.
        |s| assert_eq!(unsafe { vm_finish(s, &mut no_error()) }, VM_OK),
        |s| assert_eq!(next(s, 0).0, VM_TIMEOUT),
    ];
    for leave in rows {
        let session = Box::into_raw(Box::new(echo(InputKind::Text)));
        // SAFETY: just made, and freed once.
        unsafe {
            leave(&*session);
            vm_session_free(session);
        }
    }
}
