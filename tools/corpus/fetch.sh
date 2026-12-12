#!/usr/bin/env bash
# Downloads the public-domain EPUB test corpus into ./corpus (gitignored).
#
# Sources: Standard Ebooks (English, carefully typeset, rich CSS) and
# Project Gutenberg (Spanish and English, simpler markup). Every book here is
# in the public domain; nothing is committed to the repository.
#
# Usage: tools/corpus/fetch.sh [dest-dir]
set -euo pipefail

dest="${1:-corpus}"
mkdir -p "$dest/standardebooks" "$dest/gutenberg"
ua="colophon-corpus-fetch (test corpus for an ebook reader)"

fetch() {
  local url="$1" out="$2"
  if [[ -s "$out" ]]; then
    echo "skip  $out"
    return
  fi
  echo "fetch $out"
  curl -sSfL -A "$ua" --retry 3 -o "$out.part" "$url"
  mv "$out.part" "$out"
  sleep 1 # be gentle with the servers
}

# Standard Ebooks: "author/title" slugs. The "advanced" file is pure EPUB 3.
se_books=(
  "jane-austen/pride-and-prejudice"                       # classic prose, letters
  "arthur-conan-doyle/the-adventures-of-sherlock-holmes"  # dialogue, short stories
  "john-keats/poetry"                                     # poetry layout
  "herman-melville/moby-dick"                             # long, endnotes
  "lewis-carroll/alices-adventures-in-wonderland/john-tenniel" # illustrations
)
# SE answers the download URL with a "Your download has started" page whose
# meta refresh carries a one-time download token: follow it.
fetch_se() {
  local slug="$1" file="${1//\//_}"
  local out="$dest/standardebooks/${file}.epub"
  if [[ -s "$out" ]] && unzip -tq "$out" > /dev/null 2>&1; then
    echo "skip  $out"
    return
  fi
  rm -f "$out"
  local page="https://standardebooks.org/ebooks/$slug/downloads/${file}_advanced.epub"
  local real
  real="$(curl -sSfL -A "$ua" "$page" | grep -o 'url=[^"]*download-token=[^"]*' | head -1 | sed 's/^url=//')"
  [[ -n "$real" ]] || { echo "no download token for $slug" >&2; return 1; }
  fetch "https://standardebooks.org$real" "$out"
}
for slug in "${se_books[@]}"; do
  fetch_se "$slug"
done

# Project Gutenberg: ebook ids. EPUB 3 with images.
gutenberg_books=(
  2000   # es: Don Quijote (very long, archaic Spanish)
  53552  # es: Bécquer, Obras escogidas (poetry and prose)
  49836  # es: Unamuno, Niebla
  13507  # es: Quiroga, Cuentos de amor de locura y de muerte
  52894  # es: Rubén Darío, Azul...
  5201   # es: Zorrilla, Don Juan Tenorio (verse drama)
  17013  # es: Galdós, Fortunata y Jacinta (very long)
  1342   # en: Pride and Prejudice (compare with the SE edition)
  11     # en: Alice's Adventures in Wonderland
)
for id in "${gutenberg_books[@]}"; do
  fetch "https://www.gutenberg.org/ebooks/${id}.epub3.images" "$dest/gutenberg/pg${id}.epub"
done

echo "done: $(find "$dest" -name '*.epub' | wc -l) books in $dest"
