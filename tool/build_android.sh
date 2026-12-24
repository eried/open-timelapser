#!/bin/sh
# Builds the phone app with the photo engine inside: tool/build_android.sh [more words for flutter build apk]
set -e
cd "$(dirname "$0")/.."
. tool/android_env.sh
(cd engine && cargo build --release --locked -p otl-ffi --target aarch64-linux-android)
lib=app/android/app/src/main/jniLibs/arm64-v8a
mkdir -p "$lib"
"$strip" -o "$lib/libotl.so" engine/target/aarch64-linux-android/release/libotl.so
# The AI in-betweener is a program of its own. Android only runs those that look like libraries.
if [ -f third_party/rife/android/librife.so ]; then
  cp third_party/rife/android/librife.so "$lib/"
  mkdir -p app/android/app/src/main/assets/rife-v4.6
  cp third_party/rife/rife-v4.6/flownet.bin third_party/rife/rife-v4.6/flownet.param app/android/app/src/main/assets/rife-v4.6/
  mkdir -p app/android/app/src/main/assets/licenses
  cp third_party/rife/android/licenses.txt app/android/app/src/main/assets/licenses/rife.txt
else
  echo "Without AI pictures: run tool/get_rife_android.sh for them."
fi
cd app
flutter build apk --release --target-platform android-arm64 "$@"
