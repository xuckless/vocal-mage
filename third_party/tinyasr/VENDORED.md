# Vendored TinyASR

- Upstream: https://github.com/dkaraush/tinyasr
- Commit: `c2e03f26442ab2e4b9e14c3919a85eede2f86d84` (Apache-2.0, see `LICENSE`)
- Why vendored: the crates.io release (0.1.0) predates the Apache-2.0 license, and the git repository carries about 1.3 GB of weights.

## Local changes

- `Cargo.toml`: the package is named `vocal-mage-tinyasr`, so that vocal-mage can be on crates.io; the library is still `tinyasr`.

- Only `src/`, `Cargo.toml` and `LICENSE` are kept.
- `Cargo.toml`: `[profile]` and `readme` removed, `publish = false` added.
- `src/model.rs`: `Stream` no longer borrows the model; `accept`, `finish` and `window` take it, so a session can own its models.
- `src/session.rs`: `Session::shared` holds an `Arc<Models>` (beside `new`, which borrows). A sentence ended by silence alone now emits `Event::Silence`, and a new session no longer emits an empty `Partial`.
- `src/lib.rs`: `Event::Silence` added. `Options::clock` must be `Send`, so a session can move between threads.
- `src/ffi.rs`: `Event::Silence` written as `{"type":"silence","at":...}`.
- `src/lid/mod.rs`: `allows` made public, to reject a list of languages the model knows none of.
- `src/session.rs`: without `Options::clock` no clock is read, on any platform, so results depend only on the audio.
- `src/text.rs`, `src/model.rs`, `src/kernels.rs`: the switches read from environment variables are gone.
