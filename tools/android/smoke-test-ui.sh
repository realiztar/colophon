#!/usr/bin/env bash
# Smoke test of an experiment B app (spikes/ui-slint or spikes/ui-dioxus) on
# a running emulator or a connected phone. It installs the APK, lets the app
# measure itself, then tests what the measurements do not:
#
# - the keyboard: the name field asks for it; keys typed with `input text`,
#   then text an input method sends the way Gboard does (ADBKeyboard, when
#   ADBKEYBOARD_APK names its APK), with ñ, tildes, ¿ and ¡;
# - what a screen reader sees: the accessibility tree uiautomator dumps;
# - a rotation, the system's dark theme, back on each screen, a second
#   start, cold starts, and in CI a reboot with "Don't keep activities".
#
# Saves screenshots, the logs, the accessibility tree and results.txt (the
# app's measurements and each check) in OUT_DIR. Fails when the app
# crashes, panics, stops answering or gets recreated; the keyboard, the
# screen reader and back are findings, recorded in results.txt, not
# failures. Puts back the settings it changes.
#
# Usage: tools/android/smoke-test-ui.sh APK OUT_DIR [PACKAGE]
# PACKAGE defaults to the one the APK's name gives: colophon.apk is
# dev.colophon.app, colophon-spike-dioxus.apk dev.colophon.spike.dioxus.
set -euo pipefail

apk="$1"
out="$2"
mkdir -p "$out"
name="$(basename "$apk" .apk)"
if [[ "$name" == colophon ]]; then default=dev.colophon.app; else default="dev.colophon.spike.${name#colophon-spike-}"; fi
package="${3:-$default}"
activity="$package/android.app.NativeActivity"
results="$out/results.txt"
: > "$results"
echo "package: $package"

note() {
  echo "$*" | tee -a "$results"
}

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

app_log() {
  adb logcat -d -s 'colophon:*'
}

# Waits up to $2 seconds for the app's log to say $1.
wait_log() {
  local text="$1" seconds="$2" log stopped=0
  for _ in $(seq "$seconds"); do
    running || stopped=$((stopped + 1))
    log="$(app_log)"
    if grep -F -- "$text" <<< "$log" > /dev/null; then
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

# Waits up to $1 seconds for the app's process to end.
wait_gone() {
  for _ in $(seq "$1"); do
    running || return 0
    sleep 1
  done
  return 1
}

# The focused window and app, which get the keys.
state() {
  adb shell dumpsys window | grep -E "mCurrentFocus|mFocusedApp" || true
}

# Keys go to the focused window: a system dialog in front of the app would
# take them. Closes one.
own_focus() {
  if ! state | grep -F "$package" > /dev/null; then
    state
    echo "the app does not have the focus: closing system dialogs"
    adb shell am broadcast -a android.intent.action.CLOSE_SYSTEM_DIALOGS > /dev/null || true
    sleep 2
  fi
}

key() {
  adb shell input keyevent "$@"
  sleep 1
}

# Whether the system shows a soft keyboard.
keyboard_shown() {
  adb shell dumpsys input_method | grep -q "mInputShown=true"
}

# Width and height of a PNG file.
png_size() {
  python3 -c 'import struct, sys; print(*struct.unpack(">II", open(sys.argv[1], "rb").read(24)[16:24]))' "$1"
}

boot_id() {
  timeout 10 adb shell cat /proc/sys/kernel/random/boot_id 2> /dev/null | tr -d '\r' || true
}

rotate() {
  adb shell wm user-rotation lock "$1"
  sleep 3
}

autorun() {
  adb shell setprop debug.colophon.autorun "${1:-0}"
}

# Moves the device's logs into OUT_DIR, which keeps them all: the steps
# clear the device's log to wait for lines of their own.
keep_logs() {
  adb logcat -d -s 'colophon:*' 2> /dev/null | grep -vF -- "--------- beginning of" >> "$out/colophon.txt" || true
  adb logcat -d -b crash 2> /dev/null | grep -vF -- "--------- beginning of" >> "$out/crash.txt" || true
  adb logcat -d >> "$out/logcat.txt" 2> /dev/null || true
  adb logcat -c || true
}

keep_events() {
  adb logcat -d -b events 2> /dev/null | grep -E "configuration_changed|$package" >> "$out/events.txt" || true
}

no_crash() {
  if { cat "$out/crash.txt" 2> /dev/null || true; adb logcat -d -b crash || true; } | grep -F "$package"; then
    echo "the app crashed" >&2
    return 1
  fi
  if { cat "$out/colophon.txt" 2> /dev/null || true; app_log || true; } | grep -F "panicked at"; then
    echo "the app panicked" >&2
    return 1
  fi
}

# The stack of each of the app's threads, read as root (the emulator's
# google_apis images allow it), and everything its process logged.
diagnose() {
  local pid
  pid="$(pid)"
  [[ -n "$pid" ]] || return 0
  if ! adb shell su 0 debuggerd -b "$pid" > "$out/threads.txt" 2>&1; then
    adb root > /dev/null 2>&1 && adb wait-for-device
    adb shell debuggerd -b "$pid" > "$out/threads.txt" 2>&1 || true
  fi
  adb logcat -d --pid="$pid" > "$out/process.txt" 2>&1 || true
}

# In CI, also writes the results, the app's log and the screenshots (halved,
# JPEG, base64) into the job's log.
publish() {
  [[ -n "${CI:-}" ]] || return 0
  echo "BEGIN-RESULTS"
  cat "$results"
  echo "END-RESULTS"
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
input_method=""
hard_keyboard=""
destroying=""

restore() {
  [[ -z "$destroying" ]] || adb shell settings put global always_finish_activities 0 || true
  [[ -z "$input_method" ]] || adb shell ime set "$input_method" > /dev/null || true
  case "$hard_keyboard" in
    "") ;;
    null) adb shell settings delete secure show_ime_with_hard_keyboard > /dev/null || true ;;
    *) adb shell settings put secure show_ime_with_hard_keyboard "$hard_keyboard" || true ;;
  esac
  case "$night" in
    yes | no | auto) adb shell cmd uimode night "$night" > /dev/null || true ;;
  esac
  case "$rotation" in
    free* | lock*) adb shell wm user-rotation "$rotation" || true ;;
  esac
  autorun 0 || true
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
  grep -F "result:" "$out/colophon.txt" | sed 's/.*result: /result: /' >> "$results" || true
  publish
}
trap finish EXIT

rotation="$(adb shell wm user-rotation 2> /dev/null | tr -d '\r' || true)"
rotate 0
# An emulator with a hardware keyboard would hide the on-screen one.
hard_keyboard="$(adb shell settings get secure show_ime_with_hard_keyboard | tr -d '\r')"
adb shell settings put secure show_ime_with_hard_keyboard 1
adb install -r "$apk"
adb logcat -c
note "apk: $(du -h "$apk" | cut -f1) ($apk)"

echo "== first start: the measurements, then the keyboard test"
autorun ime
adb shell am start -W -n "$activity"
wait_log "first frame" 120
note "$(app_log | grep -F "first frame" | sed 's/.*first frame/first start: first frame/' | head -1)"
shot 00-inicio
wait_log "measuring" 60
# The script waits for the 500 test covers, made once and kept.
wait_log "thumbnails:" 300
note "$(app_log | grep -F "thumbnails:" | sed 's/.*thumbnails:/first start: covers:/' | head -1)"
# What the measurements look like (the scroll, the cover flying, the
# reader), until the app shows its results: they stay up a few seconds.
for i in 1 2 3 4 5 6 7; do
  shot "01-midiendo-$i"
  for _ in 1 2 3 4; do
    app_log | grep -qF "measured in" && break 2
    sleep 0.5
  done
done
wait_log "measured in" 900
shot 02-resultados
note "memory after measuring: $(adb shell dumpsys meminfo "$package" | tr -d '\r' | grep -E "TOTAL PSS|TOTAL:" | head -1 | tr -s ' ')"

echo "== keyboard"
wait_log "name field focused" 60
sleep 2
shot 03-teclado
adb shell dumpsys input_method > "$out/input_method.txt" 2>&1 || true
if keyboard_shown; then
  note "keyboard: shown when the name field takes the focus"
else
  note "keyboard: NOT shown when the name field takes the focus"
fi
own_focus
adb shell input text "Hola"
sleep 2
if app_log | grep -F "name: Hola" > /dev/null; then
  note "keys (input text): reached the field"
else
  note "keys (input text): did NOT reach the field"
fi
adbkeyboard=""
if [[ -n "${ADBKEYBOARD_APK:-}" && -f "$ADBKEYBOARD_APK" ]]; then
  adb install -r "$ADBKEYBOARD_APK" > /dev/null
  # Its input method, as the installed APK names it (com.android.adbkeyboard/
  # .AdbIME in the classic one); the system may take a moment to list it.
  for _ in $(seq 10); do
    adbkeyboard="$(adb shell ime list -a -s | tr -d '\r' | grep -i adbkeyboard | head -1 || true)"
    [[ -z "$adbkeyboard" ]] || break
    sleep 1
  done
  [[ -n "$adbkeyboard" ]] || note "input method text: not tested (ADBKeyboard's APK lists no input method)"
fi
if [[ -n "$adbkeyboard" ]]; then
  input_method="$(adb shell settings get secure default_input_method | tr -d '\r')"
  adb shell ime enable "$adbkeyboard" > /dev/null
  adb shell ime set "$adbkeyboard" > /dev/null
  sleep 2
  text="ñandú ¿qué? ¡sí!"
  adb shell am broadcast -a ADB_INPUT_B64 --es msg "$(printf '%s' "$text" | base64 -w 0)" > /dev/null
  sleep 3
  shot 04-texto
  if app_log | grep -F -- "$text" > /dev/null; then
    note "input method text (ñ, tildes, ¿, ¡): reached the field"
  else
    last="$(app_log | grep -F "name:" | tail -1 | sed 's/.*name: //')"
    note "input method text (ñ, tildes, ¿, ¡): did NOT reach the field (it holds \"$last\")"
  fi
  adb shell ime set "$input_method" > /dev/null
  input_method=""
elif [[ -z "${ADBKEYBOARD_APK:-}" ]]; then
  note "input method text: not tested (no ADBKEYBOARD_APK)"
fi

echo "== accessibility"
if adb shell uiautomator dump /sdcard/colophon-ui.xml > /dev/null 2>&1; then
  adb pull /sdcard/colophon-ui.xml "$out/accesibilidad.xml" > /dev/null
  nodes="$(grep -o "<node " "$out/accesibilidad.xml" | wc -l)"
  named="$(grep -oE "(text|content-desc)=\"[^\"]+\"" "$out/accesibilidad.xml" | grep -c . || true)"
  note "accessibility tree (uiautomator): $nodes nodes, $named with a text or a description"
else
  note "accessibility tree: uiautomator could not dump it"
fi

echo "== rotation"
keep_logs
before="$(pid)"
rotate 1
shot 05-horizontal
read -r width height <<< "$(png_size "$out/05-horizontal.png")"
if ((width <= height)); then
  echo "the screen did not turn: the screenshot is ${width}×${height}" >&2
  exit 1
fi
rotate 0
running || {
  echo "the app did not survive the rotation" >&2
  exit 1
}

echo "== the system's dark theme"
night="$(adb shell cmd uimode night 2> /dev/null | tr -d '\r' | sed -n 's/^Night mode: //p' || true)"
case "$night" in
  yes) adb shell cmd uimode night no ;;
  no | auto) adb shell cmd uimode night yes ;;
  *) echo "night mode is \"$night\": left as it is" ;;
esac
sleep 3
shot 06-tema-del-sistema
case "$night" in
  yes | no | auto) adb shell cmd uimode night "$night" ;;
esac
sleep 2
after="$(pid)"
if [[ "$after" != "$before" ]]; then
  echo "the system recreated the app: process ${before:-none}, now ${after:-none}" >&2
  exit 1
fi
note "rotation and dark theme: the app kept its process"

echo "== back: the keyboard, the settings, then out of the app"
own_focus
if keyboard_shown; then
  key KEYCODE_BACK
fi
key KEYCODE_BACK
shot 07-atras-biblioteca
key KEYCODE_BACK
if wait_gone 8; then
  note "back on the first screen: the app closed"
else
  note "back on the first screen: the app did NOT close"
  shot 08-atras-sigue-abierta
  adb shell am force-stop "$package"
fi
no_crash

echo "== second start: thumbnails made, measurements, then out"
keep_logs
autorun exit
adb shell am start -W -n "$activity"
wait_log "first frame" 120
note "$(app_log | grep -F "first frame" | sed 's/.*first frame/second start: first frame/' | head -1)"
wait_log "measured in" 900
shot 09-segunda-medicion
if wait_gone 20; then
  note "second start: measured, then the app ended by itself"
else
  note "second start: measured, but the app did not end by itself"
  adb shell am force-stop "$package"
fi
no_crash

echo "== cold starts"
autorun 0
for i in 1 2 3 4 5; do
  adb shell am force-stop "$package"
  keep_logs
  total="$(adb shell am start -W -n "$activity" | tr -d '\r' | sed -n 's/^TotalTime: //p')"
  wait_log "first frame" 60
  note "cold start $i: system ${total:-?} ms; $(app_log | grep -F "first frame" | sed 's/.*first frame: //' | head -1)"
done
adb shell am force-stop "$package"
no_crash

echo "== after a reboot, with \"Don't keep activities\""
# Only in CI, where the emulator is thrown away after the test. The system
# destroys the activity once it is in the background, and waits in
# onDestroy until the app's main function returns: the app must end its
# process rather than hang.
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
  autorun 0
  adb shell am start -W -n "$activity"
  wait_log "first frame" 120
  sleep 10
  shot 10-tras-reiniciar
  key KEYCODE_HOME
  if wait_gone 30; then
    note "activity destroyed in the background: the app ended its process"
  else
    echo "the app still runs after the system destroyed its activity" >&2
    exit 1
  fi
  adb shell settings put global always_finish_activities 0
  destroying=""
  no_crash
fi

echo "== done"
