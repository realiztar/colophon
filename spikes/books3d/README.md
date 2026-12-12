# Prueba D: libros en 3D

Dibuja los libros de la biblioteca como libros de tapa dura en 3D: tapa con
la portada real, lomo, hojas y contratapa. Es una biblioteca de Rust sin
interfaz propia: dibuja en una imagen que la app de Slint muestra en su
lugar (ver `spikes/ui-slint`).

Cómo lo hace:

- Todos los libros usan la misma forma (`src/mesh.rs`): la GPU la dibuja
  una vez por libro, con un solo pedido para todos (*instancing*).
- Las portadas van juntas en una sola textura con capas, con versiones más
  chicas para los libros que se ven pequeños.
- Una luz suave desde arriba a la izquierda. Un libro quieto muestra su
  portada tal cual es: la luz solo cambia los libros inclinados.
- Cada libro proyecta una sombra suave bajo su contorno; se aleja y se
  difumina cuando el libro se levanta.
- Bordes suavizados con *multisampling* (4 muestras por píxel).
- Solo dibuja los libros que caen dentro de la imagen.
- Cada libro tiene su propia perspectiva, como en CSS: se ve igual en
  cualquier lugar de la cuadrícula.
- La tapa gira sobre el lomo para abrirse.

Las posiciones están en píxeles de la imagen: cada libro cae donde la
interfaz puso su portada.

## Probarlo

```bash
cargo run -p colophon-spike-books3d --example render -- out/books3d
```

Dibuja escenas de prueba en PNG (libros quietos, inclinados, abriéndose,
levantados y cuadrículas de 12, 30 y 100) y mide el tiempo de cada cuadro.
Funciona sin placa de video con una GPU por software (lavapipe de Mesa en
Linux: `apt-get install mesa-vulkan-drivers`).

Los tests (`cargo test -p colophon-spike-books3d`) dibujan libros y
revisan píxeles: la portada sin cambios en reposo, el lomo al girar hacia
un lado, las hojas hacia el otro, la primera página con el libro abierto y
la sombra del lado opuesto a la luz. Sin ninguna GPU, se saltean.

## En la app

La app de Slint tiene una pestaña **3D** en Windows y Linux (Android
queda para más adelante). Slint dibuja la interfaz con wgpu y le presta a
la app su misma placa de video: antes de cada cuadro, los libros se dibujan
en una textura que la pantalla muestra como una imagen (dos texturas que se
turnan: una en pantalla mientras se dibuja la otra).

- Los primeros 12, 30 o 100 libros de la biblioteca, en una cuadrícula que
  ocupa el lugar disponible. Las portadas salen de las miniaturas de la app
  y caen en cascada.
- El libro bajo el puntero se levanta y se inclina hacia él; con "Inclinar
  todos", los demás también lo siguen un poco.
- Un clic abre el libro: viene al centro, crece y la tapa se abre. Si tiene
  texto, el lector crece desde las páginas abiertas, como una hoja que llena
  la ventana; al volver, la hoja se achica hasta las páginas, y el libro se
  cierra y vuelve a su lugar.
- Todo se mueve con resortes (un poco de rebote) y solo se dibuja mientras
  algo se mueve. Con "Reducir movimiento" no hay animaciones ni inclinación
  general.
- Arriba a la derecha: cuadros por segundo, el p95 del tiempo entre
  cuadros, lo que tarda en dibujar los libros y la memoria de video.

### Libros planos

Cuando el 3D no conviene, los mismos libros quedan planos, en la misma
cuadrícula, con una sombra suave. Los dibuja Slint, sin la placa de video
de la app: el de abajo del puntero se levanta un poco y su sombra se
agranda, y con un clic la portada se levanta y el lector crece desde ella
(al volver, el lector se achica y vuelve a ser la portada).
El subtítulo de la pestaña dice por qué están planos. Quedan planos:

- si Slint no consiguió wgpu (una computadora sin Vulkan ni Direct3D 12);
- con "Reducir movimiento" o con el ahorro de batería de la computadora: en
  Windows, el ahorro de energía (antes, ahorro de batería); en Linux, el
  perfil de energía "ahorro de energía", que avisa el portal de escritorio
  (XDG). La app se entera cuando cambia;
- si en Ajustes, "Libros en 3D", se eligió "Planos";
- en "Automático" (lo que viene elegido), si el 3D va lento: mientras los
  libros se mueven, la app junta 60 cuadros, y si el del medio tardó más de
  25 ms (menos de 40 fps), los acuesta. No vuelve sola al 3D: se elige
  "En 3D" en Ajustes.

Cada libro plano son dos dibujos, la sombra y la portada. La sombra del
lomo viene pintada en la imagen de la portada. Con cuatro dibujos por libro
(fondo, portada, lomo y sombra) los 100 libros planos iban a 33 fps en
lavapipe, más lentos que en 3D; con dos, a 55.

### Medidas

"Medir rendimiento" también mide los libros: con 12, 30 y 100, mueve el
puntero sobre ellos 4 segundos en 3D, y otros 4 con los libros planos,
pasando de libro en libro cada 90 ms. Después abre y cierra un libro 3D dos
veces, y dice qué haría "Automático" con la tanda de 100 libros. Mide en 3D
y planos sea cual sea el ajuste.

En una máquina sin placa de video (Linux con lavapipe, que dibuja con el
procesador, 4 núcleos, ventana de 1100×760, compilación de desarrollo):

| Libros | En 3D | Planos |
|-------:|------:|-------:|
| 12 | 36 fps | 58 fps |
| 30 | 38 fps | 58 fps |
| 100 | 33 fps | 55 fps |

Con 100 libros 3D usa 51 MB de memoria de video, y "Automático" los acuesta
(34 fps, menos de 40). Son números de una GPU por software: los de una
placa de video de verdad faltan.

## Pasar la página

`src/curl.rs` y `src/curl.wgsl` curvan la página al pasarla, como el
papel. Pasada una línea de doblez, la hoja se enrolla sobre un cilindro que
cruza la página. Lo que ya pasó por arriba queda dado vuelta, con la letra
apenas transparentada, y deja ver la página siguiente con una sombra suave.
Es una sola pasada que calcula cada píxel con dos texturas: la página que
se va y la que llega.

- Hacia adelante se levanta primero la esquina de abajo a la derecha, y el
  doblez se endereza mientras cruza.
- Hacia atrás es lo mismo al revés: la página anterior vuelve desde la
  izquierda.
- Los bordes se suavizan sin *multisampling*: cada píxel calcula cuánto lo
  cubre la hoja.

El ejemplo dibuja cinco momentos de una vuelta y uno hacia atrás en
`06-page-curl.png`, y mide cada cuadro. Con lavapipe tarda 15 ms con una
página de teléfono (1080×2100) y 8 ms con una de escritorio (900×1200).

En la app de Slint es la animación de página «Curvar» de Ajustes, en
Windows y Linux. Usa la misma placa de video que la interfaz, como los
libros: cuando llega la página nueva, las dos páginas suben a la GPU y,
durante 650 ms, cada cuadro dibuja la vuelta en una textura que el lector
muestra encima. Con "Reducir movimiento" la página cambia sin animación.
"Medir rendimiento" pasa 20 páginas así. Con lavapipe da 49 fps, con un
p95 de 26 ms.

Los tests de `tests/curl.rs` revisan que la vuelta empiece en la página que
se va y termine en la que llega. También que a mitad de camino se vean el
dorso de la hoja y la sombra, y que hacia atrás la página entre desde la
izquierda.
