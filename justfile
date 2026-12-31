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

# Fetch three small models into ./models (about 110 MB, once), speak a text and hear it back.
e2e:
    cargo test --release -p vocal-mage-ffi --test e2e -- --ignored --nocapture

# The C programs, under the address and undefined behaviour sanitizers. Needs clang; Linux and macOS.
c-test:
    cargo test -p vocal-mage-ffi --test c

# The C ABI's concurrency tests and C programs under thread sanitizer. Needs clang and a nightly toolchain with
# rust-src. One runtime, clang's, for the programs and the instrumented library. With `--features model-tests` the C
# program that runs real engines is included.
tsan toolchain="nightly" *args="":
    RUSTFLAGS="-Zsanitizer=thread -Zexternal-clangrt -Clinker=clang -Clink-arg=-fsanitize=thread" \
    CARGO_BUILD_TARGET="$(rustc -vV | sed -n 's/^host: //p')" CARGO_UNSTABLE_BUILD_STD=std VM_C_SANITIZER=thread \
        cargo +{{toolchain}} test -p vocal-mage-ffi --lib --test c {{args}}
