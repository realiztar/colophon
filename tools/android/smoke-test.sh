#!/usr/bin/env bash
# Smoke test of the spike reader on a running emulator (or a connected
# phone): installs the APK, waits for the benchmark, reads a few pages,
# rotates, switches the system to the dark theme and to another navigation
# bar, leaves with back and opens the app again, tries Vello on the GPU and
# starts the app cold a few more times. In CI it also restarts the emulator
# with "Don't keep activities", to have the system destroy the activity.
# Saves screenshots and the logs in OUT_DIR, and when it fails, the stacks
# of the app's threads. Fails when the app crashes, panics, stops answering
# or gets recreated; a GPU failure is only reported, since the emulator's
# GPU says little about a phone's. Puts back the settings it changes.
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

# The app's process id, empty when it does not run.
pid() {
  adb shell pidof "$package" 2> /dev/null | tr -d '\r' || true
}

# Waits up to $2 seconds for the app's log to say $1.
wait_log() {
  local text="$1" seconds="$2" log stopped=0
  for _ in $(seq "$seconds"); do
    running || stopped=$((stopped + 1))
    log="$(adb logcat -d -s 'colophon:*')"
    if grep -F "$text" <<< "$log" > /dev/null; then
      return 0
    fi
    if grep -F "panicked at" <<< "$log" >&2; then
      echo "the app panicked while waiting for: $text" >&2
      return 1
    fi
    # The last lines of a process can reach the log just after it ends:
    # read it once more before giving up.
    if ((stopped > 1)); then
      echo "the app stopped while waiting for: $text" >&2
      return 1
    fi
    sleep 1
  done
  echo "timed out after $seconds s waiting for: $text" >&2
  return 1
}

# The focused window and app, which get the keys.
state() {
  adb shell dumpsys window | grep -E "mCurrentFocus|mFocusedApp" || true
}

# Keys go to the focused window: a system dialog in front of the app (an
# emulator's launcher "isn't responding", say) would take them. Closes one.
own_focus() {
  if ! state | grep -F "$package" > /dev/null; then
    state
    echo "the app does not have the focus: closing system dialogs"
    adb shell am broadcast -a android.intent.action.CLOSE_SYSTEM_DIALOGS > /dev/null || true
    sleep 2
    state
  fi
}

key() {
  adb shell input keyevent "$@"
  sleep 1
}

# Width and height of a PNG file.
png_size() {
  python3 -c 'import struct, sys; print(*struct.unpack(">II", open(sys.argv[1], "rb").read(24)[16:24]))' "$1"
}

# Changes at every boot of the device.
boot_id() {
  timeout 10 adb shell cat /proc/sys/kernel/random/boot_id 2> /dev/null | tr -d '\r' || true
}

# Locks the screen at a rotation: 0 is portrait, 1 a quarter turn.
rotate() {
  adb shell wm user-rotation lock "$1"
  sleep 3
}

# Moves the device's logs into OUT_DIR, which keeps them all: the steps
# clear the device's log to wait for lines of their own.
keep_logs() {
  adb logcat -d -s 'colophon:*' 2> /dev/null | grep -vF -- "--------- beginning of" >> "$out/colophon.txt" || true
  adb logcat -d -b crash 2> /dev/null | grep -vF -- "--------- beginning of" >> "$out/crash.txt" || true
  adb logcat -d >> "$out/logcat.txt" 2> /dev/null || true
  adb logcat -c || true
}

# What the system did with the app (processes started and ended, activities
# created, recreated and destroyed) and the configuration changes, with the
# bits that changed (android.content.pm.ActivityInfo.CONFIG_*). This log
# outlives `logcat -c`, not a reboot.
keep_events() {
  adb logcat -d -b events 2> /dev/null | grep -E "configuration_changed|$package" >> "$out/events.txt" || true
}

# Fails if the logs hold a crash or a panic of the app.
no_crash() {
  if { cat "$out/crash.txt" 2> /dev/null || true; adb logcat -d -b crash || true; } | grep -F "$package"; then
    echo "the app crashed" >&2
    return 1
  fi
  if { cat "$out/colophon.txt" 2> /dev/null || true; adb logcat -d -s 'colophon:*' || true; } | grep -F "panicked at"; then
    echo "the app panicked" >&2
    return 1
  fi
}

# What the app was doing when the test failed: the stack of each of its
# threads, read as root (the emulator's google_apis images allow it), and
# everything its process logged.
diagnose() {
  local pid
  pid="$(adb shell pidof "$package" 2> /dev/null || true)"
  [[ -n "$pid" ]] || return 0
  if ! adb shell su 0 debuggerd -b "$pid" > "$out/threads.txt" 2>&1; then
    adb root > /dev/null 2>&1 && adb wait-for-device
    adb shell debuggerd -b "$pid" > "$out/threads.txt" 2>&1 || true
  fi
  adb logcat -d --pid="$pid" > "$out/process.txt" 2>&1 || true
}

# In CI, also writes the app's log and the screenshots (halved, base64) into
# the job's log, for readers who cannot download the run's artifacts.
publish() {
  [[ -n "${CI:-}" ]] || return 0
  echo "BEGIN-APP-LOG"
  cat "$out/colophon.txt"
  echo "END-APP-LOG"
  local file
  for file in events crash threads process; do
    [[ -s "$out/$file.txt" ]] || continue
    echo "::group::$file.txt"
    cat "$out/$file.txt"
    echo "::endgroup::"
  done
  local png name
  for png in "$out"/*.png; do
    [[ -e "$png" ]] || continue
    name="$(basename "$png" .png)"
    echo "BEGIN-SCREENSHOT $name"
    if command -v convert > /dev/null; then
      convert "$png" -resize 50% -quality 80 jpg:- | base64 -w 76
    else
      base64 -w 76 "$png"
    fi
    echo "END-SCREENSHOT $name"
  done
}

# Settings the test changes, as they were, to put back at the end.
rotation=""
night=""
navbar=""
destroying=""

restore() {
  [[ -z "$destroying" ]] || adb shell settings put global always_finish_activities 0 || true
  [[ -z "$navbar" ]] || adb shell cmd overlay enable-exclusive --category "$navbar" || true
  case "$night" in
    yes | no | auto) adb shell cmd uimode night "$night" > /dev/null || true ;;
  esac
  case "$rotation" in
    free* | lock*) adb shell wm user-rotation "$rotation" || true ;;
  esac
}

finish() {
  local status=$?
  if ((status != 0)); then
    adb exec-out screencap -p > "$out/99-al-fallar.png" 2> /dev/null || true
    state
    diagnose
  fi
  restore
  keep_logs
  keep_events
  publish
}
trap finish EXIT

rotation="$(adb shell wm user-rotation 2> /dev/null | tr -d '\r' || true)"
rotate 0
adb install -r "$apk"
adb logcat -c

echo "== first start"
adb shell am start -W -n "$activity"
wait_log "first frame" 120
shot 00-midiendo
wait_log "benchmark done" 900
shot 01-resultados

echo "== reading"
own_focus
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
keep_logs
rotate 1
shot 08-horizontal
read -r width height <<< "$(png_size "$out/08-horizontal.png")"
if ((width <= height)); then
  echo "the screen did not turn: the screenshot is ${width}×${height}" >&2
  exit 1
fi
wait_log "resized to" 30
rotate 0
running || {
  echo "the app did not survive the rotation" >&2
  exit 1
}

echo "== configuration changes"
# The activity takes every configuration change itself: the system must
# not recreate it, since winit cannot make a second event loop. The dark
# theme changes uiMode. Another navigation bar is a theme overlay, like the
# system's dynamic colors, and changes assetsPaths.
before="$(pid)"
night="$(adb shell cmd uimode night 2> /dev/null | tr -d '\r' | sed -n 's/^Night mode: //p' || true)"
case "$night" in
  yes) adb shell cmd uimode night no ;;
  no | auto) adb shell cmd uimode night yes ;;
  *) echo "night mode is \"$night\": left as it is" ;;
esac
sleep 3
case "$night" in
  yes | no | auto) adb shell cmd uimode night "$night" ;;
esac
navbars="$(adb shell cmd overlay list android | tr -d '\r' | grep -F ".navbar." || true)"
current="$(sed -n 's/^ *\[x\] *//p' <<< "$navbars" | head -n 1)"
if [[ "$current" == *threebutton ]]; then
  other=com.android.internal.systemui.navbar.gestural
else
  other=com.android.internal.systemui.navbar.threebutton
fi
if [[ -n "$current" ]] && grep -F "$other" <<< "$navbars" > /dev/null; then
  echo "navigation bar: $current, then $other"
  navbar="$current"
  adb shell cmd overlay enable-exclusive --category "$other" || echo "could not switch to $other"
  sleep 4
  shot 09-otra-barra
  adb shell cmd overlay enable-exclusive --category "$current"
  navbar=""
  sleep 4
else
  echo "no other navigation bar to switch to: $navbars"
fi
after="$(pid)"
if [[ "$after" != "$before" ]]; then
  echo "the system recreated the app: process ${before:-none}, now ${after:-none}" >&2
  exit 1
fi
own_focus
key KEYCODE_T # the next theme: the app still answers
wait_log "Some(Theme)" 15

echo "== back, twice: to the results, then out of the app"
key KEYCODE_BACK
shot 10-resultados-otra-vez
key KEYCODE_BACK
sleep 2
if running; then
  echo "the app is still running after back on its first screen" >&2
  exit 1
fi
no_crash

echo "== second start"
# winit makes one event loop per process: the app must start cleanly again.
keep_logs
adb shell am start -W -n "$activity"
wait_log "bundled books" 60
wait_log "first frame" 120
wait_log "benchmark done" 900
shot 11-de-nuevo
no_crash

echo "== Vello on the GPU"
own_focus
key KEYCODE_G
if wait_log "measured: Vello GPU" 600; then
  shot 12-gpu
  adb logcat -d -s 'colophon:*' | grep -F "Vello GPU:" | tee "$out/gpu.txt"
else
  echo "the GPU test did not finish (see logcat.txt)" | tee "$out/gpu.txt"
fi

echo "== cold starts"
# A start once drew nothing on the emulator: start it a few more times, so
# that a rare hang shows up here, with the stacks of its threads.
for i in 1 2 3 4 5 6 7 8; do
  adb shell am force-stop "$package"
  keep_logs
  adb shell am start -W -n "$activity" > /dev/null
  wait_log "first frame" 60
  echo "start $i: $(adb logcat -d -s 'colophon:*' | grep -F "first frame" | sed 's/.*first frame/first frame/')"
done
adb shell am force-stop "$package"
no_crash

echo "== after a reboot"
# Only in CI, where the emulator is thrown away after the test.
# - Just after it starts, Android applies theme overlays, which change
#   assetsPaths: that once made it recreate the activity, and the app hung.
#   The app starts at once and must keep its process.
# - "Don't keep activities" takes effect at boot. The system then destroys
#   the activity once it is in the background, and Android waits in
#   onDestroy until the app's main function returns: the app must end its
#   process rather than hang.
if [[ -z "${CI:-}" ]]; then
  echo "skipped: it restarts the device"
else
  destroying=1
  adb shell settings put global always_finish_activities 1
  keep_events
  keep_logs
  booted_before="$(boot_id)"
  adb reboot
  for _ in $(seq 150); do
    sleep 2
    if [[ "$(boot_id)" != "$booted_before" ]] &&
      [[ "$(timeout 10 adb shell getprop sys.boot_completed 2> /dev/null | tr -d '\r')" == 1 ]]; then
      break
    fi
  done
  if [[ "$(boot_id)" == "$booted_before" ]]; then
    echo "the emulator did not start again" >&2
    exit 1
  fi
  adb shell wm dismiss-keyguard || true
  adb logcat -c
  adb shell am start -W -n "$activity"
  wait_log "first frame" 120
  before="$(pid)"
  wait_log "benchmark done" 900
  shot 13-tras-reiniciar
  after="$(pid)"
  if [[ "$after" != "$before" ]]; then
    echo "the system recreated the app after the reboot: process ${before:-none}, now ${after:-none}" >&2
    exit 1
  fi
  key KEYCODE_HOME
  wait_log "activity destroyed" 60
  sleep 2
  if running; then
    echo "the app still runs after the system destroyed its activity" >&2
    exit 1
  fi
  echo "the system destroyed the activity and the app ended its process"
  adb shell settings put global always_finish_activities 0
  destroying=""
  no_crash
fi

echo "== done"
