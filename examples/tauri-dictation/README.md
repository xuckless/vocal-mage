# Tauri dictation

Live speech to text in a Tauri window, using the Rust crates directly. Pick a model and a language, press Start and
talk.

## Run

```sh
cd examples/tauri-dictation/src-tauri
cargo run
```

Tauri needs its [system packages](https://tauri.app/start/prerequisites/) first.

## Settings

The constants at the top of `src-tauri/src/main.rs` set the model folder (`models` under the app's data folder), the
proxy, the thread count and the context phrases. Nothing is read from the environment.

The first start with a model downloads it; later starts only check that the files are there. Downloading
(`vocal_mage_fetch::fetch`) and loading (`Model::load`) are separate steps.

Warnings and errors are listed in the window. A session is closed when it ends, and the model when the app quits.
