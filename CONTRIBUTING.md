# Contributing

[ROADMAP.md](ROADMAP.md) is the spec. Read it first. If the spec and the code disagree, open an issue instead of
picking one.

## Nothing implicit, nothing silent

- Every input to a call is in its arguments: no default, global setting, environment variable, log or unasked network
  use. A new option is required, in every wrapper.
- A failure returns or throws an error. Anything short of failure that changes the result is a warning with a code.
  If a dependency forces an exception, list it in the [README](README.md#the-promise).

## Style

- Behaviour is data. Prefer a lookup table to a chain of `if`s.
- One lifecycle is one enum, with its transitions in one table.
- Keep it flat and simple. Add no feature, option or dependency nobody asked for.
- Comments say why, not what.

## Architecture

- The core never opens a microphone, speaker or network connection. Only `vocal-mage-fetch` uses the network.
- Behaviour belongs in the core. A wrapper only translates types. The rules wrappers follow are in
  [bindings/EXPLICIT.md](bindings/EXPLICIT.md), and their shared tests in [bindings/SUITE.md](bindings/SUITE.md).
- Adding a model is a row in the catalogue. Adding an engine is one module plus a row.
- `unsafe` lives in the C ABI crate only, each block with a `SAFETY:` comment. No panic crosses the boundary.
- Append to config structs; never reorder or remove fields within a major version.

## Licenses

Code is Apache-2.0. No GPL, AGPL or non-commercial code, weights or voices, including transitive ones. Every model and
voice records its license, source and pinned revision.

## Build and test

```sh
just build        # release libraries
just test         # everything that needs no model files
just lint         # format and clippy
just test-models  # real models, from ./models or VOCAL_MAGE_MODELS
just c-test       # C programs under sanitizers; needs clang
just tsan         # thread sanitizer; needs clang and nightly
```

Each wrapper's README says how to test it.

Tests are table-driven, with named rows, and check public behaviour. Mock only the network and the clock. Speech checks
use a word-error-rate limit, not exact transcripts.
