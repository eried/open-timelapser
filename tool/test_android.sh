#!/bin/sh
# Runs the engine's own tests on a connected phone: tool/test_android.sh <serial> [<test filter>...]
# Everything lives in one folder on the phone, which is removed at the end.
set -e
cd "$(dirname "$0")/.."
. tool/android_env.sh
phone="$1"
shift
export MSYS_NO_PATHCONV=1
to=/data/local/tmp/otl-test
file=$(cd engine && cargo test --release -p otl-core --lib --no-run --target aarch64-linux-android --message-format=json 2>/dev/null | grep -o '"executable":"[^"]*otl_core[^"]*"' | tail -1 | cut -d'"' -f4 | tr -s '\\' /)
[ -n "$file" ] || { echo "The tests did not build."; exit 1; }
"$strip" -o engine/target/otl-test "$file"
"$adb" -s "$phone" shell "mkdir -p $to/tmp"
"$adb" -s "$phone" push engine/target/otl-test $to/test >/dev/null
r=0
"$adb" -s "$phone" shell "cd $to && chmod 755 test && TMPDIR=$to/tmp ./test $*" || r=$?
"$adb" -s "$phone" shell "rm -r $to"
exit $r
