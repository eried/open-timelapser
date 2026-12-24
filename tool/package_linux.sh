#!/bin/sh
# Packs the built Linux app into out/linux: a .deb, which brings FFmpeg along, and a .tar.gz.
#   sh tool/package_linux.sh [--build]
set -eu
cd "$(dirname "$0")/.."
[ "${1:-}" = "--build" ] && sh tool/build_linux.sh
v=$(sed -n 's/^version: \([0-9.]*\)+.*/\1/p' app/pubspec.yaml)
from=app/build/linux/x64/release/bundle
[ -x "$from/opentimelapser" ] || { echo "Build the app first, or add --build."; exit 1; }
out=out/linux
[ -d "$out" ] && rm -r "$out"
mkdir -p "$out"

name="OpenTimelapser-$v-linux-x64"
work=$(mktemp -d)
trap 'rm -r "$work"' EXIT
cp -r "$from" "$work/app"
from="$work/app"
# Nine tenths of the engine's file only help a debugger.
strip --strip-debug "$from/lib/libotl.so"
cp -r "$from" "$work/$name"
cp LICENSE THIRD_PARTY.md app/assets/licences.txt packaging/linux/opentimelapser.desktop "$work/$name/"
cp app/linux/icons/256.png "$work/$name/opentimelapser.png"
tar -C "$work" --owner=0 --group=0 -czf "$out/$name.tar.gz" "$name"

deb="$work/deb"
mkdir -p "$deb/DEBIAN" "$deb/usr/lib/opentimelapser" "$deb/usr/bin" "$deb/usr/share/applications" "$deb/usr/share/doc/opentimelapser"
cp -r "$from/." "$deb/usr/lib/opentimelapser/"
ln -s ../lib/opentimelapser/opentimelapser "$deb/usr/bin/opentimelapser"
cp packaging/linux/opentimelapser.desktop "$deb/usr/share/applications/org.opentimelapser.opentimelapser.desktop"
cp LICENSE "$deb/usr/share/doc/opentimelapser/copyright"
cp THIRD_PARTY.md app/assets/licences.txt "$deb/usr/share/doc/opentimelapser/"
for i in app/linux/icons/*.png; do
  s=$(basename "$i" .png)
  mkdir -p "$deb/usr/share/icons/hicolor/${s}x$s/apps"
  cp "$i" "$deb/usr/share/icons/hicolor/${s}x$s/apps/opentimelapser.png"
done
size=$(du -sk "$deb/usr" | cut -f1)
# Systems with an older one can't run what is built here, and apt says so before installing.
glibc=$(objdump -T "$from/opentimelapser" "$from"/lib/*.so | grep -o 'GLIBC_[0-9.]*' | sort -Vu | tail -1 | cut -d_ -f2)
sed -e "s/@VERSION@/$v/" -e "s/@SIZE@/$size/" -e "s/@GLIBC@/$glibc/" packaging/linux/control > "$deb/DEBIAN/control"
chmod -R u+rwX,go+rX,go-w "$deb"
dpkg-deb --root-owner-group -Zxz --build "$deb" "$out/$name.deb" > /dev/null
ls -l "$out"
