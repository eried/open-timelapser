#!/bin/sh
# Installs and runs integration_test/android_test.dart on a phone, taking a picture of each
# screen: tool/tour_android.sh <serial> <folder for the pictures> <folder with photos/ and clips/>
# The app's data on the phone is left alone, but its folder in Android/data is made new.
# Stops if another app is in front, because somebody may be using the phone.
cd "$(dirname "$0")/.."
. tool/android_env.sh
export MSYS_NO_PATHCONV=1
app=org.opentimelapser.opentimelapser
phone="$1" out="$2" from="$3"
mkdir -p "$out"
a() { "$adb" -s "$phone" "$@"; }
front() { a shell 'dumpsys window | grep mCurrentFocus' | head -1; }
case "$(front)" in *launcher* | *Launcher* | *$app*) ;; *) echo "Another app is in front: $(front)"; exit 1 ;; esac
a install -r app/build/app/outputs/flutter-apk/app-release.apk || exit 1
own=/storage/emulated/0/Android/data/$app/files
a shell am force-stop $app
a shell rm -rf "${own%/files}"
a logcat -c
a shell am start -n $app/.MainActivity
until a shell "ls $own" 2>/dev/null | grep -q made; do sleep 1; done
a push -a "$from/photos/." $own/photos/ | tail -1
a push -a "$from/clips/." $own/clips/ | tail -1
a shell "touch $own/go"
n=0
cr=$(printf '\r')
a logcat -v raw flutter:I '*:S' | while read -r line; do
  line=${line%"$cr"}
  case "$line" in
  'OTL shot '*)
    n=$((n + 1))
    # The question about notifications is left unanswered.
    case "$(front)" in *permissioncontroller*) a shell input keyevent KEYCODE_BACK; sleep 1 ;; esac
    a exec-out screencap -p >"$out/$(printf %02d $n)-${line#OTL shot }.png"
    ;;
  *) echo "${line#OTL }" ;;
  esac
  case "$line" in 'OTL finished' | *'All tests passed'* | *'Some tests failed'*) break ;; esac
done
