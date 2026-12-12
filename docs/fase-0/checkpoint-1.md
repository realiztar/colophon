# Checkpoint 1: el motor de libros

Fase 0, experimento A. Resume las pruebas A1–A5 y la app de prueba
(`spikes/reader`), y propone una decisión.

> **Borrador.** Faltan la prueba en el emulador, el tamaño del APK final y
> Skia en Windows: están marcados como _pendiente_.

## Veredicto

**Recomiendo la opción A: Blitz como motor para maquetar los libros.**

- Cumple las metas que se pueden medir sin tu teléfono.
- En Android compila sin cambios.
- La app de prueba en un emulador de Android: _pendiente_.
- Falta un solo dato: la primera página en tu teléfono, que tiene que salir
  en menos de 1 s. En el contenedor de desarrollo tarda 10 ms, así que el
  margen es de unas 100 veces.

| Meta del plan | Resultado | |
| --- | --- | --- |
| CSS correcto, o con un arreglo acotado, en al menos el 90 % | 41 de 49 secciones iguales a Chromium (84 %). Con tres arreglos acotados, 44 de 49 (90 %) | ≈ |
| Posición (CFI) estable en el 100 % de las pruebas | 261.960 de 261.960 posiciones; 28.330 idas y vueltas sin fallas | ✓ |
| Ninguna línea cortada y ninguna página vacía | 70.449 páginas: ninguna vacía; 10 líneas cortadas, en 2 casos conocidos | ≈ |
| Ningún cierre con el corpus | 0 errores con 14 libros en escritorio; en el emulador, _pendiente_ | ≈ |
| Primera página en menos de 1 s en tu teléfono | 10 ms en el contenedor; falta tu teléfono | ? |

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

| Medida | Resultado |
| --- | --- |
| Primer cuadro de la app | 1,3 s recién instalada; 0,2 s las veces siguientes |
| Primera página en frío | 23–243 ms según el libro; el *Quijote* es el más lento |
| *Pride and Prejudice* entero | 1,4–2,6 s |
| *Don Quijote* entero | 2,5 s; el documento más lento, 300 ms |
| Dibujar una página con Vello en la CPU | 37–44 ms; percentil 95: 50–58 ms |
| Dibujar una página con Skia en la CPU | 4–6 ms; percentil 95: 7–13 ms |
| Vello en la GPU del emulador | 5,2 s por página. La GPU del emulador es de software, así que esto solo prueba que no se cierra |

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
  la CI. Recorre todo el flujo: medir, leer, cambiar letra y tema, otro
  libro, girar la pantalla, salir con Atrás y volver a entrar. Resultado:
  _pendiente_.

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

## Cambios respecto del plan

- El APK se arma sin Gradle por ahora (ver «Android»).
- Hay emulador en la CI (ver «Android»).
- Vello en la GPU se mide aparte, con un botón: si el controlador gráfico
  falla, se cierra toda la app.
- Medí también Skia en la CPU, que el plan dejaba como alternativa.
  - Los binarios precompilados de la biblioteca para Rust funcionan en
    Android (arm64 y x86_64) y en Linux, así que no hay que compilar Skia.
    En Windows: _pendiente_.
  - Dibuja 3–4 veces más rápido que Vello en la CPU y suma unos 3 MB.
  - Propongo elegir entre Skia y Vello en la GPU con los números de tu
    teléfono y el experimento B. Las dos interfaces candidatas pueden dibujar
    con Skia: Slint lo trae como opción, y Blitz, la base de Dioxus Native,
    es lo que usa esta prueba.

## Qué necesito de vos

1. **Instalar el APK y mandarme una captura de los resultados.** Tarda
   menos de un minuto.
   - Después tocá «Probar Vello en la GPU» y mandame otra captura. Si la app
     se cierra, eso también es un resultado.
   - Si podés, leé un rato y contame qué te parece la tipografía, los
     guiones y el paso de página.
2. **La licencia del proyecto** (pregunta 5 del plan). Con Slint define qué
   licencia usamos. Es necesaria antes de cerrar el experimento B.

El modelo del teléfono y la versión de Android ya no hacen falta: la app los
muestra en la pantalla de resultados.

## Próximo paso

Experimentos B y C: Slint frente a Dioxus Native para la interfaz, y color
dinámico. Sigo con eso salvo que me digas otra cosa.
