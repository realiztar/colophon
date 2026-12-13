# Colophon — project brief

> Faithful English translation of the original brief (12/12/2026). It is the source of truth for the requirements;
> later decisions and adjustments are recorded in `docs/`.

We are going to build a desktop and Android application, built natively in Rust, called Colophon.

## 1. What it is
Colophon is a library and reading app for digital books (ebooks) for phone and desktop, similar to Kindle but open, personal and visually very polished. The user imports their own books (DRM-free EPUB), organizes them in a library, reads them with an excellent reading experience, and the app saves their progress, their highlights and their reading statistics. It has built-in AI, connected to external services through an API (the user provides their own key), to help understand, summarize and ask about what they read, find book recommendations, etc.

The priority is that it is a pleasure to use: Material You design, smooth animations and polished details. I don't want a generic app; what sets it apart from others (Readest, Anx Reader, Moon+ Reader, etc.) has to be the quality of the visual experience and the integration of the statistics and the AI.

The app is aimed at readers in English and in Spanish (see section 4).

## 2. Platforms and scope
- Priority: Android, Windows and Linux.
- macOS and iOS only if developing and distributing for them is free. Keep in mind that they normally require a Mac to compile and a paid developer account to publish on iOS. Treat them as out of scope unless they can be done at no cost; if so, tell me exactly what costs or requirements there are before spending time on them.
- Ideally, a single codebase for everything.
- Same design and same features on mobile and desktop, but with an adaptive interface:
  - Phone: one column with a bottom navigation bar.
  - Desktop and tablet: side bar (navigation rail) and side panels for notes and AI.

## 3. Design and visual experience
- Material 3 / Material You.
  - Dynamic color: on Android 12+ use the colors of the system wallpaper. On desktop, use the system accent color (Windows, and on Linux through the XDG portal if available) or a seed color chosen by the user.
  - Inside a book, an option to generate the theme from the cover (extract the dominant color and build the color scheme).
- Light, dark and automatic mode. Separate reading themes: white, sepia, gray, dark, AMOLED black.
- Careful, purposeful animations, without overdoing it:
  - shared transitions between the cover in the library and the book screen (hero),
  - page-turn animation (curl or slide, configurable, with a "no animation" option),
  - animations in the progress (bar, ring, streak),
  - micro-interactions when highlighting and when finishing a book,
  - respect the system's "reduce motion" option.
- Quality reading typography: several bundled fonts (serif, sans, one dyslexia-friendly), adjustable size, line spacing, margins and alignment.
- Well-designed empty, loading and error states (no blank screens).
- Interface in Spanish (first) and English. Ready for internationalization.
- In the library, books can have 3D animations that simulate a hardcover book:
  - each book looks like an object with a cover, spine and pages, with the file's real cover as the texture;
  - gentle tilt or rotation on hover, on touch or with the gyroscope (on phone);
  - when opened, the cover opens and the transition continues into the reader (hero);
  - performance: draw in 3D only the visible books, reuse geometry (instancing) and keep 60 fps; with many books or on slow devices, degrade to a 2D version with shadows;
  - turn off 3D if the user turns on "reduce motion" or a power-saving mode, and offer a setting to choose between 3D view and flat view.

## 4. Languages: English and Spanish
The app must treat English and Spanish as first-class citizens.
- Interface: Spanish and English, using the system language by default and with a manual selector. Use a localization system suited to Rust (for example Fluent) with all texts externalized.
- Books: detect the language of each book (EPUB metadata and, if missing, automatic detection) and apply the correct rules for that language: hyphenation, typographic quotes and Spanish opening marks (¿ ¡), correct alphabetical order (ñ, accents).
- Search: insensitive to accents and case (searching "camion" finds "camión").
- Dictionary and translation: definitions and translation between English and Spanish when selecting text.
- AI: answer in the user's language or in the one they choose; the language of the book and the language of the answer can be different (for example, reading in English and asking for explanations in Spanish).
- Read aloud: English and Spanish voices, choosing the voice according to the language of the book.
- Optional, for later: bilingual reading mode (see the translation of a paragraph next to the original) and saving new vocabulary for language learners.
- Date, number and duration formats according to the language.

## 5. Main features

### 5.1 Library
- Import books from local files (picker and drag and drop on desktop), folders, and by sharing from other apps on Android.
- Main format: EPUB. Secondary, in later phases: PDF, TXT and, if reasonable, MOBI/AZW3 and CBZ.
- Reading of metadata and cover. Option to complete the metadata from online sources (Open Library or Google Books).
- Grid view (with the 3D books), bookshelf view and list view. Sort by last read, title, author, progress, date added.
- Custom shelves and collections, tags, book status (want to read / reading / finished / abandoned).
- Search across the whole library.
- A prominent "Continue reading" section.
- Support for OPDS catalogs (Calibre-Web, Project Gutenberg, Standard Ebooks) to download legal, free books, later on.

### 5.2 Reader
- Two modes: paginated and continuous scroll.
- Table of contents, search within the book, jump to chapter or percentage.
- Bookmarks, highlights in several colors, and notes.
- When selecting text: copy, highlight, note, look up definition, translate, ask the AI.
- Focus / immersive mode: a single tap hides the whole interface.
- Brightness and color temperature from the reader, orientation lock, keep screen on.
- Configurable gestures (tap the edges, swipe), keyboard shortcuts and mouse wheel on desktop.
- Read aloud (text-to-speech) with highlighting of the current sentence, speed and sleep timer.

### 5.3 Progress and statistics
- Save the exact reading position (use EPUB CFI so it stays stable even if the typography changes) and the progress per book and per chapter.
- Record reading sessions: start, end, duration, progress made.
- A visually attractive statistics screen:
  - time read per day, week, month and year,
  - streak of consecutive days,
  - heat-map calendar,
  - reading speed and estimated time to finish the book or the chapter,
  - books finished and a configurable yearly goal,
  - most-read books, authors, genres and languages.
- Android widgets: current book with progress and streak.
- Everything is computed and stored locally and works without internet.

### 5.4 Built-in AI (via API)
- The user configures their provider and their API key ("bring your own key" model). Abstraction layer for several providers: Anthropic (Claude), OpenAI, Google (Gemini) and OpenAI-compatible endpoints (including local models such as Ollama or LM Studio). Keys are stored securely (Android Keystore, the system's secure store on desktop) and are never synced in plain text.
- Features:
  - Explain a selected word, phrase or passage.
  - Translate a passage or a page.
  - Summarize the current chapter or "what I've read so far" WITHOUT spoilers: the context sent to the AI is limited to the text up to the reader's current position.
  - Chat about the book: questions with answers based on the text (semantic search over the book or selection of relevant passages). Answers must be able to cite the source passage and jump to it.
  - "Who is this character?" / plot recap up to the current point.
  - Generate study cards (flashcards) or a summary of the notes from the highlights.
  - Book recommendations: based on the library, what the user finished, abandoned or rated, their genres and languages, and what they ask for ("something short, science fiction, in Spanish", "similar to X"). Recommendations must be checked against a real source (for example Open Library: that the book exists, author, year, cover) to avoid made-up books, and the app must say when it is not sure. Never recommend or link to pirate download sites; only legal sources.
- Streaming answers, with a button to cancel, copy, and save the answer as a note.
- Transparency: show what text is sent to the provider. The AI is only called when the user asks for it; nothing is sent in the background. Privacy notice the first time.
- Cost control: show an estimate or the token usage, with configurable limits.
- The app must work fully without AI configured.

### 5.5 Sync and data
- Works 100% offline and local-first.
- Optional sync across devices of the library, progress, highlights, notes, bookmarks, statistics and settings. Options to evaluate: WebDAV, a folder in Google Drive/Dropbox, or a simple self-hosted server. For progress, resolve conflicts with the most recent timestamp.
- Export notes and highlights to Markdown (compatible with Obsidian).
- Backup and restore of the library and the data.

### 5.6 Settings
Theme and color, fonts, reader behavior, gestures, interface language, AI language, 3D/flat view, sync, AI providers, privacy, backup, about.

## 6. Main screens
1. Home / Library (with "Continue reading").
2. Book detail (3D cover, metadata, progress, notes, actions).
3. Reader (table of contents, search, text settings, notes and AI panel).
4. Notes and highlights (per book and global).
5. Statistics.
6. Discover (AI recommendations and OPDS catalogs).
7. Settings.

## 7. Technology: native Rust (decide with a technical spike)
I want the whole app to be Rust: interface, logic and data. Platform-specific code is only accepted for what is essential (on Android, through JNI: system dynamic color, file picker, secure storage, system voice). If something requires Kotlin or Java, tell me and justify it.

The highest-risk parts are these three, and I want you to validate them BEFORE building the full app:

1. A Rust UI framework that works well on Android, Windows and Linux with a single codebase. Candidates to evaluate and compare:
   - Dioxus with the native renderer (Blitz + Vello + wgpu): an HTML/CSS interface drawn directly on the GPU, without a WebView. It supports Android, but the native renderer is experimental.
   - Slint: declarative interface with a Material style and Android support.
   - Others (Makepad, egui, iced, etc.) only if you see a clear advantage.
   - A WebView with a web interface (for example Tauri) does not meet "native in Rust"; use it only as a last resort and tell me first.
   There is no official Material 3 component library for Rust: evaluate using the framework's components, building our own, and using a port of material-color-utilities to generate the palette (check that it is maintained).

2. Rendering the EPUB natively. Parse the EPUB with a Rust library (for example rbook or ebook-rs, which offers CFI and full-text search; check maturity and license). Then the content (XHTML + CSS) has to be displayed with pagination, the book's fonts, images and language. Options to try:
   - A. Use the framework's own HTML/CSS engine (for example Blitz) and paginate with columns or by measuring the layout.
   - B. A custom layout engine on top of text libraries (for example parley or cosmic-text) with a subset of HTML/CSS.
   - C. As a last resort, a WebView with a JavaScript library (such as foliate-js), telling me that this breaks the "native" requirement.
   Measure pagination quality, speed, position stability (CFI) and CSS support.

3. 3D books in the library with good performance: a prototype with wgpu or another GPU method, tested on a mid-range Android phone and on desktop, with a 2D fallback.

Other technical points:
- Local database: SQLite (for example rusqlite or sqlx).
- AI layer decoupled through a provider interface (trait), with streaming.
- Clean, modular structure (domain, data, presentation) so AI providers and formats can be added without rewriting.
- If after the technical spike you conclude that a 100% Rust interface on Android is not viable or is too fragile, tell me with evidence and propose the closest alternative, comparing costs and benefits. Do not silently go ahead with something that doesn't work.

## 8. Data model (indicative)
- Book: id, title, author, language, file path, cover, file hash, date added, status.
- ReadingProgress: bookId, position (CFI), percentage, last updated.
- ReadingSession: bookId, start, end, duration, progress gained.
- Annotation: bookId, type (highlight/note/bookmark), range (CFI), text, color, note, date.
- Collection / Tag and their relations with Book.
- Recommendation / optional AI history (local, deletable).
- Settings, and provider credentials stored separately in secure storage.

## 9. Non-functional requirements
- Fast: open a book in under a couple of seconds; scrolling and animations at 60 fps or more.
- Works offline.
- Privacy: no telemetry by default, no mandatory accounts, local data.
- Accessibility: font sizes, contrast, screen reader, reduce motion.
- Well tested in the core logic (progress, sync, import, CFI).

## 10. Legal and limits
- Only supports DRM-free books: the user's own files and legal sources (public domain, Standard Ebooks, Project Gutenberg, own catalogs). It must not include or promote ways to bypass DRM or to download pirated books.
- It does not include its own bookstore.
- The app does not ship with copyrighted books.

## 11. Phased plan
- Phase 0 (technical spike): choose the UI framework, test EPUB rendering on Android and Windows/Linux, test dynamic color and the 3D book prototype. Give me a report on what worked and what didn't.
- Phase 1 (MVP): local library, EPUB import, reader with text settings and themes, save progress, bookmarks and highlights, Material You theme, interface in Spanish and English, Android + Windows + Linux.
- Phase 2: statistics and reading sessions, notes and export to Markdown, search, collections, polished animations and 3D books.
- Phase 3: AI via API (explain, translate, spoiler-free summary, chat about the book, recommendations), read aloud.
- Phase 4: sync, OPDS, widgets, PDF and other formats, and macOS/iOS if free.

## 12. How I want you to work
- Before starting, ask the questions you need and show me your Phase 0 plan.
- Work phase by phase. Don't implement everything at once.
- Briefly explain the important architecture decisions and why you made them.
- Keep the code clean, modular and commented where it isn't obvious.
- If anything in this brief is unfeasible, ambiguous or better done differently, tell me before continuing.
