#!/bin/sh
# Builds the phone app with the photo engine inside: tool/build_android.sh [more words for flutter build apk]
set -e
cd "$(dirname "$0")/.."
. tool/android_env.sh
(cd engine && cargo build --release -p otl-ffi --target aarch64-linux-android)
lib=app/android/app/src/main/jniLibs/arm64-v8a
mkdir -p "$lib"
"$strip" -o "$lib/libotl.so" engine/target/aarch64-linux-android/release/libotl.so
cd app
flutter build apk --release --target-platform android-arm64 "$@"
