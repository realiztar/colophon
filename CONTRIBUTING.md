# Cómo colaborar con Colophon

Gracias por querer ayudar. Colophon todavía está en su Fase 0, una prueba técnica, así que el código cambia rápido y muchas piezas son experimentos. Las ideas y los reportes de errores valen tanto como el código.

Podés escribir en español o en inglés.

## Reportar un error o proponer una idea

Abrí un [issue](https://github.com/realiztar/colophon/issues/new/choose) y elegí la plantilla que corresponda. Para un error, contá qué pasó, qué esperabas y en qué equipo (sistema, versión de Colophon). Una captura ayuda mucho.

Para un problema de seguridad, no abras un issue público: usá **Report a vulnerability** en la pestaña **Security** del repositorio, que llega en privado.

## Antes de mandar código

Para cambios grandes, abrí primero un issue y charlemos la idea. Así nadie pierde tiempo en algo que no encaja con el [brief](docs/brief.md) o con la [dirección de diseño](docs/diseno.md).

Al mandar un cambio, revisá que pasen estas comprobaciones:

```bash
cargo fmt --all
```

```bash
cargo clippy --workspace --all-targets -- -D warnings
```

```bash
cargo test --workspace
```

## Cómo escribimos

- **Código y comentarios en inglés.** La documentación, en español.
- **Nada de `unsafe`.** El proyecto lo prohíbe en todo el workspace.
- **Comentarios que explican el porqué**, no lo que el código ya dice.
- **Textos de la interfaz traducidos.** Todo texto nuevo va en español y en inglés.
- **Diseño:** seguí [`docs/diseno.md`](docs/diseno.md). Nada de degradés, brillos ni emojis; las animaciones respetan la opción de reducir movimiento.

## Lo que Colophon no va a hacer

Para que nadie se lleve una sorpresa, hay cosas que no se aceptan:

- Saltear DRM o ayudar a hacerlo.
- Enlazar o recomendar sitios de descargas piratas. Solo fuentes legales.
- Incluir libros con copyright en el repositorio o en la app.
- Telemetría, analíticas o cuentas obligatorias.
- Enviar datos a una IA sin que la persona lo pida.

## Licencia

Al mandar un cambio aceptás que se publique bajo la misma licencia del proyecto, la [GPL-3.0 o posterior](LICENSE).
