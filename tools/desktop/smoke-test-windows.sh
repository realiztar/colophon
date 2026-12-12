#!/usr/bin/env bash
# Smoke test of a packaged experiment B app on Windows, for CI (Git Bash on
# a GitHub runner, which has a desktop to show windows on). It opens the
# program the way a person would, from a copy of its folder, lets it
# measure itself and quit, and prints what to look at first: whether it
# starts and quits cleanly, how it draws, its measurements, which runtime
# DLLs it needs and loads, and screenshots of its window.
#
# Saves the screenshots (JPEG) and the program's log in OUT_DIR, and prints
# them too, the way tools/android/smoke-test-ui.sh does, so the job's log
# alone has them: tools/android/screenshots-from-log.py gets them back.
# Fails when the program does not start, panics, stops before it ends its
# measurements or does not quit.
#
# Usage: tools/desktop/smoke-test-windows.sh PACKAGE_DIR OUT_DIR
set -euo pipefail

usage="usage: tools/desktop/smoke-test-windows.sh PACKAGE_DIR OUT_DIR"
package="${1:?$usage}"
out="${2:?$usage}"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
mkdir -p "$out"

# A copy: the log the program writes beside itself stays out of the
# package.
run="$(mktemp -d)/$(basename "$package")"
cp -r "$package" "$run"
exe="$(compgen -G "$run/*.exe" | head -1)" || {
  echo "no program in $package" >&2
  exit 1
}
name="$(basename "$exe" .exe)"
log="$run/colophon.log"

# A screenshot of the program's window, or of the screen when it has none.
shots=0
shot() {
  shots=$((shots + 1))
  local file
  file="$out/$(printf '%02d' "$shots")-$1.jpg"
  if powershell -NoProfile -ExecutionPolicy Bypass -File "$(cygpath -w "$here/screenshot.ps1")" \
    "$(cygpath -w "$file")" "$name"; then
    echo "screenshot $(basename "$file")"
  fi
}

running() {
  kill -0 "$app" 2> /dev/null
}

has() {
  grep -qF -- "$1" "$log" 2> /dev/null
}

# Waits up to $2 seconds for the log to say $1, taking a screenshot named
# $3 every $4 seconds meanwhile, when given, up to ten in all.
wait_log() {
  local text="$1" seconds="$2" every="${4:-0}" waited
  for ((waited = 0; waited < seconds; waited++)); do
    has "$text" && return 0
    if grep -F "panicked at" "$log" 2> /dev/null >&2; then
      echo "the program panicked before: $text" >&2
      return 1
    fi
    if ! running; then
      # Its last lines can reach the file just after it ends.
      sleep 1
      has "$text" && return 0
      echo "the program stopped before: $text" >&2
      return 1
    fi
    if ((every > 0 && waited > 0 && waited % every == 0 && shots < 10)); then
      shot "$3"
    fi
    sleep 1
  done
  echo "timed out after $seconds s waiting for: $text" >&2
  return 1
}

# The DLLs the program names: Windows' own and those it ships beside it.
vs="$("/c/Program Files (x86)/Microsoft Visual Studio/Installer/vswhere.exe" -latest -products '*' \
  -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath | tr -d '\r' || true)"
dumpbin="$(compgen -G "$(cygpath -u "$vs")/VC/Tools/MSVC/*/bin/Hostx64/x64/dumpbin.exe" | sort -V | tail -1 || true)"
if [[ -n "$vs" && -n "$dumpbin" ]]; then
  echo "DLLs $name.exe names: $("$dumpbin" -nologo -dependents "$(cygpath -w "$exe")" | tr -d '\r' |
    sed -n 's/^ \{1,\}\([^ ]*\.dll\)$/\1/Ip' | paste -sd ' ')"
fi
beside=("$run"/*.dll)
[[ -e "${beside[0]}" ]] || beside=()
echo "DLLs beside it: ${beside[*]##*/}"

status=0
started=$SECONDS
COLOPHON_AUTORUN=exit COLOPHON_WINDOW=900x640 "$exe" &
app=$!

# The measurements start a moment after the window shows. A first frame
# is logged only when Skia draws on the GPU: the runner has none.
if wait_log "measuring" 120; then
  echo "measuring after $((SECONDS - started)) s"
  sleep 2
  shot inicio
  echo "Runtime and graphics DLLs it loaded:"
  powershell -NoProfile -Command "Get-Process -Name '$name' | ForEach-Object { \$_.Modules } |
    Where-Object ModuleName -Match '^(vcruntime|msvcp|ucrtbase|d3d|dxgi|opengl32|vulkan)' |
    ForEach-Object FileName | Sort-Object -Unique" | tr -d '\r' || true
  # The measurements scroll the library, open books and turn pages.
  wait_log "measured in" 900 midiendo 8 || status=1
  if ((status == 0)); then
    sleep 2
    shot resultados
    # It quits on its own a few seconds after showing the results.
    for _ in $(seq 60); do
      running || break
      sleep 1
    done
    if running; then
      echo "the program did not quit after its measurements" >&2
      status=1
    fi
  fi
else
  status=1
  shot fallo
fi
if running; then
  kill "$app" 2> /dev/null || true
  wait "$app" 2> /dev/null || true
  echo "ran for $((SECONDS - started)) s; stopped"
else
  code=0
  wait "$app" 2> /dev/null || code=$?
  echo "ran for $((SECONDS - started)) s; exit code $code"
  ((code == 0)) || status=1
fi

if [[ -f "$log" ]]; then
  cp "$log" "$out/"
  echo "From its log:"
  grep -E "books|accent|renderer|first frame|result:|measured in|leaving|WARN|ERROR|panicked" "$log" || true
  echo "BEGIN-APP-LOG"
  tr -d '\r' < "$log"
  echo "END-APP-LOG"
else
  echo "no log at $log" >&2
  status=1
fi

for file in "$out"/*.jpg; do
  [[ -f "$file" ]] || continue
  shot_name="$(basename "$file" .jpg)"
  echo "BEGIN-SCREENSHOT $shot_name"
  base64 -w 76 "$file"
  echo "END-SCREENSHOT $shot_name"
done
exit "$status"
