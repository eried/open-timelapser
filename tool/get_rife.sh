#!/bin/sh
# Puts the AI in-betweener (rife-ncnn-vulkan, MIT) and its rife-v4.6 model in
# third_party/rife/linux or third_party/rife/macos, from the official release. The app's build
# copies that folder next to the app.
#   sh tool/get_rife.sh linux|macos
set -eu
case "${1:-}" in
  linux) name=ubuntu program=5c256556195216ddfca103073b0fd37e33e154c8aa40666775fcae8d6a6580b4 ;;
  macos) name=macos program= ;; # Not known yet. It is shown below, to be written here.
  *) echo "Say linux or macos."; exit 1 ;;
esac
sum() { (sha256sum "$1" 2>/dev/null || shasum -a 256 "$1") | cut -d' ' -f1; }
# Both files go into every package, so they have to be the ones that were tried.
same() { [ "$(sum "$1")" = "$2" ] || { echo "Not the file that was tried: ${1##*/}, $(sum "$1")"; exit 1; }; }
root=$(cd "$(dirname "$0")/.." && pwd)
out="$root/third_party/rife/$1"
zip="rife-ncnn-vulkan-20221029-$name"
tmp=$(mktemp -d)
trap 'rm -r "$tmp"' EXIT
curl -fsSL -o "$tmp/rife.zip" "https://github.com/nihui/rife-ncnn-vulkan/releases/download/20221029/$zip.zip"
unzip -q "$tmp/rife.zip" "$zip/rife-ncnn-vulkan" "$zip/LICENSE" "$zip/rife-v4.6/flownet.*" -d "$tmp"
same "$tmp/$zip/rife-v4.6/flownet.bin" f334ed2260149ce0188a6dcf049844e8b0cdd912e01cbcfb63553157d2508958
if [ -n "$program" ]; then same "$tmp/$zip/rife-ncnn-vulkan" "$program"
else echo "::warning::tool/get_rife.sh can't tell yet whether this program is the right one: $(sum "$tmp/$zip/rife-ncnn-vulkan")"; fi
mkdir -p "$out/rife-v4.6"
cp "$tmp/$zip/rife-ncnn-vulkan" "$tmp/$zip/LICENSE" "$out/"
cp "$tmp/$zip"/rife-v4.6/flownet.* "$out/rife-v4.6/"
chmod +x "$out/rife-ncnn-vulkan"
echo "AI in-betweener ready in $out"
