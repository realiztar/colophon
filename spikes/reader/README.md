# Test reader (Phase 0, experiment A)

A minimal app to measure the EPUB engine (Blitz + `colophon-layout`) on each
device and to check by eye how it draws. It uses the same code on desktop
(a winit window) and on Android (NativeActivity, no Java). Its screens are
also HTML pages laid out and drawn by Blitz: it depends on no UI framework.
The framework was chosen in experiment B.

## What it does

1. On launch, it measures in the background with the bundled books:
   - the first page from a cold start;
   - each whole book (laying out and paginating every document);
   - memory;
   - drawing 21 pages with Vello and with Skia, both on the CPU.
2. It shows the results. Anything with a target in the plan shows green if
   it meets it and red if not.
3. Vello on the GPU is measured separately, with a button: if the graphics
   driver fails, the whole app closes and no panic handler can prevent it.
4. After that it is a minimal reader:
   - Tapping the right side or swiping moves forward, tapping the left side
     goes back, and tapping the center opens the menu.
   - The menu offers font size, theme (paper, sepia, night), hyphenation,
     justification and switching books. It also shows the page's CFI.
   - When the font size changes, the page still starts at the same text.

Keyboard (desktop):

| Key | Action |
| --- | --- |
| Arrows, Page Up, Page Down, Space | Turn pages |
| Escape | Back |
| Enter or M | Menu |
| `+` / `-` | Font size |
| T | Theme |
| H | Hyphenation |
| J | Justification |
| B | Another book |
| L | Read |
| G | Measure Vello on the GPU |
| R | Measure again |

You can also drag an EPUB onto the window. On Android, Back on the first
screen closes the app.

## Books

`books.txt` lists the bundled books, all in the public domain (Standard
Ebooks and Project Gutenberg). `tools/corpus/fetch.sh` downloads them into
`corpus/`. None of it goes into the repository.

## Desktop

On Linux, Skia needs the fontconfig and FreeType development packages to
build. On Debian and Ubuntu:

```bash
sudo apt-get install libfontconfig-dev libfreetype-dev
```

```bash
tools/corpus/fetch.sh
```

```bash
cargo run --release -p colophon-spike-reader
```

Without a window, the program measures and walks through the screens from a
script. It saves a PNG screenshot of each screen:

```bash
cargo run --release -p colophon-spike-reader -- --headless out/headless --size 1080x2400@2.625
```

`tools/desktop/package.sh DIR` builds a folder with the program and its
books to take to another computer. It uses the `dist` profile:
- **Build:** `cargo build --profile dist -p colophon-spike-reader`.
- **Difference from release:** it uses full LTO, so the binary is 18 %
  smaller, but building takes several minutes longer.

## Android

```bash
tools/android/build-apk.sh
```

The script builds `out/android/colophon-spike-reader.apk` without Gradle,
because the app has no Java code:
- `cargo-ndk` builds the library;
- `aapt2` packages the manifest, the icon and the books;
- `zipalign` aligns the library to 16 KB, which phones with 16 KB memory
  pages require;
- `apksigner` signs with a development key, created the first time.

It needs the Android SDK and NDK, a JDK, `cargo-ndk` and the
`aarch64-linux-android` target. The script's comments explain how it finds
them.

By default it builds with the `dist` profile. To iterate faster, use
`COLOPHON_PROFILE=release`. With `COLOPHON_STRIP=debug`, the library keeps
its symbol table: a few MB more, but the stacks of a hung app show function
names.

`tools/android/smoke-test.sh` tests an APK on an emulator or on a phone
connected with `adb`:
- installs the app and waits for the measurement;
- reads a few pages and rotates the screen;
- switches the system to the dark theme and to another navigation bar: the
  app has to stay in the same process, without Android recreating it;
- leaves and comes back;
- tests the GPU;
- launches it several more times, cold;
- on CI only, restarts the emulator with "Don't keep activities" and opens
  the app right away. Just after boot, Android applies overlay themes, and
  that once hung the app: it has to stay in the same process. Then it sends
  the app to the background: the system destroys the activity, and the app
  has to close its process, not hang;
- saves screenshots, the app's full log and what the system did with it
  (`events.txt`);
- if it fails, also saves the stack of every app thread;
- at the end, restores the device settings as they were.

## CI

What `.github/workflows/ci.yml` does:
- On every push it checks formatting and runs clippy and the tests.
- If the first line of the commit message says `[build]`:
  - it builds the APK and the Windows and Linux versions of the Slint test
    app, and keeps them as downloadable artifacts;
  - it runs the Android test on an x86_64 emulator (API 34, Pixel 6) and
    the Windows test on the desktop of GitHub's machine.
- `[android]` does only the Android part; `[desktop]`, only Windows and
  Linux; `[windows]`, only Windows. GitHub bills Windows minutes double.
- `[dioxus]` adds the Dioxus Native test app, and `[reader]`, this reader.
- `[release]` builds the Windows installer and publishes it as a GitHub
  pre-release.

The Android and Windows tests also write the app's log and the screenshots
into the job log, in case the artifacts cannot be downloaded.
`tools/android/screenshots-from-log.py LOG DIR` rebuilds them. Download the
log with `gh api repos/OWNER/REPO/actions/jobs/ID/logs`.
