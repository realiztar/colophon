# Colophon design

The visual direction you approved from the Home mockup, and how it is built
in the Slint spike app (`spikes/ui-slint/ui`).

## Idea

A reading lamp over paper: warm dark, a single accent (the amber of the
bookmark ribbon) and the covers as the source of color. Gentle, purposeful
motion, as in Sosu Music: screens come in rising slightly, numbers count
up, bars grow and the color of a cover tints the card that shows it.

## Colors

| Use | Dark | Light |
| --- | --- | --- |
| Window background | `#12110f` | `#e9e3d8` |
| Content panel | `#181715` | `#f6f2ea` |
| Cards | `#1f1d1a` | `#efe9de` |
| Raised, selection | `#292622` | `#e5ddcf` |
| Text | `#efe9de` | `#1f1c17` |
| Secondary text | `#aaa398` | `#5a5349` |
| Tertiary text | `#8a847a` | `#7a7266` |
| Accent (the ribbon) | `#e3a857` | `#9a6418` |

Colophon starts in dark; in Settings you can choose light or automatic.
With "System color" on, the accent becomes the system's. The tokens live
in `ui/theme.slint` (global `Theme`); the other screens use them through
`Theme.s`.

## Typography

- Instrument Sans (400, 500, 600) for the interface.
- Instrument Serif for titles, the app name and large numbers.

Both are OFL-licensed and are in `assets/fonts` with their license.

## The brand

The bookmark ribbon with the V-shaped tip. It appears in the icon, in the
intro, in the loading indicator, in the progress of the "Continue reading"
card and hanging from the covers of started books: the further along, the
longer it is.

## Motion

- Curve: `cubic-bezier(0.22, 1, 0.36, 1)`, fast start and soft landing.
- Durations: 150 ms for small things (hover, switches), 300 ms for what
  moves within a screen, 450 ms or more for what changes the whole
  screen, 900 ms for one color to tint another.
- Section change: the new screen fades in and rises 10 px in 320 ms.
- The side menu selection slides to the chosen item.
- A book's detail comes in from the right in the side panel, or flies
  from the cover when it takes the whole screen.
- "This week": the total counts up from zero and the bars grow one after
  another each time Home appears.
- No glows, gradients or emojis.
- "Reduce motion" (in Settings or requested by the system) turns all of
  this off, and the intro too.

## Intro and loading

When the app opens, for about two seconds: the ribbon drops, the name
rises letter by letter, the ribbon pulls back and the name flies to its
place in the side menu while the app appears behind it. On narrow screens
the name fades out in place.

While something loads (the covers the first time, the first page of a
book) a small ribbon drops, stays and goes back up, in a 1.3 s cycle.

## Layout

- Wide windows (960 px or more): side menu with the name, Home, Library,
  3D shelf and Measurements, the books you are reading, and Settings at
  the bottom. The content goes in a rounded panel.
- Medium windows (600 to 960 px): a column of icons with their names.
- Phones: navigation bar at the bottom.
- The library shows the detail next to the grid from 1180 px.

## Home

- Greeting based on the time of day and the name you set in Settings.
- "Continue reading": the last book you opened, tinted with the color of
  its cover, with the progress, "Continue" (opens the book growing from
  the cover) and "See the book".
- "Also reading": the other started books.
- "This week": minutes read per day, compared with last week, and the
  streak of consecutive days.

Reading time is stored only on the device, in a text file in the app's
cache folder (`reading-journal.txt`): minutes per day, where each book is
up to, and which one was last. It counts while the reader is open and
pages are turning; a pause longer than five minutes counts as five.
