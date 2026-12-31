//! Print what is said in a WAV file.
//!
//! ```sh
//! cargo run --release -p vocal-mage --example transcribe -- \
//!     tinyasr-en-es-it-pt models/tinyasr-en-es-it-pt speech.wav en
//! ```

use hound::{SampleFormat, WavReader};
use std::time::Duration;
use vocal_mage::{ErrorCode, Event, ListenOptions, Model, Next};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [id, dir, path, language] = &args[..] else {
        return Err("usage: transcribe <model-id> <model-dir> <wav> <language>".into());
    };

    let mut wav = WavReader::open(path)?;
    let spec = wav.spec();
    let samples: Vec<f32> = match spec.sample_format {
        SampleFormat::Float => wav.samples().collect::<Result<_, _>>()?,
        SampleFormat::Int => {
            let full_scale = (1_u32 << (spec.bits_per_sample - 1)) as f32;
            wav.samples::<i32>().map(|s| s.map(|s| s as f32 / full_scale)).collect::<Result<_, _>>()?
        }
    };
    let channels = usize::from(spec.channels);
    let mono: Vec<f32> = samples.chunks(channels).map(|c| c.iter().sum::<f32>() / channels as f32).collect();

    let session = Model::load(id, dir)?.listen(&ListenOptions {
        language: language.clone(),
        sample_rate: spec.sample_rate,
        context: Vec::new(),
    })?;
    let mut text = String::new();
    let mut hear = |event| {
        match event {
            Event::Commit { words } => {
                for word in words {
                    text.push_str(if word.join || text.is_empty() { "" } else { " " });
                    text.push_str(&word.text);
                }
            }
            Event::Error(error) => return Err(error),
            _ => {}
        }
        Ok(())
    };
    for chunk in mono.chunks(spec.sample_rate.div_ceil(10) as usize) {
        // A full queue takes nothing: read events until there is room.
        while let Err(error) = session.push_f32(chunk) {
            if error.code != ErrorCode::WouldBlock {
                return Err(error.into());
            }
            if let Next::Event(event) = session.next(Some(Duration::from_millis(10)))? {
                hear(event)?;
            }
        }
    }
    session.finish()?;
    for event in session.events() {
        hear(event)?;
    }
    println!("{text}");
    Ok(())
}
