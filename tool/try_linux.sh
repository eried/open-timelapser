#!/bin/sh
# Installs the packed .deb on a system that has nothing else, and sees the app play photos on a
# screen nobody looks at. Run as root in a container, from the project's folder with photos in it:
#   docker run --rm -v "$PWD:/w" debian:12 sh /w/tool/try_linux.sh
set -eu
cd "$(dirname "$0")/.."
export DEBIAN_FRONTEND=noninteractive
apt-get update -q > /dev/null
apt-get install -y -q ./out/linux/*.deb > /dev/null
at=/usr/lib/opentimelapser
# Before anything else is installed: all it was built with came along. The app finds its own parts in lib.
LD_LIBRARY_PATH="$at/lib" ldd "$at/opentimelapser" "$at"/lib/*.so "$at/rife/rife-ncnn-vulkan" > needs.txt
if grep "not found" needs.txt; then exit 1; fi
apt-get install -y -q xvfb > /dev/null

Xvfb :9 -screen 0 1600x1000x24 > /dev/null 2>&1 &
sleep 2
export DISPLAY=:9 GDK_BACKEND=x11 OTL_LIBRARY=/tmp/library
opentimelapser "$PWD/photos" --bench > app.log 2>&1 &
app=$!
for i in $(seq 120); do
  grep -q "bench done" app.log && break
  kill -0 $app 2> /dev/null || break
  sleep 5
done
. /etc/os-release
ffmpeg -v error -y -f x11grab -video_size 1600x1000 -i :9 -frames:v 1 "window-$ID$VERSION_ID.png" || true
cat app.log
grep -q "bench done" app.log
if grep -E "panicked|No live picture" app.log; then exit 1; fi
# Some of it is too slow to be measured without a graphics card ("engine null"), but not all.
grep -q "engine {" app.log
# FFmpeg may stop before it was given everything. Writing to it then must not end the app, so
# signal 13 has to be ignored.
[ $(($(sed -n 's/^SigIgn:\s*/0x/p' /proc/$app/status) & 0x1000)) -ne 0 ]
kill $app
