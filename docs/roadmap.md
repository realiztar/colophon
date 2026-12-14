# Roadmap

Where Colophon stands on each thing it should do, and what comes next. **Done** works in the app today. **Partly** works with limits, which are noted. **Planned** is not built yet.

Colophon reads DRM-free books only. It never bypasses a protection, never links to pirate download sites, and ships no books under copyright.

## Reading

| Feature | Status | Notes |
| --- | --- | --- |
| Highlights in colors | Done | Five colors, or an underline. |
| Notes on a passage | Done | Kept with the highlight; listed in the notes panel. |
| Selecting and copying text | Done | In EPUBs and in PDFs that have text. |
| Exporting notes | Done | Markdown, JSON and plain text. |
| Footnotes in a popup | Done | Notes and references open over the page. |
| Offline dictionary | Done | Installed StarDict dictionaries, read from the device. |
| Wikipedia and Wiktionary | Done | Only when you ask for a word. |
| Translation | Done | Through the assistant, with your own key; nothing is sent unless you ask. |
| History | Done | The places you jumped from, to go back. |
| Settings for each book | Done | A book can keep its own look. |
| Margins, indents and spacing | Done | Line spacing, paragraph spacing, indents, margins and line length. |
| Brightness | Done | Its own control in the reader; on Android it sets the screen's brightness. |
| Zooming into pictures | Done | |
| A list of pictures and tables | Done | Pictures, figures, tables and equations of the book. |
| Search options | Done | Whole words and match case, across the whole book. |
| Full screen | Done | |
| Reading timer | Done | Says when the time is up, and stops the voice. |
| Tap zones | Done | Which side of the page turns forward, or no taps. |
| Orientation lock | Done | On Android. |
| Continuous vertical scrolling | Planned | Pages turn today; a scrolling mode is next. |
| Custom keyboard shortcuts | Planned | The usual keys work; changing them is planned. |
| Importing your own fonts | Planned | |

## EPUB

| Feature | Status | Notes |
| --- | --- | --- |
| EPUB 2 and EPUB 3 | Done | Laid out by Colophon's own engine (Blitz, with Firefox's CSS engine). |
| Advanced CSS, ligatures, SVG, tables | Done | What the layout engine supports; complex tables are laid out, not split across pages yet. |
| Fonts inside the book | Partly | Used where the engine loads them; not checked on every book yet. |
| Hyphenation in many languages | Done | Every language with hyphenation patterns, from the book's own language tags. |
| Page lists and landmarks | Done | The printed edition's pages and the book's landmarks are listed, to jump to. |
| Notes and references | Done | |
| Right-to-left books | Partly | Detected; text direction follows the book's CSS, page order does not flip yet. |
| Fixed layout (FXL) | Partly | Detected; laid out like other books for now. |
| Vertical writing (CJK) | Planned | Detected and reported. |
| Ruby | Partly | Detected; drawn by the layout engine where it can. |
| MathML | Partly | Equations are drawn, in the theme's text color, with the Libertinus Math font; long ones do not break across lines yet. |
| Audio and video | Planned | Detected; listed in the book's media. |
| Media overlays (SMIL) | Planned | Read by the EPUB library; playing them with the text is next. |
| Scripts, isolated | Not planned yet | Scripts never run. |

## Formats

| Format | Status | Notes |
| --- | --- | --- |
| EPUB | Done | |
| PDF | Done | See below. |
| MOBI, AZW3 (DRM-free) | Done | Converted to EPUB on the way in. |
| FB2, TXT, Markdown, HTML, DOCX, ODT, RTF | Done | Converted to EPUB on the way in. |
| CBZ, CBR, CB7, CBT | Done | See comics below. |
| M4B, MP3, M4A, Ogg, Opus, FLAC, WAV | Done | See audio below. |
| DjVu | Done | Shown as pages, like a PDF, with search and text selection where it has hidden text. A document in several files is kept as one. |

## DRM

| Feature | Status | Notes |
| --- | --- | --- |
| Books with DRM | Detected | Colophon says which lock a book has (Adobe, Readium LCP, Apple, Kindle, and locked PDFs) and which authorized app opens it. It never removes a lock. |
| Social DRM (watermarks) | Done | Watermarked books are ordinary DRM-free files and open as any other. Showing the watermark's details is planned. |
| Readium LCP | Planned, long term | Opening LCP books needs a license and certificate from EDRLab, the body that runs LCP. Until then they are detected and explained. |

## PDF

| Feature | Status | Notes |
| --- | --- | --- |
| Fit, zoom, two pages, thumbnails, rotation | Done | |
| Search and text selection | Done | In PDFs and DjVu books that have text. |
| Trimming margins | Done | |
| Highlights and notes on PDFs | Done | Five colors and a note, listed by page and exported with the others. DjVu books with text too. |
| OCR for scanned PDFs | Planned | |
| Password-protected PDFs | Done | Colophon asks for it and can keep it in the system's safe for that book. |

## Comics and manga

| Feature | Status | Notes |
| --- | --- | --- |
| Left to right and right to left | Done | Manga that say so open right to left. |
| One or two pages, double-page spreads | Done | Spreads are found and shown whole. |
| Long strip (webtoons) | Done | |
| Panel by panel | Done | |
| Zoom, trimming margins, pages ahead of time | Done | |
| Organizing by volume, series and chapter | Partly | The series and number come from ComicInfo; a series view is planned. |

## Audio and reading aloud

| Feature | Status | Notes |
| --- | --- | --- |
| Reading aloud with the system's voices | Done | Speech Dispatcher on Linux, the Windows voices, Android's text to speech. |
| Language of the voice | Done | From the book's language, else detected from the text. |
| Sentence highlighted as it is read, pages turning | Done | |
| Pace | Done | 0.8x to 2x for the voice. |
| Local voice engines and voices from a service | Done | Settings > Reading: the device's voices, Piper (a downloaded voice, on the desktop) or an OpenAI-compatible service with your own key, kept in the system's safe. |
| Pitch and voice choice | Done | Any of the system's voices, or Automatic by the book's language; lower, normal or higher pitch. |
| Audiobooks: M4B, MP3, M4A, Ogg | Done | A file, or a folder of tracks. |
| Chapters, bookmarks, speed, sleep timer | Done | Speed 0.75x to 3x, kept between books. |
| Playing in the background, media controls | Done | A mini player while you browse; the system's media controls (MPRIS on Linux, the media overlay on Windows, the notification on Android) with a foreground service on Android. Tested on Linux; Windows and Android are built but not yet tried on a device. |
| EPUBs with synchronized audio | Planned | See media overlays. |
