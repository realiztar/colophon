# Test A5: fidelity against Chromium and position stability

Part of Phase 0. It measures two things about the book engine (Blitz + our paginator):

- **Fidelity:** whether it draws the CSS that books use the same way a browser does.
- **Stability:** whether a position saved as an EPUB CFI (reading page, highlight, bookmark) keeps showing the same text when the font, line spacing, margins or screen size change.

## Summary

| Measurement | Result |
|---|---|
| CSS sections equal to Chromium | **41 of 49 (84%)**; 3 with minor differences, 5 with failures |
| Positions checked (14 books × 6 configurations) | **261,960 of 261,960 visible on their page**; 0 hidden, 0 failed |
| Round trip of page-start CFIs | 28,330, 0 failed |
| Pages | 70,449, 0 empty, 10 lines cut at the edge (content taller than the page) |

With a default reading font that has its own small caps and two limited fixes in Blitz (table caption and CSS counters), fidelity would reach 44 of 49 (90%), the goal in the plan.

## Method

### Fidelity

- `tools/torture/make_torture.py` builds a test EPUB with 49 sections, one per CSS or HTML feature that appears in real books. It includes an embedded font, another one obfuscated with the IDPF algorithm, PNG and SVG images, and old CSS.
- The `fidelity` example draws the whole document with Blitz, at 364 CSS px wide and scale 2.
- `tools/fidelity/chromium.cjs` draws it in Chromium (Playwright) at the same width. The reader style sheet goes inside `@layer reader`, so that it loses against the book's CSS like a user agent style sheet.
- `tools/fidelity/compare.py` crops each section from both drawings and puts them side by side (Blitz on the left). It also notes the difference in height and in pixels, which is only useful to order the review: the grading is visual.
- The test CSS names the fonts (DejaVu Serif, Sans, Sans Mono), because Chromium resolves `serif` to Liberation Serif and fontconfig to DejaVu Serif.

To reproduce it:

```bash
python3 tools/torture/make_torture.py out/torture
cargo run --release -p colophon-layout --example fidelity -- out/torture/torture.epub out/fidelity
node tools/fidelity/chromium.cjs out/torture/unpacked/OEBPS/torture.xhtml out/fidelity/reader.css out/fidelity/chromium.png out/fidelity/chromium.json
python3 tools/fidelity/compare.py out/fidelity
```

The pairs end up in `out/fidelity/sections/`, the contact sheets in `out/fidelity/sheet-N.png` and the figures in `out/fidelity/scores.txt`.

### Stability

The `stability` example draws each document of each book with six configurations:

- `phone`, `phone-small` and `phone-large`;
- `tablet` and `landscape`;
- `desktop-night`.

The configurations vary the font size, line spacing, page size, margins, justification and hyphenation. The example checks three things:

- **Reading positions:** the start of up to 25 pages per document and configuration is saved as a CFI. That CFI has to lead back to its page, and its text has to be visible on the page that `page_of` gives with any other configuration.
- **Random positions** (like highlights and bookmarks): 40 characters per document, which have to be visible on their page with every configuration.
- **Pagination quality:** empty pages and lines cut by the edge of a page.

The `SHOW_HIDDEN` and `SHOW_CUT` variables list the cases behind each figure.

To reproduce it:

```bash
cargo run --release -p colophon-layout --example stability -- corpus/gutenberg/*.epub corpus/standardebooks/*.epub
```

The corpus has 14 public domain books:

- 6 in Spanish from Project Gutenberg: Quiroga, Galdós, *Don Quijote*, *Niebla*, Darío and an anthology.
- 3 in English from Project Gutenberg: *Alice*, illustrated *Pride and Prejudice* and the bilingual *Don Juan Tenorio*.
- 5 from Standard Ebooks: Sherlock Holmes, *Moby Dick*, *Pride and Prejudice*, Keats and *Alice* with Tenniel's illustrations.

The full run takes 89 s in the development container.

## Results by section

Equal to Chromium: 01–04, 06–09, 11–20, 22–25, 27–33, 35–37, 39–45, 47 and 48. Some have notes:

| Section | Note |
|---|---|
| 04. Underline and strikethrough | The wavy underline sits a bit higher and doesn't skip descenders. |
| 09. Line spacing | Equal because the reader style sheet sets the line spacing. |
| 19. Ordered lists: roman, letters, start | Equal thanks to one of our fixes (see below). Blitz alone, without the fix, draws "□". |
| 24. Separators: hr and asterism | Equal at scale 2. At phone scales it needed a fix (see below). |
| 41. `display: table` for centering | Equal thanks to one of our fixes. Blitz alone, without the fix, loses the text. |

With minor differences:

| Section | Difference |
|---|---|
| 34. `position: relative` | Ignored on inline elements. |
| 38. Links | The border of an `<a>` is missing (Blitz doesn't draw inline borders). |
| 49. Old HTML | `align` and `<center>` work. The color and size of `<font>` are ignored. |

With failures:

| Section | Failure | Possible fix |
|---|---|---|
| 05. Small caps | They only work if the font has `smcp`. DejaVu doesn't have it (FreeSerif and Inter do). `all-small-caps` didn't work even with FreeSerif. | Use a reading font with small caps by default: Literata, Source Serif 4 or Charis SIL, all OFL-licensed. Ask Blitz to synthesize them. |
| 10. `::first-letter` | Not implemented. Degrades well: the letter stays normal. | In Blitz. |
| 21. Table | The caption (`<caption>`) is missing. The row border crosses the cell with `rowspan`. | In Blitz (limited). |
| 26. CSS counters | The generated text is empty. | In Blitz (limited), or compute them ourselves like the list markers. |
| 46. `::first-line` | Not implemented. Degrades well. | In Blitz. |

## Fixes made in Colophon

They are in `crates/colophon-layout/src/compat.rs`. They change inline styles or the already computed geometry, never the DOM structure, so the CFIs are still those of the book's markup.

1. **`display: table` with no rows or cells.** Standard Ebooks uses it to center the epigraphs of section headings. Blitz discards children that aren't table parts, and the text disappeared: in *Moby Dick*, 18 hidden positions. It becomes `flow-root` with `width: fit-content`, which gives the same box.
2. **List markers that Blitz doesn't draw:** roman, greek, latin and `decimal-leading-zero`. We compute the number (respecting `start`, `reversed` and `value`) and set it as a text marker.
3. **Thin borders that rounding erased.** Stylo snaps border widths to device pixels, and then Taffy rounds to CSS pixels. At the fractional scales of almost all phones (2.625, 2.75, 3.5), a 1 px border measures less than one CSS pixel and ends up as 0 or 1 depending on where it falls. That made one in four scene separators disappear. Now a border rounded to 0 stays at 1 CSS px, like those that rounded up.

In pagination (`chapter.rs` and `paginate.rs`):

4. A page that cuts a box shows its border and padding: the top ones on the first page and the bottom ones on the last.
5. An `hr` is an unbreakable box: a scene separator is visible on one of the two pages, never in the gap between them.
6. Images are at most 95% of the page height. That way a caption line or the text that shares its line fits, as in Readium CSS.
7. A position inside generated text (`::before`, `::after`) is assigned to the element that generates it.
8. A position in the gap left by a natural break (an empty element between discarded margins) goes to the next page.

## What is missing in Blitz (to report)

1. Tables: `<caption>` and anonymous table objects. The content of a `display: table` with no rows disappears, and a cell with no row ends up outside the grid.
2. Collapsed borders with `rowspan`: the row border crosses the cell that spans it.
3. `list-style-type`: there are only decimal, latin alphabetic, `cjk-decimal` and bullets.
4. `::first-letter` and `::first-line`.
5. CSS counters (`counter-reset`, `counter-increment`, `counter()`).
6. Synthetic small caps when the font doesn't have `smcp` or `c2sc`, and `all-small-caps`.
7. `position: relative` and borders on inline elements.
8. Presentation attributes of `<font>`: `color` and `size`.
9. Incremental layout doesn't rebuild the children's boxes when the parent's `display` changes. Today we work around it with a full layout when we apply a fix.
10. Rounding to CSS pixels instead of device pixels. Also, the painter skips a box with `overflow: hidden` (like `hr` in the default style sheet) if its rounded overflow area is 0.

## Known limitations

- **Two-column bilingual tables** (*Don Juan Tenorio*, pg5201). A table taller than the page is cut at the edge, and since the lines of one column don't line up with those of the other, the cut splits 8 lines. Idea: fragment each cell with its own clipping.
- **Image at 95% of the page overlapping the next line.** It happens 2 times in illustrated *Pride and Prejudice*, only in landscape. The block goes past the page and gets cut.
- **Small caps:** they depend on the font (see section 05).
