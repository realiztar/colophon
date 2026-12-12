# Colophon

Biblioteca y lector de libros digitales (EPUB sin DRM) para Android, Windows y Linux, escrito en Rust: Material You, estadísticas de lectura e IA opcional con tu propia clave.

**Estado:** Fase 0 (prueba técnica). El experimento A, sobre el motor de libros, ya tiene resultados. Falta medirlo en un teléfono.

- [Brief del proyecto](docs/brief.md)
- [Plan de la Fase 0](docs/fase-0/plan.md)
- [Checkpoint 1: el motor de libros](docs/fase-0/checkpoint-1.md)
- [Prueba A5: fidelidad y estabilidad de posiciones](docs/fase-0/a5-fidelidad.md)

## Código

- `crates/colophon-epub`: lee EPUB (metadatos, spine, recursos, idioma) y maneja posiciones EPUB CFI.
- `crates/colophon-layout`: maqueta capítulos con Blitz, pagina, separa en sílabas (español e inglés) y dibuja páginas.
- `spikes/reader`: app de prueba para escritorio y Android, con medición incluida ([cómo usarla](spikes/reader/README.md)).
- `tools/`: corpus de prueba, pruebas de fidelidad, APK y paquetes de escritorio.
