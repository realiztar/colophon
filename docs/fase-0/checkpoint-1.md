# Checkpoint 1: el motor de libros

Fase 0, experimento A. Resume las pruebas A1–A5 y la app de prueba
(`spikes/reader`), y propone una decisión.

## Veredicto

**Recomiendo la opción A: Blitz como motor para maquetar los libros.**

- Cumple las metas que se pueden medir sin tu teléfono.
- En Android compila sin cambios. En un emulador, la app de prueba recorre
  todo el flujo sin cerrarse ni trabarse. La prueba encontró un cuelgue de
  Android, ya arreglado (ver «Android»).
- Falta un solo dato: la primera página en tu teléfono, que tiene que salir
  en menos de 1 s. En el contenedor de desarrollo tarda 10 ms. En el
  emulador, 23–283 ms según el libro; solo justo después de encenderlo, con
  Android todavía ocupado, llegó a 1,3 s.

| Meta del plan | Resultado | |
| --- | --- | --- |
| CSS correcto, o con un arreglo acotado, en al menos el 90 % | 41 de 49 secciones iguales a Chromium (84 %). Con tres arreglos acotados, 44 de 49 (90 %) | ≈ |
| Posición (CFI) estable en el 100 % de las pruebas | 261.960 de 261.960 posiciones; 28.330 idas y vueltas sin fallas | ✓ |
| Ninguna línea cortada y ninguna página vacía | 70.449 páginas: ninguna vacía; 10 líneas cortadas, en 2 casos conocidos | ≈ |
| Ningún cierre con el corpus | 0 errores con 14 libros en escritorio; 0 cierres en el emulador con los 4 libros del APK | ✓ |
| Primera página en menos de 1 s en tu teléfono | 10 ms en el contenedor y 23–283 ms en el emulador (1,3 s justo después de encenderlo); falta tu teléfono | ? |

Los tres arreglos que faltan para llegar al 90 % son:
- una fuente de lectura por defecto que tenga versalitas propias;
- la leyenda de las tablas (`<caption>`), en Blitz;
- los contadores CSS, en Blitz o en nuestro código.

Los detalles están en [a5-fidelidad.md](a5-fidelidad.md).

## Rendimiento

### En el contenedor de desarrollo

El contenedor tiene un Xeon de 2,1 GHz con 4 núcleos. La página es la de un
teléfono de 1080 × 2400 px a escala 2,625. Las cifras varían hasta un 30 %
entre corridas, porque la máquina es compartida.

| Medida | Resultado |
| --- | --- |
| Primera página en frío (*Pride and Prejudice*) | 10 ms: 3 para maquetar y 7 para dibujar |
| Buscar las fuentes del sistema | 8–10 ms |
| Primer cuadro de la app | 35–50 ms |
| *Pride and Prejudice* entero | 65 documentos y 698 páginas en 0,7–0,9 s |
| *Moby Dick* entero | 145 documentos y 1.237 páginas en 1,0–1,3 s |
| *Don Quijote* entero | 15 documentos y 2.032 páginas en 1,5–1,7 s; el documento más largo tiene 190 páginas y tarda 135–165 ms |
| Dibujar una página con Vello en la CPU | 16–25 ms; percentil 95: 21–33 ms |
| Dibujar una página con Skia en la CPU | 4–5 ms; percentil 95: 5–7 ms |
| Memoria máxima, con los 4 libros | 113 MB |

Skia dibuja la página de 3 a 4 veces más rápido que Vello, con el mismo
resultado: el 98 % de los píxeles son iguales. La diferencia está en el
suavizado del borde de las letras, y a simple vista no se nota. Vello en la
GPU no se puede medir acá porque el contenedor no tiene GPU.

Un capítulo se maqueta entero de una vez. Así sale la cantidad de páginas y
se puede saltar a cualquiera, y aun el más largo del *Quijote* tarda menos
de 0,2 s. En un teléfono puede tardar de 3 a 10 veces más. Si fuera
demasiado, se muestra la primera página mientras se maqueta el resto en
segundo plano.

### En un emulador de Android

El emulador corre en la CI: x86_64, Android 14, pantalla de 1080 × 2400 a
escala 2,625. Sus números no predicen los de un teléfono, pero dan el orden
de magnitud.

Son tres corridas. Cada una cae en una máquina distinta de GitHub, y entre
ellas los tiempos cambian hasta 3 veces. La tabla da el rango de los
arranques normales. El primero después de instalar, y sobre todo el
primero después de encender el emulador, son más lentos, porque Android
está ocupado con su propio trabajo.

| Medida | Resultado |
| --- | --- |
| Primer cuadro de la app | 0,2–0,8 s. Recién instalada, 1,3–2,1 s; justo después de encender el emulador, 3,9 s |
| Primera página en frío | 23–283 ms según el libro; el *Quijote* es el más lento. Recién instalada, hasta 0,6 s; justo después de encender, 1,3 s |
| *Pride and Prejudice* entero | 1,4–2,8 s |
| *Don Quijote* entero | 2,5–4,1 s; el documento más lento, 0,3–0,5 s |
| Dibujar una página con Vello en la CPU | 37–69 ms; percentil 95: 50–103 ms |
| Dibujar una página con Skia en la CPU | 5–8 ms; percentil 95: 13–14 ms |
| Memoria máxima del proceso | 212–230 MB, con el runtime de Android incluido |
| Vello en la GPU del emulador | 5–12 s por página. La GPU del emulador es de software, así que esto solo prueba que no se cierra |

En el emulador, Skia dibuja de 6 a 13 veces más rápido que Vello en la CPU,
según la corrida.

### En tu teléfono

Falta: es lo que mide el APK.

### Tamaño

- **APK:** 26,9 MB, sin permisos. Incluye los 4 libros de prueba (3,6 MB).
  Comprimido para descargar, ocupa unos 14 MB.
- **Biblioteca nativa:** 23,3 MB sin símbolos, con LTO y con Skia. Comprimida,
  10,6 MB.
  - LTO (el perfil `dist`) la achica un 18 %: sin Skia, de 24,4 a 19,9 MB.
    Compilar tarda unos 5 minutos más.
  - Skia suma 3,4 MB.
  - Las partes más grandes:
    - Stylo, el motor de CSS de Firefox: unos 3–4 MB;
    - la pila de GPU (wgpu y naga): unos 2 MB;
    - fuentes y texto (harfrust, read-fonts, skrifa): unos 1,2 MB;
    - decodificadores de imágenes: unos 0,6 MB.

## Android

- El motor compila para arm64 sin cambios: Stylo, Blitz, Vello en la CPU y
  wgpu.
- La app de prueba es una NativeActivity sin código Java.
- Ventana y entrada: winit. Mostrar cada cuadro: softbuffer.
- La biblioteca está alineada a 16 KB. Los teléfonos con Android 15 o más
  nuevo que usan páginas de memoria de 16 KB la necesitan así, y Google
  Play lo exige desde noviembre de 2025.
- El APK se arma sin Gradle, con `tools/android/build-apk.sh`, porque todavía
  no hay código Java. Cuando llegue el módulo Java (experimento E) vemos si
  conviene Gradle o seguir con las herramientas del SDK (`javac` y `d8`).
- Prueba de humo en un emulador x86_64 (API 34, perfil Pixel 6), dentro de
  la CI. Pasa todo el flujo:
  - medir, leer, cambiar letra y tema, pasar a otro libro;
  - girar la pantalla: la app se acomoda al nuevo tamaño;
  - pasar el sistema al tema oscuro y a otra barra de navegación: la app
    sigue en el mismo proceso y responde;
  - salir con Atrás y volver a entrar;
  - medir Vello en la GPU del emulador;
  - arrancarla 8 veces en frío: el primer cuadro sale en 0,2–0,8 s;
  - reiniciar el emulador y abrirla enseguida. Android aplicó dos veces un
    tema superpuesto mientras la app arrancaba, y la app siguió en el mismo
    proceso;
  - con «No conservar actividades», mandarla al fondo: el sistema destruyó
    la actividad, y la app lo notó en 10 ms y cerró su proceso.
- **Un cuelgue que encontró el emulador, ya arreglado.** Una vez la app
  quedó trabada en la pantalla de inicio. Las pilas de los hilos mostraron
  la causa:
  - Android volvió a crear la actividad por un cambio de configuración que
    el manifiesto no declaraba: `assetsPaths`. Cambia cuando el sistema
    aplica un tema superpuesto, como los colores dinámicos, y Android lo
    hace poco después de encender. En el registro del sistema es el único
    cambio no declarado que aparece mientras corre la app.
  - Antes de crearla de nuevo, Android destruye la anterior y espera a que
    termine la función principal de la app. Pero winit, la biblioteca de
    ventanas, ignora ese aviso. Cada uno esperaba al otro.
  - Arreglo: el manifiesto ahora declara `assetsPaths` y
    `grammaticalGender`, los dos cambios que faltaban.
  - Si el sistema destruye la actividad igual, la app cierra su proceso en
    lugar de trabarse. Al volver, arranca de cero.

Corrijo el aviso 2 del plan: no tengo emulador en el contenedor, pero sí en
la CI, porque los servidores Linux de GitHub tienen virtualización. Sirve
para encontrar cierres y errores de Android, no para medir rendimiento.

## Riesgos

1. **Blitz es beta (0.3.0-beta.7).** Fijamos esa versión exacta.
   - Nuestros arreglos están aislados en `colophon-layout/src/compat.rs`.
   - Las 10 carencias encontradas están listas para reportar a Blitz.
   - Cada versión nueva se valida con las pruebas A5, que corren en unos
     dos minutos.
2. **Versalitas.** Dependen de la fuente. Propongo como fuente de lectura
   por defecto Literata, Source Serif 4 o Charis SIL: las tres tienen
   versalitas y licencia OFL. Incluirla suma unos 1–3 MB.
3. **Tablas más altas que la página.** Hoy se cortan por el borde. Pasa en
   el *Don Juan Tenorio* bilingüe. Se puede resolver fragmentando cada celda.
4. **Tamaño.** 23 MB de biblioteca es aceptable, pero conviene sacar lo que
   no se use. Por ejemplo, la pila de GPU (unos 2 MB), si al final se dibuja
   con la CPU.
5. **winit no sabe qué hacer cuando Android destruye la actividad.** La
   prueba lo resuelve cerrando el proceso. Una app de lectura puede vivir
   con eso si guarda la posición en cada página: al volver, abre el libro
   donde estaba. Pesa en el experimento B:
   - Dioxus Native usa winit 0.31, todavía en beta, que tampoco atiende ese
     aviso.
   - Slint usa android-activity directamente y termina su bucle cuando
     llega el aviso. Falta probar si después vuelve a arrancar bien en el
     mismo proceso.

## Cambios respecto del plan

- El APK se arma sin Gradle por ahora (ver «Android»).
- Hay emulador en la CI (ver «Android»).
- Vello en la GPU se mide aparte, con un botón: si el controlador gráfico
  falla, se cierra toda la app.
- Medí también Skia en la CPU, que el plan dejaba como alternativa.
  - Los binarios precompilados de la biblioteca para Rust funcionan en
    Android (arm64 y x86_64) y en Linux, así que no hay que compilar Skia.
    En Windows también compila y enlaza, en la CI; todavía no la corrí ahí.
  - Dibuja 3–4 veces más rápido que Vello en la CPU y suma unos 3 MB.
  - Propongo elegir entre Skia y Vello en la GPU con los números de tu
    teléfono y el experimento B. Las dos interfaces candidatas pueden dibujar
    con Skia: Slint lo trae como opción, y Blitz, la base de Dioxus Native,
    es lo que usa esta prueba.

- La CI usa tus minutos de GitHub Actions, porque el repositorio es
  privado (el plan gratuito trae 2.000 por mes; Windows cuenta doble). Con
  la caché llena gasta:
  - en cada push, unos 3 minutos: formato, lints y tests;
  - con `[android]` en el mensaje del commit, unos 15: suma el APK y el
    emulador;
  - con `[build]`, unos 45: suma Windows y Linux.

  Sin caché, cada paso tarda varias veces más: la revisión sola, unos 25
  minutos. Pasa la primera vez, al cambiar de versión de Rust y cuando la
  caché pasa una semana sin usarse.

## Qué necesito de vos

1. **Instalar el APK y mandarme una captura de los resultados.** Tarda
   menos de un minuto.
   - Para instalarlo, abrí el archivo en el teléfono y permití instalar apps
     desde el navegador o el gestor de archivos. Si Play Protect avisa que
     no conoce la app, tocá «Instalar de todos modos»: está firmada con una
     clave de desarrollo, no la de Google Play.
   - Después tocá «Probar Vello en la GPU» y mandame otra captura. Si la app
     se cierra, eso también es un resultado.
   - Si la app se queda en la pantalla de inicio más de unos segundos,
     avisame: es el cuelgue que arreglé, y querría saber si quedó algún caso.
   - Si podés, leé un rato y contame qué te parece la tipografía, los
     guiones y el paso de página.
2. **La licencia del proyecto** (pregunta 5 del plan). Con Slint define qué
   licencia usamos. Es necesaria antes de cerrar el experimento B.
3. **Opcional: la demo de escritorio.** Está en los artefactos de
   [esta corrida de la CI](https://github.com/realiztar/colophon/actions/runs/48988206405):
   `colophon-spike-reader-windows` y `colophon-spike-reader-linux`. Bajala,
   descomprimila y abrí `colophon-spike-reader`. Hace lo mismo que el APK,
   y el archivo `LEEME.txt` explica las teclas. En Windows solo la compilé:
   si no arranca, contame qué dice la ventana de consola.

El modelo del teléfono y la versión de Android ya no hacen falta: la app los
muestra en la pantalla de resultados.

## Próximo paso

Experimentos B y C: Slint frente a Dioxus Native para la interfaz, y color
dinámico. Sigo con eso salvo que me digas otra cosa.
