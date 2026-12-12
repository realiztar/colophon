#!/usr/bin/env python3
"""Builds a synthetic "torture" EPUB with the CSS features EPUBs commonly use.

Each feature is a <section> with a numbered heading, so that renders by
different engines can be cut into the same pieces and compared side by side.

    python3 tools/torture/make_torture.py [OUT_DIR]   (default: out/torture)

Writes OUT_DIR/torture.epub, whose embedded fonts are a plain one and an
IDPF-obfuscated one (as EPUB allows; obfuscation is not DRM), and
OUT_DIR/unpacked/, the same content with both fonts plain, for browsers.

Fonts come from the system: Caladea (Apache 2.0) and Carlito (OFL). Nothing
generated here is committed.
"""

import hashlib
import io
import os
import shutil
import sys
import zipfile

from PIL import Image, ImageDraw

UID = "urn:uuid:5c1b2a7e-colophon-torture-0001"
PLAIN_FONT = "/usr/share/fonts/truetype/crosextra/Caladea-Regular.ttf"
OBFUSCATED_FONT = "/usr/share/fonts/truetype/crosextra/Carlito-Bold.ttf"

LOREM_ES = (
    "En un lugar de la Mancha, de cuyo nombre no quiero acordarme, no ha mucho tiempo "
    "que vivía un hidalgo de los de lanza en astillero, adarga antigua, rocín flaco y "
    "galgo corredor."
)
LOREM_EN = (
    "It is a truth universally acknowledged, that a single man in possession of a good "
    "fortune, must be in want of a wife."
)

CSS = """
@font-face { font-family: "Embedded Serif"; src: url(fonts/plain.ttf); }
@font-face { font-family: "Embedded Obfuscated"; src: url(fonts/obfuscated.ttf); font-weight: bold; }
/* Named families, so that every engine uses the same fonts. */
body { font-family: "DejaVu Serif", serif; }
section.t { border-top: 1px dashed #bbb; padding-top: 0.3em; margin-bottom: 1.2em; }
h2 { font-family: "DejaVu Sans", sans-serif; font-size: 0.8em; color: #a33; margin: 0 0 0.4em 0; text-align: left; }
/* 01 */ .indents p { margin: 0; text-indent: 1.5em; } .indents p.first { text-indent: 0; }
         .indents p + p.spaced { margin-top: 1em; }
/* 02 */ .al-left { text-align: left; } .al-center { text-align: center; }
         .al-right { text-align: right; } .al-justify { text-align: justify; }
/* 05 */ .sc { font-variant: small-caps; } .asc { font-variant-caps: all-small-caps; }
/* 06 */ .up { text-transform: uppercase; } .cap { text-transform: capitalize; }
         .low { text-transform: lowercase; }
/* 07 */ .ls { letter-spacing: 0.2em; } .ws { word-spacing: 0.6em; }
/* 08 */ .fs-small { font-size: small; } .fs-large { font-size: large; } .fs-xl { font-size: x-large; }
         .fs-pct { font-size: 75%; } .fs-em { font-size: 1.4em; } .fs-rem { font-size: 0.6rem; }
/* 09 */ .lh-tight { line-height: 1.1; } .lh-loose { line-height: 2.2; }
/* 10 */ .fl::first-letter { float: left; font-size: 3.2em; line-height: 0.9; margin: 0.05em 0.1em 0 0; color: #036; }
/* 11 */ .dropcap { float: left; font-size: 3.2em; line-height: 0.85; margin-right: 0.08em; font-weight: bold; }
/* 12 */ img.right { float: right; width: 40%; margin: 0 0 0.5em 0.8em; }
/* 13 */ img.left { float: left; width: 35%; margin: 0 0.8em 0.5em 0; }
/* 14 */ figure { margin: 0.5em 0; text-align: center; }
         figcaption { font-size: 0.8em; font-style: italic; margin-top: 0.3em; }
         figure img { width: 70%; }
/* 15 */ img.wide { width: 100%; }
/* 17 */ blockquote { margin: 0.5em 1.5em; padding-left: 0.8em; border-left: 4px solid #999; font-style: italic; }
/* 18 */ ul.sq { list-style-type: square; } ul.sq ul { list-style-type: circle; }
/* 19 */ ol.roman { list-style-type: lower-roman; } ol.alpha { list-style-type: upper-alpha; }
/* 20 */ dt { font-weight: bold; } dd { margin-left: 1.5em; margin-bottom: 0.3em; }
/* 21 */ table { border-collapse: collapse; width: 100%; font-size: 0.85em; }
         th, td { border: 1px solid #666; padding: 0.2em 0.4em; }
         th { background: #ddd; } td.num { text-align: right; } td.mid { vertical-align: middle; }
/* 22 */ .noteref { font-size: 0.7em; vertical-align: super; line-height: 0; }
/* 23 */ aside.footnote { font-size: 0.8em; border-top: 1px solid #ccc; margin-top: 0.5em; padding-top: 0.2em; }
/* 24 */ hr.short { width: 30%; margin: 0.8em auto; border: 0; border-top: 1px solid #333; }
         p.asterism { text-align: center; text-indent: 0; }
         p.asterism::before { content: "\\2042"; }
/* 25 */ .q::before { content: "«"; } .q::after { content: "»"; }
         .tag::after { content: " [" attr(data-n) "]"; color: #a33; }
/* 26 */ ol.counted { list-style: none; counter-reset: item; padding-left: 0; }
         ol.counted li { counter-increment: item; }
         ol.counted li::before { content: "Capítulo " counter(item) ". "; font-weight: bold; }
/* 27 */ .verse { margin: 0; padding-left: 2em; text-indent: -2em; }
         .verse.i1 { padding-left: 3em; } .verse.i2 { padding-left: 4em; }
/* 28 */ .box { border: 2px solid #369; border-radius: 8px; background: #eef4fa; padding: 0.5em 0.8em; margin: 0.5em 0; }
/* 29 */ pre { font-family: "DejaVu Sans Mono", monospace; font-size: 0.8em; background: #f4f4f4; padding: 0.4em; white-space: pre; overflow: hidden; }
/* 30 */ .embedded { font-family: "Embedded Serif", serif; }
/* 31 */ .obfuscated { font-family: "Embedded Obfuscated", sans-serif; font-weight: bold; }
/* 32 */ @media amzn-kf8 { .media-test { color: red; } }
         @media screen { .media-test { color: #080; } }
         @media print { .media-test { color: blue; } }
/* 33 */ .flex { display: flex; gap: 0.4em; } .flex > div { flex: 1; border: 1px solid #999; padding: 0.3em; font-size: 0.8em; }
/* 34 */ .raised { position: relative; top: -0.4em; font-size: 0.75em; }
/* 35 */ img.icon { height: 1.2em; vertical-align: middle; }
/* 36 */ .centered-block { max-width: 12em; margin: 0.5em auto; border: 1px solid #999; padding: 0.3em; }
/* 37 */ .calc { margin-left: calc(10% + 1em); border-left: 3px solid #c90; padding-left: 0.4em; }
/* 38 */ a { color: #1a5fb4; text-decoration: underline; } a.plain { text-decoration: none; color: inherit; border-bottom: 1px dotted; }
/* 39 */ .shadow { text-shadow: 1px 1px 2px #888; } .boxshadow { box-shadow: 2px 2px 6px #888; padding: 0.3em; }
/* 40 */ .nowrap { white-space: nowrap; } .breakall { word-break: break-all; }
/* 41 */ .table-center { display: table; margin: 0.5em auto; border: 1px solid #999; padding: 0.2em 0.6em; }
/* 42 */ .b-double { border: 4px double #333; } .b-dotted { border: 2px dotted #333; }
         .b-dashed { border: 2px dashed #333; } .b-groove { border: 4px groove #999; }
         .borders > div { margin: 0.3em 0; padding: 0.2em 0.4em; }
/* 44 */ .fl-a { float: left; width: 30%; height: 3em; background: #cde; margin-right: 0.5em; }
         .fl-b { float: right; width: 30%; height: 5em; background: #edc; margin-left: 0.5em; }
         .clear { clear: both; border-top: 1px solid #999; }
/* 45 */ .cell { display: table-cell; vertical-align: middle; height: 4em; border: 1px solid #999; padding: 0 0.5em; }
/* 46 */ .firstline::first-line { font-variant: small-caps; color: #036; }
/* 48 */ .poem { text-align: left; margin-left: 1em; }
"""

SECTIONS = [
    ("01", "Sangría de párrafos y selector adyacente", f"""
<div class="indents"><p class="first">{LOREM_ES}</p><p>{LOREM_EN}</p><p class="spaced">{LOREM_ES}</p></div>"""),
    ("02", "Alineación: izquierda, centro, derecha, justificado", f"""
<p class="al-left">Izquierda. {LOREM_EN}</p><p class="al-center">Centrado: ¿y esto?</p>
<p class="al-right">Derecha, al margen.</p><p class="al-justify">{LOREM_ES}</p>"""),
    ("03", "Cursiva, negrita y combinaciones", """
<p><i>cursiva i</i>, <em>énfasis em</em>, <b>negrita b</b>, <strong>strong</strong>,
<b><i>negrita cursiva</i></b>, <span style="font-weight:600">peso 600</span>,
<span style="font-weight:300">peso 300</span>.</p>"""),
    ("04", "Subrayado y tachado", """
<p><u>subrayado</u>, <s>tachado</s>, <span style="text-decoration: overline">sobrerrayado</span>,
<span style="text-decoration: underline wavy #c00">ondulado rojo</span>.</p>"""),
    ("05", "Versalitas", """
<p><span class="sc">Versalitas: Miguel de Cervantes</span> y
<span class="asc">ALL SMALL CAPS: UNESCO</span>.</p>"""),
    ("06", "text-transform", """
<p><span class="up">mayúsculas: ñandú</span> · <span class="cap">capitalizar cada palabra</span> ·
<span class="low">MINÚSCULAS</span></p>"""),
    ("07", "Espaciado de letras y palabras", """
<p><span class="ls">ESPACIADO</span> y <span class="ws">palabras muy separadas aquí</span>.</p>"""),
    ("08", "Tamaños: palabras clave, %, em, rem", """
<p><span class="fs-small">small</span> <span class="fs-large">large</span>
<span class="fs-xl">x-large</span> <span class="fs-pct">75%</span> <span class="fs-em">1.4em</span>
<span class="fs-rem">0.6rem</span></p>"""),
    ("09", "Interlineado", f"""
<p class="lh-tight">Interlineado 1.1. {LOREM_EN}</p><p class="lh-loose">Interlineado 2.2. {LOREM_EN}</p>"""),
    ("10", "Capitular con ::first-letter", f"""<p class="fl">{LOREM_ES} {LOREM_ES}</p>"""),
    ("11", "Capitular con span flotante", f"""
<p><span class="dropcap">E</span>n un lugar de la Mancha, de cuyo nombre no quiero acordarme, {LOREM_ES}</p>"""),
    ("12", "Imagen flotante a la derecha", f"""
<p><img class="right" src="images/box.png" alt="caja"/>{LOREM_ES} {LOREM_EN}</p>"""),
    ("13", "Imagen flotante a la izquierda", f"""
<p><img class="left" src="images/box.png" alt="caja"/>{LOREM_EN} {LOREM_ES}</p>"""),
    ("14", "Figura centrada con leyenda", """
<figure><img src="images/box.png" alt="figura"/><figcaption>Figura 1. Una caja de prueba.</figcaption></figure>"""),
    ("15", "Imagen ancha escalada al 100 %", """<p><img class="wide" src="images/wide.png" alt="ancha"/></p>"""),
    ("16", "SVG en línea", """
<svg xmlns="http://www.w3.org/2000/svg" width="200" height="80" viewBox="0 0 200 80">
<rect x="5" y="5" width="90" height="70" fill="#7aa" stroke="#033" stroke-width="3"/>
<circle cx="150" cy="40" r="32" fill="#e95"/>
<text x="20" y="48" font-size="18" fill="#fff">SVG</text></svg>"""),
    ("17", "Cita en bloque", f"""<blockquote><p>{LOREM_EN}</p></blockquote>"""),
    ("18", "Listas sin orden anidadas", """
<ul class="sq"><li>Primero</li><li>Segundo<ul><li>Anidado uno</li><li>Anidado dos</li></ul></li><li>Tercero</li></ul>"""),
    ("19", "Listas ordenadas: romanos, letras, start", """
<ol class="roman"><li>uno</li><li>dos</li><li>tres</li></ol>
<ol class="alpha" start="4"><li>cuarta letra</li><li>quinta</li></ol>"""),
    ("20", "Lista de definiciones", """
<dl><dt>Hidalgo</dt><dd>Persona que por linaje pertenecía al estamento noble.</dd>
<dt>Adarga</dt><dd>Escudo de cuero, ovalado o de forma de corazón.</dd></dl>"""),
    ("21", "Tabla con título, bordes, colspan, rowspan y alineación", """
<table><caption>Tabla 1. Capítulos y páginas</caption><tr><th>Capítulo</th><th colspan="2">Páginas</th></tr>
<tr><td rowspan="2" class="mid">Primero</td><td class="num">12</td><td class="num">1.024</td></tr>
<tr><td class="num">7</td><td class="num">88</td></tr>
<tr><td>Segundo con un texto largo que ocupa varias líneas</td><td class="num">3</td><td class="num">5</td></tr></table>"""),
    ("22", "Superíndice, subíndice y llamada a nota", """
<p>H<sub>2</sub>O, E = mc<sup>2</sup>, 1<sup>er</sup> lugar, nota<a class="noteref" href="#n1" id="r1">1</a> al pie.</p>"""),
    ("23", "Nota al pie (aside)", """
<aside class="footnote" id="n1" epub:type="footnote"><p><a href="#r1">1</a>. Texto de la nota al pie.</p></aside>"""),
    ("24", "Separadores: hr y asterismo", """
<p>Antes del separador.</p><hr class="short"/><p class="asterism"></p><p>Después.</p>"""),
    ("25", "Contenido generado: ::before, ::after, attr()", """
<p><span class="q">comillas generadas</span> y <span class="tag" data-n="7">etiqueta</span>.</p>"""),
    ("26", "Contadores CSS", """
<ol class="counted"><li>El hidalgo</li><li>La primera salida</li><li>El escrutinio</li></ol>"""),
    ("27", "Poesía con sangría francesa", """
<p class="verse">Puedo escribir los versos más tristes esta noche, escribir por ejemplo:</p>
<p class="verse i1">la noche está estrellada, y tiritan, azules, los astros, a lo lejos.</p>
<p class="verse i2">El viento de la noche gira en el cielo y canta.</p>"""),
    ("28", "Caja con borde redondeado y fondo", f"""<div class="box"><p>{LOREM_EN}</p></div>"""),
    ("29", "Texto preformateado", """
<pre>fn main() {
    println!("¡Hola, mundo!");
}</pre>"""),
    ("30", "Fuente incrustada (@font-face)", f"""<p class="embedded">Caladea incrustada: {LOREM_ES}</p>"""),
    ("31", "Fuente incrustada y ofuscada (IDPF)", f"""<p class="obfuscated">Carlito ofuscada: {LOREM_EN}</p>"""),
    ("32", "Media queries (screen sí, print y amzn-kf8 no)", """<p class="media-test">Este texto debería ser verde.</p>"""),
    ("33", "Flexbox", """
<div class="flex"><div>Uno</div><div>Dos con más texto que ocupa más</div><div>Tres</div></div>"""),
    ("34", "position: relative", """<p>Texto con <span class="raised">elevado</span> en la línea.</p>"""),
    ("35", "Imagen en línea con vertical-align: middle", """
<p>Un icono <img class="icon" src="images/icon.png" alt="i"/> en medio de la línea.</p>"""),
    ("36", "Bloque centrado con max-width", """<div class="centered-block">Bloque centrado de 12em.</div>"""),
    ("37", "calc()", """<p class="calc">Margen calculado con calc(10% + 1em).</p>"""),
    ("38", "Enlaces", """<p><a href="#t01">Enlace interno</a> y <a class="plain" href="#t02">enlace sin subrayado</a>.</p>"""),
    ("39", "Sombras de texto y de caja", """
<p><span class="shadow">Texto con sombra</span></p><div class="boxshadow">Caja con sombra</div>"""),
    ("41", "display: table para centrar (sin filas ni celdas)", """
<div class="table-center">Centrado con display: table.</div>"""),
    ("42", "Estilos de borde: double, dotted, dashed, groove", """
<div class="borders"><div class="b-double">double</div><div class="b-dotted">dotted</div>
<div class="b-dashed">dashed</div><div class="b-groove">groove</div></div>"""),
    ("43", "Imagen SVG externa", """<p style="text-align:center"><img src="images/figure.svg" alt="svg" style="width:60%"/></p>"""),
    ("44", "Flotantes y clear", f"""
<div class="fl-a"></div><div class="fl-b"></div><p>{LOREM_EN}</p><p class="clear">Después de clear: both.</p>"""),
    ("45", "display: table-cell suelto (centrado vertical)", """<div class="cell">Centrado vertical en una celda suelta.</div>"""),
    ("46", "::first-line", f"""<p class="firstline">{LOREM_ES}</p>"""),
    ("47", "Imagen con atributos width y height", """<p><img src="images/box.png" width="120" height="80" alt="atributos"/> 120×80 por atributos.</p>"""),
    ("48", "Saltos de línea con br (poesía)", """
<p class="poem">Caminante, son tus huellas<br/>el camino y nada más;<br/>Caminante, no hay camino,<br/>se hace camino al andar.</p>"""),
    ("49", "HTML antiguo: align, center, font", """
<p align="center">Párrafo con align="center".</p><div align="right">Div con align="right".</div>
<center>Elemento center</center><p><font size="+1" color="#a33">font size=+1 color</font> y <font face="monospace">font face</font>.</p>"""),
    ("40", "white-space: nowrap y word-break", """
<p class="nowrap">Una línea que no se corta nunca aunque sea más ancha que la columna del texto.</p>
<p class="breakall">Supercalifragilisticoespialidosoextraordinariamentelargo sin espacios.</p>"""),
]


SECTIONS.sort(key=lambda section: section[0])


def xhtml() -> str:
    body = "\n".join(
        f'<section class="t" id="t{n}"><h2>{n}. {title}</h2>{content}</section>' for n, title, content in SECTIONS
    )
    return f"""<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" lang="es" xml:lang="es">
<head><meta charset="utf-8"/><title>Tortura CSS</title><link rel="stylesheet" href="style.css"/></head>
<body>
{body}
</body>
</html>
"""


def png(width: int, height: int, color: str, label: str) -> bytes:
    image = Image.new("RGB", (width, height), color)
    draw = ImageDraw.Draw(image)
    draw.rectangle([0, 0, width - 1, height - 1], outline="#222", width=3)
    draw.line([0, 0, width - 1, height - 1], fill="#222", width=2)
    draw.line([0, height - 1, width - 1, 0], fill="#222", width=2)
    draw.text((8, 8), label, fill="#000")
    out = io.BytesIO()
    image.save(out, "PNG")
    return out.getvalue()


SVG = """<?xml version="1.0" encoding="utf-8"?>
<svg xmlns="http://www.w3.org/2000/svg" width="300" height="150" viewBox="0 0 300 150">
<rect x="4" y="4" width="292" height="142" rx="16" fill="#eef" stroke="#336" stroke-width="4"/>
<path d="M30 120 L90 40 L150 100 L200 60 L270 120 Z" fill="#7a7" stroke="#252" stroke-width="3"/>
<circle cx="230" cy="40" r="18" fill="#fc3"/>
<text x="20" y="30" font-family="sans-serif" font-size="18" fill="#336">SVG externo</text>
</svg>"""


def obfuscate(data: bytes) -> bytes:
    """IDPF font obfuscation: XOR the first 1040 bytes with SHA-1 of the identifier."""
    key = hashlib.sha1("".join(UID.split()).encode()).digest()
    head = bytes(b ^ key[i % len(key)] for i, b in enumerate(data[:1040]))
    return head + data[1040:]


OPF = f"""<?xml version="1.0" encoding="utf-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
<metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
<dc:identifier id="uid">{UID}</dc:identifier><dc:title>Tortura CSS</dc:title><dc:language>es</dc:language>
<meta property="dcterms:modified">2026-12-12T00:00:00Z</meta></metadata>
<manifest>
<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
<item id="c1" href="torture.xhtml" media-type="application/xhtml+xml" properties="svg"/>
<item id="css" href="style.css" media-type="text/css"/>
<item id="f1" href="fonts/plain.ttf" media-type="font/ttf"/>
<item id="f2" href="fonts/obfuscated.ttf" media-type="font/ttf"/>
<item id="i1" href="images/box.png" media-type="image/png"/>
<item id="i2" href="images/wide.png" media-type="image/png"/>
<item id="i3" href="images/icon.png" media-type="image/png"/>
<item id="i4" href="images/figure.svg" media-type="image/svg+xml"/>
</manifest>
<spine><itemref idref="c1"/></spine>
</package>"""

NAV = """<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Índice</title></head>
<body><nav epub:type="toc"><ol><li><a href="torture.xhtml">Tortura CSS</a></li></ol></nav></body></html>"""

CONTAINER = """<?xml version="1.0"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
<rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"""

ENCRYPTION = """<?xml version="1.0" encoding="utf-8"?>
<encryption xmlns="urn:oasis:names:tc:opendocument:xmlns:container" xmlns:enc="http://www.w3.org/2001/04/xmlenc#">
<enc:EncryptedData><enc:EncryptionMethod Algorithm="http://www.idpf.org/2008/embedding"/>
<enc:CipherData><enc:CipherReference URI="OEBPS/fonts/obfuscated.ttf"/></enc:CipherData></enc:EncryptedData>
</encryption>"""


def main() -> None:
    out = sys.argv[1] if len(sys.argv) > 1 else "out/torture"
    plain = open(PLAIN_FONT, "rb").read()
    font2 = open(OBFUSCATED_FONT, "rb").read()
    files = {
        "OEBPS/content.opf": OPF.encode(),
        "OEBPS/nav.xhtml": NAV.encode(),
        "OEBPS/torture.xhtml": xhtml().encode(),
        "OEBPS/style.css": CSS.encode(),
        "OEBPS/fonts/plain.ttf": plain,
        "OEBPS/images/box.png": png(240, 160, "#9cd", "IMG 240x160"),
        "OEBPS/images/wide.png": png(1200, 300, "#dc9", "IMG 1200x300"),
        "OEBPS/images/icon.png": png(32, 32, "#c55", ""),
        "OEBPS/images/figure.svg": SVG.encode(),
    }
    os.makedirs(out, exist_ok=True)
    with zipfile.ZipFile(os.path.join(out, "torture.epub"), "w", zipfile.ZIP_DEFLATED) as z:
        z.writestr(zipfile.ZipInfo("mimetype"), "application/epub+zip", compress_type=zipfile.ZIP_STORED)
        z.writestr("META-INF/container.xml", CONTAINER)
        z.writestr("META-INF/encryption.xml", ENCRYPTION)
        for name, data in files.items():
            z.writestr(name, data)
        z.writestr("OEBPS/fonts/obfuscated.ttf", obfuscate(font2))
    unpacked = os.path.join(out, "unpacked")
    shutil.rmtree(unpacked, ignore_errors=True)
    for name, data in list(files.items()) + [("OEBPS/fonts/obfuscated.ttf", font2)]:
        path = os.path.join(unpacked, name)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "wb") as f:
            f.write(data)
    print(f"{len(SECTIONS)} sections → {out}/torture.epub and {unpacked}/")


if __name__ == "__main__":
    main()
