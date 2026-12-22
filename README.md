<p align="center">
  <img src="assets/brand/banner.png" alt="Colophon: your library and ebook reader. Open, local and made with care." width="100%">
</p>

<p align="center">
  <img alt="GPL-3.0 license" src="https://img.shields.io/badge/license-GPL--3.0-e3a857?style=flat-square&labelColor=1f1d1a">
  <img alt="Android, Windows and Linux" src="https://img.shields.io/badge/Android%20·%20Windows%20·%20Linux-292622?style=flat-square">
  <img alt="Made with Rust" src="https://img.shields.io/badge/Rust-292622?style=flat-square&logo=rust&logoColor=efe9de">
  <img alt="Status: ALPHA" src="https://img.shields.io/badge/status-ALPHA-aaa398?style=flat-square&labelColor=1f1d1a">
</p>

**Colophon** is an ebook library and reader for Android, Windows and Linux. It is made so that reading on a screen feels calm and cared for: good typography, smooth motion, colors that follow your system, and a library you can use offline.

It reads DRM-free EPUB, PDF, comics and manga and a dozen other formats, reads aloud, and plays audiobooks. You can read your own books without an account. Connect and other online features are optional.

> [!NOTE]
> Colophon is in ALPHA. Many features are still in development. Connect registration is closed, and Android sign-in and sync still need testing on physical devices. The screenshots use public-domain books and test accounts.

<p align="center">
  <img src="docs/images/home.png" alt="Colophon's Home on desktop: the book you are reading with its chapter and time left, your week, your streak and the books you have finished." width="100%">
</p>

<table>
  <tr>
    <td width="68%"><img src="docs/images/library.png" alt="The library with its search, filters, collections and tags, and a book's card open beside the covers."></td>
    <td width="32%"><img src="docs/images/phone-home.png" alt="Home on a phone."></td>
  </tr>
  <tr>
    <td align="center"><sub>The library, with a book's card beside it</sub></td>
    <td align="center"><sub>Home on a phone</sub></td>
  </tr>
</table>

## What it does

### Today

- **Your library**: add books with **Add books**, by dropping files or folders onto the window, or with "Open with Colophon". Colophon keeps a copy, so a book stays readable wherever the original goes, and never adds the same book twice.
- **Formats**: EPUB; PDF; DjVu; comics and manga in CBZ, CBR, CB7 and CBT; MOBI and AZW3 without DRM, FB2, DOCX, ODT, RTF, Markdown, HTML and plain text, which become EPUB on the way in; and audiobooks in M4B, MP3, M4A, Ogg, Opus, FLAC and WAV, one file or a folder of tracks.
- **Home**: the book you are reading, tinted with its cover's colors, with the chapter you are in, the time left and a button to pick up exactly where you left off. Below it: the books you have finished and, with Connect, your week of reading and your streak; the other books you have started; the ones you added last; your collections; what your friends are doing; your favorites; and a way into Discover.
- **Library**: a cover grid that adapts to the window, each book's progress marked by a ribbon. Search by title or author, filter by **In progress**, **Not started**, **Finished** or **Favorites**, and sort by last added, last read, title, author or progress. Group books in **collections** (a saga, a course, the summer's reading) and give them **tags** of your own that cut across collections; filter by one or several. On a wide window, a book's card stands beside the grid with its description, progress and actions.
- **Everything in one menu**: right-click a book (or use its ⋯ button) to continue reading, open its page, edit its details, change its cover, mark it as a favorite, put it in a collection, tag it, recommend it, show it in its folder, export or replace the file, reset its progress, leave it out of sync, or remove it.
- **Edit details**: change a book's title, author, series and description for Colophon alone; the EPUB file stays as it is. If Connect takes a book for the wrong one, look it up in Open Library and choose the right edition.
- **A book's page**: the cover, your progress and the time left, what the book is about and its subjects, its details (published, publisher, language, length in pages and hours, chapters, file), the collections and tags you gave it, your review, and what your friends think of it. A watermarked copy says what its watermark says. It opens inside the window, beside the menu.
- **Reader**: pages laid out by Colophon's own engine, equations (MathML) included, hyphenated in every language there are patterns for. One page at a time, two side by side like an open book, or one long column to scroll; pages turn with a slide, a leaf or a page curl. Right-to-left books turn the other way, and fixed-layout books keep the publisher's pages. Contents, bookmarks, search with whole words and match case, a history to go back to where you jumped from, and text settings (font, size, spacing, margins, indents, line length, justified text and page color) that a book can keep for itself. Add fonts of your own (TrueType, OpenType, WOFF) and read in them.
- **Notes**: select text to copy it, highlight it in five colors or underline it, and add a note. Export a book's notes as Markdown, JSON or plain text.
- **Looking things up**: footnotes open over the page; a word opens in your installed dictionaries (StarDict, offline), then in Wiktionary; names and places in Wikipedia. Pictures zoom in, and a book's pictures, tables, printed pages and landmarks are listed to jump to.
- **Reading tools**: brightness and warmth, full screen, a reading timer, tap zones, keyboard shortcuts you can change in Settings and, on Android, the screen's orientation.
- **Read aloud**: your system's voices read the page, sentence by sentence, marking the one being read and turning the page at the end, in the book's language. Pause, change the pace or stop from a small bar. Books with their own narration (EPUB 3 media overlays) read along with it, marking each sentence as it is heard. Audio inside a book plays on its page; videos open in your system's player. In Settings, choose the voice and its pitch, or use a Piper voice you downloaded or an online voice service with your own key.
- **Comics and manga**: one or two pages, right to left for manga, a long strip for webtoons, or panel by panel. Spreads show whole, margins can be trimmed, and pages zoom. Issues of a series stack in the library, in order, with the next issue offered at the end of each.
- **PDF and DjVu**: fit the page, its width or its height, zoom, two pages, rotation, thumbnails, trimmed margins, and search, text selection, highlights and notes where the book has text. PDFs with a password ask for it, and can keep it in your system's safe. Scanned pages can have their text recognized (OCR) when you ask, on the device.
- **Audiobooks**: a player with the cover, chapters, back and forward 30 seconds, speed from 0.75x to 3x, a sleep timer and bookmarks. Colophon keeps your place, as it does in any book. Put the player away and the book goes on playing, with a mini player in the window and your system's media controls: the media keys, the lock screen and, on Android, the notification.
- **Assistant** (optional): explain the pages you are on, recap the story so far, translate them, or ask anything about the book. Answers never go past the page you are on. It uses your own key, from Anthropic or any service that speaks OpenAI's API (a local one included), and shows you the text before anything is sent.
- **Shelf**: your books in 3D, standing on wooden ledges and turning toward the pointer, with a flat version for more modest hardware.
- **Discover**: millions of books from [Open Library](https://openlibrary.org)'s open catalog, in rows (most read this week, best rated, new, in Spanish, free classics, subjects), with search and filters: **Free only**, the book's **language**, when it was **published** (from before 1800 to the last five years), its **length**, and the **order** of a list (most read, best rated, newest, oldest). Covers come from a cache on disk and over shared connections, nearest rows first, so they appear quickly. A book's page shows its description, rating and where to get it: free public-domain editions from Standard Ebooks and Project Gutenberg first, then ebook stores. Colophon sells nothing, and books you already have are marked.
- **Colophon Connect** (optional, free): an account that syncs each book's progress and your reading time between devices, and adds the social side. You choose what syncs, and with the social side off Connect only syncs. Your statistics (time read, streaks, best day, books finished each year), a profile with your favorite books (ranked or not, each with a note on why you love it), **reviews** with stars and a few words, friends and their activity, comparing progress side by side, recommending a book to a friend. Your ratings, favorites and your friends' picks feed a **Picked for you** row in Discover. Without Connect you still see your books' progress and how many you have finished.
- **Color**: takes your system's accent color (Material You on Android, the Windows accent or your Linux desktop's) and falls back to Colophon's amber. Each book tints its page with the colors of its cover.
- **Languages**: English and Spanish. Colophon starts in English, or in your system's language the first time it opens if it speaks it; you can choose another from the list in Settings at any time. Light and dark themes, and respect for the reduce-motion setting.
- **A classic Windows installer** (choose the folder, shortcuts, just you or everyone) that updates from inside the app.

### A closer look

<table>
  <tr>
    <td width="50%"><img src="docs/images/book-page.png" alt="A book's page: the cover, progress, time left, actions, description and details."></td>
    <td width="50%"><img src="docs/images/book-page-friends.png" alt="Further down a book's page: your review and your friends' ratings and recommendations."></td>
  </tr>
  <tr>
    <td align="center"><sub>A book's page</sub></td>
    <td align="center"><sub>Your review, and what your friends think</sub></td>
  </tr>
  <tr>
    <td width="50%"><img src="docs/images/book-menu.png" alt="The menu that opens with a right click on a book, its actions in groups."></td>
    <td width="50%"><img src="docs/images/edit-details.png" alt="Editing a book's title, author, series and description, and finding it in Open Library."></td>
  </tr>
  <tr>
    <td align="center"><sub>Right-click a book for everything you can do with it</sub></td>
    <td align="center"><sub>Edit its details without touching the file</sub></td>
  </tr>
  <tr>
    <td width="50%"><img src="docs/images/tags.png" alt="Giving a book tags of your own."></td>
    <td width="50%"><img src="docs/images/reader.png" alt="A page of Moby Dick in the reader, on a paper-colored page."></td>
  </tr>
  <tr>
    <td align="center"><sub>Tags of your own</sub></td>
    <td align="center"><sub>The reader</sub></td>
  </tr>
</table>

### What's next

[The roadmap](docs/roadmap.md) lists every feature with its status. Fixed pages can be enlarged with the reader’s zoom tool. Display equations wrap at selected operators. Discover opens public HTTPS OPDS catalogs and hands EPUB and PDF downloads to your browser.

Android includes a weekly reading widget and keeps the Connect session encrypted with Android Keystore. To prepare for a forgotten password, generate a one-time recovery code in Edit profile and keep it somewhere safe. Reading groups are paused. Google sign-in and payments are disabled.

True vertical layout for Chinese, Japanese and Korean books and Readium LCP support remain pending. LCP requires a license from EDRLab. See [Connect operations and device checks](docs/connect-operations.md) for configuration and test instructions.

## Privacy

- **No telemetry.** Colophon does not track what you do or send statistics.
- **No account required.** Colophon Connect is optional, and everything else works without it.
- **Your data is local.** Your library, its collections and tags, your progress and notes stay on your device. Editing a book's details never changes its file.
- **AI is optional and on your terms.** It uses your own key, kept in the system's secure store, and text is sent only when you ask.
- **Lookups ask only when you do.** Dictionaries you install work offline; Wiktionary and Wikipedia are asked only for the word you look up. Reading aloud uses the voices on your device.
- **Connect keeps only what it needs.** Your books never leave your device: Connect stores each book's title, author and progress, your reading time per day, your profile (with your favorites, ratings and reviews) and your friends. Profiles are for friends only unless you make yours public. You can export your data or delete the account from the app at any time. The session key is kept in the system's secure store.
- **Discover asks only while it is open.** It contacts openlibrary.org (and the free libraries' covers) only while you have Discover open, never sends what is in your library, and can be turned off in Settings. Looking a book up in **Edit details** asks Open Library only when you press **Find**.
- **DRM-free books only.** Colophon does not bypass protections or link to pirate download sites. When you add a book with DRM (Adobe, Readium LCP, Apple or Kindle), it says which lock the book has and which authorized app opens it, and leaves the book out of the library. For free and legal books we recommend [Standard Ebooks](https://standardebooks.org) and [Project Gutenberg](https://www.gutenberg.org).

## Download

When ALPHA builds are available, you’ll find them under [Releases](https://github.com/realiztar/colophon/releases).

- **Windows**: download `Colophon-Setup.exe` and follow the wizard. The ALPHA installer may be unsigned.
- **Linux** (x86-64): download `Colophon-Linux-x86_64.tar.gz`, unpack it and run `colophon`. Reading aloud uses Speech Dispatcher; if your system has no voice, install `speech-dispatcher` and `espeak-ng`.
- **Android**: download `Colophon-Android.apk` and open it on your phone. The Android package uses a development signing key. An update requires the same signing key as the installed app.

## Building from source

You need [Rust](https://rustup.rs). `rust-toolchain.toml` picks the exact version for you.

```bash
git clone https://github.com/realiztar/colophon.git
```

```bash
cd colophon
```

```bash
cargo run --release -p colophon
```

On Linux you also need the font and sound libraries. On Debian or Ubuntu:

```bash
sudo apt-get install libfontconfig-dev libfreetype-dev libasound2-dev pkg-config
```

For public-domain books to test with, `tools/corpus/fetch.sh` downloads them from Standard Ebooks and Project Gutenberg into `corpus/`. For Android, see `tools/android/build-apk.sh`.

## How it's built

Colophon is written in **Rust**, with no browser hidden inside.

- **[Slint](https://slint.dev)** draws the interface, on desktop and Android, GPU-accelerated.
- **[Blitz](https://github.com/DioxusLabs/blitz)** lays out the books' content: it understands EPUB HTML and CSS using parts of Firefox's engine (Stylo), Taffy and Parley.
- **[wgpu](https://wgpu.rs)** draws the 3D books and the page curl.
- Reading positions are saved as **EPUB CFI**, the standard that survives changing the font size.

### Code layout

- `crates/colophon-epub`: reads EPUB (metadata, spine, resources, language) and handles EPUB CFI positions.
- `crates/colophon-layout`: lays out chapters with Blitz, paginates, hyphenates and draws pages.
- `crates/colophon-convert`: turns MOBI, AZW3, FB2, DOCX, ODT, RTF, Markdown, HTML and plain text into EPUB.
- `crates/colophon-comic`: opens comic archives, finds double pages and panels.
- `crates/colophon-pdf`: renders PDF pages and finds their text, with [hayro](https://github.com/LaurenzV/hayro).
- `crates/colophon-djvu`: renders DjVu pages and finds their hidden text, with [djvu-rs](https://github.com/matyushkin/djvu-rs).
- `crates/colophon-ocr`: reads the text of scanned pages, with [ocrs](https://github.com/robertknight/ocrs); its models are downloaded only when the reader asks.
- `crates/colophon-dict`: reads StarDict dictionaries and asks Wiktionary and Wikipedia.
- `crates/colophon-audio`: audiobooks and their chapters, the player, and reading aloud with the system's voices.
- `crates/colophon-media`: the system's media controls for audiobooks: MPRIS on Linux, the media overlay on Windows, and on Android a media session with a notification that keeps books playing in the background.
- `crates/colophon-theme`: Material 3 color schemes, reading themes and colors from covers.
- `crates/colophon-connect-api`: what the app and the Connect server say to each other, and the app's client.
- `crates/colophon-connect-core`: Colophon Connect's rules, written once for both of its hosts.
- `server`: the Colophon Connect server (package `colophon-connect`): a small JSON API over SQLite. See [server/README.md](server/README.md). Where it could be hosted, and at what cost: [docs/connect-infrastructure.md](docs/connect-infrastructure.md).
- `connect-worker`: Colophon Connect as a Cloudflare Worker over D1, a workspace of its own. See [connect-worker/README.md](connect-worker/README.md).
- `spikes/ui-slint`: the Colophon app itself (package `colophon`), built with Slint. Its Spanish translation is in `spikes/ui-slint/lang`.
- `spikes/ui-dioxus`: the same app built with Dioxus Native, for comparison.
- `spikes/ui-common`: what the two share (pages, strings, test data).
- `spikes/books3d`: the 3D shelf and the page curl.
- `spikes/reader`: the first experiment's test reader, with built-in measurements.
- `tools/`: test corpus, fidelity tests, APK, desktop packages and the Windows installer.
- `assets/`: the icon, fonts and brand images.

## Project status

Phase 0 is a set of five experiments that choose Colophon's foundations before the real app is built:

- [x] **A. The book engine**: laying out, paginating and hyphenating EPUB with Blitz, and keeping reading positions stable.
- [x] **B. The interface**: Slint against Dioxus Native on desktop and Android. Slint won.
- [x] **C. Dynamic color**: reading the system accent on Android, Windows and Linux.
- [ ] **D. 3D books**: the 3D shelf, the page curl and a flat fallback. Nearly done.
- [ ] **E. The Android bridge**: the file picker, "Open with", saving exports, screen brightness and the system's voices work; secure key storage and a signed APK remain.

## Contributing

Found a bug or have an idea? Open an [issue](https://github.com/realiztar/colophon/issues). Before sending code, read [CONTRIBUTING.md](CONTRIBUTING.md).

## License

Colophon is free software under the [GNU General Public License v3.0 or later](LICENSE). You can use, study, change and share it; if you distribute a modified version, it must stay free under the same license.

The Colophon Connect server in `server/`, its rules in `crates/colophon-connect-core/` and its Cloudflare Worker in `connect-worker/` are under the [GNU Affero General Public License v3.0 or later](server/LICENSE): anyone who runs a modified version as a service must offer its source to the people who use it.

The [Instrument Sans](https://github.com/Instrument/instrument-sans) and Instrument Serif typefaces are by Instrument, under the [SIL Open Font License 1.1](assets/fonts/OFL-InstrumentSans.txt).

Equations are drawn with [Libertinus Math](https://github.com/alerque/libertinus), by the Libertinus Project Authors, under the [SIL Open Font License 1.1](crates/colophon-math/fonts/OFL-LibertinusMath.txt).

The PDF reader, [hayro](https://github.com/LaurenzV/hayro), carries stand-ins for the 14 standard PDF fonts from [PDFium](https://pdfium.googlesource.com/pdfium/) (by Foxit, under PDFium's BSD-style license) and Adobe's CMap resources (under the BSD 3-Clause license).

<p align="center"><sub>A colophon is the note at the end of a book that tells how it was made.</sub></p>
