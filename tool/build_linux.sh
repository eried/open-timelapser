#!/bin/sh
# Builds the Linux app into app/build/linux/x64/release/bundle. Needs Rust, Flutter, clang, cmake,
# ninja and the packages libgtk-3-dev, libudev-dev and libasound2-dev.
set -eu
cd "$(dirname "$0")/.."
(cd engine && cargo build --release --locked -p otl-ffi)
(cd app && flutter build linux --release)
