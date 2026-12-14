#!/usr/bin/env bash
# Makes the DjVu files the tests read, with DjVuLibre's own tools, and the
# pictures DjVuLibre renders of them, to compare against.
#
# book.djvu, a bundled document of four 600 x 800 pages at 300 dpi:
#   1. color: a wavelet (IW44) picture from c44;
#   2. bilevel: black bars standing for words, a JB2 page from cjb2, with a
#      hidden text layer of lines and words;
#   3. compound: a JB2 mask, a colored foreground and a background, put
#      together by djvumake, with a hidden text layer down to characters;
#   4. grayscale: an IW44 picture from c44.
# It has an outline and document metadata (title and author).
# indirect/: the same book as an indirect document, one file per page.
# rotated.djvu: page 2 alone, turned a quarter.
# ref-*.png: ddjvu's renders, made with this script's own PNG writer.
#
# Needs python3 and DjVuLibre (Debian and Ubuntu: apt-get install
# djvulibre-bin). Usage: crates/colophon-djvu/tests/fixtures/make.sh
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
cd "$work"

# The source pictures, as PNM files.
python3 - <<'EOF'
W, H = 600, 800

def write(name, magic, rows, scale=None):
    with open(name, "wb") as f:
        f.write(b"%s\n%d %d\n" % (magic, W, H))
        if scale is not None:
            f.write(b"%d\n" % scale)
        for row in rows:
            f.write(bytes(row))

def pbm_rows(boxes):
    # P4: 1 is black, rows padded to whole bytes.
    for y in range(H):
        bits = [any(x0 <= x < x1 and y0 <= y < y1 for x0, y0, x1, y1 in boxes) for x in range(W)]
        row = []
        for i in range(0, W, 8):
            byte = 0
            for b in bits[i:i + 8]:
                byte = byte << 1 | b
            row.append(byte << (8 - len(bits[i:i + 8])))
        yield row

# Page 1: a pale gradient with a red block, a green block and a blue disc.
def color():
    for y in range(H):
        row = []
        for x in range(W):
            c = (200 + 55 * x // (W - 1), 220, 255 - 55 * y // (H - 1))
            if 100 <= x < 300 and 100 <= y < 250:
                c = (200, 40, 40)
            elif 300 <= x < 500 and 400 <= y < 600:
                c = (40, 160, 60)
            elif (x - 150) ** 2 + (y - 600) ** 2 < 80 ** 2:
                c = (40, 60, 200)
            row.extend(c)
        yield row
write("color.ppm", b"P6", color(), 255)

# Page 2: words as bars, in four lines. The text layer (p2.txt) matches.
words = [
    (60, 100, 220, 140), (250, 100, 330, 140), (360, 100, 540, 140),
    (60, 180, 160, 220), (190, 180, 290, 220), (320, 180, 400, 220),
    (60, 260, 200, 300),
    (60, 340, 140, 380), (170, 340, 330, 380),
]
write("words.pbm", b"P4", pbm_rows(words))

# Page 3: a letter-sized bar for each character of "Ink on paper", and a
# bar for "Niño", in dark red on a pale green background.
chars = [(80, 120, 100, 170), (105, 120, 135, 170), (140, 120, 170, 170),
         (200, 120, 228, 170), (232, 120, 260, 170)]
chars += [(290 + 30 * i, 120, 316 + 30 * i, 170) for i in range(5)]
chars += [(80, 220, 200, 260)]
write("mask.pbm", b"P4", pbm_rows(chars))
def compound():
    for y in range(H):
        row = []
        for x in range(W):
            ink = any(x0 <= x < x1 and y0 <= y < y1 for x0, y0, x1, y1 in chars)
            row.extend((150, 20, 20) if ink else (225, 240, 200 + 40 * x // (W - 1)))
        yield row
write("compound.ppm", b"P6", compound(), 255)

# Page 4: a gray gradient with a dark square.
def gray():
    for y in range(H):
        yield [40 if 200 <= x < 400 and 300 <= y < 500 else 230 - 100 * y // (H - 1) for x in range(W)]
write("gray.pgm", b"P5", gray(), 255)
EOF

# DjVu coordinates start at the bottom left: y here is 800 minus the y of
# the pictures above.
cat > p2.txt <<'EOF'
(page 0 0 600 800
 (line 60 660 540 700
  (word 60 660 220 700 "Colophon")
  (word 250 660 330 700 "reads")
  (word 360 660 540 700 "DjVu"))
 (line 60 580 400 620
  (word 60 580 160 620 "hidden")
  (word 190 580 290 620 "text")
  (word 320 580 400 620 "layers,"))
 (line 60 500 200 540
  (word 60 500 200 540 "exam-"))
 (line 60 420 330 460
  (word 60 420 140 460 "ple")
  (word 170 420 330 460 "search")))
EOF
cat > p3.txt <<'EOF'
(page 0 0 600 800
 (line 80 630 436 680
  (word 80 630 170 680
   (char 80 630 100 680 "I") (char 105 630 135 680 "n") (char 140 630 170 680 "k"))
  (word 200 630 260 680
   (char 200 630 228 680 "o") (char 232 630 260 680 "n"))
  (word 290 630 436 680
   (char 290 630 316 680 "p") (char 320 630 346 680 "a") (char 350 630 376 680 "p")
   (char 380 630 406 680 "e") (char 410 630 436 680 "r")))
 (line 80 540 200 580
  (word 80 540 200 580 "Niño")))
EOF
cat > outline.txt <<'EOF'
(bookmarks
 ("Colors" "#1")
 ("Words" "#2"
  ("Ink on paper" "#p3.djvu")
  ("Gray" "#4"))
 ("Elsewhere" "https://example.com/"))
EOF
cat > meta.txt <<'EOF'
title	"A Tiny DjVu Book"
author	"Colophon Tests"
EOF

c44 -dpi 300 color.ppm p1.djvu
cjb2 -dpi 300 words.pbm p2.djvu
djvused p2.djvu -e 'select 1; set-txt p2.txt' -s
cjb2 -dpi 300 mask.pbm mask.djvu
djvumake p3.djvu INFO=600,800,300 Sjbz=mask.djvu PPM=compound.ppm
djvused p3.djvu -e 'select 1; set-txt p3.txt' -s
c44 -dpi 300 gray.pgm p4.djvu

djvm -c book.djvu p1.djvu p2.djvu p3.djvu p4.djvu
djvused book.djvu -e 'set-outline outline.txt; create-shared-ant; set-meta meta.txt' -s
rm -rf indirect && mkdir indirect
djvmcvt -i book.djvu indirect index.djvu
cp p2.djvu rotated.djvu
djvused rotated.djvu -e 'set-rotation 1' -s

# DjVuLibre's renders: every page of the book at a quarter of its size,
# pages 2 and 3 at full size, and the turned page.
for page in 1 2 3 4; do
  ddjvu -format=ppm -page=$page -size=150x200 book.djvu "ref-book-$page.ppm"
done
ddjvu -format=ppm -page=2 -size=600x800 book.djvu ref-book-2-full.ppm
ddjvu -format=ppm -page=3 -size=600x800 book.djvu ref-book-3-full.ppm
ddjvu -format=ppm -size=200x150 rotated.djvu ref-rotated.ppm

python3 - ref-*.ppm <<'EOF'
import struct, sys, zlib

def png(path, width, height, rgb):
    raw = b"".join(b"\0" + rgb[y * width * 3:(y + 1) * width * 3] for y in range(height))
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    with open(path, "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n")
        f.write(chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)))
        f.write(chunk(b"IDAT", zlib.compress(raw, 9)))
        f.write(chunk(b"IEND", b""))

def ppm(data):
    # Four header fields, then a single white space byte, then the pixels.
    fields, at = [], 0
    while len(fields) < 4:
        while data[at:at + 1].isspace():
            at += 1
        end = at
        while not data[end:end + 1].isspace():
            end += 1
        fields.append(data[at:end])
        at = end
    assert fields[0] == b"P6" and fields[3] == b"255"
    return int(fields[1]), int(fields[2]), data[at + 1:]

for name in sys.argv[1:]:
    width, height, rgb = ppm(open(name, "rb").read())
    png(name[:-4] + ".png", width, height, rgb[:width * height * 3])
EOF

rm -rf "$here/indirect"
cp -r indirect "$here/indirect"
cp book.djvu rotated.djvu ref-*.png "$here/"
ls -l "$here" "$here/indirect"
