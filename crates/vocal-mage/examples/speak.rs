//! Speaks the text on standard input into a WAV file.
//!
//! ```sh
//! echo "Hello there. This is vocal-mage." |
//!     cargo run --release -p vocal-mage --example speak -- phonon-31m-en models/phonon-31m-en en out.wav
//! ```

use std::io::Read;
use vocal_mage::{Event, Model, SpeakOptions};

const USAGE: &str = "usage: speak <model id> <model folder> <language> <out.wav> [voice] < text";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [id, dir, language, out, rest @ ..] = &args[..] else { return Err(USAGE.into()) };
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text)?;

    let model = Model::load(id, dir)?;
    let session = model.speak(&SpeakOptions { language: language.clone(), voice: rest.first().cloned() })?;
    session.push_text(&text)?;
    session.finish()?;

    let (mut pcm, mut rate) = (Vec::new(), 0);
    for event in session.events() {
        match event {
            Event::Audio { samples, sample_rate } => {
                pcm.extend(samples);
                rate = sample_rate;
            }
            Event::Error(error) => return Err(error.into()),
            _ => {}
        }
    }
    if pcm.is_empty() {
        return Err("the text had nothing to say".into());
    }
    ptts::wav::write_wav_file(out, &pcm, rate)?;
    println!("wrote {:.1} s of audio to {out}", pcm.len() as f32 / rate as f32);
    Ok(())
}
