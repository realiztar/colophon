# Colophon — Phase 0 plan (technical spike)

> **Status:** approved on 12/12/2026, in progress (see [decisions](#decisions-made)).
> **Branch:** `claude/peaceful-cerf-inytmm` · **Brief:** [`docs/brief.md`](../brief.md)

## Decisions made

Reply to the plan (12/12/2026): **OK to everything**, plus one change of criteria:

> "I don't mind if it isn't only Rust, as long as it is optimized and resource use isn't excessive."

What changes:
- The Android module can be Java or Kotlin without restrictions. I'm staying with Java because it doesn't add another toolchain.
- Plan B gets wider: if no Rust interface works well on Android, a native Android UI (Jetpack Compose) or Flutter can be considered, with the core in Rust. As a last resort, also a WebView only for the book content. Always measuring memory, battery and smoothness before proposing it.
- The preference is still Rust wherever it performs the same or better: Phase 0 adds no new candidates.

Approved: the hosts `dl.google.com`, `standardebooks.org` and `www.gutenberg.org` (already enabled in the "colophon" environment), the GitHub Actions workflows, the Java module and the default decisions in section 10.

Pending: model of the test phone and project license (questions 1 and 5). They don't block the start.

Reply to checkpoint 2 (12/12/2026):

> "Sosu Music has a style I like, and it is extremely animated. Before going on with the Android versions, I want to try the Windows version."

What changes:
- **Order:** Android is on hold (experiment E and the tests on the phone) until you try the Windows version. Meanwhile, experiment D continues on Windows and Linux.
- **Style reference for Phase 1: Sosu Music** (Windows). What I would take from the screenshot:
  - dark background, large rounded cards, huge titles;
  - colors that come from the cover, like the "Continue listening" card and the bottom bar, which take the color of the album: Colophon already computes them (experiment C);
  - a "real" object in the center, like the record player: the book you are reading, in 3D, open where you left off and with the last sentence you read (experiment D);
  - a greeting with your numbers, for example "12 minutes read today";
  - cards like "Surprise" (a random book) and "Favorites".
- Animations can't be seen in a screenshot: I need a short video, or for you to tell me which ones you like.
- The Phase 0 spike apps don't have that style: they are for measuring.

## 0. Summary

- Phase 0 answers three questions with prototypes and measurements, not opinions:
  1. Which Rust UI framework works well on Android, Windows and Linux?
  2. Can we lay out and paginate EPUB natively with good fidelity, good speed and stable positions (CFI)?
  3. Do the 3D books reach 60 fps on a mid-range phone?
- **Working hypothesis**, to be confirmed or ruled out: **Slint** for the interface, with **Blitz** (the HTML/CSS engine of Dioxus) embedded to lay out the book and draw its pages as textures. The main alternative is **Dioxus Native** for everything: the UI and the book would use the same engine, which is more elegant, but it is in beta.
- The biggest risk is the EPUB engine, and it doesn't depend on the framework: **I'm starting there**.
- Some points of the brief are worth adjusting before starting (section 2). The most important: on Android a **minimal Java module** is needed for some features.

## 1. State of the ecosystem (checked on 12/12/2026)

I checked versions, dates, licenses and downloads on crates.io, read the changelogs and reviewed the source code of Blitz 0.3 and Parley 0.14 so as not to rely on what the READMEs say.

### 1.1 UI frameworks

| | Dioxus Native (Blitz) | Slint | Makepad |
|---|---|---|---|
| Version | dioxus 0.7.10 (0.8 in alpha); Blitz 0.2 stable, 0.3 in beta.7 | 1.19.1 (24/11/2026) | 1.0.0 on crates.io (05/2025); in practice it is used from git |
| Maturity | Declared beta: "usable for *early adopters*… still many bugs and missing features" | Stable (1.x since 2023), frequent releases | Used in production (Robrix), small team, little documentation |
| Android | Runs (Blitz's browser demo has an Android build), with little track record in real apps | Stable since 1.5. 1.19 added native-like text selection and IME, physical keyboard, Android scroll physics and "reduce motion" | Supported with `cargo-makepad`; Robrix requires Android 13+ |
| Model | HTML/CSS + components in Rust (RSX); CSS is resolved by Stylo, Firefox's engine | Declarative `.slint` language compiled to Rust | Own DSL + shaders |
| Material 3 | Has to be built (easy with CSS) | Official *Material 3 Components* 1.1 library | Has to be built |
| Animations | CSS transitions and `@keyframes`, `transform` | Property animations, states, `spring` curve | Very strong (GPU) |
| Own GPU (3D, *page curl*) | Custom widgets with a wgpu texture (`wgpu_texture` example) | Imports wgpu textures (`unstable-wgpu-30`), also on Android | Native shaders |
| HTML/CSS content (the book) | **Yes: it is an HTML/CSS engine** | No (only `StyledText`, markdown-like) | No |
| Rendering | Vello GPU, Vello CPU or Skia | Skia, FemtoVG (GL/wgpu), Vello (experimental), software | Own |
| i18n | Fluent (`dioxus-i18n`) | Built-in `@tr()`, with gettext (.po); Fluent would be duplication | — |
| License | MIT/Apache | GPLv3, or *Royalty-free 2.0* (free in desktop and mobile apps with attribution: `AboutSlint` widget in "About" or a badge on the download page), or commercial | MIT/Apache |

Ruled out for now:
- **iced, Xilem, Freya, Floem**: Android is not an official or mature platform.
- **egui**: runs on Android, but its *immediate mode* model doesn't suit a Material UI with fine animations.
- **Makepad** stays in reserve: I'll try it only if the two main candidates fail on Android.

### 1.2 What Blitz 0.3 (beta.7) supports, according to its code

- ✅ Tables, `transform`, CSS transitions and animations (via Stylo), text selection in non-editable content, IME (via winit), accessibility with AccessKit (also on Android) and XHTML parsing (xml5ever), which is exactly what EPUB uses.
- ⚠️ **Floats**, needed for drop caps and floating images: they are behind an optional *feature* (`floats`) that is not enabled by default. They need testing.
- ❌ **Hyphenation**: neither Blitz nor Parley implements `hyphens: auto`, nor do they draw the hyphen when the line breaks at a soft hyphen.
- ❌ `::first-letter` and multi-column (`column-count`). Not blocking: the pagination I propose doesn't use columns, and drop caps can be approximated.

### 1.3 EPUB, text, language and data

| Need | Crate | Status | Verdict |
|---|---|---|---|
| EPUB container (OPF, spine, TOC, metadata, resources) | `rbook` 0.7.13 | Apache-2.0, active since 2022, ~100 k downloads. Does no CFI or rendering | **Use** |
| "All in one" with CFI and search | `ebook-rs` 0.21.2 | MIT, created in 08/2026: 21 minor versions in 4 months, ~2,700 downloads and a single author. Promises 30 formats, KFX, LCP decryption, MCP server, CRDT sync… | **Don't depend on it** (see warning 4) |
| Classic EPUB parser | `epub` 2.1.6 | GPL-3.0 | Avoid (copyleft), unless Colophon is GPL |
| CFI | — | No maintained crate | **Own implementation**, with the test cases from the standard |
| Text layout | `parley` 0.14 | Linebender, active | Base of Blitz and of Slint; no hyphenation |
| Hyphenation | `hypher` 0.1.8 | MIT/Apache (from Typst), with Spanish and English patterns | **Use** |
| Language detection | `whatlang` 0.18 | MIT, lightweight | **Use** when metadata is missing |
| Alphabetical order, segmentation, dates and numbers | `icu` 2.4 (ICU4X) | Unicode-3.0 | **Use**: Spanish collation (ñ), sentences for TTS, per-language formats |
| Material You color | `material-colors` 0.5.0 | MIT/Apache, 10/2026; includes the 2021, 2025 and 2026 color specs, quantization and image *scoring* | **Use** |
| Database | `rusqlite` 0.44 (bundled SQLite, with FTS5) | MIT, very mature | **Use** |
| Keys on desktop | `keyring` 4.2 | MIT/Apache | **Use**; on Android, Keystore through JNI |
| XDG portal (Linux) | `ashpd` 0.14 | MIT | **Use** |
| GPU | `wgpu` 31 | MIT/Apache | **Use** |

## 2. Warnings about the brief

1. **Android without Java/Kotlin is not 100% possible.** JNI lets Rust call Java, but not subclass Java classes or receive some system *callbacks* without a compiled class inside the APK. These need it:
   - the file picker (Storage Access Framework), because the result arrives at the Activity's `onActivityResult`;
   - "Share with Colophon" / "Open with…": the initial intent is read through JNI, but if the app is already open it arrives at `onNewIntent`;
   - home screen widgets, which must be an `AppWidgetProvider` with XML layouts (`RemoteViews`); Rust can't draw them;
   - the voice with highlighting of the current sentence, because `UtteranceProgressListener` is an abstract class;
   - some operations on the UI thread, such as the window brightness, which need a `Runnable`.

   Without Java you can do: dynamic color, Keystore, keeping the screen on, gyroscope, and reading "reduce motion" and battery saver.

   **Proposal:** a small Java module, about 200–400 lines with no logic, that only passes events to Rust, isolated in `android/`. I would write it in Java and not Kotlin so as not to add another toolchain. Slint and Makepad already include Java pieces for the same reasons. To compile it, the APK is built with Gradle.

2. **I don't have a phone or an emulator.** I work in a Linux container in the cloud, with no GPU and no virtualization, so I can't run the Android emulator. I compile the APKs and you test them. To keep it quick for you, each prototype has a *benchmark* mode that measures on its own and shows the results so you can copy them or take a screenshot. The same goes for Windows: I compile it, but running it for real requires your PC.

3. **Native hyphenation has to be implemented.** `hypher` computes the break points according to the book's language, soft hyphens are inserted, and the engine has to draw the hyphen when it breaks there. If possible, I'll contribute it to Parley. Phase 0 measures how much it costs.

4. **`ebook-rs` exists, but it is too new to be the base of the reader.** It promises CFI and search, but it is 4 months old, changes version constantly and has a huge scope for a single author. I recommend `rbook` + our own CFI, and using `ebook-rs` only as a reference for tests, after reviewing its code. It also includes LCP DRM decryption, which we don't want in Colophon.

5. **macOS and iOS are not free to distribute.** The details are in [appendix A](#appendix-a--costs-and-requirements-per-platform). I recommend leaving them out of scope. The architecture stays portable: Slint and Blitz support Apple's platforms.

6. **Chat about the book and privacy.** It belongs to Phase 3, but it affects the data model from Phase 1. Semantic search needs *embeddings*, and there are three problems there: providers don't offer them in a uniform way, generating them on the phone is heavy, and sending the book to an API clashes with "nothing in the background". **Proposal:** by default, local lexical retrieval (BM25 over fragments of the book up to the current position), which costs nothing, works offline and has no spoilers. *Embeddings* would be an option, with explicit consent. From Phase 1 I would store an index of fragments with their CFI.

7. **My interpretation of "typographic quotes and ¿ ¡"** (please confirm):
   - never modify the book's text;
   - break lines correctly according to UAX #14: ¿ ¡ « “ stay attached to the next word, and » ” to the previous one;
   - "smart quotes" only when importing TXT and in AI text, according to the language and your preference («» or “”);
   - interface texts in Spanish following the RAE's rules.

8. **Tolerant search and the ñ** (proposal): asymmetric matching. If you search without accents, it finds words with and without accents ("camion" → "camión"). If you type the accent, it searches for exactly that. The same with ñ: "nino" finds "niño", but "año" doesn't find "ano". Case is always ignored.

9. **Distributing APKs gets harder from 2026–2027.** Google will require developer verification also for installing APKs outside Play on certified devices: from 30/09/2026 in Brazil, Indonesia, Singapore and Thailand, and worldwide in 2027. There is a free "limited distribution" account (up to 20 devices), and installing through ADB still works. It doesn't block development, but it's worth choosing the channel (Play, F-Droid or direct APK) before Phase 4.

## 3. Phase 0 scope

**In:**
- Five experiments (A–E) and a report.
- The code that passes the tests and is useful for the real app: the EPUB core (`colophon-epub`: container, CFI and text extraction) and the theme generator (`colophon-theme`).

**Out:** the app itself (persistent library, full import, saved settings, etc.). The prototypes live in `spikes/` and get thrown away.

## 4. How I'm going to work

- **Environment:** Linux container (4 CPUs, no GPU, with software Vulkan and Xvfb for taking screenshots). I only measure real performance on your devices; the numbers from here are for comparing, not as absolute values.
- **Builds:**
  - Linux: local.
  - Windows: local cross-compilation (mingw) to iterate, and GitHub Actions for the executable you test.
  - Android: it needs the SDK/NDK, which is downloaded from `dl.google.com`, a host that this environment's network blocks today. I recommend enabling it; the alternative is to build Android only on GitHub Actions.
  - GitHub Actions: the repo is private, so builds use minutes from your free quota (on the Free plan it's 2,000 min/month; Windows counts double). I keep it light, with caching and builds only when needed.
- **Test corpus**, with legal books only:
  - Standard Ebooks (English, with very careful CSS) and Project Gutenberg (Spanish and English). They are also blocked today: I need `standardebooks.org` and `www.gutenberg.org` enabled.
  - Synthetic "torture" EPUBs that I generate: drop caps, floating images, tables, footnotes, poetry with indents, small caps, page breaks, and embedded and obfuscated fonts (font obfuscation is part of the EPUB standard, it isn't DRM).
  - Optional: some of your own DRM-free EPUBs that you test on your machine. They never go into the repo.
- **Fidelity reference:** headless Chromium (Playwright) renders the same chapter at the same width. I compare the screenshots and go through a list of about 30 CSS features typical of EPUB.

## 5. Experiments

### A. Native EPUB engine (priority 1, independent of the framework)

**Goal:** decide between option A of the brief (Blitz as the layout engine) and option B (own engine on top of Parley). Option C (WebView) stays as a last resort, and I'll tell you before considering it.

**What I build:**
1. Reading with `rbook`: metadata, cover, spine, table of contents, resources and language.
2. Layout of each chapter with `blitz-dom` without a window, at the page width. On top goes a reader style sheet (font, size, line spacing, margins, alignment and theme) that overrides the book's in a controlled way.
3. Paginator: walks the already laid-out lines and blocks and breaks pages without splitting lines. It respects `break-before`/`break-after`, scales images to the page and avoids the most obvious widow and orphan lines.
4. Drawing the pages to an image or texture with Vello CPU, Vello GPU and Skia, to compare the three on Android.
5. Own CFI: parse, generate, compare and resolve positions against the original XHTML DOM.
6. Hyphenation in Spanish and English with `hypher` and soft hyphens.

**What I measure:**
- Time to first page on a cold open, time to paginate a chapter and the whole book, and memory.
- CSS fidelity: the feature list and the comparison with Chromium.
- Position stability, with an automatic test: thousands of random positions, each with several typography settings. The position is saved as a CFI, the typography is changed and then changed back; the text has to still be on the page shown. Goal: 100%.
- Pagination quality: no cut lines and no empty pages.

**Success for option A:**
- at least 90% of the list correct or with a limited fix;
- first page in under 1 s on your phone;
- CFI stable in 100% of the tests;
- no unexpected crashes with the corpus.

If it fails because of specific things, they get fixed, ideally with contributions to Blitz. If it fails because of something fundamental, I move to option B and reuse what is useful from Blitz, for example Stylo's CSS cascade.

### B. Framework comparison: Slint vs Dioxus Native

The same mini-app in both:
- **Library:** grid with 500 test covers and virtualized scrolling. Adaptive design following the Material 3 widths: in compact (< 600 dp), bottom bar; in medium and expanded, *navigation rail* and side panel.
- **Book detail**, with a *hero* transition from the cover.
- **Reader** with the pages from experiment A, with *slide* page turn and "no animation".
- **Settings:** text field (accents, ñ and ¿¡ with the Android keyboard), switches and sliders; switching language Spanish/English without restarting; light, dark and automatic mode.
- Respect for "reduce motion".

**What I measure:** cold start; fps and 95th percentile of frame time while scrolling and in animations; memory; APK size; compile time; IME behavior; screen reader (TalkBack and Orca, basic level); and how much code each one needs.

**Weighting:**

| Criterion | Weight |
|---|---|
| Stability on Android (input, IME, lifecycle, gestures) | 30% |
| Performance | 25% |
| Integration with the reader (selection, highlights, links, pop-up notes) | 20% |
| Visual capability (Material 3, animations, *hero*, GPU) | 15% |
| Productivity and maintenance (documentation, maturity, license) | 10% |

### C. Dynamic color and themes

- Material 3 schemes, light and dark, from a seed color with `material-colors`.
- Android 12+: system palette through JNI. On Android < 12, a seed color.
- Windows: system accent color (WinRT), following changes live.
- Linux: XDG portal (`accent-color` and `color-scheme`). If not available, the chosen seed color.
- Theme from the cover: quantize the image, choose the color and build the scheme. Goal: under 50 ms.
- Reading themes (white, sepia, gray, dark and AMOLED black) with verified contrast: at least 4.5:1 (WCAG AA).

### D. 3D books and GPU effects

- wgpu renderer: a single book mesh (front cover, spine, page block and back cover) reused with *instancing*, covers in a texture array, simple lighting, contact shadow and antialiasing (MSAA).
- Only visible books are drawn. Tilt with the mouse, touch or gyroscope; the sensor is only active while the library is on screen.
- Prototype of the cover opening (hinge at the spine).
- Integration in Slint (wgpu textures) and in Dioxus Native (custom widget).
- 2D view with shadows: it turns on by itself if frame time goes up, it can be chosen in settings, and it is mandatory with "reduce motion" or battery saver.
- Extra: a *page curl* shader for the reader, which uses the same GPU integration.

**What I measure:** fps and 95th percentile with 12, 30 and 100 visible books, and GPU memory. **Success:** 60 fps on your phone with a typical grid, and automatic degradation that works.

### E. Android bridge

- Minimal Java module + JNI for:
  - file picker, with the import done in Rust;
  - receiving "Share" and "Open with…";
  - keeping the screen on and adjusting brightness;
  - Keystore (encrypt and decrypt a test key);
  - dynamic color;
  - reading "reduce motion" and battery saver.
- Pipeline: `cargo-ndk` + Gradle → APK signed with a development key, also in CI.
- Proposed minimum version: Android 9 (API 28). It can be lowered if you care about some old device.

## 6. Decision rules

- If experiment A goes well, Blitz is the book engine, with either of the two frameworks.
- If Dioxus Native passes experiment B on Android, using a single engine for everything is the simplest. If not, Slint + embedded Blitz.
- If neither is viable on Android, I bring you the evidence and the closest alternatives with their costs and benefits (for example, Makepad, or a native Android interface with the whole core in Rust). I don't silently go ahead.

## 7. Proposed architecture (preliminary)

```
colophon/
├── crates/
│   ├── colophon-core      domain: entities, use cases and "ports" (traits); no I/O
│   ├── colophon-epub      EPUB: container (rbook), CFI, text, search, language
│   ├── colophon-layout    reading engine: layout, pagination, hyphenation
│   ├── colophon-db        SQLite: migrations and repositories
│   ├── colophon-theme     Material 3: schemes, tokens, reading themes
│   ├── colophon-platform  system services (trait) + Android/Windows/Linux
│   ├── colophon-gfx       wgpu: 3D books, page curl
│   └── colophon-ai        (Phase 3) provider trait with streaming
├── app/                   interface (chosen framework)
├── android/               minimal Gradle project + Java module
├── spikes/                Phase 0 prototypes (throwaway)
└── docs/
```

**Why like this:**
- The biggest risk, the UI framework, is contained in `app/`. If it had to change, the domain, the data and the EPUB engine are not touched.
- The reading engine doesn't know about the UI: it delivers pages (images or textures) and answers queries, such as what text is at a point on the screen or where a CFI falls. That way it works with any framework and can be tested without a screen.
- Everything specific to each system goes through a trait (`PlatformServices`), with one implementation per platform and a fake one for tests.

## 8. Deliverables and checkpoints

1. **Checkpoint 1:** verdict on the EPUB engine (A), with a desktop demo and an APK.
2. **Checkpoint 2:** verdict on the framework (B and C), with APKs of both candidates and the Windows executable.
3. **Checkpoint 3:** 3D books (D) and Android bridge (E), plus the final report in `docs/phase-0/report.md`: metrics, screenshots, recommendation, risks and Phase 1 plan.

At each checkpoint I show you the results. I continue with the next experiment unless you tell me otherwise, and I don't start Phase 1 without your OK.

## 9. Main risks

| Risk | Mitigation |
|---|---|
| Blitz is in beta: bugs and API changes | Pinned versions, our own layer on top, contributions to Blitz and a plan B (own engine) |
| GPU drivers on Android: Vello uses *compute shaders* | Compare Vello GPU, Vello CPU and Skia on your phone |
| Slint's integration with wgpu is marked *unstable* | Pinned versions and everything isolated in `colophon-gfx` |
| I can't test on devices | Built-in *benchmark* mode and builds ready to install |
| Parley has no hyphenation | Measure the cost in experiment A; contribute it or keep a patch |

## 10. Default decisions (unless you tell me otherwise)

- Android 9 or higher (API 28).
- Minimal Java module on Android (warning 1).
- macOS and iOS out of scope (warning 5 and appendix A).
- Code and comments in English, which is the norm in Rust and makes it easier to contribute to other projects; documentation and reports in Spanish.
- Quotes and search as in warnings 7 and 8.

## 11. Open questions

1. **Test devices:** which Android phone are you going to use (model and Android version)? Do you have a tablet? Which Windows (10 or 11) and which Linux (distribution, GNOME or KDE, Wayland or X11)?
2. **Environment network:** should I enable `dl.google.com` (Android SDK/NDK), `standardebooks.org` and `www.gutenberg.org` (public domain books)? You get an approval request for each change.
3. **GitHub Actions:** can I add workflows to the repo? They use minutes from your quota because the repo is private.
4. **Java module on Android:** do you approve it, or do you prefer Kotlin?
5. **Colophon's license:** is it going to be open source, and with which license? If it's GPL-3.0, Slint comes in under its GPL with nothing else needed, and F-Droid is available. If it's permissive (MIT/Apache) or closed, Slint comes in under the *royalty-free* license, which only asks to show `AboutSlint` in "About".
6. Do you agree with the default decisions in section 10?

## Appendix A — Costs and requirements per platform

| Platform | Build | Test on your machine | Distribute | Cost |
|---|---|---|---|---|
| **iOS** | Mac with Xcode (or a macOS runner in CI) | With a free Apple ID: only on your devices; the profile expires every 7 days and there is a limit on apps and devices | App Store, TestFlight or alternative distribution in the EU: all require the Apple Developer Program | **US$ 99/year** + access to a Mac |
| **macOS** | Mac (or a macOS runner in CI) | Yes | It can be published outside the App Store without paying, but without notarization Gatekeeper blocks it and the user has to allow it by hand. Notarizing or publishing on the App Store requires the program | Free with friction; **US$ 99/year** to do it properly |
| **Android** | Free | Free | Google Play: **US$ 25 one time** and, for new personal accounts, a closed test with at least 12 testers for 14 consecutive days. Direct APK or F-Droid: free (F-Droid requires open source). Developer verification: see warning 9 | US$ 0–25 |
| **Windows** | Free | Free | Microsoft Store: free registration for individuals since 09/2025. Outside the Store, an unsigned `.exe` shows SmartScreen warnings, and signing certificates cost money (there are free options for open source projects, such as SignPath Foundation) | US$ 0 |
| **Linux** | Free | Free | Flathub, AppImage | US$ 0 |

In CI, macOS runners use minutes multiplied by 10 in private repos.

## Appendix B — Sources

- Versions, dates, licenses and downloads: [crates.io](https://crates.io) (checked on 12/12/2026), for example [dioxus](https://crates.io/crates/dioxus), [blitz-dom](https://crates.io/crates/blitz-dom), [slint](https://crates.io/crates/slint), [makepad-widgets](https://crates.io/crates/makepad-widgets), [rbook](https://crates.io/crates/rbook), [ebook-rs](https://crates.io/crates/ebook-rs), [material-colors](https://crates.io/crates/material-colors), [hypher](https://crates.io/crates/hypher) and [parley](https://crates.io/crates/parley).
- Blitz: [README and beta status](https://github.com/DioxusLabs/blitz). CSS support is verified in the source code of `blitz-dom` 0.3.0-beta.7 and `parley` 0.14.0.
- Slint: [CHANGELOG](https://github.com/slint-ui/slint/blob/master/CHANGELOG.md), [Material 3 Components](https://material.slint.dev/), [Material 1.0 announcement](https://slint.dev/blog/material-comp-1.0), [Android stable in 1.5](https://slint.dev/blog/slint-1.5-released) and [Royalty-free 2.0 license](https://github.com/slint-ui/slint/blob/master/LICENSES/LicenseRef-Slint-Royalty-free-2.0.md).
- Makepad / Robrix: [Robius](https://project-robius.github.io/book), [talk at Matrix Conference 2026](https://cfp.2026.matrix.org/matrix-conference-2026/talk/PUQNED/) and [Robrix README (fork)](https://github.com/tyreseluo/robrix).
- Android: [developer verification guide](https://developer.android.com/developer-verification/guides), [03/2026 announcement](https://android-developers.googleblog.com/2026/03/android-developer-verification.html) and [Google Play testing requirements](https://support.google.com/googleplay/android-developer/answer/14151465).
- Apple: [membership comparison](https://developer.apple.com/support/compare-memberships), [apps in the EU](https://developer.apple.com/support/apps-in-the-eu/) and [free account limits](https://flaviocopes.com/apple-developer-free-vs-paid.md).
- Microsoft Store: [free registration for individuals](https://blogs.windows.com/windowsdeveloper/2025/09/10/free-developer-registration-for-individual-developers-on-microsoft-store/).
