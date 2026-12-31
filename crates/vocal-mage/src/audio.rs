//! Band-limited streaming resampling: a polyphase windowed sinc.

use crate::{Error, ErrorCode, Result};
use std::f64::consts::PI;

const TO: u32 = 16_000;
/// Far above any capture device; bounds the filter, whose length grows with the rate.
const MAX_FROM: u32 = 768_000;
/// Zero crossings of the sinc on each side of its centre.
const ZEROS: f64 = 32.0;
/// Pass band edge as a fraction of the lower Nyquist frequency; the rest is the filter's transition band.
const CUTOFF: f64 = 0.94;
/// Rates whose ratio needs more filter phases than this use the nearest one.
const MAX_PHASES: u32 = 1024;

/// Streaming conversion of mono audio to the 16 kHz every speech recognizer here wants.
///
/// Output sample `n` is the input at time `n / 16000`, so there is no delay to correct for and the result does not
/// depend on how the input is cut into chunks. Outside the input the signal is silence.
pub(crate) struct Resampler {
    /// The input advances `down / up` samples per output sample.
    up: u32,
    down: u32,
    /// Taps on each side of an output's position; 0 when there is nothing to convert.
    half: usize,
    /// `phases` rows of `2 * half` weights: row `p` is for an output `p / phases` of the way past an input sample.
    taps: Vec<f32>,
    /// Input still needed, starting `half - 1` samples before the next output's position.
    buf: Vec<f32>,
    /// That position lies `at + rem / up` samples after `buf[half - 1]`.
    at: usize,
    rem: u32,
}

impl Resampler {
    /// Fails on a rate of 0, or above 768 kHz.
    pub fn new(from: u32) -> Result<Self> {
        if from == 0 || from > MAX_FROM {
            let message = format!("sample rate {from} Hz is not between 1 and {MAX_FROM}");
            return Err(Error::new(ErrorCode::InvalidArgument, message));
        }
        let (mut a, mut b) = (from, TO);
        while b != 0 {
            (a, b) = (b, a % b);
        }
        let (up, down) = (TO / a, from / a);
        // Cycles per input sample, twice over: 1 is the input's Nyquist frequency.
        let cutoff = CUTOFF * (f64::from(TO) / f64::from(from)).min(1.0);
        let half = if from == TO { 0 } else { (ZEROS / cutoff).ceil() as usize };
        let phases = up.min(MAX_PHASES);
        let mut taps = Vec::with_capacity(phases as usize * 2 * half);
        for phase in 0..phases {
            let offset = f64::from(phase) / f64::from(phases) + half as f64 - 1.0;
            let row = taps.len();
            taps.extend((0..2 * half).map(|j| {
                let d = j as f64 - offset;
                let x = PI * d * cutoff;
                let sinc = if x == 0.0 { 1.0 } else { x.sin() / x };
                // Blackman window: aliases end up about 75 dB down.
                let w = PI * d / half as f64;
                (sinc * (0.42 + 0.5 * w.cos() + 0.08 * (2.0 * w).cos())) as f32
            }));
            let gain: f32 = taps[row..].iter().sum();
            taps[row..].iter_mut().for_each(|t| *t /= gain);
        }
        Ok(Self { up, down, half, taps, buf: vec![0.0; half.saturating_sub(1)], at: 0, rem: 0 })
    }

    pub fn push(&mut self, pcm: &[f32]) -> Vec<f32> {
        if self.half == 0 {
            return pcm.to_vec();
        }
        self.buf.extend_from_slice(pcm);
        self.drain((self.buf.len() + 1).saturating_sub(2 * self.half))
    }

    /// The samples still held back; call once, at the end.
    pub fn finish(&mut self) -> Vec<f32> {
        if self.half == 0 {
            return Vec::new();
        }
        // Every output positioned before the end of the input, with silence after it.
        let end = (self.buf.len() + 1).saturating_sub(self.half);
        self.buf.resize(self.buf.len() + self.half, 0.0);
        self.drain(end)
    }

    /// Every output whose window starts before `end` in `buf`, then forget the input no later output reads.
    fn drain(&mut self, end: usize) -> Vec<f32> {
        let (width, up) = (2 * self.half, u64::from(self.up));
        let phases = u64::from(self.up.min(MAX_PHASES));
        let mut out = Vec::new();
        while self.at < end {
            let row = (u64::from(self.rem) * phases / up) as usize * width;
            let window = &self.buf[self.at..self.at + width];
            out.push(window.iter().zip(&self.taps[row..row + width]).map(|(x, t)| x * t).sum());
            self.rem += self.down;
            self.at += (self.rem / self.up) as usize;
            self.rem %= self.up;
        }
        let used = self.at.min(self.buf.len());
        self.buf.drain(..used);
        self.at -= used;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, hz: f64, len: usize) -> Vec<f32> {
        (0..len).map(|i| (2.0 * PI * hz * i as f64 / f64::from(rate)).sin() as f32 * 0.5).collect()
    }

    fn resample(rate: u32, pcm: &[f32], chunk: usize) -> Vec<f32> {
        let mut r = Resampler::new(rate).unwrap();
        let mut out: Vec<f32> = pcm.chunks(chunk).flat_map(|c| r.push(c)).collect();
        out.extend(r.finish());
        out
    }

    #[test]
    fn length_and_output_do_not_depend_on_chunking() {
        for rate in [8000, 11025, 16000, 16001, 22050, 32000, 44100, 48000, 96000] {
            let pcm = tone(rate, 440.0, 5000);
            let whole = resample(rate, &pcm, pcm.len());
            assert_eq!(whole.len(), (5000 * 16000usize).div_ceil(rate as usize), "{rate}");
            for chunk in [1, 7, 160, 4096] {
                assert_eq!(resample(rate, &pcm, chunk), whole, "{rate} in chunks of {chunk}");
            }
        }
    }

    #[test]
    fn passthrough_at_16_khz() {
        let pcm = tone(16000, 1234.0, 1000);
        let mut r = Resampler::new(16000).unwrap();
        assert_eq!(r.push(&pcm), pcm);
        assert!(r.finish().is_empty());
    }

    #[test]
    fn keeps_tones_in_the_pass_band_and_rejects_those_that_would_alias() {
        // (input rate, tone, survives)
        let rows = [
            (8000, 1000.0, true),
            (16001, 3000.0, true),
            (44100, 440.0, true),
            (48000, 1000.0, true),
            (48000, 6500.0, true),
            (32000, 12000.0, false),
            (44100, 10000.0, false),
            (48000, 9000.0, false),
            (48000, 15000.0, false),
        ];
        for (rate, hz, survives) in rows {
            let out = resample(rate, &tone(rate, hz, rate as usize / 2), 480);
            let want = if survives { tone(16000, hz, out.len()) } else { vec![0.0; out.len()] };
            // Away from the ends, where the signal starts and stops abruptly. One bound catches a click, a delay,
            // a gain error and an alias.
            let inner = 200..out.len() - 200;
            let worst = out[inner.clone()].iter().zip(&want[inner]).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
            assert!(worst < 2e-3, "{rate} Hz, {hz} Hz tone: off by {worst}");
        }
    }

    #[test]
    fn rejects_rates_it_cannot_filter() {
        for rate in [0, MAX_FROM + 1, u32::MAX] {
            assert_eq!(Resampler::new(rate).err().map(|e| e.code), Some(ErrorCode::InvalidArgument), "{rate}");
        }
    }
}
