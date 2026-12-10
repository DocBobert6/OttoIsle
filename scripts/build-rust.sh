#!/usr/bin/env bash
# Builds the Otto Isle Rust core end-to-end. Called by Gradle (buildRustCore)
# and usable standalone: scripts/build-rust.sh <jniLibs-out-dir> <kotlin-gen-dir>
#
#   1. cargo build --release -p android-compat  (host .so, for bindgen)
#   2. uniffi-bindgen generate --language kotlin (Kotlin bindings)
#   3. cargo ndk build --release                 (Android .so per ABI)
#
# Requires: cargo, cargo-ndk 4.1.2, Rust targets aarch64/x86_64-linux-android,
# ANDROID_NDK_HOME or ANDROID_HOME/ndk (cargo-ndk auto-detects the latter).
# minSdk 31 (platform 31) per PLAN §10.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
RUST_OUT="${1:?usage: build-rust.sh <jniLibs-out-dir> <kotlin-gen-dir>}"
GEN_DIR="${2:?usage: build-rust.sh <jniLibs-out-dir> <kotlin-gen-dir>}"

command -v cargo >/dev/null || { echo "FAIL: cargo not on PATH" >&2; exit 1; }
command -v cargo-ndk >/dev/null || { echo "FAIL: cargo-ndk not on PATH (cargo install cargo-ndk --version 4.1.2)" >&2; exit 1; }

mkdir -p "$RUST_OUT" "$GEN_DIR"
cd "$ROOT/rust"

echo "== host lib (for bindgen) =="
cargo build --release -p android-compat

echo "== UniFFI Kotlin bindings =="
cargo run --release -p android-compat --bin uniffi-bindgen generate \
  --library target/release/libandroid_compat.so \
  --language kotlin \
  --config android-compat/uniffi.toml \
  --out-dir "$GEN_DIR"
ls "$GEN_DIR"

echo "== Android .so files =="
cargo ndk -t arm64-v8a -t x86_64 --platform 31 -o "$RUST_OUT" build --release -p android-compat
find "$RUST_OUT" -name '*.so' -exec ls -l {} \;
