<p align="center">
  <img src="assets/brand/banner.png" alt="Colophon: your library and ebook reader. Open, local and made with care." width="100%">
</p>

<p align="center">
  <img alt="GPL-3.0 license" src="https://img.shields.io/badge/license-GPL--3.0-e3a857?style=flat-square&labelColor=1f1d1a">
  <img alt="Android, Windows and Linux" src="https://img.shields.io/badge/Android%20·%20Windows%20·%20Linux-292622?style=flat-square">
  <img alt="Made with Rust" src="https://img.shields.io/badge/Rust-292622?style=flat-square&logo=rust&logoColor=efe9de">
  <img alt="Status: technical trial" src="https://img.shields.io/badge/status-Phase%200-aaa398?style=flat-square&labelColor=1f1d1a">
</p>

**Colophon** is an ebook library and reader for Android, Windows and Linux. It is made so that reading on a screen feels calm and cared for: good typography, smooth motion, colors that follow your system, and your data always on your device.

It reads DRM-free EPUB. It ships no books, needs no account and sends nothing anywhere.

> [!NOTE]
> Colophon is young: the Windows version is the first to ship, and Linux and Android follow. The screenshots show its library with a few public-domain books.

<p align="center">
  <img src="docs/images/home.png" alt="Colophon's home screen on desktop: the book you are reading, your other started books and your reading week." width="100%">
</p>

<table>
  <tr>
    <td width="68%"><img src="docs/images/library.png" alt="The library with a book's detail pane open beside it."></td>
    <td width="32%"><img src="docs/images/phone-home.png" alt="The home screen on a phone."></td>
  </tr>
  <tr>
    <td align="center"><sub>The library, with the book's detail beside it</sub></td>
    <td align="center"><sub>Home on a phone</sub></td>
  </tr>
</table>

## What it does

### Today

- **Your library**: add EPUB files with **Add books**, by dropping files or folders onto the window, or with "Open with Colophon". Colophon keeps a copy, so a book stays readable wherever the original goes, and never adds the same book twice.
- **Home**: the book you are reading, with a button to pick up exactly where you left off; your other started books; and your reading week, with your streak of days.
- **Library**: a cover grid that adapts to the window size, with each book's progress marked by a ribbon.
- **Reader**: pages laid out by Colophon's own engine, with hyphenation in Spanish and English and animated page turns (slide or page curl).
- **Shelf**: your books in 3D, standing on wooden ledges and turning toward the pointer, with a flat version for more modest hardware.
- **Discover**: millions of books from [Open Library](https://openlibrary.org)'s open catalog, in rows (most read this week, best rated, new, in Spanish, free classics, subjects), with search and a "Free only" filter. A book's page shows its description, rating and where to get it: free public-domain editions from Standard Ebooks and Project Gutenberg first, then ebook stores. Colophon sells nothing, and books you already have are marked.
- **Colophon Connect** (optional, free): an account that syncs each book's progress and your reading time between devices, and adds the social side. Your statistics (time read, streaks, best day, books finished each year), a profile with your favorite books (ranked or not, each with a note on why you love it), star ratings, friends and their activity, comparing progress side by side, and **reading together**: a group reads one book, each at their own pace, with a place in the book kept apart from your personal progress and an optional shared goal. Your ratings, favorites and your friends' picks feed a **Picked for you** row in Discover. Without Connect you still see your books' progress and how many you have finished.
- **Color**: takes your system's accent color (Material You on Android, the Windows accent or your Linux desktop's) and falls back to Colophon's amber. Each book tints its page with the colors of its cover.
- **English and Spanish**, light and dark themes, and respect for the reduce-motion setting.
- **A classic Windows installer** (choose the folder, shortcuts, just you or everyone) that updates from inside the app.

### What's next

| Phase | What it brings |
| --- | --- |
| **1. First release** | A reader that feels like a book (two pages side by side, a table of contents, bookmarks and highlights), text settings and themes, and a 3D library. |
| **2. Reading better** | Reading statistics and sessions, notes exportable to Markdown, search, collections and polished 3D books. |
| **3. Optional AI** | Explain, translate, summarize without spoilers and chat about the book, with your own API key. Also read-aloud. |
| **4. Further** | OPDS catalogs, widgets and PDF. Connect on Android, profile pictures from the phone, and a supporter tier. |

## Privacy

- **No telemetry.** Colophon does not track what you do or send statistics.
- **No account required.** Colophon Connect is optional, and everything else works without it.
- **Your data is local.** Your library, progress and notes stay on your device.
- **AI is optional and on your terms.** It uses your own key, kept in the system's secure store, and text is sent only when you ask.
- **Connect keeps only what it needs.** Your books never leave your device: Connect stores each book's title, author and progress, your reading time per day, your profile and your friends. Profiles are for friends only unless you make yours public. You can export your data or delete the account from the app at any time. The session key is kept in the system's secure store.
- **Discover asks only while it is open.** It contacts openlibrary.org (and the free libraries' covers) only while you have Discover open, never sends what is in your library, and can be turned off in Settings.
- **DRM-free books only.** Colophon does not bypass protections or link to pirate download sites. When you add a book with DRM (Adobe, Readium LCP or Apple), it says which lock the book has and which authorized app opens it, and leaves the book out of the library. For free and legal books we recommend [Standard Ebooks](https://standardebooks.org) and [Project Gutenberg](https://www.gutenberg.org).

## Download

Colophon for Windows is in [Releases](https://github.com/realiztar/colophon/releases). Download `Colophon-Setup.exe` and follow the wizard.

Windows may warn that the program comes from an unknown publisher, because it is not signed yet. In that warning, choose **More info** and then **Run anyway**.

Linux and Android builds are made on every change, for testing for now. On Android, importing books needs the system bridge that comes next.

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

On Linux you also need the font libraries. On Debian or Ubuntu:

```bash
sudo apt-get install libfontconfig-dev libfreetype-dev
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
- `crates/colophon-theme`: Material 3 color schemes, reading themes and colors from covers.
- `crates/colophon-connect-api`: what the app and the Connect server say to each other, and the app's client.
- `server`: the Colophon Connect server (package `colophon-connect`): a small JSON API over SQLite. See [server/README.md](server/README.md).
- `spikes/ui-slint`: the Colophon app itself (package `colophon`), built with Slint.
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
- [ ] **E. The Android bridge**: the file picker, "Open with" and sharing, secure key storage, screen brightness and a signed APK.

## Contributing

Found a bug or have an idea? Open an [issue](https://github.com/realiztar/colophon/issues). Before sending code, read [CONTRIBUTING.md](CONTRIBUTING.md).

## License

Colophon is free software under the [GNU General Public License v3.0 or later](LICENSE). You can use, study, change and share it; if you distribute a modified version, it must stay free under the same license.

The Colophon Connect server in `server/` is under the [GNU Affero General Public License v3.0 or later](server/LICENSE): anyone who runs a modified version as a service must offer its source to the people who use it.

The [Instrument Sans](https://github.com/Instrument/instrument-sans) and Instrument Serif typefaces are by Instrument, under the [SIL Open Font License 1.1](assets/fonts/OFL-InstrumentSans.txt).

<p align="center"><sub>A colophon is the note at the end of a book that tells how it was made.</sub></p>
