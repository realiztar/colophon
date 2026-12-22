#!/usr/bin/env bash
# Puts the desktop build of a Phase 0 spike and its books in one folder: the
# program reads the EPUB files in books/ beside it. Build it first with
# `cargo build --profile dist -p PACKAGE` (or another profile, named in
# COLOPHON_PROFILE).
#
# Usage: tools/desktop/package.sh OUT_DIR
#
# COLOPHON_SPIKE names the spike, a folder of spikes/: reader (experiment A,
# the default), ui-slint or ui-dioxus (experiment B).
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
out="${1:?usage: tools/desktop/package.sh OUT_DIR}"

die() {
  echo "error: $*" >&2
  exit 1
}

name="${COLOPHON_SPIKE:-reader}"
spike="spikes/$name"
[[ -f "$spike/Cargo.toml" && -f "$spike/books.txt" ]] || die "$spike is not a spike with a books.txt"
package="$(sed -n 's/^name = "\(.*\)"$/\1/p' "$spike/Cargo.toml" | head -1)"
profile="${COLOPHON_PROFILE:-dist}"
exe="target/$profile/$package"
[[ -f "$exe.exe" ]] && exe="$exe.exe"
[[ -f "$exe" ]] || die "no $exe: cargo build --profile $profile -p $package"

rm -rf "$out"
mkdir -p "$out/books"
cp "$exe" "$out/"
# The release profile keeps line tables for profiling: drop them from the
# copy, keeping the symbols that name functions in a backtrace. (On Windows
# they live in a separate .pdb file.)
if [[ "$exe" != *.exe ]] && command -v strip > /dev/null; then
  strip --strip-debug "$out/$(basename "$exe")"
fi
# A program built with Microsoft's toolset needs its C runtime, and Skia
# (C++) its C++ one too: a Windows install lacks them unless another
# program brought them. Microsoft allows shipping the DLLs beside the
# program; take them from the newest toolset there is, the one that built
# it.
if [[ "$exe" == *.exe ]]; then
  crt="$(compgen -G "/c/Program Files/Microsoft Visual Studio/*/*/VC/Redist/MSVC/14.*/x64/Microsoft.VC14*.CRT" |
    awk -F/ '{ print $(NF - 2) "\t" $0 }' | sort -V | tail -1 | cut -f2- || true)"
  if [[ -n "$crt" ]]; then
    for dll in vcruntime140.dll vcruntime140_1.dll msvcp140.dll; do
      cp "$crt/$dll" "$out/"
    done
    echo "runtime: $crt"
  else
    echo "warning: no Visual C++ runtime to ship; people will need to install it" >&2
  fi
fi
if [[ "${COLOPHON_BUNDLE_BOOKS:-1}" != 0 ]]; then
  mapfile -t books < <(sed -e 's/#.*//' -e 's/[[:space:]]*$//' -e '/^$/d' "$spike/books.txt")
  n=0
  for book in "${books[@]}"; do
    [[ -s "$book" ]] || die "missing $book: tools/corpus/fetch.sh"
    n=$((n + 1))
    # The program sorts the books by name: the number keeps this order.
    cp "$book" "$out/books/$(printf '%02d' "$n")-$(basename "$book")"
  done
fi

case "$name" in
  reader)
    cat > "$out/README.txt" << 'TEXT'
Colophon · experiment A (Phase 0)

Open colophon-spike-reader (on Windows, colophon-spike-reader.exe). It
first measures the book engine with the books in the books folder and shows
the results; then it is a small reader:

- Click or tap on the right to go forward, on the left to go back, and in
  the middle for the menu (size, theme, hyphenation, justified text).
- Arrows or the space bar turn pages. Escape: back to the results. + and -:
  text size. T: theme. H: hyphenation. J: justified text. B: another book.
  G: measure Vello on the GPU. R: measure again.
- Drop any DRM-free EPUB on the window to open it.

The books included are in the public domain (Standard Ebooks and Project
Gutenberg). The console window shows the log: if something fails, copy
what it says.
TEXT
    ;;
  ui-slint)
    cat > "$out/README.txt" << 'TEXT'
Colophon, your library and reader for ebooks.

Open colophon (on Windows, colophon.exe). Add your own DRM-free books with
"Add books" or by dropping them on the window: EPUB, PDF, comics (CBZ, CBR,
CB7, CBT), MOBI and AZW3 without DRM, FB2, DOCX, ODT, RTF, Markdown, HTML,
plain text, and audiobooks (M4B, MP3, M4A, Ogg, FLAC).

On Linux, reading aloud uses Speech Dispatcher: if there is no voice,
install speech-dispatcher and espeak-ng.

The log goes to the terminal on Linux, and to colophon.log beside the
program on Windows. If something fails, that file says why.

Source, help and license: https://github.com/realiztar/colophon
TEXT
    ;;
  ui-dioxus)
    cat > "$out/README.txt" << 'TEXT'
Colophon · experiment B (Phase 0): the test app built with Dioxus Native,
to compare with the same app built with Slint.

Open colophon-spike-dioxus (on Windows, colophon-spike-dioxus.exe). The
books included are in the public domain (Standard Ebooks and Project
Gutenberg). The console window shows the log.
TEXT
    ;;
  *) die "no README.txt for $name" ;;
esac
echo "$out: $(du -sh "$out" | cut -f1)"
