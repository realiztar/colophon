# Checkpoint 1: the book engine

Phase 0, experiment A. It sums up tests A1–A5 and the spike app
(`spikes/reader`), and proposes a decision.

## Verdict

**I recommend option A: Blitz as the engine to lay out the books.**

- It meets the goals that can be measured without your phone.
- On Android it compiles without changes. On an emulator, the spike app goes
  through the whole flow without crashing or freezing. The test found an
  Android hang, already fixed (see "Android").
- Only one data point is missing: the first page on your phone, which has to
  appear in under 1 s. In the development container it takes 10 ms. On the
  emulator, 23–283 ms depending on the book; only right after booting it,
  with Android still busy, did it reach 1.3 s.

| Goal in the plan | Result | |
| --- | --- | --- |
| CSS correct, or with a limited fix, in at least 90% | 41 of 49 sections equal to Chromium (84%). With three limited fixes, 44 of 49 (90%) | ≈ |
| Position (CFI) stable in 100% of the tests | 261,960 of 261,960 positions; 28,330 round trips without failures | ✓ |
| No cut lines and no empty pages | 70,449 pages: none empty; 10 cut lines, in 2 known cases | ≈ |
| No crashes with the corpus | 0 errors with 14 books on desktop; 0 crashes on the emulator with the 4 books in the APK | ✓ |
| First page in under 1 s on your phone | 10 ms in the container and 23–283 ms on the emulator (1.3 s right after booting it); your phone is missing | ? |

The three fixes still needed to reach 90% are:
- a default reading font that has its own small caps;
- table captions (`<caption>`), in Blitz;
- CSS counters, in Blitz or in our code.

The details are in [a5-fidelity.md](a5-fidelity.md).

## Performance

### In the development container

The container has a 2.1 GHz Xeon with 4 cores. The page is that of a
1080 × 2400 px phone at scale 2.625. The figures vary by up to 30%
between runs, because the machine is shared.

| Measurement | Result |
| --- | --- |
| Cold first page (*Pride and Prejudice*) | 10 ms: 3 to lay out and 7 to draw |
| Find the system fonts | 8–10 ms |
| First frame of the app | 35–50 ms |
| Whole *Pride and Prejudice* | 65 documents and 698 pages in 0.7–0.9 s |
| Whole *Moby Dick* | 145 documents and 1,237 pages in 1.0–1.3 s |
| Whole *Don Quijote* | 15 documents and 2,032 pages in 1.5–1.7 s; the longest document has 190 pages and takes 135–165 ms |
| Draw a page with Vello on the CPU | 16–25 ms; 95th percentile: 21–33 ms |
| Draw a page with Skia on the CPU | 4–5 ms; 95th percentile: 5–7 ms |
| Peak memory, with the 4 books | 113 MB |

Skia draws the page 3 to 4 times faster than Vello, with the same
result: 98% of the pixels are equal. The difference is in the
antialiasing of the letter edges, and it isn't visible to the naked eye.
Vello on the GPU can't be measured here because the container has no GPU.

A chapter is laid out whole in one go. That gives the number of pages and
lets you jump to any of them, and even the longest one in the *Quijote*
takes under 0.2 s. On a phone it may take 3 to 10 times longer. If that
were too much, the first page is shown while the rest is laid out in the
background.

### On an Android emulator

The emulator runs in CI: x86_64, Android 14, 1080 × 2400 screen at
scale 2.625. Its numbers don't predict a phone's, but they give the order
of magnitude.

There are three runs. Each one lands on a different GitHub machine, and
times change by up to 3 times between them. The table gives the range of
normal starts. The first one after installing, and above all the first one
after booting the emulator, are slower, because Android is busy with its
own work.

| Measurement | Result |
| --- | --- |
| First frame of the app | 0.2–0.8 s. Freshly installed, 1.3–2.1 s; right after booting the emulator, 3.9 s |
| Cold first page | 23–283 ms depending on the book; the *Quijote* is the slowest. Freshly installed, up to 0.6 s; right after booting, 1.3 s |
| Whole *Pride and Prejudice* | 1.4–2.8 s |
| Whole *Don Quijote* | 2.5–4.1 s; the slowest document, 0.3–0.5 s |
| Draw a page with Vello on the CPU | 37–69 ms; 95th percentile: 50–103 ms |
| Draw a page with Skia on the CPU | 5–8 ms; 95th percentile: 13–14 ms |
| Peak process memory | 212–230 MB, including the Android runtime |
| Vello on the emulator's GPU | 5–12 s per page. The emulator's GPU is software, so this only proves that it doesn't crash |

On the emulator, Skia draws 6 to 13 times faster than Vello on the CPU,
depending on the run.

### On your phone

Missing: this is what the APK measures.

### Size

- **APK:** 26.9 MB, no permissions. It includes the 4 test books (3.6 MB).
  Compressed for download, it takes about 14 MB.
- **Native library:** 23.3 MB without symbols, with LTO and with Skia.
  Compressed, 10.6 MB.
  - LTO (the `dist` profile) shrinks it by 18%: without Skia, from 24.4 to
    19.9 MB. Compiling takes about 5 more minutes.
  - Skia adds 3.4 MB.
  - The largest parts:
    - Stylo, Firefox's CSS engine: about 3–4 MB;
    - the GPU stack (wgpu and naga): about 2 MB;
    - fonts and text (harfrust, read-fonts, skrifa): about 1.2 MB;
    - image decoders: about 0.6 MB.

## Android

- The engine compiles for arm64 without changes: Stylo, Blitz, Vello on the
  CPU and wgpu.
- The spike app is a NativeActivity with no Java code.
- Window and input: winit. Showing each frame: softbuffer.
- The library is 16 KB aligned. Phones with Android 15 or newer that use
  16 KB memory pages need it that way, and Google Play has required it
  since November 2025.
- The APK is built without Gradle, with `tools/android/build-apk.sh`,
  because there is no Java code yet. When the Java module arrives
  (experiment E) we'll see whether Gradle is better or whether to stay with
  the SDK tools (`javac` and `d8`).
- Smoke test on an x86_64 emulator (API 34, Pixel 6 profile), inside CI. It
  passes the whole flow:
  - measure, read, change font and theme, switch to another book;
  - rotate the screen: the app adapts to the new size;
  - switch the system to the dark theme and to another navigation bar: the
    app stays in the same process and responds;
  - exit with Back and come back in;
  - measure Vello on the emulator's GPU;
  - cold start it 8 times: the first frame appears in 0.2–0.8 s;
  - restart the emulator and open it right away. Android applied an overlay
    theme twice while the app was starting, and the app stayed in the same
    process;
  - with "Don't keep activities", send it to the background: the system
    destroyed the activity, and the app noticed it in 10 ms and closed its
    process.
- **A hang the emulator found, already fixed.** Once the app got stuck on
  the splash screen. The thread stacks showed the cause:
  - Android recreated the activity because of a configuration change that
    the manifest didn't declare: `assetsPaths`. It changes when the system
    applies an overlay theme, such as dynamic colors, and Android does that
    shortly after booting. In the system log it is the only undeclared
    change that shows up while the app runs.
  - Before creating it again, Android destroys the old one and waits for the
    app's main function to finish. But winit, the windowing library, ignores
    that notice. Each one was waiting for the other.
  - Fix: the manifest now declares `assetsPaths` and `grammaticalGender`,
    the two missing changes.
  - If the system destroys the activity anyway, the app closes its process
    instead of hanging. When you come back, it starts from scratch.

I'm correcting warning 2 of the plan: I don't have an emulator in the
container, but I do in CI, because GitHub's Linux servers have
virtualization. It is useful for finding crashes and Android errors, not for
measuring performance.

## Risks

1. **Blitz is beta (0.3.0-beta.7).** We pin that exact version.
   - Our fixes are isolated in `colophon-layout/src/compat.rs`.
   - The 10 gaps we found are ready to report to Blitz.
   - Each new version is validated with the A5 tests, which run in about
     two minutes.
2. **Small caps.** They depend on the font. As the default reading font I
   propose Literata, Source Serif 4 or Charis SIL: all three have small
   caps and an OFL license. Bundling it adds about 1–3 MB.
3. **Tables taller than the page.** Today they get cut at the edge. This
   happens in the bilingual *Don Juan Tenorio*. It can be solved by
   fragmenting each cell.
4. **Size.** A 23 MB library is acceptable, but it's worth removing what
   isn't used. For example, the GPU stack (about 2 MB), if in the end
   drawing is done on the CPU.
5. **winit doesn't know what to do when Android destroys the activity.** The
   spike solves it by closing the process. A reading app can live with that
   if it saves the position on every page: when you come back, it opens the
   book where it was. It weighs on experiment B:
   - Dioxus Native uses winit 0.31, still in beta, which doesn't handle that
     notice either.
   - Slint uses android-activity directly and ends its loop when the notice
     arrives. It still needs testing whether it then starts again correctly
     in the same process.

## Changes from the plan

- The APK is built without Gradle for now (see "Android").
- There is an emulator in CI (see "Android").
- Vello on the GPU is measured separately, with a button: if the graphics
  driver fails, the whole app closes.
- I also measured Skia on the CPU, which the plan left as an alternative.
  - The prebuilt binaries of the Rust library work on Android (arm64 and
    x86_64) and on Linux, so Skia doesn't have to be compiled. On Windows it
    also compiles and links, in CI; I haven't run it there yet.
  - It draws 3–4 times faster than Vello on the CPU and adds about 3 MB.
  - I propose choosing between Skia and Vello on the GPU with the numbers
    from your phone and experiment B. Both candidate interfaces can draw
    with Skia: Slint ships it as an option, and Blitz, the base of Dioxus
    Native, is what this spike uses.

- CI uses your GitHub Actions minutes, because the repository is private
  (the free plan includes 2,000 per month; Windows counts double). With a
  full cache it uses:
  - on each push, about 3 minutes: formatting, lints and tests;
  - with `[android]` in the commit message, about 15: it adds the APK and
    the emulator;
  - with `[build]`, about 45: it adds Windows and Linux.

  Without cache, each step takes several times longer: the check alone,
  about 25 minutes. This happens the first time, when changing the Rust
  version and when the cache goes unused for a week.

## What I need from you

1. **Install the APK and send me a screenshot of the results.** It takes
   less than a minute.
   - To install it, open the file on the phone and allow installing apps
     from the browser or the file manager. If Play Protect warns that it
     doesn't know the app, tap "Install anyway": it is signed with a
     development key, not the Google Play one.
   - Then tap "Probar Vello en la GPU" (Test Vello on the GPU) and send me
     another screenshot. If the app closes, that is also a result.
   - If the app stays on the splash screen for more than a few seconds,
     tell me: that is the hang I fixed, and I'd like to know if any case is
     left.
   - If you can, read for a while and tell me what you think of the
     typography, the hyphens and the page turn.
2. **The project license** (question 5 of the plan). Together with Slint it
   defines which license we use. It is needed before closing experiment B.
3. **Optional: the desktop demo.** It is in the artifacts of
   [this CI run](https://github.com/realiztar/colophon/actions/runs/48988206405):
   `colophon-spike-reader-windows` and `colophon-spike-reader-linux`.
   Download it, unzip it and open `colophon-spike-reader`. It does the same
   as the APK, and the `LEEME.txt` file explains the keys. On Windows I've
   only compiled it: if it doesn't start, tell me what the console window
   says.

The phone model and the Android version are no longer needed: the app shows
them on the results screen.

## Next step

Experiments B and C: Slint versus Dioxus Native for the interface, and
dynamic color. I'll continue with that unless you tell me otherwise.
