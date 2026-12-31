# Vendored TinyASR

- Upstream: https://github.com/dkaraush/tinyasr
- Commit: `c2e03f26442ab2e4b9e14c3919a85eede2f86d84` (Apache-2.0, see `LICENSE`)
- Why vendored: the crates.io release (0.1.0) predates the Apache-2.0 license, and the git repository carries about 1.3 GB of weights.

## Local changes

- Only `src/`, `Cargo.toml` and `LICENSE` are kept.
- `Cargo.toml`: `[profile]` and `readme` removed, `publish = false` added.
