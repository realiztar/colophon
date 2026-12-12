#!/usr/bin/env bash
# Puts the desktop build of the spike reader and its books in one folder:
# the program reads the EPUB files in books/ beside it. Build it first with
# `cargo build --profile dist -p colophon-spike-reader` (or another profile,
# named in COLOPHON_PROFILE).
#
# Usage: tools/desktop/package.sh OUT_DIR
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
out="${1:?usage: tools/desktop/package.sh OUT_DIR}"

die() {
  echo "error: $*" >&2
  exit 1
}

profile="${COLOPHON_PROFILE:-dist}"
exe="target/$profile/colophon-spike-reader"
[[ -f "$exe.exe" ]] && exe="$exe.exe"
[[ -f "$exe" ]] || die "no $exe: cargo build --profile $profile -p colophon-spike-reader"

rm -rf "$out"
mkdir -p "$out/books"
cp "$exe" "$out/"
# The release profile keeps line tables for profiling: drop them from the
# copy, keeping the symbols that name functions in a backtrace. (On Windows
# they live in a separate .pdb file.)
if [[ "$exe" != *.exe ]] && command -v strip > /dev/null; then
  strip --strip-debug "$out/$(basename "$exe")"
fi
mapfile -t books < <(sed -e 's/#.*//' -e 's/[[:space:]]*$//' -e '/^$/d' spikes/reader/books.txt)
n=0
for book in "${books[@]}"; do
  [[ -s "$book" ]] || die "missing $book: tools/corpus/fetch.sh"
  n=$((n + 1))
  # The program sorts the books by name: the number keeps this order.
  cp "$book" "$out/books/$(printf '%02d' "$n")-$(basename "$book")"
done

cat > "$out/LEEME.txt" << 'TEXT'
Colophon · prueba A (Fase 0)

Abrí colophon-spike-reader (en Windows, colophon-spike-reader.exe). Al
empezar mide el motor con los libros de la carpeta books y muestra los
resultados; después es un lector mínimo:

- Tocá o hacé clic a la derecha para avanzar, a la izquierda para volver y
  en el centro para el menú (tamaño, tema, guiones, justificado).
- Flechas o barra espaciadora: pasar páginas. Escape: volver a los
  resultados. + y -: tamaño de letra. T: tema. H: guiones. J: justificado.
  B: otro libro. G: medir Vello en la GPU. R: repetir la medición.
- Arrastrá cualquier EPUB sin DRM a la ventana para abrirlo.

Los libros incluidos son de dominio público (Standard Ebooks y Project
Gutenberg). La ventana de consola muestra el registro: si algo falla,
copiá lo que dice.
TEXT
echo "$out: $(du -sh "$out" | cut -f1)"
