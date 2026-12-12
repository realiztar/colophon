# Colophon

Biblioteca y lector de libros digitales (EPUB sin DRM) para Android, Windows y Linux, escrito en Rust: Material You, estadísticas de lectura e IA opcional con tu propia clave.

**Estado:** Fase 0 (prueba técnica). Ya tienen resultados el experimento A (el motor de libros), el B (la interfaz: Slint frente a Dioxus Native; recomiendo Slint) y el C (el color dinámico). Falta medirlos en un teléfono. Siguen los experimentos D (libros en 3D) y E (el puente con Android).

- [Brief del proyecto](docs/brief.md)
- [Plan de la Fase 0](docs/fase-0/plan.md)
- [Checkpoint 1: el motor de libros](docs/fase-0/checkpoint-1.md)
- [Prueba A5: fidelidad y estabilidad de posiciones](docs/fase-0/a5-fidelidad.md)
- [Checkpoint 2: la interfaz y el color dinámico](docs/fase-0/checkpoint-2.md)

## Código

- `crates/colophon-epub`: lee EPUB (metadatos, spine, recursos, idioma) y maneja posiciones EPUB CFI.
- `crates/colophon-layout`: maqueta capítulos con Blitz, pagina, separa en sílabas (español e inglés) y dibuja páginas.
- `crates/colophon-theme`: esquemas de color Material 3, temas de lectura y colores desde la portada.
- `spikes/reader`: app de prueba para escritorio y Android, con medición incluida ([cómo usarla](spikes/reader/README.md)).
- `spikes/ui-slint` y `spikes/ui-dioxus`: la app de prueba del experimento B, hecha con cada framework; `spikes/ui-common` es lo que comparten.
- `tools/`: corpus de prueba, pruebas de fidelidad, APK y paquetes de escritorio.
