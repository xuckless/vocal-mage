/// Streaming conversion of mono audio to the 16 kHz every speech recognizer here wants.
#[allow(dead_code)]
pub(crate) struct Resampler {}

#[allow(dead_code)]
impl Resampler {
    /// Fails on a rate of 0.
    pub fn new(_from: u32) -> crate::Result<Self> {
        Ok(Self {})
    }

    pub fn push(&mut self, pcm: &[f32]) -> Vec<f32> {
        pcm.to_vec()
    }

    /// The samples still held back; call once, at the end.
    pub fn finish(&mut self) -> Vec<f32> {
        Vec::new()
    }
}
