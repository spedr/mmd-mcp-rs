#!/usr/bin/env bash
# Every check that must pass before a change is finished.
set -euo pipefail
cd "$(dirname "$0")/.."

# Unlike RUSTFLAGS, this does not rebuild every dependency.
export CARGO_BUILD_WARNINGS=deny
export RUSTDOCFLAGS="-D warnings"

cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features --locked
cargo test --workspace --locked
cargo doc --workspace --no-deps --document-private-items --locked
