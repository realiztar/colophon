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
| Continuous vertical scrolling | Done | A reading setting: chapters run on as one column, scrolled by wheel, keys or finger with momentum. The place kept is the line at the top; contents, search, bookmarks, highlights and reading aloud all work. Fixed-layout books keep their pages. |
| Custom keyboard shortcuts | Done | Settings > Reading lists the keys of the reader, the page viewer and the audiobook player. Click an action and press a key to change it; a key two actions share is shown, and Reset brings the usual keys back. Not on Android. |
| Importing your own fonts | Done | "Add a font…", in the text panel and in Settings, takes TrueType, OpenType, WOFF and WOFF2. Colophon keeps a copy in its data folder, offers it in the font list, and a book's CSS finds it by name. Fonts can be removed. Colophon ships none. |

## EPUB

| Feature | Status | Notes |
| --- | --- | --- |
| EPUB 2 and EPUB 3 | Done | Laid out by Colophon's own engine (Blitz, with Firefox's CSS engine). |
| Advanced CSS, ligatures, SVG, tables | Done | What the layout engine supports; complex tables are laid out, not split across pages yet. |
| Fonts inside the book | Partly | Used where the engine loads them; not checked on every book yet. |
| Hyphenation in many languages | Done | Every language with hyphenation patterns, from the book's own language tags. |
| Page lists and landmarks | Done | The printed edition's pages and the book's landmarks are listed, to jump to. |
| Notes and references | Done | |
| Right-to-left books | Done | Page order, page turns, two-page spreads, the arrow keys and the scrubber all run right to left. |
| Fixed layout (FXL) | Partly | Each document is one page at its own size, scaled to fit; spreads follow the book's `rendition:spread` and `page-spread` hints; text settings do not apply. The zoom tool enlarges the rendered page or spread and supports dragging. Detail is limited by the rendered resolution. |
| Vertical writing (CJK) | Partly | Shown horizontally, with the book's horizontal style when it has one, and the reader is told. True vertical layout needs work in the layout engine. |
| Ruby | Partly | Detected; drawn by the layout engine where it can. |
| MathML | Partly | Equations are drawn, in the theme's text color, with the Libertinus Math font; display equations wrap at selected outer operators on reflowable pages. Nested and inline expressions stay together. |
| Audio and video | Done | Audio plays in a small player on the page; videos show their poster and open in the system's player (only known video types). Files on the web are never fetched. |
| Media overlays (SMIL) | Done | Read along with the book's narration: the text is marked as it is heard, pages turn, a tap starts from that sentence. |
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
| Social DRM (watermarks) | Done | Watermarked books are ordinary DRM-free files and open as any other. A book's page shows what its watermark says under "Watermarked copy": the service, buyer, email, date, order and the files that carry it. Colophon never removes a watermark. |
| Readium LCP | Planned, long term | Opening LCP books needs a license and certificate from EDRLab, the body that runs LCP. Until then they are detected and explained. |

## PDF

| Feature | Status | Notes |
| --- | --- | --- |
| Fit, zoom, two pages, thumbnails, rotation | Done | |
| Search and text selection | Done | In PDFs and DjVu books that have text. |
| Trimming margins | Done | |
| Highlights and notes on PDFs | Done | Five colors and a note, listed by page and exported with the others. DjVu books with text too. |
| OCR for scanned PDFs and DjVu | Done | Pages without text can be recognized when you ask (this page or all pages, and it can be stopped). The reading models (11.6 MB, from the ocrs project) download once, after you agree, and stay on the device. Recognized pages have search, selection, copy, highlights and notes. Latin letters only, and accented letters often come out as "?"; search allows for it. On desktop, an optional local Tesseract installation can read accents with the appropriate language data. |
| Password-protected PDFs | Done | Colophon asks for it and can keep it in the system's safe for that book. |

## Comics and manga

| Feature | Status | Notes |
| --- | --- | --- |
| Left to right and right to left | Done | Manga that say so open right to left. |
| One or two pages, double-page spreads | Done | Spreads are found and shown whole. |
| Long strip (webtoons) | Done | |
| Panel by panel | Done | |
| Zoom, trimming margins, pages ahead of time | Done | |
| Organizing by volume, series and chapter | Done | Comics of a series stack into one card with its issue count and how many are read. The series page lists issues by volume and number, with progress and Continue, and the end of an issue offers the next one. |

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
| EPUBs with synchronized audio | Done | Offered beside the voice when reading aloud; pace, previous and next sentence, and the place is kept. |
