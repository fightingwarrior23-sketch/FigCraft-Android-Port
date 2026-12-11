#!/bin/sh
# Needs: Android SDK + NDK, JDK 17, Gradle 8.10, cargo-ndk.
set -eu
# Lighter optimisation so the GitHub runner does not run out of memory.
export CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
cd "$(dirname "$0")/../.."
rustup target add aarch64-linux-android
cargo ndk -t arm64-v8a --platform 29 -o apps/figcraft-android/android/app/src/main/jniLibs build --release -p figcraft-android
gradle -p apps/figcraft-android/android assembleDebug
