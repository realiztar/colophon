# Lector de prueba (Fase 0, experimento A)

Una app mínima para medir el motor EPUB (Blitz + `colophon-layout`) en cada
dispositivo y revisar a ojo cómo dibuja. Usa el mismo código en escritorio
(una ventana de winit) y en Android (NativeActivity, sin Java). Sus pantallas
también son páginas HTML que maqueta y dibuja Blitz: no depende de ningún
framework de interfaz. El framework se elige en el experimento B.

## Qué hace

1. Al abrirse, mide en segundo plano con los libros incluidos:
   - la primera página en frío;
   - cada libro entero (maquetar y paginar todos los documentos);
   - la memoria;
   - el dibujo de 21 páginas con Vello y con Skia, los dos en la CPU.
2. Muestra los resultados. Lo que tiene un objetivo en el plan aparece en
   verde si lo cumple y en rojo si no.
3. Vello en la GPU se mide aparte, con un botón: si el controlador gráfico
   falla, se cierra toda la app y ningún manejador de pánico lo puede
   evitar.
4. Después es un lector mínimo:
   - Tocar a la derecha o deslizar avanza, tocar a la izquierda vuelve, y
     tocar en el centro abre el menú.
   - El menú ofrece tamaño de letra, tema (papel, sepia, noche), guiones,
     justificado y cambio de libro. También muestra el CFI de la página.
   - Al cambiar la letra, la página sigue empezando por el mismo texto.

Teclado (escritorio):

| Tecla | Acción |
| --- | --- |
| Flechas, Re Pág, Av Pág, espacio | Pasar páginas |
| Escape | Volver |
| Enter o M | Menú |
| `+` / `-` | Tamaño de letra |
| T | Tema |
| H | Guiones |
| J | Justificado |
| B | Otro libro |
| L | Leer |
| G | Medir Vello en la GPU |
| R | Repetir la medición |

También se puede arrastrar un EPUB a la ventana. En Android, Atrás en la
primera pantalla cierra la app.

## Libros

`books.txt` lista los libros incluidos, todos de dominio público (Standard
Ebooks y Project Gutenberg). `tools/corpus/fetch.sh` los descarga en
`corpus/`. Nada de eso entra al repositorio.

## Escritorio

En Linux, Skia necesita los paquetes de desarrollo de fontconfig y FreeType
para compilar. En Debian y Ubuntu:

```bash
sudo apt-get install libfontconfig-dev libfreetype-dev
```

```bash
tools/corpus/fetch.sh
```

```bash
cargo run --release -p colophon-spike-reader
```

Sin ventana, el programa mide y recorre las pantallas con un guion. Guarda
una captura PNG de cada pantalla:

```bash
cargo run --release -p colophon-spike-reader -- --headless out/headless --size 1080x2400@2.625
```

`tools/desktop/package.sh DIR` arma una carpeta con el programa y sus libros
para llevar a otra computadora. Usa el perfil `dist`:
- **Compilar:** `cargo build --profile dist -p colophon-spike-reader`.
- **Diferencia con release:** usa LTO completo, así que el binario sale un
  18 % más chico, pero compilar tarda varios minutos más.

## Android

```bash
tools/android/build-apk.sh
```

El script arma `out/android/colophon-spike-reader.apk` sin Gradle, porque la
app no tiene código Java:
- `cargo-ndk` compila la biblioteca;
- `aapt2` empaqueta el manifiesto, el ícono y los libros;
- `zipalign` alinea la biblioteca a 16 KB, lo que exigen los teléfonos con
  páginas de memoria de 16 KB;
- `apksigner` firma con una clave de desarrollo, que se crea la primera vez.

Necesita el SDK y el NDK de Android, un JDK, `cargo-ndk` y el target
`aarch64-linux-android`. Los comentarios del script explican cómo los
encuentra.

Por defecto compila con el perfil `dist`. Para iterar más rápido, usá
`COLOPHON_PROFILE=release`. Con `COLOPHON_STRIP=debug`, la biblioteca
conserva la tabla de símbolos: unos MB más, pero las pilas de una app trabada
muestran nombres de funciones.

`tools/android/smoke-test.sh` prueba un APK en un emulador o en un teléfono
conectado con `adb`:
- instala la app y espera la medición;
- lee unas páginas y gira la pantalla;
- pasa el sistema al tema oscuro y a otra barra de navegación: la app tiene
  que seguir en el mismo proceso, sin que Android la vuelva a crear;
- sale y vuelve a entrar;
- prueba la GPU;
- la arranca varias veces más, en frío;
- solo en la CI, reinicia el emulador con «No conservar actividades» y abre
  la app enseguida. Justo después de arrancar, Android aplica temas
  superpuestos, y eso una vez la trabó: la app tiene que seguir en el mismo
  proceso. Después la manda al fondo: el sistema destruye la actividad, y
  la app tiene que cerrar su proceso, no trabarse;
- guarda capturas, todo el registro de la app y lo que hizo el sistema con
  ella (`events.txt`);
- si falla, guarda también la pila de cada hilo de la app;
- al final, vuelve a dejar la configuración del dispositivo como estaba.

## CI

Qué hace `.github/workflows/ci.yml`:
- En cada push revisa el formato, corre clippy y los tests.
- Si la primera línea del mensaje del commit dice `[build]`:
  - arma el APK y las versiones de Windows y Linux de la app de prueba de
    Slint, y las deja como artefactos para descargar;
  - corre la prueba de Android en un emulador x86_64 (API 34, Pixel 6) y la
    de Windows en el escritorio de la máquina de GitHub.
- `[android]` hace solo la parte de Android; `[desktop]`, solo Windows y
  Linux; `[windows]`, solo Windows. GitHub cobra el doble los minutos de
  Windows.
- `[dioxus]` suma la app de prueba de Dioxus Native, y `[reader]`, este
  lector.

Las pruebas de Android y de Windows también escriben el registro de la app y
las capturas en el log del job, por si no se pueden bajar los artefactos.
`tools/android/screenshots-from-log.py LOG DIR` las vuelve a armar. El log se
baja con `gh api repos/OWNER/REPO/actions/jobs/ID/logs`.
