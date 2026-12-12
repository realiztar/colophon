# Checkpoint 2: la interfaz y el color dinámico

Fase 0, experimentos B y C. Compara Slint y Dioxus Native con la misma app
de prueba hecha dos veces (`spikes/ui-slint` y `spikes/ui-dioxus`, sobre el
código común de `spikes/ui-common`) y resume el color dinámico
(`crates/colophon-theme`).

## Veredicto

**Recomiendo Slint para la interfaz, con Blitz adentro para dibujar las
páginas.** Es la segunda regla del plan: Dioxus Native no pasa la prueba en
Android.

- **Dioxus Native no recibe el texto del teclado en Android.** Le llegan
  teclas sueltas, pero no el texto que manda el teclado: ni la ñ, ni las
  tildes, ni ¿ y ¡, ni las palabras que Gboard completa o corrige. Para una
  app en español es un bloqueo. Arreglarlo es escribir en Java el puente
  con el teclado, que Slint ya trae.
- **Slint pasó todas las pruebas del emulador salvo la de TalkBack, sin
  código propio:** el texto del teclado con ñ, tildes, ¿ y ¡, el giro de
  pantalla, el tema oscuro del sistema, Atrás y el cierre cuando Android
  destruye la actividad. A Dioxus Native tuve que agregarle a mano los
  márgenes de las barras del sistema, el tema oscuro y el cierre de la app,
  y aun así no siguió el cambio del sistema a tema oscuro.
- **En rendimiento, Slint dibuja cada cuadro con menos trabajo y usa unos
  40 a 50 MB menos de memoria.** Dioxus Native arranca más rápido en
  escritorio y su APK pesa 4 MB menos. Las páginas del libro las dibuja en
  las dos el mismo motor del experimento A: en Linux salen igual de rápido;
  en el emulador dependen de cuánta CPU les deja la interfaz.
- **Ninguna de las dos funciona hoy con TalkBack.** Propongo resolverlo en
  el experimento E, conectando AccessKit a Slint (ver «Riesgos»).
- **Antes de publicar hay que elegir la licencia de Slint** (ver «Qué
  necesito de vos»).

| Criterio | Peso | Slint | Dioxus Native |
| --- | --- | --- | --- |
| Estabilidad en Android | 30 % | ✓ Teclado, barras, tema oscuro y cierre de fábrica. ✗ TalkBack | ✗ El texto del teclado no llega. ✗ El tema oscuro no cambió. Barras y cierre, a mano. ✗ TalkBack |
| Rendimiento | 25 % | ✓ Menos trabajo por cuadro y menos memoria | ≈ Arranca más rápido en escritorio, más lento en el emulador |
| Integración con el lector | 20 % | Empate | Empate |
| Capacidad visual | 15 % | Empate | Empate |
| Productividad y mantenimiento | 10 % | ✓ Estable, documentada, sin código de infraestructura | ≈ Compila más rápido, pero es alfa y sale de GitHub |

Falta medir las dos en tu teléfono: el emulador de la CI dibuja sin GPU, y
sus cuadros por segundo no dicen nada (ver «Rendimiento»).

## Las dos apps

Las dos hacen lo mismo, con el mismo código para todo lo que no es
interfaz: los libros, las portadas, las páginas del experimento A, los
colores y las mediciones.

- **Biblioteca:** 500 portadas de prueba en una cuadrícula que solo crea las
  filas visibles. Las primeras cuatro son los libros reales del APK
  (*Pride and Prejudice*, *Niebla*, *Moby Dick* y el *Quijote*); el resto
  son portadas inventadas, que se dibujan en segundo plano la primera vez y
  quedan guardadas.
- **Disposición de Material 3:** por debajo de 600 dp, barra abajo; desde
  600, riel al costado; desde 840, además, la ficha del libro en un panel
  al lado de la cuadrícula.
- **Ficha del libro:** se abre con la portada volando desde la cuadrícula
  (transición *hero*, 300 ms) y toma los colores de la portada.
- **Lector:** las páginas del motor del experimento A, con pase de página
  deslizado (250 ms) o sin animación. Se pasa tocando los costados o
  deslizando; el centro muestra y oculta las barras.
- **Ajustes:** nombre (el campo de texto de la prueba de teclado), idioma
  español o inglés sin reiniciar, modo claro, oscuro o automático, color del
  sistema, colores de la portada, reducir movimiento, tema de lectura,
  pase de página y tamaño de letra.
- **Reducir movimiento:** el interruptor, o la escala de animaciones en 0
  en Android, apaga el vuelo de la portada y el deslizamiento de páginas.
- **Resultados:** «Medir rendimiento» recorre la biblioteca 7 s (hasta
  2.400 px/s), abre y cierra la ficha 3 veces, pasa 20 páginas y muestra
  cuadros por segundo, tiempos de cuadro, tiempos de página y de color, y
  memoria.

## Estabilidad en Android (30 %)

La CI instala cada APK en un emulador (Android 14, perfil Pixel 6) y hace
lo que haría una persona: mide, escribe en el campo de nombre, gira la
pantalla, cambia el tema del sistema, aprieta Atrás, vuelve a abrir la app
y la deja en segundo plano con «No conservar actividades».

| Prueba | Slint | Dioxus Native |
| --- | --- | --- |
| El teclado aparece al tocar el campo de nombre | ✓ | ✓ |
| Teclas sueltas: «Hola» | ✓ | ✓ |
| Texto del teclado: «ñandú ¿qué? ¡sí!» | ✓ | ✗ No llega: el campo sigue en «Hola» |
| Girar la pantalla | ✓ Pasa al riel lateral, sin reiniciarse | ✓ Pasa al riel lateral, sin reiniciarse |
| Tema oscuro del sistema, con la app en «Automático» | ✓ Cambia | ✗ No cambia |
| Atrás en la biblioteca cierra la app | ✓ | ✓ |
| Segundo arranque: mide y se cierra sola | ✓ | ✓ |
| En segundo plano, con «No conservar actividades» | ✓ Termina su proceso | ✓ Termina su proceso |
| Árbol de accesibilidad (lo que leería TalkBack) | ✗ 5 nodos, ninguno con texto | ✗ 6 nodos, ninguno con texto |
| Cierres, pánicos o «no responde» | Ninguno | Ninguno |

![Las dos apps en el emulador: biblioteca, lector, texto del teclado y tema oscuro del sistema](checkpoint-2-capturas.jpg)

Arriba Slint, abajo Dioxus Native. En la tercera columna, Gboard se abre
completo con Slint, con la barra donde aparecen las sugerencias, y en modo
básico con Dioxus Native: una fila de números y sin sugerencias. En la
cuarta, Slint recibió «ñandú ¿qué? ¡sí!» y Dioxus Native se quedó en
«Hola». En la quinta, el sistema ya está en tema oscuro: Slint cambió y
Dioxus Native no.

### El teclado

Un teclado de Android no manda teclas: manda texto. Gboard entrega palabras
enteras, las corrige, las completa, y la ñ o la é llegan como texto, no
como teclas. Para recibirlo, la app tiene que presentarse ante el teclado
como un campo de texto (una `InputConnection`, en Java).

- **Slint** trae esa pieza de fábrica: una vista en Java que habla con el
  teclado como cualquier campo de Android, con el texto en composición, las
  asas de selección y el menú de copiar y pegar.
- **Dioxus Native** usa winit 0.31, que en Android solo pasa teclas. El
  teclado no encuentra un campo de texto y se abre en modo básico, sin
  sugerencias (se ve en las capturas). Las letras sueltas llegan; el texto
  que el teclado entrega de una vez, no.

La prueba escribe «Hola» con teclas (`adb shell input text`) y después
«ñandú ¿qué? ¡sí!» con ADBKeyboard, un teclado de código abierto que
entrega el texto por el mismo camino que Gboard.

### Lo que tuve que agregarle a Dioxus Native

winit 0.31 en Android deja varias cosas sin resolver. Las escribí yo, con
llamadas a Java por JNI:

- **Los márgenes de las barras del sistema.** La primera versión los
  calculaba con el área de contenido de la actividad, que con barras
  translúcidas ocupa toda la pantalla: en el emulador, el título quedaba
  debajo de la hora. La segunda los pide a la ventana.
- **El tema oscuro del sistema**, que winit no avisa. Mi versión vuelve a
  leer la configuración de Android cada vez que winit avisa un cambio, y en
  el emulador no vio el paso a oscuro. Al volver el sistema a claro,
  además, los íconos de la barra de estado quedaron blancos sobre fondo
  claro. Slint se lo pregunta a Java, y habría que hacer lo mismo. No lo
  corregí: por el teclado, Dioxus Native ya no pasa la prueba.
- **El cierre de la app.** winit no pasa el aviso de que Android destruyó
  la actividad; sin un hilo vigía, Android mostraría la app como «no
  responde».
- **Atrás** y los temporizadores.

En Slint, todo eso viene hecho.

### TalkBack

Ninguna de las dos lo atiende hoy en Android. uiautomator, que recorre el
mismo árbol que TalkBack, encuentra 5 nodos en Slint y 6 en Dioxus Native,
ninguno con texto ni descripción: TalkBack no tendría nada que leer.

- Slint 1.19 es accesible en escritorio (con AccessKit), pero su parte de
  Android no tiene nada.
- En Dioxus Native, el adaptador de Android de AccessKit solo funciona con
  GameActivity: con la NativeActivity de la prueba cerraría la app al
  arrancar. Por eso la app de prueba no lo trae.

## Rendimiento (25 %)

### En el emulador de la CI

El emulador corre sin GPU: dibuja con SwiftShader, en la CPU, compartida
con la app. Por eso las dos apps se arrastran a menos de 10 cuadros por
segundo, y esa cifra no dice nada del teléfono. Las demás medidas sí
sirven para comparar el trabajo de cada cuadro, la memoria y el arranque,
que se miden igual para las dos. Las animaciones están apagadas en ese
emulador, así que la ficha y el pase de página se miden sin animación.

| Medida | Slint | Dioxus Native |
| --- | --- | --- |
| Primer arranque, recién instalada: del código de la app al primer cuadro | 4,8 s | 5,8 s |
| Arranque en frío, 5 veces (mediana): lo que mide Android · primer cuadro de la app | 1,1 · 2,6 s | 1,5 · 2,9 s |
| Las 500 portadas de prueba, la primera vez | 6,9 s | 8,2 s |
| Dibujar un cuadro (mediana): biblioteca · ficha · pase de página | 36 · 11 · 17 ms | 195 · 182 · 246 ms |
| Página del libro, de pedirla a tenerla (mediana · p95) | 11 · 24 ms | 35 · 53 ms |
| Colores de la portada (mediana) | 216 ms | 356 ms |
| Memoria máxima | 248 MB | 292 MB |
| Memoria según Android (PSS, la que le cuenta a la app) | 107 MB | 149 MB |

- **Salvo los arranques y las portadas, las cifras son del segundo
  arranque,** con las portadas ya hechas, como cualquier día después del
  primero. En el primero, con Android todavía ocupado tras la instalación,
  todo tarda más, y Slint sale adelante igual.
- **«Lo que mide Android» es el tiempo hasta que aparece la ventana;** la
  app dibuja su primer cuadro después.
- **La página del libro y los colores de la portada se calculan en otro
  hilo.** En el emulador compiten por la CPU con el dibujo de la interfaz,
  y por eso tardan más en Dioxus Native. En Linux, con CPU de sobra, salen
  casi iguales.
- **Los tiempos cambian de una corrida a otra,** porque el emulador
  comparte la máquina de la CI. En las dos corridas que midieron, Slint
  dibujó cada cuadro con menos trabajo, usó menos memoria y arrancó antes.
  La página del libro y los colores de la portada salieron parejos en la
  primera.

### En Linux

El contenedor de desarrollo: Xeon de 2,1 GHz con 4 núcleos, sin GPU,
pantalla virtual, ventana de teléfono (412 × 892) y compilación optimizada.

| Medida | Slint | Dioxus Native |
| --- | --- | --- |
| Primer cuadro | 383 ms | 212 ms |
| Dibujar un cuadro (mediana): biblioteca · ficha · pase de página | 3,3 · 4,4 · 1,5 ms | 5,5 · 6,9 · 6,9 ms |
| Cuadros por segundo: biblioteca · ficha · pase de página | 60 · 56 · 62 | 167 · 142 · 129 |
| Tirones (cuadros de más de 33 ms) en las tres pruebas | 3 | 0 |
| Página del libro (mediana · p95) | 1,6 · 17,9 ms | 1,5 · 12,6 ms |
| Colores de la portada (mediana) | 30 ms | 34 ms |
| Memoria máxima | 240 MB | 292 MB |

Los cuadros por segundo no se comparan directo. Slint espera a la pantalla
(60 Hz) y no dibuja cuadros que no se ven. Dioxus Native dibuja sin
esperar, lo más rápido que puede: más cuadros, y más batería. Lo que sí se
compara es el trabajo de cada cuadro, menor en Slint en todas las pruebas.

### Tamaño

| | Slint | Dioxus Native |
| --- | --- | --- |
| APK arm64 (lo que se instala) | 30 MB | 26 MB |
| APK arm64 comprimido (lo que se descarga) | 17,4 MB | 14,6 MB |
| Windows: carpeta con el ejecutable y los 4 libros | 38 MB | 30 MB |
| Linux: el paquete comprimido | 22,2 MB | 17,3 MB |

Slint pesa más porque la app lleva dos motores: Slint para la interfaz y
Blitz para las páginas. Con Dioxus Native, Blitz hace las dos cosas.
Además:

- Slint trae sus propias versiones de las bibliotecas de texto, distintas
  de las de Blitz (ver «Riesgos»);
- compila Skia también para Vulkan, que en Android no usa: dibuja con
  OpenGL;
- en escritorio suma wgpu, que en la versión 1.19 viene siempre con su
  dibujante Skia.

## Integración con el lector (20 %)

En las dos apps la página es una imagen: el motor del experimento A la
maqueta con Blitz y la dibuja con Skia en otro hilo, y la interfaz solo la
muestra. Lo que viene después (seleccionar, subrayar, tocar un enlace, abrir
una nota) tiene dos partes:

1. **Saber qué hay bajo el dedo.** Es trabajo del motor, no de la interfaz:
   Blitz guarda dónde quedó cada línea y cada letra. Sirve igual para las
   dos.
2. **Dibujar encima y mostrar ventanas.** La selección, los subrayados, las
   asas para estirar la selección y la nota emergente son rectángulos y
   cajas sobre la página. Las dos lo hacen sin problema: Slint con sus
   elementos y su `PopupWindow`; Dioxus Native con elementos posicionados.

La diferencia está en un detalle de arquitectura. Dioxus Native usa el mismo
motor que el libro, así que la página podría dibujarse como dibujo vectorial
dentro de la misma escena, sin pasar por una imagen. En la prueba no lo usé:
pintar en otro hilo es lo que mantiene fluido el pase de página, y con
Dioxus Native eso también obliga a usar una imagen. Con Slint la página es
siempre una imagen o una textura de la GPU.

Ninguna de las dos trae la selección de texto de Android (asas y menú de
copiar) para contenido propio: Slint la tiene solo en sus campos de texto, y
Dioxus Native no la tiene en Android. Hay que hacerla nosotros en cualquiera
de los dos casos.

**Conclusión:** empate práctico. Este criterio no separa a los candidatos.

## Capacidad visual (15 %)

Las dos apps hicieron todo lo que pedía el plan, con el mismo aspecto:
Material 3, portada que vuela a la ficha, páginas que se deslizan, sombras,
degradés, íconos vectoriales, interruptores y deslizadores propios.

- **Slint:** animaciones declaradas en el propio lenguaje (`animate`,
  estados y transiciones). Para el experimento D, su dibujante Skia acepta
  texturas de OpenGL, y de wgpu como función todavía inestable.
- **Dioxus Native:** CSS de verdad (Stylo, el de Firefox): transiciones,
  `@keyframes`, transformaciones, degradés y sombras. Widgets propios que
  dibujan con AnyRender. Detalles: el campo de texto no muestra el texto de
  ayuda (`placeholder`).

**Conclusión:** empate. Dioxus Native es más cómodo para quien sabe CSS;
Slint, más predecible.

## Productividad y mantenimiento (10 %)

| | Slint | Dioxus Native |
| --- | --- | --- |
| Versión | 1.19.1, estable, con versionado semántico | 0.8.0-alpha.4, fijada a un commit de GitHub; Blitz 0.3 beta; winit 0.31 beta |
| Código de la app | 2.094 líneas: 782 de Rust y 1.312 del lenguaje de Slint, más 79 de traducciones | 2.736 líneas: 2.141 de Rust y 595 de CSS |
| Código de infraestructura propio | unas 50 líneas, para arrancar en Android | unas 520 líneas: arranque propio para medir cuadros y servir portadas (185), temporizadores (172) y, en Android, barras, tema oscuro y cierre (unas 165) |
| Dependencias en Android | 362 paquetes, 293 en común con la otra | 365 paquetes, 293 en común con la otra |
| Compilar de cero, con LTO, en la CI: APK arm64 · Windows · Linux | 10 min · 26 min · 14 min | 7½ min · 17 min · 11½ min |
| Recompilar tras cambiar un estilo en Ajustes (depuración, contenedor) | 3,3–3,6 s | 2,3–2,4 s |
| Herramientas | extensión para el editor con vista previa en vivo | `dx` con recarga en caliente (no la probé: la app usa su arranque propio) |
| Documentación | completa, con guía de Android | escasa para el modo nativo; hay que leer el código |
| Licencia | GPL-3.0, gratuita con atribución («Made with Slint» en Acerca de), o comercial | MIT o Apache-2.0 |
| Quién la mantiene | SixtyFPS GmbH, una empresa que vive de Slint | DioxusLabs; Blitz, con aportes de varias empresas |

Slint resolvió de fábrica lo que en Dioxus Native tuve que escribir. Dioxus
Native es más flexible (es un navegador sin JavaScript), pero en Android
depende de piezas beta.

## Color dinámico (experimento C)

Está en `crates/colophon-theme` y lo usan las dos apps.

| Meta del plan | Resultado | |
| --- | --- | --- |
| Esquemas Material 3 claro y oscuro desde un color semilla | Con `material-colors`, la variante que usa Android (*tonal spot*). Los tests revisan 9 pares de texto y fondo de cada esquema con 28 semillas, en claro y en oscuro: todos dan 4,5:1 o más | ✓ |
| Android 12+: paleta del sistema | Por JNI, el acento del fondo de pantalla (`system_accent1_500`), que se vuelve a leer cuando cambia. En el emulador, las dos apps leyeron el del fondo de pantalla de fábrica (#007FAC) | ✓ |
| Android < 12: color semilla | Sí: sin paleta del sistema, el azul de Colophon | ✓ |
| Windows: acento del sistema, en vivo | Por WinRT (`UISettings`), con aviso de cambios. Compila en la CI; falta verlo correr en tu Windows | ? |
| Linux: portal XDG, con semilla de respaldo | `accent-color` y `color-scheme`, con aviso de cambios. En el contenedor no hay portal y cae en la semilla, como corresponde; falta un escritorio real | ≈ |
| Tema desde la portada en menos de 50 ms | Todo el camino (leer la miniatura, elegir la semilla, armar los dos esquemas), con la interfaz dibujando al mismo tiempo: 30–34 ms en Linux. En el emulador, con la CPU ocupada en dibujar sin GPU, 216–238 ms con Slint y 356–522 ms con Dioxus Native. Falta tu teléfono | ≈ |
| Temas de lectura con contraste de 4,5:1 o más | Blanco, sepia, gris, oscuro y negro AMOLED: el texto queda en 7:1 o más, y los tests lo revisan | ✓ |

El color de la portada tiene un arreglo simple si el teléfono no llega a
50 ms: elegir la semilla una sola vez, al importar el libro, y guardarla
con él. Al abrir la ficha solo quedan los dos esquemas, que son unos pocos
milisegundos.

## Riesgos

1. **TalkBack.** Ni Slint ni Dioxus Native lo atienden hoy en Android.
   Propuesta: conectar el adaptador de Android de AccessKit a la vista
   raíz de Slint, que ya tiene su propio módulo Java. Es acotado y se puede
   ofrecer a Slint. Lo pruebo en el experimento E, junto con el resto del
   puente con Android.
2. **Licencia de Slint.** Hay que elegir antes de publicar (ver «Qué
   necesito de vos»).
3. **Dos copias del texto.** Slint y Blitz usan versiones distintas de las
   mismas bibliotecas de fuentes y texto (parley 0.12 y 0.14, entre otras).
   Pesa en el tamaño y, si cada una carga las fuentes del sistema, en la
   memoria. Se resuelve cuando Slint se actualice; Skia ya es una sola copia.
4. **Blitz dentro de Slint.** La página es una imagen pintada en otro hilo,
   como en la prueba. Funciona, pero cada página ocupa memoria (unos 10 MB
   a la resolución de un teléfono): el lector tiene que guardar pocas.

## Cambios respecto del plan

- **Corrijo una suposición del plan.** El plan decía que Blitz traía en
  Android el teclado (por winit) y la accesibilidad (por AccessKit). En las
  versiones de hoy no es así: winit 0.31 beta no pasa el texto del teclado
  en Android, y el adaptador de AccessKit para Android solo funciona con
  GameActivity (ver «Estabilidad en Android»).
- **Dioxus Native sale de GitHub, no de crates.io.** Su última versión
  publicada (0.8 alpha) usa Blitz beta.6, y el motor del experimento A
  necesita beta.7 en la misma compilación. Está fijado a un commit.
- **Las dos apps dibujan con Skia**, la interfaz en la GPU (en Android, con
  OpenGL) y las páginas en la CPU, como recomendó el Checkpoint 1. Así la
  comparación es de frameworks y no de dibujantes.
- **El teclado se prueba con ADBKeyboard en el emulador.** Es un teclado de
  código abierto que escribe lo que le manda la prueba, por el mismo camino
  que Gboard. Solo se baja en la CI; no va en ningún APK.
- **TalkBack se mide por el árbol de accesibilidad**, lo que Android le
  pasaría a TalkBack, no con TalkBack escuchando. Orca no lo pude probar: el
  contenedor no tiene escritorio. Las dos apps traen el adaptador de Linux;
  a la de Dioxus tuve que activárselo.
- **La CI gasta más con dos apps.** Tu cuota de GitHub Actions es de 2.000
  minutos por mes en el plan gratuito, y Windows cuenta doble.
  - Compilar las dos apps para Android, Windows y Linux, con la caché
    vacía, y probarlas en el emulador cuesta unos 220 minutos.
  - Este checkpoint sumó unos 410, con las corridas que fallaron. Con los
    300 del Checkpoint 1, van unos 710 de los 2.000 de este mes.
  - En la primera corrida, una mención de `[reader]` en la explicación de
    un commit hizo compilar también el lector del experimento A: 87
    minutos de más. Ahora las etiquetas cuentan solo en la primera línea
    del mensaje.
  - Ahora un push cancela la revisión que todavía corre del anterior.
  - Para cuidar la cuota, Windows se compila solo para los checkpoints.

## Qué necesito de vos

1. **Tu OK para seguir con Slint.** No empiezo la Fase 1 sin tu OK; los
   experimentos D y E los hago con Slint salvo que me digas otra cosa.
2. **La licencia** (pregunta 5 del plan). Con Slint hay tres caminos:
   - **GPL-3.0:** Colophon sería software libre con la misma licencia, y
     cualquiera que lo distribuya tiene que publicar el código.
   - **Gratuita con atribución** (*Royalty-free* 2.0): Colophon puede tener
     la licencia que quieras, incluso cerrada, si muestra el aviso «Made
     with Slint» en la pantalla Acerca de, o el logo de Slint en la página
     de descarga. No vale para sistemas embebidos, que no es nuestro caso.
   - **Comercial:** paga, sin atribución.

   Si no tenés preferencia, propongo la gratuita con atribución: no ata la
   licencia de Colophon y el aviso en Acerca de no molesta.
3. **Probar los dos APK en tu teléfono** y mandarme capturas. Están en los
   artefactos de
   [esta corrida de la CI](https://github.com/realiztar/colophon/actions/runs/49018128594):
   `colophon-spike-slint-android` y `colophon-spike-dioxus-android`. Se
   instalan como el del Checkpoint 1 y pueden convivir con él. En cada app:
   - «Resultados» → «Medir rendimiento», y una captura de los resultados;
   - «Ajustes» → el campo de nombre: escribí «ñandú ¿qué? ¡sí!» con tu
     teclado y contame qué aparece;
   - si podés, activá TalkBack un momento (espero que no lea nada).

   Con estas dos alcanza: también miden las páginas del experimento A, así
   que el lector del Checkpoint 1 ya no hace falta.
4. **Opcional: Windows.** Las versiones de Windows están en
   [la primera corrida](https://github.com/realiztar/colophon/actions/runs/49012867064):
   `colophon-spike-slint-windows` y `colophon-spike-dioxus-windows`.
   Bajalas, descomprimilas y abrí el ejecutable; `LEEME.txt` explica cómo
   medir. En Windows solo las compilé: si no arrancan, contame qué dice la
   ventana de consola.

## Próximo paso

Como dice el plan, sigo con el experimento siguiente salvo que me digas lo
contrario. Lo hago con Slint:

- **Experimento D:** libros en 3D y *page curl*, dibujados con wgpu u OpenGL
  dentro de la interfaz de Slint.
- **Experimento E:** el puente con Android en Java (selector de archivos,
  «Compartir» y «Abrir con…», pantalla encendida y brillo, Keystore,
  reducir movimiento y ahorro de batería), y una prueba de TalkBack
  conectando AccessKit a Slint.

Después, el informe final de la Fase 0.
