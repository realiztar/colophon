# Colophon — brief del proyecto

> Copia textual del brief original (12/12/2026). Es la fuente de verdad de los requisitos;
> las decisiones y ajustes posteriores se registran en `docs/`.

Vamos a crear una aplicación de escritorio y Android, construida nativamente en Rust, llamada Colophon.

## 1. Qué es
Colophon es una app de biblioteca y lectura de libros digitales (ebooks) para teléfono y escritorio, parecida a Kindle pero abierta, personal y muy cuidada visualmente. El usuario importa sus propios libros (EPUB sin DRM), los organiza en una biblioteca, los lee con una experiencia de lectura excelente, y la app guarda su progreso, sus subrayados y sus estadísticas de lectura. Tiene IA integrada, conectada a servicios externos mediante API (el usuario pone su propia clave), para ayudar a entender, resumir y consultar lo que lee, buscar recomendaciones de libros, etc.

La prioridad es que dé gusto usarla: diseño Material You, animaciones fluidas y detalles pulidos. No quiero una app genérica; la diferencia frente a otras (Readest, Anx Reader, Moon+ Reader, etc.) tiene que ser la calidad de la experiencia visual y la integración de las estadísticas y la IA.

La app está orientada a lectores en inglés y en español (ver sección 4).

## 2. Plataformas y alcance
- Prioridad: Android, Windows y Linux.
- macOS e iOS solo si su desarrollo y distribución son gratuitos. Tené en cuenta que normalmente requieren una Mac para compilar y una cuenta de desarrollador de pago para publicar en iOS. Tratalos como fuera de alcance salvo que puedan hacerse sin costo; si es así, avisame exactamente qué costos o requisitos hay antes de dedicarles tiempo.
- Lo ideal es una sola base de código para todo.
- Mismo diseño y mismas funciones en móvil y escritorio, pero con interfaz adaptativa:
  - Teléfono: una columna con barra de navegación inferior.
  - Escritorio y tablet: barra lateral (navigation rail) y paneles laterales para notas e IA.

## 3. Diseño y experiencia visual
- Material 3 / Material You.
  - Color dinámico: en Android 12+ usar los colores del fondo de pantalla del sistema. En escritorio, usar el color de acento del sistema (Windows, y en Linux a través del portal XDG si está disponible) o un color semilla elegido por el usuario.
  - Dentro de un libro, opción de generar el tema a partir de la portada (extraer color dominante y armar el esquema de colores).
- Modo claro, oscuro y automático. Temas de lectura aparte: blanco, sepia, gris, oscuro, negro AMOLED.
- Animaciones cuidadas y con propósito, sin recargar:
  - transiciones compartidas entre la portada en la biblioteca y la pantalla del libro (hero),
  - animación al pasar de página (curl o slide, configurable, con opción "sin animación"),
  - animaciones en el progreso (barra, anillo, racha),
  - microinteracciones al subrayar y al terminar un libro,
  - respetar la opción de "reducir movimiento" del sistema.
- Tipografía de lectura de calidad: varias fuentes incluidas (serif, sans, una amigable para dislexia), tamaño, interlineado, márgenes y alineación ajustables.
- Estados vacíos, carga y errores bien diseñados (nada de pantallas en blanco).
- Interfaz en español (primero) e inglés. Preparada para internacionalización.
- En la biblioteca, los libros pueden tener animaciones 3D que simulen ser un libro de tapa dura:
  - cada libro se ve como un objeto con portada, lomo y páginas, con la portada real del archivo como textura;
  - inclinación o rotación suave al pasar el cursor, al tocar o con el giroscopio (en teléfono);
  - al abrirlo, la tapa se abre y la transición continúa hacia el lector (hero);
  - rendimiento: dibujar en 3D solo los libros visibles, reutilizar geometría (instancing) y mantener 60 fps; con muchos libros o en dispositivos lentos, degradar a una versión 2D con sombras;
  - desactivar el 3D si el usuario activa "reducir movimiento" o un modo de ahorro, y ofrecer una opción en ajustes para elegir entre vista 3D y vista plana.

## 4. Idiomas: inglés y español
La app debe tratar el inglés y el español como ciudadanos de primera clase.
- Interfaz: español e inglés, usando el idioma del sistema por defecto y con selector manual. Usar un sistema de localización apropiado para Rust (por ejemplo Fluent) con todos los textos externalizados.
- Libros: detectar el idioma de cada libro (metadatos del EPUB y, si faltan, detección automática) y aplicar las reglas correctas de ese idioma: separación de palabras con guiones (hyphenation), comillas tipográficas y signos de apertura del español (¿ ¡), orden alfabético correcto (la ñ, los acentos).
- Búsqueda: tolerante a acentos y mayúsculas (buscar "camion" encuentra "camión").
- Diccionario y traducción: definiciones y traducción entre inglés y español al seleccionar texto.
- IA: respondé en el idioma del usuario o en el que él elija; el idioma del libro y el idioma de la respuesta pueden ser distintos (por ejemplo, leer en inglés y pedir explicaciones en español).
- Lectura en voz alta: voces en inglés y español, eligiendo la voz según el idioma del libro.
- Opcional, para más adelante: modo de lectura bilingüe (ver la traducción de un párrafo junto al original) y guardar vocabulario nuevo para quienes aprenden idiomas.
- Formatos de fecha, número y duración según el idioma.

## 5. Funciones principales

### 5.1 Biblioteca
- Importar libros desde archivos locales (selector y arrastrar y soltar en escritorio), carpetas y compartiendo desde otras apps en Android.
- Formato principal: EPUB. Secundarios, en fases posteriores: PDF, TXT y, si es razonable, MOBI/AZW3 y CBZ.
- Lectura de metadatos y portada. Posibilidad de completar los metadatos desde fuentes online (Open Library o Google Books).
- Vistas en cuadrícula (con los libros 3D), estantería y lista. Orden por último leído, título, autor, progreso, fecha de agregado.
- Estantes y colecciones personalizadas, etiquetas, estado del libro (quiero leer / leyendo / terminado / abandonado).
- Búsqueda en toda la biblioteca.
- Sección "Continuar leyendo" destacada.
- Soporte de catálogos OPDS (Calibre-Web, Project Gutenberg, Standard Ebooks) para descargar libros legales y gratuitos, más adelante.

### 5.2 Lector
- Dos modos: paginado y scroll continuo.
- Tabla de contenidos, búsqueda dentro del libro, saltar a capítulo o porcentaje.
- Marcadores, subrayados en varios colores y notas.
- Al seleccionar texto: copiar, subrayar, nota, buscar definición, traducir, preguntar a la IA.
- Modo foco / inmersivo: tocar una vez oculta toda la interfaz.
- Brillo y temperatura de color desde el lector, bloqueo de orientación, mantener pantalla encendida.
- Gestos configurables (tocar los bordes, deslizar), atajos de teclado y rueda del mouse en escritorio.
- Lectura en voz alta (text-to-speech) con resaltado de la frase actual, velocidad y temporizador de apagado.

### 5.3 Progreso y estadísticas
- Guardar la posición exacta de lectura (usar CFI de EPUB para que sea estable aunque cambie la tipografía) y el progreso por libro y por capítulo.
- Registrar sesiones de lectura: inicio, fin, duración, avance logrado.
- Pantalla de estadísticas visualmente atractiva:
  - tiempo leído por día, semana, mes y año,
  - racha de días seguidos,
  - calendario tipo mapa de calor,
  - velocidad de lectura y tiempo estimado para terminar el libro o el capítulo,
  - libros terminados y meta anual configurable,
  - libros, autores, géneros e idiomas más leídos.
- Widgets de Android: libro actual con progreso y racha.
- Todo se calcula y guarda localmente y funciona sin internet.

### 5.4 IA integrada (vía API)
- El usuario configura su proveedor y su API key (modelo "trae tu propia clave"). Capa de abstracción para varios proveedores: Anthropic (Claude), OpenAI, Google (Gemini) y endpoints compatibles con OpenAI (incluidos modelos locales como Ollama o LM Studio). Las claves se guardan de forma segura (Keystore de Android, almacén seguro del sistema en escritorio) y nunca se sincronizan en texto plano.
- Funciones:
  - Explicar una palabra, frase o pasaje seleccionado.
  - Traducir un pasaje o una página.
  - Resumir el capítulo actual o "lo que llevo leído" SIN spoilers: el contexto enviado a la IA se limita al texto hasta la posición actual del lector.
  - Chat sobre el libro: preguntas con respuestas basadas en el texto (búsqueda semántica sobre el libro o selección de pasajes relevantes). Las respuestas deben poder citar el pasaje de origen y saltar a él.
  - "¿Quién es este personaje?" / recordatorio de la trama hasta el punto actual.
  - Generar fichas de estudio (flashcards) o un resumen de las notas a partir de los subrayados.
  - Recomendaciones de libros: a partir de la biblioteca, lo que el usuario terminó, abandonó o calificó, sus géneros e idiomas, y lo que pida ("algo corto de ciencia ficción en español", "parecido a X"). Las recomendaciones deben verificarse contra una fuente real (por ejemplo Open Library: que el libro exista, autor, año, portada) para evitar libros inventados, y la app debe indicar cuando no está segura. Nunca recomendar ni enlazar sitios de descarga pirata; solo fuentes legales.
- Respuestas en streaming, con botón para cancelar, copiar y guardar la respuesta como nota.
- Transparencia: mostrar qué texto se envía al proveedor. La IA solo se llama cuando el usuario lo pide; nada se envía en segundo plano. Aviso de privacidad la primera vez.
- Control de costos: mostrar una estimación o el uso de tokens, con límites configurables.
- La app debe funcionar completa sin IA configurada.

### 5.5 Sincronización y datos
- Funciona 100% offline y local primero.
- Sincronización opcional entre dispositivos de biblioteca, progreso, subrayados, notas, marcadores, estadísticas y ajustes. Opciones a evaluar: WebDAV, carpeta en Google Drive/Dropbox o un servidor propio simple. Para el progreso, resolver conflictos con la marca de tiempo más reciente.
- Exportar notas y subrayados a Markdown (compatible con Obsidian).
- Respaldo y restauración de la biblioteca y los datos.

### 5.6 Ajustes
Tema y color, fuentes, comportamiento del lector, gestos, idioma de la interfaz, idioma de la IA, vista 3D/plana, sincronización, proveedores de IA, privacidad, respaldo, acerca de.

## 6. Pantallas principales
1. Inicio / Biblioteca (con "Continuar leyendo").
2. Detalle del libro (portada 3D, metadatos, progreso, notas, acciones).
3. Lector (tabla de contenidos, búsqueda, ajustes de texto, notas y panel de IA).
4. Notas y subrayados (por libro y global).
5. Estadísticas.
6. Descubrir (recomendaciones con IA y catálogos OPDS).
7. Ajustes.

## 7. Tecnología: Rust nativo (decidir con una prueba técnica)
Quiero que toda la app sea Rust: interfaz, lógica y datos. Solo se acepta código específico de plataforma para lo imprescindible (en Android, a través de JNI: color dinámico del sistema, selector de archivos, almacenamiento seguro, voz del sistema). Si algo exige Kotlin o Java, decímelo y justificalo.

Las partes de mayor riesgo son estas tres, y quiero que las valides ANTES de construir la app completa:

1. Framework de interfaz en Rust que funcione bien en Android, Windows y Linux con una sola base de código. Candidatos a evaluar y comparar:
   - Dioxus con el renderizador nativo (Blitz + Vello + wgpu): interfaz con HTML/CSS dibujada directo en la GPU, sin WebView. Tiene soporte para Android, pero el renderizador nativo es experimental.
   - Slint: interfaz declarativa con estilo Material y soporte para Android.
   - Otros (Makepad, egui, iced, etc.) solo si ves una ventaja clara.
   - Un WebView con interfaz web (por ejemplo Tauri) no cumple "nativo en Rust"; usalo solo como último recurso y avisándome antes.
   No existe una librería oficial de componentes Material 3 para Rust: evaluá usar los componentes del framework, construir los propios, y usar un port de material-color-utilities para generar la paleta (verificar que esté mantenido).

2. Renderizado del EPUB de forma nativa. Parsear el EPUB con una librería de Rust (por ejemplo rbook o ebook-rs, que ofrece CFI y búsqueda de texto completo; verificá madurez y licencia). Luego hay que mostrar el contenido (XHTML + CSS) con paginación, fuentes del libro, imágenes e idioma. Opciones a probar:
   - A. Usar el motor HTML/CSS del propio framework (por ejemplo Blitz) y paginar por columnas o midiendo el layout.
   - B. Un motor de maquetación propio sobre bibliotecas de texto (por ejemplo parley o cosmic-text) con un subconjunto de HTML/CSS.
   - C. Como último recurso, un WebView con una librería de JavaScript (como foliate-js), avisándome que eso rompe el "nativo".
   Medir calidad de paginación, velocidad, estabilidad de la posición (CFI) y soporte de CSS.

3. Libros 3D en la biblioteca con buen rendimiento: prototipo con wgpu u otro método GPU, probado en un teléfono Android de gama media y en escritorio, con fallback a 2D.

Otros puntos técnicos:
- Base de datos local: SQLite (por ejemplo rusqlite o sqlx).
- Capa de IA desacoplada por una interfaz de proveedor (trait), con streaming.
- Estructura modular y limpia (dominio, datos, presentación) para añadir proveedores de IA y formatos sin reescribir.
- Si después de la prueba técnica concluís que una interfaz 100% Rust en Android no es viable o es demasiado frágil, decímelo con evidencia y proponé la alternativa más cercana, comparando costos y beneficios. No sigas adelante en silencio con algo que no funciona.

## 8. Modelo de datos (orientativo)
- Book: id, título, autor, idioma, ruta del archivo, portada, hash del archivo, fecha de agregado, estado.
- ReadingProgress: bookId, posición (CFI), porcentaje, última actualización.
- ReadingSession: bookId, inicio, fin, duración, progreso ganado.
- Annotation: bookId, tipo (subrayado/nota/marcador), rango (CFI), texto, color, nota, fecha.
- Collection / Tag y sus relaciones con Book.
- Recommendation / historial de IA opcional (local, borrable).
- Settings, y credenciales de proveedores guardadas aparte en almacenamiento seguro.

## 9. Requisitos no funcionales
- Rápida: abrir un libro en menos de un par de segundos; scroll y animaciones a 60 fps o más.
- Funciona offline.
- Privacidad: sin telemetría por defecto, sin cuentas obligatorias, datos locales.
- Accesibilidad: tamaños de fuente, contraste, lector de pantalla, reducir movimiento.
- Bien probada en la lógica central (progreso, sincronización, importación, CFI).

## 10. Legal y límites
- Solo soporta libros sin DRM: archivos propios del usuario y fuentes legales (dominio público, Standard Ebooks, Project Gutenberg, catálogos propios). No debe incluir ni promover formas de saltar DRM ni de descargar libros pirateados.
- No incluye tienda de libros propia.
- La app no trae libros con copyright incluidos.

## 11. Plan por fases
- Fase 0 (prueba técnica): elegir framework de UI, probar renderizado de EPUB en Android y Windows/Linux, probar color dinámico y el prototipo de libro 3D. Entregarme un informe con lo que funcionó y lo que no.
- Fase 1 (MVP): biblioteca local, importar EPUB, lector con ajustes de texto y temas, guardar progreso, marcadores y subrayados, tema Material You, interfaz en español e inglés, Android + Windows + Linux.
- Fase 2: estadísticas y sesiones de lectura, notas y exportación a Markdown, búsqueda, colecciones, animaciones pulidas y libros 3D.
- Fase 3: IA vía API (explicar, traducir, resumir sin spoilers, chat sobre el libro, recomendaciones), lectura en voz alta.
- Fase 4: sincronización, OPDS, widgets, PDF y otros formatos, y macOS/iOS si es gratis.

## 12. Cómo quiero que trabajes
- Antes de empezar, hacé las preguntas que necesites y mostrame tu plan de la Fase 0.
- Trabajá fase por fase. No implementes todo de golpe.
- Explicá brevemente las decisiones importantes de arquitectura y por qué las tomaste.
- Mantené el código limpio, modular y comentado donde no sea obvio.
- Si algo de este brief es inviable, ambiguo o conviene hacerlo distinto, avisame antes de continuar.
