# Prueba A5: fidelidad frente a Chromium y estabilidad de posiciones

Parte de la Fase 0. Mide dos cosas del motor de libros (Blitz + nuestro paginador):

- **Fidelidad:** si dibuja el CSS que usan los libros igual que un navegador.
- **Estabilidad:** si una posición guardada como EPUB CFI (página de lectura, resaltado, marcador) sigue mostrando el mismo texto cuando cambian la letra, el interlineado, los márgenes o el tamaño de pantalla.

## Resumen

| Medida | Resultado |
|---|---|
| Secciones de CSS iguales a Chromium | **41 de 49 (84 %)**; 3 con diferencias menores, 5 con fallas |
| Posiciones comprobadas (14 libros × 6 configuraciones) | **261.960 de 261.960 visibles en su página**; 0 ocultas, 0 fallidas |
| Ida y vuelta de CFI de inicio de página | 28.330, 0 fallidas |
| Páginas | 70.449, 0 vacías, 10 líneas cortadas por el borde (contenido más alto que la página) |

Con una fuente de lectura por defecto que tenga versalitas propias y dos arreglos acotados en Blitz (leyenda de tabla y contadores CSS), la fidelidad llegaría a 44 de 49 (90 %), la meta del plan.

## Método

### Fidelidad

- `tools/torture/make_torture.py` arma un EPUB de prueba con 49 secciones, una por función de CSS o HTML que aparece en libros reales. Incluye una fuente incrustada, otra ofuscada con el algoritmo de IDPF, imágenes PNG y SVG, y CSS antiguo.
- El ejemplo `fidelity` dibuja el documento entero con Blitz, a 364 px CSS de ancho y escala 2.
- `tools/fidelity/chromium.cjs` lo dibuja en Chromium (Playwright) con el mismo ancho. La hoja de estilos del lector va dentro de `@layer reader`, para que pierda frente al CSS del libro como una hoja de agente de usuario.
- `tools/fidelity/compare.py` recorta cada sección de los dos dibujos y las pone lado a lado (Blitz a la izquierda). También anota la diferencia de alto y de píxeles, que solo sirve para ordenar la revisión: la calificación es visual.
- El CSS de prueba nombra las fuentes (DejaVu Serif, Sans, Sans Mono), porque Chromium resuelve `serif` a Liberation Serif y fontconfig a DejaVu Serif.

Para reproducirla:

```bash
python3 tools/torture/make_torture.py out/torture
cargo run --release -p colophon-layout --example fidelity -- out/torture/torture.epub out/fidelity
node tools/fidelity/chromium.cjs out/torture/unpacked/OEBPS/torture.xhtml out/fidelity/reader.css out/fidelity/chromium.png out/fidelity/chromium.json
python3 tools/fidelity/compare.py out/fidelity
```

Los pares quedan en `out/fidelity/sections/`, las hojas de contacto en `out/fidelity/sheet-N.png` y las cifras en `out/fidelity/scores.txt`.

### Estabilidad

El ejemplo `stability` dibuja cada documento de cada libro con seis configuraciones:

- `phone`, `phone-small` y `phone-large`;
- `tablet` y `landscape`;
- `desktop-night`.

Las configuraciones varían el tamaño de letra, el interlineado, el tamaño de página, los márgenes, la justificación y la partición silábica. El ejemplo comprueba tres cosas:

- **Posiciones de lectura:** el inicio de hasta 25 páginas por documento y configuración se guarda como CFI. Ese CFI tiene que llevar de vuelta a su página, y su texto tiene que verse en la página que da `page_of` con cualquier otra configuración.
- **Posiciones al azar** (como resaltados y marcadores): 40 caracteres por documento, que tienen que verse en su página con todas las configuraciones.
- **Calidad de la paginación:** páginas vacías y líneas cortadas por el borde de una página.

Las variables `SHOW_HIDDEN` y `SHOW_CUT` listan los casos que hay detrás de cada cifra.

Para reproducirla:

```bash
cargo run --release -p colophon-layout --example stability -- corpus/gutenberg/*.epub corpus/standardebooks/*.epub
```

El corpus tiene 14 libros de dominio público:

- 6 en español de Project Gutenberg: Quiroga, Galdós, *Don Quijote*, *Niebla*, Darío y una antología.
- 3 en inglés de Project Gutenberg: *Alice*, *Pride and Prejudice* ilustrado y el *Don Juan Tenorio* bilingüe.
- 5 de Standard Ebooks: Sherlock Holmes, *Moby Dick*, *Pride and Prejudice*, Keats y *Alice* con las ilustraciones de Tenniel.

La corrida completa tarda 89 s en el contenedor de desarrollo.

## Resultados por sección

Iguales a Chromium: 01–04, 06–09, 11–20, 22–25, 27–33, 35–37, 39–45, 47 y 48. Algunas tienen notas:

| Sección | Nota |
|---|---|
| 04. Subrayado y tachado | El subrayado ondulado queda un poco más alto y no salta los descendentes. |
| 09. Interlineado | Igual porque la hoja del lector fija el interlineado. |
| 19. Listas ordenadas: romanos, letras, start | Igual gracias a un arreglo nuestro (ver abajo). Blitz solo, sin el arreglo, dibuja «□». |
| 24. Separadores: hr y asterismo | Igual a escala 2. En las escalas de teléfono necesitó un arreglo (ver abajo). |
| 41. `display: table` para centrar | Igual gracias a un arreglo nuestro. Blitz solo, sin el arreglo, pierde el texto. |

Con diferencias menores:

| Sección | Diferencia |
|---|---|
| 34. `position: relative` | Se ignora en elementos en línea. |
| 38. Enlaces | Falta el borde de un `<a>` (Blitz no dibuja bordes en línea). |
| 49. HTML antiguo | `align` y `<center>` funcionan. Se ignoran el color y el tamaño de `<font>`. |

Con fallas:

| Sección | Falla | Arreglo posible |
|---|---|---|
| 05. Versalitas | Solo funcionan si la fuente trae `smcp`. DejaVu no lo trae (FreeSerif e Inter sí). `all-small-caps` no funcionó ni con FreeSerif. | Usar por defecto una fuente de lectura con versalitas: Literata, Source Serif 4 o Charis SIL, todas con licencia OFL. Pedir a Blitz que las sintetice. |
| 10. `::first-letter` | No está implementado. Degrada bien: la letra queda normal. | En Blitz. |
| 21. Tabla | Falta la leyenda (`<caption>`). El borde de fila cruza la celda con `rowspan`. | En Blitz (acotado). |
| 26. Contadores CSS | El texto generado queda vacío. | En Blitz (acotado), o calcularlos nosotros como los marcadores de lista. |
| 46. `::first-line` | No está implementado. Degrada bien. | En Blitz. |

## Arreglos hechos en Colophon

Están en `crates/colophon-layout/src/compat.rs`. Cambian estilos en línea o la geometría ya calculada, nunca la estructura del DOM, así que los CFI siguen siendo los del marcado del libro.

1. **`display: table` sin filas ni celdas.** Standard Ebooks lo usa para centrar los epígrafes de los encabezados de sección. Blitz descarta los hijos que no son partes de tabla, y el texto desaparecía: en *Moby Dick*, 18 posiciones ocultas. Pasa a `flow-root` con `width: fit-content`, que da la misma caja.
2. **Marcadores de lista que Blitz no dibuja:** romanos, griegos, latinos y `decimal-leading-zero`. Calculamos el número (respetando `start`, `reversed` y `value`) y lo ponemos como marcador de texto.
3. **Bordes finos que borraba el redondeo.** Stylo ajusta el grosor de los bordes a píxeles de dispositivo, y después Taffy redondea a píxeles CSS. En las escalas fraccionarias de casi todos los teléfonos (2,625, 2,75, 3,5), un borde de 1 px mide menos de un píxel CSS y queda en 0 o en 1 según dónde caiga. Así desaparecía uno de cada cuatro separadores de escena. Ahora un borde redondeado a 0 queda en 1 px CSS, como los que redondearon hacia arriba.

En la paginación (`chapter.rs` y `paginate.rs`):

4. Una página que corta una caja muestra su borde y su relleno: el de arriba en la primera página y el de abajo en la última.
5. Un `hr` es una caja indivisible: un separador de escena se ve en una de las dos páginas, nunca en el hueco entre ellas.
6. Las imágenes miden como máximo el 95 % del alto de página. Así cabe una línea de leyenda o el texto que comparte su línea, como en Readium CSS.
7. Una posición dentro de texto generado (`::before`, `::after`) se asigna al elemento que lo genera.
8. Una posición en el hueco que deja un salto natural (un elemento vacío entre márgenes descartados) va a la página siguiente.

## Lo que falta en Blitz (para reportar)

1. Tablas: `<caption>` y los objetos de tabla anónimos. El contenido de un `display: table` sin filas desaparece, y una celda sin fila queda fuera de la cuadrícula.
2. Bordes colapsados con `rowspan`: el borde de la fila cruza la celda que la abarca.
3. `list-style-type`: solo hay decimal, alfabético latino, `cjk-decimal` y viñetas.
4. `::first-letter` y `::first-line`.
5. Contadores CSS (`counter-reset`, `counter-increment`, `counter()`).
6. Versalitas sintéticas cuando la fuente no trae `smcp` o `c2sc`, y `all-small-caps`.
7. `position: relative` y bordes en elementos en línea.
8. Atributos de presentación de `<font>`: `color` y `size`.
9. El diseño incremental no reconstruye las cajas de los hijos cuando cambia el `display` del padre. Hoy lo resolvemos con un diseño completo cuando aplicamos un arreglo.
10. Redondeo a píxeles CSS en vez de píxeles de dispositivo. Además, el pintor omite una caja con `overflow: hidden` (como `hr` en la hoja por defecto) si su área de desborde redondeada es 0.

## Limitaciones conocidas

- **Tablas bilingües a dos columnas** (*Don Juan Tenorio*, pg5201). Una tabla más alta que la página se corta por el borde, y como las líneas de una columna no coinciden con las de la otra, el corte parte 8 líneas. Idea: fragmentar cada celda con su propio recorte.
- **Imagen al 95 % de la página que se superpone con la línea siguiente.** Pasa 2 veces en *Pride and Prejudice* ilustrado, solo en apaisado. El bloque supera la página y se corta.
- **Versalitas:** dependen de la fuente (ver la sección 05).
