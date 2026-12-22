# Points cargo at the Android NDK. Source it: . tool/android_env.sh
sdk="${ANDROID_HOME:-$LOCALAPPDATA/Android/Sdk}"
# The version everything was tried with, or else the newest there is.
ndk="$sdk/ndk/28.2.13676358/"
[ -d "$ndk" ] || ndk="$(ls -d "$sdk"/ndk/*/ | sort -V | tail -1)"
bin="$(ls -d "$ndk"toolchains/llvm/prebuilt/*/bin)"
case "$(uname -s)" in MINGW* | MSYS*) cmd=.cmd exe=.exe ;; *) cmd= exe= ;; esac
export CC_aarch64_linux_android="$bin/aarch64-linux-android30-clang$cmd"
export AR_aarch64_linux_android="$bin/llvm-ar$exe"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$CC_aarch64_linux_android"
strip="$bin/llvm-strip$exe"
adb="$sdk/platform-tools/adb$exe"
