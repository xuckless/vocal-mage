use std::sync::Arc;
use tinyasr::{Vad, VadState};

const RATE: f32 = 16_000.0;
/// Silero takes exactly this many samples at a time.
const CHUNK: usize = 512;
/// Silero's usual hysteresis: speech begins above `ON` and lasts while above `OFF`.
const ON: f32 = 0.5;
const OFF: f32 = 0.35;
/// 96 ms of speech starts a turn, so a click does not.
const START_CHUNKS: u64 = 3;
/// 608 ms of silence ends one, so a pause between words does not.
const END_CHUNKS: u64 = 19;

/// Times are seconds from the start of the session: where the speech began or stopped, not when that was noticed.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Turn {
    Start(f32),
    End(f32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    Quiet,
    /// Maybe speech, since this chunk.
    Rising(u64),
    Speaking,
    /// Maybe the end, silent since this chunk.
    Falling(u64),
}

/// Every transition is a row here: chunk number `at` has speech probability `p`.
fn step(state: State, p: f32, at: u64) -> (State, Option<Turn>) {
    let time = |chunk: u64| (chunk * CHUNK as u64) as f32 / RATE;
    match state {
        State::Quiet if p > ON => (State::Rising(at), None),
        State::Rising(since) if p > OFF => {
            if at + 1 - since < START_CHUNKS {
                (state, None)
            } else {
                (State::Speaking, Some(Turn::Start(time(since))))
            }
        }
        State::Quiet | State::Rising(_) => (State::Quiet, None),
        State::Speaking if p > OFF => (state, None),
        State::Speaking => (State::Falling(at), None),
        State::Falling(_) if p > ON => (State::Speaking, None),
        State::Falling(since) if at + 1 - since < END_CHUNKS => (state, None),
        State::Falling(since) => (State::Quiet, Some(Turn::End(time(since)))),
    }
}

/// Finds where speech starts and ends in 16 kHz audio.
#[allow(dead_code)]
pub(crate) struct Detector {
    vad: Arc<Vad>,
    stream: VadState,
    /// Samples short of a full chunk.
    pending: Vec<f32>,
    state: State,
    chunks: u64,
}

#[allow(dead_code)]
impl Detector {
    pub fn new(vad: Arc<Vad>) -> Self {
        Self { vad, stream: VadState::new(), pending: Vec::new(), state: State::Quiet, chunks: 0 }
    }

    pub fn push(&mut self, pcm: &[f32]) -> Vec<Turn> {
        self.pending.extend_from_slice(pcm);
        let mut turns = Vec::new();
        let (chunks, rest) = self.pending.as_chunks::<CHUNK>();
        for chunk in chunks {
            let (next, turn) = step(self.state, self.vad.chunk(&mut self.stream, chunk), self.chunks);
            self.state = next;
            self.chunks += 1;
            turns.extend(turn);
        }
        let used = self.pending.len() - rest.len();
        self.pending.drain(..used);
        turns
    }
}

/// Shared by the model tests of this crate.
#[cfg(all(test, feature = "model-tests"))]
pub(crate) mod fixtures {
    use std::path::PathBuf;

    pub fn models_dir() -> PathBuf {
        std::env::var_os("VOCAL_MAGE_MODELS")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../models")))
    }

    /// A test clip: 16 kHz mono 16-bit WAV with the plain 44-byte header. Sources: tests/data/whisper/README.md.
    pub fn clip(name: &str) -> Vec<f32> {
        let path = format!("{}/tests/data/whisper/{name}.wav", env!("CARGO_MANIFEST_DIR"));
        let wav = std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
        assert_eq!(&wav[36..40], b"data", "{path}: unexpected WAV layout");
        wav[44..].as_chunks::<2>().0.iter().map(|s| f32::from(i16::from_le_bytes(*s)) / 32768.0).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transitions() {
        use State::*;
        let at = 100;
        let s = |chunk: u64| (chunk * 512) as f32 / 16_000.0;
        let rows = [
            ("silence stays quiet", Quiet, 0.1, Quiet, None),
            ("below the on threshold stays quiet", Quiet, 0.5, Quiet, None),
            ("loud chunk may be speech", Quiet, 0.9, Rising(at), None),
            ("second chunk is still undecided", Rising(at - 1), 0.9, Rising(at - 1), None),
            ("third chunk starts the turn at the onset", Rising(at - 2), 0.9, Speaking, Some(Turn::Start(s(at - 2)))),
            ("softer speech keeps rising", Rising(at - 2), 0.4, Speaking, Some(Turn::Start(s(at - 2)))),
            ("a click falls back to quiet", Rising(at - 1), 0.1, Quiet, None),
            ("speaking goes on", Speaking, 0.9, Speaking, None),
            ("soft speech goes on", Speaking, 0.4, Speaking, None),
            ("silence may end the turn", Speaking, 0.1, Falling(at), None),
            ("speech resumes", Falling(at - 5), 0.9, Speaking, None),
            ("a murmur does not resume", Falling(at - 5), 0.4, Falling(at - 5), None),
            ("a short pause is not the end", Falling(at - 17), 0.1, Falling(at - 17), None),
            ("enough silence ends where it began", Falling(at - 18), 0.1, Quiet, Some(Turn::End(s(at - 18)))),
        ];
        for (name, state, p, next, turn) in rows {
            assert_eq!(step(state, p, at), (next, turn), "{name}");
        }
    }

    #[cfg(feature = "model-tests")]
    #[test]
    fn turns_in_real_audio() {
        let onnx = std::fs::read(fixtures::models_dir().join("shared/silero_vad.onnx")).unwrap();
        let vad = Arc::new(Vad::from_onnx(&onnx).unwrap());
        let silence = |seconds: f32| vec![0.0; (seconds * RATE) as usize];
        let mut click = silence(2.0);
        click[16_000..16_080].iter_mut().enumerate().for_each(|(i, s)| *s = if i % 2 == 0 { 0.9 } else { -0.9 });
        let speech = [silence(1.0), fixtures::clip("en-necessary"), silence(1.0)].concat();
        let twice = [speech.clone(), speech.clone()].concat();
        let rows: [(&str, &[f32], usize); 4] =
            [("silence", &silence(2.0), 0), ("a click", &click, 0), ("one sentence", &speech, 1), ("two", &twice, 2)];
        for (name, audio, turns) in rows {
            let whole = Detector::new(vad.clone()).push(audio);
            assert_eq!(whole.len(), turns * 2, "{name}: {whole:?}");
            for pair in whole.chunks(2) {
                assert!(matches!(pair, [Turn::Start(a), Turn::End(b)] if a < b), "{name}: {whole:?}");
            }
            for size in [1, 160, 1000] {
                let mut detector = Detector::new(vad.clone());
                let pieces: Vec<Turn> = audio.chunks(size).flat_map(|c| detector.push(c)).collect();
                assert_eq!(pieces, whole, "{name} in pieces of {size}");
            }
        }
    }
}
