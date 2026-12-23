#!/bin/sh
# Puts the AI in-betweener (rife-ncnn-vulkan, MIT) and its rife-v4.6 model in
# third_party/rife/linux or third_party/rife/macos, from the official release. The app's build
# copies that folder next to the app.
#   sh tool/get_rife.sh linux|macos
set -eu
case "${1:-}" in
  linux) name=ubuntu ;;
  macos) name=macos ;;
  *) echo "Say linux or macos."; exit 1 ;;
esac
root=$(cd "$(dirname "$0")/.." && pwd)
out="$root/third_party/rife/$1"
zip="rife-ncnn-vulkan-20221029-$name"
tmp=$(mktemp -d)
trap 'rm -r "$tmp"' EXIT
curl -fsSL -o "$tmp/rife.zip" "https://github.com/nihui/rife-ncnn-vulkan/releases/download/20221029/$zip.zip"
unzip -q "$tmp/rife.zip" "$zip/rife-ncnn-vulkan" "$zip/LICENSE" "$zip/rife-v4.6/flownet.*" -d "$tmp"
mkdir -p "$out/rife-v4.6"
cp "$tmp/$zip/rife-ncnn-vulkan" "$tmp/$zip/LICENSE" "$out/"
cp "$tmp/$zip"/rife-v4.6/flownet.* "$out/rife-v4.6/"
chmod +x "$out/rife-ncnn-vulkan"
echo "AI in-betweener ready in $out"
