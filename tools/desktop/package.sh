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
mapfile -t books < <(sed -e 's/#.*//' -e 's/[[:space:]]*$//' -e '/^$/d' "$spike/books.txt")
n=0
for book in "${books[@]}"; do
  [[ -s "$book" ]] || die "missing $book: tools/corpus/fetch.sh"
  n=$((n + 1))
  # The program sorts the books by name: the number keeps this order.
  cp "$book" "$out/books/$(printf '%02d' "$n")-$(basename "$book")"
done

case "$name" in
  reader)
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
    ;;
  ui-slint | ui-dioxus)
    if [[ "$name" == ui-slint ]]; then
      framework="Slint" other="Dioxus Native" other_exe="colophon-spike-dioxus"
      log="En Windows el registro queda en colophon.log, al lado del programa;
en Linux sale en la terminal. Si algo falla, mandame ese archivo."
      shelf="
- 3D (prueba D): los primeros 12, 30 o 100 libros como libros de tapa dura.
  Pasá el puntero por encima: se inclinan y el de abajo del puntero se
  levanta. Hacé clic en uno para abrirlo; los que tienen texto siguen al
  lector, que crece desde el libro y al volver se achica hasta él. Arriba
  a la derecha: cuadros por segundo y memoria de video.
  Necesita una placa de video con Direct3D 12 (Windows) o Vulkan (Linux).
  Si el 3D va lento, o con «Reducir movimiento» o el ahorro de batería,
  los libros quedan planos, con sombras; el subtítulo dice por qué. En
  Ajustes, «Libros en 3D»: Automático, En 3D o Planos.
- Página que se curva (prueba D): en Ajustes, animación de página
  «Curvar». La hoja se enrolla como papel al pasarla."
    else
      framework="Dioxus Native" other="Slint" other_exe="colophon-spike-slint"
      log="La ventana de consola muestra el registro: si algo falla, copiá lo
que dice."
      shelf=""
    fi
    cat > "$out/LEEME.txt" << TEXT
Colophon · prueba B (Fase 0): la app de prueba hecha con $framework.
La otra, $other_exe, es la misma app hecha con $other,
para comparar los dos frameworks.

Abrí $package (en Windows, $package.exe):

- Biblioteca: 500 portadas de prueba; las primeras son libros reales de
  dominio público. Hacé clic en una para ver su ficha y en "Leer" para
  abrirla.
- Lector: clic a la derecha o a la izquierda (o flechas y barra
  espaciadora) para pasar páginas, en el centro para mostrar u ocultar las
  barras. Escape: volver.$shelf
- Ajustes: nombre, idioma, modo claro u oscuro, colores del sistema o de la
  portada, reducir movimiento, tema de lectura, animación de página y
  tamaño de letra.
- Resultados: "Medir rendimiento" (o F5) recorre la biblioteca, abre fichas
  y pasa páginas (y en la app de Slint, también la página que se curva y
  los libros en 3D y planos), y muestra fps, tiempos de cuadro y memoria.
  Mientras mide, no toques nada.
- Cambiá el ancho de la ventana para ver las tres disposiciones de
  Material 3: compacta (barra abajo), media y expandida (riel al costado).
  La variable COLOPHON_WINDOW=412x892 abre la ventana con ese tamaño.

Los libros incluidos son de dominio público (Standard Ebooks y Project
Gutenberg).

$log

En Windows:

- La primera vez puede aparecer "Windows protegió su PC", porque el
  programa todavía no está firmado. Tocá "Más información" y después
  "Ejecutar de todas formas".
- vcruntime140.dll, vcruntime140_1.dll y msvcp140.dll son de Microsoft (el
  runtime de Visual C++): el programa los necesita al lado.
TEXT
    ;;
  *) die "no LEEME.txt for $name" ;;
esac
echo "$out: $(du -sh "$out" | cut -f1)"
