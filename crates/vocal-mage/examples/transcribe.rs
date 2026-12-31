//! Print what is said in a WAV file.
//!
//! ```sh
//! cargo run --release -p vocal-mage --example transcribe -- \
//!     tinyasr-en-es-it-pt models/tinyasr-en-es-it-pt speech.wav en
//! ```

use hound::{SampleFormat, WavReader};
use vocal_mage::{ListenOptions, Model};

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

    let options = ListenOptions { language: language.clone(), sample_rate: spec.sample_rate, context: Vec::new() };
    let transcript = Model::load(id, dir, 4)?.transcribe(&mono, &options)?;
    for warning in &transcript.warnings {
        eprintln!("warning: {}", warning.message);
    }
    let mut text = String::new();
    for word in &transcript.words {
        text.push_str(if word.join || text.is_empty() { "" } else { " " });
        text.push_str(&word.text);
    }
    println!("{text}");
    Ok(())
}
