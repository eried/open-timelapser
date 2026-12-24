#!/bin/sh
# Builds the Mac app, for both kinds of Mac, and packs it into out/macos as a .dmg. Needs Xcode,
# Flutter and Rust with both targets:
#   rustup target add aarch64-apple-darwin x86_64-apple-darwin
# OTL_MAC_SIGN names the "Developer ID Application" certificate. Without it the app is only
# signed for the Mac it is built on, and others have to allow it by hand.
set -eu
cd "$(dirname "$0")/.."
export MACOSX_DEPLOYMENT_TARGET=12.0
libs=""
for t in aarch64-apple-darwin x86_64-apple-darwin; do
  (cd engine && cargo build --release --locked -p otl-ffi --target "$t")
  libs="$libs engine/target/$t/release/libotl.dylib"
done
unset MACOSX_DEPLOYMENT_TARGET
(cd app && flutter build macos --release)

app="app/build/macos/Build/Products/Release/Open Timelapser.app"
# shellcheck disable=SC2086
lipo -create $libs -output "$app/Contents/Frameworks/libotl.dylib"
install_name_tool -id @rpath/libotl.dylib "$app/Contents/Frameworks/libotl.dylib"
if [ -x third_party/rife/macos/rife-ncnn-vulkan ]; then
  mkdir -p "$app/Contents/Resources/rife"
  cp -R third_party/rife/macos/. "$app/Contents/Resources/rife/"
else
  echo "Without the AI in-betweener: run tool/get_rife.sh macos first to add it."
fi
cp LICENSE THIRD_PARTY.md app/assets/licences.txt "$app/Contents/Resources/"

who=${OTL_MAC_SIGN:--}
sign() {
  if [ "$who" = "-" ]; then codesign --force --sign - "$@"; else codesign --force --options runtime --timestamp --sign "$who" "$@"; fi
}
[ -x "$app/Contents/Resources/rife/rife-ncnn-vulkan" ] && sign "$app/Contents/Resources/rife/rife-ncnn-vulkan"
for f in "$app"/Contents/Frameworks/*; do sign "$f"; done
sign --entitlements app/macos/Runner/Release.entitlements "$app"
codesign --verify --deep --strict "$app"

v=$(sed -n 's/^version: \([0-9.]*\)+.*/\1/p' app/pubspec.yaml)
out=out/macos
[ -d "$out" ] && rm -r "$out"
mkdir -p "$out"
work=$(mktemp -d)
trap 'rm -r "$work"' EXIT
cp -R "$app" "$work/"
ln -s /Applications "$work/Applications"
hdiutil create -quiet -volname "Open Timelapser" -srcfolder "$work" -format UDZO "$out/OpenTimelapser-$v-macos.dmg"
[ "$who" = "-" ] || sign "$out/OpenTimelapser-$v-macos.dmg"
ls -l "$out"
