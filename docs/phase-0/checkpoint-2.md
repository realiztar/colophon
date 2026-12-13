# Checkpoint 2: the interface and dynamic color

Phase 0, experiments B and C. It compares Slint and Dioxus Native with the
same spike app built twice (`spikes/ui-slint` and `spikes/ui-dioxus`, on top
of the shared code in `spikes/ui-common`) and sums up dynamic color
(`crates/colophon-theme`).

## Verdict

**I recommend Slint for the interface, with Blitz inside to draw the
pages.** This is the second rule in the plan: Dioxus Native doesn't pass the
test on Android.

- **Dioxus Native doesn't receive keyboard text on Android.** It gets
  single keys, but not the text the keyboard sends: not the ñ, not
  accents, not ¿ and ¡, not the words Gboard completes or corrects. For an
  app in Spanish this is a blocker. Fixing it means writing the keyboard
  bridge in Java, which Slint already has.
- **Slint passed every emulator test except TalkBack, with no code of our
  own:** keyboard text with ñ, accents, ¿ and ¡, screen rotation, the
  system dark theme, Back, and closing when Android destroys the activity.
  For Dioxus Native I had to add by hand the margins for the system bars,
  the dark theme and closing the app, and even so it didn't follow the
  system's switch to dark theme.
- **On performance, Slint draws each frame with less work and uses about
  40 to 50 MB less memory.** Dioxus Native starts faster on desktop and its
  APK is 4 MB smaller. In both, the book pages are drawn by the same engine
  from experiment A: on Linux they come out equally fast; on the emulator
  they depend on how much CPU the interface leaves them.
- **Neither of them works with TalkBack today.** I propose solving it in
  experiment E, by connecting AccessKit to Slint (see "Risks").
- **Before publishing, Slint's license has to be chosen** (see "What I
  need from you").

| Criterion | Weight | Slint | Dioxus Native |
| --- | --- | --- | --- |
| Stability on Android | 30% | ✓ Keyboard, bars, dark theme and closing out of the box. ✗ TalkBack | ✗ Keyboard text doesn't arrive. ✗ The dark theme didn't change. Bars and closing, by hand. ✗ TalkBack |
| Performance | 25% | ✓ Less work per frame and less memory | ≈ Starts faster on desktop, slower on the emulator |
| Integration with the reader | 20% | Tie | Tie |
| Visual capability | 15% | Tie | Tie |
| Productivity and maintenance | 10% | ✓ Stable, documented, no infrastructure code | ≈ Compiles faster, but it's alpha and comes from GitHub |

Both still need to be measured on your phone: the CI emulator draws without
a GPU, and its frames per second say nothing (see "Performance").

## The two apps

Both do the same thing, with the same code for everything that isn't
interface: the books, the covers, the pages from experiment A, the colors
and the measurements.

- **Library:** 500 test covers in a grid that only creates the visible
  rows. The first four are the real books in the APK (*Pride and
  Prejudice*, *Niebla*, *Moby Dick* and the *Quijote*); the rest are made-up
  covers, which are drawn in the background the first time and then kept.
- **Material 3 layout:** below 600 dp, bar at the bottom; from 600, rail
  on the side; from 840, also the book page in a panel next to the grid.
- **Book page:** it opens with the cover flying from the grid (*hero*
  transition, 300 ms) and takes the colors of the cover.
- **Reader:** the pages from the experiment A engine, with a slide page
  turn (250 ms) or no animation. You turn pages by tapping the sides or
  swiping; the center shows and hides the bars.
- **Settings:** name (the text field for the keyboard test), language
  Spanish or English without restarting, light, dark or automatic mode,
  system color, cover colors, reduce motion, reading theme, page turn and
  font size.
- **Reduce motion:** the switch, or the animation scale at 0 on Android,
  turns off the cover flight and the page slide.
- **Results:** "Measure performance" scrolls the library for 7 s (up to
  2,400 px/s), opens and closes the book page 3 times, turns 20 pages and
  shows frames per second, frame times, page and color times, and memory.

## Stability on Android (30%)

CI installs each APK on an emulator (Android 14, Pixel 6 profile) and does
what a person would do: measures, types in the name field, rotates the
screen, changes the system theme, presses Back, opens the app again and
leaves it in the background with "Don't keep activities".

| Test | Slint | Dioxus Native |
| --- | --- | --- |
| The keyboard appears when tapping the name field | ✓ | ✓ |
| Single keys: "Hola" | ✓ | ✓ |
| Keyboard text: "ñandú ¿qué? ¡sí!" | ✓ | ✗ Doesn't arrive: the field stays at "Hola" |
| Rotate the screen | ✓ Switches to the side rail, without restarting | ✓ Switches to the side rail, without restarting |
| System dark theme, with the app on "Automatic" | ✓ Changes | ✗ Doesn't change |
| Back in the library closes the app | ✓ | ✓ |
| Second start: measures and closes by itself | ✓ | ✓ |
| In the background, with "Don't keep activities" | ✓ Ends its process | ✓ Ends its process |
| Accessibility tree (what TalkBack would read) | ✗ 5 nodes, none with text | ✗ 6 nodes, none with text |
| Crashes, panics or "not responding" | None | None |

![The two apps on the emulator: library, reader, keyboard text and system dark theme](checkpoint-2-screenshots.jpg)

Slint on top, Dioxus Native below. In the third column, Gboard opens in
full with Slint, with the bar where suggestions appear, and in basic mode
with Dioxus Native: a row of numbers and no suggestions. In the fourth,
Slint received "ñandú ¿qué? ¡sí!" and Dioxus Native stayed at "Hola". In
the fifth, the system is already in dark theme: Slint changed and Dioxus
Native didn't.

### The keyboard

An Android keyboard doesn't send keys: it sends text. Gboard delivers whole
words, corrects them, completes them, and the ñ or the é arrive as text, not
as keys. To receive it, the app has to present itself to the keyboard as a
text field (an `InputConnection`, in Java).

- **Slint** ships that piece out of the box: a Java view that talks to the
  keyboard like any Android field, with composing text, selection handles
  and the copy and paste menu.
- **Dioxus Native** uses winit 0.31, which on Android only passes keys. The
  keyboard doesn't find a text field and opens in basic mode, without
  suggestions (you can see it in the screenshots). Single letters arrive;
  text that the keyboard delivers all at once doesn't.

The test types "Hola" with keys (`adb shell input text`) and then
"ñandú ¿qué? ¡sí!" with ADBKeyboard, an open source keyboard that delivers
text through the same path as Gboard.

### What I had to add to Dioxus Native

winit 0.31 on Android leaves several things unsolved. I wrote them myself,
with calls to Java through JNI:

- **The margins for the system bars.** The first version computed them
  from the activity's content area, which with translucent bars takes the
  whole screen: on the emulator, the title ended up under the clock. The
  second asks the window for them.
- **The system dark theme**, which winit doesn't report. My version re-reads
  Android's configuration every time winit reports a change, and on the
  emulator it didn't see the switch to dark. Also, when the system went back
  to light, the status bar icons stayed white on a light background. Slint
  asks Java, and the same would have to be done. I didn't fix it: because
  of the keyboard, Dioxus Native already fails the test.
- **Closing the app.** winit doesn't pass on the notice that Android
  destroyed the activity; without a watchdog thread, Android would show the
  app as "not responding".
- **Back** and the timers.

In Slint, all of that comes built in.

### TalkBack

Neither of them supports it on Android today. uiautomator, which walks the
same tree as TalkBack, finds 5 nodes in Slint and 6 in Dioxus Native, none
with text or a description: TalkBack would have nothing to read.

- Slint 1.19 is accessible on desktop (with AccessKit), but its Android
  part has nothing.
- In Dioxus Native, AccessKit's Android adapter only works with
  GameActivity: with the spike's NativeActivity it would close the app on
  start. That is why the spike app doesn't include it.

## Performance (25%)

### On the CI emulator

The emulator runs without a GPU: it draws with SwiftShader, on the CPU,
shared with the app. That is why both apps crawl at under 10 frames per
second, and that figure says nothing about the phone. The other
measurements are useful to compare the work per frame, memory and startup,
which are measured the same way for both. Animations are turned off on that
emulator, so the book page and the page turn are measured without
animation.

| Measurement | Slint | Dioxus Native |
| --- | --- | --- |
| First start, freshly installed: from the app's code to the first frame | 4.8 s | 5.8 s |
| Cold start, 5 times (median): what Android measures · first frame of the app | 1.1 · 2.6 s | 1.5 · 2.9 s |
| The 500 test covers, the first time | 6.9 s | 8.2 s |
| Draw a frame (median): library · book page · page turn | 36 · 11 · 17 ms | 195 · 182 · 246 ms |
| Book page, from requesting it to having it (median · p95) | 11 · 24 ms | 35 · 53 ms |
| Cover colors (median) | 216 ms | 356 ms |
| Peak memory | 248 MB | 292 MB |
| Memory according to Android (PSS, what counts against the app) | 107 MB | 149 MB |

- **Except for the starts and the covers, the figures are from the second
  start,** with the covers already made, like any day after the first. On
  the first one, with Android still busy after the install, everything
  takes longer, and Slint still comes out ahead.
- **"What Android measures" is the time until the window appears;** the
  app draws its first frame after that.
- **The book page and the cover colors are computed on another thread.**
  On the emulator they compete for the CPU with drawing the interface, and
  that is why they take longer in Dioxus Native. On Linux, with CPU to
  spare, they come out almost the same.
- **Times change from one run to another,** because the emulator shares
  the CI machine. In the two runs that measured, Slint drew each frame with
  less work, used less memory and started sooner. The book page and the
  cover colors came out even in the first one.

### On Linux

The development container: 2.1 GHz Xeon with 4 cores, no GPU, virtual
display, phone-sized window (412 × 892) and optimized build.

| Measurement | Slint | Dioxus Native |
| --- | --- | --- |
| First frame | 383 ms | 212 ms |
| Draw a frame (median): library · book page · page turn | 3.3 · 4.4 · 1.5 ms | 5.5 · 6.9 · 6.9 ms |
| Frames per second: library · book page · page turn | 60 · 56 · 62 | 167 · 142 · 129 |
| Stutters (frames over 33 ms) in the three tests | 3 | 0 |
| Book page (median · p95) | 1.6 · 17.9 ms | 1.5 · 12.6 ms |
| Cover colors (median) | 30 ms | 34 ms |
| Peak memory | 240 MB | 292 MB |

Frames per second can't be compared directly. Slint waits for the display
(60 Hz) and doesn't draw frames that aren't seen. Dioxus Native draws
without waiting, as fast as it can: more frames, and more battery. What can
be compared is the work per frame, lower in Slint in every test.

### Size

| | Slint | Dioxus Native |
| --- | --- | --- |
| arm64 APK (what gets installed) | 30 MB | 26 MB |
| Compressed arm64 APK (what gets downloaded) | 17.4 MB | 14.6 MB |
| Windows: folder with the executable and the 4 books | 38 MB | 30 MB |
| Linux: the compressed package | 22.2 MB | 17.3 MB |

Slint is bigger because the app carries two engines: Slint for the
interface and Blitz for the pages. With Dioxus Native, Blitz does both.
Also:

- Slint ships its own versions of the text libraries, different from
  Blitz's (see "Risks");
- it also compiles Skia for Vulkan, which it doesn't use on Android: it
  draws with OpenGL;
- on desktop it adds wgpu, which in version 1.19 always comes with its Skia
  renderer.

## Integration with the reader (20%)

In both apps the page is an image: the experiment A engine lays it out with
Blitz and draws it with Skia on another thread, and the interface only
shows it. What comes next (selecting, highlighting, tapping a link, opening
a note) has two parts:

1. **Knowing what is under the finger.** This is the engine's job, not the
   interface's: Blitz keeps where each line and each letter ended up. It
   works the same for both.
2. **Drawing on top and showing pop-ups.** The selection, the highlights,
   the handles to stretch the selection and the pop-up note are rectangles
   and boxes over the page. Both do it without trouble: Slint with its
   elements and its `PopupWindow`; Dioxus Native with positioned elements.

The difference is in an architecture detail. Dioxus Native uses the same
engine as the book, so the page could be drawn as vector drawing inside the
same scene, without going through an image. I didn't use that in the spike:
painting on another thread is what keeps the page turn smooth, and with
Dioxus Native that also forces an image. With Slint the page is always an
image or a GPU texture.

Neither of them provides Android's text selection (handles and copy menu)
for custom content: Slint has it only in its text fields, and Dioxus
Native doesn't have it on Android. We have to build it ourselves in either
case.

**Conclusion:** a practical tie. This criterion doesn't separate the
candidates.

## Visual capability (15%)

Both apps did everything the plan asked for, with the same look:
Material 3, cover flying to the book page, sliding pages, shadows,
gradients, vector icons, custom switches and sliders.

- **Slint:** animations declared in the language itself (`animate`,
  states and transitions). For experiment D, its Skia renderer accepts
  OpenGL textures, and wgpu ones as a still unstable feature.
- **Dioxus Native:** real CSS (Stylo, Firefox's): transitions,
  `@keyframes`, transforms, gradients and shadows. Custom widgets that draw
  with AnyRender. Details: the text field doesn't show the hint text
  (`placeholder`).

**Conclusion:** a tie. Dioxus Native is more comfortable for someone who
knows CSS; Slint, more predictable.

## Productivity and maintenance (10%)

| | Slint | Dioxus Native |
| --- | --- | --- |
| Version | 1.19.1, stable, with semantic versioning | 0.8.0-alpha.4, pinned to a GitHub commit; Blitz 0.3 beta; winit 0.31 beta |
| App code | 2,094 lines: 782 of Rust and 1,312 of the Slint language, plus 79 of translations | 2,736 lines: 2,141 of Rust and 595 of CSS |
| Own infrastructure code | about 50 lines, to start on Android | about 520 lines: own startup to measure frames and serve covers (185), timers (172) and, on Android, bars, dark theme and closing (about 165) |
| Dependencies on Android | 362 packages, 293 shared with the other | 365 packages, 293 shared with the other |
| Build from scratch, with LTO, in CI: arm64 APK · Windows · Linux | 10 min · 26 min · 14 min | 7½ min · 17 min · 11½ min |
| Rebuild after changing a style in Settings (debug, container) | 3.3–3.6 s | 2.3–2.4 s |
| Tools | editor extension with live preview | `dx` with hot reload (I didn't try it: the app uses its own startup) |
| Documentation | complete, with an Android guide | scarce for native mode; you have to read the code |
| License | GPL-3.0, free with attribution ("Made with Slint" in About), or commercial | MIT or Apache-2.0 |
| Who maintains it | SixtyFPS GmbH, a company that lives off Slint | DioxusLabs; Blitz, with contributions from several companies |

Slint solved out of the box what I had to write in Dioxus Native. Dioxus
Native is more flexible (it is a browser without JavaScript), but on
Android it depends on beta pieces.

## Dynamic color (experiment C)

It is in `crates/colophon-theme` and both apps use it.

| Goal in the plan | Result | |
| --- | --- | --- |
| Light and dark Material 3 schemes from a seed color | With `material-colors`, the variant Android uses (*tonal spot*). The tests check 9 text and background pairs of each scheme with 28 seeds, in light and in dark: all give 4.5:1 or more | ✓ |
| Android 12+: system palette | Through JNI, the wallpaper accent (`system_accent1_500`), which is re-read when it changes. On the emulator, both apps read the one from the default wallpaper (#007FAC) | ✓ |
| Android < 12: seed color | Yes: with no system palette, Colophon's blue | ✓ |
| Windows: system accent, live | Through WinRT (`UISettings`), with change notifications. It compiles in CI; it still needs to be seen running on your Windows | ? |
| Linux: XDG portal, with fallback seed | `accent-color` and `color-scheme`, with change notifications. In the container there is no portal and it falls back to the seed, as it should; a real desktop is still missing | ≈ |
| Theme from the cover in under 50 ms | The whole path (read the thumbnail, choose the seed, build both schemes), with the interface drawing at the same time: 30–34 ms on Linux. On the emulator, with the CPU busy drawing without a GPU, 216–238 ms with Slint and 356–522 ms with Dioxus Native. Your phone is missing | ≈ |
| Reading themes with contrast of 4.5:1 or more | White, sepia, gray, dark and AMOLED black: the text is at 7:1 or more, and the tests check it | ✓ |

The cover color has a simple fix if the phone doesn't make it under
50 ms: choose the seed only once, when importing the book, and save it
with the book. When opening the book page only the two schemes are left,
which take a few milliseconds.

## Risks

1. **TalkBack.** Neither Slint nor Dioxus Native supports it on Android
   today. Proposal: connect AccessKit's Android adapter to Slint's root
   view, which already has its own Java module. It is limited in scope and
   can be offered to Slint. I'll test it in experiment E, along with the
   rest of the Android bridge.
2. **Slint's license.** It has to be chosen before publishing (see "What I
   need from you").
3. **Two copies of the text stack.** Slint and Blitz use different versions
   of the same font and text libraries (parley 0.12 and 0.14, among
   others). It weighs on size and, if each one loads the system fonts, on
   memory. It gets solved when Slint updates; Skia is already a single
   copy.
4. **Blitz inside Slint.** The page is an image painted on another thread,
   as in the spike. It works, but each page takes memory (about 10 MB at a
   phone's resolution): the reader has to keep few of them.

## Changes from the plan

- **I'm correcting an assumption in the plan.** The plan said that Blitz
  brought the keyboard (through winit) and accessibility (through
  AccessKit) on Android. In today's versions that isn't so: winit 0.31 beta
  doesn't pass keyboard text on Android, and AccessKit's Android adapter
  only works with GameActivity (see "Stability on Android").
- **Dioxus Native comes from GitHub, not from crates.io.** Its latest
  published version (0.8 alpha) uses Blitz beta.6, and the experiment A
  engine needs beta.7 in the same build. It is pinned to a commit.
- **Both apps draw with Skia**, the interface on the GPU (on Android, with
  OpenGL) and the pages on the CPU, as Checkpoint 1 recommended. That way
  the comparison is between frameworks and not between renderers.
- **The keyboard is tested with ADBKeyboard on the emulator.** It is an
  open source keyboard that types what the test sends it, through the same
  path as Gboard. It is only downloaded in CI; it doesn't go into any APK.
- **TalkBack is measured through the accessibility tree**, what Android
  would pass to TalkBack, not with TalkBack listening. I couldn't test
  Orca: the container has no desktop. Both apps include the Linux adapter;
  in the Dioxus one I had to turn it on.
- **CI uses more with two apps.** Your GitHub Actions quota is 2,000
  minutes per month on the free plan, and Windows counts double.
  - Building both apps for Android, Windows and Linux, with an empty cache,
    and testing them on the emulator costs about 220 minutes.
  - This checkpoint added about 410, with the runs that failed. With the
    300 from Checkpoint 1, that's about 710 of this month's 2,000.
  - In the first run, a mention of `[reader]` in the body of a commit
    message also built the experiment A reader: 87 extra minutes. Now tags
    only count in the first line of the message.
  - Now a push cancels the check still running from the previous one.
  - To save quota, Windows is only built for checkpoints.

## What I need from you

1. **Your OK to continue with Slint.** I won't start Phase 1 without your
   OK; I'll do experiments D and E with Slint unless you tell me otherwise.
2. **The license** (question 5 of the plan). With Slint there are three
   paths:
   - **GPL-3.0:** Colophon would be free software under the same license,
     and anyone who distributes it has to publish the code.
   - **Free with attribution** (*Royalty-free* 2.0): Colophon can have any
     license you want, even closed, if it shows the "Made with Slint"
     notice on the About screen, or the Slint logo on the download page. It
     doesn't apply to embedded systems, which isn't our case.
   - **Commercial:** paid, no attribution.

   If you have no preference, I propose free with attribution: it doesn't
   tie Colophon's license and the notice in About doesn't get in the way.
3. **Try both APKs on your phone** and send me screenshots. They are in the
   artifacts of
   [this CI run](https://github.com/realiztar/colophon/actions/runs/49018128594):
   `colophon-spike-slint-android` and `colophon-spike-dioxus-android`. They
   install like the one from Checkpoint 1 and can live alongside it. In
   each app:
   - "Results" → "Measure performance", and a screenshot of the results;
   - "Settings" → the name field: type "ñandú ¿qué? ¡sí!" with your
     keyboard and tell me what appears;
   - if you can, turn on TalkBack for a moment (I expect it to read
     nothing).

   These two are enough: they also measure the pages from experiment A, so
   the reader from Checkpoint 1 is no longer needed.
4. **Optional: Windows.** The Windows versions are in
   [the first run](https://github.com/realiztar/colophon/actions/runs/49012867064):
   `colophon-spike-slint-windows` and `colophon-spike-dioxus-windows`.
   Download them, unzip them and open the executable; `LEEME.txt` explains
   how to measure. On Windows I've only compiled them: if they don't start,
   tell me what the console window says.

## Next step

As the plan says, I'll continue with the next experiment unless you tell me
otherwise. I'll do it with Slint:

- **Experiment D:** 3D books and *page curl*, drawn with wgpu or OpenGL
  inside the Slint interface.
- **Experiment E:** the Android bridge in Java (file picker, "Share" and
  "Open with…", screen on and brightness, Keystore, reduce motion and
  battery saver), and a TalkBack test by connecting AccessKit to Slint.

After that, the final report for Phase 0.
