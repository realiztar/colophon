# Diseño de Colophon

La dirección visual que aprobaste a partir de la maqueta de Inicio, y cómo
está hecha en la app de prueba en Slint (`spikes/ui-slint/ui`).

## Idea

Una lámpara de lectura sobre papel: oscuro cálido, un solo acento (el ámbar
de la cinta marcapáginas) y las portadas como fuente de color. Movimiento
suave y con propósito, como en Sosu Music: las pantallas entran subiendo
apenas, los números cuentan, las barras crecen y el color de una portada
tiñe la tarjeta que la muestra.

## Colores

| Uso | Oscuro | Claro |
| --- | --- | --- |
| Fondo de la ventana | `#12110f` | `#e9e3d8` |
| Panel de contenido | `#181715` | `#f6f2ea` |
| Tarjetas | `#1f1d1a` | `#efe9de` |
| Elevado, selección | `#292622` | `#e5ddcf` |
| Texto | `#efe9de` | `#1f1c17` |
| Texto secundario | `#aaa398` | `#5a5349` |
| Texto terciario | `#8a847a` | `#7a7266` |
| Acento (la cinta) | `#e3a857` | `#9a6418` |

Colophon arranca en oscuro; en Ajustes se puede elegir claro o automático.
Con «Color del sistema» activado, el acento pasa a ser el del sistema. Los
tokens viven en `ui/theme.slint` (global `Theme`); el resto de las pantallas
los usan a través de `Theme.s`.

## Tipografía

- Instrument Sans (400, 500, 600) para la interfaz.
- Instrument Serif para títulos, el nombre de la app y los números grandes.

Las dos tienen licencia OFL y están en `assets/fonts` con su licencia.

## La marca

La cinta marcapáginas con la punta en V. Aparece en el ícono, en el intro,
en el indicador de carga, en el progreso de la tarjeta «Continuar leyendo»
y colgando de las portadas de los libros empezados: cuanto más avanzado,
más larga.

## Movimiento

- Curva: `cubic-bezier(0.22, 1, 0.36, 1)`, arranque rápido y llegada suave.
- Duraciones: 150 ms para lo chico (hover, interruptores), 300 ms para lo
  que se mueve en una pantalla, 450 ms o más para lo que cambia la pantalla
  entera, 900 ms para que un color tiña otro.
- Cambio de sección: la pantalla nueva aparece y sube 10 px en 320 ms.
- La selección del menú lateral se desliza al lugar elegido.
- El detalle de un libro entra desde la derecha en el panel lateral, o
  vuela desde la portada cuando ocupa toda la pantalla.
- «Esta semana»: el total cuenta desde cero y las barras crecen una tras
  otra cada vez que aparece Inicio.
- Sin brillos, degradados ni emojis.
- «Reducir movimiento» (en Ajustes o pedido por el sistema) apaga todo esto
  y el intro.

## Intro y carga

Al abrir la app, unos dos segundos: cae la cinta, el nombre sube letra por
letra, la cinta se retira y el nombre vuela a su lugar en el menú lateral
mientras la app aparece detrás. En pantallas angostas el nombre se
desvanece en su lugar.

Mientras algo carga (las portadas la primera vez, la primera página de un
libro) una cinta chica cae, se queda y vuelve a subir, en un ciclo de
1,3 s.

## Disposición

- Ventanas anchas (960 px o más): menú lateral con el nombre, Inicio,
  Biblioteca, Estante 3D y Mediciones, los libros que estás leyendo y
  Ajustes abajo. El contenido va en un panel redondeado.
- Ventanas medianas (600 a 960 px): una columna de íconos con su nombre.
- Teléfonos: barra de navegación abajo.
- La biblioteca muestra el detalle al costado de la grilla desde 1180 px.

## Inicio

- Saludo según la hora y el nombre que pongas en Ajustes.
- «Continuar leyendo»: el último libro que abriste, teñido con el color de
  su portada, con el progreso, «Continuar» (abre el libro creciendo desde
  la portada) y «Ver el libro».
- «También estás leyendo»: los demás libros empezados.
- «Esta semana»: minutos leídos por día, comparados con la semana pasada,
  y la racha de días seguidos.

El tiempo de lectura se guarda solo en el dispositivo, en un archivo de
texto en la carpeta de caché de la app (`reading-journal.txt`): minutos por
día, en qué parte va cada libro y cuál fue el último. Cuenta mientras el
lector está abierto y pasan páginas; una pausa de más de cinco minutos
cuenta como cinco.
