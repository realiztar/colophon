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
  Discover and Shelf, the books you are reading, Friends and Statistics
  when you use Connect, and your account card at the bottom, whose menu
  holds Settings. The content goes in a rounded panel.
- Medium windows (600 to 960 px): a column of icons with their names.
- Phones: navigation bar at the bottom.
- The library shows a book's card next to the grid from 1180 px.
- A book's page opens inside the content panel, so the side menu stays
  in reach.

## Home

- The date, a greeting based on the time of day and the name you set in
  Settings, and how many books you have in progress.
- "Continue reading": the last book you opened, tinted with the color of
  its cover, with the chapter you are in, the progress, the time left,
  "Continue" (opens the book growing from the cover) and "See the book".
- Three cards: "This week" (minutes read per day, compared with last
  week), the streak of consecutive days and the books finished. Without
  Connect, a card that presents it takes the place of the first two.
- "Keep reading": the other started books.
- "Recently added", "Your collections", "From your friends" (with
  Connect), "Favorites" and "Finished", each shown only when it has
  something.
- "Find your next book", a way into Discover.

Reading time is stored only on the device, in a text file in the app's
data folder (`reading-journal.txt`): seconds per day, where each book is
up to, and which one was last. It counts while the reader is open and
pages are turning; a pause longer than five minutes counts as five.

## Library

- A search box, and filters by status (all, in progress, not started,
  finished, favorites), by collection and by tag; a picker sorts.
- A right click on a cover, or its ⋯ button, opens the book's menu. Its
  parts stand apart with thin lines: reading, the book's details and
  where it goes, friends, the file, and at the end, in red, what removes
  something.
- Edits to a book (title, author, series, description, cover, tags) are
  Colophon's own and live in `shelves.json`; the EPUB file is not
  touched.

## A book's page

The cover, title and author over the colors of the cover; the progress,
the time left and when it was last read; the actions (continue,
favorite, recommend, read together). Below, what the book is about and
its subjects, a table of details, its collections and tags, your review,
and what your friends did with it.
