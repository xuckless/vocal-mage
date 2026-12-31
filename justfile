# List the recipes.
default:
    @just --list

# The libraries, optimized: the C ABI lands in target/release.
build:
    cargo build --release --workspace

# Everything that needs no model files.
test:
    cargo nextest run --workspace
    cargo test --workspace --doc

lint:
    cargo fmt --check
    cargo clippy --workspace --all-targets --all-features -- -D warnings

# Everything, real models included: from ./models, or the folder in VOCAL_MAGE_MODELS.
test-models:
    cargo nextest run --workspace --all-features

# The C programs, under the address and undefined behaviour sanitizers. Needs clang; Linux and macOS.
c-test:
    cargo test -p vocal-mage-ffi --test c

# The C ABI's concurrency tests under thread sanitizer. Needs a nightly toolchain with rust-src.
tsan toolchain="nightly":
    RUSTFLAGS=-Zsanitizer=thread cargo +{{toolchain}} test -p vocal-mage-ffi --lib -Zbuild-std \
        --target "$(rustc -vV | sed -n 's/^host: //p')"
