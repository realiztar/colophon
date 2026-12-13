# Experiment D: 3D books

Draws the library's books as 3D hardcovers: a front cover with the real
cover art, a spine, page edges and a back cover. It is a Rust library with
no interface of its own: it draws into an image that the Slint app shows in
place (see `spikes/ui-slint`).

How it works:

- Every book uses the same shape (`src/mesh.rs`): the GPU draws it once per
  book, in a single call for all of them (*instancing*).
- The covers share one layered texture, with smaller versions for books
  that appear small.
- A soft light from the top left. A book at rest shows its cover exactly as
  it is: the light only changes tilted books.
- Each book casts a soft shadow under its outline; the shadow moves away and
  blurs as the book lifts.
- Edges are smoothed with *multisampling* (4 samples per pixel).
- Only the books inside the image are drawn.
- Each book has its own perspective, as in CSS: it looks the same anywhere
  in the grid.
- The cover swings open on the spine.

Positions are in image pixels: each book lands where the interface put its
cover.

## Trying it

```bash
cargo run -p colophon-spike-books3d --example render -- out/books3d
```

It draws test scenes as PNG files (books at rest, tilted, opening, lifted,
and grids of 12, 30 and 100) and times each frame. It works without a
graphics card through a software GPU (Mesa's lavapipe on Linux:
`apt-get install mesa-vulkan-drivers`).

The tests (`cargo test -p colophon-spike-books3d`) draw books and check
pixels: the cover unchanged at rest, the spine when turned one way, the
pages when turned the other, the first page when the book is open, and the
shadow on the side away from the light. Without any GPU they are skipped.

## In the app

The Slint app has a **3D** tab on Windows and Linux (Android comes later).
Slint draws the interface with wgpu and lends the app its own GPU device:
before each frame, the books are drawn into a texture that the screen shows
as an image (two textures take turns: one on screen while the other is
drawn).

- The library's first 12, 30 or 100 books, in a grid that fills the
  available space. The covers come from the app's thumbnails and arrive in
  a cascade.
- The book under the pointer lifts and tilts toward it; with "Tilt all",
  the others follow it a little too.
- A click opens the book: it comes to the center, grows and its cover
  opens. If it has text, the reader grows from the open pages, like a sheet
  filling the window; on the way back the sheet shrinks into the pages, and
  the book closes and returns to its place.
- Everything moves on springs (a little bounce) and is only drawn while
  something moves. With "Reduce motion" there are no animations and no
  group tilt.
- Top right: frames per second, the p95 time between frames, the time spent
  drawing the books, and video memory.

### Flat books

When 3D is not a good idea, the same books lie flat in the same grid, with
a soft shadow. Slint draws them, without the app's GPU device: the book
under the pointer lifts a little and its shadow grows, and a click lifts
the cover and grows the reader from it (on the way back the reader shrinks
and becomes the cover again). The tab's subtitle says why they are flat.
They are flat:

- if Slint could not get wgpu (a computer without Vulkan or Direct3D 12);
- with "Reduce motion" or the computer's battery saver: on Windows, energy
  saver (formerly battery saver); on Linux, the "power saver" power
  profile, reported by the desktop portal (XDG). The app notices when it
  changes;
- if "Flat" was chosen in Settings, "3D books";
- in "Automatic" (the default), if 3D is slow: while the books move, the
  app collects 60 frames, and if the median took more than 25 ms (under
  40 fps) it lays them flat. It does not go back to 3D on its own: choose
  "3D" in Settings.

Each flat book is two draws, the shadow and the cover. The spine shading is
painted into the cover image. With four draws per book (background, cover,
spine and shadow) the 100 flat books ran at 33 fps on lavapipe, slower than
in 3D; with two, at 55.

### Measurements

"Measure performance" measures the books too: with 12, 30 and 100, it moves
the pointer over them for 4 seconds in 3D and another 4 with flat books,
moving from book to book every 90 ms. Then it opens and closes a 3D book
twice, and reports what "Automatic" would do with the batch of 100 books.
It measures both 3D and flat whatever the setting.

On a machine without a graphics card (Linux with lavapipe, which draws on
the CPU, 4 cores, 1100×760 window, debug build):

| Books | 3D | Flat |
|------:|---:|-----:|
| 12 | 36 fps | 58 fps |
| 30 | 38 fps | 58 fps |
| 100 | 33 fps | 55 fps |

With 100 books, 3D uses 51 MB of video memory, and "Automatic" lays them
flat (34 fps, under 40). These are software-GPU numbers: real graphics card
numbers are still missing.

## Turning the page

`src/curl.rs` and `src/curl.wgsl` curl the page as it turns, like paper.
Past a fold line, the sheet rolls over a cylinder that crosses the page.
What has already rolled over the top is shown back side up, with the print
faintly showing through, and reveals the next page under a soft shadow. It
is a single pass that computes every pixel from two textures: the leaving
page and the arriving one.

- Forward, the bottom right corner lifts first, and the fold straightens as
  it crosses.
- Backward is the same in reverse: the previous page comes back from the
  left.
- Edges are smoothed without *multisampling*: each pixel computes how much
  of it the sheet covers.

The example draws five moments of a turn and one backward turn into
`06-page-curl.png`, and times each frame. On lavapipe it takes 15 ms for a
phone page (1080×2100) and 8 ms for a desktop page (900×1200).

In the Slint app it is the "Curl" page animation in Settings, on Windows
and Linux. It uses the same GPU device as the interface, like the books:
when the new page arrives, both pages are uploaded to the GPU and, for
650 ms, each frame draws the turn into a texture that the reader shows on
top. With "Reduce motion" the page changes without animation. "Measure
performance" turns 20 pages this way. On lavapipe it runs at 49 fps, with a
p95 of 26 ms.

The tests in `tests/curl.rs` check that the turn starts on the leaving page
and ends on the arriving one. They also check that halfway through the back
of the sheet and the shadow show, and that a backward turn brings the page
in from the left.
