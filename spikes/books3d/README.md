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
