//! Speaks the text on standard input into a WAV file.
//!
//! ```sh
//! echo "Hello there. This is vocal-mage." |
//!     cargo run --release -p vocal-mage --example speak -- phonon-31m-en models/phonon-31m-en en out.wav reuben
//! ```

use std::io::Read;
use vocal_mage::{Model, SpeakOptions};

const USAGE: &str = "usage: speak <model id> <model folder> <language> <out.wav> <voice> < text";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [id, dir, language, out, voice] = &args[..] else { return Err(USAGE.into()) };
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text)?;

    let model = Model::load(id, dir, 4)?;
    let options = SpeakOptions { language: language.clone(), voice: voice.clone(), seed: 1 };
    let speech = model.synthesize(&text, &options)?;
    for warning in &speech.warnings {
        eprintln!("warning: {}", warning.message);
    }
    ptts::wav::write_wav_file(out, &speech.samples, speech.sample_rate)?;
    println!("wrote {:.1} s of audio to {out}", speech.samples.len() as f32 / speech.sample_rate as f32);
    Ok(())
}
