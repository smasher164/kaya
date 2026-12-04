# The text editor — the design pass

Status: SHIPPED 2026-08-10 (`47bd2ab`) — `guests/go/editor/editor.go`
and `tools/scenes/editor.steps` (with `editortabs.steps`, its files and
tabs, split 2026-12-04 for iOS's launch wall), with legs on all five lanes. E1-E5
below shipped as written; the toolbar the editor asked for came later
(docs/chrome-plan.md, `e6eca3f`).

THE FORCING ARTIFACT ITSELF (Akhil, 2026-07-24; started 2026-08-10,
once its prerequisite list emptied). Written in **Go**, because an
editor in Rust would be kaya testing itself and every awkward corner of
a BINDING would stay invisible.

## §0 — what is already ratified

- **Opens with an EMPTY BUFFER.** No file argument, no picker on
  launch. Saving exists now, so an empty buffer is a complete story:
  type, save-as, keep working.
- **Sublime-shaped**: one buffer filling the window, the menu bar above
  it. ~~**No tabs, no panes** (2026-08-10).~~ Tabs SHIPPED 2026-10-28 at the
  maintainer's request ("so i guess we should add tabbing support to the text
  editor"): one document per tab, each with its own buffer, find bar and
  status line, File > New and Open… into tabs and Close Tab (primary+w)
  asking when unsaved (docs/doctabs-plan.md §5). Still no panes.
- **No syntax highlighting in v1** (2026-08-09). Recorded as a future
  slice; the textarea foundation already put a rich-capable control
  under every platform so it stays cheap.
- **Ordinary regular expressions only** — no backreferences, no
  lookaround. The engine is the APP's (Go's regexp, which is exactly
  that dialect), never the framework's: the framework ships text RANGES
  and the app ships find (ratified 2026-08-06 with a 40-citation
  survey behind it).
- Open, edit, save, save-as, standard shortcuts, keyboard navigation.

## §1 — the decisions (PROPOSED; all five shipped as written 2026-08-10)

### E1 — the surface

Menu bar: **File** (New, Open…, Save, Save As…), **Edit** (Undo, Redo,
Cut, Copy, Paste, Find…). Every one of those is a kaya MENU ROLE that
already exists and already routes — the editor authors almost no
behaviour for cut/copy/paste/undo/redo, which is the point: the
forcing artifact should mostly USE the framework, and where it has to
work around one, that is the finding.

The find bar is an ordinary row of kaya widgets (an entry, prev/next
buttons, a match count) shown and hidden by the app. It is NOT a
framework component — that boundary is the ratified one.

### E2 — the document, and what the app owns

One buffer, one optional destination handle, one dirty flag. The app
owns its text (the uncontrolled contract), folds text_changed into it,
declares `dirty` on the window when its text differs from what was
saved, and clears it on save. Close confirmation is
veto_close + the dialog machinery, composed by the app — the shape the
dirty milestone deliberately did NOT build in.

### E3 — find uses the range primitives, and proves them

Matching is Go's regexp over the app's own text; the matches become
`highlight_ranges`; the current match becomes `select_range` +
`reveal_range`. This is the first REAL consumer of the ranges
milestone, and any friction it hits is a finding worth recording
rather than working around quietly.

### E4 — it ships as a scene, so the matrix owns it

`tools/scenes/editor.steps` + `guests/go/editor/` — one guest, legs on
all five lanes. That buys the editor the same proof every scene gets:
byte-frozen output compared across platforms, and check-steps
demanding a leg wherever the guest can run. An app that only a human
has ever run is an app nobody can change safely.

### E5 — what "done" means for v1

A person can: launch it, type, save-as to a new file, quit and reopen
that file, edit it, undo, save, find with a regex, and be warned about
unsaved work on close. Each of those is a step in the scene, on five
platforms, plus artifacts a human can watch.

### E7 — what the screenshots review found (2026-10-30)

The maintainer's review of the editor on five lanes, light and dark, ruled
these fixed, each with a read that fails without the fix:

- `expect_caret_contrast <field>`: the caret's colour against the ground
  under it, at WCAG 1.4.11's 3:1 floor for non-text contrast. Compose reads
  the window's pixels at the caret over more than one blink (foundation's
  default caret was black on the dark buffer); iOS reads the text view's tint
  against its first opaque background, the Mac its insertion point colour.
  GTK and WinUI answer that the read is a depth slice; the phones' scene
  (editorkeyboard.steps) carries it, dark as well on Android.
- `expect_no_overscroll <textarea>`: with text taller than the viewport, the
  last line ends within one line of the viewport's foot; with text that
  fits, nothing is scrolled. Compose capped every textarea's own scrolling
  viewport at six lines, so a grown one scrolled its last line to the top of
  a 114 px band inside a 291 px box; a textarea grown on a column's axis now
  takes its cell.
- The status bar shows the caret's line and column, as VS Code's does
  ("Ln 51, Col 1", "(2 selected)" with a selection), in a label of its own on
  the right; messages (saved, opened, zoom, font) keep the left label.
- Android's text fields draw at Material's text-field size, bodyLarge
  (16 sp), where they drew at foundation's 14 sp; `expect_scaled` refuses a
  text field whose platform size is under it.

### E8 — the app's own look (docs/looks-plan.md §3.7, BUILT 2026-11-04)

The buffer wears JetBrains Mono, the coding face the app ships and registers
at build, on every platform, unless the user picked a face in Font….
The status bar is the accent's solid strip with a word count beside the
match count and the caret's place; the match count's red is gone, since red
on the strip cannot be read, and its words say what failed. View > Writing
Mode switches every document to the platform's own text face a zoom step up,
with no gutter, its text at a reading measure of 480 points centred in the
buffer; off, the coding face, the gutter and the zoom return. The choice is
the app's preference, kept across launches.

## §2 — sequencing

1. The app + the scene + the mac leg green.
2. Legs on the other four lanes; the matrix.
3. ARTIFACTS: stills and a short film per platform, published — the
   deliverable a remote maintainer can actually inspect.
   STILLS DONE 2026-08-17, in two published pages that carry the editor
   on every platform: "kaya: one hex is the whole brand"
   (https://claude.ai/code/artifact/ff51f6d1-4003-4a5f-b98c-92a47d157452)
   and "kaya: one bit, five bars"
   (https://claude.ai/code/artifact/6235dd79-ab1a-4084-a665-01cdba080e1c),
   both re-shot 2026-08-17 under the modern generation.
   FILMS: DONE 2026-08-17 (ratified wanted the same day) — all five
   platforms, each film a real leg run whose full verdict was required
   before the film counted; the Android one ran twice because its first
   take caught the stale-title defect (fixed same hour, the frame made
   impossible). The films ride the styling artifact.

## §2b — the formatting bar (2026-09-14)

The buffer is `rich` from launch and a Format menu shows a formatting bar over
the widget's own selection; the runs are the widget's, never the file's
(docs/rich-text-plan.md §9). Saving writes the plain text; an interchange
format for the runs is the notes app's question, not the editor's.

2026-10-27 (the maintainer: "those formatting buttons are typically in some menu
bar"): the bar is gone and its acts are the Format menu's items, the way
TextEdit, Pages, Word and Google Docs carry them: Bold, Italic, Underline,
Strikethrough and Code, then a Paragraph Style submenu (Heading 1, Heading 2,
Quote, Body), with Word's and Google Docs' chords (primary+b, i, u,
primary+shift+x, primary+e, primary+alt+1, 2 and 0). On a phone the menu is
the overflow's Format group (DESIGN.md, the window anchor). The document the
editor opens is a short walking journal in place of the dotted fixture; its
numbers are the find's matches.

2026-10-27, later (docs/phone-format-plan.md): the Format menu's styles are
toggles whose check marks are what holds over the selection (the buffer's
`OnSelection`), so Bold on bold text takes it off, and the menu is marked
`keyboard_bar`, so a phone carries its items on the bar above the keyboard.

## §3 — not in v1 (recorded, not forgotten)

Syntax highlighting; tabs and panes; find-and-replace-all across a
selection; recent files (needs the bookmark/persistence machinery the
save plan deliberately left out; built 2026-11-18, docs/restoration-plan.md
SR17, Open Recent); large-file performance work.
