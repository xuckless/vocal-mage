use std::sync::Arc;

/// Times are seconds from the start of the session.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Turn {
    Start(f32),
    End(f32),
}

/// Finds where speech starts and ends in 16 kHz audio.
#[allow(dead_code)]
pub(crate) struct Detector {}

#[allow(dead_code)]
impl Detector {
    pub fn new(_vad: Arc<tinyasr::Vad>) -> Self {
        Self {}
    }

    pub fn push(&mut self, _pcm: &[f32]) -> Vec<Turn> {
        Vec::new()
    }
}
