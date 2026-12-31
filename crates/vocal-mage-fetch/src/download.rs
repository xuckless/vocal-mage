//! The download as a [`Task`]: each step moves at most [`CHUNK`] bytes, so cancelling takes effect quickly.

use crate::stays_inside;
use flate2::write::GzDecoder;
use sha2::{Digest, Sha256};
use std::fs::{self, TryLockError};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;
use std::{mem, thread};
use ureq::config::ConfigBuilder;
use ureq::tls::{RootCerts, TlsConfig};
use ureq::typestate::AgentScope;
use vocal_mage::catalogue::File;
use vocal_mage::task::{Input, InputKind, Step, Task};
use vocal_mage::{Error, ErrorCode, Event, Result};

pub(crate) const CHUNK: usize = 256 * 1024;
/// For each network wait, so a dead connection cannot hold up a cancel for longer.
pub(crate) const TIMEOUT: Duration = Duration::from_secs(10);
const LOCK_POLL: Duration = Duration::from_millis(50);

pub(crate) struct FetchTask {
    dir: PathBuf,
    files: Vec<File>,
    agent: ureq::Agent,
    /// Held while working, so only one task at a time, in any process, writes a model's folder.
    lock: Option<fs::File>,
    /// The file being worked on.
    index: usize,
    /// Bytes of the files before it.
    completed: u64,
    /// The most ever reported: a file that starts over must not move the progress back.
    reported: u64,
    state: State,
    buffer: Vec<u8>,
}

#[derive(Default)]
enum State {
    /// Waiting for the folder lock. An error returns here: a further step would start over and resume.
    #[default]
    Locking,
    Checking,
    Downloading(Box<Download>),
    Done,
}

/// One file under way. Its partial file holds the bytes as served, so a later run can resume after them.
struct Download {
    paths: Paths,
    partial: fs::File,
    /// Bytes the partial file already held; they go through the checksum again before the server is asked for more.
    on_disk: u64,
    received: u64,
    hasher: Sha256,
    unpacked: Option<GzDecoder<fs::File>>,
    body: Option<ureq::BodyReader<'static>>,
}

struct Paths {
    done: PathBuf,
    /// Written once `done` is verified: the catalogue checksum and the size on disk.
    note: PathBuf,
    /// Named for the checksum, so bytes of an older revision are never resumed.
    partial: PathBuf,
    /// Where a gzipped download unpacks while it arrives.
    unpacked: PathBuf,
}

impl Paths {
    fn new(dir: &Path, file: &File) -> Self {
        let done = dir.join(&file.path);
        let beside = |suffix: &str| {
            let mut name = done.clone().into_os_string();
            name.push(suffix);
            PathBuf::from(name)
        };
        let revision = file.sha256.get(..8).unwrap_or_default();
        Self {
            note: beside(".ok"),
            partial: beside(&format!(".{revision}.part")),
            unpacked: beside(&format!(".{revision}.unpacked.part")),
            done,
        }
    }

    fn note_for(&self, file: &File) -> io::Result<String> {
        Ok(format!("{} {}", file.sha256, fs::metadata(&self.done)?.len()))
    }

    fn is_complete(&self, file: &File) -> bool {
        self.note_for(file).is_ok_and(|want| fs::read_to_string(&self.note).is_ok_and(|have| have == want))
    }
}

fn disk(error: io::Error) -> Error {
    Error::new(ErrorCode::Model, format!("cannot write the model folder: {error}"))
}

fn network(file: &File, error: impl std::fmt::Display) -> Error {
    Error::new(ErrorCode::Network, format!("{}: {error}", file.url))
}

/// The partial files are useless: remove them so the next run starts clean.
fn damaged(paths: &Paths, file: &File, why: impl std::fmt::Display) -> Error {
    for path in [&paths.partial, &paths.unpacked] {
        // Best effort: the error already being reported matters more.
        let _ = fs::remove_file(path);
    }
    Error::new(ErrorCode::Model, format!("{}: {why}", file.url))
}

impl Download {
    fn open(paths: Paths, file: &File) -> Result<Self> {
        fs::create_dir_all(paths.done.parent().unwrap_or(Path::new("."))).map_err(disk)?;
        let partial = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&paths.partial)
            .map_err(disk)?;
        let mut on_disk = partial.metadata().map_err(disk)?.len();
        if on_disk > file.size {
            partial.set_len(0).map_err(disk)?;
            on_disk = 0;
        }
        let unpacked = match file.gzip {
            true => Some(GzDecoder::new(fs::File::create(&paths.unpacked).map_err(disk)?)),
            false => None,
        };
        Ok(Self { paths, partial, on_disk, received: 0, hasher: Sha256::new(), unpacked, body: None })
    }

    /// Verify, then move the file into place.
    fn finish(self, file: &File) -> Result<()> {
        let Self { paths, partial, hasher, unpacked, .. } = self;
        if format!("{:x}", hasher.finalize()) != file.sha256 {
            drop((partial, unpacked));
            return Err(damaged(&paths, file, "checksum mismatch"));
        }
        match unpacked {
            Some(decoder) => {
                let out = decoder.finish().map_err(|e| damaged(&paths, file, format!("cannot unpack: {e}")))?;
                out.sync_all().map_err(disk)?;
                drop((out, partial));
                fs::rename(&paths.unpacked, &paths.done).map_err(disk)?;
                fs::remove_file(&paths.partial).map_err(disk)?;
            }
            None => {
                partial.sync_all().map_err(disk)?;
                drop(partial);
                fs::rename(&paths.partial, &paths.done).map_err(disk)?;
            }
        }
        fs::write(&paths.note, paths.note_for(file).map_err(disk)?).map_err(disk)
    }
}

impl FetchTask {
    pub(crate) fn new(dir: PathBuf, files: Vec<File>) -> Result<Self> {
        // ureq takes the proxy from the environment unless told otherwise.
        Self::with_config(dir, files, ureq::Agent::config_builder())
    }

    pub(crate) fn with_config(dir: PathBuf, files: Vec<File>, config: ConfigBuilder<AgentScope>) -> Result<Self> {
        if let Some(file) = files.iter().find(|f| !stays_inside(&f.path)) {
            return Err(Error::new(ErrorCode::Model, format!("catalogue path leaves the folder: {:?}", file.path)));
        }
        // The system's trust store, so a company proxy's certificate is accepted.
        let tls = TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build();
        let agent = config
            .tls_config(tls)
            .timeout_resolve(Some(TIMEOUT))
            .timeout_connect(Some(TIMEOUT))
            .timeout_recv_response(Some(TIMEOUT))
            .timeout_per_read(Some(TIMEOUT))
            .build()
            .into();
        let buffer = vec![0; CHUNK];
        Ok(Self { dir, files, agent, lock: None, index: 0, completed: 0, reported: 0, state: State::Locking, buffer })
    }

    fn progress(&mut self, received: u64) -> Step {
        self.reported = self.reported.max(self.completed + received);
        let total = self.files.iter().map(|f| f.size).sum();
        Step::Event(Event::Progress { done: self.reported, total })
    }

    fn advance(&mut self, state: State) -> Result<(State, Step)> {
        match state {
            State::Locking => {
                fs::create_dir_all(&self.dir).map_err(disk)?;
                let lock = fs::OpenOptions::new()
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .open(self.dir.join(".lock"))
                    .map_err(disk)?;
                match lock.try_lock() {
                    Ok(()) => {
                        self.lock = Some(lock);
                        // Files finished by whoever held the lock are found complete and counted again.
                        (self.index, self.completed) = (0, 0);
                        Ok((State::Checking, Step::Working))
                    }
                    Err(TryLockError::WouldBlock) => {
                        thread::sleep(LOCK_POLL);
                        Ok((State::Locking, Step::Working))
                    }
                    Err(TryLockError::Error(error)) => Err(disk(error)),
                }
            }
            State::Checking => {
                let Some(file) = self.files.get(self.index) else {
                    self.lock = None;
                    return Ok((State::Done, Step::Done));
                };
                let paths = Paths::new(&self.dir, file);
                if paths.is_complete(file) {
                    self.completed += file.size;
                    self.index += 1;
                    return Ok((State::Checking, self.progress(0)));
                }
                Ok((State::Downloading(Box::new(Download::open(paths, file)?)), Step::Working))
            }
            State::Downloading(download) => self.transfer(download),
            State::Done => Ok((State::Done, Step::Done)),
        }
    }

    /// Move one chunk: first what the partial file holds, then the server's bytes.
    fn transfer(&mut self, mut download: Box<Download>) -> Result<(State, Step)> {
        let file = &self.files[self.index];
        let received = download.received;
        if received == file.size {
            download.finish(file)?;
            self.completed += file.size;
            self.index += 1;
            return Ok((State::Checking, self.progress(0)));
        }
        let replaying = received < download.on_disk;
        if !replaying && download.body.is_none() {
            let mut request = self.agent.get(&file.url);
            if received > 0 {
                request = request.header("Range", format!("bytes={received}-"));
            }
            let response = request.call().map_err(|e| network(file, e))?;
            if received > 0 && response.status() != 206 {
                // The server will not resume: this answer is the whole file, so start over with it.
                let Download { paths, partial, unpacked, .. } = *download;
                partial.set_len(0).map_err(disk)?;
                // Closed before reopening: a decoder writes out what it holds when dropped.
                drop((partial, unpacked));
                download = Box::new(Download::open(paths, file)?);
            }
            download.body = Some(response.into_body().into_reader());
            return Ok((State::Downloading(download), Step::Working));
        }
        let left = if replaying { download.on_disk } else { file.size } - received;
        let chunk = &mut self.buffer[..left.min(CHUNK as u64) as usize];
        let read = match &mut download.body {
            Some(body) => body.read(chunk).map_err(|e| network(file, e))?,
            None => download.partial.read(chunk).map_err(disk)?,
        };
        if read == 0 {
            return Err(network(file, "the download ended early"));
        }
        let chunk = &chunk[..read];
        if download.body.is_some() {
            download.partial.write_all(chunk).map_err(disk)?;
        }
        download.hasher.update(chunk);
        if let Some(decoder) = &mut download.unpacked
            && let Err(error) = decoder.write_all(chunk)
        {
            return Err(damaged(&download.paths, file, format!("cannot unpack: {error}")));
        }
        download.received += read as u64;
        // One report for each chunk's worth of bytes, however small the network reads are.
        let crossed = download.received / CHUNK as u64 != received / CHUNK as u64;
        let now = download.received;
        let step = if crossed { self.progress(now) } else { Step::Working };
        Ok((State::Downloading(download), step))
    }
}

impl Task for FetchTask {
    fn input_kind(&self) -> InputKind {
        InputKind::None
    }

    fn push(&mut self, _input: Input) -> Result<()> {
        Err(Error::new(ErrorCode::InvalidState, "a download takes no input"))
    }

    fn finish(&mut self) -> Result<()> {
        Ok(())
    }

    fn step(&mut self) -> Result<Step> {
        let state = mem::take(&mut self.state);
        let (next, step) = self.advance(state).inspect_err(|_| self.lock = None)?;
        self.state = next;
        Ok(step)
    }
}
