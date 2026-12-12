#!/usr/bin/env bash
# Smoke test of the spike reader on a running emulator (or a connected
# phone): installs the APK, waits for the benchmark, reads a few pages,
# rotates, leaves with back and opens the app again, then tries Vello on the
# GPU. Saves screenshots and the log in OUT_DIR. Fails when the app crashes,
# panics or stops answering; a GPU failure is only reported, since the
# emulator's GPU says little about a phone's.
#
# Usage: tools/android/smoke-test.sh APK OUT_DIR
set -euo pipefail

apk="$1"
out="$2"
package=dev.colophon.spike.reader
activity="$package/android.app.NativeActivity"
mkdir -p "$out"

shot() {
  sleep 1
  adb exec-out screencap -p > "$out/$1.png"
  echo "screenshot $1"
}

running() {
  adb shell pidof "$package" > /dev/null 2>&1
}

# Waits up to $2 seconds for the app's log to say $1.
wait_log() {
  local text="$1" seconds="$2"
  for _ in $(seq "$seconds"); do
    # Not grep -q: stopping at the first match can kill adb with SIGPIPE,
    # and pipefail would count that as a miss.
    if adb logcat -d -s 'colophon:*' | grep -F "$text" > /dev/null; then
      return 0
    fi
    running || {
      echo "the app stopped while waiting for: $text" >&2
      return 1
    }
    sleep 1
  done
  echo "timed out after $seconds s waiting for: $text" >&2
  return 1
}

key() {
  adb shell input keyevent "$@"
  sleep 1
}

# Fails if the log holds a crash or a panic of the app.
no_crash() {
  if adb logcat -d -b crash | grep -F "$package"; then
    echo "the app crashed" >&2
    return 1
  fi
  if adb logcat -d -s 'colophon:*' | grep -F "panicked at"; then
    echo "the app panicked" >&2
    return 1
  fi
}

save_logs() {
  adb logcat -d > "$out/logcat.txt" 2>&1 || true
  adb logcat -d -s 'colophon:*' > "$out/colophon.txt" 2>&1 || true
}
trap save_logs EXIT

adb shell settings put system accelerometer_rotation 0
adb shell settings put system user_rotation 0
adb install -r "$apk"
adb logcat -c

echo "== first start"
adb shell am start -W -n "$activity"
shot 00-midiendo
wait_log "benchmark done" 900
shot 01-resultados

echo "== reading"
key KEYCODE_L # the first book
wait_log "opened" 60
shot 02-libro
key KEYCODE_DPAD_RIGHT KEYCODE_DPAD_RIGHT KEYCODE_DPAD_RIGHT
shot 03-tres-paginas-despues
key KEYCODE_M # the menu
shot 04-menu
key KEYCODE_EQUALS KEYCODE_EQUALS # bigger type, twice
shot 05-letra-mas-grande
key KEYCODE_T # sepia
shot 06-sepia
key KEYCODE_B # the next book
shot 07-otro-libro

echo "== rotation"
adb shell settings put system user_rotation 1
sleep 3
shot 08-horizontal
adb shell settings put system user_rotation 0
sleep 3
running || {
  echo "the app did not survive the rotation" >&2
  exit 1
}

echo "== back, twice: to the results, then out of the app"
key KEYCODE_BACK
shot 09-resultados-otra-vez
key KEYCODE_BACK
sleep 2
if running; then
  echo "the app is still running after back on its first screen" >&2
  exit 1
fi
no_crash

echo "== second start"
# winit makes one event loop per process: the app must start cleanly again.
adb logcat -c
adb shell am start -W -n "$activity"
wait_log "bundled books" 60
wait_log "benchmark done" 900
shot 10-de-nuevo
no_crash

echo "== Vello on the GPU"
key KEYCODE_G
if wait_log "measured: Vello GPU" 600; then
  shot 11-gpu
  adb logcat -d -s 'colophon:*' | grep -F "Vello GPU:" | tee "$out/gpu.txt"
else
  echo "the GPU test did not finish (see logcat.txt)" | tee "$out/gpu.txt"
fi
echo "== done"
