use crate::download::{CHUNK, FetchTask, TIMEOUT};
use crate::{FetchOptions, cache_dir, fetch, model_dir};
use flate2::{Compression, write::GzEncoder};
use sha2::{Digest, Sha256};
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::{env, fs, thread};
use tempfile::TempDir;
use vocal_mage::catalogue::File;
use vocal_mage::task::{Input, Step, Task};
use vocal_mage::{ErrorCode, Event, Result, Session};

/// How the local server answers.
#[derive(Clone, Copy, PartialEq)]
enum Serve {
    Ranges,
    IgnoresRange,
    /// Closes the connection half way through the first answer, then behaves.
    DropsOnce,
    NotFound,
    /// Goes silent half way through the answer, connection open, for longer than the client waits.
    Stalls,
    /// Answers only after a second, so that two clients are sure to overlap.
    Late,
}

struct Server {
    url: String,
    /// The `Range` header of each request, empty when there was none.
    ranges: Arc<Mutex<Vec<String>>>,
}

fn serve(body: Vec<u8>, how: Serve) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/file", listener.local_addr().unwrap());
    let ranges = Arc::new(Mutex::new(Vec::new()));
    let seen = ranges.clone();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut lines = BufReader::new(stream.try_clone().unwrap()).lines().map(std::result::Result::unwrap);
            let mut range = String::new();
            for line in lines.by_ref().take_while(|line| !line.is_empty()) {
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("range: ") {
                    range = value.to_string();
                }
            }
            let first = seen.lock().unwrap().is_empty();
            seen.lock().unwrap().push(range.clone());
            let from = match (how, range.strip_prefix("bytes=")) {
                (Serve::IgnoresRange, _) | (_, None) => None,
                (_, Some(spec)) => Some(spec.trim_end_matches('-').parse::<usize>().unwrap()),
            };
            let (status, rest) = match (how, from) {
                (Serve::NotFound, _) => ("404 Not Found", &body[..0]),
                (_, Some(from)) => ("206 Partial Content", &body[from..]),
                (_, None) => ("200 OK", &body[..]),
            };
            let head = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", rest.len());
            let sent = match how {
                Serve::DropsOnce if first => rest.len() / 2,
                Serve::Stalls => rest.len() / 2,
                _ => rest.len(),
            };
            if how == Serve::Late {
                thread::sleep(Duration::from_secs(1));
            }
            // A client that cancels hangs up mid-answer.
            let _ = stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(&rest[..sent]));
            if how == Serve::Stalls {
                thread::sleep(3 * TIMEOUT);
            }
        }
    });
    Server { url, ranges }
}

/// Bytes that do not compress to nothing, a few chunks long.
fn payload() -> Vec<u8> {
    let mut state = 1u32;
    (0..3 * CHUNK + 123)
        .map(|_| {
            state = state.wrapping_mul(48271) % 0x7fff_ffff;
            (state >> 7) as u8
        })
        .collect()
}

fn gzipped(data: &[u8]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

fn sha(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

fn row(path: &str, url: &str, served: &[u8], gzip: bool) -> File {
    File { path: path.into(), url: url.into(), sha256: sha(served), size: served.len() as u64, gzip }
}

/// Drive a task as a session would, to its end. Returns the progress reports.
fn drive(task: &mut FetchTask) -> Result<Vec<(u64, u64)>> {
    let mut reports = Vec::new();
    loop {
        match task.step()? {
            Step::Event(Event::Progress { done, total }) => reports.push((done, total)),
            Step::Working => {}
            Step::Done => return Ok(reports),
            other => panic!("unexpected {other:?}"),
        }
    }
}

/// A task that reaches the local server directly, whatever proxy the environment names.
fn task(dir: &Path, files: &[File]) -> FetchTask {
    let direct = ureq::Agent::config_builder().proxy(None);
    FetchTask::with_config(dir.to_path_buf(), files.to_vec(), direct).unwrap()
}

/// Run [`child_process`] in a process of its own, with `proxy` as the only proxy in its environment.
fn child(url: &str, dir: &Path, proxy: Option<&str>) -> Child {
    let mut command = Command::new(env::current_exe().unwrap());
    command.args(["--exact", "tests::child_process"]).stdout(Stdio::null());
    for name in ["ALL_PROXY", "HTTPS_PROXY", "HTTP_PROXY", "NO_PROXY"] {
        command.env_remove(name).env_remove(name.to_ascii_lowercase());
    }
    command.envs(proxy.map(|proxy| ("ALL_PROXY", proxy)));
    command.env("VOCAL_MAGE_TEST_URL", url).env("VOCAL_MAGE_TEST_DIR", dir).spawn().unwrap()
}

/// Every file below `dir`, as sorted relative paths.
fn listing(dir: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            match path.is_dir() {
                true => folders.push(path),
                false => found.push(path.strip_prefix(dir).unwrap().to_string_lossy().replace('\\', "/")),
            }
        }
    }
    found.sort();
    found
}

#[test]
fn downloads_verify_resume_and_fail_cleanly() {
    let data = payload();
    let half = data.len() / 2;
    let long = 2 * CHUNK + 10;
    struct Row {
        name: &'static str,
        serve: Serve,
        gzip: bool,
        /// Bytes of the download already in the partial file.
        partial: usize,
        /// Flip the expected checksum.
        bad_hash: bool,
        expect: std::result::Result<&'static [&'static str], ErrorCode>,
        ranges: Vec<String>,
    }
    let base = |name| Row {
        name,
        serve: Serve::Ranges,
        gzip: false,
        partial: 0,
        bad_hash: false,
        expect: Ok(&[]),
        ranges: vec![String::new()],
    };
    let ok = |name| Row { expect: Ok(&[".lock", "voices/a.bin", "voices/a.bin.ok"]), ..base(name) };
    let resumed = |from: usize| vec![format!("bytes={from}-")];
    let gz_len = gzipped(&data).len();
    let rows = [
        ok("plain"),
        Row { gzip: true, ..ok("gzip is unpacked") },
        Row { partial: half, ranges: resumed(half), ..ok("resume") },
        Row { partial: gz_len / 2, gzip: true, ranges: resumed(gz_len / 2), ..ok("resume gzip") },
        Row { partial: data.len(), ranges: vec![], ..ok("whole partial needs no request") },
        Row { partial: data.len() + 1, ..ok("oversized partial is dropped") },
        // The partial is longer than the first progress reports, and the whole answer is used as it is.
        Row { serve: Serve::IgnoresRange, partial: long, ranges: resumed(long), ..ok("server ignores range") },
        Row {
            serve: Serve::IgnoresRange,
            partial: long,
            gzip: true,
            ranges: resumed(long),
            ..ok("server ignores range, gzip")
        },
        Row { bad_hash: true, expect: Err(ErrorCode::Model), ..base("checksum mismatch") },
        Row { bad_hash: true, gzip: true, expect: Err(ErrorCode::Model), ..base("gzip checksum mismatch") },
        Row { serve: Serve::NotFound, expect: Err(ErrorCode::Network), ..base("404") },
        Row { serve: Serve::DropsOnce, expect: Err(ErrorCode::Network), ..base("server drops") },
        Row { serve: Serve::Stalls, expect: Err(ErrorCode::Network), ..base("server goes silent") },
    ];
    for case in rows {
        let name = case.name;
        let served = if case.gzip { gzipped(&data) } else { data.clone() };
        let server = serve(served.clone(), case.serve);
        let dir = TempDir::new().unwrap();
        let mut file = row("voices/a.bin", &server.url, &served, case.gzip);
        if case.bad_hash {
            file.sha256 = sha(b"something else");
        }
        if case.partial > 0 {
            let mut bytes = served.clone();
            bytes.push(0);
            bytes.truncate(case.partial);
            fs::create_dir_all(dir.path().join("voices")).unwrap();
            fs::write(dir.path().join(format!("voices/a.bin.{}.part", &file.sha256[..8])), bytes).unwrap();
        }
        let started = Instant::now();
        let got = drive(&mut task(dir.path(), &[file.clone()]));
        assert!(started.elapsed() < 2 * TIMEOUT, "{name}: {:?}", started.elapsed());
        assert_eq!(*server.ranges.lock().unwrap(), case.ranges, "{name}");
        match case.expect {
            Ok(files) => {
                let reports = got.unwrap_or_else(|e| panic!("{name}: {e}"));
                let total = file.size;
                assert_eq!(reports.last(), Some(&(total, total)), "{name}");
                assert!(reports.windows(2).all(|w| w[0].0 <= w[1].0), "{name}: {reports:?}");
                assert_eq!(fs::read(dir.path().join("voices/a.bin")).unwrap(), data, "{name}");
                assert_eq!(listing(dir.path()), files, "{name}");
            }
            Err(code) => {
                assert_eq!(got.unwrap_err().code, code, "{name}");
                assert!(!dir.path().join("voices/a.bin").exists(), "{name}");
                // A damaged download leaves nothing to resume; a lost connection keeps what arrived.
                let kept = listing(dir.path())
                    .iter()
                    .any(|f| f.ends_with(".part") && fs::metadata(dir.path().join(f)).unwrap().len() > 0);
                assert_eq!(kept, matches!(case.serve, Serve::DropsOnce | Serve::Stalls), "{name}");
            }
        }
    }
}

#[test]
fn a_dropped_download_resumes_on_the_next_run() {
    let data = payload();
    let server = serve(data.clone(), Serve::DropsOnce);
    let dir = TempDir::new().unwrap();
    let files = [row("a.bin", &server.url, &data, false)];
    let mut first = task(dir.path(), &files);
    assert_eq!(drive(&mut first).unwrap_err().code, ErrorCode::Network);
    drive(&mut task(dir.path(), &files)).unwrap();
    assert_eq!(fs::read(dir.path().join("a.bin")).unwrap(), data);
    assert_eq!(*server.ranges.lock().unwrap(), [String::new(), format!("bytes={}-", data.len() / 2)]);
}

#[test]
fn cancelling_between_steps_keeps_a_resumable_partial() {
    let data = payload();
    let server = serve(data.clone(), Serve::Ranges);
    let dir = TempDir::new().unwrap();
    let files = [row("a.bin", &server.url, &data, false)];
    let mut first = task(dir.path(), &files);
    let done = loop {
        if let Step::Event(Event::Progress { done, .. }) = first.step().unwrap() {
            break done;
        }
    };
    drop(first);
    assert!(done <= 2 * CHUNK as u64, "a report every chunk, got {done} first");
    assert!(!dir.path().join("a.bin").exists());
    drive(&mut task(dir.path(), &files)).unwrap();
    assert_eq!(fs::read(dir.path().join("a.bin")).unwrap(), data);
    assert!(server.ranges.lock().unwrap()[1].starts_with("bytes="));
}

#[test]
fn no_step_moves_more_than_a_chunk() {
    let data = payload();
    let server = serve(data.clone(), Serve::Ranges);
    let dir = TempDir::new().unwrap();
    let files = [row("a.bin", &server.url, &data, false)];
    let mut task = task(dir.path(), &files);
    let partial = dir.path().join(format!("a.bin.{}.part", &files[0].sha256[..8]));
    let mut held = 0;
    while task.step().unwrap() != Step::Done {
        let now = fs::metadata(&partial).map_or(held, |m| m.len());
        assert!(now - held <= CHUNK as u64);
        held = now;
    }
}

#[test]
fn present_files_are_skipped_and_counted() {
    let data = payload();
    let server = serve(data.clone(), Serve::Ranges);
    let dir = TempDir::new().unwrap();
    let files = [row("a.bin", &server.url, &data, false), row("b.bin", &server.url, &data, false)];
    let total = 2 * data.len() as u64;
    let requests = || server.ranges.lock().unwrap().len();
    // (name, damage done before the run, requests the run makes)
    type Damage = fn(&Path);
    let rows: [(&str, Damage, usize); 4] = [
        ("first run", |_| {}, 2),
        ("all present", |_| {}, 0),
        ("a file was cut short", |dir| fs::write(dir.join("a.bin"), b"short").unwrap(), 1),
        ("a file was never verified", |dir| fs::remove_file(dir.join("b.bin.ok")).unwrap(), 1),
    ];
    for (name, damage, expected) in rows {
        damage(dir.path());
        let before = requests();
        let reports = drive(&mut task(dir.path(), &files)).unwrap();
        assert_eq!(requests() - before, expected, "{name}");
        assert_eq!(reports.last(), Some(&(total, total)), "{name}");
        assert!(reports.iter().all(|r| r.1 == total), "{name}");
        assert_eq!(fs::read(dir.path().join("a.bin")).unwrap(), data, "{name}");
    }
}

#[test]
fn a_second_task_waits_for_the_first() {
    let data = payload();
    let server = serve(data.clone(), Serve::Ranges);
    let dir = TempDir::new().unwrap();
    let files = [row("a.bin", &server.url, &data, false)];
    let (mut first, mut second) = (task(dir.path(), &files), task(dir.path(), &files));
    // The first takes the lock and starts its download; the second can only wait.
    for _ in 0..4 {
        first.step().unwrap();
    }
    for _ in 0..3 {
        assert_eq!(second.step().unwrap(), Step::Working);
    }
    assert_eq!(server.ranges.lock().unwrap().len(), 1);
    drive(&mut first).unwrap();
    assert_eq!(drive(&mut second).unwrap(), [(data.len() as u64, data.len() as u64)]);
    assert_eq!(server.ranges.lock().unwrap().len(), 1);
    assert_eq!(fs::read(dir.path().join("a.bin")).unwrap(), data);
}

/// The other process of the tests below: fetches what [`child`] names, as an app would. Otherwise does nothing.
#[test]
fn child_process() {
    let (Ok(url), Some(dir)) = (env::var("VOCAL_MAGE_TEST_URL"), env::var_os("VOCAL_MAGE_TEST_DIR")) else {
        return;
    };
    let files = vec![row("a.bin", &url, &payload(), false)];
    drive(&mut FetchTask::new(dir.into(), files).unwrap()).unwrap();
}

#[test]
fn two_processes_fetch_one_model_once() {
    let data = payload();
    let server = serve(data.clone(), Serve::Late);
    let dir = TempDir::new().unwrap();
    for mut process in [child(&server.url, dir.path(), None), child(&server.url, dir.path(), None)] {
        assert!(process.wait().unwrap().success());
    }
    assert_eq!(server.ranges.lock().unwrap().len(), 1);
    assert_eq!(fs::read(dir.path().join("a.bin")).unwrap(), data);
    assert_eq!(listing(dir.path()), [".lock", "a.bin", "a.bin.ok"]);
}

#[test]
fn a_proxy_from_the_environment_is_used() {
    let data = payload();
    let proxy = serve(data.clone(), Serve::Ranges);
    let dir = TempDir::new().unwrap();
    // The name never resolves, so only the proxy can answer for it.
    let mut process = child("http://models.invalid/file", dir.path(), Some(&proxy.url));
    assert!(process.wait().unwrap().success());
    assert_eq!(proxy.ranges.lock().unwrap().len(), 1);
    assert_eq!(fs::read(dir.path().join("a.bin")).unwrap(), data);
}

#[test]
fn a_download_takes_no_input() {
    let dir = TempDir::new().unwrap();
    let mut task = task(dir.path(), &[]);
    assert_eq!(task.push(Input::Text("x".into())).unwrap_err().code, ErrorCode::InvalidState);
    assert_eq!(task.finish(), Ok(()));
    assert_eq!(drive(&mut task), Ok(vec![]));
}

#[test]
fn paths_that_leave_the_folder_are_refused() {
    let rows = [
        ("plain", "a.bin", true),
        ("nested", "voices/a.bin", true),
        ("empty", "", false),
        ("parent", "../a.bin", false),
        ("inner parent", "voices/../../a.bin", false),
        ("absolute", "/etc/a.bin", false),
        ("backslash", "..\\a.bin", false),
        ("drive", "C:a.bin", false),
    ];
    for (name, path, allowed) in rows {
        let file = row(path, "http://unused", b"", false);
        assert_eq!(FetchTask::new(PathBuf::from("."), vec![file]).is_ok(), allowed, "{name}");
    }
}

#[test]
fn options_name_one_folder_per_known_model() {
    let options = |model: &str| FetchOptions { model: model.into(), cache_dir: Some("/cache".into()) };
    assert_eq!(model_dir(&options("tinylid")).unwrap(), Path::new("/cache/tinylid"));
    assert_eq!(model_dir(&options("../x")).unwrap_err().code, ErrorCode::InvalidArgument);
    assert_eq!(fetch(&options("no-such-model")).err().unwrap().code, ErrorCode::InvalidArgument);
}

#[test]
fn the_cache_folder_follows_the_system() {
    type Vars = &'static [(&'static str, &'static str)];
    let rows: [(&str, &str, Vars, Option<&str>); 9] = [
        ("override wins", "linux", &[("VOCAL_MAGE_CACHE", "/m"), ("HOME", "/h")], Some("/m")),
        ("xdg", "linux", &[("XDG_CACHE_HOME", "/x"), ("HOME", "/h")], Some("/x/vocal-mage/models")),
        ("home", "linux", &[("HOME", "/h")], Some("/h/.cache/vocal-mage/models")),
        ("empty xdg", "linux", &[("XDG_CACHE_HOME", ""), ("HOME", "/h")], Some("/h/.cache/vocal-mage/models")),
        ("relative xdg", "freebsd", &[("XDG_CACHE_HOME", "x"), ("HOME", "/h")], Some("/h/.cache/vocal-mage/models")),
        ("mac", "macos", &[("XDG_CACHE_HOME", "/x"), ("HOME", "/h")], Some("/h/Library/Caches/vocal-mage/models")),
        ("windows", "windows", &[("LOCALAPPDATA", "/l"), ("HOME", "/h")], Some("/l/vocal-mage/models")),
        ("windows without it", "windows", &[("HOME", "/h")], None),
        ("nothing set", "linux", &[], None),
    ];
    for (name, os, vars, expected) in rows {
        let got = cache_dir(os, |key| vars.iter().find(|v| v.0 == key).map(|v| OsString::from(v.1)));
        assert_eq!(got.ok(), expected.map(PathBuf::from), "{name}");
    }
}

#[test]
#[ignore = "fails until Session is built: remove this attribute when the session lane is merged"]
fn a_session_runs_a_download() {
    let data = payload();
    let server = serve(data.clone(), Serve::Ranges);
    let dir = TempDir::new().unwrap();
    let session = Session::spawn(Box::new(task(dir.path(), &[row("a.bin", &server.url, &data, false)])));
    let events: Vec<_> = session.events().collect();
    let total = data.len() as u64;
    assert_eq!(events[events.len() - 2..], [Event::Progress { done: total, total }, Event::Done]);
    assert_eq!(fs::read(dir.path().join("a.bin")).unwrap(), data);
}

/// `cargo test -p vocal-mage-fetch -- --ignored network`. Set `VOCAL_MAGE_KEEP` to keep what was fetched.
#[test]
#[ignore = "uses the network: about 6 MB from huggingface.co"]
fn network_fetches_the_language_detector() {
    let temp = TempDir::new().unwrap();
    let dir = std::env::var_os("VOCAL_MAGE_KEEP").map_or_else(|| temp.path().to_path_buf(), PathBuf::from);
    let info = vocal_mage::catalogue::find("tinylid").unwrap();
    let reports = drive(&mut FetchTask::new(dir.clone(), info.files.clone()).unwrap()).unwrap();
    let total = info.files.iter().map(|f| f.size).sum();
    assert_eq!(reports.last(), Some(&(total, total)));
    assert!(fs::read(dir.join("tinylid.bin")).unwrap().starts_with(b"TLID"));
}
