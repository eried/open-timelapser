#!/bin/sh
# Builds the AI in-betweener (rife-ncnn-vulkan, MIT) for phones from its official source into
# third_party/rife/android. Needs git and the Android SDK's CMake. tool/build_android.sh takes
# it from there; without it the app has no AI pictures. The model comes from tool/get_rife.ps1.
set -e
cd "$(dirname "$0")/.."
. tool/android_env.sh
[ -f third_party/rife/rife-v4.6/flownet.bin ] || { echo "Run tool/get_rife.ps1 first, for the model."; exit 1; }
work="$(mktemp -d)"
git clone --quiet --depth 1 -b 20221029 https://github.com/nihui/rife-ncnn-vulkan "$work/src"
# A tag can be moved, and the program goes into every package.
[ "$(git -C "$work/src" rev-parse HEAD)" = a7532fc3f9f8f008cd6eecd6f2ffe2a9698e0cf7 ] || { echo "Not the source that was tried."; exit 1; }
git -C "$work/src" submodule --quiet update --init --recursive --depth 1
# CMake 4 no longer takes the old build files of this release.
cmake="$sdk/cmake/3.22.1/bin"
[ -d "$cmake" ] || { echo "Install CMake 3.22.1 with the Android SDK manager."; exit 1; }
"$cmake/cmake$exe" -S "$work/src/src" -B "$work/b" -G Ninja -DCMAKE_MAKE_PROGRAM="$cmake/ninja$exe" \
  -DCMAKE_TOOLCHAIN_FILE="${ndk}build/cmake/android.toolchain.cmake" -DANDROID_ABI=arm64-v8a \
  -DANDROID_PLATFORM=android-30 -DANDROID_STL=c++_static -DCMAKE_BUILD_TYPE=Release
"$cmake/cmake$exe" --build "$work/b"
mkdir -p third_party/rife/android
"$strip" -o third_party/rife/android/librife.so "$work/b/rife-ncnn-vulkan"
cat "$work/src/LICENSE" "$work/src/src/ncnn/LICENSE.txt" "$work/src/src/libwebp/COPYING" "$work/src/src/ncnn/glslang/LICENSE.txt" >third_party/rife/android/licenses.txt
rm -rf "$work"
