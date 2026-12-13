<p align="center">
  <img src="assets/brand/banner.png" alt="Colophon: tu biblioteca y lector de libros. Abierto, local y hecho con cuidado." width="100%">
</p>

<p align="center">
  <b>Español</b> · <a href="README.en.md">English</a>
</p>

<p align="center">
  <img alt="Licencia GPL-3.0" src="https://img.shields.io/badge/licencia-GPL--3.0-e3a857?style=flat-square&labelColor=1f1d1a">
  <img alt="Android, Windows y Linux" src="https://img.shields.io/badge/Android%20·%20Windows%20·%20Linux-292622?style=flat-square">
  <img alt="Hecho en Rust" src="https://img.shields.io/badge/Rust-292622?style=flat-square&logo=rust&logoColor=efe9de">
  <img alt="Estado: prueba técnica" src="https://img.shields.io/badge/estado-Fase%200-aaa398?style=flat-square&labelColor=1f1d1a">
</p>

**Colophon** es una biblioteca y un lector de libros digitales para Android, Windows y Linux. Está pensado para que leer en pantalla se sienta tranquilo y cuidado: tipografía buena, animaciones suaves, colores que siguen al sistema y tus datos siempre en tu dispositivo.

Lee EPUB sin DRM. No trae libros, no necesita cuentas y no manda nada a ningún lado.

> [!NOTE]
> Colophon está en su **Fase 0**: una prueba técnica para elegir bien las bases antes de construir la app de verdad. Lo que podés descargar hoy es una app de prueba, con una biblioteca de libros inventados para medir el rendimiento y algunos libros de dominio público.

<p align="center">
  <img src="docs/images/home.png" alt="La pantalla de inicio de Colophon en escritorio: el libro que estás leyendo, los demás libros empezados y tu semana de lectura." width="100%">
</p>

<table>
  <tr>
    <td width="68%"><img src="docs/images/library.png" alt="La biblioteca con el panel de detalle de un libro abierto al costado."></td>
    <td width="32%"><img src="docs/images/phone-home.png" alt="La pantalla de inicio en un teléfono."></td>
  </tr>
  <tr>
    <td align="center"><sub>La biblioteca, con el detalle del libro al costado</sub></td>
    <td align="center"><sub>El inicio en un teléfono</sub></td>
  </tr>
</table>

## Qué hace

### Hoy, en la app de prueba

- **Inicio**: el libro que estás leyendo, con un botón para seguir justo donde lo dejaste; los otros libros empezados; y tu semana de lectura, con la racha de días.
- **Biblioteca**: cuadrícula de portadas que se adapta al tamaño de la ventana, con el avance de cada libro marcado con una cinta.
- **Lector**: páginas maquetadas por un motor propio, con separación en sílabas en español e inglés y vuelta de página con animación (deslizar o doblar la hoja).
- **Estante 3D**: tus libros como objetos en un estante, con una versión plana para equipos más modestos.
- **Color**: toma el color de acento de tu sistema (Material You en Android, el acento de Windows o el de tu escritorio Linux) y, si no hay, usa el ámbar de Colophon. Cada libro tiñe su ficha con los colores de su portada.
- **Español e inglés**, tema claro y oscuro, y respeto por la opción de reducir movimiento.
- **Instalador para Windows** clásico (elegís carpeta, accesos directos, para vos o para todos) que se actualiza desde la misma app.

### Lo que viene

| Fase | Qué trae |
| --- | --- |
| **1. Primera versión** | Importar tus EPUB, biblioteca local, lector con ajustes de texto y temas, progreso guardado, marcadores y subrayados. |
| **2. Leer mejor** | Estadísticas y sesiones de lectura, notas exportables a Markdown, búsqueda, colecciones y libros 3D pulidos. |
| **3. IA opcional** | Explicar, traducir, resumir sin spoilers y conversar sobre el libro, con tu propia clave de API. También lectura en voz alta. |
| **4. Más lejos** | Sincronización entre tus dispositivos, catálogos OPDS, widgets y PDF. |

## Privacidad

- **Sin telemetría.** Colophon no mide qué hacés ni manda estadísticas.
- **Sin cuentas.** No hace falta registrarse para nada.
- **Tus datos son locales.** La biblioteca, el progreso y las notas quedan en tu dispositivo.
- **La IA es opcional y la llamás vos.** Usa tu propia clave, que se guarda en el almacén seguro del sistema, y solo se envía texto cuando lo pedís.
- **Solo libros sin DRM.** Colophon no saltea protecciones ni enlaza sitios de descargas piratas. Para conseguir libros libres y legales recomendamos [Standard Ebooks](https://standardebooks.org) y [Project Gutenberg](https://www.gutenberg.org).

## Descargar

Las versiones de prueba para Windows están en [Releases](https://github.com/realiztar/colophon/releases). Bajá `Colophon-Setup.exe` y seguí el asistente.

Windows puede avisar que el programa es de un editor desconocido, porque todavía no está firmado. En ese aviso tocá **Más información** y después **Ejecutar de todas formas**.

Las versiones para Linux y Android se generan en cada cambio, pero por ahora solo para pruebas.

## Compilar desde el código

Necesitás [Rust](https://rustup.rs). La versión exacta la elige `rust-toolchain.toml` sola.

```bash
git clone https://github.com/realiztar/colophon.git
```

```bash
cd colophon
```

```bash
cargo run --release -p colophon-spike-slint
```

En Linux también hacen falta las bibliotecas de fuentes. En Debian o Ubuntu:

```bash
sudo apt-get install libfontconfig-dev libfreetype-dev
```

Para tener libros de dominio público con los que probar, `tools/corpus/fetch.sh` los baja de Standard Ebooks y Project Gutenberg a la carpeta `corpus/`. Para Android, mirá `tools/android/build-apk.sh`.

## Cómo está hecho

Colophon está escrito en **Rust**, sin un navegador escondido adentro.

- **[Slint](https://slint.dev)** dibuja la interfaz, en escritorio y en Android, con aceleración por GPU.
- **[Blitz](https://github.com/DioxusLabs/blitz)** maqueta el contenido de los libros: entiende el HTML y el CSS de los EPUB usando piezas del motor de Firefox (Stylo), Taffy y Parley.
- **[wgpu](https://wgpu.rs)** dibuja los libros en 3D y la animación de doblar la página.
- Las posiciones de lectura se guardan con **EPUB CFI**, el estándar que no se rompe si cambiás el tamaño de letra.

Las decisiones de diseño, con su porqué, están en [`docs/diseno.md`](docs/diseno.md).

### Organización del código

- `crates/colophon-epub`: lee EPUB (metadatos, índice, recursos, idioma) y maneja posiciones EPUB CFI.
- `crates/colophon-layout`: maqueta capítulos con Blitz, pagina, separa en sílabas y dibuja páginas.
- `crates/colophon-theme`: esquemas de color Material 3, temas de lectura y colores desde la portada.
- `spikes/ui-slint`: la app de prueba con Slint, la que se publica.
- `spikes/ui-dioxus`: la misma app hecha con Dioxus Native, para comparar.
- `spikes/ui-common`: lo que comparten las dos (páginas, textos, datos de prueba).
- `spikes/books3d`: el estante 3D y la página que se dobla.
- `spikes/reader`: el lector de prueba del primer experimento ([cómo usarlo](spikes/reader/README.md)).
- `tools/`: corpus de prueba, pruebas de fidelidad, APK, paquetes de escritorio e instalador de Windows.
- `assets/`: el ícono, las tipografías y las imágenes de la marca.

## Estado del proyecto

La Fase 0 tiene cinco experimentos. Ya están el motor de libros (A), la elección de interfaz (B, ganó Slint), el color dinámico (C) y casi todo el 3D (D). Falta el puente con Android (E).

- [Brief del proyecto](docs/brief.md)
- [Plan de la Fase 0](docs/fase-0/plan.md)
- [Checkpoint 1: el motor de libros](docs/fase-0/checkpoint-1.md)
- [Prueba A5: fidelidad y estabilidad de posiciones](docs/fase-0/a5-fidelidad.md)
- [Checkpoint 2: la interfaz y el color dinámico](docs/fase-0/checkpoint-2.md)
- [Dirección de diseño](docs/diseno.md)

## Colaborar

¿Encontraste un error o tenés una idea? Abrí un [issue](https://github.com/realiztar/colophon/issues). Antes de mandar código, leé [CONTRIBUTING.md](CONTRIBUTING.md).

## Licencia

Colophon es software libre bajo la [GNU General Public License v3.0 o posterior](LICENSE). Podés usarlo, estudiarlo, modificarlo y compartirlo; si distribuís una versión modificada, tiene que seguir siendo libre bajo la misma licencia.

Las tipografías [Instrument Sans](https://github.com/Instrument/instrument-sans) e Instrument Serif son de Instrument y se distribuyen bajo la [SIL Open Font License 1.1](assets/fonts/OFL-InstrumentSans.txt).

<p align="center"><sub>Un colofón es la nota al final de un libro que cuenta cómo se hizo.</sub></p>
