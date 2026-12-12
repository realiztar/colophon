# Colophon — Plan de la Fase 0 (prueba técnica)

> **Estado:** aprobado el 12/12/2026, en ejecución (ver [decisiones](#decisiones-tomadas)).
> **Rama:** `claude/peaceful-cerf-inytmm` · **Brief:** [`docs/brief.md`](../brief.md)

## Decisiones tomadas

Respuesta al plan (12/12/2026): **OK para todo**, más un cambio de criterio:

> "No me importa si no es solo Rust, mientras esté optimizado y el consumo no sea excesivo."

Qué cambia:
- El módulo de Android puede ser Java o Kotlin sin restricciones. Sigo con Java porque no suma otra toolchain.
- El plan B se amplía: si ninguna interfaz en Rust funciona bien en Android, se puede considerar una UI nativa de Android (Jetpack Compose) o Flutter, con el núcleo en Rust. Como último recurso, también un WebView solo para el contenido del libro. Siempre midiendo memoria, batería y fluidez antes de proponerlo.
- La preferencia sigue siendo Rust donde rinda igual o mejor: la Fase 0 no agrega candidatos nuevos.

Aprobado: los hosts `dl.google.com`, `standardebooks.org` y `www.gutenberg.org` (ya habilitados en el entorno "colophon"), los workflows de GitHub Actions, el módulo Java y las decisiones por defecto de la sección 10.

Pendiente: modelo del teléfono de prueba y licencia del proyecto (preguntas 1 y 5). No bloquean el arranque.

Respuesta al checkpoint 2 (12/12/2026):

> "Sosu Music tiene un estilo que me gusta, además está sumamente animado. Antes de seguir con las versiones de Android, quiero probar la versión de Windows."

Qué cambia:
- **Orden:** Android queda en pausa (el experimento E y las pruebas en el teléfono) hasta que pruebes la versión de Windows. Mientras tanto, el experimento D sigue en Windows y Linux.
- **Referencia de estilo para la Fase 1: Sosu Music** (Windows). Lo que tomaría de la captura:
  - fondo oscuro, tarjetas grandes y redondeadas, títulos enormes;
  - colores que salen de la portada, como la tarjeta «Continue listening» y la barra de abajo, que toman el color del disco: Colophon ya los calcula (experimento C);
  - un objeto «de verdad» en el centro, como el tocadiscos: el libro que estás leyendo, en 3D, abierto donde quedaste y con la última frase leída (experimento D);
  - un saludo con tus números, por ejemplo «12 minutos leídos hoy»;
  - tarjetas como «Sorpresa» (un libro al azar) y «Favoritos».
- Las animaciones no se ven en una captura: falta un video corto o que me cuentes cuáles te gustan.
- Las apps de prueba de la Fase 0 no tienen ese estilo: son para medir.

## 0. Resumen

- La Fase 0 responde con prototipos y mediciones, no con opiniones, tres preguntas:
  1. ¿Qué framework de UI en Rust funciona bien en Android, Windows y Linux?
  2. ¿Podemos maquetar y paginar EPUB de forma nativa con buena fidelidad, buena velocidad y posiciones estables (CFI)?
  3. ¿Llegan los libros 3D a 60 fps en un teléfono de gama media?
- **Hipótesis de trabajo**, a confirmar o descartar: **Slint** para la interfaz, con **Blitz** (el motor HTML/CSS de Dioxus) embebido para maquetar el libro y dibujar sus páginas como texturas. La alternativa principal es **Dioxus Native** para todo: la UI y el libro usarían el mismo motor, lo que es más elegante, pero está en beta.
- El riesgo más grande es el motor EPUB, y no depende del framework: **empiezo por ahí**.
- Hay puntos del brief que conviene ajustar antes de arrancar (sección 2). El más importante: en Android hace falta un **módulo mínimo en Java** para algunas funciones.

## 1. Estado del ecosistema (verificado el 12/12/2026)

Consulté versiones, fechas, licencias y descargas en crates.io, leí los changelogs y revisé el código fuente de Blitz 0.3 y Parley 0.14 para no depender de lo que dicen los README.

### 1.1 Frameworks de UI

| | Dioxus Native (Blitz) | Slint | Makepad |
|---|---|---|---|
| Versión | dioxus 0.7.10 (0.8 en alpha); Blitz 0.2 estable, 0.3 en beta.7 | 1.19.1 (24/11/2026) | 1.0.0 en crates.io (05/2025); en la práctica se usa desde git |
| Madurez | Beta declarada: "usable para *early adopters*… todavía muchos bugs y funciones faltantes" | Estable (1.x desde 2023), releases frecuentes | Usado en producción (Robrix), equipo chico, poca documentación |
| Android | Corre (la demo de navegador de Blitz tiene build para Android), con poco recorrido en apps reales | Estable desde 1.5. La 1.19 sumó selección de texto e IME como los nativos, teclado físico, física de scroll de Android y "reducir movimiento" | Soportado con `cargo-makepad`; Robrix pide Android 13+ |
| Modelo | HTML/CSS + componentes en Rust (RSX); el CSS lo resuelve Stylo, el motor de Firefox | Lenguaje declarativo `.slint` compilado a Rust | DSL propio + shaders |
| Material 3 | Hay que construirlo (con CSS es cómodo) | Librería oficial *Material 3 Components* 1.1 | Hay que construirlo |
| Animaciones | Transiciones y `@keyframes` CSS, `transform` | Animaciones de propiedades, estados, curva `spring` | Muy fuertes (GPU) |
| GPU propia (3D, *page curl*) | Widgets personalizados con textura wgpu (ejemplo `wgpu_texture`) | Importa texturas wgpu (`unstable-wgpu-30`), también en Android | Shaders nativos |
| Contenido HTML/CSS (el libro) | **Sí: es un motor HTML/CSS** | No (solo `StyledText`, tipo markdown) | No |
| Render | Vello GPU, Vello CPU o Skia | Skia, FemtoVG (GL/wgpu), Vello (experimental), software | Propio |
| i18n | Fluent (`dioxus-i18n`) | `@tr()` integrado, con gettext (.po); Fluent sería duplicar | — |
| Licencia | MIT/Apache | GPLv3, o *Royalty-free 2.0* (gratis en apps de escritorio y móvil con atribución: widget `AboutSlint` en "Acerca de" o insignia en la web de descarga), o comercial | MIT/Apache |

Descartados por ahora:
- **iced, Xilem, Freya, Floem**: Android no es una plataforma oficial o madura.
- **egui**: corre en Android, pero su modelo *immediate mode* no se presta a una UI Material con animaciones finas.
- **Makepad** queda de reserva: lo pruebo solo si los dos candidatos principales fallan en Android.

### 1.2 Qué soporta Blitz 0.3 (beta.7), según su código

- ✅ Tablas, `transform`, transiciones y animaciones CSS (vía Stylo), selección de texto en contenido no editable, IME (vía winit), accesibilidad con AccessKit (también en Android) y parseo de XHTML (xml5ever), que es justo lo que usa EPUB.
- ⚠️ **Floats**, necesarios para capitulares e imágenes flotantes: están detrás de un *feature* opcional (`floats`) que no viene activado. Hay que probarlos.
- ❌ **Guionado**: ni Blitz ni Parley implementan `hyphens: auto`, ni dibujan el guion cuando la línea se corta en un guion blando.
- ❌ `::first-letter` y multicolumna (`column-count`). No bloquean: la paginación que propongo no usa columnas, y las capitulares se pueden aproximar.

### 1.3 EPUB, texto, idioma y datos

| Necesidad | Crate | Estado | Veredicto |
|---|---|---|---|
| Contenedor EPUB (OPF, spine, TOC, metadatos, recursos) | `rbook` 0.7.13 | Apache-2.0, activo desde 2022, ~100 k descargas. No hace CFI ni render | **Usar** |
| "Todo en uno" con CFI y búsqueda | `ebook-rs` 0.21.2 | MIT, creado en 08/2026: 21 versiones menores en 4 meses, ~2.700 descargas y un solo autor. Promete 30 formatos, KFX, descifrado LCP, servidor MCP, sync CRDT… | **No depender** (ver aviso 4) |
| Parser EPUB clásico | `epub` 2.1.6 | GPL-3.0 | Evitar (copyleft), salvo que Colophon sea GPL |
| CFI | — | No hay crate mantenido | **Implementación propia**, con los casos de prueba del estándar |
| Maquetación de texto | `parley` 0.14 | Linebender, activo | Base de Blitz y de Slint; sin guionado |
| Guionado | `hypher` 0.1.8 | MIT/Apache (de Typst), con patrones de español e inglés | **Usar** |
| Detección de idioma | `whatlang` 0.18 | MIT, liviano | **Usar** cuando falten los metadatos |
| Orden alfabético, segmentación, fechas y números | `icu` 2.4 (ICU4X) | Unicode-3.0 | **Usar**: colación española (ñ), frases para TTS, formatos por idioma |
| Color Material You | `material-colors` 0.5.0 | MIT/Apache, 10/2026; incluye las especificaciones de color 2021, 2025 y 2026, cuantización y *score* de imágenes | **Usar** |
| Base de datos | `rusqlite` 0.44 (SQLite incluido, con FTS5) | MIT, muy maduro | **Usar** |
| Claves en escritorio | `keyring` 4.2 | MIT/Apache | **Usar**; en Android, Keystore por JNI |
| Portal XDG (Linux) | `ashpd` 0.14 | MIT | **Usar** |
| GPU | `wgpu` 31 | MIT/Apache | **Usar** |

## 2. Avisos sobre el brief

1. **Android sin Java/Kotlin no es 100 % posible.** JNI permite llamar a Java desde Rust, pero no heredar clases de Java ni recibir algunos *callbacks* del sistema sin una clase compilada dentro del APK. Lo necesitan:
   - el selector de archivos (Storage Access Framework), porque el resultado llega a `onActivityResult` de la Activity;
   - "Compartir con Colophon" / "Abrir con…": el intent inicial se lee por JNI, pero si la app ya está abierta llega a `onNewIntent`;
   - los widgets de la pantalla de inicio, que son obligatoriamente un `AppWidgetProvider` con layouts XML (`RemoteViews`); Rust no los puede dibujar;
   - la voz con resaltado de la frase actual, porque `UtteranceProgressListener` es una clase abstracta;
   - algunas operaciones en el hilo de UI, como el brillo de la ventana, que necesitan un `Runnable`.

   Sin Java se puede: color dinámico, Keystore, mantener la pantalla encendida, giroscopio, y leer "reducir movimiento" y ahorro de batería.

   **Propuesta:** un módulo Java chico, de unas 200–400 líneas sin lógica, que solo pasa eventos a Rust, aislado en `android/`. Lo haría en Java y no en Kotlin para no sumar otra toolchain. Slint y Makepad ya incluyen piezas en Java por las mismas razones. Para compilarlo, el APK se arma con Gradle.

2. **No tengo un teléfono ni un emulador.** Trabajo en un contenedor Linux en la nube, sin GPU y sin virtualización, así que no puedo correr el emulador de Android. Yo compilo los APK y vos los probás. Para que te lleve poco tiempo, cada prototipo trae un modo *benchmark* que mide solo y muestra los resultados para copiarlos o sacarles captura. Con Windows pasa lo mismo: lo compilo, pero correrlo en serio requiere tu PC.

3. **El guionado nativo hay que implementarlo.** `hypher` calcula los cortes según el idioma del libro, se insertan guiones blandos y el motor tiene que dibujar el guion cuando corta ahí. Si se puede, lo contribuyo a Parley. La Fase 0 mide cuánto cuesta.

4. **`ebook-rs` existe, pero es demasiado nuevo para ser la base del lector.** Promete CFI y búsqueda, pero tiene 4 meses, cambios constantes de versión y un alcance enorme para un solo autor. Recomiendo `rbook` + CFI propio, y usar `ebook-rs` solo como referencia para tests, después de revisar su código. Además incluye descifrado de DRM LCP, que no queremos en Colophon.

5. **macOS e iOS no son gratis para distribuir.** El detalle está en el [apéndice A](#apéndice-a--costos-y-requisitos-por-plataforma). Recomiendo dejarlos fuera de alcance. La arquitectura queda portable: Slint y Blitz soportan las plataformas de Apple.

6. **Chat sobre el libro y privacidad.** Es de la Fase 3, pero afecta el modelo de datos desde la Fase 1. La búsqueda semántica necesita *embeddings*, y ahí hay tres problemas: los proveedores no los ofrecen de forma uniforme, generarlos en el teléfono es pesado, y mandar el libro a una API choca con "nada en segundo plano". **Propuesta:** por defecto, recuperación léxica local (BM25 sobre fragmentos del libro hasta la posición actual), que no cuesta nada, funciona offline y no tiene spoilers. Los *embeddings* quedarían como opción, con consentimiento explícito. Desde la Fase 1 guardaría un índice de fragmentos con su CFI.

7. **Mi interpretación de "comillas tipográficas y ¿ ¡"** (confirmame):
   - nunca modificar el texto del libro;
   - cortar las líneas correctamente según UAX #14: ¿ ¡ « “ quedan pegados a la palabra siguiente, y » ” a la anterior;
   - "comillas inteligentes" solo al importar TXT y en el texto de la IA, según el idioma y tu preferencia («» o “”);
   - textos de la interfaz en español con las normas de la RAE.

8. **Búsqueda tolerante y la ñ** (propuesta): coincidencia asimétrica. Si buscás sin tildes, encuentra con y sin tildes ("camion" → "camión"). Si escribís la tilde, busca exactamente eso. Con la ñ, igual: "nino" encuentra "niño", pero "año" no encuentra "ano". Las mayúsculas se ignoran siempre.

9. **Distribuir APKs se complica desde 2026–2027.** Google va a exigir verificación de desarrollador también para instalar APKs fuera de Play en dispositivos certificados: desde el 30/09/2026 en Brasil, Indonesia, Singapur y Tailandia, y en todo el mundo en 2027. Hay una cuenta gratuita de "distribución limitada" (hasta 20 dispositivos), y la instalación por ADB sigue funcionando. No bloquea el desarrollo, pero conviene elegir el canal (Play, F-Droid o APK directo) antes de la Fase 4.

## 3. Alcance de la Fase 0

**Entra:**
- Cinco experimentos (A–E) y un informe.
- El código que pase las pruebas y sirva para la app real: el núcleo EPUB (`colophon-epub`: contenedor, CFI y extracción de texto) y el generador de temas (`colophon-theme`).

**No entra:** la app en sí (biblioteca persistente, importación completa, ajustes guardados, etc.). Los prototipos viven en `spikes/` y se descartan.

## 4. Cómo voy a trabajar

- **Entorno:** contenedor Linux (4 CPU, sin GPU, con Vulkan por software y Xvfb para sacar capturas). El rendimiento real lo mido solo en tus dispositivos; los números de acá sirven para comparar, no como valor absoluto.
- **Builds:**
  - Linux: local.
  - Windows: compilación cruzada local (mingw) para iterar, y GitHub Actions para el ejecutable que pruebes.
  - Android: hace falta el SDK/NDK, que se descarga de `dl.google.com`, un host que la red de este entorno hoy bloquea. Recomiendo habilitarlo; la alternativa es compilar Android solo en GitHub Actions.
  - GitHub Actions: el repo es privado, así que los builds consumen minutos de tu cuota gratuita (en el plan Free son 2.000 min/mes; Windows cuenta doble). Lo mantengo liviano, con caché y builds solo cuando hagan falta.
- **Corpus de prueba**, solo con libros legales:
  - Standard Ebooks (inglés, con CSS muy cuidado) y Project Gutenberg (español e inglés). Hoy también están bloqueados: necesito habilitar `standardebooks.org` y `www.gutenberg.org`.
  - EPUBs sintéticos "de tortura" que genero yo: capitulares, imágenes flotantes, tablas, notas al pie, poesía con sangrías, versalitas, saltos de página, y fuentes incrustadas y ofuscadas (la ofuscación de fuentes es parte del estándar EPUB, no es DRM).
  - Opcional: algunos EPUB tuyos sin DRM que pruebes vos en tu equipo. Nunca entran al repo.
- **Referencia de fidelidad:** Chromium sin pantalla (Playwright) renderiza el mismo capítulo al mismo ancho. Comparo las capturas y recorro una lista de unos 30 rasgos de CSS típicos de EPUB.

## 5. Experimentos

### A. Motor EPUB nativo (prioridad 1, independiente del framework)

**Objetivo:** decidir entre la opción A del brief (Blitz como motor de maquetación) y la B (motor propio sobre Parley). La C (WebView) queda como último recurso, y te aviso antes de considerarla.

**Qué construyo:**
1. Lectura con `rbook`: metadatos, portada, spine, tabla de contenidos, recursos e idioma.
2. Maquetación de cada capítulo con `blitz-dom` sin ventana, al ancho de la página. Encima va una hoja de estilos del lector (fuente, tamaño, interlineado, márgenes, alineación y tema) que se impone a la del libro de forma controlada.
3. Paginador: recorre las líneas y bloques ya maquetados y corta las páginas sin partir líneas. Respeta `break-before`/`break-after`, escala las imágenes a la página y evita las líneas viudas y huérfanas más evidentes.
4. Dibujo de las páginas a imagen o textura con Vello CPU, Vello GPU y Skia, para comparar los tres en Android.
5. CFI propio: parsear, generar, comparar y resolver posiciones contra el DOM original del XHTML.
6. Guionado en español e inglés con `hypher` y guiones blandos.

**Qué mido:**
- Tiempo hasta la primera página al abrir en frío, tiempo de paginar un capítulo y el libro completo, y memoria.
- Fidelidad CSS: la lista de rasgos y la comparación con Chromium.
- Estabilidad de la posición, con una prueba automática: miles de posiciones al azar, cada una con varias configuraciones tipográficas. Se guarda la posición como CFI, se cambia la tipografía y se vuelve; el texto tiene que seguir en la página mostrada. Objetivo: 100 %.
- Calidad de la paginación: ninguna línea cortada y ninguna página vacía.

**Éxito de la opción A:**
- al menos el 90 % de la lista correcto o con un arreglo acotado;
- primera página en menos de 1 s en tu teléfono;
- CFI estable en el 100 % de las pruebas;
- ningún cierre inesperado con el corpus.

Si falla por cosas puntuales, se arreglan, idealmente con contribuciones a Blitz. Si falla por algo de fondo, paso a la opción B y reutilizo lo que sirva de Blitz, por ejemplo la cascada CSS de Stylo.

### B. Comparación de frameworks: Slint vs Dioxus Native

La misma mini-app en los dos:
- **Biblioteca:** cuadrícula con 500 portadas de prueba y scroll virtualizado. Diseño adaptativo según los anchos de Material 3: en compacto (< 600 dp), barra inferior; en mediano y expandido, *navigation rail* y panel lateral.
- **Detalle del libro**, con transición *hero* desde la portada.
- **Lector** con las páginas del experimento A, con pase de página tipo *slide* y "sin animación".
- **Ajustes:** campo de texto (tildes, ñ y ¿¡ con el teclado de Android), interruptores y sliders; cambio de idioma español/inglés sin reiniciar; modo claro, oscuro y automático.
- Respeto de "reducir movimiento".

**Qué mido:** arranque en frío; fps y percentil 95 del tiempo de cuadro en scroll y animaciones; memoria; tamaño del APK; tiempo de compilación; comportamiento del IME; lector de pantalla (TalkBack y Orca, nivel básico); y cuánto código hace falta en cada uno.

**Ponderación:**

| Criterio | Peso |
|---|---|
| Estabilidad en Android (entrada, IME, ciclo de vida, gestos) | 30 % |
| Rendimiento | 25 % |
| Integración con el lector (selección, subrayados, enlaces, notas emergentes) | 20 % |
| Capacidad visual (Material 3, animaciones, *hero*, GPU) | 15 % |
| Productividad y mantenimiento (documentación, madurez, licencia) | 10 % |

### C. Color dinámico y temas

- Esquemas Material 3, claro y oscuro, desde un color semilla con `material-colors`.
- Android 12+: paleta del sistema por JNI. En Android < 12, un color semilla.
- Windows: color de acento del sistema (WinRT), siguiendo los cambios en vivo.
- Linux: portal XDG (`accent-color` y `color-scheme`). Si no está disponible, el color semilla elegido.
- Tema desde la portada: cuantizar la imagen, elegir el color y armar el esquema. Objetivo: menos de 50 ms.
- Temas de lectura (blanco, sepia, gris, oscuro y negro AMOLED) con contraste verificado: al menos 4,5:1 (WCAG AA).

### D. Libros 3D y efectos GPU

- Renderer wgpu: una sola malla de libro (tapa, lomo, bloque de páginas y contratapa) reutilizada con *instancing*, portadas en un array de texturas, luz simple, sombra de contacto y antialiasing (MSAA).
- Solo se dibujan los libros visibles. Inclinación con el mouse, el toque o el giroscopio; el sensor solo está activo mientras la biblioteca está en pantalla.
- Prototipo de apertura de la tapa (bisagra en el lomo).
- Integración en Slint (texturas wgpu) y en Dioxus Native (widget personalizado).
- Vista 2D con sombras: se activa sola si el tiempo de cuadro sube, se puede elegir en ajustes, y es obligatoria con "reducir movimiento" o ahorro de batería.
- Extra: un shader de *page curl* para el lector, que usa la misma integración con la GPU.

**Qué mido:** fps y percentil 95 con 12, 30 y 100 libros visibles, y memoria de GPU. **Éxito:** 60 fps en tu teléfono con una cuadrícula típica, y una degradación automática que funcione.

### E. Puente con Android

- Módulo Java mínimo + JNI para:
  - selector de archivos, con la importación hecha en Rust;
  - recibir "Compartir" y "Abrir con…";
  - mantener la pantalla encendida y ajustar el brillo;
  - Keystore (cifrar y descifrar una clave de prueba);
  - color dinámico;
  - leer "reducir movimiento" y ahorro de batería.
- Pipeline: `cargo-ndk` + Gradle → APK firmado con una clave de desarrollo, también en CI.
- Versión mínima propuesta: Android 9 (API 28). Se puede bajar si te importa algún dispositivo viejo.

## 6. Reglas de decisión

- Si el experimento A sale bien, Blitz es el motor del libro, con cualquiera de los dos frameworks.
- Si Dioxus Native pasa el experimento B en Android, usar un solo motor para todo es lo más simple. Si no, Slint + Blitz embebido.
- Si ninguno es viable en Android, te traigo la evidencia y las alternativas más cercanas con sus costos y beneficios (por ejemplo, Makepad, o una interfaz nativa de Android con todo el núcleo en Rust). No sigo adelante en silencio.

## 7. Arquitectura propuesta (preliminar)

```
colophon/
├── crates/
│   ├── colophon-core      dominio: entidades, casos de uso y "puertos" (traits); sin E/S
│   ├── colophon-epub      EPUB: contenedor (rbook), CFI, texto, búsqueda, idioma
│   ├── colophon-layout    motor de lectura: maquetación, paginación, guionado
│   ├── colophon-db        SQLite: migraciones y repositorios
│   ├── colophon-theme     Material 3: esquemas, tokens, temas de lectura
│   ├── colophon-platform  servicios del sistema (trait) + Android/Windows/Linux
│   ├── colophon-gfx       wgpu: libros 3D, page curl
│   └── colophon-ai        (Fase 3) trait de proveedor con streaming
├── app/                   interfaz (framework elegido)
├── android/               proyecto Gradle mínimo + módulo Java
├── spikes/                prototipos de la Fase 0 (descartables)
└── docs/
```

**Por qué así:**
- El riesgo mayor, el framework de UI, queda encerrado en `app/`. Si hubiera que cambiarlo, el dominio, los datos y el motor EPUB no se tocan.
- El motor de lectura no conoce la UI: entrega páginas (imágenes o texturas) y responde consultas, como qué texto hay en un punto de la pantalla o dónde cae un CFI. Así sirve para cualquier framework y se puede probar sin pantalla.
- Todo lo específico de cada sistema pasa por un trait (`PlatformServices`), con una implementación por plataforma y otra falsa para los tests.

## 8. Entregables y puntos de control

1. **Checkpoint 1:** veredicto sobre el motor EPUB (A), con una demo de escritorio y un APK.
2. **Checkpoint 2:** veredicto sobre el framework (B y C), con APKs de los dos candidatos y el ejecutable de Windows.
3. **Checkpoint 3:** libros 3D (D) y puente con Android (E), más el informe final en `docs/fase-0/informe.md`: métricas, capturas, recomendación, riesgos y plan de la Fase 1.

En cada checkpoint te muestro los resultados. Sigo con el experimento siguiente salvo que me digas lo contrario, y no empiezo la Fase 1 sin tu OK.

## 9. Riesgos principales

| Riesgo | Mitigación |
|---|---|
| Blitz está en beta: bugs y cambios de API | Versiones fijadas, una capa propia encima, contribuciones a Blitz y un plan B (motor propio) |
| Drivers de GPU en Android: Vello usa *compute shaders* | Comparar Vello GPU, Vello CPU y Skia en tu teléfono |
| La integración de Slint con wgpu está marcada como *unstable* | Versiones fijadas y todo aislado en `colophon-gfx` |
| No puedo probar en dispositivos | Modo *benchmark* integrado y builds listos para instalar |
| Parley no tiene guionado | Medir el costo en el experimento A; contribuirlo o mantener un parche |

## 10. Decisiones por defecto (si no me decís otra cosa)

- Android 9 o superior (API 28).
- Módulo Java mínimo en Android (aviso 1).
- macOS e iOS fuera de alcance (aviso 5 y apéndice A).
- Código y comentarios en inglés, que es lo habitual en Rust y facilita contribuir a otros proyectos; documentación e informes en español.
- Comillas y búsqueda como en los avisos 7 y 8.

## 11. Preguntas abiertas

1. **Dispositivos de prueba:** ¿qué teléfono Android vas a usar (modelo y versión de Android)? ¿Tenés tablet? ¿Qué Windows (10 u 11) y qué Linux (distribución, GNOME o KDE, Wayland o X11)?
2. **Red del entorno:** ¿habilito `dl.google.com` (SDK/NDK de Android), `standardebooks.org` y `www.gutenberg.org` (libros de dominio público)? Te llega un pedido de aprobación por cada cambio.
3. **GitHub Actions:** ¿puedo agregar workflows al repo? Consumen minutos de tu cuota porque el repo es privado.
4. **Módulo Java en Android:** ¿lo aprobás, o preferís Kotlin?
5. **Licencia de Colophon:** ¿va a ser open source, y con qué licencia? Si es GPL-3.0, Slint entra por su GPL sin más, y F-Droid queda disponible. Si es permisiva (MIT/Apache) o cerrada, Slint entra por la licencia *royalty-free*, que solo pide mostrar `AboutSlint` en "Acerca de".
6. ¿Estás de acuerdo con las decisiones por defecto de la sección 10?

## Apéndice A — Costos y requisitos por plataforma

| Plataforma | Compilar | Probar en tu equipo | Distribuir | Costo |
|---|---|---|---|---|
| **iOS** | Mac con Xcode (o un runner macOS en CI) | Con un Apple ID gratis: solo en tus dispositivos; el perfil vence cada 7 días y hay límite de apps y dispositivos | App Store, TestFlight o distribución alternativa en la UE: todas requieren el Apple Developer Program | **US$ 99/año** + acceso a una Mac |
| **macOS** | Mac (o un runner macOS en CI) | Sí | Se puede publicar fuera de la App Store sin pagar, pero sin notarización Gatekeeper la bloquea y el usuario tiene que autorizarla a mano. Notarizar o publicar en la App Store requiere el programa | Gratis con fricción; **US$ 99/año** para hacerlo bien |
| **Android** | Gratis | Gratis | Google Play: **US$ 25 una sola vez** y, para cuentas personales nuevas, una prueba cerrada con al menos 12 testers durante 14 días seguidos. APK directo o F-Droid: gratis (F-Droid exige código abierto). Verificación de desarrollador: ver aviso 9 | US$ 0–25 |
| **Windows** | Gratis | Gratis | Microsoft Store: registro gratis para individuos desde 09/2025. Fuera de la Store, un `.exe` sin firmar muestra avisos de SmartScreen, y los certificados de firma cuestan dinero (hay opciones gratis para proyectos open source, como SignPath Foundation) | US$ 0 |
| **Linux** | Gratis | Gratis | Flathub, AppImage | US$ 0 |

En CI, los runners de macOS consumen minutos multiplicados por 10 en repos privados.

## Apéndice B — Fuentes

- Versiones, fechas, licencias y descargas: [crates.io](https://crates.io) (consultado el 12/12/2026), por ejemplo [dioxus](https://crates.io/crates/dioxus), [blitz-dom](https://crates.io/crates/blitz-dom), [slint](https://crates.io/crates/slint), [makepad-widgets](https://crates.io/crates/makepad-widgets), [rbook](https://crates.io/crates/rbook), [ebook-rs](https://crates.io/crates/ebook-rs), [material-colors](https://crates.io/crates/material-colors), [hypher](https://crates.io/crates/hypher) y [parley](https://crates.io/crates/parley).
- Blitz: [README y estado beta](https://github.com/DioxusLabs/blitz). El soporte de CSS está verificado en el código fuente de `blitz-dom` 0.3.0-beta.7 y `parley` 0.14.0.
- Slint: [CHANGELOG](https://github.com/slint-ui/slint/blob/master/CHANGELOG.md), [Material 3 Components](https://material.slint.dev/), [anuncio de Material 1.0](https://slint.dev/blog/material-comp-1.0), [Android estable en 1.5](https://slint.dev/blog/slint-1.5-released) y [licencia Royalty-free 2.0](https://github.com/slint-ui/slint/blob/master/LICENSES/LicenseRef-Slint-Royalty-free-2.0.md).
- Makepad / Robrix: [Robius](https://project-robius.github.io/book), [charla en Matrix Conference 2026](https://cfp.2026.matrix.org/matrix-conference-2026/talk/PUQNED/) y [README de Robrix (fork)](https://github.com/tyreseluo/robrix).
- Android: [guía de verificación de desarrolladores](https://developer.android.com/developer-verification/guides), [anuncio de 03/2026](https://android-developers.googleblog.com/2026/03/android-developer-verification.html) y [requisitos de prueba de Google Play](https://support.google.com/googleplay/android-developer/answer/14151465).
- Apple: [comparación de membresías](https://developer.apple.com/support/compare-memberships), [apps en la UE](https://developer.apple.com/support/apps-in-the-eu/) y [límites de la cuenta gratuita](https://flaviocopes.com/apple-developer-free-vs-paid.md).
- Microsoft Store: [registro gratuito para individuos](https://blogs.windows.com/windowsdeveloper/2025/09/10/free-developer-registration-for-individual-developers-on-microsoft-store/).
