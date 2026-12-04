//! The interaction test harness: scene scripts as data, one interpreter
//! for every Rust backend. The choreography lives once, in
//! tools/scenes/<scene>.steps, and the SwiftUI and Compose halves
//! interpret the same grammar. `;` is a line separator for transports
//! that cannot carry a newline (an Android intent extra); every step
//! logs its offset from the run's start, relative only, because that
//! transcript is a recording mode's timeline. `kind#index` is HARNESS
//! grammar alone — container creation order is per-language, so
//! tools/check-steps.py rejects every container target except
//! `column#0`/`row#0`.

use crate::vtrace;
use std::time::{Duration, Instant};

/// The scene scripts, embedded from tools/scenes at build time.
pub fn script(scene: &str) -> Option<&'static str> {
    // TWO transports and NO registry — an unknown scene returns None and
    // fails spawn loudly, never falling back to another scene's script.
    // KAYA_SELFTEST_SCRIPT carries the script's TEXT for the interpreters
    // (an iOS bundle or an Android intent has no shared filesystem, and
    // intent extras cannot carry newlines); KAYA_SCENES_DIR/<scene>.steps
    // is the FILE the Rust backends read.
    let scene = if scene == "1" { "milestone2" } else { scene };
    if let Ok(text) = std::env::var("KAYA_SELFTEST_SCRIPT") {
        if !text.trim().is_empty() {
            return Some(Box::leak(text.into_boxed_str()));
        }
    }
    // The repo's own tools/scenes, resolved at COMPILE time so local
    // runs and `cargo test` need no environment.
    let dir = std::env::var("KAYA_SCENES_DIR").unwrap_or_else(|_| {
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/scenes").to_owned()
    });
    let path = std::path::Path::new(&dir).join(format!("{scene}.steps"));
    std::fs::read_to_string(path)
        .ok()
        .map(|t| &*Box::leak(t.into_boxed_str()))
}

/// One widget, named by kind and creation order (`index`; -1 is
/// `#last`) — or by AUTHORED KEY (`kind@id`, the a11y_id the guest
/// declared), which dissolves the creation-order instability that makes
/// container indices per-language (tools/check-steps.py). `kind@id[key]`
/// adds the stamped copy's outermost-first string keys, and `index` is
/// meaningless until the runner normalizes through `Stage::resolve_id`.
#[derive(Clone, Copy, PartialEq)]
pub struct Target {
    pub kind: TargetKind,
    pub index: isize,
    pub id: Option<&'static str>,
    pub keys: Option<&'static str>,
}

/// A target prints as the scene spells it, in every failure sentence and
/// step line (`a_failure_names_its_target_as_the_scene_spells_it`).
impl std::fmt::Debug for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&target_spec(self))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetKind {
    Button,
    Checkbox,
    Slider,
    Entry,
    Label,
    Column,
    /// Rows are targetable under the container convention: only index
    /// 0, only in a scene that keeps exactly one row
    /// (tools/check-steps.py).
    Row,
    Image,
    Progress,
    /// Scroll viewports are targetable under the container convention:
    /// only index 0, only in a scene that keeps exactly one scroll
    /// (tools/check-steps.py).
    Scroll,
    Select,
    /// The radio group: the choice contract in its inline
    /// presentation — same choose/expect verbs as select.
    Radio,
    /// The pickers (docs/datetime-plan.md D8): driven by set_date /
    /// set_time through the platform control, read back by expect_picker.
    DatePicker,
    TimePicker,
    /// The labelled row (docs/forms-plan.md), targetable under the
    /// container convention like Row.
    Labeled,
    /// The search field (docs/search-plan.md): the entry's verbs, plus
    /// clear_search and expect_placeholder.
    Search,
    /// The number field (docs/number-field-plan.md §5): typed, committed on
    /// Return or `unfocus`, stepped by `nudge`, read by `expect` (its text)
    /// and `expect_value` (its committed value).
    NumberField,
    /// The colour picker (docs/color-picker-plan.md §5): driven by
    /// `set_color` through its commit door, read by `expect_color`, sampled
    /// by `expect_ink`'s `center`.
    ColorPicker,
    /// Grids are targetable under the container convention: only index
    /// 0, only in a scene that keeps exactly one grid
    /// (tools/check-steps.py).
    Grid,
    /// The multi-line entry: same set_text/read_text/focus verbs as
    /// the entry, its own registry.
    Textarea,
    /// The drawing surface: the canvas verbs' target, and nothing
    /// else's — a canvas has no text, no value and no activation.
    Canvas,
    /// The range (docs/range-plan.md §5): the slider's verbs with a thumb
    /// word after the target.
    Range,
    /// The video view (docs/media-plan.md §3): `expect_video_ink` reads its
    /// picture from the window server, `ax_action` runs its play and pause.
    Video,
    /// The secure field (docs/secure-entry-plan.md P6): typed by
    /// `type_secret`, read by `expect_masked`, and never by `expect` or
    /// `set_text`.
    SecureField,
    /// The segmented control (docs/segmented-plan.md): the choice contract's
    /// `choose` and `expect`, plus `expect_segments` and
    /// `expect_segment_symbol` read off the platform's own segments.
    Segmented,
    /// The expander (docs/expander-plan.md K15): `toggle` presses its header,
    /// `expect_expanded` reads the header's state and the body's presence.
    Expander,
    /// The surface (docs/capture-plan.md §5): `expect_video_ink` and
    /// `expect_video_box` read the frames it composited as a video view's.
    Surface,
    /// The icon (docs/looks-plan.md §3.1): `expect_symbol` reads the glyph it
    /// draws off the platform, as a button's.
    Icon,
    Layers,
}

/// Text bound for a secure field (docs/secure-entry-plan.md P6). It has no
/// Display, and its Debug names its length alone, so a step echo, a verb
/// trace note or a failure sentence formatting it cannot print it.
#[derive(Clone, PartialEq)]
pub struct Secret(String);

impl Secret {
    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn chars(&self) -> usize {
        self.0.chars().count()
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "<secret: {} chars>", self.chars())
    }
}

/// Why a backend could not answer how many characters a secure field masks.
/// Fixed sentences only: nothing read off the field can ride one
/// (docs/secure-entry-plan.md P6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaskRead {
    NoSuchTarget,
    /// The platform presented this many of the field's characters as
    /// something other than its mask.
    Unmasked(usize),
    /// The platform presented this many of a REVEALED field's characters as
    /// a mask (docs/reveal-plan.md V4).
    Masked(usize),
    Unreadable(&'static str),
}

/// How many characters a masked value shows: a character `type_secret` could
/// have typed is unmasked by definition, and the mask is one glyph (U+F79A
/// on macOS 26, measured 2026-10-07). KayaSwiftUI.swift's kayaMaskCount is
/// the same rule (docs/secure-entry-plan.md P6).
pub fn mask_count(value: &str) -> Result<usize, MaskRead> {
    let unmasked = value.chars().filter(|c| matches!(c, ' '..='~')).count();
    if unmasked > 0 {
        return Err(MaskRead::Unmasked(unmasked));
    }
    let mut glyphs = value.chars();
    if let Some(first) = glyphs.next() {
        if glyphs.any(|c| c != first) {
            return Err(MaskRead::Unreadable("the value mixes glyphs"));
        }
    }
    Ok(value.chars().count())
}

/// How many characters a REVEALED value shows, none of them as a mask: the
/// opposite read of [`mask_count`], over the same line between what
/// `type_secret` can type and what it cannot. KayaSwiftUI.swift's
/// kayaUnmaskedCount is the same rule (docs/reveal-plan.md V4).
pub fn unmasked_count(value: &str) -> Result<usize, MaskRead> {
    let masked = value.chars().filter(|c| !matches!(c, ' '..='~')).count();
    if masked > 0 {
        return Err(MaskRead::Masked(masked));
    }
    Ok(value.chars().count())
}

impl std::fmt::Display for MaskRead {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MaskRead::NoSuchTarget => write!(f, "no such target"),
            MaskRead::Unmasked(n) => write!(
                f,
                "the platform presents {n} of the secure field's characters unmasked"
            ),
            MaskRead::Masked(n) => write!(
                f,
                "the platform masks {n} of the revealed secure field's characters"
            ),
            MaskRead::Unreadable(why) => write!(f, "the mask could not be read: {why}"),
        }
    }
}

/// Which of a range's two thumbs a step drives or reads
/// (docs/range-plan.md §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Thumb {
    Low,
    High,
}

impl Thumb {
    fn parse(word: &str, line: &str) -> Result<Thumb, String> {
        match word {
            "low" => Ok(Thumb::Low),
            "high" => Ok(Thumb::High),
            other => Err(format!("a range's thumb is low or high, not {other:?}: {line:?}")),
        }
    }
}

/// The state an `expect_menu` step asserts, exactly as the steps
/// grammar spells it. One token per axis — an item has several axes at
/// once (a toggle is enabled AND checked), so the step names which one
/// it reads via [`MenuState::aspect`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuState {
    Enabled,
    Disabled,
    Checked,
    Unchecked,
    /// The radio group's selected option index (the choice contract's
    /// 0-based add order), asserted on the GROUP's path.
    Value(usize),
    /// A nested radio group's label drawn as a section heading directly
    /// above its first option, read off the real chrome.
    Titled,
}

/// Which axis of a menu item's state a step reads — what the stage's
/// `menu_state` is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuAspect {
    Enablement,
    Checkedness,
    Value,
    Title,
}

impl MenuState {
    /// The axis this assertion reads.
    pub fn aspect(self) -> MenuAspect {
        match self {
            MenuState::Enabled | MenuState::Disabled => MenuAspect::Enablement,
            MenuState::Checked | MenuState::Unchecked => MenuAspect::Checkedness,
            MenuState::Value(_) => MenuAspect::Value,
            MenuState::Titled => MenuAspect::Title,
        }
    }

    /// The steps grammar's own spelling — what the stage's read is
    /// byte-compared against and what the pass observation echoes.
    pub fn spelling(self) -> String {
        match self {
            MenuState::Enabled => "enabled".to_owned(),
            MenuState::Disabled => "disabled".to_owned(),
            MenuState::Checked => "checked".to_owned(),
            MenuState::Unchecked => "unchecked".to_owned(),
            MenuState::Value(n) => format!("value {n}"),
            MenuState::Titled => "titled".to_owned(),
        }
    }
}

/// One menu of the real bar, for `expect_menu_bar`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BarMenu {
    pub title: String,
    pub items: Vec<BarItem>,
}

/// One visible command of a bar menu: its label, the chord the host shows
/// in its canonical spelling (empty for none), and its standard-command
/// role (empty for none, and for every item the host put there itself).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BarItem {
    pub label: String,
    pub chord: String,
    pub role: String,
}

fn quoted_list(titles: &[String]) -> String {
    titles.iter().map(|t| format!("{t:?}")).collect::<Vec<_>>().join(" ")
}

/// The verdict of `expect_menu_bar`, shared by the Rust backends; the two
/// interpreters carry it word for word (tools/check-verbs.py).
pub fn menu_bar_verdict(want: &[String], bar: &[BarMenu], chords: bool) -> Result<String, String> {
    let titles: Vec<String> = bar.iter().map(|m| m.title.clone()).collect();
    for title in &titles {
        let n = titles.iter().filter(|t| *t == title).count();
        if n > 1 {
            return Err(format!(
                "the menu bar shows {title:?} {n} times: {}",
                quoted_list(&titles)
            ));
        }
    }
    let mut last: Option<(usize, &String)> = None;
    for title in want {
        let Some(at) = titles.iter().position(|t| t == title) else {
            return Err(format!("the menu bar has no {title:?}: {}", quoted_list(&titles)));
        };
        if let Some((before, prev)) = last {
            if at < before {
                return Err(format!(
                    "the menu bar puts {title:?} before {prev:?}: {}",
                    quoted_list(&titles)
                ));
            }
        }
        last = Some((at, title));
    }
    let mut seen: Vec<(&str, &str, &str)> = Vec::new();
    for menu in bar {
        for item in &menu.items {
            let n = menu.items.iter().filter(|i| i.label == item.label).count();
            if n > 1 {
                return Err(format!(
                    "menu {:?} shows {:?} {n} times",
                    menu.title, item.label
                ));
            }
            if chords && !item.role.is_empty() && item.chord.is_empty() {
                return Err(format!(
                    "menu {:?} item {:?} (the {} command) carries no chord",
                    menu.title, item.label, item.role
                ));
            }
            if item.chord.is_empty() {
                continue;
            }
            if let Some((_, other_menu, other)) =
                seen.iter().find(|(chord, _, _)| *chord == item.chord)
            {
                return Err(format!(
                    "the menu bar gives {} to {other_menu:?}>{other:?} and {:?}>{:?}",
                    item.chord, menu.title, item.label
                ));
            }
            seen.push((&item.chord, &menu.title, &item.label));
        }
    }
    Ok(format!("menu bar {} each once", quoted_list(want)))
}

/// `expect_video_box`'s two readings (docs/media-plan.md §3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoBox {
    Ratio(u32, u32),
    Size(u32, u32),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    Settle(u64),
    /// The app thread is ignoring pending occurrences — the stall the
    /// watchdog reports (crate::stall), asserted rather than merely
    /// survived.
    ExpectStall,
    /// The watchdog has NOTHING to report about a healthy app — the
    /// other half of ExpectStall's claim (docs/traps.md, "A watchdog
    /// that reports a stall on a HEALTHY app").
    ExpectNoStall,
    Click(Target),
    /// A row's activating gesture (docs/styling-pass-plan.md Y4, AMENDED
    /// 2026-10-17): on these tiers the click's press twice, each answered.
    DoubleClick(Target),
    Toggle(Target, bool),
    SetValue(Target, f64),
    /// `hold slider#0` / `hold slider#0 at 80`: the platform's pointer goes
    /// down on the slider's thumb, walks to the value when one is named, and
    /// stays down; `release slider#0` lets it up where it is
    /// (docs/media-player-plan.md M10).
    Hold(Target, Option<f64>),
    Release(Target),
    /// Drive a date picker to `2026-09-04` THROUGH the platform control,
    /// so its own committed event fires (docs/datetime-plan.md D8).
    SetDate(Target, crate::Date),
    /// Drive a time picker to `14:30` the same way.
    SetTime(Target, crate::Time),
    /// Read the CONTROL's current value back in fixed digits
    /// (`2026-09-04` / `14:30`) — the one observation for the silent cases
    /// (a programmatic write, GTK's out-of-range snap) where occurrences
    /// and labels can only measure an absence.
    ExpectPicker(Target, String),
    /// A user's colour choice through the picker's commit door, WITHOUT
    /// opening the surface (docs/color-picker-plan.md §5).
    SetColor(Target, crate::Color),
    /// `pick_color <target> RRGGBB`: open the picker's real surface, type
    /// the hex into the surface's own sRGB hex field and close it the way a
    /// user commits (docs/color-picker-plan.md §5, the panel scene).
    PickColor(Target, crate::Color),
    /// The CONTROL's colour, `RRGGBBAA`, read back from the platform
    /// control (expect_picker's shape and reason).
    ExpectColor(Target, String),
    /// The CONTROL's value in the fixed spelling (docs/slider-plan.md S8): a
    /// slider's position or a number field's committed value
    /// (docs/number-field-plan.md §5).
    ExpectValue(Target, String),
    /// Move focus off a number field the way its platform's user does
    /// (docs/number-field-plan.md §5): the commit rides it.
    Unfocus(Target),
    /// One step of a number field through the platform's stepping door,
    /// `true` up (docs/number-field-plan.md §3 rule 6).
    Nudge(Target, bool),
    /// A range's thumb driven through its own control (docs/range-plan.md
    /// §5): `set_value range#0 low 3.2`, one finished gesture.
    SetThumb(Target, Thumb, f64),
    /// One keyboard step of a range's thumb, committed at once.
    NudgeThumb(Target, Thumb, bool),
    /// A thumb's centre as a fraction of its travel from the left (or the
    /// bottom, vertical), two decimals, read from the platform's geometry:
    /// a slider's one thumb, or a range's named one.
    ExpectThumb(Target, Option<Thumb>, String),
    /// One thumb's accessible element, `slider/<label>`.
    ExpectAxThumb(Target, Thumb, String),
    /// Which thumb the platform's own hit test gives a press at the point on
    /// a range's track where the value sits, on the knobs' centre line
    /// (docs/range-plan.md §3 rule 4: at a tie, the side of the shared centre).
    ExpectPressTakes(Target, f64, String),
    SetText(Target, String),
    /// The search field's clear affordance (docs/search-plan.md S5).
    ClearSearch(Target),
    /// The empty field's prompt as the platform shows it (docs/search-plan.md S3).
    ExpectPlaceholder(Target, String),
    /// `type`, for a secure field alone (docs/secure-entry-plan.md P6).
    TypeSecret(Secret),
    /// How many characters the platform shows masked in a secure field.
    ExpectMasked(Target, usize),
    /// How many characters a REVEALED secure field shows, none as its mask:
    /// a count, never the text (docs/reveal-plan.md V4).
    ExpectUnmasked(Target, usize),
    /// The content type a credential field carries, read off the platform's
    /// own property (docs/autofill-plan.md A6): one of [`CONTENT_READS`].
    ExpectContentType(Target, &'static str),
    ExpectHref(Target, String),
    /// Type the text at the FOCUSED widget as REAL PLATFORM KEYSTROKES. A
    /// programmatic write CLEARS the field's native undo history on every
    /// platform (docs/undo-plan.md D7), so a scene built out of set_text
    /// destroys the very history it wants to assert. It takes no target: a
    /// scene puts focus somewhere first and says so with `expect_focused`.
    /// An action, silent like click: it APPENDS and clears nothing.
    Type(String),
    Expect(Target, String),
    /// Expect the container's label children to read, in child order,
    /// the given `|`-joined texts — the observation reorder ops are
    /// verified by (creation-order registries cannot see a move).
    ExpectOrder(Target, String),
    /// Expect a table container's header bar as the TABLE PATH presented
    /// it — "<titles|joined> [^N|vN]" — read from the render's own
    /// record, never the model echo. Headers render at EVERY width
    /// (docs/tables-plan.md), which is what keeps this byte-comparable.
    ExpectColumns(Target, String),
    /// Expect a table's rows as per-row cell label texts: rows
    /// pipe-joined in the toolkit's child order, each row's cells
    /// comma-joined — expect_order one level deeper, for the celled
    /// shape whose moves creation-order registries cannot see.
    ExpectRows(Target, String),
    /// Expect the table's cells to form exactly N leading-edge clusters
    /// AND the table to span its assigned track — the GEOMETRY claim
    /// every backend makes uniformly (docs/tables-plan.md decision 6). A
    /// misaligned column splits its cluster and the count moves; a
    /// content-hugging layout comes up short of its track.
    ExpectColumnEdges(Target, usize),
    /// Expect every header title to lie inside the table's own viewport
    /// along the rows' axis: the header is pinned while the rows scroll
    /// (docs/tables-plan.md, ruled 2026-10-14). The columns' axis is the
    /// overflow ruling's and is not read here.
    ExpectHeaderShown(Target),
    /// Expect the For's REALIZED BAND and its collection's declared
    /// total — `<first> <count> <total>` — read from the tier's own
    /// geometry (docs/virtualization-plan.md §5).
    ExpectWindow(Target, usize, usize),
    /// Scroll the For so the keyed row lands at the viewport's TOP. It
    /// addresses the ROW as data, so an unrealized row scrolls exactly
    /// like a realized one, and the top placement is what makes the first
    /// visible row deterministic on the corrected path.
    ScrollToRow(Target, String),
    /// Drag the source onto the destination through the platform's own
    /// drag arms, in-process where real input is refused (docs/dnd-plan.md
    /// D10). `Some(before)` marks a REORDER: the destination is a row of
    /// the source's own For and the bit says before or onto it. The last
    /// field is where across the destination's width the drop lands, in
    /// percent (`at 25%`); none means its centre.
    Drag(Target, Target, Option<bool>, Option<u32>),
    /// Where across the destination's width the last drop on it landed, as
    /// the `dropped` point the backend reported, in percent of its width
    /// within DROP_ACROSS_TOLERANCE.
    ExpectDropAt(Target, u32),
    /// `drag_file "<path>" to <destination>`: a FOREIGN file drop (D6) —
    /// the path, $TMP/$PID expanded, dropped on the destination as a
    /// source outside this app would drop it, so the picked-table
    /// redemption is what the scene reads. No source in the app, so no
    /// drag_ended.
    DragFile(String, Target),
    /// Click the table's column header at the 0-based index through
    /// the platform's real header path, so it emits sort_requested
    /// (select_section's drive-and-emit precedent).
    HeaderClick(Target, u32),
    /// Expect the widget to hold keyboard focus — the observation the
    /// focus command is verified by.
    ExpectFocused(Target),
    /// `expect_focused secure_field@x eye`: the field's own show/hide toggle
    /// holds keyboard focus (docs/reveal-plan.md V10).
    ExpectEyeFocused(Target),
    /// Expect the container's children to occupy the given `,`-joined
    /// percentages of the main axis.
    ///
    /// SHARES, NEVER SIZES: absolute geometry is a metric, which DESIGN
    /// leaves platform-flavored, so a size assertion could not be
    /// compared byte-for-byte.
    ExpectShares(Target, String),
    /// Expect the mounted root to fill the window's content area — the
    /// one thing shares can NEVER see, since a share is a percentage of
    /// the children's sum and therefore total-invariant.
    ExpectRootFills,
    /// The window content inset, MEASURED: the gap between the padding
    /// container's outer extent and its children's offer, halved, in whole
    /// layout units. Deliberately RELATIVE — GTK's CSD headerbar sits
    /// inside the window's height where macOS's titlebar sits outside it
    /// (docs/styling-plan.md D3). `expect_inset N` reads the WINDOW's pair;
    /// `expect_inset <target> N` reads a CONTAINER's own.
    ExpectInset { target: Option<Target>, units: u32, sides: Option<u32> },
    /// The RESOLVED typeface family, read off the real views rather than
    /// echoed back from the request (docs/styling-plan.md Slice 2b). Every
    /// platform's font API renders SOMETHING for a family it does not have,
    /// so only the TEXT SYSTEM's answer tells a typo, a stale lowering and
    /// a working swap apart. Compared byte-for-byte.
    ExpectTypeface(String),
    /// The app icon's SAMPLED PIXELS, read off the artifact the shell will
    /// draw (docs/app-identity-plan.md I8). FOUR SAMPLES, NOT A HASH: each
    /// platform converts the one PNG its own way, so a hash cannot be one
    /// frozen string across platforms while four unmistakable colours can.
    /// The spelling is the four quadrant centres as uppercase `RRGGBB`,
    /// `/`-joined.
    ExpectAppIcon(String),
    /// THE PRIMARY CANVAS OBSERVABLE: the byte-hash of the canonical
    /// raster (docs/canvas-plan.md §7.1), one frozen string on five
    /// platforms. A HASH IS A TERRIBLE DIAGNOSTIC, so the failure text
    /// prints what was MEASURED beside it — the op count and the ink
    /// bounds — and never a guess about which op moved.
    ExpectDrawingHash(Target, String),
    /// The legible half: how many ops the core replayed and where the ink
    /// landed, as `<ops>/<l>,<t>,<r>,<b>` in hundredths of the canvas's
    /// own box (§7.2).
    ExpectDrawing(Target, String),
    /// The colour at declared probe points on THE BACKEND'S OWN RENDERED
    /// SURFACE (§7.2) — the one check that fails when the blit dropped.
    /// Spelled `"<x,y> <x,y> ... = <RRGGBB>/<RRGGBB>/..."`: the points in
    /// hundredths of the box, then the colours they must sample.
    ExpectInk(Target, String, String),
    /// WHICH SIZE this canvas's raster actually is — `"track"` or
    /// `"viewbox"` (docs/canvas-plan.md §3.2.1). The only canvas observable
    /// a size policy can move: the hash and the ink bounds both come from
    /// the CANONICAL raster, taken at the viewbox by definition. The two
    /// candidates come from opposite sides of the boundary — the backend
    /// measured the track, the guest declared the viewbox.
    ExpectRaster(Target, String),
    /// ADVANCE THE FRAME CLOCK by `n` frames, and let every `tick` canvas
    /// draw for each (docs/canvas-plan.md §15.4). A VERB, NEVER WALL CLOCK:
    /// the core's deterministic step is the only thing that moves a frame,
    /// so a leg's frame count is as reproducible on a loaded machine as on
    /// an idle one. The rate is the core's `KAYA_HARNESS_FRAME_HZ`, so
    /// three harnesses share one clock.
    Frame(u32),
    /// Expect the container's children to span its content box along the
    /// main axis — the leftover-consumption half of the grow contract,
    /// and the blind spot shares cannot see: growers that hold their
    /// weight RATIO at natural size pass every share assertion while
    /// consuming none of the leftover. root_fills cannot see it either.
    ExpectFills(Target),
    ExpectBreadth(Target),
    /// The target resolves to NOTHING — a popped entry's or a destroyed
    /// window's widget may not answer (A TARGET IS A LIVE WIDGET; docs/traps.md).
    /// Keyed only, and resolved in its own arm: None is the pass — which is
    /// why it carries the SPEC (kind, id, keys) and no Target for the
    /// pre-resolution loop to normalize.
    ExpectNoTarget(TargetKind, &'static str, Option<&'static str>),
    /// The inverse: the target sits short of its container's breadth —
    /// the `fill = false` opt-out's observation (docs/layout-knobs-plan.md §1).
    ExpectHugs(Target),
    /// `expect_row_inset <row>`: a declared table row's selection surface
    /// clears its first cell's leading edge and its last cell's trailing edge
    /// by at least the backend's own cell padding (docs/media-player-plan.md
    /// M19: UIKit's and Material's 16, libadwaita's and Fluent's 12, AppKit's
    /// own on the native tier).
    ExpectRowInset(Target),
    /// `expect_row_centered <row>`: every cell of a declared table row sits on
    /// the row's vertical centre within two units (M19).
    ExpectRowCentered(Target),
    /// `expect_text_aligned <a> <b>`: the two targets' text starts at the
    /// same left edge within a point — a button's caption against a label's
    /// text (docs/media-player-plan.md M20 (1): the plain role's label sits
    /// on the text column).
    ExpectTextAligned(Target, Target),
    /// `expect_same_width <a> <b>`: the two targets' laid-out frames are the
    /// same width within a point — two shelf cards bounded to the art's
    /// width (M20 (2)); a reader of a label's lines alone cannot see a card
    /// that kept its title's width.
    ExpectSameWidth(Target, Target),
    /// `expect_same_height <a> <b>`: the two targets' laid-out frames are the
    /// same height within a point — two cards of different content heights in
    /// one row (docs/media-player-plan.md M21); the width read cannot see a
    /// card whose ground stops under its own caption.
    ExpectSameHeight(Target, Target),
    /// Two targets, one comparison: the first's drawn height against the
    /// second's. RELATIONAL BECAUSE A HEIGHT IS NOT PORTABLE — the same
    /// list row draws 46pt on the mac, 56 on the phones, 57 on Windows and
    /// 59 on GTK, so an absolute number would be five numbers and a
    /// comparison inside one scene is none.
    ExpectNotTaller(Target, Target),
    /// One target: a row spends no height its content did not ask for — its
    /// height is its content children's extent plus its own padding. The
    /// WinUI runaway moved every row of a screen together, which no
    /// row-to-row comparison can see (docs/deferred.md's list-row entry).
    ExpectHeightFits(Target),
    /// A filled container's drawn surface, classified as the nearest of the
    /// five tints or `none` (docs/tints-plan.md §4), `overlay`, or the
    /// platform's `hovered` and `selected` surfaces
    /// (docs/styling-pass-plan.md Y9).
    ExpectFill(Target, String),
    /// The pointer over a target, by the platform's own hover route (Y9).
    Hover(Target),
    /// The pointer resting over a target as a person's would, which a
    /// window under the harness ignores (docs/traps.md, a mac card read
    /// hovered under the host's resting pointer).
    RestPointer(Target),
    /// The pointer's button down over a target and held, by the platform's
    /// own route, so a step can read the pressed look before the app's answer
    /// (docs/deferred.md, the mac interaction latency, 1(a)).
    PointerDown(Target),
    /// The held button released where pointer_down pressed it.
    PointerUp,
    /// The window's back affordance's help text as the platform offers it
    /// (docs/deferred.md, the mac interaction latency, 3(b)).
    ExpectBackHelp(Option<u64>, String),
    /// A container's ground read off its pixels: `gradient`, `image` or
    /// `none` (docs/styling-pass-plan.md §5.1).
    ExpectGround(Target, String),
    /// An image's clip read off three pixel probes: `rect`, `rounded` or
    /// `circle` (§5.2).
    ExpectShape(Target, String),
    /// A container's selected state off the accessibility tree (Y4).
    ExpectSelected(Target, bool),
    /// A checkbox's checked state off the accessibility tree, whatever its
    /// role draws it as (docs/media-player-plan.md M8's toggle).
    ExpectChecked(Target, bool),
    /// A label's ink classified against the standalone tints, `none` the
    /// primary text colour (Y7).
    ExpectTint(Target, String),
    /// Whether the primary window's dock is on screen under its panes:
    /// `shown` or `hidden` (Y8).
    ExpectDock(String),
    /// Whether the backend holds a player for the primary window's dock:
    /// `bound` or `none` (docs/media-player-plan.md M17).
    ExpectDockPlayer(String),
    /// The progress line a backend draws at the primary window's dock's top
    /// edge: `none`, or the fraction it shows within DOCK_LINE_TOLERANCE
    /// (docs/media-player-plan.md M17; read on the phones' lanes only).
    ExpectDockLine(String),
    /// `expect_dock_height <points>`: the height of the primary window's dock
    /// bar, less any system inset and progress line under it, within a point
    /// (docs/media-player-plan.md M18; read on the phones' lanes only).
    ExpectDockHeight(f64),
    /// How many LINES a row's children sit on — the runs of children
    /// whose cross-axis boxes overlap (docs/layout-knobs-plan.md §2, the
    /// `wrap` observation).
    ExpectLines(Target, usize),
    /// Expect the container's children to sit at the given cross-axis
    /// placement — the observation the `align` prop is verified by. The
    /// stage CLASSIFIES from geometry rather than reading the prop back:
    /// a backend that ignored the write while the model still carried it
    /// must fail here.
    ExpectAligned(Target, String),
    /// The container's ARRANGEMENT AXIS as rendered — "horizontal" or
    /// "vertical" (docs/adaptive-layout-plan.md §2). Observed from the
    /// backend's own layout state, never the model: a backend that
    /// ignored the write must fail, the expect_aligned rule.
    ExpectAxis(Target, String),
    /// The stacked fold (docs/adaptive-layout-plan.md D7): the child
    /// renders inside the table's viewport (Some) or in its structural
    /// parent (None, spelled `none`). Observed from the backend's own
    /// tree, never the core's model — a backend that ignored the Fold op
    /// must fail, the expect_axis rule.
    ExpectFolded(Target, Option<Target>),
    /// None = the implicit primary (window 0), keeping the
    /// single-window spelling; Some(n) prefixes the observation with
    /// `window#n `.
    ExpectTitle(Option<u64>, String),
    /// The ARM the sections render took ("bar"/"sidebar"), read off the
    /// backend's own stamp — never derived from the declared prop, which
    /// would agree with the lowering by construction. None = the primary;
    /// Some(n) prefixes the observation with `window#n `.
    ExpectSectionsPresentation(Option<u64>, String),
    /// The appearance the PLATFORM reports for the app, "light" or "dark" —
    /// the toolkit read back, never the declared prop (docs/tasks-s2b-plan.md R4).
    ExpectAppearance(String),
    /// The primary window's section count, from the REAL switcher.
    ExpectSections(usize),
    /// The ACTIVE section's title, from the platform's own selection
    /// state — never the scene model's copy.
    ExpectSection(String),
    /// Expect the section row titled `.0` to draw the SEMANTIC ICON named
    /// `.1`, read from the REAL rendered switcher row. The observation is
    /// the SEMANTIC NAME (`"home"`): a scene shared by five lanes cannot
    /// compare `house` against `go-home-symbolic` against `Home`.
    /// Addressed by title across every window, in window order. TOTAL, like
    /// `menu_symbol`: a miss is a retryable non-match, not a panic.
    ExpectSectionSymbol(String, String),
    ExpectSectionBadge(String, String),
    /// Drive the switcher to the section at `index` (add order),
    /// through the platform's real switching path — emits
    /// section_selected like a user's switch.
    SelectSection(usize),
    ExpectWindowSize(Option<u64>, f64, f64),
    /// Expect the surface to be showing the platform's UNSAVED-WORK
    /// affordance, or not (None = the implicit primary). The READ is
    /// per-backend — see [`Stage::window_dirty`], which is where the
    /// per-platform table lives; the SCRIPT is identical everywhere,
    /// which is why this is a verb rather than five platform-flavored
    /// expect_title lines.
    ExpectDirty(Option<u64>, bool),
    /// Whether the window fills its screen, read from the TOOLKIT (the
    /// style mask, the toplevel state, the presenter, the status bar),
    /// never the prop (docs/fullscreen-plan.md §5). None = the primary.
    ExpectFullscreen(Option<u64>, bool),
    /// Drive the platform's OWN door into or out of fullscreen (the green
    /// button on macOS, F11 on GTK and WinUI) — emits fullscreen_changed
    /// like a user's act. The phones have no door and refuse it.
    UserFullscreen(Option<u64>, bool),
    /// Where the window's title bar is, read from the layout: `hidden`,
    /// `shown` above the content, or `overlay` over it (docs/fullscreen-plan.md
    /// §9). GTK's; the linux lane appends it (tools/lib/lanes/linux.py).
    ExpectTitlebar(Option<u64>, Titlebar),
    /// Move the REAL pointer through the platform's input path to a spot in
    /// the window, pressing nothing. GTK's, for the fullscreen bar.
    MovePointer(Option<u64>, PointerSpot),
    /// Drive the window's REAL chrome close (performClose, WM_CLOSE,
    /// gtk close) — the veto grammar's trigger.
    CloseWindow(u64),
    /// The number of live surfaces (primary included).
    ExpectWindows(usize),
    /// Expect a live modal alert (over the target window; None = the
    /// primary) whose REAL presented title matches — read from the
    /// platform dialog, never the request's copy.
    ExpectAlert(Option<u64>, String),
    /// Drive the live alert's REAL answer path: press the action button
    /// (0 or 1) or fire the platform's dismissal (the cancel slot). An
    /// action, silent like click.
    AlertChoose(u32),
    /// The platform's DELIVERED list holds this notification with this
    /// title — read from the platform, never from the request
    /// (docs/tasks-s3-plan.md N5).
    ExpectNotification(u64, String),
    /// The platform's delivered list does NOT hold this id.
    ExpectNoNotification(u64),
    /// The badge the PLATFORM shows on the app's icon reads this text, ""
    /// for none (docs/app-badge-plan.md §4).
    ExpectBadge(String),
    /// The app's mark in a promoted caption, found through UI Automation, and
    /// the window menu a click on it opens, compared with the window's own
    /// system menu (docs/deferred.md, the caption mark's system menu).
    /// Windows'; the windows lane appends it (tools/lib/lanes/win.py MODS).
    ExpectCaptionMenu,
    /// `expect_video_ink video#0 "C83C1E"`: the video view's centre as the
    /// WINDOW SERVER composited it, in sRGB, within VIDEO_INK_TOLERANCE per
    /// channel (docs/media-plan.md §8 ruling 2): a player's picture is in
    /// no process snapshot. `"none"`: the view shows no picture, its centre
    /// reading the ground beside it (docs/media-plan.md §7b).
    ExpectVideoInk(Target, String),
    /// `expect_video_box video#0 "16:9"`: the video view's box as the
    /// platform laid it out has this width:height, its height within one
    /// unit of its width at that ratio (docs/media-plan.md §3, the aspect).
    /// `"320x180"`: the box is that size in the platform's own units, each
    /// side within one unit.
    ExpectVideoBox(Target, VideoBox),
    /// `expect_video_corner video#0 "C83C1E"`: the box's top-left corner,
    /// VIDEO_CORNER_INSET points in on both axes, read as `expect_video_ink`
    /// reads the centre. `"bars"`: the corner is NOT within tolerance of the
    /// centre's reading, so the picture leaves that corner of its box
    /// (docs/media-plan.md §3, `fit` inside an aspect).
    ExpectVideoCorner(Target, String),
    /// `expect_caption video#0 "first cue"`: the caption text the video view
    /// shows now, "" for none — kaya's caption renderer's where kaya draws,
    /// the platform's own cue where it does (docs/media-plan.md §3); never
    /// how it looks.
    ExpectCaption(Target, String),
    /// `ax_action video#0 "Play"`: run the target's named accessibility
    /// action the way an assistive client does.
    AxAction(Target, String),
    /// `session_send pause`: a remote command sent to this app THROUGH THE
    /// SYSTEM, as a media key or the Now Playing controls would
    /// (docs/media-plan.md §5).
    SessionSend(String),
    /// `expect_now_playing "title" playing`: what this app published to the
    /// system's Now Playing, and the playback state it states.
    ExpectNowPlaying(String, String),
    /// `expect_now_playing_art C0432B`: the picture the system holds for
    /// this app's Now Playing, read at half its width and a tenth of its
    /// height within NOW_PLAYING_ART_TOLERANCE per channel, or `none`
    /// (docs/media-player-plan.md M7). A colour, not a size: Android's
    /// system copy of a 600 px cover is 300 px (measured 2026-10-17).
    ExpectNowPlayingArt(String),
    /// `expect_now_playing_app "Aurora Notes"`: the name the system gives the
    /// app whose session it holds as Now Playing (docs/media-player-plan.md
    /// M22 (3)), read where each platform resolves it.
    ExpectNowPlayingApp(String),
    /// `expect_display_awake yes`: whether this process holds the
    /// platform's keep-the-display-awake assertion (§2 rule 5).
    ExpectDisplayAwake(bool),
    /// `expect_player_open 9 no`: whether the platform's own player, the
    /// n-th the app created (counting from 0, in id order), holds an item —
    /// the lazy open (docs/media-plan.md §7d) read off the platform, never
    /// the core.
    ExpectPlayerOpen(usize, bool),
    /// `expect_image_size image@x WxH`: the box the picture is DRAWN in, in
    /// points, rounded (docs/photo-attach-plan.md §5); `expect image@x` reads
    /// the decoded picture.
    ExpectImageSize(Target, String),
    /// `expect_image_phase image@x loading|failed|shown`: the look the arm
    /// DREW — the loading or failed view mounted, or a decoded picture
    /// installed — never the `phase` prop (docs/network-images-plan.md N15).
    ExpectImagePhase(Target, String),
    /// `copy_asset <name> <path>`: a scene's fixture file, the named asset
    /// written through the core's one resolver to a path ($TMP/$PID
    /// expanded), its directory created (docs/photo-attach-plan.md §5).
    CopyAsset(String, String),
    /// `expect_capture <n> "frames WxH RRGGBB, samples F Hz"`: the core's
    /// own statistics of the `n`th live capture (docs/capture-plan.md §7) —
    /// the last second's frame size and centre colour and its dominant
    /// tone, `none` for nothing in that second and `silent` for silence —
    /// so no app reports its own evidence.
    ExpectCapture(u32, String),
    /// `expect_voice <n> "<f> Hz"|"silent"|"none"`: the core's statistics of
    /// what the platform's voice path pulled from the `n`th live voice
    /// output in the last second (docs/capture-plan.md §5), and for anything
    /// heard, the route the backend reported it plays on.
    ExpectVoice(u32, String),
    /// `answer_permission <camera|microphone> <granted|denied>`: what the
    /// synthetic prompt for that kind answers when the app first asks
    /// (docs/capture-plan.md §7), legal while the kind is still `prompt`.
    AnswerPermission(crate::protocol::CaptureKind, crate::protocol::Permission),
    /// `swipe_action <row> "<item>"`: run the row's context item through the
    /// swipe that runs it (docs/swipe-actions-plan.md §4) — the platform's
    /// own swipe where the backend lowers one, the context menu where it
    /// does not (R1, R2).
    SwipeAction(Target, String),
    /// `expect_swipe_actions <row> "<edge>:<label>/..."`: the row's swipe
    /// items read from what the backend lowered each to, `none` for a row
    /// with none (docs/swipe-actions-plan.md §4; `swipe_spec`'s order).
    ExpectSwipeActions(Target, String),
    /// `expect_context_items <target> "<label>|-|<label>"`: the anchor's
    /// context menu as the platform built it, root items in order, `-` a
    /// separator, `none` for none (`context_spec`; docs/media-player-plan.md
    /// M26).
    ExpectContextItems(Target, String),
    /// Choose this emoji in the picker the app's emoji command opened, the
    /// way the picker's own grid would (docs/emoji-picker-plan.md §5).
    PickEmoji(String),
    /// Activate the delivered notification the way the user would where a
    /// test can reach the shade, or through the backend's own activation
    /// path where it cannot (N5). An action, silent like click.
    NotificationActivate(u64),
    /// `notification_reply <id> "text"`: send text from the notification's
    /// reply field, by the route notification_activate takes on each
    /// platform (docs/notification-reply-plan.md §4). An action.
    NotificationReply(u64, String),
    /// Ask the PLATFORM to open this URL from inside the process — the
    /// same door a user's tap takes, so the WARM delivery is measured
    /// through the real machinery with no runner involvement
    /// (docs/app-links-plan.md L5). An ACTION with an answer.
    OpenLink(String),
    /// ACT ONE ENDS HERE (docs/tasks-s9-plan.md R6a). The steps after it
    /// go into the act-two marker, act one's verdict prints as
    /// `KAYA_SELFTEST: ACT 1 …`, and this process exits; the runner then
    /// pushes the platform's own relaunch door and the second process
    /// runs the rest. At most one per scene (tools/check-steps.py).
    ///
    /// THE DOOR IS THE ARGUMENT (docs/tasks-s4-plan.md P5): bare
    /// `relaunch` is the notification door and `relaunch launch` the
    /// plain one — the runner starts the same artifact the way a user
    /// would, with nothing pending. `None` is the bare form.
    /// THE DOOR IS THE ARGUMENT, and `link` carries one of its own: the
    /// URL the runner asks the platform to start this app with
    /// (docs/app-links-plan.md L5).
    Relaunch(Option<String>, Option<String>),
    /// The PLATFORM's own preference store for this process's domain
    /// holds this key with this value, compared as the string form
    /// (`true`/`false`, `{}` Display) — a fresh read, never the core's
    /// memory of what it wrote (docs/tasks-s4-plan.md §4).
    ExpectPref(String, String),
    /// The same store does NOT hold that key. Also the answer for a key
    /// holding another type, which the semantics calls absent.
    ExpectNoPref(String),
    /// Which launch this is, `fresh`, `resumed` or `recovered`
    /// (docs/restoration-plan.md SR15).
    ExpectRestored(String),
    ExpectFileDialog(Option<String>, Vec<String>),
    FileChoose(Option<String>),
    FileDialogGoto(String),
    /// The save dialog's observation: the directory it is REALLY showing
    /// and the name REALLY in its name field, both read from the platform
    /// panel. The name half catches a backend that ignored the name it
    /// was told — a wrong destination whose bytes are all correct, so
    /// every downstream assertion passes.
    ExpectSaveDialog(String, String),
    /// Type a name into the live save dialog's name field — set_text's
    /// tier. Silent, like every action: `expect_save_dialog` reads it
    /// back.
    FileDialogName(String),
    /// Press the live save dialog's own Save (true) or Cancel (false).
    /// The panel's completion runs; nothing is synthesized.
    FileSave(bool),
    /// A FOREIGN process puts something on the system clipboard, so a
    /// read leg is answering content this app did not write — the one
    /// thing a kaya-reads-what-kaya-wrote check cannot be.
    ClipboardSeed(String, String),
    /// A FOREIGN process reads the clipboard back, in one named
    /// representation, and the observation is compared byte for byte.
    ExpectClipboard(String, String),
    /// The number of live alerts (0 or 1 — one per process).
    ExpectAlerts(usize),
    /// The window's navigation-stack depth (None = the implicit
    /// primary; Some(n) prefixes the observation with `window#n `).
    ExpectEntries(Option<u64>, usize),
    /// Drive the window's REAL back affordance (the toolbar back button's
    /// path, the predictive gesture's path): an armed intercept_back entry
    /// emits back_requested and nothing pops; an unarmed top pops and
    /// reports entry_popped. An action, silent like click.
    Back(Option<u64>),
    /// The number of live sheets over the primary window's chain, read
    /// from the platform (docs/sheet-plan.md §4).
    ExpectSheets(usize),
    /// The topmost live sheet's title as the platform holds it (the
    /// sheet window's own title on macOS, the dialog's header elsewhere).
    ExpectSheet(String),
    /// The height the platform reports for the topmost sheet: `medium`
    /// or `large` on the phones, `none` on the desktops.
    ExpectSheetDetent(String),
    /// The text scale the TOOLKIT reports for the process, within 0.01
    /// (docs/compliance-plan.md §2.1): the window's content size category
    /// as a factor on iOS, the density's font scale on Compose, the xft
    /// dpi on GTK, UISettings on WinUI; 1.0 on macOS, which has none.
    ExpectTextScale(f64),
    /// Every live label is allocated at least what its text needs at its
    /// width — the read Apple's Larger Text criteria are about, which no
    /// text expectation can see (docs/compliance-plan.md §4).
    ExpectNoClipping,
    /// The layout direction the toolkit resolved at the root: `ltr` or
    /// `rtl`, read from the platform, never from the knob.
    ExpectDirection(String),
    /// The row's first child sits at the trailing edge: geometry, which
    /// is what mirroring means.
    ExpectMirrored(Target),
    /// The PLATFORM's own locale for the process, as a BCP-47 tag, never
    /// the knob and never the core's latch.
    ExpectLocale(String),
    /// The platform's own clock as the door reads it, `12` or `24`: the
    /// setting a lane flipped through the OS's knob reaching the process
    /// (docs/compliance-plan.md §4, the clock leg).
    ExpectHourCycle(String),
    /// The label's letters are in the named script (`Arab`, `Hebr`,
    /// `Latn`): the check a knob that failed to reach the platform
    /// cannot satisfy.
    ExpectScript(Target, String),
    /// The toast the platform shows, as `"<text>|<action>"` (`"<text>|"`
    /// for none), read off the platform's own surface (docs/toast-plan.md
    /// T13); `ExpectNoToast` is its opposite.
    ExpectToast(String),
    ExpectNoToast,
    /// The platform published the toast's announcement to a listener the
    /// harness holds.
    ExpectToastAnnounced(String),
    /// Press the shown toast's action, or its close, through the platform's
    /// own activation. Actions, silent like click.
    ToastAction,
    ToastClose,
    /// Drive the platform's own cancel path on the topmost sheet (Esc,
    /// the back gesture, a swipe, the close button): an armed
    /// intercept_dismiss sheet emits dismiss_requested and stays; an
    /// unarmed one goes and reports sheet_dismissed. An action, silent.
    DismissSheet,
    /// The titles of the active strip's documents in order, read off the
    /// platform's tabs or the phone's list (docs/doctabs-plan.md §4).
    ExpectDocuments(Vec<String>),
    /// The active document's title, from the platform's own selection.
    ExpectDocument(String),
    /// Whether the titled document's tab shows the unsaved mark.
    ExpectDocumentDirty(String, bool),
    /// Drive the titled document's tab (a phone's row): it becomes active.
    SelectDocument(String),
    /// Drive the titled document's own close affordance.
    CloseDocument(String),
    /// Press the window's "+".
    NewDocument,
    /// Move the titled document into a new native window through the
    /// platform's own tab command; refused where there are no windows.
    MoveToNewWindow(String),
    /// Close the native window holding the active document through its
    /// own chrome close.
    CloseNativeWindow,
    /// Expect the scroll viewport's content to exceed its visible
    /// extent — the observation that pins "there is something to
    /// scroll" (both readings are geometry from the toolkit).
    ExpectOverflow(Target),
    /// Drive the viewport to its end through the toolkit's REAL
    /// scrolling API. An action, silent like click.
    ScrollEnd(Target),
    /// Expect the For in the target to have been scrolled to the row keyed
    /// by the string: the row's top edge at the viewport's top within two
    /// device units, or the row wholly inside a viewport that is at its end
    /// (docs/scroll-to-plan.md S7) — geometry from the toolkit, never a
    /// model copy.
    ExpectScrolledTo(Target, String),
    /// Expect the content's end edge to coincide with the viewport's
    /// (within two device units) — read back from the toolkit, never a
    /// model copy.
    ExpectAtEnd(Target),
    /// The scroll's content starts at its viewport's leading edge, read in
    /// the layout's own direction (docs/hscroll-plan.md §5): the twin that
    /// tells a right-to-left start from an end.
    ExpectAtStart(Target),
    /// Drive the select's REAL selection path to the given option index —
    /// through the toolkit's own change route, so the native handler
    /// emits value_changed. An action, silent like click; `expect
    /// select#N "label"` is the observable.
    Choose(Target, usize),
    /// Every segment's accessible name in order, the selected one in
    /// brackets (`"Day|[Week]|Month"`), read off the platform's own segments
    /// (docs/segmented-plan.md G5).
    ExpectSegments(Target, String),
    /// The SEMANTIC ICON NAME the segment at the 0-based index draws, read
    /// off the platform's own segment (docs/segmented-plan.md G5).
    ExpectSegmentSymbol(Target, usize, String),
    /// `expect_symbol <button|checkbox|icon> "<name>"`: the SEMANTIC ICON NAME a
    /// button, a toggle-role checkbox or an icon draws, read off the platform's
    /// own control (docs/media-player-plan.md M8; M16 (14), the repeat toggle
    /// whose symbol the app swaps; docs/looks-plan.md §3.1).
    ExpectSymbol(Target, String),
    /// `expect_expanded <expander> on|off`: the header's published expanded
    /// state AND the body's presence on screen, read off the platform and
    /// required to agree (docs/expander-plan.md K8).
    ExpectExpanded(Target, bool),
    /// `expect_out_of_reach <target>`: the target sits inside a collapsed
    /// expander, so every other step aimed at it is refused
    /// (docs/expander-plan.md K5).
    ExpectOutOfReach(Target),
    /// `expect_keyboard on|off`: the platform's own software keyboard, read
    /// off the window (docs/safe-area-plan.md A9); a desktop answers off.
    ExpectKeyboard(bool),
    /// `expect_keyboard_bar "<items>"`: the bar above the software keyboard,
    /// read off the platform's tree: `|`-joined labels, `label on` for a
    /// checked toggle, `label>` for a nested menu, `-` for a gap; `none` when
    /// no bar is up (docs/phone-format-plan.md §4).
    ExpectKeyboardBar(String),
    /// `keyboard_bar_press "<label>"`: press that button of the keyboard bar
    /// through the platform's own action route. An action, silent like click.
    KeyboardBarPress(String),
    /// `expect_keyboard_bar_fade on|off`: the trailing fade the bar draws while
    /// its row runs past the right edge (docs/phone-format-plan.md §2), and
    /// only then.
    ExpectKeyboardBarFade(bool),
    /// `scroll_keyboard_bar start|end`: scroll the bar's row to either end, as
    /// a finger's swipe would. An action.
    ScrollKeyboardBar(bool),
    /// `expect_safe <target> [safe|bleeds]`: the target's frame lies inside the
    /// platform's safe area and above the keyboard (`safe`), or, for a widget
    /// with `bleed`, reaches the window's edge on its touching sides (`bleeds`);
    /// read off the platform's frames (docs/safe-area-plan.md A9).
    ExpectSafe(Target, SafeWord),
    /// `expect_insets "<top>/<bottom>"`: each edge's platform inset as a word,
    /// `bar`, `cutout` or `none` (docs/safe-area-plan.md A9).
    ExpectInsets(String),
    /// `expect_ground_reach <container> <top|bottom|both|none>`: which system
    /// bars the container's ground runs under, read off the window's pixels
    /// (docs/safe-area-plan.md A2, A3).
    ExpectGroundReach(Target, String),
    /// `expect_system_bars "<status>/<navigation>"`: whether each system bar's
    /// icons read on what the window draws behind them, `legible`, `illegible`
    /// or `none` for a bar not shown (docs/safe-area-plan.md A2).
    ExpectSystemBars(String),
    /// Expect the grid to lay its children out in exactly N columns with
    /// each column's cells sharing their leading edge — geometry from the
    /// toolkit, never a model copy.
    ExpectGridColumns(Target, usize),
    /// `expect_cells_even <grid>`: the grid's cells as laid out are one width,
    /// each row's one top and one height, with one gap across and one down
    /// (docs/media-player-plan.md M16 (1)), read through [`cells_even`].
    ExpectCellsEven(Target),
    /// `expect_text_lines <label> <n> <truncated|whole>`: how many lines the
    /// label is drawn in and whether its text was cut short with the
    /// platform's ellipsis, read off the toolkit's own text layout
    /// (docs/media-player-plan.md M16 (2), `max_lines`).
    ExpectTextLines(Target, usize, bool),
    /// `expect_width <target> <points>`: the control's drawn width, never its
    /// track, within a point (docs/media-player-plan.md M16 (17), a slider's
    /// `max_width`), or a container's laid-out width (a sidebar's, docs/traps.md,
    /// the two-pane sidebar fell to SwiftUI's floor). Points are every
    /// toolkit's logical unit.
    ExpectWidth(Target, f64),
    /// `expect_gap <upper> <lower> <points>`: from the upper target's bottom
    /// edge to the lower one's top, within a point, which is how a hidden
    /// section that takes no space is read (docs/media-player-plan.md M16 (3)).
    ExpectGap(Target, Target, f64),
    /// `expect_no_overlap`: no visible label or button is drawn over another,
    /// their laid-out window frames read off the toolkit (docs/media-player-plan.md
    /// M16 (34): a caption squashed under a table passed expect_no_clipping).
    ExpectNoOverlap,
    /// `expect_ground_color <container> "light RRGGBB dark RRGGBB"`: the
    /// gradient ground's drawn top, its own probe 4 units in from the top and
    /// right, within [`GROUND_COLOR_TOLERANCE`] of the colour for the mode the
    /// window reads (docs/media-player-plan.md M16 (35)).
    ExpectGroundColor(Target, u32, u32),
    /// `expect_ground_fade <container>`: the gradient ground's last row, 4
    /// units in from the right, within [`GROUND_FADE_TOLERANCE`] of the page
    /// one unit under the container (docs/styling-pass-plan.md Y2's fade).
    ExpectGroundFade(Target),
    /// `expect_fill_color <container> "RRGGBB on white|black"`: a colour
    /// fill's drawn surface at `expect_fill`'s probe within
    /// [`GROUND_COLOR_TOLERANCE`] of the colour the app chose, and the text on
    /// it white or black, read off the ink in the container's frame
    /// (docs/looks-plan.md §3.2).
    ExpectFillColor(Target, u32, Option<bool>),
    /// `expect_corner <container> capsule|card`: a filled container's drawn
    /// corner, read off the window's pixels along its top-leading diagonal, is
    /// nearer half its height (a capsule, one line tall) or the platform's
    /// card radius (docs/looks-plan.md §6). Where the two coincide within
    /// [`CORNER_COINCIDE`] the shape is both, and reads as a capsule.
    ExpectCorner(Target, bool),
    /// Drive the REAL activation path of the menu item at the `>`-joined
    /// label path — resolved wherever the item surfaced: the bar (or its
    /// phone overflow), or the OPEN context menu after a context_open. The
    /// platform's own action route fires, so the native handler emits
    /// menu_activated / menu_toggled / menu_value_changed. An action,
    /// silent like click.
    MenuActivate(String),
    /// Open the context menu attached to the live widget through the
    /// platform's own gesture route (right-click, long-press) — the
    /// following menu_activate resolves against the OPEN menu. An action,
    /// silent like click.
    ContextOpen(Target),
    /// Draw the menu bar's menu at the `>`-joined path open, each submenu on
    /// the way opened in turn, and leave it showing: the hand tools'
    /// photograph of a menu (tools/linux/shot-gtk.py --then, the VM's
    /// window shot). GTK's and WinUI's; the interpreters refuse it.
    MenuOpen(String),
    /// The menu item's state along one axis (enablement, checkedness,
    /// or the radio group's value), from the platform's REAL menu
    /// chrome — never the scene model's copy.
    ExpectMenu(String, MenuState),
    /// Expect the menu item at the path to carry the SEMANTIC ICON of that
    /// name, read from the platform's REAL menu chrome (docs/styling-plan.md
    /// D6). THE OBSERVATION IS THE ACCESSIBILITY DESCRIPTION, not the
    /// platform's glyph string: a scene shared by five lanes cannot compare
    /// `doc.on.doc` against `content_copy`. TOTAL, like menu_state: a
    /// missing item or image reads as a short description, not a panic.
    ExpectMenuSymbol(String, String),
    /// The target's accessibility ROLE and spoken LABEL, read from the
    /// platform's OWN accessibility peer — NSAccessibility /
    /// UIAccessibility, AccessibilityNodeInfo, FrameworkElementAutomationPeer,
    /// GtkAccessible — never the scene model. Spelled `<role>/<label>`;
    /// role is each platform's vocabulary normalized to a closed set.
    ExpectAx(Target, String),
    /// The control's HINT — what activating it does. Its own verb
    /// because expect_ax's `<role>/<label>` spelling is byte-frozen in
    /// every scene; see the parse arm.
    ExpectAxHint(Target, String),
    /// The control's HELP TEXT as the platform offers it (docs/tooltip-plan.md T5).
    ExpectHelp(Target, String),
    /// The tooltip the platform draws at the target's centre (docs/tooltip-plan.md §6).
    ExpectTooltip(Target, String),
    ExpectMenus(usize),
    /// The REAL menu bar (docs/deferred.md, the Mac bar's doubled File, Edit
    /// and View): no title on it twice, the listed catalog menus on it in
    /// this order, no command or chord twice, and on a host whose menus draw
    /// chords every standard-command role item carrying one.
    ExpectMenuBar(Vec<String>),
    /// How the window catalog is CURRENTLY presented, spelled
    /// `<size class>/<presentation>`. THE PAIR is the assertion on purpose:
    /// neither half alone catches a regular-width window wearing the
    /// compact lowering (DESIGN.md, "Form factor and adaptivity"). `None` —
    /// the BARE form a SHARED scene can carry — asserts only the invariant,
    /// asymmetrically: a compact window showing a bar is legitimate.
    ExpectMenuPresentation(Option<String>),
    /// The window's toolbar, BARE INVARIANT form: the promoted set is
    /// really in this window's chrome and the remainder is reachable. A
    /// COUNT CANNOT RIDE A SHARED SCENE — k is the platform's own number.
    /// The backend answers `<promoted found>/<promoted>/<items>/<home>`,
    /// and the third number is what makes "no chrome at all" and "a chrome
    /// whose items are not these" different sentences (docs/traps.md: "the
    /// promotion list reached no toolbar").
    ExpectToolbar,
    /// One toolbar item's ASPECT, read off the REAL chrome and never off
    /// the promotion list. ENABLEMENT IS PER-PLATFORM MEASURED:
    /// `NSToolbarItem.isEnabled` stays `true` for a visibly disabled
    /// SwiftUI toolbar button (measured 2026-08-16,
    /// docs/chrome/toolbar-mac.md §2.3), so each backend reads the property
    /// its own disable moves and names it at the arm.
    ExpectToolbarItem(String, String),
    /// Drive the platform's key-equivalent dispatch for a canonical
    /// shortcut spelling — at minimum the same table the platform's own
    /// key event traverses, emitting the SAME menu_activated the item's
    /// direct activation would. An action, silent like click.
    Shortcut(String),
    /// Drive the window's REAL resize — the path a user's drag takes, not
    /// a model write — so the SIZE CLASS changes and the adaptive arms
    /// re-run. `None` targets the implicit primary. Capability-rejected on
    /// the phone hosts: a phone window has no size to command.
    ResizeWindow(Option<u64>, f64, f64),
    /// The primary window's sidebar divider dragged by the user's own route
    /// until the sidebar is this wide (docs/tasks-s4-plan.md P8).
    DragSidebar(f64),
    /// The primary window's sidebar column width, read off the platform's
    /// split view.
    ExpectSidebarWidth(f64),
    /// The window's live list-detail presentation,
    /// `<size class>/<presentation>` with presentations `split` and
    /// `stacked`. `None` — the BARE form a SHARED scene can carry — asserts
    /// only the invariant, ASYMMETRIC like expect_menu_presentation: a
    /// regular window must not show one pane while its stack holds two.
    ExpectSplit(Option<String>),
    /// The window's visible PANES, `<size class>/<positions>` with
    /// positions the ascending stack indices on screen (0 = the base root,
    /// j = entry j-1; docs/multicolumn-plan.md D4). Positions, not a
    /// count: the defect this gates is a lowering showing the WRONG panes.
    /// `None` — the BARE form a SHARED scene can carry — asserts
    /// expect_split's own asymmetric invariant.
    ExpectPanes(Option<String>),
    /// The textarea's DECORATED RANGES, read from the platform's own text
    /// layer, `<start>:<end>=<covered text>` per range, `|`-joined
    /// ascending. BOTH HALVES, and the second is the guard: offsets alone
    /// agree with themselves, since two symmetric conversion mistakes cancel
    /// while the highlight visibly covers the wrong characters. The COVERED
    /// TEXT has no arithmetic in it.
    ExpectHighlights(Target, String),
    /// The textarea's SELECTION, in the same `<start>:<end>=<text>`
    /// spelling as ExpectHighlights and for the same reason. A caret
    /// reads as `12:12=`.
    ExpectSelection(Target, String),
    /// Whether a range is inside the textarea's VIEWPORT: `visible` or
    /// `offscreen`. CONTAINMENT AND NOT THE VIEWPORT ITSELF, which
    /// differs per lane. The `offscreen` spelling keeps the assertion
    /// from being vacuous — a scene asserts it BEFORE the reveal, so a
    /// document short enough to be entirely visible fails the leg.
    ExpectRevealed(Target, TextRange, String),
    /// A textarea's line-number gutter against the text beside it
    /// (docs/code-surface-plan.md G5): `off`, `on`, `shows N`, `hides N` or
    /// `wraps N`. Every reading but `off` also holds each visible line
    /// fragment to its number: a logical line's first fragment carries its
    /// own, a wrapped continuation none.
    ExpectGutter(Target, GutterClause),
    /// A textarea is not scrolled past its end: with text taller than the
    /// viewport, its last line ends within one line of the viewport's foot;
    /// with text that fits, it is not scrolled at all.
    ExpectNoOverscroll(Target),
    /// A text field's caret colour against the ground it is drawn on, held to
    /// [`CARET_CONTRAST_FLOOR`].
    ExpectCaretContrast(Target),
    /// The face a text kind's toolkit RESOLVED, `monospaced` or
    /// `proportional` (docs/code-surface-plan.md M4).
    ExpectFace(Target, String),
    /// A textarea's reading measure (docs/looks-plan.md §3.8): its text
    /// column is the smaller of this width and what the box leaves it,
    /// within 2 units, and sits centred in the box.
    ExpectMeasure(Target, f64),
    /// The face a text kind (or a range of a textarea's text) DRAWS:
    /// weight class, slope and width, and whether kaya or the toolkit
    /// synthesized a slope or a bold, read off the resolved font, never
    /// the props (docs/font-picker-plan.md §2.5).
    /// The face is the step's words, or the words the label shows.
    ExpectFontFace(Target, Option<TextRange>, Option<FaceWords>, Option<Target>),
    /// Drive the open font picker the way each lane can: choose a family
    /// and face and press Choose, or cancel (docs/font-picker-plan.md §7).
    PickFont(PickWant),
    /// The font picker `open`, `closed`, or open listing monospaced
    /// families only (`code_only`; docs/font-picker-plan.md §7).
    ExpectFontDialog(String),
    /// A text kind's resolved size against the size the platform gives it
    /// now, as a multiple (docs/code-surface-plan.md S3).
    ExpectScaled(Target, f64),
    /// The weight a text kind DRAWS a range at, `bold` or `regular`: a bold
    /// face and a synthesized emboldening both draw bold
    /// (docs/phone-format-plan.md §6).
    ExpectWeight(Target, TextRange, String),
    /// Start an input-method COMPOSITION in the target with this marked
    /// text — the mid-word IME state no other verb can reach (`type` is
    /// printable ASCII by contract). The text is MARKED, not committed:
    /// displayed, not in the widget's value, and the app has been told
    /// nothing. It exists so a scene can prove that select_range refuses
    /// to run over it (docs/ranges-plan.md D4).
    Compose(Target, String),
    /// `format <target> <start:end> <name>[=<value>] [off]` — bytes; the
    /// widget's own act over that selection (docs/rich-text-plan.md R9).
    Format(Target, TextRange, String, String, bool),
    /// `expect_runs <target> "<runs>"` — the CORE's attribute runs.
    ExpectRuns(Target, String),
    /// `expect_edit <target> "<edit>"` — the last text_edited the core published.
    ExpectEdit(Target, String),
    /// `press return` — one named key as a real keystroke at whatever holds
    /// focus, the way `type` types (docs/rich-text-plan.md R10). A line
    /// break is a COMMAND whose meaning the widget decides, so it is not
    /// `type`'s to carry (tools/check-steps.py).
    Press(String),
    /// `select_text <target> <start:end>` — bytes; the widget takes the
    /// keyboard and that selection as a user's click would leave them.
    SelectText(Target, TextRange),
    /// `expect_markers <target> "<start:level marker|...>"` — the list
    /// markers the ARM drew (docs/rich-document-plan.md §11), refused naming
    /// both when its record disagrees with the core's numbering.
    ExpectMarkers(Target, String),
    /// `expect_ax_item <target> "<said>"` — what the platform's accessibility
    /// tree tells of the list item holding the caret beyond its text
    /// (docs/rich-document-plan.md RD18), `<none>` when it tells nothing.
    ExpectAxItem(Target, String),
    /// `expect_ax_text <target> "<text>"` — the text the platform's
    /// accessibility tree gives a screen reader for the field, newlines and
    /// all (RD18's accessibility-only text on Compose).
    ExpectAxText(Target, String),
    /// `click_marker <target> <start>` — a real click on the drawn marker of
    /// the paragraph starting at that byte (a checklist item's box).
    ClickMarker(Target, u64),
    /// `pick_text_color <target> "<RRGGBB | light RRGGBB dark RRGGBB>"` — the
    /// presented text colour picker driven as a user's pick, the colour the
    /// user picks in each appearance.
    PickTextColor(Target, String),
    /// `expect_text_ink <target> <start:end> "light RRGGBB dark RRGGBB"` — a
    /// run's glyphs as the window drew them in the current appearance.
    ExpectTextInk(Target, TextRange, String),
    /// `expect_text_ground <target> <start:end> "light RRGGBB dark RRGGBB"` —
    /// the commonest colour inside a run's cells as the window drew them, in
    /// the current appearance (docs/highlight-plan.md §4).
    ExpectTextGround(Target, TextRange, String),
    /// `expect_placed <overlay> "<place> <inset>"` — the overlay's drawn frame
    /// against the box its layers container's base drew, classified by
    /// [`classify_placed`] (docs/layering-plan.md LY13).
    ExpectPlaced(Target, String),
    /// `tap_at <target> <place>` — a real pointer event at that place of the
    /// target's frame; the scene reads which handler answered.
    TapAt(Target, String),
    /// `expect_ax_order <target> <target> ...` — the targets in the order the
    /// platform's own screen reader traversal reaches them (LY8).
    ExpectAxOrder(Vec<Target>),
}

/// A range in a harness assertion, in the same UTF-8 byte offsets the
/// protocol carries. Its own type so a verb cannot take two loose
/// integers in the wrong order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextRange {
    pub start: u64,
    pub stop: u64,
}

impl Step {
    /// Every Target this step carries, for the runner's kind@id
    /// normalization.
    fn targets_mut(&mut self) -> Vec<&mut Target> {
        match self {
            Step::Click(t)
            | Step::DoubleClick(t)
            | Step::ExpectFocused(t)
            | Step::ExpectEyeFocused(t)
            | Step::ExpectFills(t)
            | Step::ExpectBreadth(t)
            | Step::ExpectHugs(t)
            | Step::ExpectRowInset(t)
            | Step::ExpectRowCentered(t)
            | Step::ExpectLines(t, _)
            | Step::ExpectOverflow(t)
            | Step::ScrollEnd(t)
            | Step::ExpectAtEnd(t)
            | Step::ExpectAtStart(t)
            | Step::ExpectScrolledTo(t, _)
            | Step::ClearSearch(t)
            | Step::Unfocus(t)
            | Step::Nudge(t, _)
            | Step::SetThumb(t, _, _)
            | Step::NudgeThumb(t, _, _)
            | Step::ExpectThumb(t, _, _)
            | Step::ExpectAxThumb(t, _, _)
            | Step::ExpectPressTakes(t, _, _)
            | Step::ContextOpen(t)
            | Step::ExpectHeightFits(t)
            | Step::Hover(t)
            | Step::RestPointer(t)
            | Step::PointerDown(t)
            | Step::ExpectGround(t, _)
            | Step::ExpectGroundReach(t, _)
            | Step::ExpectShape(t, _)
            | Step::ExpectSelected(t, _)
            | Step::ExpectChecked(t, _)
            | Step::ExpectTint(t, _)
            | Step::ExpectFill(t, _) => vec![t],
            Step::ExpectNotTaller(a, b) => vec![a, b],
            Step::ExpectGap(a, b, _) => vec![a, b],
            Step::ExpectTextAligned(a, b) => vec![a, b],
            Step::ExpectSameWidth(a, b) => vec![a, b],
            Step::ExpectSameHeight(a, b) => vec![a, b],
            Step::Toggle(t, _)
            | Step::SetValue(t, _)
            | Step::Hold(t, _)
            | Step::Release(t)
            | Step::SetDate(t, _)
            | Step::SetTime(t, _)
            | Step::ExpectPicker(t, _)
            | Step::SetColor(t, _)
            | Step::PickColor(t, _)
            | Step::ExpectColor(t, _)
            | Step::ExpectValue(t, _)
            | Step::SetText(t, _)
            | Step::Expect(t, _)
            | Step::ExpectImageSize(t, _)
            | Step::ExpectImagePhase(t, _)
            | Step::ExpectVideoInk(t, _)
            | Step::ExpectVideoBox(t, ..)
            | Step::ExpectVideoCorner(t, _)
            | Step::ExpectCaption(t, _)
            | Step::AxAction(t, _)
            | Step::SwipeAction(t, _)
            | Step::ExpectSwipeActions(t, _)
            | Step::ExpectContextItems(t, _)
            | Step::ExpectOrder(t, _)
            | Step::ExpectColumns(t, _)
            | Step::ExpectRows(t, _)
            | Step::ExpectColumnEdges(t, _)
            | Step::ExpectHeaderShown(t)
            | Step::ScrollToRow(t, _)
            | Step::HeaderClick(t, _)
            | Step::ExpectShares(t, _)
            | Step::ExpectAligned(t, _)
            | Step::ExpectAxis(t, _)
            | Step::Choose(t, _)
            | Step::ExpectSegments(t, _)
            | Step::ExpectSegmentSymbol(t, _, _)
            | Step::ExpectSymbol(t, _)
            | Step::ExpectExpanded(t, _)
            | Step::ExpectOutOfReach(t)
            | Step::ExpectSafe(t, _)
            | Step::ExpectGridColumns(t, _)
            | Step::ExpectCellsEven(t)
            | Step::ExpectTextLines(t, _, _)
            | Step::ExpectWidth(t, _)
            | Step::ExpectGroundColor(t, _, _)
            | Step::ExpectGroundFade(t)
            | Step::ExpectFillColor(t, _, _)
            | Step::ExpectCorner(t, _)
            | Step::ExpectAx(t, _)
            | Step::ExpectAxHint(t, _)
            | Step::ExpectHelp(t, _)
            | Step::ExpectTooltip(t, _)
            | Step::ExpectPlaceholder(t, _)
            | Step::ExpectMasked(t, _)
            | Step::ExpectUnmasked(t, _)
            | Step::ExpectContentType(t, _)
            | Step::ExpectHref(t, _)
            | Step::ExpectMirrored(t)
            | Step::ExpectScript(t, _)
            | Step::ExpectHighlights(t, _)
            | Step::ExpectSelection(t, _)
            | Step::ExpectDrawingHash(t, _)
            | Step::ExpectDrawing(t, _)
            | Step::ExpectRaster(t, _)
            | Step::Compose(t, _)
            | Step::Format(t, ..)
            | Step::ExpectRuns(t, _)
            | Step::ExpectEdit(t, _)
            | Step::SelectText(t, _)
            | Step::ExpectMarkers(t, _)
            | Step::ExpectAxItem(t, _)
            | Step::ExpectAxText(t, _)
            | Step::ClickMarker(t, _)
            | Step::PickTextColor(t, _)
            | Step::ExpectTextInk(t, ..)
            | Step::ExpectTextGround(t, ..)
            | Step::ExpectPlaced(t, _)
            | Step::TapAt(t, _) => vec![t],
            Step::ExpectAxOrder(ts) => ts.iter_mut().collect(),
            // BOTH ENDS OF A DRAG NORMALIZE. Handing the loop above the
            // source alone left `drag label#0 to label@row[a]` reaching every
            // rust-native backend as index 0 with the id still on it —
            // label#0 — and no lane could see it, because the mac
            // interpreter parses the script itself (tools/check-verbs.py
            // holds every variant's Target fields against these arms).
            // docs/traps.md: A Step's SECOND Target was never normalized
            Step::Drag(source, destination, ..) => vec![source, destination],
            Step::ExpectDropAt(t, _) => vec![t],
            Step::DragFile(_, destination) => vec![destination],
            Step::ExpectFolded(child, table) => {
                let mut out = vec![child];
                if let Some(table) = table {
                    out.push(table);
                }
                out
            }
            Step::ExpectInk(t, _, _) => vec![t],
            Step::ExpectRevealed(t, _, _) => vec![t],
            Step::ExpectGutter(t, _) | Step::ExpectFace(t, _) | Step::ExpectScaled(t, _) => vec![t],
            Step::ExpectMeasure(t, _) => vec![t],
            Step::ExpectNoOverscroll(t) | Step::ExpectCaretContrast(t) => vec![t],
            Step::ExpectWeight(t, _, _) => vec![t],
            Step::ExpectFontFace(t, _, _, label) => std::iter::once(t).chain(label.as_mut()).collect(),
            Step::PickFont(PickWant::Label(label)) => vec![label],
            Step::PickFont(_) | Step::ExpectFontDialog(_) => Vec::new(),
            Step::ExpectWindow(t, _, _) => vec![t],
            Step::ExpectInset { target, .. } => target.iter_mut().collect(),
            Step::Settle(..)
            | Step::ExpectStall
            | Step::ExpectNoStall
            | Step::Type(..)
            | Step::TypeSecret(..)
            | Step::Press(..)
            | Step::ExpectRootFills
            | Step::ExpectTypeface(..)
            | Step::ExpectAppIcon(..)
            | Step::ExpectTitle(..)
            | Step::ExpectSections(..)
            | Step::ExpectSection(..)
            | Step::ExpectSectionSymbol(..)
            | Step::ExpectSectionBadge(..)
            | Step::ExpectSectionsPresentation(..)
            | Step::ExpectAppearance(..)
            | Step::SelectSection(..)
            | Step::ExpectWindowSize(..)
            | Step::ExpectDirty(..)
            | Step::ExpectFullscreen(..)
            | Step::UserFullscreen(..)
            | Step::ExpectTitlebar(..)
            | Step::MovePointer(..)
            | Step::CloseWindow(..)
            | Step::ExpectWindows(..)
            | Step::ExpectAlert(..)
            | Step::FileChoose(..)
            | Step::FileDialogGoto(..)
            | Step::CopyAsset(..)
            | Step::ExpectCapture(..)
            | Step::ExpectVoice(..)
            | Step::AnswerPermission(..)
            | Step::ExpectSaveDialog(..)
            | Step::FileDialogName(..)
            | Step::FileSave(..)
            | Step::ClipboardSeed(..)
            | Step::ExpectClipboard(..)
            | Step::ExpectFileDialog(..)
            | Step::AlertChoose(..)
            | Step::ExpectNotification(..)
            | Step::ExpectNoNotification(..)
            | Step::ExpectBadge(..)
            | Step::ExpectCaptionMenu
            | Step::MenuOpen(..)
            | Step::SessionSend(..)
            | Step::ExpectNowPlaying(..)
            | Step::ExpectNowPlayingArt(..)
            | Step::ExpectNowPlayingApp(..)
            | Step::ExpectDisplayAwake(..)
            | Step::ExpectPlayerOpen(..)
            | Step::PickEmoji(..)
            | Step::ExpectNoTarget(..)
            | Step::NotificationActivate(..)
            | Step::NotificationReply(..)
            | Step::OpenLink(..)
            | Step::Relaunch(..)
            | Step::ExpectPref(..)
            | Step::ExpectNoPref(..)
            | Step::ExpectRestored(..)
            | Step::ExpectAlerts(..)
            | Step::ExpectEntries(..)
            | Step::Back(..)
            | Step::ExpectSheets(..)
            | Step::ExpectSheet(..)
            | Step::ExpectSheetDetent(..)
            | Step::ExpectTextScale(..)
            | Step::ExpectNoClipping
            | Step::ExpectNoOverlap
            | Step::ExpectDirection(..)
            | Step::ExpectLocale(..)
            | Step::ExpectHourCycle(..)
            | Step::DismissSheet
            | Step::ExpectDocuments(..)
            | Step::ExpectDocument(..)
            | Step::ExpectDocumentDirty(..)
            | Step::SelectDocument(..)
            | Step::CloseDocument(..)
            | Step::NewDocument
            | Step::MoveToNewWindow(..)
            | Step::CloseNativeWindow
            | Step::ExpectToast(..)
            | Step::ExpectNoToast
            | Step::ExpectKeyboard(_)
            | Step::ExpectKeyboardBar(_)
            | Step::KeyboardBarPress(_)
            | Step::ExpectKeyboardBarFade(_)
            | Step::ScrollKeyboardBar(_)
            | Step::ExpectInsets(_)
            | Step::ExpectSystemBars(_)
            | Step::ExpectToastAnnounced(..)
            | Step::ToastAction
            | Step::PointerUp
            | Step::ExpectBackHelp(..)
            | Step::ToastClose
            | Step::MenuActivate(..)
            | Step::ExpectMenu(..)
            | Step::ExpectMenuSymbol(..)
            | Step::ExpectMenus(..)
            | Step::ExpectMenuBar(..)
            | Step::ExpectMenuPresentation(..)
            | Step::ExpectToolbar
            | Step::ExpectToolbarItem(..)
            | Step::Shortcut(..)
            | Step::ResizeWindow(..)
            | Step::DragSidebar(..)
            | Step::ExpectSidebarWidth(..)
            | Step::ExpectSplit(..)
            | Step::ExpectPanes(..)
            | Step::Frame(..)
            | Step::ExpectDock(_)
            | Step::ExpectDockPlayer(_)
            | Step::ExpectDockLine(_)
            | Step::ExpectDockHeight(_) => Vec::new(),
        }
    }

    /// Does this step ASSERT something, as opposed to driving the UI?
    /// Exhaustive on purpose: a hand-written list here fell eight
    /// variants behind and reported a menu-only scene as having no
    /// expects at all, so a new Step must not compile until someone
    /// decides which side of this line it is on.
    fn is_assertion(&self) -> bool {
        match self {
            Step::Settle { .. } => false,
            Step::Click { .. } => false,
            Step::DoubleClick { .. } => false,
            Step::Toggle { .. } => false,
            Step::SetValue { .. } => false,
            Step::Hold { .. } => false,
            Step::Release { .. } => false,
            Step::SetDate { .. } => false,
            Step::SetTime { .. } => false,
            Step::ExpectPicker { .. } => true,
            Step::SetColor { .. } => false,
            Step::PickColor { .. } => false,
            Step::ExpectColor { .. } => true,
            Step::ExpectValue { .. } => true,
            Step::Unfocus { .. } => false,
            Step::Nudge { .. } => false,
            Step::SetThumb { .. } => false,
            Step::NudgeThumb { .. } => false,
            Step::ExpectThumb { .. } => true,
            Step::ExpectAxThumb { .. } => true,
            Step::ExpectPressTakes { .. } => true,
            Step::SetText { .. } => false,
            Step::ClearSearch { .. } => false,
            Step::ExpectPlaceholder { .. } => true,
            Step::TypeSecret { .. } => false,
            Step::ExpectMasked { .. } => true,
            Step::ExpectUnmasked { .. } => true,
            Step::ExpectContentType { .. } => true,
            Step::ExpectHref { .. } => true,
            Step::Type { .. } => false,
            Step::Expect { .. } => true,
            Step::ExpectStall => true,
            Step::ExpectNoStall => true,
            Step::ExpectOrder { .. } => true,
            Step::ExpectColumns { .. } => true,
            Step::ExpectRows { .. } => true,
            Step::ExpectColumnEdges { .. } => true,
            Step::ExpectHeaderShown(..) => true,
            Step::ExpectWindow { .. } => true,
            Step::ScrollToRow { .. } => false,
            Step::Drag { .. } => false,
            Step::ExpectDropAt(..) => true,
            Step::DragFile { .. } => false,
            Step::HeaderClick { .. } => false,
            Step::ExpectFocused { .. } => true,
            Step::ExpectEyeFocused { .. } => true,
            Step::ExpectShares { .. } => true,
            Step::ExpectRootFills { .. } => true,
            Step::ExpectInset { .. } => true,
            Step::ExpectTypeface(_) => true,
            Step::ExpectAppIcon(_) => true,
            Step::ExpectDrawingHash { .. } => true,
            Step::ExpectDrawing { .. } => true,
            Step::ExpectInk { .. } => true,
            Step::ExpectRaster { .. } => true,
            // A frame is a DRIVE, not a read: it changes the scene and
            // is not retried.
            Step::Frame(_) => false,
            Step::ExpectFills { .. } => true,
            Step::ExpectBreadth { .. } => true,
            Step::ExpectNoTarget { .. } => true,
            Step::ExpectHugs { .. } => true,
            Step::ExpectRowInset { .. } => true,
            Step::ExpectRowCentered { .. } => true,
            Step::ExpectTextAligned { .. } => true,
            Step::ExpectSameWidth { .. } => true,
            Step::ExpectSameHeight { .. } => true,
            Step::ExpectNotTaller { .. } => true,
            Step::ExpectHeightFits { .. } => true,
            Step::ExpectFill { .. } => true,
            Step::ExpectGround { .. }
            | Step::ExpectShape { .. }
            | Step::ExpectSelected { .. }
            | Step::ExpectChecked { .. }
            | Step::ExpectTint { .. }
            | Step::ExpectDock { .. }
            | Step::ExpectDockPlayer { .. }
            | Step::ExpectDockLine { .. }
            | Step::ExpectDockHeight { .. } => true,
            Step::ExpectLines { .. } => true,
            Step::ExpectAligned { .. } => true,
            Step::ExpectAxis { .. } => true,
            Step::ExpectFolded { .. } => true,
            Step::ExpectTitle { .. } => true,
            Step::ExpectSections { .. } => true,
            Step::ExpectSection { .. } => true,
            Step::ExpectSectionSymbol { .. } => true,
            Step::ExpectSectionBadge { .. } => true,
            Step::ExpectSectionsPresentation { .. } => true,
            Step::ExpectAppearance { .. } => true,
            Step::SelectSection { .. } => false,
            Step::ExpectWindowSize { .. } => true,
            Step::ExpectDirty { .. } => true,
            Step::ExpectFullscreen { .. } => true,
            Step::UserFullscreen { .. } => false,
            Step::ExpectTitlebar { .. } => true,
            Step::MovePointer { .. } => false,
            Step::CloseWindow { .. } => false,
            Step::ExpectWindows { .. } => true,
            Step::ExpectAlert { .. } => true,
            Step::FileChoose(..) => false,
            Step::FileDialogGoto(..) => false,
            Step::CopyAsset(..) => false,
            Step::ExpectCapture(..) => true,
            Step::ExpectVoice(..) => true,
            Step::AnswerPermission(..) => false,
            Step::SwipeAction(..) => false,
            Step::ExpectSwipeActions(..) => true,
            Step::ExpectContextItems(..) => true,
            Step::ExpectImageSize(..) => true,
            Step::ExpectImagePhase(..) => true,
            Step::ExpectSaveDialog(..) => true,
            Step::FileDialogName(..) => false,
            Step::FileSave(..) => false,
            Step::ClipboardSeed(..) => false,
            Step::ExpectClipboard(..) => true,
            Step::ExpectFileDialog(..) => true,
            Step::AlertChoose { .. } => false,
            Step::ExpectNotification { .. } => true,
            Step::ExpectNoNotification { .. } => true,
            Step::ExpectBadge { .. } => true,
            Step::ExpectCaptionMenu => true,
            Step::ExpectVideoInk(..) => true,
            Step::ExpectVideoBox(..) => true,
            Step::ExpectVideoCorner(..) => true,
            Step::ExpectCaption(..) => true,
            Step::AxAction(..) => false,
            Step::SessionSend(..) => false,
            Step::ExpectNowPlaying(..) => true,
            Step::ExpectNowPlayingArt(..) => true,
            Step::ExpectNowPlayingApp(..) => true,
            Step::ExpectDisplayAwake(..) => true,
            Step::ExpectPlayerOpen(..) => true,
            Step::PickEmoji { .. } => false,
            Step::NotificationActivate { .. } => false,
            Step::NotificationReply(..) => false,
            Step::OpenLink { .. } => false,
            Step::Relaunch(..) => false,
            Step::ExpectPref { .. } => true,
            Step::ExpectNoPref { .. } => true,
            Step::ExpectRestored { .. } => true,
            Step::ExpectAlerts { .. } => true,
            Step::ExpectEntries { .. } => true,
            Step::Back { .. } => false,
            Step::ExpectSheets { .. } => true,
            Step::ExpectSheet { .. } => true,
            Step::ExpectSheetDetent { .. } => true,
            Step::DismissSheet => false,
            Step::ExpectDocuments(..) => true,
            Step::ExpectDocument(..) => true,
            Step::ExpectDocumentDirty(..) => true,
            Step::SelectDocument(..) => false,
            Step::CloseDocument(..) => false,
            Step::NewDocument => false,
            Step::MoveToNewWindow(..) => false,
            Step::CloseNativeWindow => false,
            Step::ExpectToast(..) => true,
            Step::ExpectNoToast => true,
            Step::ExpectToastAnnounced(..) => true,
            Step::ToastAction => false,
            Step::ToastClose => false,
            Step::ExpectTextScale(..) => true,
            Step::ExpectNoClipping => true,
            Step::ExpectDirection(..) => true,
            Step::ExpectMirrored(..) => true,
            Step::ExpectLocale(..) => true,
            Step::ExpectHourCycle(..) => true,
            Step::ExpectScript(..) => true,
            Step::ExpectOverflow { .. } => true,
            Step::ScrollEnd { .. } => false,
            Step::ExpectAtEnd { .. } => true,
            Step::ExpectAtStart { .. } => true,
            Step::ExpectScrolledTo { .. } => true,
            Step::Choose { .. } => false,
            Step::ExpectSegments { .. } => true,
            Step::ExpectSegmentSymbol { .. } => true,
            Step::ExpectSymbol { .. } => true,
            Step::ExpectExpanded { .. } => true,
            Step::ExpectOutOfReach { .. } => true,
            Step::ExpectKeyboard(..) => true,
            Step::ExpectKeyboardBar(..) => true,
            Step::KeyboardBarPress(..) => false,
            Step::ExpectKeyboardBarFade(..) => true,
            Step::ScrollKeyboardBar(..) => false,
            Step::ExpectSafe(..) => true,
            Step::ExpectInsets(..) => true,
            Step::ExpectGroundReach(..) => true,
            Step::ExpectSystemBars(..) => true,
            Step::ExpectGridColumns { .. } => true,
            Step::ExpectCellsEven { .. } => true,
            Step::ExpectTextLines { .. } => true,
            Step::ExpectWidth { .. } => true,
            Step::ExpectGap { .. } => true,
            Step::ExpectNoOverlap => true,
            Step::ExpectGroundColor { .. } => true,
            Step::ExpectGroundFade { .. } => true,
            Step::ExpectFillColor { .. } => true,
            Step::ExpectCorner { .. } => true,
            Step::MenuActivate { .. } => false,
            Step::ContextOpen { .. } => false,
            Step::MenuOpen { .. } => false,
            Step::ExpectMenu { .. } => true,
            Step::ExpectMenuSymbol { .. } => true,
            Step::ExpectAx { .. } => true,
            Step::ExpectAxHint { .. } => true,
            Step::ExpectHelp { .. } => true,
            Step::ExpectTooltip { .. } => true,
            Step::ExpectMenus { .. } => true,
            Step::ExpectMenuBar { .. } => true,
            Step::ExpectMenuPresentation { .. } => true,
            Step::ExpectToolbar => true,
            Step::ExpectToolbarItem { .. } => true,
            Step::Shortcut { .. } => false,
            Step::ResizeWindow { .. } => false,
            Step::DragSidebar(_) => false,
            Step::ExpectSidebarWidth(_) => true,
            Step::ExpectSplit { .. } => true,
            Step::ExpectPanes { .. } => true,
            Step::ExpectHighlights { .. } => true,
            Step::ExpectSelection { .. } => true,
            Step::ExpectRevealed { .. } => true,
            Step::ExpectGutter { .. } | Step::ExpectFace { .. } | Step::ExpectScaled { .. } => true,
            Step::ExpectMeasure { .. } => true,
            Step::ExpectNoOverscroll(_) | Step::ExpectCaretContrast(_) => true,
            Step::ExpectWeight { .. } => true,
            Step::ExpectFontFace { .. } | Step::ExpectFontDialog(_) => true,
            Step::PickFont(_) => false,
            Step::Compose { .. } => false,
            Step::Format { .. } => false,
            Step::ExpectRuns { .. } => true,
            Step::ExpectEdit { .. } => true,
            Step::Press { .. } => false,
            Step::SelectText(..) | Step::ClickMarker(..) | Step::PickTextColor(..) => false,
            Step::ExpectMarkers(..) | Step::ExpectTextInk(..) | Step::ExpectTextGround(..) => true,
            Step::ExpectAxItem(..) | Step::ExpectAxText(..) => true,
            Step::Hover(_) | Step::RestPointer(_) => false,
            Step::PointerDown(_) | Step::PointerUp => false,
            Step::ExpectBackHelp(..) => true,
            Step::ExpectPlaced(..) | Step::ExpectAxOrder(..) => true,
            Step::TapAt(..) => false,
        }
    }
}


/// The actions `session_send` can send, the remote commands every
/// platform's media controls carry (docs/media-plan.md §5).
pub const SESSION_SENDS: [&str; 6] = ["play", "pause", "toggle", "stop", "next", "previous"];

/// A frame as `(x, y, width, height)`, y down.
pub type Frame = (f64, f64, f64, f64);

/// expect_placed's classification (docs/layering-plan.md LY13), one copy of
/// it in each interpreter (kayaClassifyPlaced, classifyPlaced): `fill N` when
/// all four gaps agree, else the edges it sits nearer, in the layout's
/// direction, and its gap from them ("bottom_trailing 12"), or `center`.
pub fn classify_placed(o: Frame, b: Frame, rtl: bool) -> String {
    let left = o.0 - b.0;
    let right = (b.0 + b.2) - (o.0 + o.2);
    let top = o.1 - b.1;
    let bottom = (b.1 + b.3) - (o.1 + o.3);
    let all = [left, right, top, bottom];
    let spread = all.iter().cloned().fold(f64::MIN, f64::max) - all.iter().cloned().fold(f64::MAX, f64::min);
    if spread <= 2.0 {
        return format!("fill {}", left.round() as i64);
    }
    let mut words: Vec<&str> = Vec::new();
    let mut gaps: Vec<f64> = Vec::new();
    if (top - bottom).abs() > 2.0 {
        words.push(if top < bottom { "top" } else { "bottom" });
        gaps.push(top.min(bottom));
    }
    if (left - right).abs() > 2.0 {
        let at_left = left < right;
        words.push(if at_left != rtl { "leading" } else { "trailing" });
        gaps.push(left.min(right));
    }
    if words.is_empty() {
        return "center".into();
    }
    let shown: Vec<String> = gaps.iter().map(|g| (g.round() as i64).to_string()).collect();
    let max = gaps.iter().cloned().fold(f64::MIN, f64::max);
    let min = gaps.iter().cloned().fold(f64::MAX, f64::min);
    let inset = if max - min <= 2.0 { shown[0].clone() } else { shown.join("/") };
    // SPAN: at one edge and as far from both ends of it, a panel along the
    // edge (a fade panel's, LY9).
    let across = if matches!(words[0], "top" | "bottom") { left } else { top };
    let span = if words.len() == 1 && (across - gaps[0]).abs() <= 2.0 { " span" } else { "" };
    format!("{} {inset}{span}", words.join("_"))
}

/// The point tap_at presses: the place's position in the frame, 4 units in
/// from the edges it names, mirrored right to left; None for no place.
pub fn place_point(f: Frame, place: &str, rtl: bool) -> Option<(f64, f64)> {
    let words: Vec<&str> = place.split('_').collect();
    if !words.iter().all(|w| matches!(*w, "top" | "bottom" | "leading" | "trailing" | "center")) {
        return None;
    }
    let has = |w: &str| words.contains(&w);
    let left = has(if rtl { "trailing" } else { "leading" });
    let right = has(if rtl { "leading" } else { "trailing" });
    let x = if left { f.0 + 4.0 } else if right { f.0 + f.2 - 4.0 } else { f.0 + f.2 / 2.0 };
    let y = if has("top") { f.1 + 4.0 } else if has("bottom") { f.1 + f.3 - 4.0 } else { f.1 + f.3 / 2.0 };
    Some((x, y))
}

/// `expect_video_ink`'s tolerance per channel, in sRGB: a video's picture
/// is decoded and colour-managed before the window server has it (±2
/// measured, docs/traps.md), wider than INK_TOLERANCE's display profile.
pub const VIDEO_INK_TOLERANCE: u8 = 2;

/// `expect_video_ink`'s word for a view showing no picture.
pub const VIDEO_INK_NONE: &str = "none";

/// How far right of a video view's box `Stage::video_ground` reads, in points.
/// What `expect_fill` may say (docs/tints-plan.md §4, docs/styling-pass-plan.md Y9).
pub(crate) const FILL_READINGS: &[&str] =
    &["accent", "success", "warning", "critical", "neutral", "overlay", "hovered", "selected", "pressed", "none"];

/// The least CIELAB lightness step a hover may make over the ground it rests
/// on (docs/media-player-plan.md M22 (1)): WinUI's PointerOver, the visible
/// reference, measured 3.1 on a light card; the faint hovers it replaced, 2.1.
pub(crate) const HOVER_MIN_LIGHTNESS: f64 = 3.0;

/// CIELAB L* of an sRGB colour given 0-255 per channel.
pub(crate) fn lightness(c: [f64; 3]) -> f64 {
    let lin = |v: f64| {
        let v = v / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    let y = 0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2]);
    if y > 216.0 / 24389.0 { 116.0 * y.cbrt() - 16.0 } else { y * 24389.0 / 27.0 }
}

/// expect_fill_color's ink scan stays this far inside the container's frame
/// (docs/looks-plan.md §3.2): the rounded corners (radius 12) show the page
/// through the frame's rectangle, and a dark page read as black ink on an
/// amber fill (measured 2026-11-04); the text starts at the fill's inset.
pub(crate) const FILL_INK_INSET: f64 = 10.0;

/// expect_corner's two shapes coincide when half the height and the card
/// radius are this close, in layout units.
pub const CORNER_COINCIDE: f64 = 2.0;

/// expect_corner's least gap, 0 to 1 on the channel that differs most,
/// between a fill and what is behind its corner: Fluent's accent surface sits
/// 0.094 off its page, a neutral bubble 0.106 off a pale wallpaper.
pub const CORNER_MIN_SPAN: f64 = 0.06;

/// The drawn corner radius, in pixels, from the coverage of the fill along the
/// shape's top-leading diagonal: `coverage[k]` is how far pixel k on the
/// diagonal (its centre k + 0.5 pixels in on each axis) has the fill's colour
/// rather than what is behind it, 0 to 1. The curve crosses the diagonal at
/// r(1 - 1/sqrt 2) on each axis; the crossing is where the coverage passes a
/// half, interpolated between the two pixels around it. None when it never
/// passes.
pub fn corner_radius_px(coverage: &[f64]) -> Option<f64> {
    let k = coverage.iter().position(|c| *c >= 0.5)?;
    let at = if k == 0 {
        0.5
    } else {
        let (a, b) = (coverage[k - 1], coverage[k]);
        (k as f64 - 0.5) + if b > a { (0.5 - a) / (b - a) } else { 1.0 }
    };
    Some(at / (1.0 - std::f64::consts::FRAC_1_SQRT_2))
}

/// expect_corner's reading of a radius against the shape's height and the
/// platform's card radius: true for a capsule (docs/looks-plan.md §6).
pub fn corner_is_capsule(radius: f64, height: f64, card: f64) -> bool {
    let half = height / 2.0;
    (half - card).abs() <= CORNER_COINCIDE || (radius - half).abs() < (radius - card).abs()
}

/// expect_fill_color's text reading: ink at or above CIELAB L* 50 is white
/// text, below it black (docs/looks-plan.md §3.2).
pub(crate) fn ink_is_light(rgb: u32) -> bool {
    lightness([((rgb >> 16) & 0xFF) as f64, ((rgb >> 8) & 0xFF) as f64, (rgb & 0xFF) as f64]) >= 50.0
}

/// expect_fill's hover floor: None when `sample` stands HOVER_MIN_LIGHTNESS
/// or more from `resting`, else the reading that refuses it.
pub(crate) fn faint_hover(sample: [f64; 3], resting: [f64; 3]) -> Option<String> {
    let step = (lightness(sample) - lightness(resting)).abs();
    let hex = |c: [f64; 3]| format!("{:02X}{:02X}{:02X}", c[0].round() as u8, c[1].round() as u8, c[2].round() as u8);
    (step < HOVER_MIN_LIGHTNESS).then(|| {
        format!(
            "faint (a hover, sampled {} against its resting {}: a lightness step of {step:.1}, under the {HOVER_MIN_LIGHTNESS:.1} a hover must show)",
            hex(sample),
            hex(resting)
        )
    })
}

/// `expect_face`'s words (docs/code-surface-plan.md M4).
pub const FACES: [&str; 3] = ["monospaced", "proportional", "named"];

/// A face as a scene writes it: `<weight> <upright|italic> <width>
/// [synthesized]` (docs/font-picker-plan.md §2.5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FaceWords {
    pub face: crate::protocol::FontFace,
    pub synthesized: bool,
}

/// What `pick_font` chooses: cancel, a family and face in the step, the
/// ones a label of the guest's shows as `<weight> <slope> <width> <family>`,
/// or a face of the first family the open picker lists (no family is
/// installed on every platform, so a shared script cannot name one).
#[derive(Clone, Debug, PartialEq)]
pub enum PickWant {
    Cancel,
    Choice(crate::protocol::FontChoice),
    Label(Target),
    First(crate::protocol::FontFace),
}

/// Parse `<weight> <upright|italic> <width> [synthesized]`.
pub fn parse_face_words(text: &str) -> Result<FaceWords, String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let (weight, slope, width, synthesized) = match words.as_slice() {
        [w, s, d] => (*w, *s, *d, false),
        [w, s, d, "synthesized"] => (*w, *s, *d, true),
        _ => return Err(format!("a face is `<weight> <upright|italic> <width> [synthesized]`, got {text:?}")),
    };
    let weight: u16 = weight
        .parse()
        .ok()
        .filter(|w| (1..=1000).contains(w))
        .ok_or_else(|| format!("a face's weight is 1 to 1000, got {weight:?}"))?;
    let italic = match slope {
        "upright" => false,
        "italic" => true,
        other => return Err(format!("a face's slope is upright or italic, got {other:?}")),
    };
    let width: u8 = width
        .parse()
        .ok()
        .filter(|w| (1..=9).contains(w))
        .ok_or_else(|| format!("a face's width is 1 to 9, got {width:?}"))?;
    Ok(FaceWords { face: crate::protocol::FontFace { weight, italic, width }, synthesized })
}

/// Parse `<weight> <slope> <width> <family>`, the family the rest of the line.
pub fn parse_font_choice(text: &str) -> Result<crate::protocol::FontChoice, String> {
    let mut parts = text.trim().splitn(4, char::is_whitespace);
    let (Some(w), Some(s), Some(d), Some(family)) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
        return Err(format!("a font is `<weight> <upright|italic> <width> <family>`, got {text:?}"));
    };
    let words = parse_face_words(&format!("{w} {s} {d}"))?;
    let family = family.trim();
    if family.is_empty() {
        return Err(format!("a font names its family, got {text:?}"));
    }
    Ok(crate::protocol::FontChoice { family: family.to_owned(), face: words.face })
}

/// What `Stage::font_face` read off the drawn font: its family and face,
/// whether the slope or the bold was synthesized, and what the reading
/// measured, for the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DrawnFace {
    pub family: String,
    pub face: crate::protocol::FontFace,
    pub synthetic_italic: bool,
    pub synthetic_bold: bool,
    pub detail: String,
}

impl DrawnFace {
    /// The words the face DRAWS at: a synthesized bold draws at 700 or the
    /// face's own weight, whichever is heavier; a synthesized slope is italic.
    pub fn words(&self) -> FaceWords {
        let weight = if self.synthetic_bold { self.face.weight.max(700) } else { self.face.weight };
        FaceWords {
            face: crate::protocol::FontFace {
                weight,
                italic: self.face.italic || self.synthetic_italic,
                width: self.face.width,
            },
            synthesized: self.synthetic_italic || self.synthetic_bold,
        }
    }
}

pub fn face_words_text(w: &FaceWords) -> String {
    format!(
        "{} {} {}{}",
        w.face.weight,
        if w.face.italic { "italic" } else { "upright" },
        w.face.width,
        if w.synthesized { " synthesized" } else { "" }
    )
}

pub(crate) fn drawn_face_verdict(read: &DrawnFace, want: &FaceWords) -> Result<String, String> {
    let got = read.words();
    let said = format!("{} ({}, {})", face_words_text(&got), read.family, read.detail);
    if got == *want { Ok(said) } else { Err(format!("reads {said}, wanted {}", face_words_text(want))) }
}

/// What `expect_font_dialog` may say (docs/font-picker-plan.md §7).
pub const FONT_DIALOG_STATES: [&str; 4] = ["open", "closed", "code_only", "selected"];

/// What an open picker selects, read off its own list: the family the app
/// asked it to open on, the family its list selects, and whether that row is
/// wholly in the list's view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectedFamily {
    pub asked: String,
    pub selected: Option<String>,
    pub shown: bool,
}

/// `expect_font_dialog selected`: the picker opens on the family it was asked
/// for, its row selected and in view.
pub(crate) fn font_dialog_selected_verdict(read: Option<&SelectedFamily>) -> Result<String, String> {
    let Some(read) = read else { return Err("no font picker is open".into()) };
    if read.asked.is_empty() {
        return Err("the app asked the picker to open on no family".into());
    }
    match &read.selected {
        None => Err(format!("the picker selects no family; it was asked for {}", read.asked)),
        Some(got) if !got.eq_ignore_ascii_case(&read.asked) => {
            Err(format!("the picker selects {got}; it was asked for {}", read.asked))
        }
        Some(got) if !read.shown => Err(format!("the picker selects {got}, its row out of the list's view")),
        Some(got) => Ok(format!("selects {got}")),
    }
}

/// One family an open picker lists: its name, its own fixed-pitch trait, and
/// whether it is a generic alias (fonts.xml's `monospace`, fontconfig's
/// `Monospace`), the platform's role face under a family's name, rather than
/// an installed family. The code-only list offers installed families only
/// (docs/font-picker-plan.md §4.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListedFamily {
    pub name: String,
    pub fixed: bool,
    pub alias: bool,
}

/// expect_font_dialog's verdict over what the open picker lists, each
/// family with its own fixed-pitch trait, read off the platform's fonts.
pub(crate) fn font_dialog_verdict(listed: Option<&[ListedFamily]>, want: &str) -> Result<String, String> {
    match (listed, want) {
        (None, "closed") => Ok("closed".into()),
        (None, _) => Err("no font picker is open".into()),
        (Some(families), "closed") => Err(format!("a font picker is open, listing {} families", families.len())),
        (Some(families), "open") => Ok(format!("open, listing {} families", families.len())),
        (Some(families), _) => {
            let proportional: Vec<&str> = families.iter().filter(|f| !f.fixed).map(|f| f.name.as_str()).collect();
            let aliases: Vec<&str> = families.iter().filter(|f| f.alias).map(|f| f.name.as_str()).collect();
            if families.is_empty() {
                Err("the open picker lists no families".into())
            } else if !aliases.is_empty() {
                Err(format!(
                    "the open picker lists generic aliases, not installed families ({} of {}): {}",
                    aliases.len(),
                    families.len(),
                    aliases.join(", ")
                ))
            } else if proportional.is_empty() {
                Ok(format!("code only, {} monospaced families", families.len()))
            } else {
                Err(format!(
                    "the open picker lists {} proportional families of {}: {}",
                    proportional.len(),
                    families.len(),
                    proportional.iter().take(8).copied().collect::<Vec<_>>().join(", ")
                ))
            }
        }
    }
}

/// What `Stage::face` read: the resolved font's fixed-pitch trait and
/// family, and the family the app asked for ("" for none).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FaceRead {
    pub monospaced: bool,
    pub family: String,
    pub asked: String,
}

/// A textarea's text column as the toolkit lays it out, in the box's units:
/// its width, its gaps to the box's content edges, and the width the column
/// would have with no measure (the box less the platform's own padding).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeasureRead {
    pub column: f64,
    pub leading: f64,
    pub trailing: f64,
    pub unmeasured: f64,
}

pub(crate) fn measure_verdict(read: &MeasureRead, want: f64) -> Result<String, String> {
    let wanted = want.min(read.unmeasured);
    let got = format!(
        "a {:.0}-unit column, {:.0} and {:.0} from the box's edges, of {:.0} unmeasured",
        read.column, read.leading, read.trailing, read.unmeasured
    );
    if (read.column - wanted).abs() > 2.0 {
        return Err(format!("reads {got}, wanted a {wanted:.0}-unit column"));
    }
    if (read.leading - read.trailing).abs() > 2.0 {
        return Err(format!("reads {got}, wanted it centred"));
    }
    Ok(got)
}

pub(crate) fn face_verdict(read: &FaceRead, want: &str) -> Result<String, String> {
    let word = if read.monospaced { "monospaced" } else { "proportional" };
    let got = format!("{word} {}", read.family);
    let ok = match want {
        "named" => !read.asked.is_empty() && read.family.eq_ignore_ascii_case(&read.asked),
        _ => word == want,
    };
    match (ok, want) {
        (true, _) => Ok(got),
        (false, "named") if read.asked.is_empty() => Err(format!("reads {got}, and the app asked for no family")),
        (false, "named") => Err(format!("reads {got}, wanted the family {:?}", read.asked)),
        (false, _) => Err(format!("reads {got}, wanted {want}")),
    }
}

/// How far `expect_scaled` lets the ratio stray, as a fraction of it.
pub(crate) const SCALED_TOLERANCE: f64 = 0.02;

/// `expect_gutter`'s clauses that name a line, in GutterClause's order.
pub const GUTTER_LINE_WORDS: [&str; 3] = ["shows", "hides", "wraps"];

/// What `expect_gutter` asks of a textarea's gutter (docs/code-surface-plan.md G5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GutterClause {
    Off,
    On,
    Shows(u32),
    Hides(u32),
    Wraps(u32),
}

/// One line fragment inside a textarea's viewport: the logical line it
/// belongs to (1-based), whether it begins that line, and the number the
/// gutter drew beside it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GutterRow {
    pub line: u32,
    pub first: bool,
    pub drawn: Option<u32>,
}

/// A gutter's reading: its rows, and any number it drew beside no fragment.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GutterRead {
    pub rows: Vec<GutterRow>,
    pub stray: Vec<u32>,
}

/// Pairs the text's fragments (`top`, `bottom`, line, first) with the
/// gutter's drawn labels (number, vertical centre), both in one coordinate
/// space: a label belongs to the fragment its centre falls in. Backends pass
/// every label the gutter drew; one beside no fragment is a stray only when
/// its centre lies within the rows read, since a row half out of the
/// viewport is read by its centre and its label may sit just outside.
pub(crate) fn pair_gutter(fragments: &[(f64, f64, u32, bool)], labels: &[(u32, f64)]) -> GutterRead {
    let mut read = GutterRead::default();
    let mut used = vec![false; labels.len()];
    for &(top, bottom, line, first) in fragments {
        let mut drawn = None;
        for (i, &(number, mid)) in labels.iter().enumerate() {
            if !used[i] && mid >= top && mid < bottom {
                used[i] = true;
                drawn = Some(number);
                break;
            }
        }
        read.rows.push(GutterRow { line, first, drawn });
    }
    let span = fragments.first().zip(fragments.last()).map(|(a, z)| (a.0, z.1));
    read.stray = labels
        .iter()
        .zip(used)
        .filter(|((_, mid), u)| !u && span.is_some_and(|(top, bottom)| *mid >= top && *mid < bottom))
        .map(|(l, _)| l.0)
        .collect();
    read
}

/// The rows as one line: `N` a numbered first fragment, `·` an unnumbered
/// continuation, and `want!drew` wherever the two disagree.
pub(crate) fn gutter_line(read: &GutterRead) -> String {
    let mut out: Vec<String> = read
        .rows
        .iter()
        .map(|row| {
            let want = row.first.then_some(row.line);
            let word = |n: Option<u32>| n.map_or_else(|| "·".to_owned(), |n| n.to_string());
            if want == row.drawn {
                word(want)
            } else {
                format!("{}!{}", word(want), row.drawn.map_or_else(|| "-".to_owned(), |n| n.to_string()))
            }
        })
        .collect();
    if !read.stray.is_empty() {
        out.push(format!("(beside no line: {})", read.stray.iter().map(u32::to_string).collect::<Vec<_>>().join(" ")));
    }
    out.join(" ")
}

pub(crate) fn gutter_verdict(read: Option<&GutterRead>, clause: GutterClause) -> Result<String, String> {
    let Some(read) = read else {
        return if clause == GutterClause::Off { Ok("off".to_owned()) } else { Err("draws no gutter".to_owned()) };
    };
    let line = gutter_line(read);
    if clause == GutterClause::Off {
        return Err(format!("is drawn: {line}"));
    }
    if read.rows.is_empty() {
        return Err("reads no line fragment inside the viewport".to_owned());
    }
    if !read.stray.is_empty() || read.rows.iter().any(|row| row.drawn != row.first.then_some(row.line)) {
        return Err(format!("disagrees with its text: {line}"));
    }
    let first = |n: u32| read.rows.iter().any(|row| row.first && row.line == n);
    let ok = match clause {
        GutterClause::Off | GutterClause::On => true,
        GutterClause::Shows(n) => first(n),
        GutterClause::Hides(n) => !read.rows.iter().any(|row| row.line == n),
        GutterClause::Wraps(n) => first(n) && read.rows.iter().any(|row| !row.first && row.line == n),
    };
    let said = match clause {
        GutterClause::Off | GutterClause::On => "on".to_owned(),
        GutterClause::Shows(n) => format!("shows {n}"),
        GutterClause::Hides(n) => format!("hides {n}"),
        GutterClause::Wraps(n) => format!("wraps {n}"),
    };
    if ok {
        Ok(format!("{said}: {line}"))
    } else {
        Err(format!("reads {line}, wanted {said}"))
    }
}

/// A textarea's foot, every number in the viewport's units: the viewport's
/// height, how far it is scrolled, where the last line ends measured from
/// the text's top, and that line's height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextFoot {
    pub viewport: f64,
    pub offset: f64,
    pub end: f64,
    pub line: f64,
}

pub(crate) fn overscroll_verdict(read: &TextFoot) -> Result<String, String> {
    let TextFoot { viewport, offset, end, line } = *read;
    if viewport <= 0.0 || line <= 0.0 {
        return Err(format!("has no viewport to read (viewport {viewport:.1}, line {line:.1})"));
    }
    let shown = end - offset;
    let below = viewport - shown;
    let said = format!(
        "last line ends at {shown:.1} of a {viewport:.1} viewport (scrolled {offset:.1}, text {end:.1} tall, line {line:.1})"
    );
    if end > viewport + 0.5 {
        if below > line + 0.5 {
            return Err(format!("is scrolled past its end: {below:.1} empty below its {said}"));
        }
    } else if offset > 0.5 {
        return Err(format!("is scrolled {offset:.1} though its text fits: {said}"));
    }
    Ok(format!("ends flush: {said}"))
}

/// The keyboard bar's row: whether its trailing fade is drawn, how far
/// its content runs past the right edge, and how wide the drawn fade is,
/// in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BarFade {
    pub fade: bool,
    pub past: f64,
    pub width: f64,
}

/// docs/phone-format-plan.md §2 (widened 2026-11-01).
pub(crate) const KEYBOARD_BAR_FADE: f64 = 48.0;

pub(crate) fn fade_verdict(read: &BarFade, want: bool) -> Result<String, String> {
    let runs = read.past > 0.5;
    let said = format!(
        "fade {}, the row {}",
        if read.fade { "drawn" } else { "not drawn" },
        if runs { format!("runs {:.1} past its right edge", read.past) } else { "ends inside its right edge".to_owned() }
    );
    if read.fade != runs {
        return Err(format!("keyboard bar disagrees with itself: {said}"));
    }
    if read.fade != want {
        return Err(format!("keyboard bar {said}, wanted the fade {}", if want { "on" } else { "off" }));
    }
    if read.fade && (read.width - KEYBOARD_BAR_FADE).abs() > 0.5 {
        return Err(format!("keyboard bar fade drawn {:.1} wide, wanted {KEYBOARD_BAR_FADE:.1}", read.width));
    }
    Ok(format!("keyboard bar {said}"))
}

/// WCAG 2.2's non-text contrast (1.4.11): a caret is a graphical object the
/// user needs to see.
pub(crate) const CARET_CONTRAST_FLOOR: f64 = 3.0;

/// A caret's colour and its ground's, each 0xRRGGBB, with what each was read
/// off.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaretColors {
    pub caret: u32,
    pub ground: u32,
    pub source: String,
}

fn relative_luminance(rgb: u32) -> f64 {
    let lin = |c: u32| {
        let c = f64::from(c & 0xff) / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * lin(rgb >> 16) + 0.7152 * lin(rgb >> 8) + 0.0722 * lin(rgb)
}

pub(crate) fn contrast_ratio(a: u32, b: u32) -> f64 {
    let (la, lb) = (relative_luminance(a), relative_luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

pub(crate) fn caret_verdict(read: &CaretColors) -> Result<String, String> {
    let ratio = contrast_ratio(read.caret, read.ground);
    let said = format!("{:06X} on {:06X}, {ratio:.2}:1 ({})", read.caret, read.ground, read.source);
    if ratio + 1e-9 < CARET_CONTRAST_FLOOR {
        Err(format!("is {said}, under the {CARET_CONTRAST_FLOOR}:1 floor"))
    } else {
        Ok(said)
    }
}

/// An inset as `expect_inset` spells it: one number when every side agrees,
/// else top-and-bottom then leading-and-trailing (docs/styling-plan.md D3).
pub(crate) fn inset_reading(vertical: i64, horizontal: i64) -> String {
    if vertical == horizontal { format!("{vertical}") } else { format!("{vertical} {horizontal}") }
}

/// A reading whose first word is the verdict and whose rest is what the
/// reader measured, held to the wanted word.
fn word_reading(got: &str, want: &str, what: impl Fn() -> String) -> Result<String, String> {
    if got.split(' ').next() == Some(want) {
        Ok(format!("{} {want}", what()))
    } else {
        Err(format!("{} reads {got}, wanted {want}", what()))
    }
}

/// How far `expect_dock_line`'s drawn fraction may sit from the scene's.
pub(crate) const DOCK_LINE_TOLERANCE: f64 = 0.02;

pub(crate) const VIDEO_GROUND_OFFSET: f64 = 8.0;

/// How far in from the box's top-left corner `Stage::video_corner` reads, in
/// points on both axes: clear of a rounded or antialiased edge.
pub(crate) const VIDEO_CORNER_INSET: f64 = 4.0;

/// `expect_video_corner`'s word for a corner the picture leaves.
pub const VIDEO_CORNER_BARS: &str = "bars";

/// Whether a box read as `"<width> <height>"` (Stage::video_box, in the
/// platform's own units) has the aspect `width:height`, its height within
/// one unit of its width at that ratio.
/// expect_drop_at's tolerance, in percent of the target's width: a
/// pointer lands on a whole pixel and a backend's drop point is rounded.
pub(crate) const DROP_ACROSS_TOLERANCE: u32 = 5;

/// A whole percent from 1% to 99%: `drag`'s `at` and `expect_drop_at`.
fn parse_percent(word: &str) -> Option<u32> {
    let n: u32 = word.strip_suffix('%')?.parse().ok()?;
    (1..=99).contains(&n).then_some(n)
}

/// `<x> of <width>` as a whole percent across, or None.
pub(crate) fn drop_across_read(got: &str) -> Option<u32> {
    let (x, width) = got.split_once(" of ")?;
    let (x, width): (f64, f64) = (x.trim().parse().ok()?, width.trim().parse().ok()?);
    (width > 0.0 && x.is_finite()).then(|| (x / width * 100.0).round().clamp(0.0, 100.0) as u32)
}

/// What the GTK and WinUI backends' dropped occurrences reported last, per
/// widget: the point's x, for expect_drop_at.
static LAST_DROP: std::sync::Mutex<Option<(u64, f64)>> = std::sync::Mutex::new(None);

pub(crate) fn note_drop(widget: u64, x: f64) {
    if let Ok(mut last) = LAST_DROP.lock() {
        *last = Some((widget, x));
    }
}

/// The x of the last drop on `widget`, if the last drop was on it.
pub(crate) fn last_drop_x(widget: u64) -> Option<f64> {
    LAST_DROP.lock().ok().and_then(|last| last.filter(|(id, _)| *id == widget).map(|(_, x)| x))
}

/// expect_ground_color's per-channel tolerance: the skin readers' 0.06 of full scale
/// (docs/media-player-plan.md M16 (35)); the two interpreters carry the same number.
pub const GROUND_COLOR_TOLERANCE: u32 = 15;

/// expect_ground_fade's per-channel tolerance, tighter than
/// GROUND_COLOR_TOLERANCE because both pixels come from one capture
/// (docs/traps.md, a gradient ground's dark edge inside the colour tolerance);
/// the two interpreters carry the same number.
pub const GROUND_FADE_TOLERANCE: u32 = 4;

/// The `expect_no_overlap` rule (docs/media-player-plan.md M16 (34)): the first two
/// frames in one window whose intersection is wider and taller than `tolerance`.
/// The two interpreters carry the same rule and sentence.
pub fn first_overlap(frames: &[(String, u64, (f64, f64, f64, f64))], tolerance: f64) -> Option<String> {
    let spell = |(x, y, w, h): (f64, f64, f64, f64)| format!("{}x{} at ({},{})", w.round(), h.round(), x.round(), y.round());
    for (i, (a, wa, fa)) in frames.iter().enumerate() {
        for (b, wb, fb) in &frames[i + 1..] {
            if wa != wb {
                continue;
            }
            let across = (fa.0 + fa.2).min(fb.0 + fb.2) - fa.0.max(fb.0);
            let down = (fa.1 + fa.3).min(fb.1 + fb.3) - fa.1.max(fb.1);
            if across > tolerance && down > tolerance {
                return Some(format!(
                    "{a} {} and {b} {} share {}x{}",
                    spell(*fa),
                    spell(*fb),
                    across.round(),
                    down.round()
                ));
            }
        }
    }
    None
}

/// The `expect_cells_even` rule (docs/media-player-plan.md M16 (1)), over a grid's
/// cells as laid out, `(x, y, width, height)` in child order: every cell one
/// width, each row's cells one top and one height, one gap across and one down.
/// The two interpreters carry the same rule and the same sentences.
pub fn cells_even(frames: &[(f64, f64, f64, f64)], tolerance: f64) -> Result<(), String> {
    if frames.len() < 2 {
        return Err(format!("{} cell(s), wanted two at least", frames.len()));
    }
    let spell = |i: usize| {
        let (x, y, w, h) = frames[i];
        format!("cell {} is {}x{} at ({},{})", i + 1, w.round(), h.round(), x.round(), y.round())
    };
    let mut rows: Vec<Vec<usize>> = Vec::new();
    for (i, &(_, y, _, _)) in frames.iter().enumerate() {
        let joins = rows.last().is_some_and(|row| {
            let bottom = row.iter().map(|&j| frames[j].1 + frames[j].3).fold(f64::MIN, f64::max);
            y < bottom - tolerance
        });
        if joins {
            rows.last_mut().expect("a row").push(i);
        } else {
            rows.push(vec![i]);
        }
    }
    for i in 1..frames.len() {
        if (frames[i].2 - frames[0].2).abs() > tolerance {
            return Err(format!("{}, {}: the widths differ", spell(i), spell(0)));
        }
    }
    let mut across: Option<(f64, usize)> = None;
    for row in &rows {
        let first = row[0];
        for (k, &i) in row.iter().enumerate().skip(1) {
            if (frames[i].1 - frames[first].1).abs() > tolerance {
                return Err(format!("{}, {}: the tops differ in one row", spell(i), spell(first)));
            }
            if (frames[i].3 - frames[first].3).abs() > tolerance {
                return Err(format!("{}, {}: the heights differ in one row", spell(i), spell(first)));
            }
            let prev = row[k - 1];
            let gap = frames[i].0 - (frames[prev].0 + frames[prev].2);
            if gap < -tolerance {
                return Err(format!("{}, {}: cell {} overlaps cell {} by {}", spell(i), spell(prev), i + 1, prev + 1, (-gap).round()));
            }
            match across {
                None => across = Some((gap, i)),
                Some((g, at)) if (gap - g).abs() > tolerance => {
                    return Err(format!(
                        "the gap before cell {} is {}, before cell {} it is {}",
                        i + 1,
                        gap.round(),
                        at + 1,
                        g.round()
                    ));
                }
                Some(_) => {}
            }
        }
    }
    let mut down: Option<(f64, usize)> = None;
    for r in 1..rows.len() {
        let above = &rows[r - 1];
        let bottom = above.iter().map(|&j| frames[j].1 + frames[j].3).fold(f64::MIN, f64::max);
        let gap = frames[rows[r][0]].1 - bottom;
        match down {
            None => down = Some((gap, r)),
            Some((g, at)) if (gap - g).abs() > tolerance => {
                return Err(format!(
                    "the gap above row {} is {}, above row {} it is {}",
                    r + 1,
                    gap.round(),
                    at + 1,
                    g.round()
                ));
            }
            Some(_) => {}
        }
    }
    Ok(())
}

pub fn video_box_shaped(got: &str, aspect: (u32, u32)) -> bool {
    video_box_read(got).is_some_and(|(w, h)| (h - w * f64::from(aspect.1) / f64::from(aspect.0)).abs() <= 1.0)
}

/// Whether a box read as `"<width> <height>"` is `size`, each side within one unit.
pub fn video_box_sized(got: &str, size: (u32, u32)) -> bool {
    video_box_read(got)
        .is_some_and(|(w, h)| (w - f64::from(size.0)).abs() <= 1.0 && (h - f64::from(size.1)).abs() <= 1.0)
}

fn video_box_read(got: &str) -> Option<(f64, f64)> {
    let mut parts = got.split(' ').map(str::parse::<f64>);
    match (parts.next(), parts.next(), parts.next()) {
        (Some(Ok(w)), Some(Ok(h)), None) if w > 0.0 && h > 0.0 => Some((w, h)),
        _ => None,
    }
}

/// expect_now_playing_art's tolerance per channel: the system's own copy is
/// rescaled and re-encoded (Android's is 300 px for a 600 px cover), and
/// the scene's two covers differ by more than 100 in every channel.
pub const NOW_PLAYING_ART_TOLERANCE: u8 = 16;

/// expect_now_playing_art's reading of straight RGBA8: the colour at half
/// the width and a tenth of the height, then the size.
pub fn art_reading(width: u32, height: u32, rgba: &[u8]) -> String {
    let (x, y) = (width / 2, height / 10);
    let at = ((y * width + x) * 4) as usize;
    match rgba.get(at..at + 3) {
        Some(p) => format!("{:02X}{:02X}{:02X} {width}x{height}", p[0], p[1], p[2]),
        None => format!("<a {width}x{height} picture with {} bytes of pixels>", rgba.len()),
    }
}

pub fn video_ink_matches(got: &str, want: &str) -> bool {
    video_ink_within(got, want, VIDEO_INK_TOLERANCE)
}

/// The same compare at a platform's own measured tolerance
/// (Stage::video_ink_tolerance).
pub fn video_ink_within(got: &str, want: &str, tolerance: u8) -> bool {
    let rgb = |s: &str| -> Option<[u8; 3]> {
        if s.len() != 6 {
            return None;
        }
        let n = u32::from_str_radix(s, 16).ok()?;
        Some([(n >> 16) as u8, (n >> 8) as u8, n as u8])
    };
    match (rgb(got), rgb(want)) {
        (Some(g), Some(w)) => g.iter().zip(w).all(|(a, b)| a.abs_diff(b) <= tolerance),
        _ => false,
    }
}

/// A thumb's position as `expect_thumb` spells it (docs/range-plan.md §5):
/// two decimals, trailing zeros and point dropped.
pub fn spelled_fraction(value: f64) -> String {
    let s = format!("{:.2}", (value * 100.0).round() / 100.0);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-" || s == "-0" { "0".to_owned() } else { s.to_owned() }
}

/// What a backend supplies: its native calls, each hopping to its UI
/// thread internally and blocking until applied.
///
/// THE ONE SPELLING of a slider value every harness reads back
/// (docs/slider-plan.md S8): rounded to six decimals, trailing zeros and a
/// trailing point dropped, so 0.75 reads "0.75" and 40.0 reads "40" on every
/// platform. The Swift and Kotlin interpreters carry the same rule.
pub fn spelled_slider(value: f64) -> String {
    let rounded = (value * 1_000_000.0).round() / 1_000_000.0;
    let s = format!("{rounded:.6}");
    let s = s.trim_end_matches('0');
    let s = s.trim_end_matches('.');
    if s.is_empty() || s == "-" || s == "-0" { "0".to_owned() } else { s.to_owned() }
}

/// NO METHOD HERE GETS A DEFAULT BODY. A backend that forgets one must
/// fail to COMPILE; a default would let it pass that scene's legs
/// vacuously, which is how the GTK reorder gap reached the Linux suite.
pub trait Stage: Send + 'static {
    fn click(&self, target: Target);
    fn toggle(&self, target: Target, on: bool);
    fn set_value(&self, target: Target, value: f64);
    /// The platform's pointer down on the slider's thumb, walked to `to`
    /// when given, and left down (docs/media-player-plan.md M10); Err names
    /// what stopped it.
    fn hold(&self, target: Target, to: Option<f64>) -> Result<(), String>;
    /// The held pointer up where it is.
    fn release(&self, target: Target) -> Result<(), String>;
    /// Drive a date picker THROUGH the platform control (its binding,
    /// state or selected-date property), so the control's own committed
    /// event fires and the app's handler runs as for a user
    /// (docs/datetime-plan.md D8). An out-of-range date is the control's
    /// to refuse (GTK snaps back; the others cannot be driven past their
    /// bounds), and the scene reads the outcome with expect_picker.
    fn set_date(&self, target: Target, date: crate::Date);
    fn set_time(&self, target: Target, time: crate::Time);
    /// The CONTROL's current value in fixed digits (`2026-09-04` for a
    /// date picker, `14:30` for a time picker), read from the toolkit —
    /// never kaya's model of it, which would make the scene agree with
    /// itself.
    fn picker_value(&self, target: Target) -> String;
    /// A user's colour choice through the picker's COMMIT DOOR without
    /// opening its surface (docs/color-picker-plan.md §5): the control's
    /// value moves and its commit runs as a settled choice would. An opaque
    /// picker lands the colour opaque, as the control itself does (§4.1).
    fn set_color(&self, target: Target, color: crate::Color);
    /// The CONTROL's colour as `RRGGBBAA`, read from the toolkit and
    /// quantized by the core, never kaya's model of it.
    fn color_value(&self, target: Target) -> String;
    /// The CONTROL's value, spelled by [`spelled_slider`] — a slider's
    /// position or a number field's committed value, read from the toolkit,
    /// never kaya's model (docs/slider-plan.md S8, docs/number-field-plan.md §5).
    fn control_value(&self, target: Target) -> String;
    /// Move keyboard focus off the number field as its platform's user does
    /// (Tab on a desktop, the keyboard's dismissal on a phone). An action:
    /// the commit it causes is the observable.
    fn unfocus(&self, target: Target);
    /// One step through the number field's own stepping door (a stepper
    /// button where the platform draws one, the arrow key where it does not).
    fn nudge(&self, target: Target, up: bool);
    /// Drive one of a range's thumbs THROUGH its control as one finished
    /// gesture (docs/range-plan.md §5); the clamp and the commit are the
    /// control's own path.
    fn set_thumb(&self, target: Target, thumb: Thumb, value: f64);
    /// One keyboard step of a range's thumb (§3 rule 4).
    fn nudge_thumb(&self, target: Target, thumb: Thumb, up: bool);
    /// A thumb's centre as a fraction of its travel, two decimals, from the
    /// left (horizontal) or the bottom (vertical), in the platform's own
    /// geometry; `None` is a slider's one thumb (docs/range-plan.md §5).
    fn thumb_fraction(&self, target: Target, thumb: Option<Thumb>) -> String;
    /// One range thumb's accessible element as `role/label`.
    fn ax_thumb(&self, target: Target, thumb: Thumb) -> String;
    /// `low` or `high`: the thumb the platform's own hit test answers for a
    /// press where `at` sits on the range's track (docs/range-plan.md §3
    /// rule 4), or what it hit instead.
    fn press_takes(&self, target: Target, at: f64) -> String;
    fn set_text(&self, target: Target, text: &str);
    /// Deliver `text` to the FOCUSED widget as real platform keystrokes.
    /// THE CONTRACT, since every backend implements it separately:
    ///
    /// 1. THE PLATFORM'S OWN INPUT PATH, never a text write, so the NATIVE
    ///    undo stack fills as a user's typing fills it (docs/undo-plan.md D7).
    /// 2. WHATEVER HOLDS FOCUS RECEIVES IT, resolved by the platform.
    /// 3. IT APPENDS: the insertion point goes to the END with nothing
    ///    selected first — macOS forces this, since making a text field
    ///    first responder SELECTS ITS WHOLE CONTENTS.
    /// 4. IT BLOCKS UNTIL THE TEXT HAS LANDED. Actions are not retried and
    ///    a following ACTION has no POLL_DEADLINE cover, so a race there
    ///    reads as a broken undo rather than a missed keystroke.
    /// 5. NO SYNTHETIC COALESCING: separate key events, in order.
    /// 6. PRINTABLE ASCII ONLY — `parse` refuses anything else; the Return
    ///    key is [`Stage::press`]'s (2026-09-14, docs/rich-text-plan.md R10).
    fn type_text(&self, text: &str);
    fn read_label(&self, target: Target) -> String;
    /// The displayed text of an entry, read from the toolkit — the
    /// observation the clear command is pinned by.
    fn read_text(&self, target: Target) -> String;
    /// Operate the search field's own clear affordance — the platform's
    /// button where the platform draws one, kaya's where it does not, and
    /// Escape on a desktop where the button is kaya's own, so both paths
    /// are exercised across the lanes (docs/search-plan.md S5). An action:
    /// the text becoming empty is the observable.
    fn clear_search(&self, target: Target);
    /// The prompt the platform shows in the empty field, read off the
    /// control, never kaya's model (docs/search-plan.md S3).
    fn placeholder_text(&self, target: Target) -> String;
    /// How many characters a secure field shows, each as the platform's
    /// mask, read off what the platform presents (its accessibility value
    /// where it publishes one), never the text (docs/secure-entry-plan.md P6).
    fn masked_len(&self, target: Target) -> Result<usize, MaskRead>;
    /// How many characters a REVEALED secure field shows, none as its mask,
    /// read off what the platform presents, never kaya's model and never the
    /// text (docs/reveal-plan.md V4).
    fn unmasked_len(&self, target: Target) -> Result<usize, MaskRead>;
    /// Flip a secure field's own show/hide toggle, the user's gesture
    /// (docs/reveal-plan.md V4): its `toggled` is the app's answer.
    fn toggle_reveal(&self, target: Target, on: bool);
    /// Whether a secure field's own show/hide toggle holds keyboard focus,
    /// read from the toolkit; Err names why the field has no eye to ask
    /// (docs/reveal-plan.md V10).
    fn eye_focused(&self, target: Target) -> Result<bool, String>;
    /// The content type an entry or secure field carries, read off the
    /// platform's own property and mapped back through the one table that
    /// applied it, never kaya's model: one of [`CONTENT_READS`], or a
    /// sentence naming what the platform reported (docs/autofill-plan.md A6).
    fn content_type(&self, target: Target) -> Result<&'static str, String>;
    /// Whether keyboard focus is on a secure field: `type` refuses there and
    /// `type_secret` refuses anywhere else (docs/secure-entry-plan.md P6).
    fn secure_focused(&self) -> bool;
    /// A `role link` label's destination, off the control (docs/tasks-s2-plan.md T3).
    fn href(&self, target: Target) -> String;
    /// Whether the widget holds keyboard focus, read from the toolkit
    /// (per-window focus, never global key status — parallel tiled legs
    /// must not steal each other's assertion).
    fn is_focused(&self, target: Target) -> bool;
    /// The decoded size of an image, as "WxH" — a failed decode reads
    /// "0x0", the placeholder class.
    fn image_size(&self, target: Target) -> String;
    /// The box an image's picture is DRAWN in, in points, as "WxH" rounded
    /// — the layout's own reading, never the bound the app declared.
    fn image_drawn(&self, target: Target) -> String;
    /// What an image DREW, as `loading`, `failed` or `shown`; `empty` for an
    /// unboxed image with nothing to show (docs/network-images-plan.md N15).
    fn image_phase(&self, target: Target) -> String;
    /// The texts of the container's label children, in child order, joined
    /// with `|` — the observation expect_order verifies.
    fn child_texts(&self, target: Target) -> String;
    /// The table's header bar as the TABLE PATH presented it —
    /// "<titles|joined> [^N|vN]", empty when no table rendered — read
    /// from the toolkit's own presentation, never the model
    /// (docs/tables-plan.md).
    fn columns_presented(&self, target: Target) -> String;
    /// The table's rows as per-row cell label texts: rows `|`-joined in
    /// the toolkit's child order, cells `,`-joined within a row.
    fn row_cells(&self, target: Target) -> String;
    /// The table observation expect_column_edges verifies: empty when the
    /// cells form exactly `want` leading-edge clusters within two device
    /// units AND the table spans its assigned flex track; otherwise the
    /// toolkit's own description, for the failure text. Geometry, never a
    /// model copy — a content-hugging table keeps every cluster right while
    /// drawing in a corner of its viewport.
    fn column_edges(&self, target: Target, want: usize) -> String;
    /// Empty when every header title's frame lies inside the table's own
    /// viewport along the rows' axis, within two device units; otherwise
    /// the frames it read, for the failure text (docs/tables-plan.md,
    /// ruled 2026-10-14).
    fn header_shown(&self, target: Target) -> String;
    /// The For's FIRST VISIBLE row and its collection's declared total, as
    /// this tier lays them out: `"<first> <total>"` (ruled 2026-08-25;
    /// docs/virtualization-plan.md §5). The band's WIDTH is a viewport
    /// metric and deliberately not here, so THIS PAIR CANNOT SEE WHETHER THE
    /// BAND EVER NARROWED (measured 2026-08-25 on the GTK lane —
    /// windowed.steps passed with the range report removed); the report
    /// loop's links are held statically by tools/check-table-tier.py and
    /// tools/check-gtk.py's census. A backend that does not window yet
    /// answers a SENTENCE, so the leg reddens carrying it.
    fn window_band(&self, target: Target) -> String;
    /// Scroll the For so the keyed row is the viewport's FIRST VISIBLE
    /// row. The empty string when it happened; otherwise a sentence
    /// naming what stopped it, which the step turns into its failure.
    fn scroll_to_row(&self, target: Target, key: &str) -> String;
    /// Drag `source` onto `destination` through this backend's own drag
    /// arms (docs/dnd-plan.md D10); `reorder` is Some(before) for a row
    /// landing on a row of its own For. The empty string when it ran,
    /// otherwise the sentence naming what stopped it. Defaulted, so a
    /// backend that has not grown its arms says so by name.
    fn drag(&self, source: Target, destination: Target, reorder: Option<bool>, across: Option<u32>) -> String {
        let _ = (source, destination, reorder, across);
        "drag is a depth slice on this backend (docs/dnd-plan.md §5)".to_owned()
    }

    /// The last drop on `target` as `<x> of <width>`, the x the backend
    /// reported in its `dropped` point and the target's width in the same
    /// units; anything else is the sentence saying why there is none.
    fn drop_across(&self, target: Target) -> String {
        let _ = target;
        "expect_drop_at is a depth slice on this backend".to_owned()
    }

    /// Drop `path` on `destination` as a source OUTSIDE this app would
    /// (docs/dnd-plan.md D6): the file lands as a picked file. The empty
    /// string when it ran, else the sentence naming what stopped it.
    fn drag_file(&self, path: &str, destination: Target) -> String {
        let _ = (path, destination);
        "drag_file is a depth slice on this backend (docs/dnd-plan.md §5)".to_owned()
    }
    /// The creation index of the FIRST widget of `kind` carrying the
    /// authored a11y_id `id`, and (when present) whose table sort tag
    /// carries `keys`, or None while no such widget exists — how a
    /// `kind@id[key.path]` target becomes the index every other read
    /// uses. Read from the BACKEND'S OWN records of the applied prop,
    /// never the script's hopes.
    fn resolve_id(&self, kind: TargetKind, id: &str, keys: Option<&str>) -> Option<isize>;
    /// How many widgets of `kind` the backend's registry holds: the length a
    /// `kind#index` target indexes (`try_resolve`), dead copies included, as
    /// the index reads count them.
    fn kind_count(&self, kind: TargetKind) -> usize;
    /// Click the column header at `column` through the platform's real
    /// header path, so it emits sort_requested.
    fn header_click(&self, target: Target, column: u32);
    /// Whether the mounted root fills the window's content area, read from
    /// the toolkit after forcing pending layout: the empty string when it
    /// does (within one device unit), otherwise a short platform-flavored
    /// description for the failure text alone. "Content area" is the
    /// platform's own notion — the safe area on iOS, the contentView on
    /// macOS, the window's child area on GTK and WinUI.
    fn root_fills(&self) -> String;
    /// Whether the scene has MOUNTED a root — the scene-ready wait's read
    /// (docs/deferred.md, the android `varied-python` WATCH): the first
    /// step's clock starts here, not at the script's handover.
    fn mounted(&self) -> bool;
    /// The window content inset, MEASURED from real layout — the gap
    /// between the padding container's outer extent and its children's
    /// offer, halved — as whole layout units in [`inset_reading`]'s spelling
    /// ("16", or "6 14" when the sides differ from the top and bottom).
    fn inset(&self) -> String;
    /// A CONTAINER's own content inset, the same halved-gap measurement one
    /// level down (its outer extent against its children's offer).
    fn container_inset(&self, target: Target) -> String;

    /// The RESOLVED typeface family, read off the real text views — what
    /// the toolkit ENDED UP WITH, never the family the app asked for
    /// (docs/styling-plan.md Slice 2b). On a brandless app that is the
    /// platform's own default, and saying so is the honest answer: every
    /// font API renders SOMETHING, so a Stage that answered "" or echoed
    /// the request would pass while the swap never happened.
    fn typeface(&self) -> String;
    /// The app icon's four quadrant samples, read off the picture the
    /// PLATFORM is holding — uppercase `RRGGBB`, clockwise from the top
    /// left (docs/app-identity-plan.md I8). WHEN THERE IS NO ICON the
    /// answer says what it MEASURED and what it could not tell apart, never
    /// a bare "none": the platforms document a fallback chain.
    fn app_icon(&self) -> String;
    /// One canvas's CANONICAL raster read back out of the core:
    /// `"<16 hex> <ops>/<l>,<t>,<r>,<b>"` (docs/canvas-plan.md §7.1). Every
    /// backend answers by asking kaya, so one frozen string says five
    /// platforms produced the same drawing. This proves NOTHING about what
    /// reached the screen; [`Stage::canvas_ink`] is what fails then.
    fn canvas_probe(&self, target: Target) -> String;
    /// The colour at declared normalized probe points, sampled from THE
    /// BACKEND'S OWN RENDERED SURFACE. Sample CENTRES of flat regions,
    /// never boundaries, through a 16-bit context with interpolation off.
    /// Its job is to prove the BLIT; the appearance rides the answer
    /// (`"<mode> RRGGBB/..."`) and the compare is tolerant by exactly ±1
    /// per channel — see [`INK_TOLERANCE`].
    fn canvas_ink(&self, target: Target, points: &str) -> String;
    /// WHICH SIZE the raster this canvas last produced is: `"track"` when
    /// it is the size the BACKEND reported, `"viewbox"` when it is the one
    /// the GUEST declared, and on disagreement all three numbers rather
    /// than a guess. Asked of the core, like [`Stage::canvas_probe`].
    fn canvas_raster_shape(&self, target: Target) -> String;
    /// ADVANCE THE FRAME CLOCK by one frame and drive every `tick` canvas
    /// at the core's own deterministic step (§15.4). The step is the
    /// core's, not the stage's, so a leg's frame count is one number in
    /// all three harnesses.
    fn frame(&self);
    /// The main-axis extents of the container's children, in child order,
    /// each as a whole percentage of their SUM — the only way a layout
    /// weight is observable at all, and their sum rather than the
    /// container's extent because spacing and padding are platform metrics.
    /// Read the alignment rect where the toolkit distinguishes it from the
    /// drawing frame (docs/traps.md — AppKit reads 1:3 as 2.90:1).
    fn child_shares(&self, target: Target) -> String;
    /// Whether the container's children (plumbing like leftover fillers
    /// excluded) span its content box along the main axis, read from the
    /// toolkit after forcing pending layout: the empty string when they
    /// do (within two device units), otherwise a short platform-flavored
    /// description for the failure text alone.
    fn container_fills(&self, target: Target) -> String;
    /// Whether a WIDGET spans the track its flex container assigned it, along
    /// that container's main axis. THE HALF OF THE GROW CONTRACT SHARES CANNOT
    /// SEE: three of the four backends read the TRACK in `child_shares`, so a
    /// widget drawn at a HARD SIZE inside a correct track splits its container
    /// exactly right and renders wrong, silently.
    fn widget_fills(&self, target: Target) -> String;
    /// Whether a WIDGET spans its flex container's content box along that
    /// container's CROSS axis — the breadth `widget_fills` cannot see. It
    /// exists for the scroll ruling of 2026-09-02: a scroll spans its
    /// parent's cross axis by default, and every backend hugged its content
    /// until the iOS driver's real pans found a 79pt viewport in a 375pt
    /// window.
    fn widget_spans_breadth(&self, target: Target) -> String;
    /// Empty when `target`'s drawn height is no greater than `against`'s,
    /// within one device unit; otherwise the two heights, for the failure
    /// sentence. THE SHAPE NO OTHER READER HAS: every geometry verb here
    /// reads WIDTH, so a row that grew taller than a row with more in it
    /// passed all of them — a WinUI row of one line shipped 14px taller
    /// than the same backend's row of two (docs/deferred.md, 2026-09-24).
    fn not_taller_than(&self, target: Target, against: Target) -> String;
    /// Empty when the ROW `target`'s drawn height exceeds the extent of its content
    /// children (every child but an empty container, which is a spacer and
    /// asks for nothing) plus its padding by no more than one device unit;
    /// otherwise both numbers. A container with no content child is refused.
    fn height_fits(&self, target: Target) -> String;
    /// Empty when the declared table ROW `target`'s selection surface (the
    /// ground an activatable row wears) clears its first cell's leading edge
    /// and its last cell's trailing edge by at least this backend's own cell
    /// padding; otherwise both readings and what they were measured against.
    /// A row outside a declared table, or one with no surface, is refused.
    fn row_inset(&self, target: Target) -> String;
    /// Empty when every cell of the declared table ROW `target` sits on the
    /// row's vertical centre within two units; otherwise the furthest cell
    /// with its box and the row's.
    fn row_centered(&self, target: Target) -> String;
    /// The left edge, in window points, of the target's drawn TEXT — a
    /// button's caption, a label's own text — off the toolkit; Err says why
    /// there is no reading (expect_text_aligned, M20 (1)).
    fn text_left(&self, target: Target) -> Result<f64, String>;
    /// The tint a container's drawn surface is nearest to — `accent`,
    /// `success`, `warning`, `critical`, `neutral`, or `none` for the bare
    /// ground — sampled 4 units inside its RIGHT edge at mid-height, in the
    /// padding band and clear of the corners, against the platform's
    /// own colours resolved in the current appearance, then what it
    /// sampled and the nearest candidates for the failure sentence; `<...>`
    /// when unread.
    fn fill_tint(&self, target: Target) -> String;
    /// Put the pointer over the target by the platform's own hover route
    /// (docs/styling-pass-plan.md §5): a desktop verb, cut on the phones.
    fn hover(&self, target: Target);
    /// Rest the pointer over the target outside the hover route: the
    /// desktop's own pointer brought over it, which the harness's window
    /// does not take; a desktop verb, cut on the phones.
    fn rest_pointer(&self, target: Target) -> Result<(), String>;
    /// Press the pointer's primary button over the target's centre by the
    /// platform's own route and hold it; a desktop verb, cut on the phones.
    fn pointer_down(&self, target: Target) -> Result<(), String>;
    /// Release the button pointer_down holds, where it pressed.
    fn pointer_up(&self) -> Result<(), String>;
    /// The window's back affordance's help text as the platform shows it on
    /// hover, read from the platform; `<...>` when there is none to read.
    fn back_help(&self, window: u64) -> String;
    /// A container's ground off its pixels (§5.1): `gradient` when the
    /// probe 4 units in at the top is the clamped stop and the one 4 units in
    /// at the bottom the page one unit under the container (the window ground
    /// when nothing is under it) and the midpoint holds 4.5:1 against
    /// the appearance's text, `image` when the top probe is the picture,
    /// `none` otherwise; then what it sampled, for the failure sentence.
    fn ground_read(&self, target: Target) -> String;
    /// An image's clip off three probes (§5.2): `rect`, `rounded`, `circle`,
    /// then the samples.
    fn shape_read(&self, target: Target) -> String;
    /// `on` or `off` off the accessibility tree's selected state, `<...>`
    /// when unread.
    fn selected_read(&self, target: Target) -> String;
    /// A checkbox's `on` or `off` off the accessibility tree's checked or
    /// pressed state, `<...>` when unread.
    fn checked_read(&self, target: Target) -> String;
    /// A label's ink against the standalone tints: `none`, `accent`,
    /// `success`, `warning`, `critical`, then what it sampled.
    fn label_tint(&self, target: Target) -> String;
    /// `shown` when the primary window's dock lies at its bottom edge across
    /// its width with every pane ending above it, `hidden` when no dock is
    /// on screen, else a description.
    fn dock_read(&self) -> String;
    /// `bound` when the backend holds a live player for the primary window's
    /// dock, `none` when it holds none, else a description.
    fn dock_player_read(&self) -> String;
    /// `none` when no progress line is drawn at the primary window's dock,
    /// else the fraction the drawn line shows, then what was read.
    fn dock_line_read(&self) -> String;
    /// The primary window's dock bar's height in points, less any system
    /// inset and progress line under it, then what was read; else a sentence
    /// saying why it was not read.
    fn dock_height_read(&self) -> String;
    /// The container's cross-axis placement, CLASSIFIED from geometry after
    /// forcing pending layout: "start", "center", "end", "stretch", or
    /// "baseline" when the coincidence holds for every child (within two
    /// device units), otherwise a short description (failure text only).
    /// Baseline is rows-only and classifies via each toolkit's own query.
    fn cross_mode(&self, target: Target) -> String;
    /// How many lines a row's children sit on, from geometry: the runs of
    /// children whose cross-axis boxes overlap (a centred row's tall image
    /// and short label share one line; a flowed row's second line starts
    /// where nothing above it reaches). Empty when the count is `want`,
    /// otherwise the count read (docs/layout-knobs-plan.md §2).
    fn row_lines(&self, target: Target, want: usize) -> String;
    /// The container's rendered arrangement axis: "horizontal" or
    /// "vertical", read from the backend's own layout state.
    fn container_axis(&self, target: Target) -> String;
    /// The stacked fold, measured off this backend's own tree (D7):
    /// "folded" when the child renders inside the table's viewport, "not
    /// folded" when it renders in its structural parent, and any other
    /// sentence is what the backend could actually see.
    fn fold_state(&self, child: Target, table: Option<Target>) -> String;
    /// A surface's REAL materialized title (the title bar on the
    /// desktops, the task label on Android) — never the scene model's
    /// copy, so a backend that ignored the write fails.
    fn window_title(&self, window: u64) -> String;
    /// A surface's REAL content extent in device-independent units — what
    /// expect_window_size compares against the advisory request.
    fn window_content_size(&self, window: u64) -> (f64, f64);
    /// Whether the surface is REALLY showing the platform's unsaved-work
    /// affordance — the observation `expect_dirty` verifies
    /// (docs/dirty-plan.md D5).
    ///
    /// THE READ IS PER-BACKEND AND THE SCRIPT IS NOT: `dirty` is one
    /// declaration with five different chromes (D2), and this verb is
    /// where that divergence is absorbed. From the platform wherever the
    /// platform has one — a model read would agree with itself.
    ///
    /// | backend | what to read |
    /// |---|---|
    /// | SwiftUI (macOS) | the window's CLOSE BUTTON element, attribute `AXEdited` (measured: it is not on the window element — the window's 29 attributes have no edited state) |
    /// | WinUI | the REAL OS caption through the existing title read: leading `*` present or absent |
    /// | GTK | the header-bar marker through the existing AT-SPI read |
    /// | SwiftUI (iOS), Compose | the applied window prop, read back through the interpreter — state, not chrome, because these platforms have none (D4). NOT vacuous: it fails if the prop never applied |
    fn window_dirty(&self, window: u64) -> bool;
    /// Whether the window REALLY fills its screen — the observation
    /// `expect_fullscreen` verifies, from the toolkit and never from the
    /// prop (docs/fullscreen-plan.md §5).
    fn window_fullscreen(&self, window: u64) -> bool;
    /// Drive the platform's own fullscreen door toward `on`, as the user
    /// would; it emits fullscreen_changed.
    fn user_fullscreen(&self, window: u64, on: bool);
    /// Where the window's title bar is, from the layout (docs/fullscreen-plan.md
    /// §9); None while it is still moving.
    fn window_titlebar(&self, window: u64) -> Option<Titlebar>;
    /// Move the real pointer to `spot` in the window, pressing nothing.
    fn move_pointer(&self, window: u64, spot: PointerSpot);
    /// Drive the surface's REAL chrome close (performClose, WM_CLOSE,
    /// gtk close) — a veto_close window emits close_requested and
    /// stays; a non-veto auxiliary closes and reports window_closed.
    fn close_window(&self, window: u64);
    /// The number of live surfaces, primary included.
    fn window_count(&self) -> usize;
    /// The REAL presented title of the live alert over the window, or None
    /// when no alert is live there — read from the platform dialog
    /// (NSAlert's messageText, ContentDialog's Title, ...), never the
    /// request's copy.
    fn alert_title(&self, window: u64) -> Option<String>;
    /// Drive the live alert's REAL answer path: activate the action button
    /// (choice 0 or 1) or the cancel slot (the sentinel) the way the
    /// platform's own dismissal would.
    fn choose_alert(&self, choice: u32);
    /// The number of live alerts (0 or 1).
    fn alert_count(&self) -> usize;
    /// The title of the notification the PLATFORM holds as delivered under
    /// this id, None when it holds none — the platform's own list
    /// (docs/tasks-s3-plan.md N5), never the request's copy.
    fn notification_title(&self, notification: u64) -> Option<String>;
    /// The badge the PLATFORM shows on the app's icon, "" for none: its own
    /// record, never kaya's copy of the count (docs/app-badge-plan.md §4).
    fn badge(&self) -> String;
    /// `expect_caption_menu`'s read: the mark, the hit test its centre
    /// answers, and the menu that answer opens.
    fn caption_menu(&self) -> Result<String, String> {
        Err("expect_caption_menu is Windows' verb, which only the windows lane appends \
             (tools/lib/lanes/win.py MODS): this backend draws no app mark in a caption"
            .to_owned())
    }
    /// The video view's centre pixel as the window server composited the
    /// window, converted to sRGB, as `RRGGBB`; `<…>` saying what was
    /// measured when there is no picture to read (docs/media-plan.md §3).
    fn video_ink(&self, target: Target) -> String;
    /// `expect_video_ink`'s per-channel tolerance on this platform: the
    /// window server's colour-managed read is VIDEO_INK_TOLERANCE, and a
    /// backend whose decoder converts YUV to RGB further off states its own
    /// measured number.
    fn video_ink_tolerance(&self) -> u8 {
        VIDEO_INK_TOLERANCE
    }
    /// The window's ground beside the video view, VIDEO_GROUND_OFFSET points
    /// right of its box at its vertical centre, read as video_ink reads.
    fn video_ground(&self, target: Target) -> String;
    /// The video view's box as the platform laid it out, `"<width> <height>"`
    /// in the platform's own units (points, DIPs or pixels: only the ratio is
    /// compared); `<…>` saying what was measured when there is none.
    fn video_box(&self, target: Target) -> String;
    /// The box's top-left corner, VIDEO_CORNER_INSET points in on both axes,
    /// read as video_ink reads the centre.
    fn video_corner(&self, target: Target) -> String;
    /// The caption text the video view shows now, "" for none: what kaya's
    /// caption renderer drew, or the platform's own cue where it draws.
    fn caption(&self, target: Target) -> String;
    /// Run the target's accessibility action named `name`; Err naming the
    /// actions it does carry.
    fn ax_action(&self, target: Target, name: &str) -> Result<(), String>;
    /// Send `action` to this app through the system's own remote-command
    /// route, refusing unless the system names THIS process as Now Playing
    /// (anything else would drive the user's own player).
    fn session_send(&self, action: &str) -> Result<(), String>;
    /// `"<title>" <state>` as this process published them to the system.
    fn now_playing(&self) -> String;
    /// The picture the system holds for this process's Now Playing,
    /// [`art_reading`]'s `RRGGBB WxH` or `none` as its first word, then
    /// what the platform said beside it; anything else says why it could not
    /// be read.
    fn now_playing_art(&self) -> String;
    /// The name the system gives the app whose session it holds as Now
    /// Playing, or why it could not be read.
    fn now_playing_app(&self) -> String;
    /// Whether this process holds the display-awake assertion.
    fn display_awake(&self) -> bool;
    /// Whether the platform's player `n`-th by id holds an item, or why
    /// there is none to read.
    fn player_open(&self, n: usize) -> Result<bool, String>;
    /// This platform's lane table (docs/media-plan.md §7a): the reason it is
    /// expected to refuse `item`, None where it plays it.
    fn media_refusal(&self, item: &str) -> Option<String>;
    /// This platform's table of items whose EMBEDDED captions it does not
    /// expose (docs/media-plan.md §7a, settled: MP4 text tracks on Windows).
    fn captions_absent(&self, item: &str) -> bool;
    /// Choose `emoji` in the emoji picker the app's command opened, through
    /// the picker's own route; Err naming what it found when none is open.
    fn pick_emoji(&self, emoji: &str) -> Result<(), String>;
    /// Open the colour picker's real surface, enter `color`'s RRGGBB in the
    /// surface's own hex field and close it as a user commits; Err naming
    /// what it found when the surface or its field is not there.
    fn pick_color(&self, target: Target, color: crate::Color) -> Result<(), String>;
    /// Activate a delivered notification: the shade's real tap where a test
    /// reaches it, the backend's own activation path where it cannot.
    fn activate_notification(&self, notification: u64);
    /// Send `text` from the notification's reply field, through the route
    /// `activate_notification` takes (docs/notification-reply-plan.md §4).
    /// "" once the reply went; otherwise why it could not.
    fn reply_notification(&self, notification: u64, text: &str) -> String;
    /// Ask the PLATFORM to open this URL from inside the process — the
    /// door a user's tap takes, so the warm delivery is measured through
    /// the real machinery (docs/app-links-plan.md L5). NARROW IT TO THIS
    /// APP: every kaya guest claims the same scheme (it defaults to the
    /// declared id) and a lane keeps many installed, so the platform's
    /// default handler is an undefined pick and a green-looking open with
    /// no delivery (measured 2026-09-09).
    fn open_link(&self, url: &str);
    /// What the live file picker is REALLY showing: the directory it is
    /// pointed at, and the file names its list actually contains — read
    /// from the platform panel, never from the request. None when no
    /// picker is live. Both halves matter: a panel aimed at the wrong
    /// place, or with a filter that excludes everything, presents
    /// perfectly and is useless.
    fn file_dialog_state(&self) -> Option<(String, Vec<String>)>;
    /// Drive the live picker's REAL answer path: select the named row and
    /// press Open, or press Cancel when `name` is None — the same controls
    /// a user works, not a synthesized completion.
    fn choose_file(&self, name: Option<&str>);
    /// Point the live picker at a directory, the way a user navigating
    /// there would leave it. HARNESS MACHINERY, NOT VOCABULARY — NOT a
    /// request field: WinUI's start location is a PickerLocationId ENUM of
    /// well-known folders, so a `directory` on the wire would be honorable
    /// on four platforms and not the fifth.
    fn goto_directory(&self, path: &str);
    /// What the live SAVE dialog is really showing: the directory, and the
    /// name in its name field. THE NAME HALF IS THE WHOLE POINT: a backend
    /// that ignored the name saves under the SUGGESTED one and every
    /// downstream assertion passes on the wrong file. NEVER REQUIRE ROWS
    /// HERE — NSSavePanel's collapsed form publishes none, and whether it is
    /// collapsed is a MACHINE-WIDE preference no gate reads
    /// (docs/probes/save-probe-mac.md). tools/lib/stage-coverage.py holds
    /// these three for GTK.
    fn save_dialog_state(&self) -> Option<(String, String)>;
    /// Type a name into the live save dialog's name field, the way a user
    /// would leave it. set_text's tier; whether it took is not assumed —
    /// expect_save_dialog reads it back.
    fn set_save_name(&self, name: &str);
    /// Press the live save dialog's REAL Save (`save`) or Cancel — the same
    /// controls a user works, so the dialog's own completion runs.
    fn confirm_save(&self, save: bool);
    /// Put content on the system clipboard FROM OUTSIDE THIS APP, and read
    /// it back the same way, through the platform's own clipboard tool.
    /// FOREIGN ON PURPOSE: a check where kaya reads what kaya wrote parses
    /// its own bad header happily. `kind` is a closed name (text, html,
    /// image, files) or a custom format id; the read answers the content,
    /// the basenames for files, the decoded size for an image, or "".
    fn clipboard_seed(&self, kind: &str, argument: &str);
    fn clipboard_read(&self, kind: &str) -> String;
    /// The surface whose stack the implicit expect_entries reads: the
    /// window's SELECTED SECTION when it has sections, else the window —
    /// stacks are per surface and back routes to the active section's
    /// (scene.rs, PushEntry; tools/scenes/tasks.steps pushes inside one).
    fn active_surface(&self, window: u64) -> u64 {
        window
    }
    /// A surface's navigation-stack depth — the observation expect_entries
    /// verifies.
    fn entry_count(&self, window: u64) -> usize;
    /// Drive the window's REAL back affordance.
    fn back(&self, window: u64);
    /// docs/media-player-plan.md M23 (2).
    fn back_look(&self, _window: u64) -> String {
        String::new()
    }
    /// The number of live sheets in the primary window's chain, read from
    /// the platform (the attached sheets, the open dialogs), never the
    /// model (docs/sheet-plan.md §4).
    fn sheet_count(&self) -> usize;
    /// The topmost live sheet's title as the platform holds it, None when
    /// no sheet is live.
    fn sheet_title(&self) -> Option<String>;
    /// The height the platform reports for the topmost sheet: "medium" or
    /// "large" where the platform has detents, "none" where it does not.
    fn sheet_detent(&self) -> String;
    /// Drive the platform's own cancel path on the topmost sheet.
    fn dismiss_sheet(&self);
    /// The active strip's document titles in order, off the platform's tabs
    /// (docs/doctabs-plan.md §4), None when no window holds documents.
    fn document_titles(&self) -> Option<Vec<String>>;
    /// The active document's title from the platform's selection state.
    fn active_document(&self) -> Option<String>;
    /// Whether the titled document's tab shows the unsaved mark; Err names
    /// what could not be read.
    fn document_dirty(&self, title: &str) -> Result<bool, String>;
    /// Empty when the front window's tab row sits where the platform's chrome
    /// puts it and draws only what it needs (WinUI: docs/doctabs-plan.md Q9);
    /// else what was measured. Read with every `expect_documents`.
    fn document_row(&self) -> String {
        String::new()
    }
    /// Drive the titled document's tab; Err when there is no such tab.
    fn select_document(&self, title: &str) -> Result<(), String>;
    /// Drive the titled document's own close affordance.
    fn close_document(&self, title: &str) -> Result<(), String>;
    /// Press the window's "+"; Err when none is drawn.
    fn new_document(&self) -> Result<(), String>;
    /// Move the titled document into a new native window.
    fn move_to_new_window(&self, title: &str) -> Result<(), String>;
    /// Close the native window holding the active document.
    fn close_native_window(&self) -> Result<(), String>;
    /// The toast the platform shows (docs/toast-plan.md T13): its text and
    /// its action's label ("" for none) read off the platform's own surface,
    /// None when none is on screen. Never the scene model.
    fn toast(&self) -> Option<(String, String)>;
    /// None when the shown toast ends above its window's dock (docs/toast-plan.md
    /// T8: above the content and its bottom bars); else what was measured.
    fn toast_over_dock(&self) -> Option<String>;
    /// None when the shown toast draws over every sheet presented on its window
    /// (docs/media-player-plan.md M16 (20)); else what was measured.
    fn toast_under_sheet(&self) -> Option<String>;
    /// Ok when the platform published an announcement of a toast with this
    /// text and action to a listener the harness holds; otherwise every
    /// announcement it heard.
    fn toast_announced(&self, text: &str, action: &str) -> Result<(), Vec<String>>;
    /// Press the shown toast's action, or its close, the platform's way;
    /// false when no such button is on screen.
    fn toast_action(&self) -> bool;
    fn toast_close(&self) -> bool;
    /// The text scale the toolkit reports for the process
    /// (docs/compliance-plan.md §2.1's read-back column); 1.0 where the
    /// platform has no text size.
    fn text_scale(&self) -> f64;
    /// Empty when every live label is allocated what its text needs at its
    /// width; else a sentence naming the first clipped label's text and
    /// both sizes.
    fn clipping(&self) -> String;
    /// THE OVERFLOW WALL (docs/traps.md, content wider than its viewport): a
    /// laid-out widget reaching past its scroll's viewport or its window
    /// across, outside a sideways scroll; empty when none.
    fn overflow(&self) -> String {
        String::new()
    }
    /// Read once, after `overflow` has outlasted its settle: what the
    /// overflowing widget's row was given and why. May disturb layout.
    fn overflow_detail(&self) -> String {
        String::new()
    }
    /// The layout direction the toolkit resolved at the root: "ltr"/"rtl".
    fn direction(&self) -> String;
    /// Empty when the row's first child sits at its trailing edge; else a
    /// sentence with both children's leading x.
    fn mirrored(&self, target: Target) -> String;
    /// The platform's own locale for the process, BCP-47.
    fn platform_locale(&self) -> String;
    /// The platform's own clock as the door reads it, `12` or `24`.
    fn hour_cycle(&self) -> String;
    /// What THIS platform's formatter writes for `value` of `kind` at
    /// `length`, asked independently of the core's door: the value is
    /// `YYYY-MM-DD` for a date, `HH:MM` for a time, both joined by `T` for
    /// date_time, a decimal for number and percent, `amount:CODE` for
    /// currency. Empty when the platform cannot answer.
    fn formatted(&self, kind: &str, value: &str, length: &str) -> String;
    /// The progress bar's state, read from the toolkit: the determinate
    /// fraction as an integer percent ("42%" — the slider verdict's
    /// spelling) or "indeterminate" while activity mode is on.
    fn progress_state(&self, target: Target) -> String;
    /// Drive the select's REAL selection path to the given option index —
    /// the toolkit's own change route, so the native handler emits
    /// value_changed (never a synthetic occurrence).
    fn choose(&self, target: Target, index: usize);
    /// The selected option's LABEL, read from the toolkit's own selection
    /// state — never a model copy. Labels, not indices: byte-compared
    /// across every language like all expects.
    fn selected_label(&self, target: Target) -> String;
    /// A segmented control's segments as the platform presents them: each
    /// segment's accessible name in order, the selected one bracketed
    /// (`"Day|[Week]|Month"`), or a sentence saying what was measured
    /// instead (docs/segmented-plan.md G5). Never the scene model.
    fn segments(&self, target: Target) -> String;
    /// The SEMANTIC ICON NAME the segment at `index` draws, read off the
    /// platform's own segment, or a sentence saying what was measured.
    fn segment_symbol(&self, target: Target, index: usize) -> String;
    /// The SEMANTIC ICON NAME a button, or an icon (docs/looks-plan.md §3.1),
    /// draws, read off the platform's own control, or a sentence saying what
    /// was measured.
    fn button_symbol(&self, target: Target) -> String;
    /// An expander's two platform readings, (the header publishes expanded,
    /// the body's first child is on screen), or a sentence saying what was
    /// measured instead; never the scene model (docs/expander-plan.md K8).
    fn expanded(&self, target: Target) -> Result<(bool, bool), String>;
    /// The registry index of the outermost expander enclosing `target`
    /// whose header the platform reports collapsed (docs/expander-plan.md
    /// K5); None when every enclosing expander is open or there is none.
    fn collapsed_ancestor(&self, target: Target) -> Option<usize>;
    /// Whether the platform's software keyboard is up over this window, or a
    /// sentence saying what was measured instead (docs/safe-area-plan.md A9).
    fn keyboard(&self) -> Result<bool, String>;
    /// The bar above the software keyboard in `expect_keyboard_bar`'s
    /// spelling (docs/phone-format-plan.md §4). A host with no software
    /// keyboard has no such bar.
    fn keyboard_bar(&self) -> Result<String, String> {
        Ok("none".to_owned())
    }
    /// The keyboard bar's row against its fade: whether the fade is drawn,
    /// and how far the row's content runs past its right edge.
    fn keyboard_bar_fade(&self) -> Result<BarFade, String> {
        Err("this backend draws no keyboard bar (docs/safe-area-plan.md A13)".to_owned())
    }
    /// Scroll the keyboard bar's row to its start or its end.
    fn scroll_keyboard_bar(&self, end: bool) -> Result<(), String> {
        let _ = end;
        Err("this backend draws no keyboard bar (docs/safe-area-plan.md A13)".to_owned())
    }
    /// Press the keyboard bar's button with this label the way a finger does;
    /// false when no such button is on screen.
    fn keyboard_bar_press(&self, _label: &str) -> bool {
        false
    }
    /// The target's verdict against the platform's safe area and keyboard:
    /// `safe` or `bleeds` as [`SafeWord`] spells them, or a sentence naming the
    /// frames it read (docs/safe-area-plan.md A9).
    fn safe(&self, target: Target) -> Result<SafeWord, String>;
    /// The window's top and bottom platform insets as words (`bar`, `cutout`,
    /// `none`), or a sentence saying what was measured instead.
    fn insets(&self) -> Result<(String, String), String>;
    /// Which system bars a container's ground runs under, a [`REACH_WORDS`]
    /// word first, then what was read. A desktop window has no system bars
    /// (docs/safe-area-plan.md A13).
    fn ground_reach(&self, _target: Target) -> String {
        "none (a desktop window has no system bars)".to_owned()
    }
    /// Whether each system bar's icons read on what is drawn behind them,
    /// `<status>/<navigation>` in [`BAR_ICON_WORDS`]. A desktop window has no
    /// system bars (A13).
    fn system_bars(&self) -> Result<String, String> {
        Ok("none/none".to_owned())
    }
    /// The grid observation: empty when the grid lays out in exactly `want`
    /// columns whose cells share their leading edges (within two device
    /// units); otherwise the toolkit's own description of the mismatch, for
    /// the failure text. Geometry, never a model copy.
    fn grid_columns(&self, target: Target, want: usize) -> String;
    /// Each cell of the grid as laid out, `(x, y, width, height)` in the grid's
    /// own space and child order, read off the toolkit; Err says why there is
    /// no reading (docs/media-player-plan.md M16 (1)).
    fn grid_cell_frames(&self, target: Target) -> Result<Vec<(f64, f64, f64, f64)>, String>;
    /// How many lines the label is drawn in and whether its text was cut
    /// short, off the toolkit's text layout (docs/media-player-plan.md M16 (2)).
    fn text_lines(&self, target: Target) -> Result<(usize, bool), String>;
    /// The control's drawn width in points, off the toolkit; Err says why
    /// there is no reading (docs/media-player-plan.md M16 (17)).
    fn width_of(&self, target: Target) -> Result<f64, String>;
    /// The target's laid-out frame in window points, (x, y, width, height)
    /// (expect_gap, M16 (3)).
    fn window_frame(&self, target: Target) -> Result<(f64, f64, f64, f64), String>;
    /// Every visible label and button: a description, the window it is in, and
    /// its laid-out frame `(x, y, width, height)` in that window, off the toolkit
    /// (docs/media-player-plan.md M16 (34)).
    fn laid_out_frames(&self) -> Vec<(String, u64, (f64, f64, f64, f64))>;
    /// A container ground's drawn top as 0xRRGGBB and whether the window reads
    /// dark, off the window's pixels (docs/media-player-plan.md M16 (35)).
    fn ground_top(&self, target: Target) -> Result<(u32, bool), String>;
    /// A container ground's last row and the page one unit under the
    /// container, 4 units in from its right edge, each 0xRRGGBB, and whether
    /// the window reads dark, off the window's pixels (Y2's fade).
    fn ground_fade(&self, target: Target) -> Result<(u32, u32, bool), String>;
    /// A colour fill's drawn surface at `expect_fill`'s probe (4 units inside
    /// the right edge at mid-height) and the ink on it (the pixel in the
    /// container's frame farthest from that surface), each 0xRRGGBB off the
    /// window's pixels (docs/looks-plan.md §3.2).
    fn fill_color(&self, target: Target) -> Result<(u32, u32), String>;
    /// A filled container's drawn corner radius, its height and the
    /// platform's card radius, each in layout units: the radius from
    /// [`corner_radius_px`] over the window's pixels (docs/looks-plan.md §6).
    fn corner(&self, target: Target) -> Result<(f64, f64, f64), String>;
    /// The scroll viewport's overflow, read from the toolkit after forcing
    /// pending layout: the empty string when the content exceeds the
    /// viewport, otherwise a short platform-flavored description of the two
    /// extents (failure text only).
    fn scroll_overflow(&self, target: Target) -> String;
    /// Drive the viewport to its end through the toolkit's REAL scrolling
    /// API.
    fn scroll_end(&self, target: Target);
    /// The app's own window, photographed at the run's first failed step
    /// while it is still the leg's, written where the lane's recorder pulls
    /// it; the sentence says what was written or why nothing was. Empty
    /// where the backend takes no such picture.
    fn failure_picture(&self) -> String {
        String::new()
    }
    /// Whether the content's end edge coincides with the viewport's (within
    /// two device units): the empty string when it does, otherwise a
    /// description (failure text only).
    fn scroll_at_end(&self, target: Target) -> String;
    /// Whether the content's LEADING edge coincides with the viewport's,
    /// along the scroll's own axis and in the layout's own direction (the
    /// right edge under a right-to-left locale): the empty string when it
    /// does, otherwise a description (failure text only).
    fn scroll_at_start(&self, target: Target) -> String;
    /// Whether the For in `target` stands scrolled to the row keyed `key`
    /// (docs/scroll-to-plan.md S7): the row's top at the viewport's top
    /// within two device units, or the row wholly inside a viewport at its
    /// end. The empty string when it does, otherwise what the toolkit's
    /// geometry says (failure text only).
    fn scrolled_to(&self, target: Target, key: &str) -> String;
    /// The primary window's section count, read from the REAL switcher
    /// control (tab bar items, stack pages), never the scene model.
    fn section_count(&self) -> usize;
    /// The ACTIVE section's title, from the platform's own selection state.
    fn active_section_title(&self) -> String;
    /// The SEMANTIC ICON NAME the REAL switcher row titled `title` draws,
    /// searched across every window — never the section record's `symbol`
    /// field, which is a decoded copy. On failure it says WHAT IT MEASURED
    /// and no more, because "wrong concept", "nothing drawn" and "not built
    /// yet" are three different bugs (invariant 3). TOTAL: a miss is a
    /// retryable non-match.
    fn section_symbol(&self, title: &str) -> String;
    /// The count the switcher row draws, as decimal text, "0" when none; a miss
    /// says what it measured, the section_symbol rule (docs/tasks-s2-plan.md T2).
    fn section_badge(&self, title: &str) -> String;
    /// The ARM the sections render actually took, "bar" or "sidebar", for
    /// the given window — stamped by the render body, never derived from
    /// the declared prop (the expect_split rule).
    fn sections_presentation(&self, window: u64) -> String;
    /// The appearance the platform reports for the app — "light" or "dark",
    /// read back from the toolkit, then the SOURCE: "system" when the
    /// toolkit's override slot is empty, "override" when it is filled
    /// (docs/tasks-s2b-plan.md R4; tools/check-appearance.py). A scene
    /// wanting "system" after the app chose it holds on a dark host too.
    fn appearance(&self) -> String;
    /// Drive the switcher to the section at `index` (add order) through the
    /// platform's real switching path — the user's route, so it emits
    /// section_selected (choose/toggle precedent).
    fn select_section(&self, index: usize);
    /// Drive the REAL activation path of the menu item at the `>`-joined
    /// label path — through the bar (or its phone overflow), or the OPEN
    /// context menu when a context_open preceded — so the platform's own
    /// action route emits menu_activated / menu_toggled /
    /// menu_value_changed, never a synthetic occurrence.
    fn menu_activate(&self, path: &str);
    /// Open the context menu attached to the live widget through the
    /// platform's own gesture route (right-click, long-press), so a
    /// following menu_activate resolves against the OPEN menu.
    fn context_open(&self, target: Target);
    /// `menu_open`: the bar's menu at `path` drawn open and left open, or
    /// what was found instead.
    fn menu_open(&self, path: &str) -> Result<String, String> {
        Err(format!(
            "menu_open {path:?}: GTK's and WinUI's verb, for the hand tools' photographs; \
             this backend opens no menu bar menu from the harness"
        ))
    }
    /// Run the row's context item `label` through its swipe. The default is
    /// the context menu, the route where a backend lowers no swipe
    /// (docs/swipe-actions-plan.md R1).
    fn swipe_action(&self, target: Target, label: &str) -> String {
        let declared = self.swipe_actions(target);
        if !declared.split('/').any(|entry| entry.split_once(':').is_some_and(|(_, l)| l == label)) {
            return format!("{label:?} is not among {target:?}'s swipe items ({declared})");
        }
        self.context_open(target);
        self.menu_activate(label);
        String::new()
    }
    /// The row's swipe items as `swipe_spec` spells them, each read from
    /// what this backend lowered it to: a swipe surface where there is one,
    /// the context menu's own model where the item stays in the menu.
    fn swipe_actions(&self, target: Target) -> String;
    /// The anchor's context menu as `context_spec` spells it, read from the
    /// menu the platform presents where it can be built without a gesture,
    /// the anchored catalog where it cannot (DESIGN.md, "Where a platform
    /// cannot say it").
    fn context_items(&self, target: Target) -> String;
    /// The top-level catalog count, read from the REAL materialized bar (or
    /// the phone overflow's group list) — never the scene model's copy.
    fn menu_count(&self) -> usize;
    /// The REAL menu bar's menus in bar order, dress included, and whether
    /// this host's menus draw chords; Err names why it could not be read.
    fn menu_bar(&self) -> Result<(Vec<BarMenu>, bool), String> {
        Err("this stage reads no menu bar".to_owned())
    }
    /// The target's accessibility ROLE and spoken LABEL as `<role>/<label>`,
    /// read from the PLATFORM'S OWN accessibility peer — never the scene
    /// model and never kaya's memory of what it set, which would make this
    /// verb agree with itself. Role is normalized to the closed set in
    /// `check_ax`; `unknown` is legal and honest.
    fn ax(&self, target: Target) -> String;

    /// The control's HINT as the platform publishes it — what activating
    /// it does. Read from the same tree as `ax`, never from kaya's model.
    fn ax_hint(&self, target: Target) -> String;
    /// The control's HELP TEXT as the platform offers it — the tooltip a
    /// desktop shows, read off the control or the accessibility tree, never
    /// kaya's model (docs/tooltip-plan.md T5).
    fn help_text(&self, target: Target) -> String;
    /// The tooltip a resting pointer raises at the target's centre: the
    /// innermost help on the path, as the toolkit resolves it.
    fn tooltip_at(&self, target: Target) -> String;
    /// The window catalog's live presentation,
    /// `<size class>/<presentation>` — see Step::ExpectMenuPresentation.
    /// Both halves must come FROM THE PLATFORM: the failure being gated is
    /// a lowering that disagrees with the window it is in, and a
    /// model-sourced answer cannot see that.
    fn menu_presentation(&self) -> String;
    /// Resize `window` to WxH in DIP through the platform's real window-
    /// resize path, blocking until the new size is applied so the size-
    /// class-driven arms have re-run by the time this returns. Hosts
    /// without commandable window size reject the scene loudly rather than
    /// silently no-op.
    fn resize_window(&self, window: u64, width: f64, height: f64);
    /// Drag the primary window's sidebar divider until the sidebar is
    /// `width` wide, by the user's own route; Err names why it could not.
    fn drag_sidebar(&self, width: f64) -> Result<(), String>;
    /// The primary window's sidebar column width; Err names why it is unread.
    fn sidebar_width(&self) -> Result<f64, String>;
    /// The window's live list-detail presentation — see Step::ExpectSplit.
    /// The presentation half must name THE ARM THAT RENDERED, read from
    /// the view layer's own stamp, never derived from the prop or the size
    /// class: a derived answer agrees with the lowering by construction.
    fn split_presentation(&self) -> String;
    /// The window's visible panes, `<size class>/<positions>` — see
    /// Step::ExpectPanes. Positions must come from the backend's REAL
    /// arrangement wherever more than two panes can stand; a two-pane
    /// world may compose `panes_positions` over its split stamp, which
    /// is exact there (root + top, or the top alone).
    fn panes_reading(&self) -> String;
    /// The menu item's state along one axis, read from the platform's real
    /// menu chrome and spelled in the steps grammar's own words
    /// ("enabled"/"disabled", "checked"/"unchecked", "value N") — never a
    /// model copy. TOTAL: a missing item reads as a short description ("no
    /// such item"), so expect_menu doubles as the wait for a catalog
    /// rebuild to land.
    fn menu_state(&self, path: &str, aspect: MenuAspect) -> String;
    /// The SEMANTIC ICON NAME the platform's real menu item carries — read
    /// from the materialized item's image accessibility description, never
    /// from the model. On failure it says WHAT IT MEASURED: `"no such
    /// item"`, `"no symbol"`, or the platform glyph string that failed to
    /// resolve; a backend that cannot tell "never lowered" from "lowered
    /// and rejected" says the one thing it knows (invariant 3).
    fn menu_symbol(&self, path: &str) -> String;
    /// What this window's chrome DID with the promotion list, spelled
    /// `<promoted found>/<promoted>/<items>/<remainder's home>` — see
    /// Step::ExpectToolbar. The chrome numbers come FROM THE PLATFORM'S OWN
    /// BAR and the catalog number from the model, from two different sides:
    /// an answer computed once and reported twice would agree with itself.
    fn toolbar_chrome(&self) -> String;
    /// One toolbar item's aspect, read off the REAL chrome: the semantic
    /// symbol name it draws, or `"enabled"`/`"disabled"`. TOTAL, like
    /// `menu_state`. The enablement half is where "print only what you
    /// measured" bites — on macOS `NSToolbarItem.isEnabled` stays `true` for
    /// a visibly disabled button, so each backend reads the property its own
    /// disable moves and names it at the arm.
    fn toolbar_item(&self, label: &str, aspect: &str) -> String;
    /// Drive the platform's key-equivalent dispatch for a canonical
    /// shortcut spelling — at minimum the same table the platform's own key
    /// event would traverse, emitting the SAME menu_activated the item's
    /// direct activation would (one dispatch path).
    fn shortcut(&self, spelling: &str);
    /// THE TEXT-RANGE READS, one per primitive. Read the table before
    /// writing an arm: the wrong SOURCE passes with the lowering
    /// deleted.
    ///
    /// | | source it MUST come from | mac (built) | windows | linux | ios/android |
    /// |---|---|---|---|---|---|
    /// | `highlights` | the platform's text attribute layer | `AXAttributedStringForRange` -> `AXBackgroundColor` runs (0.58ms for 60 runs over 1.9k chars, measured) | provider-side in-process `GetAttributeValue(BackgroundColor)` — never a UIA client attach, which is the file-dialog era's crash class | AT-SPI text attributes over the GtkTextTag | the interpreter's own view state |
    /// | `selection` | the platform's selection | `AXSelectedTextRange` | `GetSelection` | AT-SPI `GetSelection` | `selectedRange` / the field's selection |
    /// | `revealed` | the platform's VIEWPORT, never a model | `AXVisibleCharacterRange`, containment | `GetVisibleRanges` | the GtkScrolledWindow viewport geometry the foundation added | the scroll view's visible rect |
    ///
    /// SPELLING, both range verbs: `<start>:<end>=<covered text>` per
    /// range, `|`-joined, ascending; `""` when there is nothing. The
    /// offsets are UTF-8 BYTE offsets — the protocol's unit, not the
    /// backend's. This is the one place a backend converts an offset in the
    /// READING direction; the covered text beside it is what stops the read
    /// from being the lowering's own inverse (see Step::ExpectHighlights).
    ///
    /// TOTAL, like `menu_state`: a target that is not a textarea, or a
    /// widget that has vanished, answers with a short description rather
    /// than panicking, so these double as the wait for a render.
    fn highlights(&self, target: Target) -> String;
    fn selection(&self, target: Target) -> String;
    /// `visible` when the byte range is inside the widget's viewport,
    /// `offscreen` when it is not.
    fn revealed(&self, target: Target, range: TextRange) -> String;
    /// The textarea's gutter as drawn: `None` when it draws none, else one
    /// row per line fragment of the text inside the viewport, top to bottom,
    /// with the number the gutter drew beside it (docs/code-surface-plan.md
    /// G5). The fragments come from the text's own layout and the numbers
    /// from the gutter's last drawing pass, never from kaya's model.
    fn gutter(&self, target: Target) -> Result<Option<GutterRead>, String> {
        let _ = target;
        Err("expect_gutter is a depth slice on this backend (docs/code-surface-plan.md §6)".to_owned())
    }
    /// Where a textarea's text ends against the viewport that shows it, in
    /// the viewport's own units (`expect_no_overscroll`).
    fn text_foot(&self, target: Target) -> Result<TextFoot, String> {
        let _ = target;
        Err("expect_no_overscroll is a depth slice on this backend (docs/editor-plan.md E7)".to_owned())
    }
    /// The caret colour a text field draws and the ground under it, each
    /// 0xRRGGBB, and where each was read (`expect_caret_contrast`).
    fn caret_colors(&self, target: Target) -> Result<CaretColors, String> {
        let _ = target;
        Err("expect_caret_contrast is a depth slice on this backend (docs/editor-plan.md E7)".to_owned())
    }
    /// The face the toolkit resolved for a text kind, read off the font the
    /// widget holds, and the family the app asked for, "" for none
    /// (docs/code-surface-plan.md M4).
    /// The face a text kind (or a range of a textarea's text) draws, read
    /// off the resolved font (docs/font-picker-plan.md §2.5).
    fn font_face(&self, target: Target, range: Option<TextRange>) -> Result<DrawnFace, String> {
        let _ = (target, range);
        Err("expect_face face is a depth slice on this backend (docs/font-picker-plan.md §8)".to_owned())
    }
    /// The open font picker's families, each with its own fixed-pitch trait,
    /// read off the picker's list; None when no picker is open.
    fn font_dialog_families(&self) -> Result<Option<Vec<ListedFamily>>, String> {
        Err("expect_font_dialog is a depth slice on this backend (docs/font-picker-plan.md §8)".to_owned())
    }
    /// What the open picker's list selects; None when no picker is open.
    fn font_dialog_selected(&self) -> Result<Option<SelectedFamily>, String> {
        Err("expect_font_dialog selected is a depth slice on this backend (docs/font-picker-plan.md §8)".to_owned())
    }
    /// Choose in the open picker through its own controls, or cancel.
    fn pick_font(&self, choice: Option<&crate::protocol::FontChoice>) -> Result<(), String> {
        let _ = choice;
        Err("pick_font is a depth slice on this backend (docs/font-picker-plan.md §8)".to_owned())
    }
    fn face(&self, target: Target) -> Result<FaceRead, String> {
        let _ = target;
        Err("expect_face is a depth slice on this backend (docs/code-surface-plan.md §6)".to_owned())
    }
    /// A textarea's text column, read off the toolkit (docs/looks-plan.md §3.8).
    fn measure(&self, target: Target) -> Result<MeasureRead, String> {
        let _ = target;
        Err("expect_measure is a depth slice on this backend (docs/looks-plan.md §3.8)".to_owned())
    }
    /// The weight the widget draws `range` at, as `bold ...` or `regular ...`
    /// followed by what the reading measured (docs/phone-format-plan.md §6).
    fn drawn_weight(&self, target: Target, range: TextRange) -> Result<String, String> {
        let _ = (target, range);
        Err("expect_weight is a depth slice on this backend (docs/phone-format-plan.md §6)".to_owned())
    }
    /// The size of the widget's resolved font and the size the platform
    /// gives its kind and role now, in one unit (docs/code-surface-plan.md S3).
    fn text_size(&self, target: Target) -> Result<(f64, f64), String> {
        let _ = target;
        Err("expect_scaled is a depth slice on this backend (docs/code-surface-plan.md §6)".to_owned())
    }
    /// Start an input-method composition in the target, leaving `text`
    /// MARKED — displayed, uncommitted, invisible to the app. The platform's
    /// own composition entry point (`setMarkedText:`, `IMM`/`TSF`,
    /// `gtk_im_context`, `InputConnection.setComposingText`), never a text
    /// write: a plain insertion proves nothing about D4. Blocks until the
    /// composition is live.
    fn compose(&self, target: Target, text: &str);
    /// Format `range` (UTF-8 bytes) of a rich textarea THROUGH THE WIDGET'S
    /// OWN ACT: select the range, then the path an app's format_text takes,
    /// so the widget reports text_formatted exactly as for a user; `off`
    /// removes the attribute and a collapsed range arms the typing attribute
    /// (docs/rich-text-plan.md R9).
    fn format(&self, target: Target, range: TextRange, name: &str, value: &str, off: bool);
    /// The CORE's attribute runs for a rich textarea, spelled by the core
    /// (`Scene::rich_runs_string`) so five lanes compare one string.
    fn rich_runs(&self, target: Target) -> String;
    /// The last text_edited the core published for the widget, spelled by
    /// the core (`Scene::last_edit_string`).
    fn last_edit(&self, target: Target) -> String;
    /// One named key ([`PRESS_KEYS`]) as a REAL keystroke at whatever holds
    /// focus, under `type_text`'s five contract points — the caret goes to
    /// the END first, as for text; a caret-preserving key is the split
    /// case's verb and is not written (docs/rich-text-plan.md §11). The
    /// widget decides what the key means (a newline in a textarea,
    /// activation in an entry), which is why `type` never carries it.
    fn press(&self, key: &str);
    /// `select_text`: the selection placed as a user would leave it.
    fn select_text(&self, _target: Target, _range: TextRange) -> Result<(), String> {
        Err(not_built_yet("select_text"))
    }
    /// The list markers the arm drew, `start:level marker|...`, and the
    /// core's own numbering beside it.
    fn drawn_markers(&self, _target: Target) -> Result<(String, String), String> {
        Err(not_built_yet("expect_markers"))
    }
    /// What the platform's accessibility tree tells of the list item holding
    /// the caret beyond its text; `<none>` when nothing.
    fn ax_item(&self, _target: Target) -> Result<String, String> {
        Err(not_built_yet("expect_ax_item"))
    }
    /// The field's text as the platform's accessibility tree gives it.
    fn ax_text(&self, _target: Target) -> Result<String, String> {
        Err(not_built_yet("expect_ax_text"))
    }
    /// An overlay's drawn frame and its layers container's box as
    /// `(x, y, width, height)` in one space, and whether the layout runs right
    /// to left (docs/layering-plan.md LY13).
    fn placed(&self, _target: Target) -> Result<(Frame, Frame, bool), String> {
        Err(not_built_yet("expect_placed"))
    }
    /// A real pointer press and release at [`place_point`] of the target's frame.
    fn tap_at(&self, _target: Target, _place: &str) -> Result<(), String> {
        Err(not_built_yet("tap_at"))
    }
    /// The targets' specs in the order the platform's screen reader reaches
    /// them; a target it never reaches is left out.
    fn ax_order(&self, _targets: &[Target]) -> Result<Vec<String>, String> {
        Err(not_built_yet("expect_ax_order"))
    }
    /// A real click on a paragraph's drawn marker.
    fn click_marker(&self, _target: Target, _start: u64) -> Result<(), String> {
        Err(not_built_yet("click_marker"))
    }
    /// Drive the presented text colour picker; `want` is the step's colour
    /// spelling, one colour or one per appearance.
    fn pick_text_color(&self, _target: Target, _want: &str) -> Result<(), String> {
        Err(not_built_yet("pick_text_color"))
    }
    /// A run's drawn ink as `<light|dark> RRGGBB`.
    fn text_ink(&self, _target: Target, _range: TextRange) -> Result<String, String> {
        Err(not_built_yet("expect_text_ink"))
    }
    /// A run's drawn ground as `<light|dark> RRGGBB`.
    fn text_ground(&self, _target: Target, _range: TextRange) -> Result<String, String> {
        Err(not_built_yet("expect_text_ground"))
    }
    /// Report the verdict and end the process (backends own their exit
    /// discipline: process::exit, request_exit, _exit after finishing
    /// the Activity, ...).
    fn finish(&self, code: i32, verdict: &str);
}

/// Cut one script LINE into statements at `;` — the newline stand-in for
/// transports that cannot carry a newline. QUOTE-AWARE: kaya's own asset
/// miss sentence contains a semicolon, a `"` TOGGLES, and
/// tools/check-steps.py refuses an unbalanced statement. ALL THREE
/// INTERPRETERS SPLIT IDENTICALLY, and tools/scenes/assets.steps freezes a
/// quoted `;` on every lane through all three.
fn split_statements(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut quoted = false;
    for (i, c) in line.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ';' if !quoted => {
                out.push(&line[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&line[start..]);
    out
}

/// Where a title bar is (`expect_titlebar`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Titlebar {
    Hidden,
    Shown,
    Overlay,
}

impl Titlebar {
    const WORDS: [(Self, &'static str); 3] =
        [(Self::Hidden, "hidden"), (Self::Shown, "shown"), (Self::Overlay, "overlay")];

    pub fn word(self) -> &'static str {
        Self::WORDS.iter().find(|(t, _)| *t == self).map_or("", |(_, w)| w)
    }

    fn parse(rest: &str) -> Result<Self, String> {
        let rest = rest.trim();
        Self::WORDS.iter().find(|(_, w)| *w == rest).map(|(t, _)| *t).ok_or_else(|| {
            format!("expect_titlebar wants hidden|shown|overlay, got {rest:?}")
        })
    }
}

/// A spot for the pointer (`move_pointer`): the top edge's middle, or the
/// window's centre.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerSpot {
    Top,
    Center,
}

impl PointerSpot {
    fn parse(rest: &str) -> Result<Self, String> {
        match rest.trim() {
            "top" => Ok(Self::Top),
            "center" => Ok(Self::Center),
            other => Err(format!("move_pointer wants top|center, got {other:?}")),
        }
    }
}

/// `relaunch`'s one optional argument: the PLAIN door
/// (docs/tasks-s4-plan.md P5), beside the bare form's notification one.
/// tools/check-steps.py holds the same word from the scene side.
pub(crate) const PLAIN_DOOR: &str = "launch";
/// The LINK door, whose one quoted argument is the URL
/// (docs/app-links-plan.md L5). tools/check-steps.py holds the same word
/// and the same shape from the scene side.
pub(crate) const LINK_DOOR: &str = "link";
/// The platform's continuation (docs/restoration-plan.md SR15).
pub(crate) const RESUME_DOOR: &str = "resume";
/// The user's dismissal (docs/restoration-plan.md SR15).
pub(crate) const FRESH_DOOR: &str = "fresh";

pub fn parse(script: &str) -> Result<Vec<Step>, String> {
    let mut steps = Vec::new();
    // Comments are whole newline-delimited lines; only the statements
    // that remain also split on `;`.
    for raw_line in script.split('\n') {
        let raw_line = raw_line.trim();
        if raw_line.is_empty() || raw_line.starts_with('#') {
            continue;
        }
        for raw in split_statements(raw_line) {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (op, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let rest = rest.trim();
        let step = match op {
            "settle" => Step::Settle(
                rest.parse()
                    .map_err(|_| format!("settle wants milliseconds: {line:?}"))?,
            ),
            "expect_stall" => Step::ExpectStall,
            "expect_no_stall" => Step::ExpectNoStall,
            "click" => Step::Click(parse_target(rest)?),
            "double_click" => {
                let target = parse_target(rest)?;
                if !matches!(target.kind, TargetKind::Row | TargetKind::Column) {
                    return Err(format!("double_click wants an activatable row or column: {line:?}"));
                }
                Step::DoubleClick(target)
            }
            "toggle" => {
                let (target, state) = rest
                    .split_once(char::is_whitespace)
                    .ok_or_else(|| format!("toggle wants a target and on|off: {line:?}"))?;
                Step::Toggle(
                    parse_target(target)?,
                    match state.trim() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("toggle wants on|off, got {other:?}")),
                    },
                )
            }
            "set_value" => {
                let (target, value) = rest
                    .split_once(char::is_whitespace)
                    .ok_or_else(|| format!("set_value wants a target and a number: {line:?}"))?;
                let target = parse_target(target)?;
                let number = |text: &str| {
                    text.trim().parse::<f64>().map_err(|_| format!("set_value wants a number: {line:?}"))
                };
                if target.kind == TargetKind::Range {
                    let (thumb, value) = value.trim().split_once(char::is_whitespace).ok_or_else(|| {
                        format!("set_value on a range wants a thumb (low|high) and a number: {line:?}")
                    })?;
                    Step::SetThumb(target, Thumb::parse(thumb, line)?, number(value)?)
                } else {
                    Step::SetValue(target, number(value)?)
                }
            }
            "hold" | "release" => {
                let mut words = rest.split_whitespace();
                let target = parse_target(words.next().unwrap_or_default())?;
                if target.kind != TargetKind::Slider {
                    return Err(format!("{op} holds a slider's thumb, not {target:?}: {line:?}"));
                }
                let to = match (op, words.next(), words.next(), words.next()) {
                    (_, None, _, _) => None,
                    ("hold", Some("at"), Some(v), None) => {
                        Some(v.parse::<f64>().map_err(|_| format!("hold's `at` wants a number: {line:?}"))?)
                    }
                    _ => {
                        let tail = if op == "hold" { " [at <value>]" } else { "" };
                        return Err(format!("{op} wants `<slider>`{tail}: {line:?}"));
                    }
                };
                if op == "hold" { Step::Hold(target, to) } else { Step::Release(target) }
            }
            "expect_thumb" => {
                let (target, text) = rest
                    .split_once(char::is_whitespace)
                    .ok_or_else(|| format!("expect_thumb wants a target and a fraction: {line:?}"))?;
                let target = parse_target(target)?;
                let (thumb, text) = match target.kind {
                    TargetKind::Slider => (None, text),
                    TargetKind::Range => {
                        let (thumb, text) = text.trim().split_once(char::is_whitespace).ok_or_else(|| {
                            format!("expect_thumb on a range wants a thumb (low|high) and a fraction: {line:?}")
                        })?;
                        (Some(Thumb::parse(thumb, line)?), text)
                    }
                    _ => return Err(format!("expect_thumb reads a slider or a range, not {target:?}")),
                };
                let want = parse_string(text)?;
                if want.parse::<f64>().ok().map(spelled_fraction).as_deref() != Some(want.as_str()) {
                    return Err(format!(
                        "expect_thumb wants a fraction in two decimals, trailing zeros dropped \
                         (0.25, 0.2, 1), got {want:?} in {line:?}"
                    ));
                }
                Step::ExpectThumb(target, thumb, want)
            }
            "expect_press_takes" => {
                let mut words = rest.splitn(3, char::is_whitespace);
                let (Some(target), Some(at), Some(want)) = (words.next(), words.next(), words.next()) else {
                    return Err(format!(
                        "expect_press_takes wants a range, a value on its track and a thumb: {line:?}"
                    ));
                };
                let target = parse_target(target)?;
                if target.kind != TargetKind::Range {
                    return Err(format!("expect_press_takes reads a range, not {target:?}"));
                }
                let at = at
                    .parse::<f64>()
                    .map_err(|_| format!("expect_press_takes wants a number after the range: {line:?}"))?;
                let want = parse_string(want)?;
                Thumb::parse(&want, line)?;
                Step::ExpectPressTakes(target, at, want)
            }
            "set_date" => {
                let (target, date) = rest
                    .split_once(char::is_whitespace)
                    .ok_or_else(|| format!("set_date wants a target and YYYY-MM-DD: {line:?}"))?;
                Step::SetDate(
                    parse_target(target)?,
                    date.trim().parse().map_err(|why| format!("set_date: {why} in {line:?}"))?,
                )
            }
            "set_time" => {
                let (target, time) = rest
                    .split_once(char::is_whitespace)
                    .ok_or_else(|| format!("set_time wants a target and HH:MM: {line:?}"))?;
                Step::SetTime(
                    parse_target(target)?,
                    time.trim().parse().map_err(|why| format!("set_time: {why} in {line:?}"))?,
                )
            }
            "expect_value" => {
                let (target, text) = rest
                    .split_once(char::is_whitespace)
                    .ok_or_else(|| format!("expect_value wants a target and a string: {line:?}"))?;
                let want = parse_string(text)?;
                let target = parse_target(target)?;
                let arity = if target.kind == TargetKind::Range { 2 } else { 1 };
                let words: Vec<&str> = want.split(' ').collect();
                let canonical = words.len() == arity
                    && words.iter().all(|w| w.parse::<f64>().ok().map(spelled_slider).as_deref() == Some(*w));
                if !canonical {
                    return Err(format!(
                        "expect_value wants {arity} number(s) in the fixed spelling (up to six \
                         decimals, no trailing zeros: 0.75, 40; a range's two space-separated), \
                         got {want:?} in {line:?}"
                    ));
                }
                if !matches!(target.kind, TargetKind::Slider | TargetKind::NumberField | TargetKind::Range) {
                    return Err(format!("expect_value reads a slider, a range or a number field, not {target:?}"));
                }
                Step::ExpectValue(target, want)
            }
            "unfocus" => {
                let target = parse_target(rest.trim())?;
                if target.kind != TargetKind::NumberField {
                    return Err(format!("unfocus drives a number field, not {target:?}"));
                }
                Step::Unfocus(target)
            }
            "nudge" => {
                let (target, way) = rest
                    .split_once(char::is_whitespace)
                    .ok_or_else(|| format!("nudge wants a target and up or down: {line:?}"))?;
                let target = parse_target(target)?;
                let (thumb, way) = match target.kind {
                    TargetKind::NumberField | TargetKind::Slider => (None, way.trim()),
                    TargetKind::Range => {
                        let (thumb, way) = way.trim().split_once(char::is_whitespace).ok_or_else(|| {
                            format!("nudge on a range wants a thumb (low|high) and up or down: {line:?}")
                        })?;
                        (Some(Thumb::parse(thumb, line)?), way.trim())
                    }
                    _ => return Err(format!("nudge steps a number field, a slider or a range, not {target:?}")),
                };
                let up = match way {
                    "up" => true,
                    "down" => false,
                    other => return Err(format!("nudge goes up or down, not {other:?}: {line:?}")),
                };
                match thumb {
                    Some(thumb) => Step::NudgeThumb(target, thumb, up),
                    None => Step::Nudge(target, up),
                }
            }
            "set_color" => {
                let (target, color) = rest
                    .split_once(char::is_whitespace)
                    .ok_or_else(|| format!("set_color wants a target and RRGGBBAA: {line:?}"))?;
                Step::SetColor(
                    parse_target(target)?,
                    color.trim().parse().map_err(|why| format!("set_color: {why} in {line:?}"))?,
                )
            }
            "pick_color" => {
                let (target, hex) = rest
                    .split_once(char::is_whitespace)
                    .ok_or_else(|| format!("pick_color wants a target and RRGGBB: {line:?}"))?;
                let hex = hex.trim();
                if hex.len() != 6 {
                    return Err(format!("pick_color: the surface's hex field takes RRGGBB, six digits, not {hex:?}"));
                }
                Step::PickColor(
                    parse_target(target)?,
                    format!("{hex}FF").parse().map_err(|why| format!("pick_color: {why} in {line:?}"))?,
                )
            }
            "expect_color" => {
                let (target, text) = rest
                    .split_once(char::is_whitespace)
                    .ok_or_else(|| format!("expect_color wants a target and a string: {line:?}"))?;
                let want = parse_string(text)?;
                let canonical = want
                    .parse::<crate::Color>()
                    .map_err(|why| format!("expect_color: {why} in {line:?}"))?
                    .to_string();
                if canonical != want {
                    return Err(format!(
                        "expect_color spells a colour in capitals, {canonical:?}, not {want:?}: {line:?}"
                    ));
                }
                Step::ExpectColor(parse_target(target)?, want)
            }
            "expect_picker" => {
                let (target, text) = rest
                    .split_once(char::is_whitespace)
                    .ok_or_else(|| format!("expect_picker wants a target and a string: {line:?}"))?;
                let want = parse_string(text)?;
                if want.parse::<crate::Date>().is_err() && want.parse::<crate::Time>().is_err() {
                    return Err(format!(
                        "expect_picker wants YYYY-MM-DD or HH:MM, got {want:?} in {line:?}"
                    ));
                }
                Step::ExpectPicker(parse_target(target)?, want)
            }
            "set_text" => {
                let (target, text) = rest
                    .split_once(char::is_whitespace)
                    .ok_or_else(|| format!("set_text wants a target and a string: {line:?}"))?;
                let target = parse_target(target)?;
                if target.kind == TargetKind::SecureField {
                    return Err(SECURE_SET_TEXT.to_owned());
                }
                Step::SetText(target, parse_string(text)?)
            }
            "type" => {
                let text = parse_string(rest)?;
                check_typing(&text).map_err(|e| format!("{e}: {line:?}"))?;
                Step::Type(text)
            }
            "type_secret" => {
                let text = parse_string(rest)
                    .map_err(|_| "type_secret wants one quoted string".to_owned())?;
                check_typing(&text).map_err(|_| TYPE_SECRET_ASCII.to_owned())?;
                Step::TypeSecret(Secret(text))
            }
            "expect_masked" => {
                let (target, n) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_masked wants a secure field and a count: {line:?}")
                })?;
                let target = parse_target(target)?;
                if target.kind != TargetKind::SecureField {
                    return Err(format!("expect_masked reads a secure field, not {target:?}"));
                }
                let n = n
                    .trim()
                    .parse::<usize>()
                    .map_err(|_| format!("expect_masked wants a count, got {n:?}"))?;
                Step::ExpectMasked(target, n)
            }
            "expect_unmasked" => {
                let (target, n) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_unmasked wants a secure field and a count: {line:?}")
                })?;
                let target = parse_target(target)?;
                if target.kind != TargetKind::SecureField {
                    return Err(format!("expect_unmasked reads a secure field, not {target:?}"));
                }
                let n = n
                    .trim()
                    .parse::<usize>()
                    .map_err(|_| format!("expect_unmasked wants a count, got {n:?}"))?;
                Step::ExpectUnmasked(target, n)
            }
            "expect_content_type" => {
                let (target, word) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_content_type wants a field and a content type: {line:?}")
                })?;
                let target = parse_target(target)?;
                if !matches!(target.kind, TargetKind::Entry | TargetKind::SecureField) {
                    return Err(format!(
                        "expect_content_type reads an entry or a secure field, not {target:?}"
                    ));
                }
                let word = word.trim();
                if word == "new_password" {
                    return Err(CONTENT_READS_NEW_PASSWORD.to_owned());
                }
                let word = CONTENT_READS
                    .iter()
                    .find(|w| **w == word)
                    .ok_or_else(|| format!("{CONTENT_READS_WANTS}, got {word:?}"))?;
                Step::ExpectContentType(target, word)
            }
            "expect" => {
                let (target, text) = rest
                    .split_once(char::is_whitespace)
                    .ok_or_else(|| format!("expect wants a target and a string: {line:?}"))?;
                let target = parse_target(target)?;
                if target.kind == TargetKind::SecureField {
                    return Err(SECURE_EXPECT.to_owned());
                }
                Step::Expect(target, parse_string(text)?)
            }
            "expect_focused" => match rest.trim().split_once(char::is_whitespace) {
                Some((target, "eye")) => {
                    let target = parse_target(target)?;
                    if target.kind != TargetKind::SecureField {
                        return Err(format!("only a secure field has an eye, not {target:?}: {line:?}"));
                    }
                    Step::ExpectEyeFocused(target)
                }
                Some(_) => return Err(format!("expect_focused wants a target and optionally eye: {line:?}")),
                None => Step::ExpectFocused(parse_target(rest)?),
            },
            "expect_order" => {
                let (target, text) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_order wants a target and a string: {line:?}")
                })?;
                Step::ExpectOrder(parse_target(target)?, parse_string(text)?)
            }
            "expect_columns" => {
                let (target, text) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_columns wants a target and a string: {line:?}")
                })?;
                Step::ExpectColumns(parse_target(target)?, parse_string(text)?)
            }
            "expect_rows" => {
                let (target, text) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_rows wants a target and a string: {line:?}")
                })?;
                Step::ExpectRows(parse_target(target)?, parse_string(text)?)
            }
            "expect_column_edges" => {
                let (target, count) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_column_edges wants a target and a count: {line:?}")
                })?;
                Step::ExpectColumnEdges(
                    parse_target(target)?,
                    count.trim().parse().map_err(|_| {
                        format!("expect_column_edges wants a cluster count: {line:?}")
                    })?,
                )
            }
            "expect_header_shown" => Step::ExpectHeaderShown(parse_target(rest.trim())?),
            "header_click" => {
                let (target, index) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("header_click wants a target and a column index: {line:?}")
                })?;
                Step::HeaderClick(
                    parse_target(target)?,
                    index.trim().parse().map_err(|_| {
                        format!("header_click wants a 0-based column index: {line:?}")
                    })?,
                )
            }
            "expect_shares" => {
                let (target, text) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_shares wants a target and a string: {line:?}")
                })?;
                Step::ExpectShares(parse_target(target)?, parse_string(text)?)
            }
            "expect_fills" => Step::ExpectFills(parse_target(rest)?),
            "expect_breadth" => Step::ExpectBreadth(parse_target(rest)?),
            "expect_height_fits" => Step::ExpectHeightFits(parse_target(rest)?),
            "expect_fill" => {
                let (target, tint) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_fill wants a target and a tint, got {rest:?}")
                })?;
                let tint = tint.trim();
                if !FILL_READINGS.contains(&tint) {
                    return Err(format!("expect_fill's reading is one of {}, got {tint:?}", FILL_READINGS.join(", ")));
                }
                Step::ExpectFill(parse_target(target.trim())?, tint.to_owned())
            }
            "hover" => Step::Hover(parse_target(rest)?),
            "rest_pointer" => Step::RestPointer(parse_target(rest)?),
            "pointer_down" => Step::PointerDown(parse_target(rest)?),
            "expect_back_help" => {
                let (window, rest) = parse_window_target(rest);
                Step::ExpectBackHelp(window, parse_string(rest)?)
            }
            "pointer_up" => {
                if !rest.trim().is_empty() {
                    return Err(format!("pointer_up takes no argument: {line:?}"));
                }
                Step::PointerUp
            }
            "expect_ground" | "expect_shape" | "expect_tint" => {
                let (target, word) = rest
                    .split_once(char::is_whitespace)
                    .ok_or_else(|| format!("{op} wants a target and a word: {line:?}"))?;
                let word = word.trim();
                let (allowed, step): (&[&str], fn(Target, String) -> Step) = match op {
                    "expect_ground" => (&["none", "gradient", "image"], Step::ExpectGround),
                    "expect_shape" => (&["rect", "rounded", "circle"], Step::ExpectShape),
                    _ => (&["none", "accent", "success", "warning", "critical"], Step::ExpectTint),
                };
                if !allowed.contains(&word) {
                    return Err(format!("{op}'s word is one of {}, got {word:?}", allowed.join(", ")));
                }
                step(parse_target(target.trim())?, word.to_owned())
            }
            "expect_selected" | "expect_checked" => {
                let (target, state) = rest
                    .split_once(char::is_whitespace)
                    .ok_or_else(|| format!("{op} wants a target and on|off: {line:?}"))?;
                let target = parse_target(target.trim())?;
                let on = match state.trim() {
                    "on" => true,
                    "off" => false,
                    other => return Err(format!("{op} takes on or off, got {other:?}")),
                };
                if op == "expect_selected" {
                    Step::ExpectSelected(target, on)
                } else if target.kind == TargetKind::Checkbox {
                    Step::ExpectChecked(target, on)
                } else {
                    return Err(format!("expect_checked reads a checkbox, not {target:?}: {line:?}"));
                }
            }
            "expect_dock" => {
                let word = rest.trim();
                if !["shown", "hidden"].contains(&word) {
                    return Err(format!("expect_dock takes shown or hidden, got {word:?}"));
                }
                Step::ExpectDock(word.to_owned())
            }
            "expect_dock_player" => {
                let word = rest.trim();
                if !["bound", "none"].contains(&word) {
                    return Err(format!("expect_dock_player takes bound or none, got {word:?}"));
                }
                Step::ExpectDockPlayer(word.to_owned())
            }
            "expect_dock_line" => {
                let word = rest.trim();
                if word != "none" && !word.parse::<f64>().is_ok_and(|f| (0.0..=1.0).contains(&f)) {
                    return Err(format!("expect_dock_line takes none or a fraction 0..1, got {word:?}"));
                }
                Step::ExpectDockLine(word.to_owned())
            }
            "expect_dock_height" => {
                let word = rest.trim();
                match word.parse::<f64>() {
                    Ok(n) if n > 0.0 => Step::ExpectDockHeight(n),
                    _ => return Err(format!("expect_dock_height takes a height in points, got {word:?}")),
                }
            }
            "expect_not_taller" => {
                let (first, second) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_not_taller wants two targets, got {rest:?}")
                })?;
                Step::ExpectNotTaller(
                    parse_target(first.trim())?,
                    parse_target(second.trim())?,
                )
            }
            "expect_no_target" => {
                let t = parse_target(rest)?;
                let Some(id) = t.id else {
                    return Err(format!("expect_no_target wants an @id target, got {rest:?}"));
                };
                Step::ExpectNoTarget(t.kind, id, t.keys)
            }
            "expect_hugs" => Step::ExpectHugs(parse_target(rest)?),
            "expect_row_inset" => {
                let t = parse_target(rest)?;
                if t.kind != TargetKind::Row {
                    return Err(format!("expect_row_inset wants a row target: {line:?}"));
                }
                Step::ExpectRowInset(t)
            }
            "expect_row_centered" => {
                let t = parse_target(rest)?;
                if t.kind != TargetKind::Row {
                    return Err(format!("expect_row_centered wants a row target: {line:?}"));
                }
                Step::ExpectRowCentered(t)
            }
            "expect_text_aligned" => {
                let words: Vec<&str> = rest.split_whitespace().collect();
                let [a, b] = words[..] else {
                    return Err(format!("expect_text_aligned wants two targets: {line:?}"));
                };
                let (a, b) = (parse_target(a)?, parse_target(b)?);
                for t in [&a, &b] {
                    if !matches!(t.kind, TargetKind::Label | TargetKind::Button) {
                        return Err(format!("expect_text_aligned wants label or button targets: {line:?}"));
                    }
                }
                Step::ExpectTextAligned(a, b)
            }
            "expect_same_width" => {
                let words: Vec<&str> = rest.split_whitespace().collect();
                let [a, b] = words[..] else {
                    return Err(format!("expect_same_width wants two targets: {line:?}"));
                };
                let (a, b) = (parse_target(a)?, parse_target(b)?);
                for t in [&a, &b] {
                    if !matches!(
                        t.kind,
                        TargetKind::Column | TargetKind::Row | TargetKind::Label | TargetKind::Entry | TargetKind::NumberField
                    ) {
                        return Err(format!(
                            "expect_same_width wants column, row, label, entry or number_field targets: {line:?}"
                        ));
                    }
                }
                Step::ExpectSameWidth(a, b)
            }
            "expect_same_height" => {
                let words: Vec<&str> = rest.split_whitespace().collect();
                let [a, b] = words[..] else {
                    return Err(format!("expect_same_height wants two targets: {line:?}"));
                };
                let (a, b) = (parse_target(a)?, parse_target(b)?);
                for t in [&a, &b] {
                    if !matches!(t.kind, TargetKind::Column | TargetKind::Row | TargetKind::Label) {
                        return Err(format!("expect_same_height wants column, row or label targets: {line:?}"));
                    }
                }
                Step::ExpectSameHeight(a, b)
            }
            "expect_lines" => {
                let (target, count) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_lines wants a target and a count: {line:?}")
                })?;
                let target = parse_target(target)?;
                if target.kind != TargetKind::Row {
                    return Err(format!("expect_lines wants a row target: {line:?}"));
                }
                let count: usize = count
                    .trim()
                    .parse()
                    .map_err(|_| format!("expect_lines wants a count: {line:?}"))?;
                Step::ExpectLines(target, count)
            }
            "expect_axis" => {
                let (target, text) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_axis wants a target and an axis string: {line:?}")
                })?;
                Step::ExpectAxis(parse_target(target)?, parse_string(text)?)
            }
            "expect_folded" => {
                let (child, table) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_folded wants a child target and a table target (or `none`): {line:?}")
                })?;
                let table = table.trim();
                let table = if table == "none" { None } else { Some(parse_target(table)?) };
                Step::ExpectFolded(parse_target(child)?, table)
            }
            "expect_aligned" => {
                let (target, text) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_aligned wants a target and a mode string: {line:?}")
                })?;
                Step::ExpectAligned(parse_target(target)?, parse_string(text)?)
            }
            "expect_inset" => {
                // `expect_inset [<container>] <units> [<sides>]`: the inset
                // pair's two values, top and bottom then leading and trailing
                // (docs/styling-plan.md D3); one value is all four sides.
                let words: Vec<&str> = rest.split_whitespace().collect();
                let (target, numbers) = match words.first() {
                    Some(w) if w.parse::<u32>().is_err() => (Some(parse_target(w)?), &words[1..]),
                    _ => (None, &words[..]),
                };
                let numbers: Vec<u32> = numbers
                    .iter()
                    .map(|n| n.parse())
                    .collect::<Result<_, _>>()
                    .map_err(|_| format!("expect_inset wants whole layout units: {line:?}"))?;
                match numbers[..] {
                    [units] => Step::ExpectInset { target, units, sides: None },
                    [units, sides] => Step::ExpectInset { target, units, sides: Some(sides) },
                    _ => {
                        return Err(format!(
                            "expect_inset wants one or two whole layout units, optionally after a container target: {line:?}"
                        ))
                    }
                }
            }
            "expect_typeface" => Step::ExpectTypeface(parse_string(rest)?),
            "expect_app_icon" => Step::ExpectAppIcon(parse_string(rest)?),
            // THE THREE CANVAS VERBS (docs/canvas-plan.md §7): the hash
            // is the primary observable, and expect_ink is the only one
            // that fails when the blit dropped.
            "expect_drawing_hash" => {
                let (target, text) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_drawing_hash wants a target and a string: {line:?}")
                })?;
                Step::ExpectDrawingHash(parse_target(target)?, parse_string(text)?)
            }
            "expect_drawing" => {
                let (target, text) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_drawing wants a target and a string: {line:?}")
                })?;
                Step::ExpectDrawing(parse_target(target)?, parse_string(text)?)
            }
            "expect_ink" => {
                let (target, text) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_ink wants a target and a string: {line:?}")
                })?;
                let target = parse_target(target)?;
                let spec = parse_string(text)?;
                // `"<x,y> ... = light <RRGGBB>/... dark <RRGGBB>/..."` —
                // the points and BOTH MODES' colours in ONE argument, so
                // no frozen ink expectation depends on the host's
                // appearance setting (`ink_for_mode`).
                let (points, want) = spec.split_once(" = ").ok_or_else(|| {
                    format!(
                        "expect_ink wants \"<x,y> ... = light <RRGGBB>/... dark <RRGGBB>/...\", \
                         got {spec:?}"
                    )
                })?;
                // A colour picker's swatch is each platform's size, so its
                // one probe point is named (docs/color-picker-plan.md §5).
                let points = points.trim();
                if (target.kind == TargetKind::ColorPicker) != (points == "center") {
                    return Err(format!(
                        "expect_ink samples a colour picker at `center` and a canvas at \
                         <x,y> points, got {points:?} on {:?}: {line:?}",
                        target.kind
                    ));
                }
                Step::ExpectInk(target, points.to_owned(), want.trim().to_owned())
            }
            "expect_raster" => {
                let (target, text) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_raster wants a target and a string: {line:?}")
                })?;
                let want = parse_string(text)?;
                // A CLOSED SET, refused at parse: a typo would otherwise
                // be a string the stage can never answer, and the leg
                // would read as a real disagreement about the raster.
                if want != "track" && want != "viewbox" {
                    return Err(format!(
                        "expect_raster wants \"track\" or \"viewbox\" — which size the \
                         canvas's raster is (docs/canvas-plan.md §3.2.1) — got {want:?}"
                    ));
                }
                Step::ExpectRaster(parse_target(target)?, want)
            }
            "frame" => {
                // Bare `frame` is one frame; `frame <n>` is n. Zero is
                // refused: a step that drives nothing is a scene saying
                // something it does not mean.
                let n: u32 = if rest.is_empty() {
                    1
                } else {
                    rest.trim()
                        .parse()
                        .map_err(|_| format!("frame wants a whole number of frames: {line:?}"))?
                };
                if n == 0 {
                    return Err(format!("frame 0 advances nothing: {line:?}"));
                }
                Step::Frame(n)
            }
            "expect_root_fills" => {
                if !rest.is_empty() {
                    return Err(format!(
                        "expect_root_fills takes no arguments — the mounted root is the target: {line:?}"
                    ));
                }
                Step::ExpectRootFills
            }
            "expect_title" => {
                let (window, rest) = parse_window_target(rest);
                Step::ExpectTitle(window, parse_string(rest)?)
            }
            "expect_sections" => Step::ExpectSections(
                rest.trim()
                    .parse::<usize>()
                    .map_err(|_| format!("expect_sections wants a count: {line:?}"))?,
            ),
            "expect_section" => Step::ExpectSection(parse_string(rest)?),
            "expect_section_symbol" => {
                let (title, want) = parse_quoted_prefix(rest).map_err(|e| {
                    format!("expect_section_symbol wants a quoted section title and a quoted symbol name: {e}")
                })?;
                Step::ExpectSectionSymbol(title, parse_string(want)?)
            }
            "expect_section_badge" => {
                let (title, want) = parse_quoted_prefix(rest).map_err(|e| {
                    format!("expect_section_badge wants a quoted section title and a count: {e}")
                })?;
                let want = want.trim();
                if want.is_empty() || !want.chars().all(|c| c.is_ascii_digit()) {
                    return Err(format!("expect_section_badge wants a whole count, not {want:?}"));
                }
                Step::ExpectSectionBadge(title, want.to_owned())
            }
            "expect_sections_presentation" => {
                let (window, rest) = parse_window_target(rest);
                Step::ExpectSectionsPresentation(window, parse_string(rest)?)
            }
            "expect_appearance" => {
                let want = parse_string(rest)?;
                if want != "light" && want != "dark" && want != "system" {
                    return Err(format!(
                        "expect_appearance takes light, dark or system, got {want:?}"
                    ));
                }
                Step::ExpectAppearance(want)
            }
            "select_section" => Step::SelectSection(
                rest.trim()
                    .parse::<usize>()
                    .map_err(|_| format!("select_section wants an index: {line:?}"))?,
            ),
            "expect_window_size" => {
                let (window, rest) = parse_window_target(rest);
                let (w, h) = rest.split_once('x').ok_or_else(|| {
                    format!("expect_window_size wants WxH: {line:?}")
                })?;
                let w = w.trim().parse::<f64>().map_err(|_| {
                    format!("expect_window_size wants numeric WxH: {line:?}")
                })?;
                let h = h.trim().parse::<f64>().map_err(|_| {
                    format!("expect_window_size wants numeric WxH: {line:?}")
                })?;
                Step::ExpectWindowSize(window, w, h)
            }
            "expect_dirty" => {
                let (window, rest) = parse_window_target(rest);
                // `parse::<bool>` rather than a match on the two
                // spellings: check-verbs reads THIS function's `"…" =>`
                // arms as the verb grammar, so a literal argument here
                // would enter the vocabulary and be demanded of both
                // interpreters as if it were a verb.
                let on = rest.trim().parse::<bool>().map_err(|_| {
                    format!("expect_dirty wants true or false: {line:?}")
                })?;
                Step::ExpectDirty(window, on)
            }
            "expect_fullscreen" => {
                let (window, rest) = parse_window_target(rest);
                Step::ExpectFullscreen(window, parse_on_off(op, rest)?)
            }
            "user_fullscreen" => {
                let (window, rest) = parse_window_target(rest);
                Step::UserFullscreen(window, parse_on_off(op, rest)?)
            }
            "expect_titlebar" => {
                let (window, rest) = parse_window_target(rest);
                Step::ExpectTitlebar(window, Titlebar::parse(rest)?)
            }
            "move_pointer" => {
                let (window, rest) = parse_window_target(rest);
                Step::MovePointer(window, PointerSpot::parse(rest)?)
            }
            "close_window" => {
                let (window, rest) = parse_window_target(rest);
                if !rest.is_empty() {
                    return Err(format!(
                        "close_window takes one window#N target: {line:?}"
                    ));
                }
                let window = window.ok_or_else(|| {
                    format!("close_window wants an explicit window#N: {line:?}")
                })?;
                Step::CloseWindow(window)
            }
            "expect_windows" => {
                let n = rest.trim().parse::<usize>().map_err(|_| {
                    format!("expect_windows wants a count: {line:?}")
                })?;
                Step::ExpectWindows(n)
            }
            "expect_alert" => {
                let (window, rest) = parse_window_target(rest);
                Step::ExpectAlert(window, parse_string(rest)?)
            }
            "alert_choose" => {
                let choice = match rest.trim() {
                    "0" => 0,
                    "1" => 1,
                    "cancel" => u32::MAX,
                    other => {
                        return Err(format!(
                            "alert_choose wants 0, 1, or cancel, got {other:?}: {line:?}"
                        ))
                    }
                };
                Step::AlertChoose(choice)
            }
            "expect_notification" => {
                let (id, rest) = rest
                    .trim()
                    .split_once(' ')
                    .ok_or_else(|| format!("expect_notification wants an id and a title: {line:?}"))?;
                let id = id.parse::<u64>().map_err(|_| {
                    format!("expect_notification wants a numeric id, got {id:?}: {line:?}")
                })?;
                Step::ExpectNotification(id, parse_string(rest)?)
            }
            "expect_no_notification" => {
                let id = rest.trim().parse::<u64>().map_err(|_| {
                    format!("expect_no_notification wants a numeric id: {line:?}")
                })?;
                Step::ExpectNoNotification(id)
            }
            "expect_badge" => Step::ExpectBadge(parse_string(rest)?),
            "expect_caption_menu" => {
                if !rest.trim().is_empty() {
                    return Err(format!("expect_caption_menu takes no argument: {line:?}"));
                }
                Step::ExpectCaptionMenu
            }
            "pick_emoji" => Step::PickEmoji(parse_string(rest)?),
            "notification_activate" => {
                let id = rest.trim().parse::<u64>().map_err(|_| {
                    format!("notification_activate wants a numeric id: {line:?}")
                })?;
                Step::NotificationActivate(id)
            }
            "notification_reply" => {
                let (id, text) = rest.trim().split_once(char::is_whitespace).ok_or_else(|| {
                    format!("notification_reply wants a numeric id and quoted text: {line:?}")
                })?;
                let id = id.parse::<u64>().map_err(|_| {
                    format!("notification_reply wants a numeric id: {line:?}")
                })?;
                Step::NotificationReply(id, parse_string(text)?)
            }
            "open_link" => Step::OpenLink(parse_string(rest)?),
            "relaunch" => {
                // ONE OPTIONAL ARGUMENT, THE DOOR (docs/tasks-s4-plan.md
                // P5): bare is the notification door, `launch` the plain
                // one. Every runner names its own doors in RELAUNCH_DOOR
                // and tools/check-steps.py holds the two sides equal.
                // NOT A `match` ON THE DOOR: tools/check-verbs.py reads
                // this function's `"<word>" =>` arms as the grammar, and a
                // door spelled that way would be demanded of both
                // interpreters as a VERB.
                let rest = rest.trim();
                let (door, arg) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
                let arg = arg.trim();
                if door.is_empty() {
                    Step::Relaunch(None, None)
                } else if (door == PLAIN_DOOR || door == RESUME_DOOR || door == FRESH_DOOR) && arg.is_empty() {
                    Step::Relaunch(Some(door.to_owned()), None)
                } else if door == LINK_DOOR {
                    // THE ONE DOOR WITH AN ARGUMENT: the URL the runner
                    // asks the platform to start this app with
                    // (docs/app-links-plan.md L5).
                    Step::Relaunch(Some(door.to_owned()), Some(parse_string(arg)?))
                } else {
                    return Err(format!(
                        "relaunch takes no argument (the notification door), \
                         `{PLAIN_DOOR}` (the plain one — the runner starts the same \
                         artifact the way a user would), `{RESUME_DOOR}` (the platform's \
                         continuation), `{FRESH_DOOR}` (the user's dismissal) or `{LINK_DOOR} \"<url>\"` \
                         (the platform starts it with that link), not {rest:?}: {line:?}"
                    ));
                }
            }
            "expect_pref" => {
                let (key, rest) = rest.trim().split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_pref wants a key and a quoted value: {line:?}")
                })?;
                Step::ExpectPref(key.to_owned(), parse_string(rest)?)
            }
            "expect_no_pref" => {
                let key = rest.trim();
                if key.is_empty() {
                    return Err(format!("expect_no_pref wants a key: {line:?}"));
                }
                Step::ExpectNoPref(key.to_owned())
            }
            "expect_restored" => {
                let want = rest.trim();
                if !["fresh", "resumed", "recovered"].contains(&want) {
                    return Err(format!("expect_restored wants fresh, resumed or recovered: {line:?}"));
                }
                Step::ExpectRestored(want.to_owned())
            }
            "expect_file_dialog" => {
                // `expect_file_dialog <dir> <name>...`: bare names, so
                // the script stays identical on lanes whose temp dirs
                // differ. BARE means "a picker is live" — the wait a
                // scene needs before it can navigate, since an action
                // fired before the panel exists silently does nothing.
                let mut words = rest.split_whitespace().map(str::to_owned);
                Step::ExpectFileDialog(words.next(), words.collect())
            }
            "expect_video_ink" => {
                let (target, text) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_video_ink wants a video and an RRGGBB string: {line:?}")
                })?;
                let target = parse_target(target)?;
                if !matches!(target.kind, TargetKind::Video | TargetKind::Surface) {
                    return Err(format!("expect_video_ink reads a video view or a surface, not {target:?}"));
                }
                let want = parse_string(text)?;
                if want != VIDEO_INK_NONE
                    && (want.len() != 6 || !want.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_lowercase()))
                {
                    return Err(format!(
                        "expect_video_ink wants six uppercase hex digits or {VIDEO_INK_NONE:?}, got {want:?}"
                    ));
                }
                Step::ExpectVideoInk(target, want)
            }
            "expect_video_box" => {
                let (target, text) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_video_box wants a video and a \"W:H\" string: {line:?}")
                })?;
                let target = parse_target(target)?;
                if !matches!(target.kind, TargetKind::Video | TargetKind::Surface) {
                    return Err(format!("expect_video_box reads a video view or a surface, not {target:?}"));
                }
                let want = parse_string(text)?;
                let part = |s: &str| s.parse::<u32>().ok().filter(|n| (1..=65535).contains(n) && !s.starts_with('0'));
                let pair = |sep: char| want.split_once(sep).map(|(w, h)| (part(w), part(h)));
                match (pair(':'), pair('x')) {
                    (Some((Some(w), Some(h))), _) => Step::ExpectVideoBox(target, VideoBox::Ratio(w, h)),
                    (_, Some((Some(w), Some(h)))) => Step::ExpectVideoBox(target, VideoBox::Size(w, h)),
                    _ => return Err(format!("expect_video_box wants \"W:H\" or \"WxH\", two whole numbers from 1 to 65535, got {want:?}")),
                }
            }
            "expect_video_corner" => {
                let (target, text) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_video_corner wants a video and an RRGGBB string: {line:?}")
                })?;
                let target = parse_target(target)?;
                if target.kind != TargetKind::Video {
                    return Err(format!("expect_video_corner reads a video view, not {target:?}"));
                }
                let want = parse_string(text)?;
                if want != VIDEO_CORNER_BARS
                    && (want.len() != 6 || !want.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_lowercase()))
                {
                    return Err(format!(
                        "expect_video_corner wants six uppercase hex digits or {VIDEO_CORNER_BARS:?}, got {want:?}"
                    ));
                }
                Step::ExpectVideoCorner(target, want)
            }
            "expect_caption" => {
                let (target, text) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_caption wants a video and the caption's text: {line:?}")
                })?;
                let target = parse_target(target)?;
                if target.kind != TargetKind::Video {
                    return Err(format!("expect_caption reads a video view, not {target:?}"));
                }
                Step::ExpectCaption(target, parse_string(text)?)
            }
            "ax_action" => {
                let (target, text) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("ax_action wants a target and an action's name: {line:?}")
                })?;
                Step::AxAction(parse_target(target)?, parse_string(text)?)
            }
            "session_send" => {
                let action = rest.trim();
                if !SESSION_SENDS.contains(&action) {
                    return Err(format!("session_send sends one of {SESSION_SENDS:?}, not {action:?}"));
                }
                Step::SessionSend(action.to_owned())
            }
            "expect_now_playing" => {
                let (title, state) = rest.trim().rsplit_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_now_playing wants a \"title\" and playing|paused|stopped: {line:?}")
                })?;
                if !["playing", "paused", "stopped"].contains(&state) {
                    return Err(format!("expect_now_playing's state is playing, paused or stopped, not {state:?}"));
                }
                Step::ExpectNowPlaying(parse_string(title)?, state.to_owned())
            }
            "expect_now_playing_art" => {
                let want = rest.trim();
                let hex = want.len() == 6 && want.chars().all(|c| c.is_ascii_hexdigit());
                if want != "none" && !hex {
                    return Err(format!("expect_now_playing_art wants an RRGGBB colour or none: {line:?}"));
                }
                Step::ExpectNowPlayingArt(want.to_owned())
            }
            "expect_now_playing_app" => Step::ExpectNowPlayingApp(parse_string(rest.trim())?),
            "expect_display_awake" => {
                let word = rest.trim();
                if word != "yes" && word != "no" {
                    return Err(format!("expect_display_awake is yes or no, not {word:?}"));
                }
                Step::ExpectDisplayAwake(word == "yes")
            }
            "expect_player_open" => {
                let (n, word) = rest.trim().split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_player_open wants a player's number and yes|no: {line:?}")
                })?;
                let n: usize = n
                    .parse()
                    .map_err(|_| format!("expect_player_open's player is a number counting from 0, not {n:?}"))?;
                let word = word.trim();
                if word != "yes" && word != "no" {
                    return Err(format!("expect_player_open is yes or no, not {word:?}"));
                }
                Step::ExpectPlayerOpen(n, word == "yes")
            }
            "expect_image_phase" => {
                let (target, word) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_image_phase wants an image and loading, failed or shown: {line:?}")
                })?;
                let word = word.trim();
                if !["loading", "failed", "shown"].contains(&word) {
                    return Err(format!("expect_image_phase is loading, failed or shown, not {word:?}"));
                }
                Step::ExpectImagePhase(parse_target(target)?, word.to_owned())
            }
            "expect_image_size" => {
                let (target, text) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_image_size wants an image and a WxH string: {line:?}")
                })?;
                Step::ExpectImageSize(parse_target(target)?, parse_string(text)?)
            }
            "expect_capture" => {
                let (index, text) = rest.trim().split_once(' ').ok_or_else(|| {
                    format!("expect_capture wants a capture's index and a quoted reading: {line:?}")
                })?;
                let index: u32 = index
                    .parse()
                    .map_err(|_| format!("expect_capture's capture is an index from 0, got {index:?}: {line:?}"))?;
                Step::ExpectCapture(index, parse_string(text)?)
            }
            "expect_voice" => {
                let (index, text) = rest.trim().split_once(' ').ok_or_else(|| {
                    format!("expect_voice wants a voice output's index and a quoted reading: {line:?}")
                })?;
                let index: u32 = index
                    .parse()
                    .map_err(|_| format!("expect_voice's voice output is an index from 0, got {index:?}: {line:?}"))?;
                Step::ExpectVoice(index, parse_string(text)?)
            }
            "answer_permission" => {
                let mut words = rest.split_whitespace();
                let kind = match words.next() {
                    Some("camera") => crate::protocol::CaptureKind::Camera,
                    Some("microphone") => crate::protocol::CaptureKind::Microphone,
                    _ => return Err(format!("answer_permission wants camera or microphone: {line:?}")),
                };
                let answer = match (words.next(), words.next()) {
                    (Some("granted"), None) => crate::protocol::Permission::Granted,
                    (Some("denied"), None) => crate::protocol::Permission::Denied,
                    _ => return Err(format!("answer_permission answers granted or denied: {line:?}")),
                };
                Step::AnswerPermission(kind, answer)
            }
            "copy_asset" => {
                let mut words = rest.split_whitespace().map(str::to_owned);
                let (Some(name), Some(path), None) = (words.next(), words.next(), words.next())
                else {
                    return Err(format!("copy_asset wants an asset name and a path: {line:?}"));
                };
                Step::CopyAsset(name, path)
            }
            "file_dialog_goto" => {
                let path = rest.trim();
                if path.is_empty() {
                    return Err(format!("file_dialog_goto wants a directory: {line:?}"));
                }
                Step::FileDialogGoto(path.to_owned())
            }
            "expect_save_dialog" => {
                // `expect_save_dialog <dir> <name>`. BOTH REQUIRED,
                // unlike the picker's bare form — a save dialog with no
                // browser publishes nothing else worth asserting.
                let mut words = rest.split_whitespace().map(str::to_owned);
                let (Some(dir), Some(name)) = (words.next(), words.next()) else {
                    return Err(format!(
                        "expect_save_dialog wants a directory and a name: {line:?}"
                    ));
                };
                if words.next().is_some() {
                    // A name with a space in it would silently assert
                    // against its first word.
                    return Err(format!(
                        "expect_save_dialog takes exactly a directory and a name: {line:?}"
                    ));
                }
                Step::ExpectSaveDialog(dir, name)
            }
            "file_dialog_name" => {
                let name = rest.trim();
                if name.is_empty() {
                    return Err(format!("file_dialog_name wants a file name: {line:?}"));
                }
                if name.split_whitespace().count() != 1 {
                    return Err(format!(
                        "file_dialog_name takes one name and no spaces: {line:?}"
                    ));
                }
                Step::FileDialogName(name.to_owned())
            }
            "file_save" => {
                // `file_save` presses Save; `file_save cancel` presses
                // Cancel — the picker's shape minus the row.
                match rest.trim() {
                    "" => Step::FileSave(true),
                    "cancel" => Step::FileSave(false),
                    other => {
                        return Err(format!(
                            "file_save takes nothing or `cancel`, got {other:?}: {line:?}"
                        ))
                    }
                }
            }
            "clipboard_seed" => {
                // `clipboard_seed <kind> <argument>`: a closed kind name
                // or a custom format id, then the content — a literal for
                // text, html and custom, a path for image and files (with
                // $TMP/$PID expanded, the file_dialog_goto rule).
                let (kind, arg) = rest.trim().split_once(char::is_whitespace).ok_or_else(|| {
                    format!("clipboard_seed wants a kind and its content: {line:?}")
                })?;
                // QUOTED like an expect's string, because seeded content
                // is content: it may hold spaces, and a path may not.
                Step::ClipboardSeed(kind.to_owned(), clip_argument(kind, parse_string(arg)?))
            }
            "expect_clipboard" => {
                // `expect_clipboard <kind> <expected>`: the content for
                // text, html and custom; the basenames for files; and the
                // DECODED SIZE ("4x4") for an image, because the hosts
                // re-encode freely and a byte count would differ per
                // platform for the same picture.
                let (kind, want) = rest.trim().split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_clipboard wants a kind and the expected content: {line:?}")
                })?;
                Step::ExpectClipboard(kind.to_owned(), clip_argument(kind, parse_string(want)?))
            }
            "file_choose" => {
                let arg = rest.trim();
                if arg.is_empty() {
                    return Err(format!("file_choose wants a name or cancel: {line:?}"));
                }
                Step::FileChoose(if arg == "cancel" {
                    None
                } else {
                    Some(arg.to_owned())
                })
            }
            "expect_alerts" => {
                let n = rest.trim().parse::<usize>().map_err(|_| {
                    format!("expect_alerts wants a count: {line:?}")
                })?;
                Step::ExpectAlerts(n)
            }
            "expect_entries" => {
                let (window, rest) = parse_window_target(rest);
                let n = rest.trim().parse::<usize>().map_err(|_| {
                    format!("expect_entries wants a count: {line:?}")
                })?;
                Step::ExpectEntries(window, n)
            }
            "back" => {
                let (window, rest) = parse_window_target(rest);
                if !rest.trim().is_empty() {
                    return Err(format!(
                        "back takes at most one window#N target: {line:?}"
                    ));
                }
                Step::Back(window)
            }
            "expect_sheets" => {
                let n = rest.trim().parse::<usize>().map_err(|_| {
                    format!("expect_sheets wants a count: {line:?}")
                })?;
                Step::ExpectSheets(n)
            }
            "expect_sheet" => Step::ExpectSheet(parse_string(rest)?),
            "expect_toast" | "expect_toast_announced" => {
                let want = parse_string(rest)?;
                if !want.contains('|') {
                    return Err(format!(
                        "{op} wants \"<text>|<action>\" (\"<text>|\" for no action): {line:?}"
                    ));
                }
                if op == "expect_toast" {
                    Step::ExpectToast(want)
                } else {
                    Step::ExpectToastAnnounced(want)
                }
            }
            "expect_no_toast" | "toast_action" | "toast_close" => {
                if !rest.trim().is_empty() {
                    return Err(format!("{op} takes no argument: {line:?}"));
                }
                match op {
                    "expect_no_toast" => Step::ExpectNoToast,
                    "toast_action" => Step::ToastAction,
                    _ => Step::ToastClose,
                }
            }
            "expect_text_scale" => {
                let factor: f64 = rest.trim().parse().map_err(|_| {
                    format!("expect_text_scale wants a factor such as 2.0: {line:?}")
                })?;
                if !(0.5..=4.0).contains(&factor) {
                    return Err(format!("expect_text_scale wants a factor in 0.5..=4.0: {line:?}"));
                }
                Step::ExpectTextScale(factor)
            }
            "expect_no_clipping" => {
                if !rest.trim().is_empty() {
                    return Err(format!("expect_no_clipping takes nothing: {line:?}"));
                }
                Step::ExpectNoClipping
            }
            "expect_direction" => {
                let dir = rest.trim();
                if dir != "ltr" && dir != "rtl" {
                    return Err(format!("expect_direction wants ltr or rtl: {line:?}"));
                }
                Step::ExpectDirection(dir.to_owned())
            }
            "expect_mirrored" => {
                let target = parse_target(rest.trim())?;
                if target.kind != TargetKind::Row {
                    return Err(format!("expect_mirrored wants a row target: {line:?}"));
                }
                Step::ExpectMirrored(target)
            }
            "expect_locale" => {
                let tag = rest.trim();
                if tag.is_empty() || !tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
                    return Err(format!("expect_locale wants a BCP-47 tag such as ar-EG: {line:?}"));
                }
                Step::ExpectLocale(tag.to_owned())
            }
            "expect_hour_cycle" => {
                let cycle = rest.trim();
                if cycle != "12" && cycle != "24" {
                    return Err(format!("expect_hour_cycle wants 12 or 24: {line:?}"));
                }
                Step::ExpectHourCycle(cycle.to_owned())
            }
            "expect_script" => {
                let (target, script) = rest.trim().split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_script wants a label target and a script: {line:?}")
                })?;
                let target = parse_target(target)?;
                if target.kind != TargetKind::Label {
                    return Err(format!("expect_script wants a label target: {line:?}"));
                }
                let script = script.trim();
                if !["Arab", "Hebr", "Latn"].contains(&script) {
                    return Err(format!("expect_script knows Arab, Hebr and Latn: {line:?}"));
                }
                Step::ExpectScript(target, script.to_owned())
            }
            "expect_sheet_detent" => {
                let detent = rest.trim();
                if !matches!(detent, "medium" | "large" | "none") {
                    return Err(format!(
                        "expect_sheet_detent wants medium, large or none: {line:?}"
                    ));
                }
                Step::ExpectSheetDetent(detent.to_owned())
            }
            "dismiss_sheet" => {
                if !rest.trim().is_empty() {
                    return Err(format!("dismiss_sheet takes no argument: {line:?}"));
                }
                Step::DismissSheet
            }
            "expect_documents" => {
                let titles = parse_string(rest)?;
                Step::ExpectDocuments(if titles.is_empty() {
                    Vec::new()
                } else {
                    titles.split('|').map(str::to_owned).collect()
                })
            }
            "expect_document" => Step::ExpectDocument(parse_string(rest)?),
            "expect_document_dirty" => {
                let (title, want) = parse_quoted_prefix(rest).map_err(|e| {
                    format!("expect_document_dirty wants a quoted title and true or false: {e}")
                })?;
                let dirty = want.trim().parse::<bool>().map_err(|_| {
                    format!("expect_document_dirty wants true or false: {line:?}")
                })?;
                Step::ExpectDocumentDirty(title, dirty)
            }
            "select_document" => Step::SelectDocument(parse_string(rest)?),
            "close_document" => Step::CloseDocument(parse_string(rest)?),
            "move_to_new_window" => Step::MoveToNewWindow(parse_string(rest)?),
            "new_document" | "close_native_window" => {
                if !rest.trim().is_empty() {
                    return Err(format!("{op} takes no argument: {line:?}"));
                }
                if op == "new_document" { Step::NewDocument } else { Step::CloseNativeWindow }
            }
            "choose" => {
                let (target, index) = rest
                    .split_once(char::is_whitespace)
                    .ok_or_else(|| format!("choose wants a target and an index: {line:?}"))?;
                Step::Choose(
                    parse_target(target)?,
                    index
                        .trim()
                        .parse()
                        .map_err(|_| format!("choose wants a 0-based index: {line:?}"))?,
                )
            }
            "expect_segments" => {
                let (target, want) = rest
                    .split_once(char::is_whitespace)
                    .ok_or_else(|| format!("expect_segments wants a segmented control and a string: {line:?}"))?;
                let target = parse_target(target)?;
                if target.kind != TargetKind::Segmented {
                    return Err(format!("expect_segments reads a segmented control, not {target:?}"));
                }
                Step::ExpectSegments(target, parse_string(want)?)
            }
            "expect_segment_symbol" => {
                let mut words = rest.trim().splitn(3, char::is_whitespace);
                let (Some(target), Some(index), Some(want)) = (words.next(), words.next(), words.next())
                else {
                    return Err(format!(
                        "expect_segment_symbol wants a segmented control, a 0-based index and a quoted symbol name: {line:?}"
                    ));
                };
                let target = parse_target(target)?;
                if target.kind != TargetKind::Segmented {
                    return Err(format!("expect_segment_symbol reads a segmented control, not {target:?}"));
                }
                let index = index
                    .parse::<usize>()
                    .map_err(|_| format!("expect_segment_symbol wants a 0-based index: {line:?}"))?;
                Step::ExpectSegmentSymbol(target, index, parse_string(want)?)
            }
            "expect_symbol" => {
                let Some((target, want)) = rest.trim().split_once(char::is_whitespace) else {
                    return Err(format!("expect_symbol wants a button, checkbox or icon and a quoted symbol name: {line:?}"));
                };
                let target = parse_target(target)?;
                if !matches!(target.kind, TargetKind::Button | TargetKind::Checkbox | TargetKind::Icon) {
                    return Err(format!("expect_symbol reads a button, a checkbox or an icon, not {target:?}"));
                }
                Step::ExpectSymbol(target, parse_string(want.trim())?)
            }
            "expect_expanded" => {
                let (target, state) = rest
                    .split_once(char::is_whitespace)
                    .ok_or_else(|| format!("expect_expanded wants an expander and on|off: {line:?}"))?;
                let target = parse_target(target)?;
                if target.kind != TargetKind::Expander {
                    return Err(format!("expect_expanded reads an expander, not {target:?}"));
                }
                Step::ExpectExpanded(
                    target,
                    match state.trim() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("expect_expanded wants on|off, got {other:?}")),
                    },
                )
            }
            "expect_out_of_reach" => Step::ExpectOutOfReach(parse_target(rest)?),
            "expect_keyboard" => Step::ExpectKeyboard(match rest.trim() {
                "on" => true,
                "off" => false,
                other => return Err(format!("expect_keyboard wants on|off, got {other:?}")),
            }),
            "expect_keyboard_bar" => Step::ExpectKeyboardBar(parse_string(rest)?),
            "keyboard_bar_press" => Step::KeyboardBarPress(parse_string(rest)?),
            "expect_keyboard_bar_fade" => match rest.trim() {
                "on" => Step::ExpectKeyboardBarFade(true),
                "off" => Step::ExpectKeyboardBarFade(false),
                _ => return Err(format!("expect_keyboard_bar_fade wants on or off: {line:?}")),
            },
            "scroll_keyboard_bar" => match rest.trim() {
                "start" => Step::ScrollKeyboardBar(false),
                "end" => Step::ScrollKeyboardBar(true),
                _ => return Err(format!("scroll_keyboard_bar wants start or end: {line:?}")),
            },
            "expect_safe" => {
                let (target, word) = match rest.split_once(char::is_whitespace) {
                    Some((t, w)) => (t, w.trim()),
                    None => (rest, "safe"),
                };
                let word = SafeWord::parse(word)?;
                Step::ExpectSafe(parse_target(target)?, word)
            }
            "expect_insets" => {
                let want = parse_string(rest)?;
                let ok = want.split_once('/').is_some_and(|(top, bottom)| {
                    INSET_WORDS.contains(&top) && INSET_WORDS.contains(&bottom)
                });
                if !ok {
                    return Err(format!("expect_insets wants \"<top>/<bottom>\", each one of {INSET_WORDS:?}: {line:?}"));
                }
                Step::ExpectInsets(want)
            }
            "expect_ground_reach" => {
                let (target, word) = rest
                    .split_once(char::is_whitespace)
                    .ok_or_else(|| format!("expect_ground_reach wants a container and a word: {line:?}"))?;
                let word = word.trim();
                if !REACH_WORDS.contains(&word) {
                    return Err(format!("expect_ground_reach's word is one of {}, got {word:?}", REACH_WORDS.join(", ")));
                }
                Step::ExpectGroundReach(parse_target(target.trim())?, word.to_owned())
            }
            "expect_system_bars" => {
                let want = parse_string(rest)?;
                let ok = want.split_once('/').is_some_and(|(status, nav)| {
                    BAR_ICON_WORDS.contains(&status) && BAR_ICON_WORDS.contains(&nav)
                });
                if !ok {
                    return Err(format!(
                        "expect_system_bars wants \"<status>/<navigation>\", each one of {BAR_ICON_WORDS:?}: {line:?}"
                    ));
                }
                Step::ExpectSystemBars(want)
            }
            "expect_ground_color" => {
                let (target, text) = rest
                    .split_once(char::is_whitespace)
                    .ok_or_else(|| format!("expect_ground_color wants a container and \"light RRGGBB dark RRGGBB\": {line:?}"))?;
                let spec = parse_string(text)?;
                let words: Vec<&str> = spec.split_whitespace().collect();
                let hex = |w: &str| (w.len() == 6).then(|| u32::from_str_radix(w, 16).ok()).flatten();
                let ["light", light, "dark", dark] = words[..] else {
                    return Err(format!("expect_ground_color wants \"light RRGGBB dark RRGGBB\": {line:?}"));
                };
                let (Some(light), Some(dark)) = (hex(light), hex(dark)) else {
                    return Err(format!("expect_ground_color wants six hex digits per colour: {line:?}"));
                };
                Step::ExpectGroundColor(parse_target(target)?, light, dark)
            }
            "expect_ground_fade" => {
                let target = rest.trim();
                if target.is_empty() || target.contains(char::is_whitespace) {
                    return Err(format!("expect_ground_fade wants a container: {line:?}"));
                }
                Step::ExpectGroundFade(parse_target(target)?)
            }
            "expect_corner" => {
                let words: Vec<&str> = rest.split_whitespace().collect();
                let [target, shape] = words[..] else {
                    return Err(format!("expect_corner wants a container and capsule or card: {line:?}"));
                };
                let capsule = match shape {
                    "capsule" => true,
                    "card" => false,
                    _ => return Err(format!("expect_corner wants capsule or card, not {shape:?}: {line:?}")),
                };
                Step::ExpectCorner(parse_target(target)?, capsule)
            }
            "expect_fill_color" => {
                let (target, text) = rest
                    .split_once(char::is_whitespace)
                    .ok_or_else(|| format!("expect_fill_color wants a container and \"RRGGBB on white|black\": {line:?}"))?;
                let spec = parse_string(text)?;
                let words: Vec<&str> = spec.split_whitespace().collect();
                // `"RRGGBB"` alone reads the fill of a container holding no text
                // (a swatch), whose ink is its own.
                let (fill, on) = match words[..] {
                    [fill, "on", on] => (fill, Some(on)),
                    [fill] => (fill, None),
                    _ => return Err(format!("expect_fill_color wants \"RRGGBB on white|black\" or \"RRGGBB\": {line:?}")),
                };
                let fill = (fill.len() == 6)
                    .then(|| u32::from_str_radix(fill, 16).ok())
                    .flatten()
                    .ok_or_else(|| format!("expect_fill_color wants six hex digits for the fill: {line:?}"))?;
                let white = match on {
                    Some("white") => Some(true),
                    Some("black") => Some(false),
                    None => None,
                    Some(_) => return Err(format!("expect_fill_color's text is white or black: {line:?}")),
                };
                Step::ExpectFillColor(parse_target(target)?, fill, white)
            }
            "expect_no_overlap" => {
                if !rest.trim().is_empty() {
                    return Err(format!("expect_no_overlap takes nothing: {line:?}"));
                }
                Step::ExpectNoOverlap
            }
            "expect_width" => {
                let (target, n) = rest
                    .split_once(char::is_whitespace)
                    .ok_or_else(|| format!("expect_width wants a target and a width in points: {line:?}"))?;
                let n: f64 = n
                    .trim()
                    .parse()
                    .map_err(|_| format!("expect_width wants a width in points: {line:?}"))?;
                Step::ExpectWidth(parse_target(target)?, n)
            }
            "expect_gap" => {
                let words: Vec<&str> = rest.split_whitespace().collect();
                let [upper, lower, n] = words[..] else {
                    return Err(format!("expect_gap wants two targets and a gap in points: {line:?}"));
                };
                let n: f64 = n.parse().map_err(|_| format!("expect_gap wants a gap in points: {line:?}"))?;
                Step::ExpectGap(parse_target(upper)?, parse_target(lower)?, n)
            }
            "expect_text_lines" => {
                let words: Vec<&str> = rest.split_whitespace().collect();
                let [target, n, cut] = words[..] else {
                    return Err(format!("expect_text_lines wants a label, a line count and truncated|whole: {line:?}"));
                };
                let n: usize = n
                    .parse()
                    .map_err(|_| format!("expect_text_lines wants a whole line count: {line:?}"))?;
                let cut = match cut {
                    "truncated" => true,
                    "whole" => false,
                    _ => return Err(format!("expect_text_lines wants truncated or whole: {line:?}")),
                };
                Step::ExpectTextLines(parse_target(target)?, n, cut)
            }
            "expect_cells_even" => {
                let target = rest.trim();
                if target.is_empty() || target.contains(char::is_whitespace) {
                    return Err(format!("expect_cells_even wants one grid target: {line:?}"));
                }
                Step::ExpectCellsEven(parse_target(target)?)
            }
            "expect_grid_columns" => {
                let (target, n) = rest
                    .split_once(char::is_whitespace)
                    .ok_or_else(|| format!("expect_grid_columns wants a target and a count: {line:?}"))?;
                Step::ExpectGridColumns(
                    parse_target(target)?,
                    n.trim()
                        .parse()
                        .map_err(|_| format!("expect_grid_columns wants a count: {line:?}"))?,
                )
            }
            "expect_window" => {
                let mut words = rest.split_whitespace();
                let target = words
                    .next()
                    .ok_or_else(|| format!("expect_window wants a target: {line:?}"))?;
                let mut number = |what: &str| -> Result<usize, String> {
                    words
                        .next()
                        .and_then(|w| w.parse().ok())
                        .ok_or_else(|| format!("expect_window wants a {what}: {line:?}"))
                };
                let first = number("first visible index")?;
                let total = number("declared total")?;
                if words.next().is_some() {
                    return Err(format!(
                        "expect_window takes a target and exactly two numbers \
                         (first visible index, declared total): {line:?}"
                    ));
                }
                Step::ExpectWindow(parse_target(target)?, first, total)
            }
            "scroll_to_row" => {
                let (target, key) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("scroll_to_row wants a target and a row key: {line:?}")
                })?;
                let key = key.trim();
                // The key is a STRING, quoted only when it needs to be:
                // the keyed-target grammar this shares its addressing
                // with is string-key-only (table_tag_identity).
                let key = if key.starts_with('"') {
                    parse_string(key)?
                } else if key.is_empty() || key.split_whitespace().count() != 1 {
                    return Err(format!(
                        "scroll_to_row wants ONE row key, quoted if it has spaces: {line:?}"
                    ));
                } else {
                    key.to_owned()
                };
                Step::ScrollToRow(parse_target(target)?, key)
            }
            "drag" => {
                // drag <source> to <destination> [before|onto] [at N%]
                let mut words: Vec<&str> = rest.split_whitespace().collect();
                let across = match words.as_slice() {
                    [.., "at", pct] => {
                        let n = parse_percent(pct).ok_or_else(|| {
                            format!("drag's `at` wants a whole percent from 1% to 99%: {line:?}")
                        })?;
                        words.truncate(words.len() - 2);
                        Some(n)
                    }
                    _ => None,
                };
                let reorder = match words.last().copied() {
                    Some("before") => {
                        words.pop();
                        Some(true)
                    }
                    Some("onto") => {
                        words.pop();
                        Some(false)
                    }
                    _ => None,
                };
                if words.len() != 3 || words[1] != "to" {
                    return Err(format!(
                        "drag wants `<source> to <destination> [before|onto] [at N%]`: {line:?}"
                    ));
                }
                Step::Drag(parse_target(words[0])?, parse_target(words[2])?, reorder, across)
            }
            "expect_drop_at" => {
                // expect_drop_at <target> N%
                let words: Vec<&str> = rest.split_whitespace().collect();
                let [target, pct] = words.as_slice() else {
                    return Err(format!("expect_drop_at wants `<target> N%`: {line:?}"));
                };
                let n = parse_percent(pct).ok_or_else(|| {
                    format!("expect_drop_at wants a whole percent from 1% to 99%: {line:?}")
                })?;
                Step::ExpectDropAt(parse_target(target)?, n)
            }
            "drag_file" => {
                // drag_file "<path>" to <destination> — the path quoted like
                // clipboard_seed's content, since a path may hold spaces.
                let spec = rest.trim();
                let close = spec
                    .strip_prefix('"')
                    .and_then(|s| s.find('"'))
                    .ok_or_else(|| format!("drag_file wants a quoted path first: {line:?}"))?;
                let path = unescape(&spec[1..close + 1]);
                let words: Vec<&str> = spec[close + 2..].split_whitespace().collect();
                if words.len() != 2 || words[0] != "to" {
                    return Err(format!("drag_file wants `\"<path>\" to <destination>`: {line:?}"));
                }
                Step::DragFile(path, parse_target(words[1])?)
            }
            "expect_overflow" => Step::ExpectOverflow(parse_target(rest.trim())?),
            "scroll_end" => Step::ScrollEnd(parse_target(rest.trim())?),
            "expect_at_end" => Step::ExpectAtEnd(parse_target(rest.trim())?),
            "expect_at_start" => {
                let target = parse_target(rest.trim())?;
                if target.kind != TargetKind::Scroll {
                    return Err(format!("expect_at_start wants a scroll target: {line:?}"));
                }
                Step::ExpectAtStart(target)
            }
            "expect_scrolled_to" => {
                // The row key's grammar is scroll_to_row's: one key, quoted
                // only when it needs to be.
                let (target, key) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_scrolled_to wants a target and a row key: {line:?}")
                })?;
                let key = key.trim();
                let key = if key.starts_with('"') {
                    parse_string(key)?
                } else if key.is_empty() || key.split_whitespace().count() != 1 {
                    return Err(format!(
                        "expect_scrolled_to wants ONE row key, quoted if it has spaces: {line:?}"
                    ));
                } else {
                    key.to_owned()
                };
                Step::ExpectScrolledTo(parse_target(target.trim())?, key)
            }
            "menu_activate" => {
                let path = parse_string(rest)?;
                check_menu_path(&path).map_err(|e| format!("{e}: {line:?}"))?;
                Step::MenuActivate(path)
            }
            "context_open" => Step::ContextOpen(parse_target(rest.trim())?),
            "menu_open" => {
                let path = parse_string(rest)?;
                check_menu_path(&path).map_err(|e| format!("{e}: {line:?}"))?;
                Step::MenuOpen(path)
            }
            "expect_swipe_actions" => {
                let (target, spec) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_swipe_actions wants a row and a quoted spec: {line:?}")
                })?;
                Step::ExpectSwipeActions(parse_target(target)?, parse_string(spec)?)
            }
            "expect_context_items" => {
                let (target, spec) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_context_items wants a target and a quoted spec: {line:?}")
                })?;
                Step::ExpectContextItems(parse_target(target)?, parse_string(spec)?)
            }
            "swipe_action" => {
                let (target, label) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("swipe_action wants a row and a quoted item label: {line:?}")
                })?;
                Step::SwipeAction(parse_target(target)?, parse_string(label)?)
            }
            "expect_menu" => {
                let (path, tail) = parse_quoted_prefix(rest)
                    .map_err(|e| format!("expect_menu wants a quoted path and a state: {e}"))?;
                check_menu_path(&path).map_err(|e| format!("{e}: {line:?}"))?;
                let state = parse_menu_state(tail).map_err(|e| format!("{e}: {line:?}"))?;
                Step::ExpectMenu(path, state)
            }
            "expect_menu_symbol" => {
                let (path, want) = parse_quoted_prefix(rest).map_err(|e| {
                    format!("expect_menu_symbol wants a quoted path and a quoted symbol name: {e}")
                })?;
                Step::ExpectMenuSymbol(path, parse_string(want)?)
            }
            "expect_menu_bar" => {
                let mut titles = Vec::new();
                let mut tail = rest.trim();
                while !tail.is_empty() {
                    let (title, next) = parse_quoted_prefix(tail).map_err(|e| {
                        format!("expect_menu_bar wants quoted menu titles: {e}: {line:?}")
                    })?;
                    titles.push(title);
                    tail = next;
                }
                if titles.is_empty() {
                    return Err(format!("expect_menu_bar wants quoted menu titles: {line:?}"));
                }
                Step::ExpectMenuBar(titles)
            }
            "expect_menus" => Step::ExpectMenus(
                rest.trim()
                    .parse::<usize>()
                    .map_err(|_| format!("expect_menus wants a count: {line:?}"))?,
            ),
            // The hint is its own verb rather than a third field on
            // expect_ax: the `<role>/<label>` spelling is byte-frozen in
            // every scene.
            "expect_help" => {
                let (target, text) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_help wants a target and a help string: {line:?}")
                })?;
                Step::ExpectHelp(parse_target(target)?, parse_string(text)?)
            }
            "expect_tooltip" => {
                let (target, text) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_tooltip wants a target and a tooltip string: {line:?}")
                })?;
                Step::ExpectTooltip(parse_target(target)?, parse_string(text)?)
            }
            "expect_placeholder" => {
                let (target, text) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_placeholder wants a target and a prompt string: {line:?}")
                })?;
                let target = parse_target(target)?;
                if !matches!(
                    target.kind,
                    TargetKind::Entry
                        | TargetKind::Textarea
                        | TargetKind::Search
                        | TargetKind::SecureField
                ) {
                    return Err(format!("expect_placeholder reads a text field, not {target:?}"));
                }
                Step::ExpectPlaceholder(target, parse_string(text)?)
            }
            "expect_href" => {
                let (target, url) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_href wants a label target and a quoted url: {line:?}")
                })?;
                let target = parse_target(target)?;
                if target.kind != TargetKind::Label {
                    return Err(format!("expect_href reads a label, not {target:?}"));
                }
                Step::ExpectHref(target, parse_string(url)?)
            }
            "clear_search" => {
                let target = parse_target(rest.trim())?;
                if target.kind != TargetKind::Search {
                    return Err(format!("clear_search drives a search field, not {target:?}"));
                }
                Step::ClearSearch(target)
            }
            "expect_ax_hint" => {
                let (target, text) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_ax_hint wants a target and a hint string: {line:?}")
                })?;
                Step::ExpectAxHint(parse_target(target)?, parse_string(text)?)
            }
            "expect_ax" => {
                let (target, text) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_ax wants a target and a \"role/label\" string: {line:?}")
                })?;
                let target = parse_target(target)?;
                if target.kind == TargetKind::Range && !text.trim_start().starts_with('"') {
                    let (thumb, text) = text.trim().split_once(char::is_whitespace).ok_or_else(|| {
                        format!("expect_ax on a range's thumb wants low|high and a \"role/label\": {line:?}")
                    })?;
                    let want = parse_string(text)?;
                    check_ax(&want).map_err(|e| format!("{e}: {line:?}"))?;
                    Step::ExpectAxThumb(target, Thumb::parse(thumb, line)?, want)
                } else {
                    let want = parse_string(text)?;
                    check_ax(&want).map_err(|e| format!("{e}: {line:?}"))?;
                    Step::ExpectAx(target, want)
                }
            }
            "resize_window" => {
                let (window, rest) = parse_window_target(rest);
                let (w, h) = rest
                    .trim()
                    .split_once('x')
                    .ok_or_else(|| format!("resize_window wants WxH: {line:?}"))?;
                let w: f64 = w
                    .trim()
                    .parse()
                    .map_err(|_| format!("resize_window wants numeric WxH: {line:?}"))?;
                let h: f64 = h
                    .trim()
                    .parse()
                    .map_err(|_| format!("resize_window wants numeric WxH: {line:?}"))?;
                Step::ResizeWindow(window, w, h)
            }
            "drag_sidebar" => Step::DragSidebar(
                rest.trim().parse().map_err(|_| format!("drag_sidebar wants a width: {line:?}"))?,
            ),
            "expect_sidebar_width" => Step::ExpectSidebarWidth(
                rest.trim().parse().map_err(|_| format!("expect_sidebar_width wants a width: {line:?}"))?,
            ),
            "expect_split" => {
                if rest.trim().is_empty() {
                    Step::ExpectSplit(None)
                } else {
                    let want = parse_string(rest)?;
                    check_split_presentation(&want).map_err(|e| format!("{e}: {line:?}"))?;
                    Step::ExpectSplit(Some(want))
                }
            }
            "expect_panes" => {
                if rest.trim().is_empty() {
                    Step::ExpectPanes(None)
                } else {
                    let want = parse_string(rest)?;
                    check_panes_reading(&want).map_err(|e| format!("{e}: {line:?}"))?;
                    Step::ExpectPanes(Some(want))
                }
            }
            "expect_menu_presentation" => {
                if rest.trim().is_empty() {
                    Step::ExpectMenuPresentation(None)
                } else {
                    let want = parse_string(rest)?;
                    check_menu_presentation(&want)
                        .map_err(|e| format!("{e}: {line:?}"))?;
                    Step::ExpectMenuPresentation(Some(want))
                }
            }
            // BARE ONLY: a count here would be a per-lane literal in a
            // scene compared byte-for-byte on five of them.
            "expect_toolbar" => {
                if !rest.trim().is_empty() {
                    return Err(format!(
                        "expect_toolbar takes no argument — capacity k is the \
                         platform's number, so the step asserts the invariant \
                         (the promoted set is in the chrome, the remainder is \
                         reachable): {line:?}"
                    ));
                }
                Step::ExpectToolbar
            }
            "expect_toolbar_item" => {
                let (label, tail) = parse_quoted_prefix(rest).map_err(|e| {
                    format!("expect_toolbar_item wants a quoted label and a quoted aspect: {e}")
                })?;
                let aspect = parse_string(tail)?;
                check_toolbar_aspect(&aspect).map_err(|e| format!("{e}: {line:?}"))?;
                Step::ExpectToolbarItem(label, aspect)
            }
            "shortcut" => {
                let spelling = parse_string(rest)?;
                // Grammar-level sanity only. The POLICY floor (the
                // modifier rules, the named-key set, the reserved union)
                // is the root's one checker (scene.rs), and a spelling it
                // rejects can never reach a dispatch table.
                if spelling.is_empty() {
                    return Err(format!("shortcut wants a spelling: {line:?}"));
                }
                if spelling.chars().any(char::is_whitespace) {
                    return Err(format!(
                        "shortcut spelling {spelling:?} contains whitespace: {line:?}"
                    ));
                }
                Step::Shortcut(spelling)
            }
            "expect_highlights" => {
                let (target, text) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!(
                        "expect_highlights wants a target and a \"s:e=text|...\" string \
                         (the empty string asserts nothing is decorated): {line:?}"
                    )
                })?;
                let want = parse_string(text)?;
                check_range_list(&want).map_err(|e| format!("{e}: {line:?}"))?;
                Step::ExpectHighlights(parse_target(target)?, want)
            }
            "expect_selection" => {
                let (target, text) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_selection wants a target and a \"s:e=text\" string: {line:?}")
                })?;
                let want = parse_string(text)?;
                check_range_list(&want).map_err(|e| format!("{e}: {line:?}"))?;
                if want.contains('|') {
                    return Err(format!(
                        "expect_selection takes ONE range; a set is expect_highlights: {line:?}"
                    ));
                }
                Step::ExpectSelection(parse_target(target)?, want)
            }
            "expect_revealed" => {
                let mut parts = rest.split_whitespace();
                let (Some(target), Some(range), Some(state), None) =
                    (parts.next(), parts.next(), parts.next(), parts.next())
                else {
                    return Err(format!(
                        "expect_revealed wants a target, a start:end range and \
                         visible|offscreen: {line:?}"
                    ));
                };
                if state != "visible" && state != "offscreen" {
                    return Err(format!(
                        "expect_revealed state is {state:?}, wanted visible or offscreen: {line:?}"
                    ));
                }
                Step::ExpectRevealed(
                    parse_target(target)?,
                    parse_range(range).map_err(|e| format!("{e}: {line:?}"))?,
                    state.to_owned(),
                )
            }
            "expect_no_overscroll" => Step::ExpectNoOverscroll(parse_target(rest.trim())?),
            "expect_caret_contrast" => Step::ExpectCaretContrast(parse_target(rest.trim())?),
            "expect_gutter" => {
                let mut parts = rest.split_whitespace();
                let target = parts.next().ok_or_else(|| format!("expect_gutter wants a target: {line:?}"))?;
                let word = parts.next().unwrap_or("");
                let number = parts.next();
                let clause = match (word, number) {
                    ("on", None) => GutterClause::On,
                    ("off", None) => GutterClause::Off,
                    (word, Some(n)) if GUTTER_LINE_WORDS.contains(&word) => {
                        let n: u32 = n
                            .parse()
                            .ok()
                            .filter(|n| *n >= 1)
                            .ok_or_else(|| format!("expect_gutter's line is a whole number from 1: {line:?}"))?;
                        let clause: [fn(u32) -> GutterClause; 3] =
                            [GutterClause::Shows, GutterClause::Hides, GutterClause::Wraps];
                        let at = GUTTER_LINE_WORDS.iter().position(|w| *w == word).unwrap_or(0);
                        clause[at](n)
                    }
                    _ => {
                        return Err(format!(
                            "expect_gutter wants on, off, shows N, hides N or wraps N: {line:?}"
                        ))
                    }
                };
                if parts.next().is_some() {
                    return Err(format!("expect_gutter takes one clause: {line:?}"));
                }
                Step::ExpectGutter(parse_target(target)?, clause)
            }
            "expect_face" if rest.split_whitespace().any(|w| w == "face") => {
                let mut parts = rest.trim().splitn(2, char::is_whitespace);
                let target = parse_target(parts.next().unwrap_or_default())?;
                let tail = parts.next().unwrap_or_default().trim();
                let (range, tail) = match tail.split_once(char::is_whitespace) {
                    Some((range, after)) if range.starts_with(|c: char| c.is_ascii_digit()) => {
                        (Some(parse_range(range).map_err(|e| format!("{e}: {line:?}"))?), after.trim())
                    }
                    _ => (None, tail),
                };
                let spec = tail
                    .strip_prefix("face")
                    .map(str::trim)
                    .ok_or_else(|| format!("expect_face wants `<target> [<range>] face <face>`: {line:?}"))?;
                // A label's words, since a scene cannot know another lane's
                // faces and the guest, which listed them, can.
                if spec.starts_with("label") {
                    Step::ExpectFontFace(target, range, None, Some(parse_target(spec)?))
                } else {
                    Step::ExpectFontFace(
                        target,
                        range,
                        Some(parse_face_words(spec).map_err(|e| format!("{e}: {line:?}"))?),
                        None,
                    )
                }
            }
            "pick_font" => {
                let arg = rest.trim();
                Step::PickFont(if arg == "cancel" {
                    PickWant::Cancel
                } else if arg.starts_with("label") {
                    PickWant::Label(parse_target(arg)?)
                } else if let Some(face) = arg.strip_prefix("first ") {
                    PickWant::First(parse_face_words(face).map_err(|e| format!("{e}: {line:?}"))?.face)
                } else {
                    let (family, face) = arg
                        .strip_prefix('"')
                        .and_then(|a| a.split_once('"'))
                        .ok_or_else(|| format!("pick_font wants cancel, a label, first <face> or \"<family>\" <face>: {line:?}"))?;
                    let words = parse_face_words(face).map_err(|e| format!("{e}: {line:?}"))?;
                    PickWant::Choice(crate::protocol::FontChoice { family: family.to_owned(), face: words.face })
                })
            }
            "expect_font_dialog" => {
                let state = rest.trim();
                if !FONT_DIALOG_STATES.contains(&state) {
                    return Err(format!(
                        "expect_font_dialog is one of {}, got {state:?}",
                        FONT_DIALOG_STATES.join(", ")
                    ));
                }
                Step::ExpectFontDialog(state.to_owned())
            }
            "expect_face" => {
                let (target, word) = rest
                    .split_once(char::is_whitespace)
                    .ok_or_else(|| format!("expect_face wants a target and a face: {line:?}"))?;
                let word = word.trim();
                if !FACES.contains(&word) {
                    return Err(format!("expect_face's face is one of {}, got {word:?}", FACES.join(", ")));
                }
                Step::ExpectFace(parse_target(target.trim())?, word.to_owned())
            }
            "expect_weight" => {
                let mut parts = rest.split_whitespace();
                let (Some(target), Some(range), Some(word), None) =
                    (parts.next(), parts.next(), parts.next(), parts.next())
                else {
                    return Err(format!(
                        "expect_weight wants a target, a start:end range and bold or regular: {line:?}"
                    ));
                };
                if word != "bold" && word != "regular" {
                    return Err(format!("expect_weight's weight is bold or regular, got {word:?}: {line:?}"));
                }
                Step::ExpectWeight(
                    parse_target(target)?,
                    parse_range(range).map_err(|e| format!("{e}: {line:?}"))?,
                    word.to_owned(),
                )
            }
            "expect_measure" => {
                let (target, width) = rest
                    .split_once(char::is_whitespace)
                    .ok_or_else(|| format!("expect_measure wants a textarea and a width in points: {line:?}"))?;
                let width: f64 = width
                    .trim()
                    .parse()
                    .ok()
                    .filter(|w: &f64| w.is_finite() && *w > 0.0)
                    .ok_or_else(|| format!("expect_measure's width is a positive number of points: {line:?}"))?;
                Step::ExpectMeasure(parse_target(target.trim())?, width)
            }
            "expect_scaled" => {
                let (target, multiple) = rest
                    .split_once(char::is_whitespace)
                    .ok_or_else(|| format!("expect_scaled wants a target and a multiple: {line:?}"))?;
                let multiple: f64 = multiple
                    .trim()
                    .parse()
                    .ok()
                    .filter(|m: &f64| m.is_finite() && *m > 0.0)
                    .ok_or_else(|| format!("expect_scaled's multiple is a positive number: {line:?}"))?;
                Step::ExpectScaled(parse_target(target.trim())?, multiple)
            }
            "compose" => {
                let (target, text) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("compose wants a target and a quoted marked text: {line:?}")
                })?;
                let marked = parse_string(text)?;
                if marked.is_empty() {
                    return Err(format!("compose wants a non-empty marked text: {line:?}"));
                }
                Step::Compose(parse_target(target)?, marked)
            }
            "format" => {
                let mut parts = rest.split_whitespace();
                let (Some(target), Some(range), Some(attr)) =
                    (parts.next(), parts.next(), parts.next())
                else {
                    return Err(format!(
                        "format wants a target, a start:end byte range and an \
                         attribute name[=value], then an optional `off`: {line:?}"
                    ));
                };
                let off = match (parts.next(), parts.next()) {
                    (None, _) => false,
                    (Some("off"), None) => true,
                    _ => {
                        return Err(format!(
                            "format takes nothing but `off` after the attribute: {line:?}"
                        ));
                    }
                };
                let (name, value) = match attr.split_once('=') {
                    Some((n, v)) => (n.to_owned(), v.to_owned()),
                    None => (attr.to_owned(), "true".to_owned()),
                };
                if off && attr.contains('=') {
                    return Err(format!("format ... off names the attribute alone: {line:?}"));
                }
                if name.is_empty() || value.is_empty() {
                    return Err(format!("format wants a non-empty name and value: {line:?}"));
                }
                Step::Format(
                    parse_target(target)?,
                    parse_range(range).map_err(|e| format!("{e}: {line:?}"))?,
                    name,
                    value,
                    off,
                )
            }
            "expect_runs" => {
                let (target, text) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_runs wants a target and a quoted run list: {line:?}")
                })?;
                Step::ExpectRuns(parse_target(target)?, parse_string(text)?)
            }
            "expect_edit" => {
                let (target, text) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_edit wants a target and a quoted edit: {line:?}")
                })?;
                Step::ExpectEdit(parse_target(target)?, parse_string(text)?)
            }
            "press" => {
                let key = rest.trim();
                if !PRESS_KEYS.contains(&key) {
                    return Err(format!(
                        "press wants one of the named keys ({}), got {key:?}: {line:?}",
                        PRESS_KEYS.join(", ")
                    ));
                }
                Step::Press(key.to_owned())
            }
            "select_text" => {
                let (target, range) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("select_text wants a target and a start:end byte range: {line:?}")
                })?;
                Step::SelectText(parse_target(target)?, parse_range(range.trim()).map_err(|e| format!("{e}: {line:?}"))?)
            }
            "expect_markers" => {
                let (target, text) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_markers wants a target and a quoted marker list: {line:?}")
                })?;
                Step::ExpectMarkers(parse_target(target)?, parse_string(text)?)
            }
            "expect_ax_item" | "expect_ax_text" => {
                let (target, text) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("{op} wants a textarea target and a quoted string: {line:?}")
                })?;
                let target = parse_target(target)?;
                if target.kind != TargetKind::Textarea {
                    return Err(format!("{op} reads a rich textarea, not {target:?}: {line:?}"));
                }
                if op == "expect_ax_item" {
                    Step::ExpectAxItem(target, parse_string(text)?)
                } else {
                    Step::ExpectAxText(target, parse_string(text)?)
                }
            }
            "expect_placed" => {
                let (target, text) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("expect_placed wants an overlay target and \"<place> <inset>\": {line:?}")
                })?;
                Step::ExpectPlaced(parse_target(target)?, parse_string(text)?)
            }
            "tap_at" => {
                let (target, place) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("tap_at wants a target and a place: {line:?}")
                })?;
                let place = place.trim();
                if place_point((0.0, 0.0, 100.0, 100.0), place, false).is_none() {
                    return Err(format!("tap_at's place is center or a place's words (top_leading, bottom, ...): {line:?}"));
                }
                Step::TapAt(parse_target(target)?, place.to_owned())
            }
            "expect_ax_order" => {
                let targets = rest.split_whitespace().map(parse_target).collect::<Result<Vec<_>, _>>()?;
                if targets.len() < 2 {
                    return Err(format!("expect_ax_order wants two targets or more: {line:?}"));
                }
                Step::ExpectAxOrder(targets)
            }
            "click_marker" => {
                let (target, start) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("click_marker wants a target and a paragraph's start byte: {line:?}")
                })?;
                let start = start
                    .trim()
                    .parse()
                    .map_err(|_| format!("click_marker wants a byte offset, got {start:?}: {line:?}"))?;
                Step::ClickMarker(parse_target(target)?, start)
            }
            "pick_text_color" => {
                let (target, want) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                    format!("pick_text_color wants a target and a quoted colour: {line:?}")
                })?;
                let want = parse_string(want)?;
                let hex = |w: &str| w.len() == 6 && w.chars().all(|c| c.is_ascii_hexdigit());
                let words: Vec<&str> = want.split(' ').collect();
                let per_mode = words.len() == 4 && words[0] == "light" && words[2] == "dark" && hex(words[1]) && hex(words[3]);
                if !(hex(&want) || per_mode) {
                    return Err(format!(
                        "pick_text_color wants \"RRGGBB\" or \"light RRGGBB dark RRGGBB\": {line:?}"
                    ));
                }
                Step::PickTextColor(parse_target(target)?, want)
            }
            "expect_text_ink" | "expect_text_ground" => {
                let mut parts = rest.splitn(3, char::is_whitespace);
                let (Some(target), Some(range), Some(want)) = (parts.next(), parts.next(), parts.next()) else {
                    return Err(format!(
                        "{op} wants a target, a start:end byte range and \"light RRGGBB dark RRGGBB\": {line:?}"
                    ));
                };
                let (target, range, want) =
                    (parse_target(target)?, parse_range(range).map_err(|e| format!("{e}: {line:?}"))?, parse_string(want)?);
                if op == "expect_text_ink" {
                    Step::ExpectTextInk(target, range, want)
                } else {
                    Step::ExpectTextGround(target, range, want)
                }
            }
            other => return Err(format!("unknown step {other:?}")),
        };
        steps.push(step);
        }
    }
    Ok(steps)
}

/// An optional leading `window#N` token; the remainder is returned
/// for the verb's own parsing. None keeps the implicit primary.
fn parse_window_target(rest: &str) -> (Option<u64>, &str) {
    let trimmed = rest.trim_start();
    if let Some(tail) = trimmed.strip_prefix("window#") {
        let digits: &str = tail.split_whitespace().next().unwrap_or("");
        if let Ok(n) = digits.parse::<u64>() {
            let after = &tail[digits.len()..];
            return (Some(n), after.trim_start());
        }
    }
    (None, rest)
}

fn parse_on_off(verb: &str, rest: &str) -> Result<bool, String> {
    match rest.trim() {
        "on" => Ok(true),
        "off" => Ok(false),
        other => Err(format!("{verb} wants on|off, got {other:?}")),
    }
}

fn parse_target(spec: &str) -> Result<Target, String> {
    // The authored-key spelling: kind@id, optionally narrowed to one
    // stamped copy by its outermost-first string keys.
    if let Some((kind, authored)) = spec.split_once('@') {
        let kind = parse_target_kind(kind, spec)?;
        let (id, keys) = if let Some(open) = authored.find('[') {
            if !authored.ends_with(']')
                || authored[open + 1..authored.len() - 1].contains('[')
                || authored[open + 1..authored.len() - 1].contains(']')
            {
                return Err(format!("target copy keys are malformed: {spec:?}"));
            }
            let keys = &authored[open + 1..authored.len() - 1];
            if keys.is_empty() || keys.split('.').any(str::is_empty) {
                return Err(format!("target copy keys want dot-joined non-empty segments: {spec:?}"));
            }
            let id = &authored[..open];
            if id.contains(['[', ']', '@']) {
                return Err(format!("target copy keys are malformed: {spec:?}"));
            }
            (id, Some(keys))
        } else {
            if authored.contains([']', '@']) {
                return Err(format!("target copy keys are malformed: {spec:?}"));
            }
            (authored, None)
        };
        if id.is_empty() {
            return Err(format!("target id is empty: {spec:?}"));
        }
        return Ok(Target {
            kind,
            index: 0,
            id: Some(&*Box::leak(id.to_owned().into_boxed_str())),
            keys: keys.map(|keys| &*Box::leak(keys.to_owned().into_boxed_str())),
        });
    }
    let (kind, index) = spec
        .split_once('#')
        .ok_or_else(|| format!("target wants kind#index or kind@id[key.path]: {spec:?}"))?;
    let kind = parse_target_kind(kind, spec)?;
    let index = if index == "last" {
        -1
    } else {
        index
            .parse()
            .map_err(|_| format!("target index wants a number or `last`: {spec:?}"))?
    };
    Ok(Target { kind, index, id: None, keys: None })
}

fn parse_target_kind(kind: &str, spec: &str) -> Result<TargetKind, String> {
    Ok(match kind {
        "button" => TargetKind::Button,
        "checkbox" => TargetKind::Checkbox,
        "slider" => TargetKind::Slider,
        "entry" => TargetKind::Entry,
        "label" => TargetKind::Label,
        "column" => TargetKind::Column,
        "row" => TargetKind::Row,
        "image" => TargetKind::Image,
        "scroll" => TargetKind::Scroll,
        "progress" => TargetKind::Progress,
        "select" => TargetKind::Select,
        "radio" => TargetKind::Radio,
        "grid" => TargetKind::Grid,
        "textarea" => TargetKind::Textarea,
        "canvas" => TargetKind::Canvas,
        "date_picker" => TargetKind::DatePicker,
        "time_picker" => TargetKind::TimePicker,
        "labeled" => TargetKind::Labeled,
        "search" => TargetKind::Search,
        "number_field" => TargetKind::NumberField,
        "color_picker" => TargetKind::ColorPicker,
        "range" => TargetKind::Range,
        "video" => TargetKind::Video,
        "secure_field" => TargetKind::SecureField,
        "segmented" => TargetKind::Segmented,
        "expander" => TargetKind::Expander,
        "surface" => TargetKind::Surface,
        "icon" => TargetKind::Icon,
        "layers" => TargetKind::Layers,
        other => return Err(format!("unknown target kind {other:?} in {spec:?}")),
    })
}

fn parse_string(spec: &str) -> Result<String, String> {
    let spec = spec.trim();
    let inner = spec
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .ok_or_else(|| format!("wanted a quoted string, got {spec:?}"))?;
    Ok(unescape(inner))
}

/// The escapes the line-oriented grammar needs: `\n` -> newline (a
/// textarea's distinguishing observable is accepting one, and it cannot
/// ride a script line), `\r` -> carriage return (the paste stand-in that
/// proves the backends' LF normalization), `\\` -> backslash. All three
/// interpreters unescape identically.
fn unescape(inner: &str) -> String {
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// A LEADING quoted string plus the remainder after its closing quote —
/// for the verbs whose quoted argument comes first (a menu path may
/// contain spaces, so whitespace-splitting before the quote would shear
/// a label). Honors the same escapes as [`parse_string`].
fn parse_quoted_prefix(spec: &str) -> Result<(String, &str), String> {
    let spec = spec.trim_start();
    let Some(body) = spec.strip_prefix('"') else {
        return Err(format!("wanted a quoted string, got {spec:?}"));
    };
    let mut escaped = false;
    for (i, c) in body.char_indices() {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == '"' {
            return Ok((unescape(&body[..i]), body[i + 1..].trim_start()));
        }
    }
    Err(format!("unterminated quoted string: {spec:?}"))
}

/// What `type` may carry: a non-empty run of PRINTABLE ASCII, the one range
/// where all five platforms agree on the character-to-keycode mapping with
/// no keyboard-layout or input-method machinery (docs/undo-plan.md A5). A
/// LINE BREAK IS REFUSED FOR A SECOND REASON: Return is a command, not a
/// character, and what it does depends on the widget it lands in — while the
/// target here is whatever holds focus.
fn check_typing(text: &str) -> Result<(), String> {
    if text.is_empty() {
        return Err("type wants some text to type".to_owned());
    }
    for c in text.chars() {
        if !matches!(c, ' '..='~') {
            return Err(format!(
                "type {text:?} carries {c:?}, which is not printable ASCII — a \
                 keystroke needs one keycode per character, and that mapping is \
                 only platform-independent inside 0x20..0x7e; a line break is the \
                 `press return` verb"
            ));
        }
    }
    Ok(())
}

/// A menu path is labels joined with `>`: at least one label, every
/// segment non-empty and byte-exact. No trimming — labels compare
/// byte-for-byte across every language, so a padded segment is a typo
/// that would surface as a bewildering "no such item" at runtime.
fn check_menu_path(path: &str) -> Result<(), String> {
    if path.is_empty() {
        return Err("menu path is empty".to_owned());
    }
    for seg in path.split('>') {
        if seg.is_empty() {
            return Err(format!("menu path {path:?} has an empty label segment"));
        }
        if seg != seg.trim() {
            return Err(format!(
                "menu path {path:?} pads a label with whitespace"
            ));
        }
    }
    Ok(())
}

/// One `start:end` range in a harness assertion — UTF-8 byte offsets,
/// the protocol's own unit, so a scene and a guest spell the same
/// numbers.
fn parse_range(spec: &str) -> Result<TextRange, String> {
    let Some((start, end)) = spec.split_once(':') else {
        return Err(format!("range {spec:?} wants start:end"));
    };
    let start: u64 = start
        .parse()
        .map_err(|_| format!("range {spec:?} has a non-numeric start"))?;
    let end: u64 = end
        .parse()
        .map_err(|_| format!("range {spec:?} has a non-numeric end"))?;
    if start > end {
        return Err(format!("range {spec:?} starts after it ends"));
    }
    Ok(TextRange { start, stop: end })
}

/// The spelling of a range assertion: `<start>:<end>=<covered text>` per
/// range, joined with `|`, ascending. The empty string is the empty set
/// and is meaningful — it is what a scene asserts after an edit drops a
/// declared set (docs/ranges-plan.md D2). A `|` inside the covered text
/// would read back as two ranges and name the wrong offsets.
fn check_range_list(spec: &str) -> Result<(), String> {
    if spec.is_empty() {
        return Ok(());
    }
    for item in spec.split('|') {
        let Some((range, _covered)) = item.split_once('=') else {
            return Err(format!(
                "range assertion {item:?} wants <start>:<end>=<covered text>"
            ));
        };
        parse_range(range)?;
    }
    Ok(())
}

/// The spelling of an expect_ax step: `<role>/<label>`. The role half is
/// a closed set — the platforms' own vocabularies normalized — while the
/// label half is free text. An empty label is legal and meaningful: it
/// asserts the platform speaks nothing for this element.
fn check_ax(spec: &str) -> Result<(), String> {
    // NORMALIZED, not exhaustive: a platform role no other platform can
    // match is normalized DOWN to the coarsest one they all publish
    // (macOS's AXRadioGroup and AXScrollArea are both `group`), because a
    // name only one backend can produce is a name no shared scene can
    // assert.
    const ROLES: [&str; 15] = [
        "button", "label", "field", "checkbox", "slider", "image", "progress",
        "combobox", "group", "heading", "datetime", "unknown", "switch", "link",
        "toggle",
];
    let Some((role, _label)) = spec.split_once('/') else {
        return Err(format!("ax {spec:?} wants <role>/<label>"));
    };
    if !ROLES.contains(&role) {
        return Err(format!(
            "ax {spec:?} has an unknown role {role:?}; wanted one of {ROLES:?}"
        ));
    }
    Ok(())
}

/// The invariant the BARE expect_menu_presentation step asserts: a
/// regular-width window must not hide its catalog behind the compact
/// overflow. Deliberately ASYMMETRIC — a compact window showing a bar is
/// legitimate (a narrow GTK or WinUI window keeps its menu bar). The two
/// interpreters mirror it.
fn menu_presentation_fits(spelling: &str) -> bool {
    let (class, presentation) = spelling.split_once('/').unwrap_or(("unknown", "none"));
    !(class == "regular" && presentation == "overflow")
}

/// The invariant the BARE expect_split step asserts: a regular window
/// must not be showing ONE pane while its stack holds two. Asymmetric
/// for the menu rule's reason — what counts as wide enough is the
/// platform's call, and a compact window is never asked to show two.
fn split_presentation_fits(spelling: &str, entries: usize) -> bool {
    let (class, presentation) = spelling.split_once('/').unwrap_or(("unknown", "stacked"));
    !(class == "regular" && presentation == "stacked" && entries >= 1)
}

/// The presentation spelling of an expect_split step:
/// `<size class>/<presentation>`, both halves from closed sets — a typo
/// would otherwise read as a backend disagreeing with the scene.
fn check_split_presentation(spec: &str) -> Result<(), String> {
    const CLASSES: [&str; 3] = ["unknown", "compact", "regular"];
    const PRESENTATIONS: [&str; 2] = ["split", "stacked"];
    let Some((class, presentation)) = spec.split_once('/') else {
        return Err(format!(
            "split presentation {spec:?} wants <size class>/<presentation>"
        ));
    };
    if !CLASSES.contains(&class) {
        return Err(format!(
            "split presentation {spec:?} has an unknown size class {class:?}; \
             wanted one of {CLASSES:?}"
        ));
    }
    if !PRESENTATIONS.contains(&presentation) {
        return Err(format!(
            "split presentation {spec:?} has an unknown presentation \
             {presentation:?}; wanted one of {PRESENTATIONS:?}"
        ));
    }
    Ok(())
}

/// The reading of an expect_panes step: `<size class>/<positions>`,
/// positions a comma-joined STRICTLY ASCENDING list of stack indices
/// (docs/multicolumn-plan.md D4). Ascending because the panes ARE the
/// stack's order — "2,1" asserts an arrangement no lowering can
/// produce.
fn check_panes_reading(spec: &str) -> Result<(), String> {
    const CLASSES: [&str; 3] = ["unknown", "compact", "regular"];
    let Some((class, positions)) = spec.split_once('/') else {
        return Err(format!("panes reading {spec:?} wants <size class>/<positions>"));
    };
    if !CLASSES.contains(&class) {
        return Err(format!(
            "panes reading {spec:?} has an unknown size class {class:?}; \
             wanted one of {CLASSES:?}"
        ));
    }
    let mut last: Option<u64> = None;
    for part in positions.split(',') {
        let Ok(n) = part.parse::<u64>() else {
            return Err(format!(
                "panes reading {spec:?} has a non-numeric position {part:?}"
            ));
        };
        if last.is_some_and(|l| l >= n) {
            return Err(format!(
                "panes reading {spec:?} lists positions out of ascending order"
            ));
        }
        last = Some(n);
    }
    Ok(())
}

/// The visible-position half of a TWO-pane world's panes reading,
/// derived from the split stamp and the stack, which is exact there. A
/// backend with a third pane must answer Stage::panes_reading from its
/// real arrangement instead — the wide leg of panes.steps fails loudly
/// against this derivation.
pub(crate) fn panes_positions(presentation: &str, entries: usize) -> String {
    match (presentation, entries) {
        ("split", 0) => "0".to_owned(),
        ("split", n) => format!("0,{n}"),
        (_, n) => format!("{n}"),
    }
}

/// The presentation spelling of an expect_menu_presentation step:
/// `<size class>/<presentation>`, both halves from closed sets, so a
/// typo dies at parse rather than reading as a backend disagreeing with
/// the scene. `unknown` IS a legal size class to write: a backend that
/// has not observed its window yet must be able to say so.
fn check_menu_presentation(spec: &str) -> Result<(), String> {
    const CLASSES: [&str; 3] = ["unknown", "compact", "regular"];
    const PRESENTATIONS: [&str; 3] = ["bar", "overflow", "none"];
    let Some((class, presentation)) = spec.split_once('/') else {
        return Err(format!(
            "menu presentation {spec:?} wants <size class>/<presentation>"
        ));
    };
    if !CLASSES.contains(&class) {
        return Err(format!(
            "menu presentation {spec:?} has an unknown size class {class:?}; \
             wanted one of {CLASSES:?}"
        ));
    }
    if !PRESENTATIONS.contains(&presentation) {
        return Err(format!(
            "menu presentation {spec:?} has an unknown presentation \
             {presentation:?}; wanted one of {PRESENTATIONS:?}"
        ));
    }
    Ok(())
}

/// The invariant the BARE expect_toolbar step asserts, off the backend's
/// chrome reading: the promoted set really reached the chrome, and the
/// remainder has somewhere to live. `Err` carries the sentence the step
/// fails with, which names the MEASURED numbers and nothing else. The
/// two interpreters mirror it.
fn toolbar_chrome_fits(spelling: &str) -> Result<(), String> {
    const HOMES: [&str; 4] = ["menubar", "more", "overflow", "none"];
    let parts: Vec<&str> = spelling.split('/').collect();
    let [found, promoted, items, home] = parts[..] else {
        return Err(format!(
            "chrome reads {spelling:?}, which is not \
             <promoted found>/<promoted>/<items>/<remainder's home>"
        ));
    };
    let (Ok(found), Ok(promoted), Ok(items)) = (
        found.parse::<usize>(),
        promoted.parse::<usize>(),
        items.parse::<usize>(),
    ) else {
        return Err(format!(
            "chrome reads {spelling:?}, whose first three fields are not counts"
        ));
    };
    if !HOMES.contains(&home) {
        return Err(format!(
            "chrome reads {spelling:?}, whose remainder home {home:?} is not one of {HOMES:?}"
        ));
    }
    if found != promoted {
        return Err(format!(
            "the window's chrome holds {items} items, and {found} of the \
             {promoted} promoted actions are among them in catalog preorder"
        ));
    }
    if home == "none" {
        return Err(format!(
            "the chrome holds the {found} promoted actions and the remainder \
             of the catalog has no home in this window"
        ));
    }
    Ok(())
}

/// The aspect of an expect_toolbar_item step: `enabled`, `disabled`, or
/// a name from the symbol vocabulary. Checked at PARSE against
/// `wire::SYMBOLS` — the same closed set the prop's value wall reads —
/// so a typo does not read as a backend drawing the wrong glyph.
fn check_toolbar_aspect(aspect: &str) -> Result<(), String> {
    if aspect == "enabled" || aspect == "disabled" {
        return Ok(());
    }
    if crate::wire::SYMBOLS.iter().any(|(_, name)| *name == aspect) {
        return Ok(());
    }
    let names: Vec<&str> = crate::wire::SYMBOLS.iter().map(|(_, name)| *name).collect();
    Err(format!(
        "toolbar aspect {aspect:?} is neither enabled/disabled nor a symbol \
         name; wanted one of {names:?}"
    ))
}

/// The state token(s) of an expect_menu step. `value` takes a 0-based
/// option index (the choice contract's add order); the four bare
/// states take nothing — trailing junk is rejected, not ignored.
fn parse_menu_state(spec: &str) -> Result<MenuState, String> {
    let spec = spec.trim();
    match spec {
        "enabled" => return Ok(MenuState::Enabled),
        "disabled" => return Ok(MenuState::Disabled),
        "checked" => return Ok(MenuState::Checked),
        "unchecked" => return Ok(MenuState::Unchecked),
        "titled" => return Ok(MenuState::Titled),
        _ => {}
    }
    if let Some((word, index)) = spec.split_once(char::is_whitespace) {
        if word == "value" {
            return index
                .trim()
                .parse::<usize>()
                .map(MenuState::Value)
                .map_err(|_| {
                    format!("expect_menu value wants a 0-based index, got {index:?}")
                });
        }
    }
    Err(format!(
        "expect_menu wants enabled|disabled|checked|unchecked|titled|value N, got {spec:?}"
    ))
}

/// The marker's two halves (docs/tasks-s9-plan.md R6a): line 1 is the
/// scene, the rest are the steps after `relaunch`, verbatim.
pub struct ActTwo {
    scene: String,
    steps: String,
}

/// The script's lines after a `relaunch` line, or `None` when the scene
/// has none. Line-oriented on purpose: check-steps holds `relaunch` to a
/// line of its own, so a `;`-folded transport cannot hide one. THE VERB IS
/// THE FIRST WORD, since the door rides beside it (`relaunch launch`,
/// docs/tasks-s4-plan.md P5) — matching the whole line would split nothing
/// for the plain door and the step would fail with "no act two".
fn is_relaunch_line(line: &str) -> bool {
    let line = line.trim();
    line == "relaunch" || line.starts_with("relaunch ")
}

fn act_two_source(script: &str) -> Option<String> {
    let mut after: Vec<&str> = Vec::new();
    let mut found = false;
    for line in script.split('\n') {
        if found {
            after.push(line);
        } else if is_relaunch_line(line) {
            found = true;
        }
    }
    if !found {
        return None;
    }
    let text = after.join("\n");
    (!text.trim().is_empty()).then_some(text)
}

/// Leave the marker act two is adopted from. THE PATH IS THE CORE'S
/// (crates/kaya/src/act2.rs): it arrives in KAYA_ACT2_DIR, and no harness
/// composes `<state>/act2/<id>` for itself.
fn write_marker(act_two: Option<&ActTwo>) -> Result<(), String> {
    let Some(act_two) = act_two else {
        return Err("relaunch ran with no act two: nothing follows it in this \
                    script, so the second process would have no steps"
            .to_string());
    };
    let Some(dir) = std::env::var_os(crate::act2::ENV_DIR) else {
        return Err(format!(
            "relaunch has nowhere to leave its marker: {} is unset, so the core \
             could not resolve <state>/act2/<id> — it needs the app's declared \
             identity, and on Android the state root attach was handed",
            crate::act2::ENV_DIR
        ));
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("relaunch could not create {}: {e}", dir.display()))?;
    let marker = dir.join(crate::act2::MARKER);
    std::fs::write(&marker, format!("{}\n{}\n", act_two.scene, act_two.steps))
        .map_err(|e| format!("relaunch could not write {}: {e}", marker.display()))
}

/// Act two writes its verdict where the runner polls for it, BESIDE
/// stdout (R6a): the runner joins the two acts into one leg line.
fn write_act_two_verdict(verdict: &str) {
    let Some(path) = std::env::var_os(crate::act2::ENV_VERDICT) else { return };
    let path = std::path::PathBuf::from(path);
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    // PUBLISHED BY RENAME: the runner polls this path every 100ms, and a
    // create-then-write let it read the file EMPTY in the instant between
    // the two and kill the act as a failed answer (docs/traps.md, the
    // act-two verdict race).
    let mut staged = path.clone().into_os_string();
    staged.push(".tmp");
    let staged = std::path::PathBuf::from(staged);
    let published = std::fs::write(&staged, format!("{verdict}\n"))
        .and_then(|()| std::fs::rename(&staged, &path));
    if let Err(e) = published {
        // NOT SILENT: the runner is waiting on this file and would
        // otherwise report a timeout with no cause at all.
        use std::io::Write as _;
        let line = format!("kaya: act two could not write {}: {e}\n", path.display());
        let _ = std::io::stderr().write_all(line.as_bytes());
    }
}

/// Run the scene's script on its own thread against a backend's stage.
/// Every step logs its offset from the run's start; expects accumulate,
/// and the verdict joins their observed values.
pub fn spawn(scene: &str, stage: impl Stage, log: fn(&str)) {
    // A scene with no script must NOT return silently: the app would
    // run, no steps would execute, no verdict would print, and the runner
    // would wait out its whole timeout with nothing to show.
    let Some(text) = script(scene) else {
        preflight_fail(
            stage,
            format!(
                "KAYA_SELFTEST: FAILED (no script for scene {scene:?} — export \
                 KAYA_SELFTEST_SCRIPT with the scene's steps, or add an arm to \
                 harness::script for a standalone run)"
            ),
        );
        return;
    };
    let steps = match parse(text) {
        Ok(steps) => steps,
        Err(e) => {
            preflight_fail(stage, format!("KAYA_SELFTEST: FAILED (bad script: {e})"));
            return;
        }
    };
    let act_two = act_two_source(text).map(|steps| ActTwo {
        scene: scene.to_owned(),
        steps,
    });
    std::thread::spawn(move || {
        // A HARNESS PANIC TERMINATES THE PROCESS: a panic here unwinds only
        // THIS thread, the UI thread keeps the process alive, and the runner
        // — which waits for process EXIT — burns its whole timeout. Measured
        // 2026-07-25 on Windows: a shortcut verb panicked at +714ms and the
        // leg was reported as a 328-SECOND HANG, with the real diagnosis
        // unread in the output file the entire time.
        let outcome =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_with_log(steps, stage, Some(log), act_two)
            }));
        if outcome.is_err() {
            // Flush what the default hook wrote before leaving; an
            // orderly exit is not available from a foreign thread on
            // every backend (WinUI's XAML apartment in particular).
            use std::io::Write;
            let _ = std::io::stderr().flush();
            let _ = std::io::stdout().flush();
            harness_exit(1);
        }
        // AND THE VERDICT IS FINAL EVEN IF NOTHING CAN SHUT DOWN. An app
        // thread that never returns cannot participate in shutdown, and
        // five of the eight bindings then hang at exit waiting for it
        // (docs/deferred.md). The grace lets the orderly path win where it
        // works and the process leave under its own verdict where it does
        // not.
        let code = outcome.unwrap_or(1);
        std::thread::sleep(EXIT_GRACE);
        harness_exit(code);
    });
}

/// The synchronous run loop, factored out of spawn so tests can drive
/// it with a mock stage.
pub fn run(steps: Vec<Step>, stage: impl Stage) {
    let _ = run_with_log(steps, stage, None, None);
}

/// A verdict published before any step, from whatever thread called
/// `spawn` — the app's own thread on both Rust backends, where
/// `finish`'s exit hop cannot be answered at all. EXIT_GRACE is then
/// the only thing that ends the process.
fn preflight_fail(stage: impl Stage, verdict: String) {
    let watch = StepWatchdog::start(step_ceiling());
    watch.published(1);
    stage.finish(1, &verdict);
    watch.clear();
    std::thread::sleep(EXIT_GRACE);
    harness_exit(1);
}

/// Recording handshake: KAYA_HARNESS_GATE means the runner is recording
/// this window, and the recorder needs time to deliver its first frame
/// (seconds, when several streams start under load). Waiting for the
/// runner's go-file means a leg cannot outrun its recorder. Bounded, and
/// a no-op without the variable.
fn gate_wait() {
    let Ok(gate) = std::env::var("KAYA_HARNESS_GATE") else {
        return;
    };
    let deadline = Instant::now() + Duration::from_secs(20);
    while !std::path::Path::new(&gate).exists() {
        if Instant::now() > deadline {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A recorded leg must outlive its last sample time: the verdict and
/// exit follow the last step by milliseconds, so any anchor drift hands
/// the covering-frame rule a teardown frame (docs/traps.md). A no-op
/// without a recorder, and the pre-flight failures skip it.
fn record_linger() {
    if lingers(std::env::var_os("KAYA_RECORD"), std::env::var_os("KAYA_HARNESS_GATE")) {
        std::thread::sleep(Duration::from_millis(750));
    }
}

/// An EMPTY variable is unset, as the runners' `${VAR:-}` read it:
/// tools/validate-linux.py passes `-e KAYA_RECORD=` on every run, and every
/// linux leg slept 750 ms (docs/traps.md, the host out of memory under a matrix).
fn lingers(record: Option<std::ffi::OsString>, gate: Option<std::ffi::OsString>) -> bool {
    [record, gate].into_iter().any(|v| v.is_some_and(|v| !v.is_empty()))
}

/// `expect_ink` compares WITHIN ±1 PER CHANNEL (ruled 2026-08-26,
/// docs/canvas-plan.md §7.2): a macOS window's backing store carries the
/// DISPLAY's profile, so the core's D2E3F7 reads back as D2E2F7 there while
/// Android reports the core's own bytes (docs/traps.md). The byte-exact
/// assertion is `expect_drawing_hash`. Both interpreters carry their own
/// copy, and tools/check-verbs.py holds the three equal and pinned at 1.
const INK_TOLERANCE: i32 = 1;

/// The half of a PER-MODE expectation that names `mode`, out of
/// `"light FFFFFF/D2E3F7 dark 16181C/2B3B4F"` (docs/canvas-plan.md §7.2).
/// ONE SPELLING CARRYING BOTH MODES keeps a frozen ink expectation from
/// depending on the host's appearance; a mode the string does not name is
/// `None`, which never matches. KayaSwiftUI.swift and KayaCompose.kt carry
/// their own copies.
fn ink_for_mode<'a>(want: &'a str, mode: &str) -> Option<&'a str> {
    let mut it = want.split_whitespace();
    while let (Some(named), Some(colours)) = (it.next(), it.next()) {
        if named == mode {
            return Some(colours);
        }
    }
    None
}

/// `expect_text_ink`'s per-channel tolerance: the six scene colours read
/// within 2 of the run's colour off glyph pixels, light and dark (measured
/// 2026-11-11); KayaSwiftUI.swift's `kayaTextInkTolerance` is the other copy.
const TEXT_INK_TOLERANCE: i32 = 3;

/// `<mode> RRGGBB` against the per-mode expectation, within
/// [`TEXT_INK_TOLERANCE`].
fn text_ink_matches(got: &str, want: &str) -> bool {
    let Some((mode, ink)) = got.split_once(' ') else {
        return false;
    };
    let (Some(wanted), Ok(g)) = (ink_for_mode(want, mode), u32::from_str_radix(ink, 16)) else {
        return false;
    };
    let Ok(w) = u32::from_str_radix(wanted, 16) else {
        return false;
    };
    ink.len() == 6
        && [16, 8, 0].iter().all(|shift| {
            (((g >> shift) & 0xFF) as i32 - ((w >> shift) & 0xFF) as i32).abs() <= TEXT_INK_TOLERANCE
        })
}

/// The reported mode's colours, every channel within [`INK_TOLERANCE`].
/// An answer that does not parse never matches, so every `<...>`
/// diagnostic the backends return reaches the failure text whole.
fn ink_matches(got: &str, want: &str) -> bool {
    fn channels(hex: &str) -> Option<[i32; 3]> {
        if hex.len() != 6 || !hex.is_ascii() {
            return None;
        }
        let mut out = [0i32; 3];
        for (i, c) in out.iter_mut().enumerate() {
            *c = i32::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
        }
        Some(out)
    }
    let Some((got_mode, got_ink)) = got.split_once(' ') else {
        return false;
    };
    let Some(want_ink) = ink_for_mode(want, got_mode) else {
        return false;
    };
    let got_ink: Vec<&str> = got_ink.split('/').collect();
    let want_ink: Vec<&str> = want_ink.split('/').collect();
    got_ink.len() == want_ink.len()
        && got_ink.iter().zip(&want_ink).all(|(g, w)| match (channels(g), channels(w)) {
            (Some(g), Some(w)) => {
                g.iter().zip(&w).all(|(a, b)| (a - b).abs() <= INK_TOLERANCE)
            }
            _ => false,
        })
}

/// Returns the verdict's exit code, which the harness thread needs after
/// `finish` in order to leave under its own verdict when nothing else can
/// end the process (see spawn).
fn run_with_log(
    steps: Vec<Step>,
    stage: impl Stage,
    log: Option<fn(&str)>,
    act_two: Option<ActTwo>,
) -> i32 {
    // Watched, before any step: a fault reddens this leg instead of
    // ending the process (crates/kaya/src/fault.rs).
    crate::fault::watch();
    if log.is_some() {
        gate_wait();
    }
    // Offsets are relative to here — after the gate, so the recording
    // contains every step from its own t=0 onward.
    let start = Instant::now();
    // The verb trace counts from the same zero, and the ring is this
    // run's alone (crates/kaya/src/vtrace.rs).
    vtrace::begin(start);
    let log = log.map(|log| (log, start));
    if let Some((log, _)) = log {
        // The wall-clock anchor recording mode pairs with the
        // recorder's own start stamp; step offsets stay relative.
        let epoch = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        log(&format!("KAYA_HARNESS: epoch {epoch}"));
    }
    // THE CEILING THAT COVERS THE HOP (STEP_CEILING), and the grace that
    // covers every `finish` below it. Dropped with this frame, so nothing
    // it can report outlives the run.
    let watch = StepWatchdog::start(step_ceiling());
    // A script with no expects proves nothing; a transport that
    // mangled the text into a comment must fail, not pass.
    if !steps.iter().any(Step::is_assertion)
    {
        watch.published(1);
        stage.finish(1, "KAYA_SELFTEST: FAILED (script has no expects)");
        watch.clear();
        return 1;
    }
    // THE SCENE-READY WAIT (docs/deferred.md, the android `varied-python`
    // WATCH): the first step's clock starts once a root is MOUNTED, not
    // when the script is handed over — a guest's first push on a starved
    // host took longer than one step's poll, and every later step passed.
    // Armed on the watchdog like a step; bounded short of the ceiling so a
    // root that never comes is this verdict and not the watchdog's.
    watch.enter("<scene-ready wait>".to_string());
    let ready_deadline = Instant::now() + step_ceiling().saturating_sub(Duration::from_secs(5));
    while !stage.mounted() {
        if Instant::now() > ready_deadline {
            watch.published(1);
            stage.finish(1, SCENE_READY_MISS);
            watch.clear();
            return 1;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    if let Some((log, _)) = log {
        log(&format!("KAYA_HARNESS: scene ready after {}ms", start.elapsed().as_millis()));
    }
    let mut observed = Vec::new();
    let mut failures = Vec::new();
    // Whether `relaunch` ended this run: the verdict says ACT 1 and the
    // runner then pushes the platform's door (docs/tasks-s9-plan.md R6a).
    let mut act_one = false;
    // A FAULT ENDS THE RUN, carrying its sentence into the verdict list
    // rather than aborting with the failures already collected
    // (docs/deferred.md, "A GUARD THAT ABORTS THE PROCESS IS THE WRONG
    // SHAPE").
    let mut faulted = false;
    for (ordinal, step) in steps.iter().enumerate() {
        if let Some(sentence) = crate::fault::latched() {
            if let Some((log, _)) = log {
                log(&format!("KAYA_HARNESS: step-failed {sentence}"));
            }
            failures.push(sentence);
            faulted = true;
            break;
        }
        // Where this step's failures start, for the retraction below.
        let failures_before = failures.len();
        #[cfg(target_os = "linux")]
        let cpu_at = cpu::Snap::now();
        // Armed BEFORE the id normalization below, which hops as well
        // (Stage::resolve_id), and with the step as the script wrote it.
        watch.enter(format!("{step:?}"));
        vtrace::step(ordinal, format_args!("{step:?}"));
        // Every target normalizes HERE, once per step, through the one
        // waiting resolver (`await_targets`), so the index-shaped Stage reads
        // below never learn about ids.
        let mut step_norm = step.clone();
        let unresolved = await_targets(&stage, &mut step_norm, Instant::now() + POLL_DEADLINE).err();
        if let Some(text) = unresolved {
            if let Some((log, _)) = log {
                log(&format!("KAYA_HARNESS: step-failed {text}"));
            }
            failures.push(text);
            continue;
        }
        if crate::scene::expanders_declared() && !matches!(step_norm, Step::ExpectOutOfReach(_)) {
            let refused = step_norm
                .targets_mut()
                .into_iter()
                .find_map(|t| stage.collapsed_ancestor(*t))
                .map(out_of_reach);
            if let Some(text) = refused {
                if let Some((log, _)) = log {
                    log(&format!("KAYA_HARNESS: step-failed {text}"));
                }
                failures.push(text);
                continue;
            }
        }
        let authored = step;
        let step = &step_norm;
        if let Some((log, start)) = log {
            log(&format!(
                "KAYA_HARNESS: +{}ms {:?}",
                start.elapsed().as_millis(),
                step
            ));
        }
        // ACT ONE ENDS HERE, not in the dispatch below: every other verb
        // answers with an outcome and this one ends the run
        // (docs/tasks-s9-plan.md R6a). It leaves through the SAME verdict
        // path below — one publish, one trace dump, one exit.
        if let Step::Relaunch(door, arg) = step {
            // THE DOOR ON THE RECORD, one line every runner greps
            // (docs/tasks-s4-plan.md P5): a scene whose act two never ran
            // is read from this line and the lane's RELAUNCH_DOOR table.
            // The link door's URL rides it, and the runner reads it from
            // here rather than re-parsing the scene.
            let line = match arg {
                Some(url) => format!(
                    "KAYA_RELAUNCH: door {} url={url}",
                    door.as_deref().unwrap_or("notification")
                ),
                None => format!("KAYA_RELAUNCH: door {}", door.as_deref().unwrap_or("notification")),
            };
            println!("{line}");
            if let Some((log, _)) = log {
                log(&line);
            }
            if let Err(why) = write_marker(act_two.as_ref()) {
                if let Some((log, _)) = log {
                    log(&format!("KAYA_HARNESS: step-failed {why}"));
                }
                failures.push(why);
            }
            act_one = true;
            break;
        }
        // Actions run once, immediately; observations are bounded
        // retries (see POLL_DEADLINE): each arm builds a pass/fail
        // outcome, and `poll` re-evaluates a failing one until it passes
        // or the deadline lands the last failure text.
        // AN OBSERVATION'S kind@id TARGET IS RE-RESOLVED WHILE IT POLLS, as
        // the two interpreters resolve on every read (docs/traps.md, the
        // superseded heart).
        let rebinds = step_norm.is_assertion() && authored.clone().targets_mut().iter().any(|t| t.id.is_some());
        let poll_until = Instant::now() + POLL_DEADLINE;
        let outcome = loop {
        let step = &step_norm;
        if rebinds {
            rebind::arm(poll_until);
        }
        let outcome: Option<Result<String, String>> = match step {
            Step::Settle(ms) => {
                std::thread::sleep(Duration::from_millis(*ms));
                None
            }
            Step::Click(t) => {
                await_quiet();
                let answered = crate::scene::answers();
                vtrace::note("click", format_args!("-> stage.click {}", target_spec(t)));
                stage.click(*t);
                vtrace::note("click", format_args!("<- stage.click {}", target_spec(t)));
                await_answer(answered);
                None
            }
            Step::DoubleClick(t) => {
                for press in 1..=2 {
                    await_quiet();
                    let answered = crate::scene::answers();
                    vtrace::note("double_click", format_args!("-> press {press} stage.click {}", target_spec(t)));
                    stage.click(*t);
                    await_answer(answered);
                }
                None
            }
            // WRAPPED IN `poll` because the watchdog needs its threshold
            // to elapse before it will say anything: a single evaluation
            // reads "keeping up" every time.
            Step::ExpectStall => Some(poll(|| match crate::stall::stalled_for() {
                Some(waited) => Ok(format!("stalled {}ms", waited.as_millis())),
                None => Err(
                    "the app thread is keeping up — no pending occurrences have gone \
                     unclaimed, so the stall watchdog has nothing to report"
                        .to_string(),
                ),
            })),
            // POLLED TOO, for the mirror-image reason: the watchdog
            // clears its reading on its own 100ms poll. What it must NOT
            // tolerate is a reading that never clears, which is what a
            // watchdog blind to a transport produces.
            Step::ExpectNoStall => Some(poll(|| match crate::stall::stalled_for() {
                None => Ok("the app thread is keeping up".to_string()),
                Some(waited) => Err(format!(
                    "the stall watchdog reports {}ms of unclaimed occurrences about an app \
                     that is answering this scene — either the app thread really is gone, \
                     or the watchdog cannot see this guest's transport (crate::stall)",
                    waited.as_millis()
                )),
            })),
            Step::Toggle(t, on) => {
                await_quiet();
                let answered = crate::scene::answers();
                // A secure field's own show/hide toggle (docs/reveal-plan.md V4).
                if t.kind == TargetKind::SecureField {
                    stage.toggle_reveal(*t, *on);
                } else {
                    stage.toggle(*t, *on);
                }
                await_answer(answered);
                None
            }
            Step::SetValue(t, v) => {
                await_quiet();
                let answered = crate::scene::answers();
                stage.set_value(*t, *v);
                await_answer(answered);
                None
            }
            Step::Hold(t, to) => {
                await_quiet();
                let answered = crate::scene::answers();
                match stage.hold(*t, *to) {
                    Ok(()) => {
                        await_answer(answered);
                        None
                    }
                    Err(why) => Some(Err(format!("hold {}: {why}", target_spec(t)))),
                }
            }
            Step::Release(t) => {
                await_quiet();
                let answered = crate::scene::answers();
                match stage.release(*t) {
                    Ok(()) => {
                        await_answer(answered);
                        None
                    }
                    Err(why) => Some(Err(format!("release {}: {why}", target_spec(t)))),
                }
            }
            Step::SetDate(t, d) => {
                await_quiet();
                let answered = crate::scene::answers();
                stage.set_date(*t, *d);
                await_answer(answered);
                None
            }
            Step::SetTime(t, tm) => {
                await_quiet();
                let answered = crate::scene::answers();
                stage.set_time(*t, *tm);
                await_answer(answered);
                None
            }
            Step::SetColor(t, c) => {
                await_quiet();
                let answered = crate::scene::answers();
                stage.set_color(*t, *c);
                await_answer(answered);
                None
            }
            Step::PickColor(t, c) => {
                await_quiet();
                let answered = crate::scene::answers();
                match stage.pick_color(*t, *c) {
                    Ok(()) => {
                        await_answer(answered);
                        None
                    }
                    Err(why) => Some(Err(format!("pick_color {}: {why}", target_spec(t)))),
                }
            }
            Step::ExpectColor(t, want) => Some(match t.kind {
                TargetKind::ColorPicker => poll(|| {
                    let got = stage.color_value(*t);
                    if got == *want {
                        Ok(got)
                    } else {
                        Err(format!("{t:?} holds {got:?}, wanted {want:?}"))
                    }
                }),
                other => Err(format!("expect_color reads colour pickers — not {other:?}")),
            }),
            Step::ExpectValue(t, want) => Some(match t.kind {
                TargetKind::Slider | TargetKind::NumberField | TargetKind::Range => poll(|| {
                    let got = stage.control_value(*t);
                    if got == *want {
                        Ok(got)
                    } else {
                        Err(format!("{t:?} holds {got:?}, wanted {want:?}"))
                    }
                }),
                other => Err(format!("expect_value reads sliders and number fields — not {other:?}")),
            }),
            Step::Unfocus(t) => {
                await_quiet();
                let answered = crate::scene::answers();
                stage.unfocus(*t);
                await_answer(answered);
                None
            }
            Step::Nudge(t, up) => {
                await_quiet();
                let answered = crate::scene::answers();
                stage.nudge(*t, *up);
                await_answer(answered);
                None
            }
            Step::SetThumb(t, thumb, v) => {
                await_quiet();
                let answered = crate::scene::answers();
                stage.set_thumb(*t, *thumb, *v);
                await_answer(answered);
                None
            }
            Step::NudgeThumb(t, thumb, up) => {
                await_quiet();
                let answered = crate::scene::answers();
                stage.nudge_thumb(*t, *thumb, *up);
                await_answer(answered);
                None
            }
            Step::ExpectThumb(t, thumb, want) => Some(poll(|| {
                let got = stage.thumb_fraction(*t, *thumb);
                if got == *want {
                    Ok(format!("thumb {got}"))
                } else {
                    Err(format!("thumb {got:?}, wanted {want:?}"))
                }
            })),
            Step::ExpectPressTakes(t, at, want) => Some(poll(|| {
                let took = stage.press_takes(*t, *at);
                if took == *want {
                    Ok(format!("press {took}"))
                } else {
                    Err(format!("press at {at} took {took:?}, wanted {want:?}"))
                }
            })),
            Step::ExpectAxThumb(t, thumb, want) => Some(poll(|| {
                let seen = stage.ax_thumb(*t, *thumb);
                if seen == *want {
                    Ok(format!("ax {want:?}"))
                } else {
                    Err(format!("ax {seen:?}, wanted {want:?}"))
                }
            })),
            Step::ExpectPicker(t, want) => Some(match t.kind {
                TargetKind::DatePicker | TargetKind::TimePicker => poll(|| {
                    let got = stage.picker_value(*t);
                    if got == *want {
                        Ok(got)
                    } else {
                        Err(format!("{t:?} holds {got:?}, wanted {want:?}"))
                    }
                }),
                other => Err(format!("expect_picker reads date and time pickers — not {other:?}")),
            }),
            Step::SetText(t, s) => {
                await_quiet();
                let answered = crate::scene::answers();
                stage.set_text(*t, s);
                await_answer(answered);
                None
            }
            Step::ClearSearch(t) => {
                await_quiet();
                let answered = crate::scene::answers();
                stage.clear_search(*t);
                await_answer(answered);
                None
            }
            Step::TypeSecret(secret) => {
                if !stage.secure_focused() {
                    Some(Err(TYPE_SECRET_ELSEWHERE.to_owned()))
                } else {
                    await_quiet();
                    let answered = crate::scene::answers();
                    vtrace::note("type_secret", format_args!("-> stage.type_text {secret:?}"));
                    stage.type_text(secret.expose());
                    vtrace::note("type_secret", format_args!("<- stage.type_text {secret:?}"));
                    await_answer(answered);
                    None
                }
            }
            Step::ExpectMasked(target, want) => Some(poll(|| match stage.masked_len(*target) {
                Ok(got) if got == *want => Ok(format!("masked {want}")),
                Ok(got) => Err(format!("masked {got}, wanted {want}")),
                Err(why) => Err(format!("{}: {why}", target_spec(target))),
            })),
            Step::ExpectUnmasked(target, want) => Some(poll(|| match stage.unmasked_len(*target) {
                Ok(got) if got == *want => Ok(format!("unmasked {want}")),
                Ok(got) => Err(format!("unmasked {got}, wanted {want}")),
                Err(why) => Err(format!("{}: {why}", target_spec(target))),
            })),
            Step::ExpectContentType(target, want) => Some(poll(|| match stage.content_type(*target) {
                Ok(got) if got == *want => Ok(format!("content_type {want}")),
                Ok(got) => Err(format!("content_type {got}, wanted {want}")),
                Err(why) => Err(format!("{}: {why}", target_spec(target))),
            })),
            Step::ExpectPlaceholder(target, want) => Some(poll(|| {
                let got = stage.placeholder_text(*target);
                if got == *want {
                    Ok(format!("placeholder {want:?}"))
                } else {
                    Err(format!("placeholder {got:?}, wanted {want:?}"))
                }
            })),
            Step::ExpectHref(target, want) => Some(poll(|| {
                let got = stage.href(*target);
                if got == *want {
                    Ok(format!("href {want:?}"))
                } else {
                    Err(format!("href {got:?}, wanted {want:?}"))
                }
            })),
            Step::Type(s) => {
                // `{fmt:…}` types what this platform writes, so a locale's
                // own separator reaches the field (docs/number-field-plan.md §5).
                match expand_template(&stage, s) {
                    Err(why) => Some(Err(why)),
                    Ok(_) if stage.secure_focused() => Some(Err(TYPE_INTO_SECURE.to_owned())),
                    Ok(s) => {
                        // POINT 4 IS NOT THIS RULE: it blocks until the keys
                        // have landed IN THE CONTROL, which is a different
                        // thing from the app having answered the
                        // `text_changed` they raised. gtk.rs's arm carries a
                        // private copy of the quiet-wait for its own reason
                        // (grab_focus selects the contents), and this is the
                        // runner's, on every backend.
                        await_quiet();
                        let answered = crate::scene::answers();
                        vtrace::note("type", format_args!("-> stage.type_text {s:?}"));
                        stage.type_text(&s);
                        vtrace::note("type", format_args!("<- stage.type_text {s:?}"));
                        await_answer(answered);
                        None
                    }
                }
            }
            Step::SelectSection(i) => {
                await_quiet();
                let answered = crate::scene::answers();
                stage.select_section(*i);
                await_answer(answered);
                None
            }
            Step::ExpectSections(n) => Some(poll(|| {
                let got = stage.section_count();
                if got == *n {
                    Ok(format!("{n} sections"))
                } else {
                    Err(format!("{got} sections, wanted {n}"))
                }
            })),
            Step::ExpectSection(want) => Some(poll(|| {
                let got = stage.active_section_title();
                if got == *want {
                    Ok(format!("section {want:?}"))
                } else {
                    Err(format!("section {got:?}, wanted {want:?}"))
                }
            })),
            Step::ExpectSectionSymbol(title, want) => Some(poll(|| {
                let got = stage.section_symbol(title);
                if got == *want {
                    // Byte-identical on every backend: the title in its
                    // quoted spelling, then the semantic name.
                    Ok(format!("section {title:?} symbol {want:?}"))
                } else {
                    // The MEASURED answer rides the failure — the only
                    // thing that tells "wrong glyph" from "no glyph at
                    // all" from "no such row yet".
                    Err(format!("section {title:?} symbol {got:?}, wanted {want:?}"))
                }
            })),
            Step::ExpectSectionBadge(title, want) => Some(poll(|| {
                let got = stage.section_badge(title);
                if got == *want {
                    Ok(format!("section {title:?} badge {want}"))
                } else {
                    Err(format!("section {title:?} badge {got}, wanted {want}"))
                }
            })),
            Step::UserFullscreen(window, on) => {
                await_quiet();
                let answered = crate::scene::answers();
                stage.user_fullscreen(window.unwrap_or(0), *on);
                await_answer(answered);
                None
            }
            Step::MovePointer(window, spot) => {
                await_quiet();
                stage.move_pointer(window.unwrap_or(0), *spot);
                None
            }
            Step::ExpectTitlebar(window, want) => {
                let id = window.unwrap_or(0);
                let prefix = match window {
                    Some(n) => format!("window#{n} "),
                    None => String::new(),
                };
                Some(poll(|| match stage.window_titlebar(id) {
                    Some(got) if got == *want => Ok(format!("{prefix}titlebar {}", want.word())),
                    Some(got) => Err(format!("{prefix}titlebar {}, wanted {}", got.word(), want.word())),
                    None => Err(format!("{prefix}titlebar moving, wanted {}", want.word())),
                }))
            }
            Step::CloseWindow(window) => {
                // An action, silent like click: the veto grammar's
                // observable is what the scene does next. The app is
                // asked with `close_requested`, so the rule applies.
                await_quiet();
                let answered = crate::scene::answers();
                stage.close_window(*window);
                await_answer(answered);
                None
            }
            Step::FileDialogGoto(path) => {
                // An action, silent like click: expect_file_dialog is
                // what says whether it landed — EXCEPT for the two scene
                // bugs below, silent everywhere else, each of which cost a
                // debugging session (docs/traps.md).
                let resolved = expand_path(path);
                if resolved.contains('$') {
                    Some(Err(format!(
                        "file_dialog_goto {path}: unexpanded substitution in \
                         {resolved} — only $TMP and $PID exist"
                    )))
                } else if !std::path::Path::new(&resolved).is_dir() {
                    // A picker aimed at a directory that does not exist
                    // does not fail — it silently shows somewhere else,
                    // and the scene then asserts against a directory
                    // nobody chose.
                    Some(Err(format!(
                        "file_dialog_goto {path}: {resolved} does not exist — the \
                         picker would silently fall back to its last-used \
                         location and the scene would compare against that"
                    )))
                } else {
                    // QUIET-WAIT ONLY (tools/check-verbs.py's QUIET_ONLY):
                    // the panel's own navigation asks the guest nothing.
                    await_quiet();
                    vtrace::note(
                        "file_dialog_goto",
                        format_args!("-> stage.goto_directory {resolved} (scene wrote {path})"),
                    );
                    stage.goto_directory(&resolved);
                    // THE AIM BESIDE THE ANSWER, the record
                    // docs/deferred.md's iOS-sheets WATCH entry asked for:
                    // the fifth face of that family was a picker sitting
                    // in the PARENT directory and nothing paired the goto
                    // with the breadcrumb. Read only when recording — it
                    // is one more hop to the UI thread.
                    if vtrace::on() {
                        let breadcrumb = stage.file_dialog_state().map(|(where_, _)| where_);
                        vtrace::note(
                            "file_dialog_goto",
                            format_args!(
                                "<- asked for {resolved}; the picker's breadcrumb right \
                                 after the call reads {breadcrumb:?}"
                            ),
                        );
                    }
                    None
                }
            }
            Step::ClipboardSeed(kind, arg) => {
                // An action, silent like click. Expanded HERE for the
                // Rust backends, exactly as each interpreter expands in
                // its own seed (KayaSwiftUI's kayaClipboardSeed): image
                // and files seeds name the guest's scene files by
                // $TMP/$PID token, and an unexpanded token is a literal
                // path that exists nowhere.
                let resolved = seed_argument(kind, arg);
                if matches!(kind.as_str(), "image" | "files")
                    && !std::path::Path::new(&resolved).exists()
                {
                    // A FILE THAT IS NOT THERE IS NOT A CLIPBOARD
                    // PROBLEM, and the tools do not say so
                    // (docs/traps.md, "`set the clipboard to` reports
                    // success and writes NOTHING"). Said here, at the one
                    // place every backend passes through.
                    Some(Err(format!(
                        "clipboard_seed {kind} {arg}: there is no file at {resolved}"
                    )))
                } else {
                    // QUIET-WAIT ONLY (tools/check-verbs.py's QUIET_ONLY):
                    // the pasteboard is not the app, and nothing answers a
                    // seed.
                    await_quiet();
                    stage.clipboard_seed(kind, &resolved);
                    None
                }
            }
            Step::ExpectClipboard(kind, want) => Some(poll(|| {
                // POLLED like every other observation: the copy went out
                // on the apply pump, so the clipboard changes a moment
                // after the click that asked for it.
                let got = stage.clipboard_read(kind);
                if got == *want {
                    Ok(got)
                } else {
                    Err(format!(
                        "the clipboard's {kind} reads {got:?}, wanted {want:?}"
                    ))
                }
            })),
            Step::FileChoose(name) => {
                // An action, silent like click — EXCEPT that the row must be
                // THERE: a name that matched nothing skips the selection while
                // the press goes ahead, and the chooser completes with
                // whatever was already selected (docs/traps.md, "Pressing Open
                // with nothing selected still returns a file"). Checked here,
                // so no backend checks its own work.
                await_quiet();
                let answered = crate::scene::answers();
                match name {
                    Some(want) => match traced_file_dialog_state("file_choose", &stage) {
                        Some((_, rows)) if rows.iter().any(|r| r == want) => {
                            vtrace::note(
                                "file_choose",
                                format_args!("-> stage.choose_file(Some({want:?}))"),
                            );
                            stage.choose_file(Some(want));
                            vtrace::note("file_choose", format_args!("<- stage.choose_file"));
                            // AND THE DIALOG MUST BE GONE. A press that
                            // lands before the dialog is interactive is
                            // swallowed with no error anywhere, so the leg
                            // fails three steps later on an assertion
                            // about the GUEST. Measured on Windows, where
                            // it passed once and flaked on the next run.
                            match poll_named("file_choose", || match stage.file_dialog_state() {
                                None => Ok(String::new()),
                                Some((_, rows)) => Err(format!(
                                    "file_choose {want:?}: the dialog is still up \
                                     (listing {rows:?}) — the press was swallowed, \
                                     which a backend cannot tell you because \
                                     nothing returns an error for it"
                                )),
                            }) {
                                Ok(_) => {
                                    await_answer(answered);
                                    None
                                }
                                Err(why) => Some(Err(why)),
                            }
                        }
                        Some((_, rows)) => {
                            // DISMISS IT ANYWAY: refusing alone leaves
                            // the picker up, the next show trips the
                            // one-per-process guard, and the abort takes
                            // the failure list with it, so the run dies
                            // naming the wrong cause.
                            vtrace::note(
                                "file_choose",
                                format_args!(
                                    "-> stage.choose_file(None) (cancelling: {want:?} is \
                                     not among {rows:?})"
                                ),
                            );
                            stage.choose_file(None);
                            Some(Err(format!(
                                "file_choose {want:?}: the dialog lists {rows:?} — \
                                 selecting nothing and pressing Open anyway returns \
                                 a file, so this would pick the wrong one silently"
                            )))
                        }
                        None => Some(Err(format!(
                            "file_choose {want:?}: no file dialog is live"
                        ))),
                    },
                    None => {
                        vtrace::note("file_choose", format_args!("-> stage.choose_file(None)"));
                        stage.choose_file(None);
                        vtrace::note("file_choose", format_args!("<- stage.choose_file"));
                        // Cancel has the same postcondition: the dialog
                        // is gone, or the press did not take.
                        match poll_named("file_choose", || match stage.file_dialog_state() {
                            None => Ok(String::new()),
                            Some((_, rows)) => Err(format!(
                                "file_choose cancel: the dialog is still up \
                                 (listing {rows:?}) — the press was swallowed"
                            )),
                        }) {
                            Ok(_) => {
                                await_answer(answered);
                                None
                            }
                            Err(why) => Some(Err(why)),
                        }
                    }
                }
            }
            Step::FileDialogName(name) => {
                // An action, silent like click — EXCEPT that the dialog
                // must BE there: typing into a panel that has not
                // presented yet does nothing at all, and the leg would
                // then save under the SUGGESTED name with every byte
                // assertion still passing. The file_choose rule, one
                // dialog over.
                match traced_save_dialog_state("file_dialog_name", &stage) {
                    // THE NAME THE PANEL ALREADY CARRIED is what tells
                    // "we set it and it took" from "we set it and the
                    // panel saved under its suggestion".
                    Some((dir, was)) => {
                        vtrace::note(
                            "file_dialog_name",
                            format_args!(
                                "-> stage.set_save_name {name:?} (the panel at {dir:?} \
                                 already names {was:?})"
                            ),
                        );
                        // QUIET-WAIT ONLY (tools/check-verbs.py's
                        // QUIET_ONLY): the panel's name field is not the
                        // app, and nothing answers the typing.
                        await_quiet();
                        stage.set_save_name(name);
                        vtrace::note("file_dialog_name", format_args!("<- stage.set_save_name"));
                        None
                    }
                    None => Some(Err(format!(
                        "file_dialog_name {name:?}: no save dialog is live"
                    ))),
                }
            }
            Step::FileSave(save) => {
                // The picker's postcondition, verbatim: a press that
                // lands before the dialog is interactive is swallowed with
                // no error anywhere, and the leg then fails three steps
                // later on an assertion about the GUEST.
                if traced_save_dialog_state("file_save", &stage).is_none() {
                    Some(Err("file_save: no save dialog is live".to_string()))
                } else {
                    await_quiet();
                    let answered = crate::scene::answers();
                    vtrace::note("file_save", format_args!("-> stage.confirm_save({save})"));
                    stage.confirm_save(*save);
                    vtrace::note("file_save", format_args!("<- stage.confirm_save"));
                    match poll_named("file_save", || match stage.save_dialog_state() {
                        None => Ok(String::new()),
                        Some((_, name)) => Err(format!(
                            "file_save: the dialog is still up (naming {name:?}) — the \
                             press was swallowed, which a backend cannot tell you \
                             because nothing returns an error for it"
                        )),
                    }) {
                        Ok(_) => {
                            await_answer(answered);
                            None
                        }
                        Err(why) => Some(Err(why)),
                    }
                }
            }
            Step::ExpectSaveDialog(dir, name) => {
                Some(poll(|| match stage.save_dialog_state() {
                    Some((where_, got)) => {
                        // Expanded like the picker's: an unexpanded
                        // expectation reads as a broken dialog rather than
                        // a broken script.
                        let dir = expand_path(dir);
                        if dir.contains('$') {
                            return Err(format!(
                                "expect_save_dialog {dir}: unexpanded substitution — \
                                 only $TMP and $PID exist"
                            ));
                        }
                        if !where_.ends_with(dir.as_str()) {
                            return Err(format!("save dialog showing {where_:?}, wanted {dir:?}"));
                        }
                        if &got != name {
                            return Err(format!(
                                "save dialog names {got:?}, wanted {name:?}"
                            ));
                        }
                        Ok(format!("save dialog {dir:?} {name:?}"))
                    }
                    None => Err("no save dialog live".to_string()),
                }))
            }
            Step::ExpectFileDialog(dir, names) => Some(poll(|| match stage.file_dialog_state() {
                Some((where_, rows)) => {
                    let Some(dir) = dir else {
                        return Ok("file dialog live".to_string());
                    };
                    // Expanded like the goto's argument, so a scene names
                    // the same directory both places and the pid stays out
                    // of the script.
                    let dir = expand_path(dir);
                    // A LEFTOVER $ means the expansion did not happen,
                    // which is the WORST shape of this bug: the picker is
                    // aimed correctly, shows the right directory, and the
                    // comparison fails against a literal "$PID" — which
                    // reads as a broken picker.
                    if dir.contains('$') {
                        return Err(format!(
                            "expect_file_dialog {dir}: unexpanded substitution — \
                             only $TMP and $PID exist"
                        ));
                    }
                    if !where_.ends_with(dir.as_str()) {
                        return Err(format!("file dialog showing {where_:?}, wanted {dir:?}"));
                    }
                    if let Some(missing) = names.iter().find(|n| !rows.contains(n)) {
                        return Err(format!(
                            "file dialog list has {rows:?}, missing {missing:?}"
                        ));
                    }
                    Ok(format!("file dialog {dir:?} {names:?}"))
                }
                None => Err("no file dialog live".to_string()),
            })),
            Step::ExpectNotification(id, want) => Some(poll(|| {
                match stage.notification_title(*id) {
                    Some(got) if got == *want => Ok(format!("notification {id} {want:?}")),
                    Some(got) => Err(format!("notification {id} {got:?}, wanted {want:?}")),
                    None => Err(format!(
                        "the platform holds no delivered notification {id}, wanted {want:?}"
                    )),
                }
            })),
            Step::ExpectNoNotification(id) => Some(poll(|| {
                match stage.notification_title(*id) {
                    None => Ok(format!("no notification {id}")),
                    Some(got) => Err(format!(
                        "the platform still holds notification {id} {got:?}, wanted none"
                    )),
                }
            })),
            Step::PickEmoji(emoji) => {
                await_quiet();
                let answered = crate::scene::answers();
                match stage.pick_emoji(emoji) {
                    Ok(()) => {
                        await_answer(answered);
                        None
                    }
                    Err(why) => Some(Err(format!("pick_emoji {emoji:?}: {why}"))),
                }
            }
            Step::ExpectImageSize(t, want) => Some(poll(|| {
                if t.kind != TargetKind::Image {
                    return Err(format!("expect_image_size reads images, not {t:?}"));
                }
                let got = stage.image_drawn(*t);
                if got == *want {
                    Ok(format!("drawn {got}"))
                } else {
                    Err(format!("{t:?} is drawn {got}, wanted {want}"))
                }
            })),
            Step::ExpectImagePhase(t, want) => Some(poll(|| {
                if t.kind != TargetKind::Image {
                    return Err(format!("expect_image_phase reads images, not {t:?}"));
                }
                let got = stage.image_phase(*t);
                if got == *want {
                    Ok(format!("phase {got}"))
                } else {
                    Err(format!("{t:?} drew {got}, wanted {want}"))
                }
            })),
            Step::CopyAsset(name, path) => Some(crate::assets::copy_asset(name, &expand_path(path))),
            Step::ExpectCapture(index, want) => Some(poll(|| crate::capture::expect(*index as usize, want))),
            Step::ExpectVoice(index, want) => Some(poll(|| crate::farend::expect(*index as usize, want))),
            Step::AnswerPermission(kind, answer) => Some(
                crate::capture::answer_permission(*kind, *answer)
                    .map(|()| format!("answer_permission {} {}", kind.name(), answer.name())),
            ),
            Step::ExpectVideoInk(t, want) if want == VIDEO_INK_NONE => Some(poll(|| {
                let got = stage.video_ink(*t);
                let ground = stage.video_ground(*t);
                let tolerance = stage.video_ink_tolerance();
                if video_ink_within(&got, &ground, tolerance) {
                    Ok(format!("video ink {want}"))
                } else {
                    Err(format!(
                        "video ink {got} with the ground beside it {ground}, wanted {want} within {tolerance} per channel"
                    ))
                }
            })),
            Step::ExpectVideoInk(t, want) => Some(poll(|| {
                let got = stage.video_ink(*t);
                let tolerance = stage.video_ink_tolerance();
                if video_ink_within(&got, want, tolerance) {
                    Ok(format!("video ink {want}"))
                } else {
                    Err(format!("video ink {got}, wanted {want} within {tolerance} per channel"))
                }
            })),
            Step::ExpectVideoBox(t, VideoBox::Ratio(w, h)) => Some(poll(|| {
                let got = stage.video_box(*t);
                if video_box_shaped(&got, (*w, *h)) {
                    Ok(format!("video box {w}:{h}"))
                } else {
                    Err(format!("video box {got}, wanted {w}:{h} with its height within one unit"))
                }
            })),
            Step::ExpectVideoBox(t, VideoBox::Size(w, h)) => Some(poll(|| {
                let got = stage.video_box(*t);
                if video_box_sized(&got, (*w, *h)) {
                    Ok(format!("video box {w}x{h}"))
                } else {
                    Err(format!("video box {got}, wanted {w}x{h} with each side within one unit"))
                }
            })),
            Step::ExpectVideoCorner(t, want) if want == VIDEO_CORNER_BARS => Some(poll(|| {
                let corner = stage.video_corner(*t);
                let centre = stage.video_ink(*t);
                let tolerance = stage.video_ink_tolerance();
                let hex = |s: &str| video_ink_within(s, s, 0);
                if hex(&corner) && hex(&centre) && !video_ink_within(&corner, &centre, tolerance) {
                    Ok(format!("video corner {want}"))
                } else {
                    Err(format!(
                        "video corner {corner} with the centre {centre}, wanted {want}: the corner off the centre's \
                         reading by more than {tolerance} per channel"
                    ))
                }
            })),
            Step::ExpectVideoCorner(t, want) => Some(poll(|| {
                let got = stage.video_corner(*t);
                let tolerance = stage.video_ink_tolerance();
                if video_ink_within(&got, want, tolerance) {
                    Ok(format!("video corner {want}"))
                } else {
                    Err(format!("video corner {got}, wanted {want} within {tolerance} per channel"))
                }
            })),
            Step::ExpectCaption(t, want) => Some(poll(|| {
                let got = stage.caption(*t);
                if got == *want {
                    Ok(format!("caption {want:?}"))
                } else {
                    Err(format!("caption {got:?}, wanted {want:?}"))
                }
            })),
            Step::AxAction(t, name) => {
                await_quiet();
                let answered = crate::scene::answers();
                let done = stage.ax_action(*t, name);
                if done.is_ok() {
                    await_answer(answered);
                }
                done.err().map(Err)
            }
            Step::SessionSend(action) => {
                await_quiet();
                let answered = crate::scene::answers();
                let sent = poll(|| stage.session_send(action).map(|()| format!("sent {action}")));
                if sent.is_ok() {
                    await_answer(answered);
                    None
                } else {
                    Some(sent)
                }
            }
            Step::ExpectNowPlaying(title, state) => Some(poll(|| {
                let got = stage.now_playing();
                let want = format!("{title:?} {state}");
                if got == want {
                    Ok(format!("now playing {want}"))
                } else {
                    Err(format!("now playing {got}, wanted {want}"))
                }
            })),
            Step::ExpectNowPlayingArt(want) => Some(poll(|| {
                let got = stage.now_playing_art();
                let read = got.split_whitespace().next().unwrap_or_default();
                if (want == "none" && read == "none")
                    || (want != "none" && video_ink_within(read, want, NOW_PLAYING_ART_TOLERANCE))
                {
                    Ok(format!("now playing art {want}"))
                } else {
                    Err(format!("now playing art {got}, wanted {want}"))
                }
            })),
            Step::ExpectNowPlayingApp(want) => Some(poll(|| {
                let got = stage.now_playing_app();
                if got == *want {
                    Ok(format!("now playing app {want:?}"))
                } else {
                    Err(format!("now playing app {got:?}, wanted {want:?}"))
                }
            })),
            Step::ExpectDisplayAwake(want) => Some(poll(|| {
                let got = stage.display_awake();
                if got == *want {
                    Ok(format!("display awake {got}"))
                } else {
                    Err(format!("display awake {got}, wanted {want}"))
                }
            })),
            Step::ExpectPlayerOpen(n, want) => Some(poll(|| match stage.player_open(*n) {
                Ok(got) if got == *want => Ok(format!("player {n} open {got}")),
                Ok(got) => Err(format!("player {n} open {got}, wanted {want}")),
                Err(why) => Err(format!("player {n}: {why}")),
            })),
            // Polled like every other read: the non-client icon region is
            // published after the title bar lays out, and a one-shot read 50 ms
            // into the leg found it empty under a matrix (docs/deferred.md, the
            // identity caption mark read before its region).
            Step::ExpectCaptionMenu => Some(poll(|| stage.caption_menu())),
            Step::ExpectBadge(want) => Some(poll(|| {
                let got = stage.badge();
                if got == *want {
                    Ok(format!("badge {want:?}"))
                } else {
                    Err(format!("the platform shows badge {got:?}, wanted {want:?}"))
                }
            })),
            Step::NotificationActivate(id) => {
                // An action, silent like click: the observable is the
                // guest's reaction to the result — the notification_result
                // occurrence and the transaction the guest writes from it.
                await_quiet();
                let answered = crate::scene::answers();
                stage.activate_notification(*id);
                await_answer(answered);
                None
            }
            Step::NotificationReply(id, text) => {
                await_quiet();
                let answered = crate::scene::answers();
                let why = stage.reply_notification(*id, text);
                if why.is_empty() {
                    await_answer(answered);
                    None
                } else {
                    Some(Err(format!("notification_reply {id}: {why}")))
                }
            }
            Step::OpenLink(url) => {
                await_quiet();
                let answered = crate::scene::answers();
                vtrace::note("open_link", format_args!("-> stage.open_link {url}"));
                stage.open_link(url);
                vtrace::note("open_link", format_args!("<- stage.open_link {url}"));
                await_answer(answered);
                None
            }
            // Answered above, before the dispatch: this arm cannot run.
            Step::Relaunch(..) => None,
            // THE PLATFORM'S OWN STORE, READ FRESH (docs/tasks-s4-plan.md
            // §4): crate::prefs::read_back re-reads the key file / re-opens
            // the suite, so a backend that answered out of the core's cache
            // would be reporting kaya's memory of its own write.
            Step::ExpectPref(key, want) => Some(poll(|| {
                match crate::prefs::read_back(key) {
                    Some(value) if value.display() == *want => {
                        Ok(format!("pref {key} {want:?}"))
                    }
                    Some(value) => Err(format!(
                        "pref {key} {:?}, wanted {want:?}",
                        value.display()
                    )),
                    None => Err(format!("pref {key} absent, wanted {want:?}")),
                }
            })),
            Step::ExpectRestored(want) => Some(poll(|| {
                let got = crate::session::restored().as_str();
                if got == want {
                    Ok(format!("restored {got}"))
                } else {
                    Err(format!("restored {got}, wanted {want}"))
                }
            })),
            Step::ExpectNoPref(key) => Some(poll(|| match crate::prefs::read_back(key) {
                None => Ok(format!("pref {key} absent")),
                Some(value) => Err(format!(
                    "pref {key} {:?}, wanted absent",
                    value.display()
                )),
            })),
            Step::AlertChoose(choice) => {
                // An action, silent like click: the observable is the
                // guest's reaction to the result — the alert_result
                // occurrence and the transaction the guest writes from it.
                await_quiet();
                let answered = crate::scene::answers();
                stage.choose_alert(*choice);
                await_answer(answered);
                None
            }
            Step::Back(window) => {
                // An action, silent like click: the observable is
                // whether the stack popped (expect_entries) or the
                // guest's back_requested reaction.
                await_quiet();
                let look = stage.back_look(window.unwrap_or(0));
                if look.is_empty() {
                    let answered = crate::scene::answers();
                    stage.back(window.unwrap_or(0));
                    await_answer(answered);
                    None
                } else {
                    Some(Err(format!("back: {look}")))
                }
            }
            Step::DismissSheet => {
                // The cancel path, an action: the observable is whether the
                // sheet went (expect_sheets) or the app's dismiss_requested.
                await_quiet();
                let answered = crate::scene::answers();
                stage.dismiss_sheet();
                await_answer(answered);
                None
            }
            Step::SelectDocument(_)
            | Step::CloseDocument(_)
            | Step::NewDocument
            | Step::MoveToNewWindow(_)
            | Step::CloseNativeWindow => {
                await_quiet();
                let answered = crate::scene::answers();
                let done = match step {
                    Step::SelectDocument(title) => stage.select_document(title),
                    Step::CloseDocument(title) => stage.close_document(title),
                    Step::NewDocument => stage.new_document(),
                    Step::MoveToNewWindow(title) => stage.move_to_new_window(title),
                    _ => stage.close_native_window(),
                };
                match done {
                    Ok(()) => {
                        await_answer(answered);
                        None
                    }
                    Err(why) => Some(Err(why)),
                }
            }
            Step::ScrollKeyboardBar(end) => {
                await_quiet();
                stage.scroll_keyboard_bar(*end).err().map(|why| Err(format!("scroll_keyboard_bar: {why}")))
            }
            Step::KeyboardBarPress(label) => {
                await_quiet();
                let answered = crate::scene::answers();
                if stage.keyboard_bar_press(label) {
                    await_answer(answered);
                    None
                } else {
                    Some(Err(format!(
                        "keyboard_bar_press: no button {label:?} on the keyboard bar; the bar reads {}",
                        stage.keyboard_bar().unwrap_or_else(|why| why)
                    )))
                }
            }
            Step::ToastAction | Step::ToastClose => {
                await_quiet();
                let answered = crate::scene::answers();
                let (verb, pressed) = match step {
                    Step::ToastAction => ("toast_action", stage.toast_action()),
                    _ => ("toast_close", stage.toast_close()),
                };
                if pressed {
                    await_answer(answered);
                    None
                } else {
                    Some(Err(format!("{verb}: no toast button on screen to press")))
                }
            }
            Step::ScrollEnd(t) => {
                // A SCROLL CONTAINER OR A TABLE (docs/tables-plan.md,
                // ruled 2026-08-29): on a table these three read the
                // COLUMNS' axis, so the target's kind decides the axis and
                // no verb needs an axis word.
                if !matches!(t.kind, TargetKind::Scroll | TargetKind::Column) {
                    Some(Err(format!("{t:?} is neither a scroll target nor a table")))
                } else {
                    // An action, silent like click: expect_at_end is
                    // the observable.
                    //
                    // QUIET-WAIT ONLY (tools/check-verbs.py's
                    // QUIET_ONLY): a scroll asks the guest NOTHING —
                    // there is no scroll occurrence in the spec, and the
                    // row window a virtualized table reports is a
                    // BACKEND-ORIGINATED report whose ops never go
                    // through Scene::apply. So there is no answer to
                    // wait for, and the wait before is the half that
                    // works: the previous step's answer has to be on the
                    // widgets before the container is driven to its end.
                    await_quiet();
                    stage.scroll_end(*t);
                    None
                }
            }
            Step::Choose(t, index) => {
                if !matches!(t.kind, TargetKind::Select | TargetKind::Radio | TargetKind::Segmented) {
                    Some(Err(format!("{t:?} is not a choice (select/radio/segmented) target")))
                } else {
                    // An action, silent like click: `expect select#N`
                    // and the guest's value_changed reaction are the
                    // observables.
                    await_quiet();
                    let answered = crate::scene::answers();
                    stage.choose(*t, *index);
                    await_answer(answered);
                    None
                }
            }
            Step::ExpectSegments(t, want) => Some(poll(|| {
                let got = stage.segments(*t);
                if got == *want {
                    Ok(format!("segments {want:?}"))
                } else {
                    Err(format!("segments {got:?}, wanted {want:?}"))
                }
            })),
            Step::ExpectExpanded(t, want) => Some(poll(|| expanded_reading(stage.expanded(*t), *want))),
            Step::ExpectKeyboard(want) => Some(poll(|| match stage.keyboard() {
                Err(why) => Err(why),
                Ok(got) if got == *want => Ok(format!("keyboard {}", if got { "on" } else { "off" })),
                Ok(got) => Err(format!(
                    "keyboard {}, wanted {}",
                    if got { "on" } else { "off" },
                    if *want { "on" } else { "off" }
                )),
            })),
            Step::ExpectKeyboardBarFade(want) => Some(poll(|| {
                let read = stage.keyboard_bar_fade().map_err(|why| format!("keyboard bar fade: {why}"))?;
                fade_verdict(&read, *want)
            })),
            Step::ExpectKeyboardBar(want) => Some(poll(|| match stage.keyboard_bar() {
                Err(why) => Err(why),
                Ok(got) if got == *want => Ok(format!("keyboard bar {got}")),
                Ok(got) => Err(format!("keyboard bar {got}, wanted {want}")),
            })),
            Step::ExpectSafe(t, want) => Some(poll(|| match stage.safe(*t) {
                Err(why) => Err(why),
                Ok(got) if got == *want => Ok(format!("{} {}", target_spec(t), got.word())),
                Ok(got) => Err(format!("{} reads {}, wanted {}", target_spec(t), got.word(), want.word())),
            })),
            Step::ExpectInsets(want) => Some(poll(|| match stage.insets() {
                Err(why) => Err(why),
                Ok((top, bottom)) if format!("{top}/{bottom}") == *want => Ok(format!("insets \"{want}\"")),
                Ok((top, bottom)) => Err(format!("insets \"{top}/{bottom}\", wanted \"{want}\"")),
            })),
            Step::ExpectGroundReach(t, want) => Some(poll(|| {
                word_reading(&stage.ground_reach(*t), want, || format!("{} ground_reach", target_spec(t)))
            })),
            Step::ExpectSystemBars(want) => Some(poll(|| match stage.system_bars() {
                Err(why) => Err(why),
                Ok(got) if got == *want => Ok(format!("system bars \"{want}\"")),
                Ok(got) => Err(format!("system bars \"{got}\", wanted \"{want}\"")),
            })),
            Step::ExpectOutOfReach(t) => Some(poll(|| match stage.collapsed_ancestor(*t) {
                Some(i) => Ok(format!("out of reach inside expander#{i}")),
                None => Err(WITHIN_REACH.to_owned()),
            })),
            Step::ExpectSymbol(t, want) => Some(poll(|| {
                let got = stage.button_symbol(*t);
                if got == *want {
                    Ok(format!("symbol {want:?}"))
                } else {
                    Err(format!("symbol {got:?}, wanted {want:?}"))
                }
            })),
            Step::ExpectSegmentSymbol(t, index, want) => Some(poll(|| {
                let got = stage.segment_symbol(*t, *index);
                if got == *want {
                    Ok(format!("segment {index} symbol {want:?}"))
                } else {
                    Err(format!("segment {index} symbol {got:?}, wanted {want:?}"))
                }
            })),
            Step::Expect(t, want) => Some(match t.kind {
                // The target kind picks the observation, and nothing else
                // reads at all: routing another kind to read_label would
                // index the LABELS registry with a foreign target and
                // silently read a different widget.
                TargetKind::Entry
                | TargetKind::Textarea
                | TargetKind::Search
                | TargetKind::NumberField
                | TargetKind::Image
                | TargetKind::Label
                | TargetKind::Progress
                | TargetKind::Select
                | TargetKind::Radio
                | TargetKind::Segmented
                | TargetKind::Expander => poll(|| {
                    let got = match t.kind {
                        TargetKind::Entry
                        | TargetKind::Textarea
                        | TargetKind::Search
                        | TargetKind::NumberField => stage.read_text(*t),
                        TargetKind::Image => stage.image_size(*t),
                        // An expander's header text (docs/expander-plan.md K15).
                        TargetKind::Label | TargetKind::Expander => stage.read_label(*t),
                        TargetKind::Progress => stage.progress_state(*t),
                        TargetKind::Select | TargetKind::Radio | TargetKind::Segmented => {
                            stage.selected_label(*t)
                        }
                        _ => unreachable!(),
                    };
                    let want = expand_template(&stage, want)?;
                    if got == want {
                        Ok(got)
                    } else {
                        Err(format!("{t:?} reads {got:?}, wanted {want:?}"))
                    }
                }),
                other => Err(format!(
                    "expect reads labels, entries, images, progress and selects — not {other:?}"
                )),
            }),
            Step::ExpectOrder(t, want) => {
                // Container verbs take container targets and nothing
                // else — resolving a label target against a container
                // registry (or vice versa) would silently read a DIFFERENT
                // widget, the false-verdict class.
                if !matches!(t.kind, TargetKind::Column | TargetKind::Row) {
                    Some(Err(format!("{t:?} is not a container target")))
                } else {
                    Some(poll(|| {
                        let got = stage.child_texts(*t);
                        if got == *want {
                            Ok(got)
                        } else {
                            Err(format!("{t:?} ordered {got:?}, wanted {want:?}"))
                        }
                    }))
                }
            }
            Step::ExpectColumns(t, want) => {
                if !matches!(t.kind, TargetKind::Column) {
                    Some(Err(format!("{t:?} is not a table container target")))
                } else {
                    Some(poll(|| {
                        let got = stage.columns_presented(*t);
                        if got == *want {
                            Ok(got)
                        } else {
                            Err(format!("{t:?} presents {got:?}, wanted {want:?}"))
                        }
                    }))
                }
            }
            Step::ExpectRows(t, want) => {
                if !matches!(t.kind, TargetKind::Column) {
                    Some(Err(format!("{t:?} is not a table container target")))
                } else {
                    Some(poll(|| {
                        let got = stage.row_cells(*t);
                        if got == *want {
                            Ok(got)
                        } else {
                            Err(format!("{t:?} rows {got:?}, wanted {want:?}"))
                        }
                    }))
                }
            }
            Step::ExpectColumnEdges(t, want) => {
                if !matches!(t.kind, TargetKind::Column) {
                    Some(Err(format!("{t:?} is not a table container target")))
                } else {
                    Some(poll(|| {
                        let off = stage.column_edges(*t, *want);
                        if off.is_empty() {
                            Ok(format!("{} column edges {want}", target_spec(t)))
                        } else {
                            Err(format!("{} misaligned ({off})", target_spec(t)))
                        }
                    }))
                }
            }
            Step::ExpectHeaderShown(t) => {
                if !matches!(t.kind, TargetKind::Column) {
                    Some(Err(format!("{t:?} is not a table container target")))
                } else {
                    Some(poll(|| {
                        let off = stage.header_shown(*t);
                        if off.is_empty() {
                            Ok(format!("{} header shown", target_spec(t)))
                        } else {
                            Err(format!("{} header hidden ({off})", target_spec(t)))
                        }
                    }))
                }
            }
            Step::ExpectWindow(t, first, total) => {
                if !matches!(t.kind, TargetKind::Column | TargetKind::Row) {
                    Some(Err(format!("{t:?} is not a collection container target")))
                } else {
                    let want = format!("{first} {total}");
                    Some(poll(|| {
                        let got = stage.window_band(*t);
                        if got == want {
                            Ok(format!("{} window {want}", target_spec(t)))
                        } else {
                            Err(format!("{} windows {got:?}, wanted {want:?}", target_spec(t)))
                        }
                    }))
                }
            }
            Step::ScrollToRow(t, key) => {
                // An action, silent like click — the expect_window after
                // it is the observable — but a backend that cannot do it
                // says so HERE, where the sentence still names the verb.
                //
                // QUIET-WAIT ONLY (tools/check-verbs.py's QUIET_ONLY): the
                // row window a virtualized tier reports never goes through
                // Scene::apply, so there is no answer to wait for, while
                // the previous step's answer has to be on the rows before
                // one of them is parked.
                await_quiet();
                let off = stage.scroll_to_row(*t, key);
                if off.is_empty() {
                    None
                } else {
                    Some(Err(format!("scroll_to_row {key:?}: {off}")))
                }
            }
            Step::Drag(source, destination, reorder, across) => {
                // An action; the guest's own writes after `dropped` and
                // `drag_ended` are the observables. A refused drop is not
                // a failure here: the source learns `none` through
                // drag_ended and the scene reads that.
                await_quiet();
                let answered = crate::scene::answers();
                let off = stage.drag(*source, *destination, *reorder, *across);
                if off.is_empty() {
                    await_answer(answered);
                    None
                } else {
                    Some(Err(format!("drag: {off}")))
                }
            }
            Step::ExpectDropAt(t, want) => Some(poll(|| {
                let got = stage.drop_across(*t);
                match drop_across_read(&got) {
                    Some(pct) if pct.abs_diff(*want) <= DROP_ACROSS_TOLERANCE => Ok(format!("drop at {want}%")),
                    _ => Err(format!(
                        "the last drop on {t:?} reads {got}, wanted {want}% across within {DROP_ACROSS_TOLERANCE}"
                    )),
                }
            })),
            Step::DragFile(path, destination) => {
                await_quiet();
                let answered = crate::scene::answers();
                let off = stage.drag_file(&expand_path(path), *destination);
                if off.is_empty() {
                    await_answer(answered);
                    None
                } else {
                    Some(Err(format!("drag_file: {off}")))
                }
            }
            Step::HeaderClick(t, column) => {
                await_quiet();
                let answered = crate::scene::answers();
                stage.header_click(*t, *column);
                await_answer(answered);
                None
            }
            Step::ExpectShares(t, want) => {
                if !matches!(t.kind, TargetKind::Column | TargetKind::Row) {
                    Some(Err(format!("{t:?} is not a container target")))
                } else {
                    Some(poll(|| {
                        let got = stage.child_shares(*t);
                        if got == *want {
                            Ok(got)
                        } else {
                            Err(format!("{t:?} splits {got:?}, wanted {want:?}"))
                        }
                    }))
                }
            }
            Step::ExpectInset { target, units, sides } => Some(poll(|| {
                let (got, subject) = match target {
                    Some(t) => (stage.container_inset(*t), target_spec(t)),
                    None => (stage.inset(), String::new()),
                };
                let want = inset_reading(i64::from(*units), i64::from(sides.unwrap_or(*units)));
                let label = if subject.is_empty() {
                    "inset".to_string()
                } else {
                    format!("inset {subject}")
                };
                if got == want {
                    Ok(format!("{label} {want}"))
                } else {
                    Err(format!("{label} {got}, wanted {want}"))
                }
            })),
            Step::ExpectTypeface(want) => Some(poll(|| {
                let got = stage.typeface();
                if got == *want {
                    Ok(format!("typeface {want}"))
                } else {
                    // THE RESOLVED FAMILY IS THE FAILURE TEXT: it is the
                    // whole diagnosis — "Helvetica" says a CoreText
                    // fallback swallowed the request, the platform's own
                    // default says the presence gate refused it, and the
                    // request echoed back says the read is wired to the
                    // model instead of the views.
                    Err(format!("typeface {got}, wanted {want}"))
                }
            })),
            Step::ExpectAppIcon(want) => Some(poll(|| {
                let got = stage.app_icon();
                if got == *want {
                    Ok(format!("app icon {want}"))
                } else {
                    // WHAT THE PLATFORM IS HOLDING IS THE DIAGNOSIS: four
                    // greys say a monochrome default is being drawn, a
                    // sentence about a class icon says the window never
                    // got one of its own, and the declared colours in a
                    // different order say a lowering flipped an axis.
                    Err(format!("app icon {got}, wanted {want}"))
                }
            })),
            Step::ExpectDrawingHash(target, want) => Some(poll(|| {
                let got = stage.canvas_probe(*target);
                // The probe carries the hash AND the two legible facts;
                // this verb compares the hash and PRINTS THE REST on
                // failure, because a hash alone tells the next reader
                // nothing (invariant 3, §7.1).
                let (hash, measured) = got.split_once(' ').unwrap_or((got.as_str(), ""));
                if hash == want {
                    Ok(format!("drawing hash {want}"))
                } else {
                    Err(format!("drawing hash {hash} ({measured}), wanted {want}"))
                }
            })),
            Step::ExpectDrawing(target, want) => Some(poll(|| {
                let got = stage.canvas_probe(*target);
                let measured = got.split_once(' ').map(|(_, m)| m).unwrap_or("").to_owned();
                if measured == *want {
                    Ok(format!("drawing {want}"))
                } else {
                    Err(format!("drawing {measured}, wanted {want}"))
                }
            })),
            Step::ExpectInk(target, points, want) => Some(poll(|| {
                let got = stage.canvas_ink(*target, points);
                // THE OBSERVATION IS THE WANTED TEXT, not what was read:
                // inside the tolerance the platforms legitimately answer
                // different bytes, and the verdict is byte-compared across
                // all of them (invariant 6).
                if ink_matches(&got, want) {
                    Ok(format!("ink {want}"))
                } else {
                    // WHAT THE SURFACE IS HOLDING IS THE DIAGNOSIS: the
                    // declared colours with two channels swapped say the
                    // blit reached a BGRA object, all-transparent says
                    // nothing arrived, and the colours in the wrong order
                    // say it landed flipped.
                    Err(format!("ink {got} at {points}, wanted {want}"))
                }
            })),
            Step::ExpectRaster(target, want) => Some(poll(|| {
                let got = stage.canvas_raster_shape(*target);
                if got == *want {
                    Ok(format!("raster {want}"))
                } else {
                    // THE THREE NUMBERS ARE THE DIAGNOSIS: "viewbox"
                    // where "track" was wanted is the stretch defect
                    // itself, "no track reported" is a backend that never
                    // sent the geometry, and the `neither` form names all
                    // three sizes.
                    Err(format!("raster {got}, wanted {want}"))
                }
            })),
            Step::Frame(n) => {
                for _ in 0..*n {
                    stage.frame();
                }
                Some(Ok(format!("frame {n}")))
            }
            Step::ExpectRootFills => Some(poll(|| {
                // Empty means fills; anything else is the platform's own
                // description of the hug, for the failure text alone — the
                // pass observation is the byte-identical "root fills".
                let hug = stage.root_fills();
                if hug.is_empty() {
                    Ok("root fills".to_owned())
                } else {
                    Err(format!("root hugs ({hug})"))
                }
            })),
            Step::ExpectTitle(window, want) => {
                // The REAL materialized title (the title bar / task
                // label), never the scene model's copy. The pass
                // observation is byte-identical on every backend; an
                // explicit window target prefixes it.
                let id = window.unwrap_or(0);
                let prefix = match window {
                    Some(n) => format!("window#{n} "),
                    None => String::new(),
                };
                Some(poll(|| {
                    let got = stage.window_title(id);
                    if got == *want {
                        Ok(format!("{prefix}title {want:?}"))
                    } else {
                        Err(format!("{prefix}title {got:?}, wanted {want:?}"))
                    }
                }))
            }
            Step::ExpectSectionsPresentation(window, want) => {
                let id = window.unwrap_or(0);
                let prefix = match window {
                    Some(n) => format!("window#{n} "),
                    None => String::new(),
                };
                Some(poll(|| {
                    let got = stage.sections_presentation(id);
                    if got == *want {
                        Ok(format!("{prefix}sections {want}"))
                    } else {
                        Err(format!("{prefix}sections presentation {got}, wanted {want}"))
                    }
                }))
            }
            Step::ExpectAppearance(want) => Some(poll(|| {
                let got = stage.appearance();
                let (mode, source) = got.split_once(' ').unwrap_or((got.as_str(), ""));
                let hit = if want == "system" { source == "system" } else { mode == want };
                if hit {
                    Ok(format!("appearance {want}"))
                } else {
                    Err(format!("appearance {got}, wanted {want}"))
                }
            })),
            Step::ExpectWindowSize(window, w, h) => {
                // The surface's REAL content extent against the
                // advisory request, within 2 device units.
                let id = window.unwrap_or(0);
                let prefix = match window {
                    Some(n) => format!("window#{n} "),
                    None => String::new(),
                };
                Some(poll(|| {
                    let (gw, gh) = stage.window_content_size(id);
                    if (gw - w).abs() <= 2.0 && (gh - h).abs() <= 2.0 {
                        Ok(format!("{prefix}window {}x{}", *w as i64, *h as i64))
                    } else if !gw.is_finite() || !gh.is_finite() {
                        // NOT A SIZE, AND IT MUST NOT PRINT AS ONE: a backend
                        // that could not read the window answers NaN (GTK and
                        // WinUI both), and `NaN as i64` is 0, so the sentence
                        // would read "window 0x0" and send the reader after a
                        // zero-sized window that does not exist.
                        Err(format!(
                            "{prefix}window size unreadable, wanted {}x{}",
                            *w as i64, *h as i64
                        ))
                    } else {
                        Err(format!(
                            "{prefix}window {}x{}, wanted {}x{}",
                            gw as i64, gh as i64, *w as i64, *h as i64
                        ))
                    }
                }))
            }
            Step::ExpectDirty(window, want) => {
                // The platform's REAL unsaved-work affordance, read where
                // that platform publishes it (Stage::window_dirty carries
                // the table) — never the scene model's copy where chrome
                // exists. The pass observation is byte-identical on every
                // backend; an explicit window target prefixes it.
                let id = window.unwrap_or(0);
                let prefix = match window {
                    Some(n) => format!("window#{n} "),
                    None => String::new(),
                };
                Some(poll(|| {
                    let got = stage.window_dirty(id);
                    if got == *want {
                        Ok(format!("{prefix}dirty {want}"))
                    } else {
                        Err(format!("{prefix}dirty {got}, wanted {want}"))
                    }
                }))
            }
            Step::ExpectFullscreen(window, want) => {
                let id = window.unwrap_or(0);
                let prefix = match window {
                    Some(n) => format!("window#{n} "),
                    None => String::new(),
                };
                let word = |on: bool| if on { "on" } else { "off" };
                Some(poll(|| {
                    let got = stage.window_fullscreen(id);
                    if got == *want {
                        Ok(format!("{prefix}fullscreen {}", word(*want)))
                    } else {
                        Err(format!("{prefix}fullscreen {}, wanted {}", word(got), word(*want)))
                    }
                }))
            }
            Step::ExpectWindows(n) => Some(poll(|| {
                let got = stage.window_count();
                if got == *n {
                    Ok(format!("windows {n}"))
                } else {
                    Err(format!("windows {got}, wanted {n}"))
                }
            })),
            Step::ExpectAlert(window, want) => {
                // The REAL presented title, never the request's copy —
                // a backend that materialized nothing must fail here.
                let id = window.unwrap_or(0);
                let prefix = match window {
                    Some(n) => format!("window#{n} "),
                    None => String::new(),
                };
                Some(poll(|| match stage.alert_title(id) {
                    Some(got) if got == *want => Ok(format!("{prefix}alert {want:?}")),
                    Some(got) => Err(format!("{prefix}alert {got:?}, wanted {want:?}")),
                    None => Err(format!("{prefix}no alert live, wanted {want:?}")),
                }))
            }
            Step::ExpectAlerts(n) => Some(poll(|| {
                let got = stage.alert_count();
                if got == *n {
                    Ok(format!("alerts {n}"))
                } else {
                    Err(format!("alerts {got}, wanted {n}"))
                }
            })),
            Step::ExpectSheets(n) => Some(poll(|| {
                let got = stage.sheet_count();
                if got == *n {
                    Ok(format!("sheets {n}"))
                } else {
                    Err(format!("sheets {got}, wanted {n}"))
                }
            })),
            Step::ExpectTextScale(want) => Some(poll(|| {
                let got = stage.text_scale();
                if (got - want).abs() <= 0.01 {
                    Ok(format!("text scale {want}"))
                } else {
                    Err(format!("text scale {got}, wanted {want}"))
                }
            })),
            Step::ExpectNoClipping => Some(poll(|| {
                let got = stage.clipping();
                if got.is_empty() {
                    Ok("no clipping".to_owned())
                } else {
                    Err(format!("clipped: {got}"))
                }
            })),
            Step::ExpectDirection(want) => Some(poll(|| {
                let got = stage.direction();
                if got == *want {
                    Ok(format!("direction {want}"))
                } else {
                    Err(format!("direction {got}, wanted {want}"))
                }
            })),
            Step::ExpectMirrored(t) => Some(poll(|| {
                let got = stage.mirrored(*t);
                if got.is_empty() {
                    Ok(format!("{t:?} mirrored"))
                } else {
                    Err(format!("{t:?} not mirrored: {got}"))
                }
            })),
            Step::ExpectLocale(want) => Some(poll(|| {
                let got = stage.platform_locale();
                if got.eq_ignore_ascii_case(want) {
                    Ok(format!("locale {want}"))
                } else {
                    Err(format!("locale {got}, wanted {want}"))
                }
            })),
            Step::ExpectHourCycle(want) => Some(poll(|| {
                let got = stage.hour_cycle();
                if got == *want {
                    Ok(format!("hour cycle {want}"))
                } else {
                    Err(format!("hour cycle {got}, wanted {want}"))
                }
            })),
            Step::ExpectScript(t, script) => Some(poll(|| {
                let got = stage.read_label(*t);
                match script_of(&got) {
                    Some(found) if found == script => Ok(format!("{t:?} in {script}")),
                    Some(found) => Err(format!("{t:?} reads {got:?}, whose letters are {found}, wanted {script}")),
                    None => Err(format!("{t:?} reads {got:?}, which has no letters")),
                }
            })),
            Step::ExpectToast(want) => {
                // A toast that times out over the dock reads "no toast" last,
                // so the placement it showed in rides that sentence.
                let mut over_seen: Option<String> = None;
                Some(poll_named("expect_toast", || match stage.toast() {
                    Some((text, action)) => {
                        let got = format!("{text}|{action}");
                        if got != *want {
                            Err(format!("toast {got:?}, wanted {want:?}"))
                        } else if let Some(over) = stage.toast_over_dock() {
                            over_seen = Some(over.clone());
                            Err(format!("toast {want:?} {over}"))
                        } else if let Some(under) = stage.toast_under_sheet() {
                            Err(format!("toast {want:?} {under}"))
                        } else {
                            Ok(format!("toast {want:?}"))
                        }
                    }
                    None => match (&over_seen, stage.toast_under_sheet()) {
                        (Some(over), _) => Err(format!("no toast shown, wanted {want:?}; while it showed it {over}")),
                        (None, Some(under)) => Err(format!("no toast shown, wanted {want:?}; the toast {under}")),
                        (None, None) => Err(format!("no toast shown, wanted {want:?}")),
                    },
                }))
            }
            Step::ExpectNoToast => Some(poll(|| match stage.toast() {
                Some((text, action)) => Err(format!("toast {:?} shown, wanted none", format!("{text}|{action}"))),
                None => Ok("no toast".to_owned()),
            })),
            Step::ExpectToastAnnounced(want) => Some(poll(|| {
                let (text, action) = want.split_once('|').expect("parse holds the bar");
                match stage.toast_announced(text, action) {
                    Ok(()) => Ok(format!("toast announced {want:?}")),
                    Err(heard) => Err(format!("toast {want:?} not announced; heard {heard:?}")),
                }
            })),
            Step::ExpectDocuments(want) => Some(poll(|| match stage.document_titles() {
                Some(got) if got == *want => match stage.document_row() {
                    row if row.is_empty() => Ok(format!("documents {:?}", want.join("|"))),
                    row => Err(format!("documents {:?}, but {row}", want.join("|"))),
                },
                Some(got) => Err(format!("documents {:?}, wanted {:?}", got.join("|"), want.join("|"))),
                None => Err(format!("no window holds documents, wanted {:?}", want.join("|"))),
            })),
            Step::ExpectDocument(want) => Some(poll(|| match stage.active_document() {
                Some(got) if got == *want => Ok(format!("document {want:?}")),
                Some(got) => Err(format!("document {got:?}, wanted {want:?}")),
                None => Err(format!("no active document, wanted {want:?}")),
            })),
            Step::ExpectDocumentDirty(title, want) => Some(poll(|| match stage.document_dirty(title) {
                Ok(got) if got == *want => Ok(format!("document {title:?} dirty {want}")),
                Ok(got) => Err(format!("document {title:?} dirty {got}, wanted {want}")),
                Err(why) => Err(format!("document {title:?}: {why}")),
            })),
            Step::ExpectSheet(want) => Some(poll(|| match stage.sheet_title() {
                Some(got) if got == *want => Ok(format!("sheet {want:?}")),
                Some(got) => Err(format!("sheet {got:?}, wanted {want:?}")),
                None => Err(format!("no sheet live, wanted {want:?}")),
            })),
            Step::ExpectSheetDetent(want) => Some(poll(|| {
                let got = stage.sheet_detent();
                if got == *want {
                    Ok(format!("sheet detent {want}"))
                } else {
                    Err(format!("sheet detent {got}, wanted {want}"))
                }
            })),
            Step::ExpectEntries(window, n) => {
                let id = window.unwrap_or_else(|| stage.active_surface(0));
                let prefix = match window {
                    Some(w) => format!("window#{w} "),
                    None => String::new(),
                };
                Some(poll(|| {
                    let got = stage.entry_count(id);
                    if got == *n {
                        Ok(format!("{prefix}entries {n}"))
                    } else {
                        Err(format!("{prefix}entries {got}, wanted {n}"))
                    }
                }))
            }
            Step::ExpectOverflow(t) => {
                // A SCROLL CONTAINER OR A TABLE (docs/tables-plan.md,
                // ruled 2026-08-29): on a table these three read the
                // COLUMNS' axis, so the target's kind decides the axis and
                // no verb needs an axis word.
                if !matches!(t.kind, TargetKind::Scroll | TargetKind::Column) {
                    Some(Err(format!("{t:?} is neither a scroll target nor a table")))
                } else {
                    Some(poll(|| {
                        let slack = stage.scroll_overflow(*t);
                        if slack.is_empty() {
                            Ok(format!("{} overflows", target_spec(t)))
                        } else {
                            Err(format!("{} fits ({slack})", target_spec(t)))
                        }
                    }))
                }
            }
            Step::ExpectAtEnd(t) => {
                // A SCROLL CONTAINER OR A TABLE (docs/tables-plan.md,
                // ruled 2026-08-29): on a table these three read the
                // COLUMNS' axis, so the target's kind decides the axis and
                // no verb needs an axis word.
                if !matches!(t.kind, TargetKind::Scroll | TargetKind::Column) {
                    Some(Err(format!("{t:?} is neither a scroll target nor a table")))
                } else {
                    Some(poll(|| {
                        let off = stage.scroll_at_end(*t);
                        if off.is_empty() {
                            Ok(format!("{} at end", target_spec(t)))
                        } else {
                            Err(format!("{} short of end ({off})", target_spec(t)))
                        }
                    }))
                }
            }
            Step::ExpectAtStart(t) => Some(poll(|| {
                let off = stage.scroll_at_start(*t);
                if off.is_empty() {
                    Ok(format!("{} at start", target_spec(t)))
                } else {
                    Err(format!("{} not at start ({off})", target_spec(t)))
                }
            })),
            Step::ExpectScrolledTo(t, key) => {
                if !matches!(t.kind, TargetKind::Column | TargetKind::Row) {
                    Some(Err(format!("{t:?} is not a container a For is mounted in")))
                } else {
                    Some(poll(|| {
                        let off = stage.scrolled_to(*t, key);
                        if off.is_empty() {
                            Ok(format!("{} scrolled to {key}", target_spec(t)))
                        } else {
                            Err(format!("{} not scrolled to {key} ({off})", target_spec(t)))
                        }
                    }))
                }
            }
            Step::ExpectFills(t) => {
                // ONE VERB, TWO SUBJECTS: a CONTAINER's children must
                // span its content box, a WIDGET must span the track its
                // container gave it. Separate blind spots — both keep
                // every share exactly right while leaving leftover
                // unconsumed.
                let container = matches!(t.kind, TargetKind::Column | TargetKind::Row);
                Some(poll(|| {
                    let slack = if container {
                        stage.container_fills(*t)
                    } else {
                        stage.widget_fills(*t)
                    };
                    if slack.is_empty() {
                        Ok(format!("{} fills", target_spec(t)))
                    } else if container {
                        Err(format!("{} leaves leftover ({slack})", target_spec(t)))
                    } else {
                        Err(format!("{} is short of its track ({slack})", target_spec(t)))
                    }
                }))
            }
            Step::ExpectBreadth(t) => {
                // The cross-axis twin of expect_fills' widget half: the
                // target's breadth against its container's content box. A
                // nested container is a target too (docs/tasks-plan.md R7):
                // a hugging list hides behind rows that fill it, so the
                // list itself is what the scene has to hold.
                Some(poll(|| {
                    let short = stage.widget_spans_breadth(*t);
                    if short.is_empty() {
                        Ok(format!("{} spans its breadth", target_spec(t)))
                    } else {
                        Err(format!("{} is short of its breadth ({short})", target_spec(t)))
                    }
                }))
            }
            Step::ExpectNotTaller(a, b) => {
                // A ROW WITH LESS IN IT IS NOT TALLER THAN ONE WITH MORE.
                // Every other geometry verb here reads width, so the shape
                // that shipped — a one-line row 14px taller than the same
                // backend's two-line row — passed all of them
                // (docs/deferred.md, 2026-09-24).
                Some(poll(|| {
                    let off = stage.not_taller_than(*a, *b);
                    if off.is_empty() {
                        Ok(format!("{} not taller than {}", target_spec(a), target_spec(b)))
                    } else {
                        Err(format!(
                            "{} is taller than {} ({off})",
                            target_spec(a),
                            target_spec(b)
                        ))
                    }
                }))
            }
            Step::ExpectFill(t, want) => Some(poll(|| {
                let got = stage.fill_tint(*t);
                if got.split(' ').next() == Some(want.as_str()) {
                    Ok(format!("{} filled {want}", target_spec(t)))
                } else {
                    Err(format!("{} reads filled {got}, wanted {want}", target_spec(t)))
                }
            })),
            Step::Hover(t) => {
                await_quiet();
                vtrace::note("hover", format_args!("-> stage.hover {}", target_spec(t)));
                stage.hover(*t);
                vtrace::note("hover", format_args!("<- stage.hover {}", target_spec(t)));
                None
            }
            Step::RestPointer(t) => {
                await_quiet();
                vtrace::note("rest_pointer", format_args!("-> stage.rest_pointer {}", target_spec(t)));
                let rested = stage.rest_pointer(*t);
                vtrace::note("rest_pointer", format_args!("<- stage.rest_pointer {rested:?}"));
                rested.err().map(|why| Err(format!("rest_pointer {}: {why}", target_spec(t))))
            }
            Step::PointerDown(t) => {
                await_quiet();
                vtrace::note("pointer_down", format_args!("-> stage.pointer_down {}", target_spec(t)));
                let held = stage.pointer_down(*t);
                vtrace::note("pointer_down", format_args!("<- stage.pointer_down {held:?}"));
                held.err().map(|why| Err(format!("pointer_down {}: {why}", target_spec(t))))
            }
            Step::ExpectBackHelp(window, want) => Some(poll(|| {
                let got = stage.back_help(window.unwrap_or(0));
                if &got == want {
                    Ok(format!("back help \"{want}\""))
                } else {
                    Err(format!("back help \"{got}\", wanted \"{want}\""))
                }
            })),
            Step::PointerUp => {
                vtrace::note("pointer_up", format_args!("-> stage.pointer_up"));
                let released = stage.pointer_up();
                vtrace::note("pointer_up", format_args!("<- stage.pointer_up {released:?}"));
                released.err().map(|why| Err(format!("pointer_up: {why}")))
            }
            Step::ExpectGround(t, want) => Some(poll(|| {
                word_reading(&stage.ground_read(*t), want, || format!("{} ground", target_spec(t)))
            })),
            Step::ExpectShape(t, want) => Some(poll(|| {
                word_reading(&stage.shape_read(*t), want, || format!("{} shape", target_spec(t)))
            })),
            Step::ExpectTint(t, want) => Some(poll(|| {
                word_reading(&stage.label_tint(*t), want, || format!("{} tint", target_spec(t)))
            })),
            Step::ExpectSelected(t, on) => Some(poll(|| {
                let want = if *on { "on" } else { "off" };
                word_reading(&stage.selected_read(*t), want, || format!("{} selected", target_spec(t)))
            })),
            Step::ExpectChecked(t, on) => Some(poll_named("expect_checked", || {
                let want = if *on { "on" } else { "off" };
                word_reading(&stage.checked_read(*t), want, || format!("{} checked", target_spec(t)))
            })),
            Step::ExpectDock(want) => Some(poll(|| word_reading(&stage.dock_read(), want, || "dock".to_owned()))),
            Step::ExpectDockPlayer(want) => {
                Some(poll(|| word_reading(&stage.dock_player_read(), want, || "dock player".to_owned())))
            }
            Step::ExpectDockLine(want) => Some(poll(|| {
                let got = stage.dock_line_read();
                let first = got.split(' ').next().unwrap_or("");
                let near = match (want.parse::<f64>(), first.parse::<f64>()) {
                    (Ok(w), Ok(g)) => (w - g).abs() <= DOCK_LINE_TOLERANCE,
                    _ => first == want,
                };
                if near {
                    Ok(format!("dock line {want}"))
                } else {
                    Err(format!("dock line reads {got}, wanted {want}"))
                }
            })),
            Step::ExpectDockHeight(want) => Some(poll(|| {
                let got = stage.dock_height_read();
                match got.split(' ').next().unwrap_or("").parse::<f64>() {
                    Ok(h) if (h - want).abs() <= 1.0 => Ok(format!("dock height {want}")),
                    _ => Err(format!("dock height reads {got}, wanted {want}")),
                }
            })),
            Step::ExpectHeightFits(t) => Some(poll(|| {
                let off = stage.height_fits(*t);
                if off.is_empty() {
                    Ok(format!("{} fits its content", target_spec(t)))
                } else {
                    Err(format!("{} spends height its content did not ask for ({off})", target_spec(t)))
                }
            })),
            Step::ExpectNoTarget(kind, id, keys) => {
                let spec = target_spec(&Target { kind: *kind, index: 0, id: Some(id), keys: *keys });
                Some(poll(|| match stage.resolve_id(*kind, id, *keys) {
                    None => Ok(format!("{spec} names no widget")),
                    Some(index) => Err(format!("{spec} still answers (index {index})")),
                }))
            }
            Step::ExpectLines(t, want) => {
                Some(poll(|| {
                    let off = stage.row_lines(*t, *want);
                    if off.is_empty() {
                        Ok(format!("{} lines {want}", target_spec(t)))
                    } else {
                        Err(format!("{} lines off ({off})", target_spec(t)))
                    }
                }))
            }
            Step::ExpectRowInset(t) => Some(poll(|| {
                let off = stage.row_inset(*t);
                if off.is_empty() {
                    Ok(format!("{} row inset", target_spec(t)))
                } else {
                    Err(format!("{} row inset {off}", target_spec(t)))
                }
            })),
            Step::ExpectRowCentered(t) => Some(poll(|| {
                let off = stage.row_centered(*t);
                if off.is_empty() {
                    Ok(format!("{} row centered", target_spec(t)))
                } else {
                    Err(format!("{} row centered {off}", target_spec(t)))
                }
            })),
            Step::ExpectTextAligned(a, b) => Some(poll(|| match (stage.text_left(*a), stage.text_left(*b)) {
                (Ok(x), Ok(y)) if (x - y).abs() <= 1.0 => {
                    Ok(format!("{} and {} text aligned", target_spec(a), target_spec(b)))
                }
                (Ok(x), Ok(y)) => Err(format!(
                    "{} text starts at {}, {} at {}, wanted the same edge",
                    target_spec(a),
                    x.round(),
                    target_spec(b),
                    y.round()
                )),
                (Err(why), _) => Err(format!("{} text unread: {why}", target_spec(a))),
                (_, Err(why)) => Err(format!("{} text unread: {why}", target_spec(b))),
            })),
            Step::ExpectSameWidth(a, b) => Some(poll(|| match (stage.window_frame(*a), stage.window_frame(*b)) {
                (Ok(fa), Ok(fb)) if (fa.2 - fb.2).abs() <= 1.0 => {
                    Ok(format!("{} and {} same width", target_spec(a), target_spec(b)))
                }
                (Ok(fa), Ok(fb)) => Err(format!(
                    "{} {} wide, {} {} wide, wanted the same width",
                    target_spec(a),
                    fa.2.round(),
                    target_spec(b),
                    fb.2.round()
                )),
                (Err(why), _) => Err(format!("{} frame unread: {why}", target_spec(a))),
                (_, Err(why)) => Err(format!("{} frame unread: {why}", target_spec(b))),
            })),
            Step::ExpectSameHeight(a, b) => Some(poll(|| match (stage.window_frame(*a), stage.window_frame(*b)) {
                (Ok(fa), Ok(fb)) if (fa.3 - fb.3).abs() <= 1.0 => {
                    Ok(format!("{} and {} same height", target_spec(a), target_spec(b)))
                }
                (Ok(fa), Ok(fb)) => Err(format!(
                    "{} {} tall, {} {} tall, wanted the same height",
                    target_spec(a),
                    fa.3.round(),
                    target_spec(b),
                    fb.3.round()
                )),
                (Err(why), _) => Err(format!("{} frame unread: {why}", target_spec(a))),
                (_, Err(why)) => Err(format!("{} frame unread: {why}", target_spec(b))),
            })),
            Step::ExpectHugs(t) => {
                // The same read, wanted SHORT: a reader that could not read
                // ("no ...") is a failure on this side too, never a hug.
                Some(poll(|| {
                    let short = stage.widget_spans_breadth(*t);
                    if short.is_empty() {
                        Err(format!("{} spans its breadth, wanted it to hug", target_spec(t)))
                    } else if short.starts_with("no ") {
                        Err(format!("{} cannot be read ({short})", target_spec(t)))
                    } else {
                        Ok(format!("{} hugs", target_spec(t)))
                    }
                }))
            }
            Step::ExpectAxis(t, want) => {
                if !matches!(t.kind, TargetKind::Column | TargetKind::Row | TargetKind::Slider) {
                    Some(Err(format!("{t:?} is not a container target")))
                } else {
                    Some(poll(|| {
                        let got = stage.container_axis(*t);
                        if got == *want {
                            Ok(format!("{} axis {got}", target_spec(t)))
                        } else {
                            Err(format!(
                                "{} axis {got:?}, wanted {want:?}",
                                target_spec(t)
                            ))
                        }
                    }))
                }
            }
            Step::ExpectFolded(child, table) => {
                Some(poll(|| {
                    let got = stage.fold_state(*child, *table);
                    match table {
                        Some(table) => {
                            if got == "folded" {
                                Ok(format!(
                                    "{} folded into {}",
                                    target_spec(child),
                                    target_spec(table)
                                ))
                            } else {
                                Err(format!(
                                    "{} fold reads {got:?}, wanted it folded into {}",
                                    target_spec(child),
                                    target_spec(table)
                                ))
                            }
                        }
                        None => {
                            if got == "not folded" {
                                Ok(format!("{} not folded", target_spec(child)))
                            } else {
                                Err(format!(
                                    "{} fold reads {got:?}, wanted it not folded",
                                    target_spec(child)
                                ))
                            }
                        }
                    }
                }))
            }
            Step::ExpectAligned(t, want) => {
                if !matches!(t.kind, TargetKind::Column | TargetKind::Row) {
                    Some(Err(format!("{t:?} is not a container target")))
                } else {
                    Some(poll(|| {
                        let got = stage.cross_mode(*t);
                        if got == *want {
                            Ok(format!("{} aligns {got}", target_spec(t)))
                        } else {
                            Err(format!(
                                "{} aligns {got:?}, wanted {want:?}",
                                target_spec(t)
                            ))
                        }
                    }))
                }
            }
            Step::ExpectGroundColor(t, light, dark) => Some(poll(|| {
                let spec = format!("light {light:06X} dark {dark:06X}");
                match stage.ground_top(*t) {
                    Ok((got, is_dark)) => {
                        let want = if is_dark { *dark } else { *light };
                        let near = (0..3).all(|k| {
                            let (a, b) = ((got >> (8 * k)) & 0xFF, (want >> (8 * k)) & 0xFF);
                            a.abs_diff(b) <= GROUND_COLOR_TOLERANCE
                        });
                        let mode = if is_dark { "dark" } else { "light" };
                        if near {
                            Ok(format!("{} ground color {spec:?}", target_spec(t)))
                        } else {
                            Err(format!("{} ground top {got:06X} in the {mode}, wanted {want:06X}", target_spec(t)))
                        }
                    }
                    Err(why) => Err(format!("{} ground top unread: {why}", target_spec(t))),
                }
            })),
            Step::ExpectGroundFade(t) => Some(poll(|| match stage.ground_fade(*t) {
                Ok((last, under, is_dark)) => {
                    let meets = (0..3).all(|k| {
                        let (a, b) = ((last >> (8 * k)) & 0xFF, (under >> (8 * k)) & 0xFF);
                        a.abs_diff(b) <= GROUND_FADE_TOLERANCE
                    });
                    if meets {
                        Ok(format!("{} ground fades into the page", target_spec(t)))
                    } else {
                        let mode = if is_dark { "dark" } else { "light" };
                        Err(format!(
                            "{} ground ends at {last:06X} on its last row over the page's {under:06X} under it in the {mode}",
                            target_spec(t)
                        ))
                    }
                }
                Err(why) => Err(format!("{} ground fade unread: {why}", target_spec(t))),
            })),
            Step::ExpectCorner(t, capsule) => Some(poll(|| match stage.corner(*t) {
                Ok((radius, height, card)) => {
                    let got = corner_is_capsule(radius, height, card);
                    let name = |c: bool| if c { "capsule" } else { "card" };
                    if got == *capsule {
                        Ok(format!("{} corner {}", target_spec(t), name(got)))
                    } else {
                        Err(format!(
                            "{} is drawn as a {}: radius {radius:.1} of height {height:.1} (a capsule's {:.1}, the card's {card:.1}), wanted a {}",
                            target_spec(t),
                            name(got),
                            height / 2.0,
                            name(*capsule)
                        ))
                    }
                }
                Err(why) => Err(format!("{} corner unread: {why}", target_spec(t))),
            })),
            Step::ExpectFillColor(t, fill, white) => Some(poll(|| {
                match stage.fill_color(*t) {
                    Ok((got, ink)) => {
                        let near = (0..3).all(|k| {
                            let (a, b) = ((got >> (8 * k)) & 0xFF, (fill >> (8 * k)) & 0xFF);
                            a.abs_diff(b) <= GROUND_COLOR_TOLERANCE
                        });
                        let got_text = if ink_is_light(ink) { "white" } else { "black" };
                        let Some(white) = white else {
                            return if near {
                                Ok(format!("{} fill color \"{fill:06X}\"", target_spec(t)))
                            } else {
                                Err(format!("{} reads fill {got:06X}, wanted {fill:06X}", target_spec(t)))
                            };
                        };
                        let want_text = if *white { "white" } else { "black" };
                        if near && got_text == want_text {
                            Ok(format!("{} fill color \"{fill:06X} on {want_text}\"", target_spec(t)))
                        } else {
                            Err(format!(
                                "{} reads fill {got:06X} on {got_text} (ink {ink:06X}), wanted {fill:06X} on {want_text}",
                                target_spec(t)
                            ))
                        }
                    }
                    Err(why) => Err(format!("{} fill unread: {why}", target_spec(t))),
                }
            })),
            Step::ExpectNoOverlap => Some(poll(|| {
                let frames = stage.laid_out_frames();
                match first_overlap(&frames, 1.0) {
                    None => Ok(format!("no overlap ({} measured)", frames.len())),
                    Some(why) => Err(format!("overlap: {why}")),
                }
            })),
            Step::ExpectGap(a, b, want) => Some(poll(|| match (stage.window_frame(*a), stage.window_frame(*b)) {
                (Ok(fa), Ok(fb)) => {
                    let gap = fb.1 - (fa.1 + fa.3);
                    if (gap - want).abs() <= 1.0 {
                        Ok(format!("{} to {} gap {want}", target_spec(a), target_spec(b)))
                    } else {
                        Err(format!(
                            "{} to {} gap {}, wanted {want} ({} ends at {}, {} starts at {})",
                            target_spec(a),
                            target_spec(b),
                            gap.round(),
                            target_spec(a),
                            (fa.1 + fa.3).round(),
                            target_spec(b),
                            fb.1.round()
                        ))
                    }
                }
                (Err(why), _) => Err(format!("{} frame unread: {why}", target_spec(a))),
                (_, Err(why)) => Err(format!("{} frame unread: {why}", target_spec(b))),
            })),
            Step::ExpectWidth(t, want) => Some(poll(|| match stage.width_of(*t) {
                Ok(w) if (w - want).abs() <= 1.0 => Ok(format!("{} {want} wide", target_spec(t))),
                Ok(w) => Err(format!("{} {} wide, wanted {want}", target_spec(t), w.round())),
                Err(why) => Err(format!("{} width unread: {why}", target_spec(t))),
            })),
            Step::ExpectTextLines(t, want, cut) => {
                let word = |c: bool| if c { "truncated" } else { "whole" };
                if t.kind != TargetKind::Label {
                    Some(Err(format!("{t:?} is not a label target")))
                } else {
                    Some(poll(|| match stage.text_lines(*t) {
                        Ok((n, c)) if n == *want && c == *cut => {
                            Ok(format!("{} {n} lines {}", target_spec(t), word(c)))
                        }
                        Ok((n, c)) => Err(format!(
                            "{} {n} lines {}, wanted {want} lines {}",
                            target_spec(t),
                            word(c),
                            word(*cut)
                        )),
                        Err(why) => Err(format!("{} lines unread: {why}", target_spec(t))),
                    }))
                }
            }
            Step::ExpectCellsEven(t) => {
                if t.kind != TargetKind::Grid {
                    Some(Err(format!("{t:?} is not a grid target")))
                } else {
                    Some(poll(|| match stage.grid_cell_frames(*t) {
                        Ok(frames) => match cells_even(&frames, 2.0) {
                            Ok(()) => Ok(format!("{} cells even", target_spec(t))),
                            Err(why) => Err(format!("{} cells uneven: {why}", target_spec(t))),
                        },
                        Err(why) => Err(format!("{} cells unread: {why}", target_spec(t))),
                    }))
                }
            }
            Step::ExpectGridColumns(t, want) => {
                if t.kind != TargetKind::Grid {
                    Some(Err(format!("{t:?} is not a grid target")))
                } else {
                    Some(poll(|| {
                        let off = stage.grid_columns(*t, *want);
                        if off.is_empty() {
                            Ok(format!("{} columns {want}", target_spec(t)))
                        } else {
                            Err(format!("{} misaligned ({off})", target_spec(t)))
                        }
                    }))
                }
            }
            Step::ExpectFocused(t) => Some(poll_named("expect_focused", || {
                if stage.is_focused(*t) {
                    Ok(format!("{t:?} focused"))
                } else {
                    Err(format!("{t:?} does not hold focus"))
                }
            })),
            Step::ExpectEyeFocused(t) => Some(poll_named("expect_focused", || match stage.eye_focused(*t) {
                Ok(true) => Ok(format!("{} eye focused", target_spec(t))),
                Ok(false) => Err(format!("{} eye does not hold focus", target_spec(t))),
                Err(why) => Err(format!("{} eye: {why}", target_spec(t))),
            })),
            Step::MenuActivate(path) => {
                // An action, silent like click: the fold's reaction (or
                // the next expect_menu) is the observable. Where the path
                // resolves is the stage's own presentation state.
                await_quiet();
                let answered = crate::scene::answers();
                stage.menu_activate(path);
                await_answer(answered);
                None
            }
            Step::SwipeAction(t, label) => {
                // An action, silent like click: the item's own activation is
                // the observable.
                await_quiet();
                let answered = crate::scene::answers();
                let why = stage.swipe_action(*t, label);
                if why.is_empty() {
                    await_answer(answered);
                    None
                } else {
                    Some(Err(format!("swipe_action: {why}")))
                }
            }
            Step::ExpectSwipeActions(t, want) => Some(poll(|| {
                let got = stage.swipe_actions(*t);
                if got == *want {
                    Ok(format!("swipes {got}"))
                } else {
                    Err(format!("{} swipes {got}, wanted {want}", target_spec(t)))
                }
            })),
            Step::ExpectContextItems(t, want) => Some(poll(|| {
                let got = stage.context_items(*t);
                if got == *want {
                    Ok(format!("context items {got}"))
                } else {
                    Err(format!("{} context items {got}, wanted {want}", target_spec(t)))
                }
            })),
            Step::ContextOpen(t) => {
                // v1 rejects context menus on editable text (their native
                // menus are dress — scene.rs refuses the attach), so
                // driving the gesture there would probe a menu that cannot
                // exist.
                if matches!(
                    t.kind,
                    TargetKind::Entry
                        | TargetKind::Textarea
                        | TargetKind::Search
                        | TargetKind::NumberField
                        | TargetKind::SecureField
                ) {
                    Some(Err(format!(
                        "{t:?} is editable text — its context menu is dress, not a context_open target"
                    )))
                } else {
                    // An action, silent like click: the following
                    // menu_activate's effect is the observable.
                    //
                    // QUIET-WAIT ONLY (tools/check-verbs.py's QUIET_ONLY):
                    // opening a menu asks the guest nothing.
                    await_quiet();
                    stage.context_open(*t);
                    None
                }
            }
            Step::MenuOpen(path) => {
                await_quiet();
                Some(stage.menu_open(path))
            }
            Step::Shortcut(spelling) => {
                // An action, silent like click: the SAME
                // menu_activated the item's direct activation emits
                // is the observable, read back through the fold.
                await_quiet();
                let answered = crate::scene::answers();
                stage.shortcut(spelling);
                await_answer(answered);
                None
            }
            Step::ExpectHighlights(target, want) => Some(poll(|| {
                let got = stage.highlights(*target);
                if got == *want {
                    Ok(format!("highlights {want:?}"))
                } else {
                    Err(format!("highlights {got:?}, wanted {want:?}"))
                }
            })),
            Step::ExpectSelection(target, want) => Some(poll(|| {
                let got = stage.selection(*target);
                if got == *want {
                    Ok(format!("selection {want:?}"))
                } else {
                    Err(format!("selection {got:?}, wanted {want:?}"))
                }
            })),
            Step::ExpectRevealed(target, range, want) => Some(poll(|| {
                let got = stage.revealed(*target, *range);
                if got == *want {
                    Ok(format!("{}:{} {want}", range.start, range.stop))
                } else {
                    Err(format!(
                        "{}:{} is {got}, wanted {want}",
                        range.start, range.stop
                    ))
                }
            })),
            Step::ExpectGutter(target, clause) => Some(poll(|| {
                let what = target_spec(target);
                match stage.gutter(*target) {
                    Err(why) => Err(format!("{what} gutter: {why}")),
                    Ok(read) => gutter_verdict(read.as_ref(), *clause).map_err(|why| format!("{what} gutter {why}")),
                }
            })),
            Step::ExpectNoOverscroll(target) => Some(poll(|| {
                let what = target_spec(target);
                let read = stage.text_foot(*target).map_err(|why| format!("{what}: {why}"))?;
                overscroll_verdict(&read).map_err(|why| format!("{what} {why}"))
            })),
            Step::ExpectCaretContrast(target) => Some(poll(|| {
                let what = target_spec(target);
                let read = stage.caret_colors(*target).map_err(|why| format!("{what} caret: {why}"))?;
                caret_verdict(&read).map_err(|why| format!("{what} caret {why}"))
            })),
            Step::ExpectMeasure(target, want) => Some(poll(|| {
                let what = format!("{} measure", target_spec(target));
                let read = stage.measure(*target).map_err(|why| format!("{what}: {why}"))?;
                measure_verdict(&read, *want).map_err(|why| format!("{what} {why}"))
            })),
            Step::ExpectFace(target, want) => Some(poll(|| {
                let what = format!("{} face", target_spec(target));
                let read = stage.face(*target).map_err(|why| format!("{what}: {why}"))?;
                face_verdict(&read, want).map_err(|why| format!("{what} {why}"))
            })),
            Step::ExpectFontFace(target, range, words, label) => Some(poll(|| {
                let what = match range {
                    Some(r) => format!("{} {}:{} face", target_spec(target), r.start, r.stop),
                    None => format!("{} face", target_spec(target)),
                };
                let want = match (words, label) {
                    (Some(words), _) => words.clone(),
                    (None, Some(label)) => {
                        let text = stage.read_label(*label);
                        parse_face_words(&text).map_err(|e| format!("{what}: {} says {text:?}: {e}", target_spec(label)))?
                    }
                    (None, None) => unreachable!("expect_face face parses words or a label"),
                };
                let read = stage.font_face(*target, *range).map_err(|why| format!("{what}: {why}"))?;
                drawn_face_verdict(&read, &want).map_err(|why| format!("{what} {why}"))
            })),
            Step::ExpectFontDialog(want) if want == "selected" => Some(poll(|| {
                let read = stage.font_dialog_selected().map_err(|why| format!("font dialog: {why}"))?;
                font_dialog_selected_verdict(read.as_ref()).map_err(|why| format!("font dialog: {why}"))
            })),
            Step::ExpectFontDialog(want) => Some(poll(|| {
                let listed = stage.font_dialog_families().map_err(|why| format!("font dialog: {why}"))?;
                font_dialog_verdict(listed.as_deref(), want).map_err(|why| format!("font dialog: {why}"))
            })),
            Step::PickFont(want) => 'pick: {
                let choice = match want {
                    PickWant::Cancel => None,
                    PickWant::Choice(c) => Some(c.clone()),
                    PickWant::Label(label) => {
                        let text = stage.read_label(*label);
                        match parse_font_choice(&text) {
                            Ok(c) => Some(c),
                            Err(e) => {
                                break 'pick Some(Err(format!("pick_font: {} says {text:?}: {e}", target_spec(label))));
                            }
                        }
                    }
                    PickWant::First(face) => {
                        let first = poll_named("pick_font first", || match stage.font_dialog_families() {
                            Ok(Some(listed)) => listed
                                .first()
                                .map(|f| f.name.clone())
                                .ok_or_else(|| "pick_font first: the open picker lists no families".to_owned()),
                            Ok(None) => Err("pick_font first: no font picker is open".to_owned()),
                            Err(why) => Err(format!("pick_font first: {why}")),
                        });
                        match first {
                            Ok(family) => Some(crate::protocol::FontChoice { family, face: *face }),
                            Err(why) => break 'pick Some(Err(why)),
                        }
                    }
                };
                await_quiet();
                let answered = crate::scene::answers();
                if let Err(why) = stage.pick_font(choice.as_ref()) {
                    break 'pick Some(Err(format!("pick_font: {why}")));
                }
                // The picker must be gone: a press that landed before it
                // was interactive is swallowed with no error anywhere.
                match poll_named("pick_font", || match stage.font_dialog_families() {
                    Ok(None) => Ok(String::new()),
                    Ok(Some(listed)) => Err(format!(
                        "pick_font: the picker is still open listing {} families, so the press was swallowed",
                        listed.len()
                    )),
                    Err(why) => Err(format!("pick_font: {why}")),
                }) {
                    Ok(_) => {
                        await_answer(answered);
                        None
                    }
                    Err(why) => Some(Err(why)),
                }
            }
            Step::ExpectWeight(target, range, want) => Some(poll(|| {
                let what = format!("{} {}:{} weight", target_spec(target), range.start, range.stop);
                let got = stage.drawn_weight(*target, *range).map_err(|why| format!("{what}: {why}"))?;
                if got.split_whitespace().next() == Some(want.as_str()) {
                    Ok(format!("{what} {got}"))
                } else {
                    Err(format!("{what} reads {got}, wanted {want}"))
                }
            })),
            Step::ExpectScaled(target, want) => Some(poll(|| {
                let what = format!("{} size", target_spec(target));
                let (size, base) = stage.text_size(*target).map_err(|why| format!("{what}: {why}"))?;
                if base <= 0.0 {
                    return Err(format!("{what}: the platform's size reads {base}"));
                }
                let ratio = size / base;
                if (ratio - want).abs() <= want * SCALED_TOLERANCE {
                    Ok(format!("{what} {size:.2} of {base:.2}, {ratio:.3}x"))
                } else {
                    Err(format!("{what} reads {size:.2} of the platform's {base:.2}, {ratio:.3}x, wanted {want}x"))
                }
            })),
            Step::Compose(target, text) => {
                // An action, silent like type: what the composition does
                // to the next step is the observable.
                await_quiet();
                let answered = crate::scene::answers();
                stage.compose(*target, text);
                await_answer(answered);
                None
            }
            Step::Format(target, range, name, value, off) => {
                await_quiet();
                let answered = crate::scene::answers();
                stage.format(*target, *range, name, value, *off);
                await_answer(answered);
                None
            }
            Step::Press(key) => {
                await_quiet();
                let answered = crate::scene::answers();
                stage.press(key);
                await_answer(answered);
                None
            }
            Step::SelectText(target, range) => {
                await_quiet();
                let answered = crate::scene::answers();
                let done = stage.select_text(*target, *range);
                await_answer(answered);
                done.err().map(|why| Err(format!("select_text: {why}")))
            }
            Step::ExpectPlaced(t, want) => Some(poll(|| match stage.placed(*t) {
                Err(why) => Err(format!("{} placed: {why}", target_spec(t))),
                Ok((overlay, frame, rtl)) => {
                    let got = classify_placed(overlay, frame, rtl);
                    if got == *want {
                        Ok(format!("{} placed {want}", target_spec(t)))
                    } else {
                        Err(format!(
                            "{} placed {got:?}, wanted {want:?} (the overlay's frame {overlay:?} in the base's {frame:?})",
                            target_spec(t)
                        ))
                    }
                }
            })),
            Step::TapAt(t, place) => {
                await_quiet();
                stage.tap_at(*t, place).err().map(|why| Err(format!("tap_at {} {place}: {why}", target_spec(t))))
            }
            Step::ExpectAxOrder(targets) => {
                let want: Vec<String> = targets.iter().map(target_spec).collect();
                Some(poll(|| match stage.ax_order(targets) {
                    Err(why) => Err(format!("ax order: {why}")),
                    Ok(got) if got == want => Ok(format!("ax order {}", want.join(" "))),
                    Ok(got) => Err(format!("ax order {}, wanted {}", got.join(" "), want.join(" "))),
                }))
            }
            Step::ClickMarker(target, start) => {
                await_quiet();
                let answered = crate::scene::answers();
                let done = stage.click_marker(*target, *start);
                await_answer(answered);
                done.err().map(|why| Err(format!("click_marker: {why}")))
            }
            Step::PickTextColor(target, want) => {
                await_quiet();
                let answered = crate::scene::answers();
                let done = stage.pick_text_color(*target, want);
                await_answer(answered);
                done.err().map(|why| Err(format!("pick_text_color: {why}")))
            }
            Step::ExpectMarkers(target, want) => Some(poll(|| match stage.drawn_markers(*target) {
                Err(why) => Err(format!("markers: {why}")),
                Ok((drawn, core)) if drawn != core => {
                    Err(format!("markers drawn {drawn:?} — but the core numbers {core:?}, wanted {want:?}"))
                }
                Ok((drawn, _)) if drawn == *want => Ok(format!("markers {want:?}")),
                Ok((drawn, _)) => Err(format!("markers {drawn:?}, wanted {want:?}")),
            })),
            Step::ExpectAxItem(target, want) => Some(poll_named("expect_ax_item", || {
                let got = stage.ax_item(*target).map_err(|why| format!("ax item: {why}"))?;
                if got == *want { Ok(format!("ax item {want:?}")) } else { Err(format!("ax item {got:?}, wanted {want:?}")) }
            })),
            Step::ExpectAxText(target, want) => Some(poll_named("expect_ax_text", || {
                let got = stage.ax_text(*target).map_err(|why| format!("ax text: {why}"))?;
                if got == *want { Ok(format!("ax text {want:?}")) } else { Err(format!("ax text {got:?}, wanted {want:?}")) }
            })),
            Step::ExpectTextInk(target, range, want) => Some(poll(|| {
                let got = stage.text_ink(*target, *range).map_err(|why| format!("text ink: {why}"))?;
                if text_ink_matches(&got, want) {
                    Ok(format!("text ink {}:{} {want}", range.start, range.stop))
                } else {
                    Err(format!("text ink {got} at {}:{}, wanted {want}", range.start, range.stop))
                }
            })),
            Step::ExpectTextGround(target, range, want) => Some(poll(|| {
                let got = stage.text_ground(*target, *range).map_err(|why| format!("text ground: {why}"))?;
                if text_ink_matches(&got, want) {
                    Ok(format!("text ground {}:{} {want}", range.start, range.stop))
                } else {
                    Err(format!("text ground {got} at {}:{}, wanted {want}", range.start, range.stop))
                }
            })),
            Step::ExpectRuns(target, want) => Some(poll(|| {
                let got = stage.rich_runs(*target);
                if got == *want {
                    Ok(format!("runs {want:?}"))
                } else {
                    Err(format!("runs {got:?}, wanted {want:?}"))
                }
            })),
            Step::ExpectEdit(target, want) => Some(poll(|| {
                let got = stage.last_edit(*target);
                if got == *want {
                    Ok(format!("edit {want:?}"))
                } else {
                    Err(format!("edit {got:?}, wanted {want:?}"))
                }
            })),
            Step::ExpectAx(target, want) => Some(poll(|| {
                let got = stage.ax(*target);
                let want = expand_template(&stage, want)?;
                if got == want {
                    Ok(format!("ax {want:?}"))
                } else {
                    Err(format!("ax {got:?}, wanted {want:?}"))
                }
            })),
            Step::ExpectHelp(target, want) => Some(poll(|| {
                let got = stage.help_text(*target);
                if got == *want {
                    Ok(format!("help {want:?}"))
                } else {
                    Err(format!("help {got:?}, wanted {want:?}"))
                }
            })),
            Step::ExpectTooltip(target, want) => Some(poll(|| {
                let got = stage.tooltip_at(*target);
                if got == *want {
                    Ok(format!("tooltip {want:?}"))
                } else {
                    Err(format!("tooltip {got:?}, wanted {want:?}"))
                }
            })),
            Step::ExpectAxHint(target, want) => Some(poll(|| {
                let got = stage.ax_hint(*target);
                if got == *want {
                    Ok(format!("ax hint {want:?}"))
                } else {
                    Err(format!("ax hint {got:?}, wanted {want:?}"))
                }
            })),
            Step::ExpectMenuBar(want) => Some(poll(|| {
                let (bar, chords) = stage.menu_bar()?;
                menu_bar_verdict(want, &bar, chords)
            })),
            Step::ExpectMenus(n) => Some(poll(|| {
                let got = stage.menu_count();
                if got == *n {
                    Ok(format!("{n} menus"))
                } else {
                    Err(format!("{got} menus, wanted {n}"))
                }
            })),
            Step::ResizeWindow(window, w, h) => {
                // QUIET-WAIT ONLY (tools/check-verbs.py's QUIET_ONLY): a
                // resize asks the guest nothing — the spec has no
                // occurrence for it, and the window's metrics are a
                // BACKEND-ORIGINATED report whose ops never go through
                // Scene::apply, so there is no answer to wait for. The
                // wait before keeps the resize from landing on a window
                // the previous step's answer has not reached.
                await_quiet();
                stage.resize_window(window.unwrap_or(0), *w, *h);
                None
            }
            Step::DragSidebar(w) => {
                await_quiet();
                stage.drag_sidebar(*w).err().map(|why| Err(format!("drag_sidebar {w}: {why}")))
            }
            Step::ExpectSidebarWidth(want) => Some(poll(|| match stage.sidebar_width() {
                Ok(got) if (got - want).abs() <= 1.0 => Ok(format!("sidebar {want} wide")),
                Ok(got) => Err(format!("sidebar {} wide, wanted {want}", got.round())),
                Err(why) => Err(format!("sidebar width unread: {why}")),
            })),
            Step::ExpectSplit(want) => Some(poll(|| {
                let got = stage.split_presentation();
                let Some(want) = want else {
                    // The bare form, lane-INDEPENDENT by construction: a
                    // shared scene compares this byte-for-byte on every
                    // platform, so it cannot echo a reading that
                    // legitimately differs.
                    return if split_presentation_fits(&got, stage.entry_count(0)) {
                        Ok("split fits".to_owned())
                    } else {
                        Err(format!(
                            "presentation {got}: a regular window must not show \
                             one pane while its stack holds two"
                        ))
                    };
                };
                if got == *want {
                    Ok(format!("split {got}"))
                } else {
                    Err(format!("split {got}, wanted {want}"))
                }
            })),
            Step::ExpectPanes(want) => Some(poll(|| {
                let Some(want) = want else {
                    // The bare form: expect_split's own asymmetric
                    // invariant, on the ARM stamp rather than the position
                    // list — an occupied pane beside an EMPTY slot is one
                    // visible position and still correct
                    // (docs/multicolumn-plan.md D1/D4).
                    let stamped = stage.split_presentation();
                    let entries = stage.entry_count(0);
                    return if split_presentation_fits(&stamped, entries) {
                        Ok("panes fit".to_owned())
                    } else {
                        Err(format!(
                            "presentation {stamped}: a regular window must not show \
                             one pane while its stack holds two"
                        ))
                    };
                };
                let got = stage.panes_reading();
                if got == *want {
                    Ok(format!("panes {got}"))
                } else {
                    Err(format!("panes {got}, wanted {want}"))
                }
            })),
            Step::ExpectMenuPresentation(want) => Some(poll(|| {
                let got = stage.menu_presentation();
                let Some(want) = want else {
                    // The bare form: the observation string must be
                    // lane-INDEPENDENT, since a shared scene compares it
                    // byte-for-byte across every platform.
                    return if menu_presentation_fits(&got) {
                        Ok("presentation fits".to_owned())
                    } else {
                        Err(format!(
                            "presentation {got}: a regular window must not \
                             hide its catalog behind the compact overflow"
                        ))
                    };
                };
                if got == *want {
                    Ok(format!("presentation {want}"))
                } else {
                    Err(format!("presentation {got}, wanted {want}"))
                }
            })),
            Step::ExpectToolbar => Some(poll(|| {
                let got = stage.toolbar_chrome();
                // LANE-INDEPENDENT VERDICT, the bare expect_split rule: a
                // shared scene compares observations byte-for-byte across
                // every platform, so the pass cannot echo a reading (k
                // differs per lane). The MEASURED numbers ride the
                // failure.
                match toolbar_chrome_fits(&got) {
                    Ok(()) => Ok("toolbar".to_owned()),
                    Err(why) => Err(why),
                }
            })),
            Step::ExpectToolbarItem(label, want) => Some(poll(|| {
                let got = stage.toolbar_item(label, want);
                if got == *want {
                    Ok(format!("toolbar item {label} {want}"))
                } else {
                    // The measured answer rides the failure: it is what
                    // tells a wrong glyph from a button that is not in
                    // the chrome at all.
                    Err(format!("toolbar item {label} reads {got:?}, wanted {want:?}"))
                }
            })),
            Step::ExpectMenuSymbol(path, want) => Some(poll(|| {
                let got = stage.menu_symbol(path);
                if got == *want {
                    // Byte-identical on every backend: the path in its
                    // quoted spelling, then the semantic name.
                    Ok(format!("menu {path:?} symbol {want:?}"))
                } else {
                    // The MEASURED answer rides the failure, the only
                    // thing that tells "wrong concept" from "no icon at
                    // all" from "item not there yet".
                    Err(format!("menu {path:?} symbol {got:?}, wanted {want:?}"))
                }
            })),
            Step::ExpectMenu(path, want) => {
                let want_s = want.spelling();
                Some(poll(|| {
                    let got = stage.menu_state(path, want.aspect());
                    if got == want_s {
                        // Byte-identical on every backend: the path in
                        // its quoted spelling, then the state token(s).
                        Ok(format!("menu {path:?} {want_s}"))
                    } else {
                        Err(format!("menu {path:?} reads {got:?}, wanted {want_s:?}"))
                    }
                }))
            }
        };
        let cut = rebind::disarm();
        if !rebinds || !matches!(outcome, Some(Err(_))) {
            break outcome;
        }
        let fresh = rebind::resolve(&stage, authored);
        let moved = fresh.as_ref().is_some_and(|fresh| *fresh != step_norm);
        vtrace::note(
            "rebind",
            format_args!(
                "<- {}: the step read {}; the ids now resolve to {}",
                if cut { "not yet at the slice's end" } else { "not at the deadline" },
                rebind::specs(&step_norm),
                match &fresh {
                    Some(fresh) if moved => format!("{} (MOVED)", rebind::specs(fresh)),
                    Some(_) => "the same widgets".to_owned(),
                    None => "nothing".to_owned(),
                }
            ),
        );
        if let (true, Some(fresh)) = (moved, fresh) {
            step_norm = fresh;
        }
        if !cut {
            break outcome;
        }
        };
        let step = &step_norm;
        match outcome.map(|o| respell(o, authored, step)) {
            Some(Ok(o)) => {
                // A STEP THAT PASSED SLOWLY is accounted like a failed one
                // (docs/traps.md, the expect_checked that took 15 s and let a
                // toast expire).
                #[cfg(target_os = "linux")]
                if cpu_at.elapsed() >= SLOW_STEP && !matches!(step, Step::Settle(_)) {
                    if let Some((log, _)) = log {
                        log(&format!("KAYA_HARNESS: slow step passed: cpu over the step: {}", cpu_at.account()));
                    }
                }
                observed.push(o)
            }
            Some(Err(e)) => {
                // PRINTED THE MOMENT IT IS FINAL: the verdict below is the
                // ONLY place `failures` is named and it needs the run to
                // reach the end, so a scene that fails and then ABORTS takes
                // the whole list with it. Measured 2026-08-10: the editor
                // scene's first linux run failed six assertions and aborted
                // on the alert guard, and diagnosing it meant noticing that
                // six steps took EXACTLY 15.0s (POLL_DEADLINE).
                let picture = if failures.is_empty() { stage.failure_picture() } else { String::new() };
                // A leg its runner ends without a verdict keeps the trace
                // (docs/traps.md, the android leg with no verb trace).
                if failures.is_empty() {
                    crate::vtrace::dump(&format!("the first failed step: {e}"));
                }
                if let Some((log, _)) = log {
                    log(&format!("KAYA_HARNESS: step-failed {e}"));
                    #[cfg(target_os = "linux")]
                    log(&format!("KAYA_HARNESS: cpu over the step: {}", cpu_at.account()));
                    for line in crate::media::visibility_account() {
                        log(&format!("KAYA_HARNESS: visibility {line}"));
                    }
                    if !picture.is_empty() {
                        log(&format!("KAYA_HARNESS: failure picture: {picture}"));
                    }
                }
                if vtrace::on() {
                    vtrace::note(
                        "step_failed",
                        format_args!(
                            "the app has applied {} transactions; {}",
                            crate::scene::answers(),
                            crate::stall::transport()
                        ),
                    );
                }
                failures.push(e);
            }
            None => {}
        }
        // AND CHECKED AGAIN HERE, because the check at the top of the loop
        // races the backend. THE IN-FLIGHT ATTEMPT IS RETRACTED: `poll` ends
        // the moment a fault latches, so the failure just recorded is a read
        // taken BEFORE its deadline. Measured 2026-08-21 on the windows
        // lane, where the verdict led with `label#0 reads "0 matches"` and
        // named the real cause second (docs/deferred.md).
        if let Some(sentence) = crate::fault::latched() {
            failures.truncate(failures_before);
            if let Some((log, _)) = log {
                log(&format!("KAYA_HARNESS: step-failed {sentence}"));
            }
            failures.push(sentence);
            faulted = true;
            break;
        }
    }
    // The LAST step can fault too, and a fault must never leave a green
    // verdict behind it.
    if !faulted {
        if let Some(sentence) = crate::fault::latched() {
            if let Some((log, _)) = log {
                log(&format!("KAYA_HARNESS: step-failed {sentence}"));
            }
            failures.push(sentence);
        }
    }
    // An overflow must outlast a transition (docs/traps.md, content wider
    // than its viewport).
    if !faulted {
        let mut overflow = stage.overflow();
        for _ in 0..6 {
            if overflow.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
            overflow = stage.overflow();
        }
        if !overflow.is_empty() {
            let why = format!("overflow: {overflow}");
            let picture = if failures.is_empty() { stage.failure_picture() } else { String::new() };
            if let Some((log, _)) = log {
                log(&format!("KAYA_HARNESS: step-failed {why}"));
                if !picture.is_empty() {
                    log(&format!("KAYA_HARNESS: failure picture: {picture}"));
                }
                let detail = stage.overflow_detail();
                if !detail.is_empty() {
                    log(&format!("KAYA_HARNESS: overflow detail: {detail}"));
                }
            }
            failures.push(why);
        }
    }
    record_linger();
    let (code, verdict) = match (act_one, failures.is_empty()) {
        (true, true) => (0, format!("KAYA_SELFTEST: ACT 1 OK ({})", observed.join(", "))),
        (true, false) => (
            1,
            format!("KAYA_SELFTEST: ACT 1 FAILED ({})", failures.join("; ")),
        ),
        (false, true) => (0, format!("KAYA_SELFTEST: OK ({})", observed.join(", "))),
        (false, false) => (1, format!("KAYA_SELFTEST: FAILED ({})", failures.join("; "))),
    };
    // FAILURE ONLY, and BEFORE the publish: after it the watchdog may
    // end the process at any moment (crates/kaya/src/vtrace.rs).
    if code != 0 {
        vtrace::dump(&format!("the verdict failed: {verdict}"));
    }
    // ACT TWO's verdict is a FILE as well as a line (R6a): the runner
    // started this process through the platform's door and reads it back
    // from there. A no-op in every other run.
    write_act_two_verdict(&verdict);
    // EXIT_GRACE covers `finish` itself: it prints the verdict and then
    // hops to the UI thread for the exit, and that hop wedges with the
    // rest (the linux lane's N=6000, verdict at 103.63s and no exit).
    watch.published(code);
    stage.finish(code, &verdict);
    watch.clear();
    code
}

/// The steps-file spelling of a target — "column#0" — for observation
/// strings that echo their target. One implementation so the pass
/// observations stay byte-identical; the interpreters emit the same
/// spelling from their own runners.
/// A row's swipe items spelled for `expect_swipe_actions`: `<edge>:<label>`
/// joined by `/`, ordered by edge name (leading, leading_full, trailing,
/// trailing_full) and by catalog preorder within one edge; `none` for none.
/// Every harness spells it this way (the interpreters carry their own copy).
pub(crate) fn swipe_spec(mut items: Vec<(i64, String)>) -> String {
    let edge = |swipe: i64| match u32::try_from(swipe) {
        Ok(crate::wire::SWIPE_LEADING) => "leading",
        Ok(crate::wire::SWIPE_LEADING_FULL) => "leading_full",
        Ok(crate::wire::SWIPE_TRAILING) => "trailing",
        Ok(crate::wire::SWIPE_TRAILING_FULL) => "trailing_full",
        _ => "unknown",
    };
    if items.is_empty() {
        return "none".to_owned();
    }
    items.sort_by_key(|(swipe, _)| edge(*swipe));
    items
        .iter()
        .map(|(swipe, label)| format!("{}:{label}", edge(*swipe)))
        .collect::<Vec<_>>()
        .join("/")
}

/// A context menu's root items spelled for `expect_context_items`: each
/// label in order, a separator as `-`, `none` for an empty menu.
pub(crate) fn context_spec(items: &[Option<String>]) -> String {
    if items.is_empty() {
        return "none".to_owned();
    }
    items.iter().map(|item| item.as_deref().unwrap_or("-")).collect::<Vec<_>>().join("|")
}

/// `expect_safe`'s two verdicts (docs/safe-area-plan.md A9).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SafeWord {
    Safe,
    Bleeds,
}

impl SafeWord {
    fn parse(word: &str) -> Result<SafeWord, String> {
        [SafeWord::Safe, SafeWord::Bleeds]
            .into_iter()
            .find(|w| w.word() == word)
            .ok_or_else(|| format!("expect_safe wants safe|bleeds, got {word:?}"))
    }

    pub fn word(self) -> &'static str {
        match self {
            SafeWord::Safe => "safe",
            SafeWord::Bleeds => "bleeds",
        }
    }
}

/// Why a pixel reader may not read the window's pixels over `probed` (x, y,
/// w, h in the window shot's units): the part its ancestors' clips leave on
/// screen (`visible`, None when nothing shows) does not hold all of it, so
/// the probes would read pixels the user cannot see (docs/traps.md, the
/// shape read of a clipped row). expect_safe's rule and words.
pub(crate) fn unseen_probe(probed: [f64; 4], visible: Option<[f64; 4]>) -> Option<String> {
    let tol = 1.0;
    let [x, y, w, h] = probed;
    let r = |[x, y, w, h]: [f64; 4]| format!("({x:.0},{y:.0},{w:.0},{h:.0})");
    let Some([vx, vy, vw, vh]) = visible.filter(|v| v[2] > 0.0 && v[3] > 0.0) else {
        return Some(format!("<nothing on screen, its parents clip all of it: frame {}, visible none>", r(probed)));
    };
    let holds = vx <= x + tol && vy <= y + tol && vx + vw >= x + w - tol && vy + vh >= y + h - tol;
    if !holds {
        return Some(format!("<clipped by its parents: frame {}, visible {}>", r(probed), r([vx, vy, vw, vh])));
    }
    None
}

/// The words `expect_insets` reads an edge as (docs/safe-area-plan.md A9).
pub const INSET_WORDS: [&str; 3] = ["bar", "cutout", "none"];

/// The words `expect_ground_reach` reads (docs/safe-area-plan.md A2).
pub const REACH_WORDS: [&str; 4] = ["top", "bottom", "both", "none"];

/// The words `expect_system_bars` reads a bar's icons as (docs/safe-area-plan.md A2).
pub const BAR_ICON_WORDS: [&str; 3] = ["legible", "illegible", "none"];

/// `expect_safe` on a desktop window, which has no safe area and no software
/// keyboard: the frame, what every ancestor's clip leaves of it (`visible`,
/// in the frame's coordinates) and the window's content are the backend's own
/// reads, `bleed` the touching sides as (top, bottom, leading, trailing), and
/// the sentences are swift/KayaSwiftUI.swift's kayaSafeReading's.
pub(crate) fn safe_verdict(
    spec: &str,
    frame: [f64; 4],
    visible: [f64; 4],
    window: (f64, f64),
    bleed: Option<[bool; 4]>,
    rtl: bool,
) -> Result<SafeWord, String> {
    let tol = 1.0;
    let [x, y, w, h] = frame;
    let [vx, vy, vw, vh] = visible;
    let (ww, wh) = window;
    let facts = format!(
        "frame ({x:.0},{y:.0},{w:.0},{h:.0}), visible ({vx:.0},{vy:.0},{vw:.0},{vh:.0}), window {ww:.0}x{wh:.0}"
    );
    if x < -tol || y < -tol || x + w > ww + tol || y + h > wh + tol {
        return Err(format!("{spec} runs past the window's edge: {facts}"));
    }
    let edges = bleed.unwrap_or([false; 4]);
    if edges.contains(&true) {
        let (left, right) = (x <= tol, x + w >= ww - tol);
        let reaches = [y <= tol, y + h >= wh - tol, if rtl { right } else { left }, if rtl { left } else { right }];
        let short = edges.iter().zip(reaches).filter(|(on, reached)| **on && !reached).count();
        if short == 0 {
            return Ok(SafeWord::Bleeds);
        }
        return Err(format!(
            "{spec} bleeds but stops short of the window's edge on {short} touching side(s): {facts}"
        ));
    }
    if vw <= 0.0 || vh <= 0.0 {
        return Err(format!("{spec} has nothing on screen, its parents clip all of it: {facts}"));
    }
    if vx > x + tol || vy > y + tol || vx + vw < x + w - tol || vy + vh < y + h - tol {
        return Err(format!("{spec} is clipped by its parents: {facts}"));
    }
    Ok(SafeWord::Safe)
}

/// The K5 refusal (docs/expander-plan.md K5), one sentence in all three
/// harnesses (tools/lib/expander_routes.py compares them).
fn out_of_reach(expander: usize) -> String {
    format!(
        "the target is out of reach inside collapsed expander#{expander}; expand it first \
         (docs/expander-plan.md K5)"
    )
}

const WITHIN_REACH: &str = "the target is within reach, wanted out of reach inside a collapsed expander";

/// `expect_expanded`'s verdict over the platform's two readings
/// (docs/expander-plan.md K8): a header and a body that disagree is a
/// finding naming both.
fn expanded_reading(read: Result<(bool, bool), String>, want: bool) -> Result<String, String> {
    let word = |on: bool| if on { "on" } else { "off" };
    match read {
        Err(why) => Err(why),
        Ok((true, false)) => Err("the header reads expanded but the body is not shown".to_owned()),
        Ok((false, true)) => Err("the header reads collapsed but the body is shown".to_owned()),
        Ok((got, _)) if got == want => Ok(format!("expanded {}", word(got))),
        Ok((got, _)) => Err(format!("expanded {}, wanted {}", word(got), word(want))),
    }
}

/// An outcome names a kind@id target as the scene wrote it, not as the
/// runner resolved it to an index.
fn respell(outcome: Result<String, String>, authored: &Step, resolved: &Step) -> Result<String, String> {
    let (mut authored, mut resolved) = (authored.clone(), resolved.clone());
    let pairs: Vec<(String, String)> = authored
        .targets_mut()
        .into_iter()
        .zip(resolved.targets_mut())
        .filter(|(a, _)| a.id.is_some())
        .map(|(a, r)| (target_spec(r), target_spec(a)))
        .collect();
    let fix = |text: String| pairs.iter().fold(text, |text, (from, to)| replace_spelling(&text, from, to));
    outcome.map(fix).map_err(fix)
}

/// `from` replaced wherever it stands whole: `label#3` never inside `label#30`.
fn replace_spelling(text: &str, from: &str, to: &str) -> String {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(from) {
        let before = rest[..at].chars().last().or_else(|| out.chars().last());
        let after = rest[at + from.len()..].chars().next();
        out.push_str(&rest[..at]);
        if before.is_some_and(word) || after.is_some_and(word) {
            out.push_str(from);
        } else {
            out.push_str(to);
        }
        rest = &rest[at + from.len()..];
    }
    out.push_str(rest);
    out
}

pub(crate) fn target_spec(t: &Target) -> String {
    let kind = match t.kind {
        TargetKind::Button => "button",
        TargetKind::Checkbox => "checkbox",
        TargetKind::Slider => "slider",
        TargetKind::Entry => "entry",
        TargetKind::Label => "label",
        TargetKind::Column => "column",
        TargetKind::Row => "row",
        TargetKind::Image => "image",
        TargetKind::Scroll => "scroll",
        TargetKind::Progress => "progress",
        TargetKind::Select => "select",
        TargetKind::Radio => "radio",
        TargetKind::Grid => "grid",
        TargetKind::Textarea => "textarea",
        TargetKind::Canvas => "canvas",
        TargetKind::DatePicker => "date_picker",
        TargetKind::TimePicker => "time_picker",
        TargetKind::Labeled => "labeled",
        TargetKind::Search => "search",
        TargetKind::NumberField => "number_field",
        TargetKind::ColorPicker => "color_picker",
        TargetKind::Range => "range",
        TargetKind::Video => "video",
        TargetKind::SecureField => "secure_field",
        TargetKind::Segmented => "segmented",
        TargetKind::Expander => "expander",
        TargetKind::Icon => "icon",
        TargetKind::Layers => "layers",
        TargetKind::Surface => "surface",
    };
    if let Some(id) = t.id {
        t.keys.map_or_else(
            || format!("{kind}@{id}"),
            |keys| format!("{kind}@{id}[{keys}]"),
        )
    } else if t.index < 0 {
        format!("{kind}#last")
    } else {
        format!("{kind}#{}", t.index)
    }
}

fn table_tag_identity(tag: &[u8]) -> Option<(u64, Vec<Option<&str>>)> {
    if tag.len() < 16 {
        return None;
    }
    let node = u64::from_le_bytes(tag[0..8].try_into().ok()?);
    let count = u32::from_le_bytes(tag[8..12].try_into().ok()?) as usize;
    if count == 0 || count > (tag.len() - 16) / 8 {
        return None;
    }
    let mut at = 16usize;
    let mut path = Vec::new();
    for _ in 0..count {
        let ty = u32::from_le_bytes(tag.get(at..at + 4)?.try_into().ok()?);
        let len = u32::from_le_bytes(tag.get(at + 4..at + 8)?.try_into().ok()?) as usize;
        let payload_at = at.checked_add(8)?;
        let payload = tag.get(payload_at..payload_at.checked_add(len)?)?;
        path.push(match ty {
            crate::wire::VALUE_STR => Some(std::str::from_utf8(payload).ok()?),
            crate::wire::VALUE_I64 if len == 8 => None,
            _ => return None,
        });
        let padded = len.checked_add(7)? & !7;
        at = payload_at.checked_add(padded)?;
    }
    (at == tag.len()).then_some((node, path))
}

pub(crate) fn table_tag_node(tag: &[u8]) -> Option<u64> {
    table_tag_identity(tag).map(|(node, _)| node)
}

/// A keyed target names any copy carrying the id whose key path is `keys`,
/// WHICHEVER TEMPLATE STAMPED IT: the copy's own tag supplies the node the
/// keys are matched under (tools/scenes/tasks.steps has five lists' templates
/// sharing one id; reading the node off the first copy resolved only the
/// first list's rows, 2026-09-05).
pub(crate) fn table_tag_keys_match(tag: &[u8], keys: &str) -> bool {
    table_tag_node(tag).is_some_and(|node| table_tag_matches_keys(tag, node, keys))
}

/// `kind@id[key.path]` is string-key-only (docs/tables-plan.md).
pub(crate) fn table_tag_matches_keys(tag: &[u8], node: u64, keys: &str) -> bool {
    let Some((got_node, path)) = table_tag_identity(tag) else {
        return false;
    };
    let wanted: Vec<_> = keys.split('.').collect();
    got_node == node
        && path.len() == wanted.len()
        && path.iter().zip(wanted).all(|(got, want)| *got == Some(want))
}

/// Format child main-axis extents as whole-percentage shares of their
/// sum, joined with `,` — the one implementation every backend's
/// `child_shares` formats through, because the ROUNDING has to be
/// identical everywhere and expect_shares compares byte-for-byte. An
/// empty container, or one whose children are all zero-extent, reports
/// the empty string rather than dividing by zero.
pub fn shares(extents: &[f64]) -> String {
    let total: f64 = extents.iter().sum();
    if total <= 0.0 {
        return String::new();
    }
    extents
        .iter()
        .map(|e| format!("{}", (e / total * 100.0).round() as i64))
        .collect::<Vec<_>>()
        .join(",")
}

/// The observation contract: every expect is a BOUNDED RETRY, polled
/// until it holds or the deadline passes. The FIRST expect of a script
/// doubles as the scene-ready wait — scripts open with an expect of
/// initial state (check-steps holds the line) — so reads must be TOTAL:
/// a missing target is a retryable non-match, never a panic.
pub const POLL_INTERVAL: Duration = Duration::from_millis(20);
// 15, NOT 5, and the number is measured: under the five-lane matrix a
// loaded VM answered a first click in more than five seconds and a leg
// that was 145/145 solo went red (entry_go, 2026-08-03). A pass returns
// the moment it matches, so the width costs a green run nothing.
pub const POLL_DEADLINE: Duration = Duration::from_secs(15);

/// How long a step may take and still pass without its CPU account printed.
#[cfg(target_os = "linux")]
const SLOW_STEP: Duration = Duration::from_secs(5);

// The action wait's numbers, the same three in all three runners.
const ANSWER_POLL: Duration = Duration::from_millis(5);
const ANSWER_POLLS: u32 = 60;
const QUIET_POLLS: u32 = 40;
const ANSWER_SILENCE: Duration = Duration::from_secs(1);

/// AN ACTION RETURNS ONCE THE APP HAS ANSWERED IT — one rule, three
/// runners (KayaCompose.kt's kayaAwaitAnswer, KayaSwiftUI.swift's twin;
/// tools/check-verbs.py holds every action arm to calling both halves,
/// bar the two verbs the guest is never asked about — its QUIET_ONLY).
/// An action is not retried and the step after it may be another action
/// with no POLL_DEADLINE cover, so a verb that returns the moment it
/// emits leaves its own answer in flight (`Stage::type_text` point 4, and
/// gtk.rs's typing arm, which carried a private copy of this wait before
/// the rule reached the runner).
///
/// THE SIGNAL IS THE CORE'S APPLIED-TRANSACTION COUNT
/// (crate::scene::answers): a guest transaction is the app's answer, both
/// widget backends apply one inside a single UI-thread callback, and
/// every Stage read hops behind that callback — so a count that has
/// stopped moving is an answer that is on the widgets.
///
/// BOUNDED AND SILENT (some actions produce no transaction), and the
/// bound is a CLOCK as well as a poll count: 60 sleeps of 5ms ran to
/// 2400ms under load (docs/traps.md).
fn await_answer(seen: u64) {
    let why = answer_wait(seen);
    if vtrace::on() {
        vtrace::note(
            "answer",
            format_args!(
                "<- {why}: the app has applied {seen} -> {} transactions; {}",
                crate::scene::answers(),
                crate::stall::transport()
            ),
        );
    }
}

fn answer_wait(seen: u64) -> &'static str {
    let mut last = seen;
    let mut quiet = 0;
    let silent_until = Instant::now() + ANSWER_SILENCE;
    for _ in 0..ANSWER_POLLS {
        let now = crate::scene::answers();
        if now != last {
            last = now;
            quiet = 0;
        } else if now != seen {
            // A BATCH IS NOT ENOUGH, IT HAS TO BE THE LAST ONE: the app
            // may still be answering something from BEFORE this action,
            // and returning on that batch leaves the action's own answer
            // in flight. Wait for the count to STOP rather than to move.
            quiet += 1;
            if quiet >= 3 {
                return "answered";
            }
        } else if Instant::now() > silent_until {
            // Nothing has arrived at all, so nothing is in flight.
            return "silent";
        }
        std::thread::sleep(ANSWER_POLL);
    }
    if last == seen { "no answer by the bound" } else { "still answering at the bound" }
}

/// The app has nothing left to say. Called BEFORE an action so the wait
/// after it cannot mistake the previous answer for this one.
fn await_quiet() {
    let mut last = crate::scene::answers();
    let mut quiet = 0;
    for _ in 0..QUIET_POLLS {
        let now = crate::scene::answers();
        if now != last {
            last = now;
            quiet = 0;
        } else {
            quiet += 1;
            if quiet >= 3 {
                return;
            }
        }
        std::thread::sleep(ANSWER_POLL);
    }
}

/// The secure field's refusals (docs/secure-entry-plan.md P6), the same
/// bytes in the SwiftUI harness.
/// The keys `press` names: Return, Tab and Space for keyboard reach
/// (docs/reveal-plan.md V10), and the arrows (docs/styling-pass-plan.md Y4).
pub const PRESS_KEYS: [&str; 7] = ["return", "tab", "space", "up", "down", "shift+tab", "backspace"];

/// A rich document verb this backend's arm has not built yet
/// (docs/rich-document-plan.md §9: the Mac first, the rest in step 4).
pub(crate) fn not_built_yet(verb: &str) -> String {
    format!("{verb} is not built on this backend yet (docs/rich-document-plan.md §9 step 4)")
}

/// An `html` clipboard string spells a double quote `\q`, since a `.steps`
/// string cannot carry one; the interpreters' copies are `kayaClipArgument`.
fn clip_argument(kind: &str, text: String) -> String {
    if kind == "html" { text.replace("\\q", "\"") } else { text }
}
pub const SECURE_EXPECT: &str = "expect never reads a secure field's text; expect_masked reads how many characters it masks";
pub const SECURE_SET_TEXT: &str = "set_text never writes a secure field; type_secret types into one";
pub const TYPE_INTO_SECURE: &str =
    "type would print a secure field's text in the step log and the verb trace; type_secret types into one";
pub const TYPE_SECRET_ELSEWHERE: &str = "type_secret types into a secure field, and the focus is not on one";
pub const TYPE_SECRET_ASCII: &str = "type_secret types printable ASCII alone (0x20..0x7e), and its text is not";

/// What `expect_content_type` answers (docs/autofill-plan.md A6): the class
/// every platform's own property tells apart. A `new_password` field reads
/// `password`, since only the phones and the Apple platforms tell the two
/// apart. The same bytes in the SwiftUI harness.
pub const CONTENT_READS: [&str; 6] = ["none", "username", "password", "one_time_code", "email", "phone"];
pub const CONTENT_READS_WANTS: &str =
    "expect_content_type wants one of none, username, password, one_time_code, email, phone";
pub const CONTENT_READS_NEW_PASSWORD: &str =
    "expect_content_type reads what every platform tells apart, and a new_password field reads as password";

/// The scene-ready wait's one sentence (tools/check-harness-ceiling.py
/// holds the three harnesses to it, flattened).
pub const SCENE_READY_MISS: &str =
    "KAYA_SELFTEST: FAILED (the scene mounted no root inside the scene-ready wait — the first step's clock never started)";

/// THE CEILING ON ONE STEP, HOP INCLUDED — the cover the deadline above
/// cannot give, because it is read only after a step RETURNS and every step
/// blocks in a hop to the platform's UI thread. A saturated app answers no
/// step, so the run prints NOTHING until something outside kills it
/// (measured on four platforms 2026-08-24,
/// docs/measurements/choke-*-2026-08-24.txt). 60s, both bounds measured:
/// an attempt entered inside the retry deadline may finish well past it
/// (choke-macos note 3 — entered at 4.9s, passing at 9.6s), and validate-mac
/// kills a leg at `timeout 120`. tools/check-harness-ceiling.py censuses the
/// default in all three harnesses.
pub const STEP_CEILING: Duration = Duration::from_secs(60);

/// The other half: once a verdict is published the process leaves within
/// this whether or not the platform's exit path runs. `finish` prints the
/// verdict and then hops to the same UI thread to ask for the exit —
/// measured on the linux lane 2026-08-24, N=6000: "KAYA_SELFTEST: OK
/// (77987.99)" at 103.63s and no exit ever, killed from outside at the
/// bench's 120s cap.
pub const EXIT_GRACE: Duration = Duration::from_secs(3);

/// The exit every fire path leaves by. On Windows `std::process::exit` is
/// `ExitProcess`, which runs LOADER SHUTDOWN, and a wedged dialog/COM thread
/// holds EXIT ITSELF hostage past the grace (measured 2026-08-27: verdict at
/// +24s, grace at +27s, process gone at +64s — docs/traps.md). UNIX IS
/// `_exit` TOO (2026-09-01): a Node host's atexit handlers are V8's teardown
/// while the worker is still executing the app, and two x11 legs printed a
/// verdict then died of SIGSEGV (docs/traps.md, the Node exit entry).
pub(crate) fn harness_exit(code: i32) -> ! {
    crate::exit_hard(code)
}


fn step_ceiling() -> Duration {
    match std::env::var("KAYA_STEP_CEILING_MS").ok().and_then(|v| v.parse::<u64>().ok()) {
        Some(ms) if ms > 0 => Duration::from_millis(ms),
        _ => STEP_CEILING,
    }
}

/// What the watchdog below is waiting on, and since when.
enum Watched {
    /// A step the harness thread entered and has not come back from.
    Step { text: String, entered: Instant },
    /// A verdict already published, waiting on the platform's exit.
    Exit { code: i32, published: Instant },
}

/// The thread that makes those two ceilings real. NOT the harness
/// thread: the whole failure class is the harness thread stuck inside a
/// call that never returns, so the only thread that can report it is one
/// that never enters a step. (crate::stall is the other watchdog and
/// watches the APP thread's unclaimed occurrences.)
struct StepWatchdog {
    watched: std::sync::Arc<std::sync::Mutex<Option<Watched>>>,
}

impl StepWatchdog {
    fn start(ceiling: Duration) -> Self {
        let watched = std::sync::Arc::new(std::sync::Mutex::new(None));
        let weak = std::sync::Arc::downgrade(&watched);
        std::thread::spawn(move || {
            // The run's own end drops the last strong reference, so the
            // watchdog cannot outlive the run it watches.
            while let Some(watched) = weak.upgrade() {
                let now = Instant::now();
                let fire = match &*watched.lock().unwrap() {
                    Some(Watched::Step { text, entered }) if now >= *entered + ceiling => {
                        Some((1, Some(wedge_verdict(text, now - *entered))))
                    }
                    Some(Watched::Exit { code, published }) if now >= *published + EXIT_GRACE => {
                        Some((*code, None))
                    }
                    _ => None,
                };
                drop(watched);
                if let Some((code, verdict)) = fire {
                    match verdict {
                        Some(text) => {
                            // THE WEDGE IS WHAT THE TRACE IS FOR: nobody
                            // else knows what the verb was doing, and the
                            // harness thread is still inside it
                            // (crates/kaya/src/vtrace.rs).
                            crate::vtrace::dump("the step ceiling fired: no verdict");
                            eprintln!("{text}");
                            #[cfg(target_os = "linux")]
                            wedge_stacks();
                        }
                        // NOT a second verdict: the leg's own is
                        // already out, and overwriting it would lose
                        // the answer the run reached.
                        None => eprintln!(
                            "KAYA_HARNESS: the verdict is published and the platform's exit \
                             path has not run {}s later — leaving under the verdict's own \
                             code (the harness exit grace)",
                            EXIT_GRACE.as_secs()
                        ),
                    }
                    harness_exit(code);
                }
                std::thread::sleep(POLL_INTERVAL);
            }
        });
        StepWatchdog { watched }
    }

    fn enter(&self, text: String) {
        *self.watched.lock().unwrap() = Some(Watched::Step { text, entered: Instant::now() });
    }

    fn published(&self, code: i32) {
        *self.watched.lock().unwrap() = Some(Watched::Exit { code, published: Instant::now() });
    }

    fn clear(&self) {
        *self.watched.lock().unwrap() = None;
    }
}

/// What a failed step's CPU was spent on (docs/traps.md, the media_tracks
/// play-through under a load of 121): the main loop's own thread ran or
/// waited for a CPU, the whole machine was short of one, or neither.
#[cfg(target_os = "linux")]
pub(crate) mod cpu {
    use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};
    use std::time::{Duration, Instant};

    static MAIN_LOOP_TID: AtomicI32 = AtomicI32::new(0);
    static SAMPLER_TID: AtomicI32 = AtomicI32::new(0);
    static OVERSLEPT_MS: AtomicU64 = AtomicU64::new(0);
    static OVERSLEPT_WALL_MS: AtomicU64 = AtomicU64::new(0);
    const NAP: Duration = Duration::from_millis(20);

    /// The sampler's nap overslept by more than its own run-queue wait is
    /// time the whole machine was off every CPU, which no guest counter
    /// shows (this VM reports no steal time; measured 2026-10-17).
    pub(crate) fn main_loop_here() {
        // SAFETY: gettid takes no arguments.
        MAIN_LOOP_TID.store(unsafe { libc::gettid() }, Ordering::Relaxed);
        let _ = std::thread::Builder::new().name("kaya-cpu-nap".into()).spawn(|| {
            // SAFETY: gettid takes no arguments.
            SAMPLER_TID.store(unsafe { libc::gettid() }, Ordering::Relaxed);
            loop {
                let at = Instant::now();
                std::thread::sleep(NAP);
                let late = at.elapsed().saturating_sub(NAP).as_millis() as u64;
                if OVERSLEPT_MS.fetch_max(late, Ordering::Relaxed) < late {
                    let wall = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
                    OVERSLEPT_WALL_MS.store(wall.map_or(0, |d| d.as_millis() as u64), Ordering::Relaxed);
                }
            }
        });
    }

    pub(crate) struct Snap {
        at: Instant,
        tid: i32,
        thread: Result<(u64, u64), String>,
        napper: Result<(u64, u64), String>,
        pressure: Result<u64, String>,
    }

    fn schedstat(tid: i32) -> Result<(u64, u64), String> {
        let path = format!("/proc/self/task/{tid}/schedstat");
        let text = std::fs::read_to_string(&path).map_err(|e| format!("{path}: {e}"))?;
        let mut it = text.split_whitespace().map(str::parse::<u64>);
        match (it.next(), it.next()) {
            (Some(Ok(ran)), Some(Ok(waited))) => Ok((ran, waited)),
            _ => Err(format!("{path} reads {:?}", text.trim())),
        }
    }

    fn pressure() -> Result<u64, String> {
        let text = std::fs::read_to_string("/proc/pressure/cpu").map_err(|e| format!("/proc/pressure/cpu: {e}"))?;
        text.lines()
            .find(|l| l.starts_with("some "))
            .and_then(|l| l.split_whitespace().find_map(|f| f.strip_prefix("total=")))
            .and_then(|t| t.parse().ok())
            .ok_or_else(|| format!("/proc/pressure/cpu has no `some ... total=`: {:?}", text.trim()))
    }

    impl Snap {
        pub(crate) fn now() -> Snap {
            OVERSLEPT_MS.store(0, Ordering::Relaxed);
            let tid = MAIN_LOOP_TID.load(Ordering::Relaxed);
            let thread = if tid == 0 { Err("no backend named its main loop's thread".to_owned()) } else { schedstat(tid) };
            let napper = match SAMPLER_TID.load(Ordering::Relaxed) {
                0 => Err("no nap sampler is running".to_owned()),
                nap => schedstat(nap),
            };
            Snap { at: Instant::now(), tid, thread, napper, pressure: pressure() }
        }

        pub(crate) fn elapsed(&self) -> std::time::Duration {
            self.at.elapsed()
        }

        pub(crate) fn account(&self) -> String {
            let wall = self.at.elapsed().as_millis();
            let ms = |ns: u64| ns / 1_000_000;
            let thread = match (&self.thread, &schedstat(self.tid)) {
                (Ok((r0, w0)), Ok((r1, w1))) => format!(
                    "the main loop's thread {} ran {} ms and waited {} ms for a CPU",
                    self.tid,
                    ms(r1.saturating_sub(*r0)),
                    ms(w1.saturating_sub(*w0))
                ),
                (Err(e), _) | (_, Err(e)) => format!("the main loop's thread unread ({e})"),
            };
            let machine = match (&self.pressure, &pressure()) {
                (Ok(p0), Ok(p1)) => format!("some task here stalled for a CPU {} ms of them", p1.saturating_sub(*p0) / 1000),
                (Err(e), _) | (_, Err(e)) => format!("cpu pressure unread ({e})"),
            };
            let nap = match (&self.napper, &schedstat(SAMPLER_TID.load(Ordering::Relaxed))) {
                (Ok((_, w0)), Ok((_, w1))) => format!(
                    "a {} ms nap overslept by up to {} ms, waking at wall_ms {}, while the napping thread waited {} ms for a CPU in all",
                    NAP.as_millis(),
                    OVERSLEPT_MS.load(Ordering::Relaxed),
                    OVERSLEPT_WALL_MS.load(Ordering::Relaxed),
                    ms(w1.saturating_sub(*w0))
                ),
                (Err(e), _) | (_, Err(e)) => format!("the nap sampler unread ({e})"),
            };
            let load = std::fs::read("/proc/loadavg")
                .map_or_else(|e| format!("unreadable: {e}"), |b| String::from_utf8_lossy(&b).into_owned());
            format!(
                "{wall} ms: {thread}; {machine}; {nap}; loadavg {} on {} cpus",
                load.trim(),
                std::thread::available_parallelism().map_or(0, usize::from)
            )
        }
    }
}

/// EVERY THREAD OF THIS PROCESS at the ceiling, and the load the leg ran
/// under, into the leg's log (docs/traps.md, the wedged media_feed leg). The
/// process names any tracer allowed first, for Yama's scope.
#[cfg(target_os = "linux")]
fn wedge_stacks() {
    // SAFETY: prctl with integer arguments only.
    unsafe { libc::prctl(libc::PR_SET_PTRACER, libc::PR_SET_PTRACER_ANY, 0, 0, 0) };
    let load = std::fs::read_to_string("/proc/loadavg").unwrap_or_else(|e| format!("unreadable: {e}\n"));
    let pressure =
        std::fs::read_to_string("/proc/pressure/cpu").unwrap_or_else(|e| format!("unreadable: {e}\n"));
    eprint!("KAYA_HARNESS: loadavg at the ceiling: {load}KAYA_HARNESS: cpu pressure at the ceiling:\n{pressure}");
    eprintln!(
        "{}",
        ceiling_capture("processes at the ceiling", "ps", &["-eo", "pid,stat,pcpu,etimes,nlwp,comm", "--sort=-pcpu"])
    );
    let pid = std::process::id().to_string();
    eprintln!("{}", ceiling_capture("thread stacks at the ceiling", "eu-stack", &["-m", "-b", "-p", &pid]));
}

/// One diagnostic command at the ceiling, its pipes drained WHILE it runs
/// and bounded at 10 s (docs/traps.md, the wedged media_feed leg: a pipe
/// read only after exit).
#[cfg(all(unix, any(target_os = "linux", test)))]
fn ceiling_capture(what: &str, program: &str, args: &[&str]) -> String {
    use std::io::Read;
    let child = std::process::Command::new(program)
        .args(args)
        .env_remove("DEBUGINFOD_URLS")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => return format!("KAYA_HARNESS: no {what}: {program} did not start: {e}"),
    };
    fn drain<R: Read + Send + 'static>(pipe: Option<R>) -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut bytes);
            }
            bytes
        })
    }
    let out = drain(child.stdout.take());
    let err = drain(child.stderr.take());
    let started = Instant::now();
    let mut status = None;
    while started.elapsed() < Duration::from_secs(10) {
        if let Ok(Some(s)) = child.try_wait() {
            status = Some(s);
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let ended = match status {
        Some(s) => format!("{program}, exit {s}, {} ms", started.elapsed().as_millis()),
        None => {
            let _ = child.kill();
            let _ = child.wait();
            format!("{program} ran past 10 s and was killed; what it wrote before that follows")
        }
    };
    let out = out.join().unwrap_or_default();
    let err = err.join().unwrap_or_default();
    format!(
        "KAYA_HARNESS: {what} ({ended}):\n{}{}",
        String::from_utf8_lossy(&out),
        String::from_utf8_lossy(&err)
    )
}

/// The sentence a wedged step ends its run with. It prints only what it
/// measured — which step was entered, how long ago, and that nothing has come
/// back — and says out loud that it cannot tell a wedged UI thread from a slow
/// one. ONE SENTENCE, THREE HARNESSES: KayaSwiftUI.swift's `kayaWedgeVerdict`
/// and KayaCompose.kt's `wedgeVerdict` are the same text.
fn wedge_verdict(step: &str, waited: Duration) -> String {
    format!(
        "KAYA_SELFTEST: FAILED (no verdict — the harness entered step {step} {:.1}s ago \
         and has not come back from it. A step blocks in its hop to the platform's UI \
         thread, so nothing answered from there; a wedged UI thread and a merely slow \
         one look the same from here and this does not claim to tell them apart. Ended \
         by the harness step ceiling, which is the cover a step's own retry deadline \
         cannot give: that one is read only after a step returns.)",
        waited.as_secs_f64()
    )
}

/// `$TMP` and `$PID` in a scene path. THE THIRD SITE, with
/// KayaSwiftUI.swift's and KayaCompose.kt's copies — check-verbs polices all
/// three, and an interpreter that leaves a token alone uses it as a LITERAL
/// path segment. `$TMP` is `std::env::temp_dir`, which is what a Rust guest's
/// own file API returns. WHOLE NAMES, not prefixes, or `$TMP` eats the front
/// of `$TMPDIR` (docs/traps.md).
fn expand_path(path: &str) -> String {
    let tmp = std::env::temp_dir();
    let tmp = tmp.to_string_lossy();
    let pid = std::process::id().to_string();
    let mut out = String::with_capacity(path.len());
    let mut rest = path;
    while let Some(at) = rest.find('$') {
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        let end = after
            .find(|c: char| !c.is_ascii_uppercase() && c != '_')
            .unwrap_or(after.len());
        match &after[..end] {
            // BOTH separators: Windows' temp_dir ends in a BACKSLASH, so
            // trimming only '/' left "…\\Temp\\" and the scene's own '/'
            // made "…\\Temp\\/kaya-picked-N", which
            // SHCreateItemFromParsingName rejects outright while POSIX
            // shrugs at "//" (docs/traps.md).
            "TMP" => out.push_str(tmp.trim_end_matches(['/', '\\'])),
            "PID" => out.push_str(&pid),
            other => {
                out.push('$');
                out.push_str(other);
            }
        }
        rest = &after[end..];
    }
    out.push_str(rest);
    // The SCENE writes POSIX separators, because tools/scenes/*.steps is
    // one file serving five platforms (CLAUDE.md, invariant 6); the
    // shell's parsing-name wants backslashes.
    #[cfg(windows)]
    let out = out.replace('/', "\\");
    out
}

/// A seed's argument as the stage receives it: a PATH only for the kinds that
/// name files, and every other kind's content untouched, since Windows' path
/// rewrite turned an html seed's `</b>` into `<\b>` (the WinUI rich document
/// arm, 2026-11-11).
fn seed_argument(kind: &str, arg: &str) -> String {
    if matches!(kind, "image" | "files") { expand_path(arg) } else { arg.to_owned() }
}

#[cfg(test)]
mod expand_tests {
    use super::expand_path;

    #[test]
    fn only_file_seeds_are_paths() {
        assert_eq!(super::seed_argument("html", "<b>$TMP</b>"), "<b>$TMP</b>");
        assert_eq!(super::seed_argument("text", "a/b $PID"), "a/b $PID");
        assert_ne!(super::seed_argument("files", "$PID"), "$PID");
    }

    #[test]
    fn whole_names_only() {
        // The prefix trap: $TMPDIR is not $TMP followed by DIR. An
        // unknown name survives INTACT so the caller's check can name
        // the token that is actually wrong.
        assert_eq!(expand_path("$TMPDIR/x"), "$TMPDIR/x");
        assert_eq!(expand_path("$NOPE"), "$NOPE");
        assert!(!expand_path("$TMP/a").contains('$'));
    }

    #[test]
    fn expands_mid_segment() {
        // $PID is not its own path segment — it is a suffix on one, which
        // a split-on-slash expander gets wrong.
        let got = expand_path("$TMP/kaya-picked-$PID");
        assert!(got.contains(&format!("kaya-picked-{}", std::process::id())));
        assert!(!got.contains('$'));
    }

    #[test]
    fn no_doubled_separator_after_tmp() {
        // The one that broke Windows: temp_dir ends in a separator
        // there, so a naive join produces "…\\Temp\\/name".
        let got = expand_path("$TMP/kaya-picked-1");
        assert!(!got.contains("//"), "{got}");
        assert!(!got.contains("\\/"), "{got}");
        assert!(got.ends_with("kaya-picked-1"), "{got}");
    }

    #[test]
    fn agrees_with_the_guest() {
        // The scene's premise: guest and harness are one process and
        // compute the same path with no runner involvement.
        assert!(expand_path("$TMP").starts_with(
            std::env::temp_dir().to_string_lossy().trim_end_matches('/')
        ));
    }
}

/// `{fmt:<kind> <value> <length>}` inside an expected string is what THIS
/// platform's formatter writes for that input, asked of the stage
/// independently of the core's door (docs/compliance-plan.md §4, R9):
/// `{fmt:date 2026-09-07 medium}`, `{fmt:time 08:30 short}`,
/// `{fmt:date_time 2026-09-07T08:30 medium}`, `{fmt:number 1234567.891 medium}`,
/// `{fmt:percent 0.256 medium}`, `{fmt:currency 1234567.89:USD medium}`,
/// `{fmt:date_weekday 2026-09-07}`, and `{fmt:field 12.5 0.5}`, a number
/// field's text for that value at that step (docs/number-field-plan.md §3
/// rule 5). A placeholder the platform cannot
/// answer is a refusal naming it, never an empty expectation.
pub(crate) fn expand_template<S: Stage + ?Sized>(stage: &S, want: &str) -> Result<String, String> {
    let want = &expand_media(stage, want)?;
    let mut out = String::new();
    let mut rest = want.as_str();
    while let Some(start) = rest.find("{fmt:") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 5..];
        let Some(end) = after.find('}') else {
            return Err(format!("unterminated {{fmt:…}} in {want:?}"));
        };
        let spec: Vec<&str> = after[..end].split_whitespace().collect();
        let (kind, value, length) = match spec.as_slice() {
            ["date_weekday", value] => ("date_weekday", *value, "medium"),
            [kind, value, length] => (*kind, *value, *length),
            _ => return Err(format!("{{fmt:{}}} wants a kind, a value and a length", after[..end].trim())),
        };
        if !["date", "time", "date_time", "number", "percent", "currency", "date_weekday", "field"].contains(&kind) {
            return Err(format!("{{fmt:{kind} …}}: the kinds are date, time, date_time, number, percent, currency, date_weekday, field"));
        }
        if kind == "field" {
            if !length.parse::<f64>().is_ok_and(|step| step > 0.0) {
                return Err(format!("{{fmt:field {value} {length}}}: the third word is the field's step, a number above 0"));
            }
        } else if !["short", "medium", "long"].contains(&length) {
            return Err(format!("{{fmt:{kind} {value} {length}}}: the lengths are short, medium, long"));
        }
        let answer = stage.formatted(kind, value, length);
        if answer.is_empty() {
            return Err(format!("this platform's formatter answered nothing for {{fmt:{kind} {value} {length}}}"));
        }
        out.push_str(&answer);
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// `{media:<item>|<the line where it plays>}` (docs/media-plan.md §7a, the
/// lane tables): the stage's refusal line where its platform's table names
/// the item, the scene's own text everywhere else.
pub(crate) fn expand_media<S: Stage + ?Sized>(stage: &S, want: &str) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = want;
    while let Some(start) = rest.find("{media:") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 7..];
        let Some(end) = after.find('}') else {
            return Err(format!("unterminated {{media:…}} in {want:?}"));
        };
        let Some((item, plays)) = after[..end].split_once('|') else {
            return Err(format!("{{media:{}}} wants <item>|<text>", &after[..end]));
        };
        match stage.media_refusal(item) {
            Some(reason) => out.push_str(&format!("failed {reason}, can_play no")),
            None => out.push_str(plays),
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    expand_captions(stage, &out)
}

/// `{captions:<item>|<the listing where it is exposed>}` (docs/media-plan.md
/// §7a, settled 2026-09-30): `captions none` where this platform's table says
/// the item's embedded caption track is not exposed, the scene's own text
/// everywhere else.
pub(crate) fn expand_captions<S: Stage + ?Sized>(stage: &S, want: &str) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = want;
    while let Some(start) = rest.find("{captions:") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 10..];
        let Some(end) = after.find('}') else {
            return Err(format!("unterminated {{captions:…}} in {want:?}"));
        };
        let Some((item, listed)) = after[..end].split_once('|') else {
            return Err(format!("{{captions:{}}} wants <item>|<text>", &after[..end]));
        };
        out.push_str(if stage.captions_absent(item) { "captions none" } else { listed });
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// The script of a label's LETTERS: the first script a letter belongs to,
/// digits, marks and punctuation skipped, so an Arabic date with Latin
/// digits (glibc's ar_EG) still reads Arab. None when nothing is a letter.
pub(crate) fn script_of(text: &str) -> Option<&'static str> {
    for c in text.chars() {
        let u = c as u32;
        let script = match u {
            0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF => "Arab",
            0x0590..=0x05FF | 0xFB1D..=0xFB4F => "Hebr",
            0x0041..=0x005A | 0x0061..=0x007A | 0x00C0..=0x024F | 0x1E00..=0x1EFF => "Latn",
            _ => continue,
        };
        // Arabic-Indic digits and the Arabic day period sit in the Arab
        // block but are not letters; skip digits, keep the rest.
        if c.is_ascii_digit() || (0x0660..=0x0669).contains(&u) || (0x06F0..=0x06F9).contains(&u) {
            continue;
        }
        return Some(script);
    }
    None
}

/// THE ONE WAITING RESOLVER (docs/HACKING.md, "A target waits to resolve"):
/// every Target a step carries resolves here before the step runs. A
/// `kind@id` target that names no live widget yet, and an ACTION's
/// `kind#index` past its registry, are retried until they resolve or
/// `deadline` passes, an action's as an observation's (the maintainer,
/// 2026-12-04; docs/traps.md, a click on a row the step before it creates).
/// An observation's index target is the backend read's own business, as
/// before. tools/check-verbs.py holds the runner to this one door.
fn await_targets(stage: &impl Stage, step: &mut Step, deadline: Instant) -> Result<(), String> {
    let acts = !step.is_assertion();
    let began = Instant::now();
    for t in step.targets_mut() {
        if t.id.is_none() && !acts {
            continue;
        }
        let authored = *t;
        vtrace::note("resolve", format_args!("-> waiting for {}", target_spec(&authored)));
        let mut tries = 0u32;
        loop {
            tries += 1;
            let hit = match authored.id {
                Some(_) => rebind::resolve_one(stage, &authored),
                None => try_resolve(authored.index, stage.kind_count(authored.kind)).map(|_| authored.index),
            };
            if let Some(index) = hit {
                vtrace::attempt("resolve", tries, format_args!("<- resolved to index {index}"));
                *t = Target { kind: authored.kind, index, id: None, keys: None };
                break;
            }
            vtrace::attempt("resolve", tries, format_args!("<- not yet"));
            if Instant::now() >= deadline || crate::fault::latched().is_some() {
                return Err(unresolved_target(stage, &authored, began.elapsed()));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    Ok(())
}

/// The waiting resolver's miss: the target as the scene spells it, the time
/// waited, and what the backend's registry held, each read at the miss. The
/// interpreters print the same sentence (kayaUnresolvedTarget).
fn unresolved_target(stage: &impl Stage, t: &Target, waited: Duration) -> String {
    let spec = target_spec(t);
    let kind = spec.split(['#', '@']).next().unwrap_or_default().to_owned();
    let held = stage.kind_count(t.kind);
    let census = match (t.id, t.keys) {
        (None, _) => String::new(),
        (Some(id), Some(keys)) if stage.resolve_id(t.kind, id, None).is_some() => {
            format!(", a live one carries a11y_id \"{id}\" but none is keyed [{keys}]")
        }
        (Some(id), _) => format!(", no live one carrying a11y_id \"{id}\""),
    };
    format!("no such target {spec} after {}ms: the {kind} registry holds {held}{census}", waited.as_millis())
}

fn poll(eval: impl FnMut() -> Result<String, String>) -> Result<String, String> {
    poll_inner(None, eval)
}

/// `poll` with every ATTEMPT on the verb trace — only the last of them
/// survives anywhere else, in the failure sentence
/// (crates/kaya/src/vtrace.rs). ONE BODY with `poll`, so the retry
/// semantics cannot differ between a traced verb and an untraced one.
fn poll_named(
    verb: &'static str,
    eval: impl FnMut() -> Result<String, String>,
) -> Result<String, String> {
    poll_inner(Some(verb), eval)
}

/// The poll slice an observation with a kind@id target runs in: its poll
/// gives up at the slice's end so the runner can re-resolve the ids, and
/// the step's one POLL_DEADLINE spans every slice.
mod rebind {
    use super::{Stage, Step, Target};
    use std::cell::Cell;
    use std::time::{Duration, Instant};

    pub(super) const SLICE: Duration = Duration::from_millis(500);

    thread_local! {
        static ARMED: Cell<Option<(Instant, Instant)>> = const { Cell::new(None) };
        static CUT: Cell<bool> = const { Cell::new(false) };
    }

    pub(super) fn arm(deadline: Instant) {
        ARMED.set(Some((deadline, (Instant::now() + SLICE).min(deadline))));
        CUT.set(false);
    }

    /// Whether a poll inside the step gave up at the slice's end.
    pub(super) fn disarm() -> bool {
        ARMED.set(None);
        CUT.replace(false)
    }

    /// (deadline, slice end) for a poll starting now.
    pub(super) fn window(fallback: Instant) -> (Instant, Option<Instant>) {
        match ARMED.get() {
            Some((deadline, slice)) => (deadline, Some(slice)),
            None => (fallback, None),
        }
    }

    pub(super) fn cut() {
        CUT.set(true);
    }

    /// The authored step with every kind@id target resolved once, or None
    /// when one of them resolves to nothing right now.
    pub(super) fn resolve(stage: &impl Stage, authored: &Step) -> Option<Step> {
        let mut fresh = authored.clone();
        for t in fresh.targets_mut() {
            if t.id.is_none() {
                continue;
            }
            let index = resolve_one(stage, t)?;
            *t = Target { kind: t.kind, index, id: None, keys: None };
        }
        Some(fresh)
    }

    /// The one route a kind@id target takes to the backend, keys and all.
    pub(super) fn resolve_one(stage: &impl Stage, t: &Target) -> Option<isize> {
        let id = t.id?;
        stage.resolve_id(t.kind, id, t.keys)
    }

    pub(super) fn specs(step: &Step) -> String {
        step.clone().targets_mut().iter().map(|t| super::target_spec(t)).collect::<Vec<_>>().join(", ")
    }
}

fn poll_inner(
    verb: Option<&'static str>,
    mut eval: impl FnMut() -> Result<String, String>,
) -> Result<String, String> {
    let (deadline, slice) = rebind::window(Instant::now() + POLL_DEADLINE);
    let mut tries = 0u32;
    loop {
        let outcome = eval();
        if let Some(verb) = verb {
            tries += 1;
            match &outcome {
                Ok(o) if o.is_empty() => vtrace::attempt(verb, tries, format_args!("<- ok")),
                Ok(o) => vtrace::attempt(verb, tries, format_args!("<- ok: {o}")),
                Err(e) => vtrace::attempt(verb, tries, format_args!("<- not yet: {e}")),
            }
        }
        // A LATCHED FAULT ENDS THE WAIT: nothing more will be applied,
        // so the rest of POLL_DEADLINE is dead time — the "six steps took
        // EXACTLY 15.0s" shape one layer down.
        if outcome.is_ok() || Instant::now() >= deadline || crate::fault::latched().is_some() {
            return outcome;
        }
        if slice.is_some_and(|end| Instant::now() >= end) {
            rebind::cut();
            return outcome;
        }
        std::thread::sleep(POLL_INTERVAL);
    }
}

/// The picker's state, ON THE RECORD. "the picker listed six stale
/// siblings" is this family's exact failure face (docs/deferred.md's
/// iOS-sheets WATCH entry) and the read that saw it is discarded
/// everywhere else.
/// How long a dialog verb waits for the panel a menu item asked for: WinUI
/// presents it a dispatcher turn or more after the app's transaction, so a
/// verb straight after `menu_activate` found none live (editor.steps' rich
/// tab, the windows lane, 2026-11-11).
const DIALOG_APPEARS_WITHIN: std::time::Duration = std::time::Duration::from_secs(5);

fn traced_file_dialog_state(
    verb: &'static str,
    stage: &impl Stage,
) -> Option<(String, Vec<String>)> {
    let until = std::time::Instant::now() + DIALOG_APPEARS_WITHIN;
    let mut state = stage.file_dialog_state();
    while state.is_none() && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(50));
        state = stage.file_dialog_state();
    }
    match &state {
        Some((where_, rows)) => vtrace::note(
            verb,
            format_args!("<- stage.file_dialog_state at {where_:?} listing {rows:?}"),
        ),
        None => vtrace::note(verb, format_args!("<- stage.file_dialog_state: none is live")),
    }
    state
}

/// Its save-panel half.
fn traced_save_dialog_state(verb: &'static str, stage: &impl Stage) -> Option<(String, String)> {
    let until = std::time::Instant::now() + DIALOG_APPEARS_WITHIN;
    let mut state = stage.save_dialog_state();
    while state.is_none() && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(50));
        state = stage.save_dialog_state();
    }
    match &state {
        Some((where_, name)) => vtrace::note(
            verb,
            format_args!("<- stage.save_dialog_state at {where_:?} naming {name:?}"),
        ),
        None => vtrace::note(verb, format_args!("<- stage.save_dialog_state: none is live")),
    }
    state
}

/// `expect_ink`'s probe points: `x,y` pairs in hundredths of the canvas's
/// own box (docs/canvas-plan.md §7.2). The BACKENDS parse this rather
/// than the runner, because each one samples in its own surface's
/// coordinates. An unparseable pair is dropped, and an empty answer is
/// what the backend reports as "no probe points".
pub fn probe_points(spec: &str) -> Vec<(f64, f64)> {
    spec.split_whitespace()
        .filter_map(|pair| {
            let (x, y) = pair.split_once(',')?;
            Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
        })
        .collect()
}

pub fn try_resolve(index: isize, len: usize) -> Option<usize> {
    if index < 0 {
        len.checked_sub(index.unsigned_abs())
    } else {
        let i = index as usize;
        (i < len).then_some(i)
    }
}

pub fn resolve(index: isize, len: usize) -> usize {
    if index < 0 {
        len.checked_sub(index.unsigned_abs())
            .unwrap_or_else(|| panic!("kaya: harness target #last of an empty registry"))
    } else {
        let i = index as usize;
        assert!(i < len, "kaya: harness target #{index} of {len}");
        i
    }
}

#[cfg(test)]
mod tests {
    fn bar_menu(title: &str, items: &[(&str, &str, &str)]) -> BarMenu {
        BarMenu {
            title: title.to_owned(),
            items: items
                .iter()
                .map(|(label, chord, role)| BarItem {
                    label: (*label).to_owned(),
                    chord: (*chord).to_owned(),
                    role: (*role).to_owned(),
                })
                .collect(),
        }
    }

    #[test]
    fn expect_menu_bar_parses_titles_and_refuses_none() {
        let steps = parse("expect_menu_bar \"File\" \"Edit\"").unwrap();
        assert_eq!(steps, vec![Step::ExpectMenuBar(vec!["File".into(), "Edit".into()])]);
        assert!(parse("expect_menu_bar").is_err());
        assert!(parse("expect_menu_bar File").is_err());
    }

    #[test]
    fn menu_bar_verdict_names_each_defect() {
        let want = vec!["File".to_owned(), "Edit".to_owned()];
        let good = vec![
            bar_menu("kaya", &[]),
            bar_menu("File", &[("Save", "primary+s", ""), ("Close", "primary+w", "")]),
            bar_menu("Edit", &[("Copy", "primary+c", "copy")]),
        ];
        assert_eq!(
            menu_bar_verdict(&want, &good, true),
            Ok("menu bar \"File\" \"Edit\" each once".to_owned())
        );
        let mut doubled = good.clone();
        doubled.push(bar_menu("File", &[]));
        assert!(menu_bar_verdict(&want, &doubled, true).unwrap_err().contains("\"File\" 2 times"));
        let reversed = vec![good[0].clone(), good[2].clone(), good[1].clone()];
        assert!(menu_bar_verdict(&want, &reversed, true).unwrap_err().contains("puts \"Edit\" before"));
        assert!(menu_bar_verdict(&["Sort".to_owned()], &good, true).unwrap_err().contains("has no \"Sort\""));
        let twice = vec![bar_menu("Edit", &[("Copy", "primary+c", "copy"), ("Copy", "primary+c", "")])];
        assert!(menu_bar_verdict(&[], &twice, true).unwrap_err().contains("shows \"Copy\" 2 times"));
        let chord = vec![
            bar_menu("File", &[("New", "primary+n", "")]),
            bar_menu("Window", &[("New Window", "primary+n", "")]),
        ];
        assert!(menu_bar_verdict(&[], &chord, true).unwrap_err().contains("gives primary+n"));
        let bare = vec![bar_menu("Edit", &[("Copy", "", "copy")])];
        assert!(menu_bar_verdict(&[], &bare, true).unwrap_err().contains("carries no chord"));
        assert!(menu_bar_verdict(&[], &bare, false).is_ok());
    }

    #[test]
    fn an_empty_record_variable_does_not_linger() {
        use super::lingers;
        let set = || Some(std::ffi::OsString::from("1"));
        let empty = || Some(std::ffi::OsString::new());
        assert!(!lingers(None, None));
        assert!(!lingers(empty(), empty()));
        assert!(lingers(set(), None));
        assert!(lingers(empty(), set()));
    }

    /// A ceiling command that writes more than a pipe holds still exits
    /// and is read whole (docs/traps.md, the wedged media_feed leg).
    #[cfg(unix)]
    #[test]
    fn ceiling_capture_drains_a_large_output() {
        let started = Instant::now();
        let text = ceiling_capture("bytes", "head", &["-c", "1000000", "/dev/zero"]);
        assert!(started.elapsed() < Duration::from_secs(5), "{}", &text[..text.len().min(200)]);
        assert!(text.contains("head, exit"), "{}", &text[..text.len().min(200)]);
        assert!(text.len() >= 1_000_000, "read {} bytes", text.len());
    }

    use super::*;
    use std::sync::Mutex;
    use std::sync::mpsc::Sender;

    /// THE VERDICT FILE IS NEVER SEEN EMPTY (docs/traps.md, the act-two
    /// verdict race): the runner polls it every 100ms, so it is written
    /// under another name and renamed into place. Read out of this file's
    /// own text, since the race is a shape and not a value.
    #[test]
    fn the_act_two_verdict_is_published_by_rename() {
        let src = include_str!("harness.rs");
        let body = src
            .split("fn write_act_two_verdict(")
            .nth(1)
            .expect("write_act_two_verdict is still here");
        let body = &body[..body.find("\n}\n").expect("the function closes")];
        assert!(body.contains("fs::rename("), "the verdict is no longer renamed into place");
        // concat! keeps the refused spelling off one line of this test.
        let straight = concat!("fs::write(&", "path,");
        assert!(!body.contains(straight), "the verdict is written straight to the polled path again");
    }

    /// THE SPLIT THE WHOLE SECOND ACT RESTS ON (docs/tasks-s9-plan.md
    /// R6a): line-oriented, so the three harnesses agree; anything after
    /// the `relaunch` line is act two, verbatim, and a scene with none
    /// answers None. check-steps holds the SHAPE this reads.
    #[test]
    fn act_two_is_the_lines_after_a_bare_relaunch() {
        assert_eq!(act_two_source("expect_entries 0\nexpect_entries 1\n"), None);
        assert_eq!(
            act_two_source("expect_entries 0\nrelaunch\nexpect_entries 1\nback\n"),
            Some("expect_entries 1\nback\n".to_string())
        );
        // Indented, and with a comment above it: the split trims.
        assert_eq!(
            act_two_source("# c\n  relaunch  \nexpect_entries 1"),
            Some("expect_entries 1".to_string())
        );
        // A relaunch with nothing after it has no act two, which is what
        // makes the marker's refusal reachable. A COMMENT-ONLY tail is
        // still Some here — this split is textual, and refusing an act
        // two with no STATEMENT is check-steps' clause, not the
        // harness's.
        assert_eq!(act_two_source("expect_entries 0\nrelaunch\n\n  \n"), None);
        // THE DOOR RIDES BESIDE THE VERB (docs/tasks-s4-plan.md P5): a
        // whole-line match would split nothing here and the step would
        // fail with "relaunch ran with no act two" — measured on the
        // linux lane 2026-09-09, before this line existed.
        assert_eq!(
            act_two_source("expect_entries 0\nrelaunch launch\nexpect_entries 1\n"),
            Some("expect_entries 1\n".to_string())
        );
        assert_eq!(
            act_two_source("  relaunch launch  \nexpect_pref week_start \"1\""),
            Some("expect_pref week_start \"1\"".to_string())
        );
        assert!(act_two_source("expect_entries 0\nrelaunch\n#done\n").is_some());
    }

    /// THE MARKER'S REFUSALS, both of them: no act two, and no directory
    /// from the core. Each names what to do, because act one publishes it
    /// as its own verdict and the runner prints it.
    #[test]
    fn a_marker_with_nothing_to_write_says_which_half_is_missing() {
        let no_steps = write_marker(None).unwrap_err();
        assert!(no_steps.contains("no act two"), "{no_steps}");
        // KAYA_ACT2_DIR is set by the core at startup and by nothing in
        // this suite, so this is the "the core could not resolve it" arm.
        assert!(std::env::var_os(crate::act2::ENV_DIR).is_none());
        let two = ActTwo { scene: "tasks".into(), steps: "expect_entries 1".into() };
        let no_dir = write_marker(Some(&two)).unwrap_err();
        assert!(no_dir.contains(crate::act2::ENV_DIR), "{no_dir}");
    }

    #[test]
    fn scripts_parse_and_grammar_round_trips() {
        for scene in ["entry", "gallery", "todos", "reorder", "feed", "align", "menus", "1"] {
            parse(script(scene).unwrap()).unwrap();
        }
        let steps = parse(
            "# c\nsettle 5; click button#last\ntoggle checkbox#0 on\n\
             set_value slider#0 0.75;set_text entry#0 \"a b\"\nexpect label#1 \"x\"",
        )
        .unwrap();
        assert_eq!(steps.len(), 6);
        assert_eq!(steps[1], Step::Click(Target { kind: TargetKind::Button, index: -1, id: None, keys: None }));
        assert_eq!(
            steps[4],
            Step::SetText(Target { kind: TargetKind::Entry, index: 0, id: None, keys: None }, "a b".into())
        );
        assert!(parse("warp reality#0").is_err());
        assert_eq!(resolve(-1, 3), 2);
        assert_eq!(resolve(1, 3), 1);
        // The quoted-string escapes, byte-exact, including unknown ones
        // passing through verbatim. All three interpreters must match.
        assert_eq!(
            parse(r#"set_text textarea#0 "a\r\nb\nc\\d\qe""#).unwrap()[0],
            Step::SetText(
                Target { kind: TargetKind::Textarea, index: 0, id: None, keys: None },
                "a\r\nb\nc\\d\\qe".into()
            )
        );
        assert_eq!(
            parse("expect_shares column#1 \"25,75\"").unwrap()[0],
            Step::ExpectShares(
                Target { kind: TargetKind::Column, index: 1, id: None, keys: None },
                "25,75".into()
            )
        );
    }

    /// The runtime half of `targets_mut`'s drag arm (docs/traps.md: A
    /// Step's SECOND Target was never normalized).
    #[test]
    fn a_drag_normalizes_both_ends() {
        let mut step = parse("drag label@row[c] to label@row[a] before").unwrap()
            .pop()
            .unwrap();
        let named: Vec<(Option<&str>, Option<&str>)> =
            step.targets_mut().iter().map(|t| (t.id, t.keys)).collect();
        assert_eq!(
            named,
            vec![(Some("row"), Some("c")), (Some("row"), Some("a"))],
            "a drag's source AND destination must both be normalizable"
        );
    }

    /// Where a drop lands across its target: `drag ... at N%` and
    /// `expect_drop_at`, and the reading both harness halves compare.
    #[test]
    fn a_drop_lands_at_a_percent_across() {
        let step = parse("drag label#0 to label#1 at 25%").unwrap().pop().unwrap();
        assert!(matches!(step, Step::Drag(_, _, None, Some(25))), "{step:?}");
        let step = parse("drag label@row[c] to label@row[a] before at 75%").unwrap().pop().unwrap();
        assert!(matches!(step, Step::Drag(_, _, Some(true), Some(75))), "{step:?}");
        let step = parse("drag label#0 to label#1").unwrap().pop().unwrap();
        assert!(matches!(step, Step::Drag(_, _, None, None)), "{step:?}");
        for bad in ["drag label#0 to label#1 at 0%", "drag label#0 to label#1 at 100%",
                    "drag label#0 to label#1 at 25", "drag label#0 to label#1 at x%"] {
            parse(bad).unwrap_err();
        }
        assert!(matches!(parse("expect_drop_at label#1 25%").unwrap()[0], Step::ExpectDropAt(_, 25)));
        parse("expect_drop_at label#1").unwrap_err();
        assert_eq!(drop_across_read("50 of 200"), Some(25));
        assert_eq!(drop_across_read("149.6 of 200"), Some(75));
        assert_eq!(drop_across_read("no drop on it yet"), None);
        assert_eq!(drop_across_read("5 of 0"), None);
    }

    /// The panes grammar and the two-pane derivation
    /// (docs/multicolumn-plan.md D4).
    #[test]
    fn panes_grammar_and_derivation() {
        for good in ["regular/0", "regular/0,1,2", "compact/2", "unknown/0"] {
            check_panes_reading(good).unwrap();
        }
        for bad in ["regular", "wide/0", "regular/a", "regular/2,1", "regular/1,1"] {
            check_panes_reading(bad).unwrap_err();
        }
        assert_eq!(parse("expect_panes").unwrap()[0], Step::ExpectPanes(None));
        assert_eq!(
            parse("expect_panes \"regular/0,1\"").unwrap()[0],
            Step::ExpectPanes(Some("regular/0,1".into()))
        );
        parse("expect_panes \"regular/1,0\"").unwrap_err();
        assert_eq!(panes_positions("split", 0), "0");
        assert_eq!(panes_positions("split", 2), "0,2");
        assert_eq!(panes_positions("stacked", 0), "0");
        assert_eq!(panes_positions("stacked", 2), "2");
    }

    /// THE SAVE VERBS' GRAMMAR, and the refusals that matter — each a
    /// mistake that would otherwise be SILENT: a name with a space
    /// asserts against its first word, and `file_save save` would parse
    /// as something and press nothing.
    #[test]
    fn expect_checked_reads_a_checkbox_only() {
        assert!(matches!(
            parse("expect_checked checkbox@favorite on").unwrap()[0],
            Step::ExpectChecked(_, true)
        ));
        assert!(matches!(parse("expect_checked checkbox#0 off").unwrap()[0], Step::ExpectChecked(_, false)));
        for bad in ["expect_checked label#0 on", "expect_checked checkbox#0 yes", "expect_checked checkbox#0"] {
            parse(bad).unwrap_err();
        }
    }

    #[test]
    fn picker_verbs_parse_fixed_digits_only() {
        let steps = parse(
            "set_date date_picker#0 2026-09-04\nset_time time_picker#1 14:30\n\
             expect_picker date_picker#0 \"2026-09-04\"\nexpect_picker time_picker#1 \"14:30\"\n",
        )
        .unwrap();
        assert!(matches!(
            steps[0],
            Step::SetDate(Target { kind: TargetKind::DatePicker, index: 0, .. }, d)
                if d == crate::Date::new(2026, 9, 4).unwrap()
        ));
        assert!(matches!(
            steps[1],
            Step::SetTime(Target { kind: TargetKind::TimePicker, index: 1, .. }, t)
                if t == crate::Time::new(14, 30).unwrap()
        ));
        assert!(matches!(&steps[2], Step::ExpectPicker(_, s) if s == "2026-09-04"));
        assert!(matches!(&steps[3], Step::ExpectPicker(_, s) if s == "14:30"));
        // Not a date, not a time, not fixed digits: each refused by name.
        for bad in [
            "set_date date_picker#0 2026-02-30",
            "set_date date_picker#0 9/4/2026",
            "set_time time_picker#0 24:00",
            "set_time time_picker#0 2:30",
            "expect_picker date_picker#0 \"Sep 4\"",
        ] {
            assert!(parse(bad).is_err(), "{bad} parsed");
        }
    }

    #[test]
    fn color_verbs_parse_eight_capital_hex_digits_only() {
        let steps = parse(
            "set_color color_picker#0 E01B2480\nexpect_color color_picker@swatch[b] \"336699FF\"\n\
             expect_ink color_picker#0 \"center = light 3584E4 dark 3584E4\"\n",
        )
        .unwrap();
        assert!(matches!(
            steps[0],
            Step::SetColor(Target { kind: TargetKind::ColorPicker, index: 0, .. }, c)
                if c == crate::Color::rgba(0xE0, 0x1B, 0x24, 0x80)
        ));
        assert!(matches!(&steps[1], Step::ExpectColor(_, s) if s == "336699FF"));
        assert!(matches!(&steps[2], Step::ExpectInk(_, p, _) if p == "center"));
        for bad in [
            "set_color color_picker#0 336699",
            "set_color color_picker#0 #336699FF",
            "set_color color_picker#0 GG6699FF",
            "expect_color color_picker#0 \"336699ff\"",
            "expect_color color_picker#0 \"blue\"",
            "expect_ink color_picker#0 \"50,50 = light 3584E4 dark 3584E4\"",
            "expect_ink canvas#0 \"center = light 3584E4 dark 3584E4\"",
        ] {
            assert!(parse(bad).is_err(), "{bad} parsed");
        }
    }

    #[test]
    fn save_verbs_parse() {
        assert_eq!(
            parse("expect_save_dialog $TMP/kaya-save-$PID copy").unwrap()[0],
            Step::ExpectSaveDialog("$TMP/kaya-save-$PID".into(), "copy".into())
        );
        assert_eq!(
            parse("file_dialog_name final").unwrap()[0],
            Step::FileDialogName("final".into())
        );
        assert_eq!(parse("file_save").unwrap()[0], Step::FileSave(true));
        assert_eq!(parse("file_save cancel").unwrap()[0], Step::FileSave(false));
        assert!(parse("expect_save_dialog somewhere").is_err());
        assert!(parse("expect_save_dialog a b c").is_err());
        assert!(parse("file_dialog_name a b").is_err());
        assert!(parse("file_dialog_name").is_err());
        assert!(parse("file_save save").is_err());
        // Actions are silent, observations are not — the same split the
        // rest of the grammar keeps.
        assert!(!Step::FileSave(true).is_assertion());
        assert!(!Step::FileDialogName("x".into()).is_assertion());
        assert!(Step::ExpectSaveDialog("d".into(), "n".into()).is_assertion());
    }

    /// Shares are percentages of the children's *sum*, so container
    /// spacing and padding stay out of the number.
    #[test]
    fn shares_are_percentages_of_the_child_sum() {
        assert_eq!(shares(&[78.0, 234.0]), "25,75");
        // Same split, different absolute metrics: the whole point.
        assert_eq!(shares(&[7.8, 23.4]), "25,75");
        // Spacing is not subtracted here because it was never added:
        // a container 8pt wider does not move the shares.
        assert_eq!(shares(&[1.0, 1.0, 2.0]), "25,25,50");
        // Degenerate containers report nothing rather than dividing by
        // zero, so a backend cannot pass a leg with a collapsed tree.
        assert_eq!(shares(&[]), "");
        assert_eq!(shares(&[0.0, 0.0]), "");
    }

    /// A `;` inside a comment is prose, not a statement separator —
    /// the regression that once turned "…; both labels…" into steps.
    #[test]
    fn comments_swallow_their_semicolons() {
        let steps = parse("# wait; settle 999; chaos\nexpect label#0 \"x\"").unwrap();
        assert_eq!(steps.len(), 1);
    }

    /// A `;` INSIDE A QUOTED STRING IS PROSE TOO — kaya's own asset
    /// miss sentence carries one. tools/scenes/assets.steps is the
    /// cross-platform half, through the Swift and Kotlin interpreters.
    #[test]
    fn a_quoted_semicolon_is_not_a_statement_break() {
        let sentence = "kaya: no asset named \"icons/nope.png\"; the package carries a, b";
        let script = format!("expect label#0 \"{sentence}\"");
        let steps = parse(&script).unwrap();
        assert_eq!(steps.len(), 1, "{steps:?}");
        assert_eq!(
            steps[0],
            Step::Expect(Target { kind: TargetKind::Label, index: 0, id: None, keys: None }, sentence.to_owned())
        );
        // And the separator still separates when it is not inside a
        // string, which is the property the transports depend on.
        let joined = parse("click button#0; expect label#0 \"a; b\"; click button#1").unwrap();
        assert_eq!(joined.len(), 3, "{joined:?}");
        assert_eq!(
            joined[1],
            Step::Expect(Target { kind: TargetKind::Label, index: 0, id: None, keys: None }, "a; b".to_owned())
        );
    }

    /// expect routes by target kind, and expect_focused both parses and
    /// counts as an expect for the zero-expect guard.
    #[test]
    fn entry_expect_and_focus_route_and_count() {
        let steps =
            parse("expect entry#0 \"entry-text\"\nexpect_focused entry#0").unwrap();
        assert_eq!(steps[1], Step::ExpectFocused(Target { kind: TargetKind::Entry, index: 0, id: None, keys: None }));
        let (tx, rx) = std::sync::mpsc::channel();
        run(steps, MockStage { seen: &SEEN, verdict: tx });
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 0, "{verdict}");
        assert!(verdict.contains("entry-text"), "{verdict}");
        assert!(verdict.contains("focused"), "{verdict}");
    }

    /// docs/rich-text-plan.md §7: the three rich verbs' grammar.
    #[test]
    fn rich_verbs_parse() {
        let steps = parse(
            "format textarea#0 12:17 underline\nformat textarea#0 12:17 link=https://kaya.dev\n\
             format textarea#0 0:6 bold off\nexpect_runs textarea#0 \"0:6 bold\"\n\
             expect_edit textarea#0 \"29:29 <x> user [0:1 bold]\"",
        )
        .unwrap();
        let target = Target { kind: TargetKind::Textarea, index: 0, id: None, keys: None };
        assert_eq!(
            steps[0],
            Step::Format(target, TextRange { start: 12, stop: 17 }, "underline".into(), "true".into(), false)
        );
        assert_eq!(
            steps[1],
            Step::Format(
                target,
                TextRange { start: 12, stop: 17 },
                "link".into(),
                "https://kaya.dev".into(),
                false
            )
        );
        assert_eq!(
            steps[2],
            Step::Format(target, TextRange { start: 0, stop: 6 }, "bold".into(), "true".into(), true)
        );
        assert_eq!(steps[3], Step::ExpectRuns(target, "0:6 bold".into()));
        assert_eq!(steps[4], Step::ExpectEdit(target, "29:29 <x> user [0:1 bold]".into()));
        assert!(steps[3].is_assertion() && steps[4].is_assertion() && !steps[0].is_assertion());
        for bad in [
            "format textarea#0 12:17",
            "format textarea#0 12:17 bold=true off",
            "format textarea#0 12:17 bold on",
            "format textarea#0 17:12 bold",
            "expect_runs textarea#0",
        ] {
            assert!(parse(bad).is_err(), "{bad:?} parsed");
        }
    }

    /// `type` takes no target and reaches the stage as the text the
    /// script wrote, verbatim, escapes and all.
    #[test]
    fn type_drives_the_stage_with_the_text_it_was_given() {
        let steps = parse("expect entry#0 \"entry-text\"\ntype \"a b\"").unwrap();
        assert_eq!(steps[1], Step::Type("a b".to_owned()));
        SEEN.lock().unwrap().clear();
        let (tx, rx) = std::sync::mpsc::channel();
        run(steps, MockStage { seen: &SEEN, verdict: tx });
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 0, "{verdict}");
        assert!(
            SEEN.lock().unwrap().iter().any(|s| s == "type a b"),
            "{:?}",
            SEEN.lock().unwrap()
        );
    }

    /// The payload floor, refused at PARSE so no backend has to invent
    /// a keycode the five platforms do not agree on; the Return key has its
    /// own verb, `press return` (2026-09-14, docs/rich-text-plan.md R10).
    /// docs/reveal-plan.md V10: the eye is a secure field's alone.
    #[test]
    fn expect_focused_names_a_secure_fields_eye() {
        assert!(matches!(
            parse("expect_focused secure_field@password eye").unwrap()[0],
            Step::ExpectEyeFocused(Target { kind: TargetKind::SecureField, .. })
        ));
        assert!(matches!(parse("expect_focused entry@name").unwrap()[0], Step::ExpectFocused(_)));
        assert!(parse("expect_focused entry@name eye").is_err());
        assert!(parse("expect_focused secure_field@password ear").is_err());
    }

    #[test]
    fn type_refuses_what_a_keystroke_cannot_carry() {
        assert!(parse("type \"a\\nb\"").is_err());
        assert!(parse("type \"a\\rb\"").is_err());
        assert_eq!(parse("press return").unwrap()[0], Step::Press("return".into()));
        assert!(parse("press enter").is_err());
        assert!(parse("press").is_err());
        assert_eq!(parse("press tab").unwrap()[0], Step::Press("tab".into()));
        assert_eq!(parse("press space").unwrap()[0], Step::Press("space".into()));
        assert_eq!(parse("press up").unwrap()[0], Step::Press("up".into()));
        assert_eq!(parse("press down").unwrap()[0], Step::Press("down".into()));
        assert!(parse("press left").is_err());
        assert!(matches!(parse("double_click row@a[a1]").unwrap()[0], Step::DoubleClick(_)));
        assert!(parse("double_click button#0").is_err());
        assert!(parse("type \"héllo\"").is_err());
        assert!(parse("type \"\"").is_err());
        assert!(parse("type").is_err());
        // ...and the whole printable range goes through, spaces
        // included: a scene types words.
        assert!(parse("type \"kaya 1.0 (x)\"").is_ok());
    }

    /// The media verbs (docs/media-plan.md): the video view's picture by
    /// window capture within its own tolerance, its accessibility action,
    /// and the session read and driven through the system.
    #[test]
    fn the_media_verbs_parse_and_refuse() {
        let video = Target { kind: TargetKind::Video, index: 0, id: None, keys: None };
        assert!(matches!(
            parse("expect_video_ink video#0 \"C83C1E\"").unwrap().as_slice(),
            [Step::ExpectVideoInk(t, w)] if *t == video && w == "C83C1E"
        ));
        assert!(parse("expect_video_ink label#0 \"C83C1E\"").is_err());
        assert!(matches!(
            parse("expect_capture 0 \"frames 640x480 C83C1E, samples 440 Hz\"").unwrap().as_slice(),
            [Step::ExpectCapture(0, w)] if w == "frames 640x480 C83C1E, samples 440 Hz"
        ));
        assert!(parse("expect_capture video#0 \"frames none, samples none\"").is_err());
        assert!(matches!(
            parse("answer_permission microphone denied").unwrap().as_slice(),
            [Step::AnswerPermission(crate::protocol::CaptureKind::Microphone, crate::protocol::Permission::Denied)]
        ));
        assert!(parse("answer_permission microphone prompt").is_err());
        assert!(parse("answer_permission screen granted").is_err());
        assert!(parse("expect_video_ink video#0 \"c83c1e\"").is_err());
        assert!(parse("expect_video_ink video#0 \"C83C1\"").is_err());
        assert!(matches!(
            parse("expect_video_ink video#0 \"none\"").unwrap().as_slice(),
            [Step::ExpectVideoInk(_, w)] if w == VIDEO_INK_NONE
        ));
        assert!(parse("expect_video_ink video#0 \"None\"").is_err());
        assert!(matches!(
            parse("expect_video_box video#0 \"16:9\"").unwrap().as_slice(),
            [Step::ExpectVideoBox(t, VideoBox::Ratio(16, 9))] if *t == video
        ));
        assert!(matches!(
            parse("expect_video_box video#0 \"320x180\"").unwrap().as_slice(),
            [Step::ExpectVideoBox(t, VideoBox::Size(320, 180))] if *t == video
        ));
        for bad in ["0:9", "16:0", "-16:9", "16X9", "16:", "016:9", "65536:1", "16:9:1", "0x180", "320x", "320x180x1", "320 180"] {
            assert!(parse(&format!("expect_video_box video#0 \"{bad}\"")).is_err(), "{bad}");
        }
        assert!(parse("expect_video_box label#0 \"16:9\"").is_err());
        assert!(matches!(
            parse("expect_video_corner video#0 \"C83C1E\"").unwrap().as_slice(),
            [Step::ExpectVideoCorner(t, w)] if *t == video && w == "C83C1E"
        ));
        assert!(matches!(
            parse("expect_video_corner video#0 \"bars\"").unwrap().as_slice(),
            [Step::ExpectVideoCorner(_, w)] if w == VIDEO_CORNER_BARS
        ));
        assert!(parse("expect_video_corner video#0 \"none\"").is_err());
        assert!(parse("expect_video_corner label#0 \"bars\"").is_err());
        assert!(video_box_shaped("320 180", (16, 9)));
        assert!(video_box_shaped("180 101", (16, 9)));
        assert!(video_box_shaped("472.5 265.8", (16, 9)));
        assert!(!video_box_shaped("320 240", (16, 9)));
        assert!(!video_box_shaped("180 240", (16, 9)));
        assert!(!video_box_shaped("<no video view on screen>", (16, 9)));
        assert!(!video_box_shaped("0 0", (16, 9)));
        assert!(!video_box_shaped("320 180 1", (16, 9)));
        assert!(video_box_sized("320 180", (320, 180)));
        assert!(video_box_sized("320.6 179.4", (320, 180)));
        assert!(!video_box_sized("180 101", (320, 180)));
        assert!(!video_box_sized("320 240", (320, 180)));
        assert!(!video_box_sized("322 180", (320, 180)));
        assert!(!video_box_sized("<no video view on screen>", (320, 180)));
        assert!(matches!(
            parse("expect_caption video#0 \"first cue\"").unwrap().as_slice(),
            [Step::ExpectCaption(t, w)] if *t == video && w == "first cue"
        ));
        assert!(matches!(
            parse("expect_caption video#0 \"\"").unwrap().as_slice(),
            [Step::ExpectCaption(_, w)] if w.is_empty()
        ));
        assert!(parse("expect_caption label#0 \"first cue\"").is_err());
        assert!(matches!(
            parse("ax_action video#0 \"Pause\"").unwrap().as_slice(),
            [Step::AxAction(t, n)] if *t == video && n == "Pause"
        ));
        assert!(matches!(
            parse("session_send toggle").unwrap().as_slice(),
            [Step::SessionSend(a)] if a == "toggle"
        ));
        assert!(parse("session_send rewind").is_err());
        assert!(matches!(
            parse("expect_now_playing \"Tone\" paused").unwrap().as_slice(),
            [Step::ExpectNowPlaying(t, s)] if t == "Tone" && s == "paused"
        ));
        assert!(parse("expect_now_playing \"Tone\" asleep").is_err());
        assert!(matches!(
            parse("expect_now_playing_art C0432B").unwrap().as_slice(),
            [Step::ExpectNowPlayingArt(w)] if w == "C0432B"
        ));
        assert_eq!(art_reading(2, 10, &[[0u8, 0, 0, 255]; 20].concat()), "000000 2x10");
        let mut rgba = vec![0u8; 4 * 10 * 20];
        rgba[(2 * 10 + 5) * 4..(2 * 10 + 5) * 4 + 3].copy_from_slice(&[0xC0, 0x43, 0x2B]);
        assert_eq!(art_reading(10, 20, &rgba), "C0432B 10x20");
        assert!(matches!(
            parse("expect_now_playing_art none").unwrap().as_slice(),
            [Step::ExpectNowPlayingArt(w)] if w == "none"
        ));
        assert!(matches!(
            parse("expect_now_playing_app \"Aurora Notes\"").unwrap().as_slice(),
            [Step::ExpectNowPlayingApp(n)] if n == "Aurora Notes"
        ));
        assert!(parse("expect_now_playing_art big").is_err());
        assert!(parse("expect_now_playing_art 600x600").is_err());
        assert!(matches!(
            parse("expect_display_awake yes").unwrap().as_slice(),
            [Step::ExpectDisplayAwake(true)]
        ));
        assert!(parse("expect_display_awake maybe").is_err());
        assert!(matches!(
            parse("expect_player_open 9 no").unwrap().as_slice(),
            [Step::ExpectPlayerOpen(9, false)]
        ));
        assert!(parse("expect_player_open video#9 no").is_err());
        assert!(parse("expect_player_open 9 maybe").is_err());
        assert!(parse("expect_player_open 9").is_err());
        assert!(video_ink_matches("CA3E1C", "C83C1E"));
        assert!(!video_ink_matches("CB3C1E", "C83C1E"));
        assert!(!video_ink_matches("<no picture>", "C83C1E"));
    }

    /// The range's verbs (docs/range-plan.md §5): a thumb word after a range
    /// target, both values in one fixed spelling, and the thumb's fraction.
    #[test]
    fn the_ranges_verbs_parse_and_refuse() {
        let range = Target { kind: TargetKind::Range, index: 0, id: None, keys: None };
        let slider = Target { kind: TargetKind::Slider, index: 1, id: None, keys: None };
        assert_eq!(parse("set_value range#0 low 3.2").unwrap()[0], Step::SetThumb(range, Thumb::Low, 3.2));
        assert!(parse("set_value range#0 3.2").is_err());
        assert!(parse("set_value range#0 middle 3").is_err());
        assert_eq!(parse("expect_value range#0 \"2 8\"").unwrap()[0], Step::ExpectValue(range, "2 8".into()));
        assert!(parse("expect_value range#0 \"2\"").is_err());
        assert!(parse("expect_value range#0 \"2.0 8\"").is_err());
        assert!(parse("expect_value slider#0 \"2 8\"").is_err());
        assert_eq!(parse("nudge range#0 high down").unwrap()[0], Step::NudgeThumb(range, Thumb::High, false));
        assert_eq!(parse("nudge slider#1 up").unwrap()[0], Step::Nudge(slider, true));
        assert!(parse("nudge range#0 up").is_err());
        assert_eq!(parse("expect_thumb slider#1 \"0.25\"").unwrap()[0], Step::ExpectThumb(slider, None, "0.25".into()));
        assert_eq!(
            parse("expect_thumb range#0 low \"0.2\"").unwrap()[0],
            Step::ExpectThumb(range, Some(Thumb::Low), "0.2".into())
        );
        assert!(parse("expect_thumb range#0 low \"0.20\"").is_err());
        assert!(parse("expect_thumb label#0 \"0.2\"").is_err());
        assert_eq!(
            parse("expect_ax range#0 low \"slider/In\"").unwrap()[0],
            Step::ExpectAxThumb(range, Thumb::Low, "slider/In".into())
        );
        assert_eq!(parse("expect_ax range#0 \"group/Trim\"").unwrap()[0], Step::ExpectAx(range, "group/Trim".into()));
        assert_eq!(
            parse("expect_press_takes range#0 4.9 \"low\"").unwrap()[0],
            Step::ExpectPressTakes(range, 4.9, "low".into())
        );
        assert!(parse("expect_press_takes range#0 4.9 \"middle\"").is_err());
        assert!(parse("expect_press_takes slider#1 4.9 \"low\"").is_err());
        assert!(parse("expect_press_takes range#0 \"low\"").is_err());
        assert!(Step::ExpectPressTakes(range, 5.1, "high".into()).is_assertion());
        assert!(Step::ExpectThumb(slider, None, "1".into()).is_assertion());
        assert!(!Step::SetThumb(range, Thumb::High, 1.0).is_assertion());
        assert_eq!(spelled_fraction(0.25), "0.25");
        assert_eq!(spelled_fraction(0.2), "0.2");
        assert_eq!(spelled_fraction(0.996), "1");
        assert_eq!(spelled_fraction(0.0), "0");
    }

    /// The number field's verbs (docs/number-field-plan.md §5): the value
    /// read in the slider's fixed spelling on both kinds, and the two doors
    /// on the number field alone.
    #[test]
    fn the_number_fields_verbs_parse_and_refuse() {
        let field = Target { kind: TargetKind::NumberField, index: 0, id: None, keys: None };
        assert_eq!(parse("expect_value number_field#0 \"12.5\"").unwrap()[0], Step::ExpectValue(field, "12.5".into()));
        assert!(parse("expect_value slider#0 \"0.75\"").is_ok());
        assert!(parse("expect_value number_field#0 \"12.50\"").is_err());
        assert!(parse("expect_value label#0 \"1\"").is_err());
        assert!(parse("expect_slider slider#0 \"0.75\"").is_err());
        assert_eq!(parse("unfocus number_field#0").unwrap()[0], Step::Unfocus(field));
        assert!(parse("unfocus entry#0").is_err());
        assert_eq!(parse("nudge number_field#0 up").unwrap()[0], Step::Nudge(field, true));
        assert_eq!(parse("nudge number_field#0 down").unwrap()[0], Step::Nudge(field, false));
        assert!(parse("nudge number_field#0 left").is_err());
        assert!(parse("nudge label#0 up").is_err());
        assert!(!Step::Unfocus(field).is_assertion() && !Step::Nudge(field, true).is_assertion());
        let stage = MockStage {
            seen: Box::leak(Box::new(Mutex::new(Vec::new()))),
            verdict: std::sync::mpsc::channel().0,
        };
        let why = expand_template(&stage, "{fmt:field 12.5 0}").unwrap_err();
        assert!(why.contains("the field's step"), "{why}");
        let why = expand_template(&stage, "{fmt:field 12.5 0.5}").unwrap_err();
        assert!(why.contains("answered nothing for {fmt:field 12.5 0.5}"), "{why}");
    }

    /// TYPING IS AN ACTION: a script that only types proves nothing,
    /// and the exhaustive is_assertion match is what keeps a new verb
    /// from shipping without landing on one side of that line.
    #[test]
    fn a_script_that_only_types_has_no_expects() {
        let (tx, rx) = std::sync::mpsc::channel();
        run(parse("type \"milk\"").unwrap(), MockStage { seen: &SEEN, verdict: tx });
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 1, "{verdict}");
        assert!(verdict.contains("no expects"), "{verdict}");
    }

    /// `expect_dirty` takes a BOOLEAN, never a marker string: the
    /// marker is the backend's business and differs on every platform
    /// (docs/dirty-plan.md D1/D2).
    #[test]
    fn expect_dirty_parses_a_bool_and_an_optional_window() {
        assert_eq!(parse("expect_dirty true").unwrap()[0], Step::ExpectDirty(None, true));
        assert_eq!(parse("expect_dirty false").unwrap()[0], Step::ExpectDirty(None, false));
        assert_eq!(
            parse("expect_dirty window#1 true").unwrap()[0],
            Step::ExpectDirty(Some(1), true)
        );
        // Not a marker, not a title, not a maybe.
        assert!(parse("expect_dirty").is_err());
        assert_eq!(parse("expect_fullscreen on").unwrap()[0], Step::ExpectFullscreen(None, true));
        assert_eq!(parse("expect_fullscreen off").unwrap()[0], Step::ExpectFullscreen(None, false));
        assert_eq!(
            parse("expect_fullscreen window#1 on").unwrap()[0],
            Step::ExpectFullscreen(Some(1), true)
        );
        assert_eq!(parse("user_fullscreen off").unwrap()[0], Step::UserFullscreen(None, false));
        assert!(parse("expect_fullscreen true").is_err());
        assert!(parse("user_fullscreen").is_err());
        assert_eq!(
            parse("expect_titlebar overlay").unwrap()[0],
            Step::ExpectTitlebar(None, Titlebar::Overlay)
        );
        assert_eq!(
            parse("expect_titlebar window#1 hidden").unwrap()[0],
            Step::ExpectTitlebar(Some(1), Titlebar::Hidden)
        );
        assert_eq!(parse("move_pointer top").unwrap()[0], Step::MovePointer(None, PointerSpot::Top));
        assert_eq!(parse("move_pointer center").unwrap()[0], Step::MovePointer(None, PointerSpot::Center));
        assert!(parse("expect_titlebar on").is_err());
        assert!(parse("move_pointer bottom").is_err());
        assert!(parse("expect_dirty yes").is_err());
        assert!(parse("expect_dirty \"*notes\"").is_err());
    }

    /// The verb reads THE STAGE, and both answers are reachable (the
    /// mock's surface 0 is clean, surface 1 edited); the mismatch text
    /// carries the observation.
    #[test]
    fn expect_dirty_reads_the_stage_and_reports_what_it_saw() {
        let (tx, rx) = std::sync::mpsc::channel();
        run(
            parse("expect_dirty false\nexpect_dirty window#1 true").unwrap(),
            MockStage { seen: &SEEN, verdict: tx },
        );
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 0, "{verdict}");
        assert!(verdict.contains("dirty false"), "{verdict}");
        assert!(verdict.contains("window#1 dirty true"), "{verdict}");

        let (tx, rx) = std::sync::mpsc::channel();
        run(parse("expect_dirty true").unwrap(), MockStage { seen: &SEEN, verdict: tx });
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 1, "{verdict}");
        assert!(verdict.contains("dirty false, wanted true"), "{verdict}");
    }

    /// A seed whose file is NOT THERE fails by name. macOS's own tool
    /// is why this cannot be left to the backend: `set the clipboard to
    /// POSIX file "<missing>"` exits 0, prints nothing and leaves the
    /// board untouched (docs/traps.md), so every symptom downstream
    /// describes the clipboard and none of them the path.
    #[test]
    fn clipboard_seed_names_a_file_that_is_not_there() {
        let (tx, rx) = std::sync::mpsc::channel();
        run(
            parse("clipboard_seed files \"/nope/kaya-missing.txt\"\nexpect label#0 \"ok-text\"")
                .unwrap(),
            MockStage { seen: &SEEN, verdict: tx },
        );
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 1, "{verdict}");
        assert!(verdict.contains("there is no file at /nope/kaya-missing.txt"), "{verdict}");
        // And the kinds that carry CONTENT rather than a path are
        // untouched by the check — a text seed of that same string is
        // a perfectly good seed.
        let (tx, rx) = std::sync::mpsc::channel();
        run(
            parse("clipboard_seed text \"/nope/kaya-missing.txt\"\nexpect label#0 \"ok-text\"")
                .unwrap(),
            MockStage { seen: &SEEN, verdict: tx },
        );
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 0, "{verdict}");
    }

    thread_local! {
        static MOCK_SECURE_FOCUS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        static MOCK_TYPED: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
        static MOCK_REVEALED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        static MOCK_LOG: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
        static MOCK_EXPANDED: std::cell::Cell<(bool, bool)> = const { std::cell::Cell::new((false, false)) };
        static MOCK_COLLAPSED: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
        static MOCK_KEYBOARD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        static MOCK_TOAST_READS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
        static MOCK_TOAST_OVER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    /// docs/toast-plan.md T8: a toast over the dock fails expect_toast, and one
    /// that times out there says where it showed (docs/traps.md, the toast over
    /// the dock).
    #[test]
    fn expect_toast_reads_the_placement_and_keeps_it_past_the_timeout() {
        let run = |script: &str| {
            let (tx, rx) = std::sync::mpsc::channel();
            let code = run_with_log(parse(script).unwrap(), MockStage { seen: &SEEN, verdict: tx }, None, None);
            let (_, verdict) = rx.recv().unwrap();
            (code, verdict)
        };
        let script = "expect_toast \"Hi|Undo\"";
        MOCK_TOAST_READS.with(|c| c.set(u32::MAX));
        MOCK_TOAST_OVER.with(|c| c.set(false));
        let (code, verdict) = run(script);
        assert_eq!(code, 0, "{verdict}");
        MOCK_TOAST_OVER.with(|c| c.set(true));
        MOCK_TOAST_READS.with(|c| c.set(3));
        let (code, verdict) = run(script);
        assert_eq!(code, 1, "{verdict}");
        assert!(verdict.contains("no toast shown") && verdict.contains("while it showed it ends at 700"), "{verdict}");
        MOCK_TOAST_READS.with(|c| c.set(0));
        MOCK_TOAST_OVER.with(|c| c.set(false));
    }

    /// docs/expander-plan.md K5, K8: the two platform readings must agree, and a
    /// step aimed inside a collapsed expander is refused in the one sentence.
    #[test]
    fn expander_reads_both_halves_and_refuses_a_hidden_body() {
        crate::scene::note_expander_for_test();
        let run = |script: &str| {
            let (tx, rx) = std::sync::mpsc::channel();
            let code = run_with_log(parse(script).unwrap(), MockStage { seen: &SEEN, verdict: tx }, None, None);
            let (_, verdict) = rx.recv().unwrap();
            (code, verdict)
        };
        MOCK_COLLAPSED.with(|c| c.set(None));
        MOCK_EXPANDED.with(|e| e.set((false, false)));
        let (code, verdict) = run("expect_expanded expander#0 off\ntoggle expander#0 on\nexpect_expanded expander#0 on");
        assert_eq!(code, 0, "{verdict}");
        assert!(verdict.contains("expanded on"), "{verdict}");
        MOCK_EXPANDED.with(|e| e.set((true, false)));
        let (code, verdict) = run("expect_expanded expander#0 on");
        assert_eq!(code, 1, "{verdict}");
        assert!(verdict.contains("the header reads expanded but the body is not shown"), "{verdict}");
        MOCK_EXPANDED.with(|e| e.set((false, true)));
        let (_, verdict) = run("expect_expanded expander#0 off");
        assert!(verdict.contains("the header reads collapsed but the body is shown"), "{verdict}");
        MOCK_COLLAPSED.with(|c| c.set(Some(1)));
        let (code, verdict) = run("click button#7\nexpect_out_of_reach entry#0");
        assert_eq!(code, 1, "{verdict}");
        assert!(verdict.contains(&out_of_reach(1)), "{verdict}");
        let (code, verdict) = run("expect_out_of_reach entry#0");
        assert_eq!(code, 0, "{verdict}");
        assert!(verdict.contains("out of reach inside expander#1"), "{verdict}");
        assert!(
            !SEEN.lock().unwrap().iter().any(|s| s.contains("kind: Button, index: 7")),
            "the refused click reached the stage"
        );
        MOCK_COLLAPSED.with(|c| c.set(None));
        let (code, verdict) = run("expect_out_of_reach entry#0");
        assert_eq!(code, 1, "{verdict}");
        assert!(verdict.contains(WITHIN_REACH), "{verdict}");
        assert!(parse("expect_expanded checkbox#0 on").is_err());
        assert!(parse("expect_expanded expander#0 maybe").is_err());
        MOCK_EXPANDED.with(|e| e.set((false, false)));
    }

    /// docs/layering-plan.md LY13: the three verbs parse, and the placement
    /// reads each of the nine places, the veil and a mirrored layout.
    #[test]
    fn layering_verbs_parse_and_classify() {
        let o = parse_target("button@share").unwrap();
        assert_eq!(
            parse("expect_placed button@share \"bottom_trailing 12\"").unwrap()[0],
            Step::ExpectPlaced(o, "bottom_trailing 12".into())
        );
        assert_eq!(parse("tap_at button@share top_leading").unwrap()[0], Step::TapAt(o, "top_leading".into()));
        assert!(parse("tap_at button@share upper_left").is_err());
        assert!(parse("expect_ax_order button@share").is_err());
        assert!(matches!(&parse("expect_ax_order image@a label@b").unwrap()[0], Step::ExpectAxOrder(t) if t.len() == 2));
        let b = (100.0, 50.0, 320.0, 200.0);
        let at = |x: f64, y: f64| (x, y, 40.0, 20.0);
        assert_eq!(classify_placed(at(112.0, 62.0), b, false), "top_leading 12");
        assert_eq!(classify_placed(at(240.0, 62.0), b, false), "top 12");
        assert_eq!(classify_placed(at(368.0, 218.0), b, false), "bottom_trailing 12");
        assert_eq!(classify_placed(at(112.0, 140.0), b, false), "leading 12");
        assert_eq!(classify_placed(at(240.0, 140.0), b, false), "center");
        assert_eq!(classify_placed(at(112.0, 218.0), b, true), "bottom_trailing 12");
        assert_eq!(classify_placed(at(368.0, 62.0), b, false), "top_trailing 12");
        assert_eq!(classify_placed(at(368.0, 56.0), b, false), "top_trailing 6/12");
        assert_eq!(classify_placed((108.0, 58.0, 304.0, 184.0), b, false), "fill 8");
        assert_eq!(classify_placed((100.0, 190.0, 320.0, 60.0), b, false), "bottom 0 span");
        assert_eq!(classify_placed((108.0, 182.0, 304.0, 60.0), b, false), "bottom 8 span");
        assert_eq!(classify_placed((108.0, 190.0, 304.0, 60.0), b, false), "bottom 0");
        assert_eq!(classify_placed((100.0, 50.0, 40.0, 200.0), b, true), "trailing 0 span");
        assert_eq!(place_point(b, "top_leading", false), Some((104.0, 54.0)));
        assert_eq!(place_point(b, "top_leading", true), Some((416.0, 54.0)));
        assert_eq!(place_point(b, "center", false), Some((260.0, 150.0)));
    }

    /// docs/rich-document-plan.md §9 step 2: the rich document's verbs parse
    /// as the Mac runs them, an html clipboard string's `\q` is a quote, the
    /// ink matcher tells a colour from its dark map, and a backend whose arm
    /// is not built refuses each verb in one sentence.
    #[test]
    fn rich_document_verbs_parse_and_refuse_where_unbuilt() {
        let t = parse_target("textarea#0").unwrap();
        assert_eq!(parse("select_text textarea#0 3:5").unwrap()[0], Step::SelectText(t, TextRange { start: 3, stop: 5 }));
        assert!(parse("select_text textarea#0 5:3").is_err());
        assert_eq!(parse("click_marker textarea#0 12").unwrap()[0], Step::ClickMarker(t, 12));
        assert!(parse("click_marker textarea#0 twelve").is_err());
        assert_eq!(
            parse(r#"expect_markers textarea#0 "0:0 •|2:1 [x]""#).unwrap()[0],
            Step::ExpectMarkers(t, "0:0 •|2:1 [x]".into())
        );
        assert_eq!(
            parse(r#"pick_text_color textarea#0 "light 8D4DE0 dark A86AFF""#).unwrap()[0],
            Step::PickTextColor(t, "light 8D4DE0 dark A86AFF".into())
        );
        assert!(parse(r#"pick_text_color textarea#0 "8D4DE0""#).is_ok());
        assert!(parse(r#"pick_text_color textarea#0 "8D4DE""#).is_err());
        assert!(parse(r#"pick_text_color textarea#0 "dark A86AFF light 8D4DE0""#).is_err());
        assert_eq!(
            parse(r#"expect_text_ink textarea#0 25:31 "light 016FEF dark 2C84FF""#).unwrap()[0],
            Step::ExpectTextInk(t, TextRange { start: 25, stop: 31 }, "light 016FEF dark 2C84FF".into())
        );
        assert_eq!(parse("press shift+tab").unwrap()[0], Step::Press("shift+tab".into()));
        assert_eq!(parse("press backspace").unwrap()[0], Step::Press("backspace".into()));
        assert_eq!(
            parse(r#"clipboard_seed html "<p style=\qx\q>a</p>""#).unwrap()[0],
            Step::ClipboardSeed("html".into(), "<p style=\"x\">a</p>".into())
        );
        assert_eq!(
            parse(r#"expect_clipboard text "a\qb""#).unwrap()[0],
            Step::ExpectClipboard("text".into(), "a\\qb".into())
        );
        assert!(text_ink_matches("dark 2D85FF", "light 016FEF dark 2C84FF"));
        assert!(text_ink_matches("light 006FEE", "light 016FEF dark 2C84FF"));
        assert!(!text_ink_matches("dark 016FEF", "light 016FEF dark 2C84FF"));
        assert!(!text_ink_matches("light 016FEF", "dark 2C84FF"));
        assert!(!text_ink_matches("<no text view>", "light 016FEF dark 2C84FF"));
        let (tx, _rx) = std::sync::mpsc::channel();
        let stage = MockStage { seen: &SEEN, verdict: tx };
        assert!(stage.select_text(t, TextRange { start: 0, stop: 0 }).unwrap_err().contains("select_text is not built"));
        assert!(stage.drawn_markers(t).unwrap_err().contains("expect_markers is not built on this backend yet"));
        assert!(stage.text_ink(t, TextRange { start: 0, stop: 1 }).unwrap_err().contains("expect_text_ink is not built"));
        assert!(stage.text_ground(t, TextRange { start: 0, stop: 1 }).unwrap_err().contains("expect_text_ground is not built"));
        assert_eq!(
            parse(r#"expect_text_ground textarea#0 0:5 "light F7E8AF dark 594C1A""#).unwrap()[0],
            Step::ExpectTextGround(t, TextRange { start: 0, stop: 5 }, "light F7E8AF dark 594C1A".into())
        );
        assert!(stage.click_marker(t, 0).unwrap_err().contains("click_marker is not built"));
        assert!(stage.pick_text_color(t, "8D4DE0").unwrap_err().contains("pick_text_color is not built"));
    }

    /// docs/safe-area-plan.md A3, A9: the desktops' expect_safe, the frame
    /// against the window on each touching side, leading mirrored under RTL.
    #[test]
    fn desktop_safe_verdict_reads_the_frame_against_the_window() {
        let w = (420.0, 594.0);
        let top_sides = Some([true, false, true, true]);
        let f = [0.0, 0.0, 420.0, 160.0];
        assert_eq!(safe_verdict("image#0", f, f, w, top_sides, false), Ok(SafeWord::Bleeds));
        let f = [16.0, 16.0, 388.0, 160.0];
        let short = safe_verdict("image#0", f, f, w, top_sides, false).unwrap_err();
        assert!(short.contains("stops short of the window's edge on 3 touching side(s)"), "{short}");
        let f = [-16.0, 0.0, 10.0, 10.0];
        let past = safe_verdict("canvas#0", f, f, w, None, false).unwrap_err();
        assert!(past.contains("runs past the window's edge"), "{past}");
        let f = [16.0, 200.0, 100.0, 20.0];
        assert_eq!(safe_verdict("label#0", f, f, w, None, false), Ok(SafeWord::Safe));
        let leading = Some([false, false, true, false]);
        let f = [100.0, 0.0, 320.0, 10.0];
        assert_eq!(safe_verdict("image#0", f, f, w, leading, true), Ok(SafeWord::Bleeds));
        assert!(safe_verdict("image#0", f, f, w, leading, false).is_err());
    }

    /// docs/safe-area-plan.md A9: a frame inside the window that its parents
    /// clip (a row scrolled out of its viewport, a field squeezed to nothing)
    /// is not what the user sees, on all four sides.
    #[test]
    fn desktop_safe_verdict_refuses_what_its_parents_clip() {
        let w = (420.0, 594.0);
        let f = [16.0, 400.0, 100.0, 20.0];
        let gone = safe_verdict("button#0", f, [16.0, 400.0, 100.0, 0.0], w, None, false).unwrap_err();
        assert!(gone.contains("has nothing on screen, its parents clip all of it"), "{gone}");
        assert!(gone.contains("frame (16,400,100,20), visible (16,400,100,0)"), "{gone}");
        let squeezed = safe_verdict("entry#0", [16.0, 400.0, 100.0, 0.0], [16.0, 400.0, 100.0, 0.0], w, None, false);
        assert!(squeezed.unwrap_err().contains("has nothing on screen"));
        for visible in [
            [20.0, 400.0, 96.0, 20.0],
            [16.0, 404.0, 100.0, 16.0],
            [16.0, 400.0, 90.0, 20.0],
            [16.0, 400.0, 100.0, 12.0],
        ] {
            let cut = safe_verdict("button#0", f, visible, w, None, false).unwrap_err();
            assert!(cut.contains("is clipped by its parents"), "{cut}");
        }
        assert_eq!(safe_verdict("button#0", f, [16.5, 400.5, 99.0, 19.0], w, None, false), Ok(SafeWord::Safe));
        let bled = [0.0, 0.0, 420.0, 160.0];
        assert_eq!(
            safe_verdict("image#0", bled, [16.0, 16.0, 388.0, 144.0], w, Some([true, false, true, true]), false),
            Ok(SafeWord::Bleeds)
        );
    }

    /// docs/traps.md, the shape read of a clipped row: linux
    /// netimage-java-wayland read t001's art 40 tall with 11 of it showing.
    #[test]
    fn a_pixel_reader_refuses_what_its_parents_clip() {
        let art = [24.0, 469.0, 44.0, 40.0];
        let cut = unseen_probe(art, Some([24.0, 469.0, 44.0, 11.0])).unwrap();
        assert_eq!(cut, "<clipped by its parents: frame (24,469,44,40), visible (24,469,44,11)>");
        for visible in [None, Some([24.0, 469.0, 44.0, 0.0]), Some([24.0, 469.0, 0.0, 40.0])] {
            let gone = unseen_probe(art, visible).unwrap();
            assert!(gone.starts_with("<nothing on screen, its parents clip all of it: frame (24,469,44,40)"), "{gone}");
        }
        for visible in [[28.0, 469.0, 40.0, 40.0], [24.0, 474.0, 44.0, 35.0], [24.0, 469.0, 38.0, 40.0]] {
            assert!(unseen_probe(art, Some(visible)).unwrap().starts_with("<clipped by its parents"));
        }
        assert_eq!(unseen_probe(art, Some([24.5, 469.5, 43.0, 39.0])), None);
    }

    /// docs/tables-plan.md, the pinned-header ruling (2026-10-14).
    #[test]
    fn header_shown_reads_a_table_target_only() {
        let run = |script: &str| {
            let (tx, rx) = std::sync::mpsc::channel();
            let code = run_with_log(parse(script).unwrap(), MockStage { seen: &SEEN, verdict: tx }, None, None);
            let (_, verdict) = rx.recv().unwrap();
            (code, verdict)
        };
        let (code, verdict) = run("expect_header_shown column#0");
        assert_eq!(code, 0, "{verdict}");
        assert!(verdict.contains("column#0 header shown"), "{verdict}");
        let (code, verdict) = run("expect_header_shown label#0");
        assert_eq!(code, 1, "{verdict}");
        assert!(verdict.contains("is not a table container target"), "{verdict}");
        assert!(parse("expect_header_shown").is_err());
    }

    /// docs/phone-format-plan.md §4: a host with no software keyboard reads
    /// no bar, and a press there names what the bar read.
    #[test]
    fn a_keyboard_bar_reads_none_without_a_software_keyboard() {
        let run = |script: &str| {
            let (tx, rx) = std::sync::mpsc::channel();
            let code = run_with_log(parse(script).unwrap(), MockStage { seen: &SEEN, verdict: tx }, None, None);
            let (_, verdict) = rx.recv().unwrap();
            (code, verdict)
        };
        let (code, verdict) = run("expect_keyboard_bar \"none\"");
        assert_eq!(code, 0, "{verdict}");
        let (code, verdict) = run("expect_keyboard_bar \"Bold on|Italic\"");
        assert_eq!(code, 1, "{verdict}");
        assert!(verdict.contains("keyboard bar none, wanted Bold on|Italic"), "{verdict}");
        let (code, verdict) = run("keyboard_bar_press \"Bold\"\nexpect_keyboard_bar \"none\"");
        assert_eq!(code, 1, "{verdict}");
        assert!(verdict.contains("no button \"Bold\" on the keyboard bar; the bar reads none"), "{verdict}");
        assert!(parse("keyboard_bar_press Bold").is_err());
    }

    /// docs/safe-area-plan.md A9: the three readings answer in words, and a
    /// reading that disagrees names both sides.
    #[test]
    fn safe_area_readings_answer_in_words() {
        let run = |script: &str| {
            let (tx, rx) = std::sync::mpsc::channel();
            let code = run_with_log(parse(script).unwrap(), MockStage { seen: &SEEN, verdict: tx }, None, None);
            let (_, verdict) = rx.recv().unwrap();
            (code, verdict)
        };
        MOCK_KEYBOARD.with(|k| k.set(false));
        let (code, verdict) =
            run("expect_keyboard off\nexpect_safe image#0 bleeds\nexpect_safe entry#0\nexpect_insets \"bar/none\"");
        assert_eq!(code, 0, "{verdict}");
        assert!(verdict.contains("keyboard off") && verdict.contains("image#0 bleeds"), "{verdict}");
        let (code, verdict) = run("expect_keyboard on");
        assert_eq!(code, 1, "{verdict}");
        assert!(verdict.contains("keyboard off, wanted on"), "{verdict}");
        let (_, verdict) = run("expect_safe image#0");
        assert!(verdict.contains("image#0 reads bleeds, wanted safe"), "{verdict}");
        let (_, verdict) = run("expect_safe label#0");
        assert!(verdict.contains("under the keyboard"), "{verdict}");
        let (_, verdict) = run("expect_insets \"none/none\"");
        assert!(verdict.contains("insets \"bar/none\", wanted \"none/none\""), "{verdict}");
        assert!(parse("expect_keyboard maybe").is_err());
        assert!(parse("expect_safe image#0 hidden").is_err());
        assert!(parse("expect_insets \"bar\"").is_err());
        assert!(parse("expect_insets \"bar/notch\"").is_err());
    }

    /// docs/safe-area-plan.md A2: a desktop's grounds reach no system bar and
    /// it has no bar icons; each reading names both sides when it disagrees.
    #[test]
    fn system_bar_readings_answer_none_on_a_desktop() {
        let run = |script: &str| {
            let (tx, rx) = std::sync::mpsc::channel();
            let code = run_with_log(parse(script).unwrap(), MockStage { seen: &SEEN, verdict: tx }, None, None);
            let (_, verdict) = rx.recv().unwrap();
            (code, verdict)
        };
        let (code, verdict) = run("expect_ground_reach column#0 none\nexpect_system_bars \"none/none\"");
        assert_eq!(code, 0, "{verdict}");
        assert!(verdict.contains("column#0 ground_reach none") && verdict.contains("system bars \"none/none\""), "{verdict}");
        let (code, verdict) = run("expect_ground_reach column#0 top");
        assert_eq!(code, 1, "{verdict}");
        assert!(verdict.contains("reads none (a desktop window has no system bars), wanted top"), "{verdict}");
        let (_, verdict) = run("expect_system_bars \"legible/legible\"");
        assert!(verdict.contains("system bars \"none/none\", wanted \"legible/legible\""), "{verdict}");
        assert!(parse("expect_ground_reach column#0 under").is_err());
        assert!(parse("expect_system_bars \"legible\"").is_err());
        assert!(parse("expect_system_bars \"legible/dark\"").is_err());
    }

    /// THE SECURE FIELD'S TEXT REACHES NO TRANSCRIPT (docs/secure-entry-plan.md
    /// P6): not the step log, not a step's Debug (what the verb trace and the
    /// watchdog print), not the verdict, not a parse refusal; while the stage
    /// itself is handed the real keys.
    #[test]
    fn secure_field_text_reaches_no_transcript() {
        const SECRET: &str = "hunter2-kaya";
        fn log(line: &str) {
            MOCK_LOG.with(|l| l.borrow_mut().push(line.to_owned()));
        }
        let script = format!(
            "click secure_field#0\ntype_secret \"{SECRET}\"\nexpect_masked secure_field#0 12\n\
             expect_masked secure_field#0 3"
        );
        let steps = parse(&script).unwrap();
        let echoed = format!("{steps:?}");
        assert!(!echoed.contains(SECRET), "a step's Debug printed the secret: {echoed}");
        assert!(echoed.contains("<secret: 12 chars>"), "{echoed}");
        MOCK_TYPED.with(|t| t.borrow_mut().clear());
        MOCK_LOG.with(|l| l.borrow_mut().clear());
        let (tx, rx) = std::sync::mpsc::channel();
        let code = run_with_log(steps, MockStage { seen: &SEEN, verdict: tx }, Some(log), None);
        let (_, verdict) = rx.recv().unwrap();
        assert_eq!(code, 1, "the last expect_masked must fail: {verdict}");
        assert_eq!(MOCK_TYPED.with(|t| t.borrow().clone()), SECRET, "the keys reached the stage");
        assert!(verdict.contains("masked 12"), "{verdict}");
        assert!(verdict.contains("masked 12, wanted 3"), "{verdict}");
        assert!(!verdict.contains(SECRET), "the verdict printed the secret: {verdict}");
        let logged = MOCK_LOG.with(|l| l.borrow().join("\n"));
        assert!(logged.contains("TypeSecret"), "the step log is the one read: {logged}");
        assert!(!logged.contains(SECRET), "the step log printed the secret: {logged}");
        for bad in [
            format!("type_secret {SECRET}"),
            format!("type_secret \"{SECRET}\u{e9}\""),
        ] {
            let why = parse(&bad).unwrap_err();
            assert!(!why.contains(SECRET), "a parse refusal printed the secret: {why}");
        }
        assert_eq!(parse("expect secure_field#0 \"x\"").unwrap_err(), SECURE_EXPECT);
        assert_eq!(parse("set_text secure_field#0 \"x\"").unwrap_err(), SECURE_SET_TEXT);
        assert!(parse("expect_masked entry#0 3").is_err());
        let (tx, rx) = std::sync::mpsc::channel();
        run(parse("click secure_field#0\ntype \"abc\"\nexpect_masked secure_field#0 0").unwrap(),
            MockStage { seen: &SEEN, verdict: tx });
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 1, "{verdict}");
        assert!(verdict.contains(TYPE_INTO_SECURE), "{verdict}");
        let (tx, rx) = std::sync::mpsc::channel();
        run(parse("click entry#0\ntype_secret \"abc\"\nexpect_focused entry#0").unwrap(),
            MockStage { seen: &SEEN, verdict: tx });
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 1, "{verdict}");
        assert!(verdict.contains(TYPE_SECRET_ELSEWHERE), "{verdict}");
    }

    /// A REVEALED FIELD'S TEXT REACHES NO TRANSCRIPT EITHER (docs/reveal-plan.md
    /// V4): the stage reads the shown text and the harness prints its count;
    /// a field that stayed masked, or that shows its text where the scene
    /// wants a mask, fails in a sentence that names counts alone.
    #[test]
    fn revealed_field_prints_a_count_never_the_text() {
        const SECRET: &str = "Qk4mWz9xLp2v";
        fn log(line: &str) {
            MOCK_LOG.with(|l| l.borrow_mut().push(line.to_owned()));
        }
        MOCK_TYPED.with(|t| t.borrow_mut().clear());
        MOCK_REVEALED.with(|r| r.set(false));
        MOCK_LOG.with(|l| l.borrow_mut().clear());
        let script = format!(
            "click secure_field#0\ntype_secret \"{SECRET}\"\nexpect_unmasked secure_field#0 12\n\
             toggle secure_field#0 on\nexpect_unmasked secure_field#0 12\n\
             expect_masked secure_field#0 12"
        );
        let (tx, rx) = std::sync::mpsc::channel();
        let code = run_with_log(parse(&script).unwrap(), MockStage { seen: &SEEN, verdict: tx }, Some(log), None);
        let (_, verdict) = rx.recv().unwrap();
        assert_eq!(code, 1, "{verdict}");
        assert!(verdict.contains("the platform masks 12 of the revealed secure field's characters"), "{verdict}");
        let (tx, rx) = std::sync::mpsc::channel();
        MOCK_TYPED.with(|t| t.borrow_mut().clear());
        MOCK_REVEALED.with(|r| r.set(false));
        let script = format!(
            "click secure_field#0\ntype_secret \"{SECRET}\"\ntoggle secure_field#0 on\n\
             expect_unmasked secure_field#0 12\nexpect_masked secure_field#0 12"
        );
        let code = run_with_log(parse(&script).unwrap(), MockStage { seen: &SEEN, verdict: tx }, Some(log), None);
        let (_, shown) = rx.recv().unwrap();
        assert_eq!(code, 1, "{shown}");
        assert!(shown.contains("the platform presents 12 of the secure field's characters unmasked"), "{shown}");
        let (tx, rx) = std::sync::mpsc::channel();
        let code = run_with_log(
            parse("toggle secure_field#0 off\ntoggle secure_field#0 on\nexpect_unmasked secure_field#0 12").unwrap(),
            MockStage { seen: &SEEN, verdict: tx }, Some(log), None);
        let (_, passed) = rx.recv().unwrap();
        assert_eq!(code, 0, "{passed}");
        assert!(passed.contains("unmasked 12"), "{passed}");
        let logged = MOCK_LOG.with(|l| l.borrow().join("\n"));
        for (what, text) in [("verdict", &verdict), ("verdict", &shown), ("verdict", &passed), ("step log", &logged)] {
            assert!(!text.contains(SECRET), "the {what} printed the revealed secret: {text}");
        }
        assert!(parse("expect_unmasked entry#0 3").is_err());
        assert_eq!(unmasked_count("Zq7"), Ok(3));
        assert_eq!(unmasked_count(""), Ok(0));
        assert_eq!(unmasked_count("Zq\u{f79a}\u{f79a}"), Err(MaskRead::Masked(2)));
        MOCK_REVEALED.with(|r| r.set(false));
    }

    /// docs/autofill-plan.md A6: the verb answers the platform's class, refuses
    /// a word no platform can tell apart, and reads the two credential kinds alone.
    #[test]
    fn content_type_reads_the_platform_class() {
        let (tx, rx) = std::sync::mpsc::channel();
        run(parse("expect_content_type entry#0 username\nexpect_content_type secure_field#0 password")
            .unwrap(), MockStage { seen: &SEEN, verdict: tx });
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 0, "{verdict}");
        assert!(verdict.contains("content_type username"), "{verdict}");
        let (tx, rx) = std::sync::mpsc::channel();
        run(parse("expect_content_type entry#0 email").unwrap(), MockStage { seen: &SEEN, verdict: tx });
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 1, "{verdict}");
        assert!(verdict.contains("content_type username, wanted email"), "{verdict}");
        assert_eq!(
            parse("expect_content_type secure_field#0 new_password").unwrap_err(),
            CONTENT_READS_NEW_PASSWORD
        );
        assert!(parse("expect_content_type entry#0 pin").unwrap_err().starts_with(CONTENT_READS_WANTS));
        assert!(parse("expect_content_type search#0 none").is_err());
        assert!(parse("expect_content_type entry#0").is_err());
    }

    /// docs/segmented-plan.md G5: the segment observations' sentences, the
    /// SwiftUI harness's bytes, and their parse refusals.
    #[test]
    fn segment_reads_answer_in_one_spelling() {
        let (tx, rx) = std::sync::mpsc::channel();
        run(
            parse(
                "expect_segments segmented#0 \"Day|[Week]|Month\"\n\
                 expect_segment_symbol segmented#1 1 \"edit\"",
            )
            .unwrap(),
            MockStage { seen: &SEEN, verdict: tx },
        );
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 0, "{verdict}");
        assert!(verdict.contains("segments \"Day|[Week]|Month\""), "{verdict}");
        assert!(verdict.contains("segment 1 symbol \"edit\""), "{verdict}");
        let (tx, rx) = std::sync::mpsc::channel();
        run(
            parse("expect_segment_symbol segmented#1 0 \"edit\"").unwrap(),
            MockStage { seen: &SEEN, verdict: tx },
        );
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 1, "{verdict}");
        assert!(verdict.contains("segment 0 symbol \"info\", wanted \"edit\""), "{verdict}");
        assert!(parse("expect_segments radio#0 \"a|[b]\"").is_err());
        assert!(parse("expect_segment_symbol segmented#0 x \"info\"").is_err());
        assert!(parse("expect_segment_symbol select#0 0 \"info\"").is_err());
        assert!(parse("choose segmented#0 1").is_ok());
    }

    /// docs/media-player-plan.md M8, M16 (14): a button's or a toggle's
    /// symbol read in one spelling, and any other target refused at parse.
    #[test]
    fn expect_symbol_reads_a_button_or_checkbox_only() {
        let (tx, rx) = std::sync::mpsc::channel();
        run(parse("expect_symbol button@repeat \"repeat\"").unwrap(), MockStage { seen: &SEEN, verdict: tx });
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 1, "{verdict}");
        assert!(verdict.contains("symbol \"repeat_one\", wanted \"repeat\""), "{verdict}");
        assert!(parse("expect_symbol button@repeat \"repeat_one\"").is_ok());
        assert!(parse("expect_symbol checkbox@repeat \"repeat_one\"").is_ok());
        assert!(parse("expect_symbol label@repeat \"repeat\"").is_err());
        assert!(parse("expect_symbol button@repeat").is_err());
    }

    #[test]
    fn mask_count_reads_one_glyph_and_refuses_typed_characters() {
        assert_eq!(mask_count(""), Ok(0));
        assert_eq!(mask_count("\u{f79a}\u{f79a}\u{f79a}"), Ok(3));
        assert_eq!(mask_count("\u{2022}\u{2022}"), Ok(2));
        assert_eq!(mask_count("ab\u{2022}"), Err(MaskRead::Unmasked(2)));
        assert_eq!(
            mask_count("\u{2022}\u{25cf}"),
            Err(MaskRead::Unreadable("the value mixes glyphs"))
        );
        let shown = MaskRead::Unmasked(4).to_string();
        assert_eq!(shown, "the platform presents 4 of the secure field's characters unmasked");
    }

    /// A stage that records interactions and reports the verdict back
    /// through a channel, so tests can watch a whole run.
    struct MockStage {
        seen: &'static Mutex<Vec<String>>,
        verdict: Sender<(i32, String)>,
    }

    impl Stage for MockStage {
        fn click(&self, t: Target) {
            MOCK_SECURE_FOCUS.with(|f| f.set(t.kind == TargetKind::SecureField));
            self.seen.lock().unwrap().push(format!("click {t:?}"));
        }
        fn toggle(&self, t: Target, on: bool) {
            if t.kind == TargetKind::Expander {
                MOCK_EXPANDED.with(|e| e.set((on, on)));
            }
        }
        fn set_value(&self, _: Target, _: f64) {}
        fn hold(&self, _: Target, _: Option<f64>) -> Result<(), String> {
            Ok(())
        }
        fn release(&self, _: Target) -> Result<(), String> {
            Ok(())
        }
        fn set_date(&self, t: Target, d: crate::Date) {
            self.seen.lock().unwrap().push(format!("set_date {t:?} {d}"));
        }
        fn set_time(&self, t: Target, tm: crate::Time) {
            self.seen.lock().unwrap().push(format!("set_time {t:?} {tm}"));
        }
        fn set_color(&self, t: Target, c: crate::Color) {
            self.seen.lock().unwrap().push(format!("set_color {t:?} {c}"));
        }
        fn color_value(&self, _: Target) -> String {
            "336699FF".to_string()
        }
        fn picker_value(&self, _: Target) -> String {
            "2026-09-04".to_string()
        }
        fn control_value(&self, _: Target) -> String {
            "0.75".to_string()
        }
        fn unfocus(&self, _: Target) {}
        fn nudge(&self, _: Target, _: bool) {}
        fn set_thumb(&self, _: Target, _: Thumb, _: f64) {}
        fn nudge_thumb(&self, _: Target, _: Thumb, _: bool) {}
        fn thumb_fraction(&self, _: Target, _: Option<Thumb>) -> String {
            String::new()
        }
        fn ax_thumb(&self, _: Target, _: Thumb) -> String {
            String::new()
        }
        fn press_takes(&self, _: Target, _: f64) -> String {
            String::new()
        }
        fn set_text(&self, _: Target, _: &str) {}
        fn type_text(&self, text: &str) {
            MOCK_TYPED.with(|t| t.borrow_mut().push_str(text));
            self.seen.lock().unwrap().push(format!("type {text}"));
        }
        fn read_label(&self, _: Target) -> String {
            // THE WEDGE, for the step-ceiling test below: a Stage call
            // that never comes back, which is what every backend's hop is
            // when the UI thread is saturated.
            while WEDGE.load(std::sync::atomic::Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(25));
            }
            "ok-text".into()
        }
        fn read_text(&self, _: Target) -> String {
            "entry-text".into()
        }
        fn is_focused(&self, _: Target) -> bool {
            true
        }
        fn image_size(&self, _: Target) -> String {
            "2x2".into()
        }
        fn image_phase(&self, _: Target) -> String {
            "shown".into()
        }
        fn image_drawn(&self, _: Target) -> String {
            "2x2".into()
        }
        fn child_texts(&self, _: Target) -> String {
            "a|b".into()
        }
        fn columns_presented(&self, target: Target) -> String {
            if target.index == 7 {
                NORMALIZED_SEEN.lock().unwrap().push(format!("{target:?}"));
            }
            String::new()
        }
        fn row_cells(&self, _: Target) -> String {
            String::new()
        }
        fn column_edges(&self, _: Target, _: usize) -> String {
            String::new()
        }
        fn header_shown(&self, _: Target) -> String {
            String::new()
        }
        /// A windowed tier: three of twelve rows realized from index 4.
        fn window_band(&self, _: Target) -> String {
            "4 12".into()
        }
        /// "" is done; the one key this stage cannot find answers the
        /// sentence a backend would, so the refusal path is a test too.
        fn scroll_to_row(&self, _: Target, key: &str) -> String {
            self.seen.lock().unwrap().push(format!("scroll_to_row {key}"));
            if key == "missing" {
                return "no row carries that key".into();
            }
            String::new()
        }
        fn kind_count(&self, _: TargetKind) -> usize {
            64
        }
        fn resolve_id(&self, kind: TargetKind, id: &str, keys: Option<&str>) -> Option<isize> {
            if id == "missing" {
                return None;
            }
            // A widget the app makes a few reads after the step is issued.
            if id == "late" {
                let asked = LATE_ASKS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                return (asked >= 3).then_some(5);
            }
            // A live copy carrying the id under other keys.
            if id == "unkeyed" {
                return keys.is_none().then_some(0);
            }
            // The superseded heart (docs/traps.md): the first answer names a
            // widget that reads off for good, every later one its live
            // replacement, which reads on.
            if id == "superseded" {
                let asked = SUPERSEDED_ASKS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                return Some(if asked == 0 { 1 } else { 0 });
            }
            if let Some(keys) = keys {
                RESOLVE_SEEN
                    .lock()
                    .unwrap()
                    .push(format!("{kind:?} {id} {keys}"));
                return Some(7);
            }
            Some(0)
        }
        fn header_click(&self, _: Target, _: u32) {}
        fn child_shares(&self, _: Target) -> String {
            "25,75".into()
        }
        fn window_title(&self, _: u64) -> String {
            "mock".to_owned()
        }
        fn window_content_size(&self, _: u64) -> (f64, f64) {
            (540.0, 330.0)
        }
        /// Surface 1 is EDITED and 0 is clean, so one stage walks both
        /// answers; a fixed `true` would pass every test for the same
        /// reason.
        fn window_dirty(&self, window: u64) -> bool {
            window == 1
        }
        fn window_fullscreen(&self, window: u64) -> bool {
            window == 1
        }
        fn user_fullscreen(&self, _: u64, _: bool) {}
        fn window_titlebar(&self, _: u64) -> Option<Titlebar> {
            None
        }
        fn move_pointer(&self, _: u64, _: PointerSpot) {}
        fn close_window(&self, _: u64) {}
        fn entry_count(&self, _: u64) -> usize {
            0
        }
        fn back(&self, _: u64) {}
        fn sheet_count(&self) -> usize {
            0
        }
        fn text_scale(&self) -> f64 {
            1.0
        }
        fn clipping(&self) -> String {
            String::new()
        }
        fn direction(&self) -> String {
            "ltr".to_owned()
        }
        fn mirrored(&self, _: Target) -> String {
            String::new()
        }
        fn platform_locale(&self) -> String {
            "en-US".to_owned()
        }
        fn hour_cycle(&self) -> String {
            "12".to_owned()
        }
        fn formatted(&self, _: &str, _: &str, _: &str) -> String {
            String::new()
        }
        fn sheet_title(&self) -> Option<String> {
            None
        }
        fn sheet_detent(&self) -> String {
            "none".to_owned()
        }
        fn dismiss_sheet(&self) {}
        fn document_titles(&self) -> Option<Vec<String>> {
            None
        }
        fn active_document(&self) -> Option<String> {
            None
        }
        fn document_dirty(&self, _: &str) -> Result<bool, String> {
            Ok(false)
        }
        fn select_document(&self, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn close_document(&self, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn new_document(&self) -> Result<(), String> {
            Ok(())
        }
        fn move_to_new_window(&self, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn close_native_window(&self) -> Result<(), String> {
            Ok(())
        }
        fn toast(&self) -> Option<(String, String)> {
            MOCK_TOAST_READS.with(|c| {
                let left = c.get();
                (left > 0).then(|| {
                    c.set(left - 1);
                    ("Hi".to_owned(), "Undo".to_owned())
                })
            })
        }
        fn toast_over_dock(&self) -> Option<String> {
            MOCK_TOAST_OVER
                .with(|c| c.get())
                .then(|| "ends at 700 over the dock, whose top is 600 (the mock)".to_owned())
        }
        fn toast_under_sheet(&self) -> Option<String> {
            None
        }
        fn toast_announced(&self, _: &str, _: &str) -> Result<(), Vec<String>> {
            Err(Vec::new())
        }
        fn toast_action(&self) -> bool {
            true
        }
        fn toast_close(&self) -> bool {
            true
        }
        fn scroll_overflow(&self, _: Target) -> String {
            String::new()
        }
        fn scroll_end(&self, _: Target) {}
        fn scroll_at_end(&self, _: Target) -> String {
            String::new()
        }
        fn scroll_at_start(&self, _: Target) -> String {
            String::new()
        }
        fn scrolled_to(&self, _: Target, _: &str) -> String {
            String::new()
        }
        fn choose(&self, _: Target, _: usize) {}
        fn selected_label(&self, _: Target) -> String {
            String::new()
        }
        fn segments(&self, _: Target) -> String {
            "Day|[Week]|Month".to_owned()
        }
        fn segment_symbol(&self, _: Target, index: usize) -> String {
            ["info", "edit"].get(index).map_or_else(|| format!("no segment {index}"), |s| (*s).to_owned())
        }
        fn button_symbol(&self, _: Target) -> String {
            "repeat_one".to_owned()
        }
        fn grid_columns(&self, _: Target, _: usize) -> String {
            String::new()
        }
        fn grid_cell_frames(&self, _: Target) -> Result<Vec<(f64, f64, f64, f64)>, String> {
            Ok(vec![(0.0, 0.0, 100.0, 50.0), (112.0, 0.0, 100.0, 50.0)])
        }
        fn text_lines(&self, _: Target) -> Result<(usize, bool), String> {
            Ok((2, true))
        }
        fn window_frame(&self, _: Target) -> Result<(f64, f64, f64, f64), String> {
            Err("<the mock lays nothing out>".to_owned())
        }
        fn width_of(&self, _: Target) -> Result<f64, String> {
            Ok(120.0)
        }
        fn laid_out_frames(&self) -> Vec<(String, u64, (f64, f64, f64, f64))> {
            Vec::new()
        }
        fn ground_top(&self, _: Target) -> Result<(u32, bool), String> {
            Ok((0x673946, false))
        }
        fn ground_fade(&self, _: Target) -> Result<(u32, u32, bool), String> {
            Ok((0xFFFFFF, 0xFFFFFF, false))
        }
        fn corner(&self, _: Target) -> Result<(f64, f64, f64), String> {
            Ok((18.0, 36.0, 12.0))
        }
        fn fill_color(&self, _: Target) -> Result<(u32, u32), String> {
            Ok((0xF2B01E, 0x000000))
        }
        fn progress_state(&self, _: Target) -> String {
            String::new()
        }
        fn window_count(&self) -> usize {
            1
        }
        fn alert_title(&self, _window: u64) -> Option<String> {
            None
        }
        fn choose_alert(&self, _choice: u32) {}
        fn notification_title(&self, _notification: u64) -> Option<String> {
            None
        }
        fn badge(&self) -> String {
            String::new()
        }
        fn video_ink(&self, _target: Target) -> String {
            String::new()
        }
        fn video_ground(&self, _target: Target) -> String {
            String::new()
        }
        fn video_box(&self, _target: Target) -> String {
            String::new()
        }
        fn video_corner(&self, _target: Target) -> String {
            String::new()
        }
        fn caption(&self, _target: Target) -> String {
            String::new()
        }
        fn ax_action(&self, _target: Target, _name: &str) -> Result<(), String> {
            Ok(())
        }
        fn session_send(&self, _action: &str) -> Result<(), String> {
            Ok(())
        }
        fn now_playing(&self) -> String {
            String::new()
        }
        fn now_playing_art(&self) -> String {
            "none".into()
        }
        fn now_playing_app(&self) -> String {
            String::new()
        }
        fn player_open(&self, _: usize) -> Result<bool, String> {
            Err("a mock stage holds no player".into())
        }
        fn display_awake(&self) -> bool {
            false
        }
        fn media_refusal(&self, _item: &str) -> Option<String> {
            None
        }
        fn captions_absent(&self, _item: &str) -> bool {
            false
        }
        fn pick_color(&self, _target: Target, _color: crate::Color) -> Result<(), String> {
            Ok(())
        }
        fn pick_emoji(&self, _emoji: &str) -> Result<(), String> {
            Ok(())
        }
        fn activate_notification(&self, _notification: u64) {}
        fn reply_notification(&self, _notification: u64, _text: &str) -> String {
            String::new()
        }
        fn open_link(&self, _url: &str) {}
        /// A picker that ANSWERS A FIXED NUMBER OF READS and is then
        /// gone: every dialog verb's postcondition is that the panel
        /// leaves, so a mock that answers forever could only walk the
        /// swallowed-press path.
        fn file_dialog_state(&self) -> Option<(String, Vec<String>)> {
            countdown(&DIALOG_READS).then(|| DIALOG.lock().unwrap().clone())?
        }
        fn choose_file(&self, _: Option<&str>) {}
        fn goto_directory(&self, _: &str) {}
        fn save_dialog_state(&self) -> Option<(String, String)> {
            countdown(&SAVE_READS).then(|| SAVE.lock().unwrap().clone())?
        }
        fn set_save_name(&self, _: &str) {}
        fn confirm_save(&self, _: bool) {}
        fn clipboard_seed(&self, _: &str, _: &str) {}
        fn clipboard_read(&self, _: &str) -> String {
            String::new()
        }
        fn alert_count(&self) -> usize {
            0
        }
        fn root_fills(&self) -> String {
            String::new()
        }
        fn mounted(&self) -> bool {
            !UNMOUNTED.load(std::sync::atomic::Ordering::Relaxed)
        }
        fn inset(&self) -> String {
            "16".into()
        }
        /// A family NAME rather than an empty string, which would pass
        /// an `expect_typeface ""` nobody would write.
        fn typeface(&self) -> String {
            "MockSystemFont".into()
        }
        /// A sentence rather than four colours: a colour string could
        /// accidentally equal a scene's expectation.
        fn app_icon(&self) -> String {
            "<mock stage draws no app icon>".into()
        }
        /// Same rule as the icon: a sentence, never a shape that could
        /// accidentally equal a scene's expectation.
        fn canvas_probe(&self, _target: Target) -> String {
            "<mock stage rasterizes nothing>".into()
        }
        /// The mock blits nothing and says so in a sentence, UNLESS a
        /// test staged an answer — the ±1 compare's negatives need this
        /// stage to hand the verb bytes it chose.
        fn canvas_ink(&self, _target: Target, _points: &str) -> String {
            INK_ANSWER
                .lock()
                .unwrap()
                .clone()
                .unwrap_or_else(|| "<mock stage blits nothing>".to_owned())
        }
        /// A SENTENCE, never "track" or "viewbox": either word would let
        /// a scene pass here with nothing rastered at all.
        fn canvas_raster_shape(&self, _target: Target) -> String {
            "<mock stage rasterizes nothing>".into()
        }
        /// The mock has no core to drive, and COUNTS instead — the frame
        /// verb's only observable in this suite.
        fn frame(&self) {
            FRAMES.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        fn container_inset(&self, _target: Target) -> String {
            "0".into()
        }
        fn container_fills(&self, _: Target) -> String {
            String::new()
        }
        /// Index 0 FILLS and every other index is short, so one stage
        /// walks both answers; a fixed empty string would pass the
        /// negative half for the positive half's reason.
        fn widget_fills(&self, t: Target) -> String {
            if t.index == 0 {
                String::new()
            } else {
                "draws 96pt of a 126pt track".into()
            }
        }
        /// The same shape: index 0 spans, every other index is short.
        fn widget_spans_breadth(&self, t: Target) -> String {
            if t.index == 0 {
                String::new()
            } else {
                "spans 79pt of its parent's 375pt breadth".into()
            }
        }
        /// The MockStage's rule: target index 1 is the tall one, so a
        /// scene can drive both directions without a toolkit.
        fn not_taller_than(&self, t: Target, against: Target) -> String {
            if t.index > against.index {
                "68pt against 57pt".into()
            } else {
                String::new()
            }
        }
        fn row_inset(&self, _: Target) -> String {
            String::new()
        }
        fn row_centered(&self, _: Target) -> String {
            String::new()
        }
        fn text_left(&self, _: Target) -> Result<f64, String> {
            Ok(24.0)
        }
        fn height_fits(&self, t: Target) -> String {
            if t.index > 0 { "62pt around 43pt of content".into() } else { String::new() }
        }
        fn fill_tint(&self, t: Target) -> String {
            if t.index == 0 { "accent".into() } else { "none".into() }
        }
        fn hover(&self, _: Target) {}
        fn rest_pointer(&self, _: Target) -> Result<(), String> {
            Ok(())
        }
        fn pointer_down(&self, _: Target) -> Result<(), String> {
            Ok(())
        }
        fn pointer_up(&self) -> Result<(), String> {
            Ok(())
        }
        fn back_help(&self, _: u64) -> String {
            String::new()
        }
        fn ground_read(&self, t: Target) -> String {
            if t.index == 0 { "gradient".into() } else { "none".into() }
        }
        fn shape_read(&self, _: Target) -> String {
            "circle".into()
        }
        fn selected_read(&self, t: Target) -> String {
            if t.index == 0 { "on".into() } else { "off".into() }
        }
        fn checked_read(&self, t: Target) -> String {
            if t.index == 0 { "on".into() } else { "off".into() }
        }
        fn label_tint(&self, _: Target) -> String {
            "accent".into()
        }
        fn dock_read(&self) -> String {
            "shown".into()
        }
        fn dock_player_read(&self) -> String {
            "bound".into()
        }
        fn dock_line_read(&self) -> String {
            "none".into()
        }
        fn dock_height_read(&self) -> String {
            "64".into()
        }
        fn cross_mode(&self, _: Target) -> String {
            "center".into()
        }
        fn row_lines(&self, _: Target, _: usize) -> String {
            String::new()
        }
        fn container_axis(&self, _: Target) -> String {
            "center".into()
        }
        fn fold_state(&self, _: Target, _: Option<Target>) -> String {
            "<mock stage folds nothing>".into()
        }
        fn section_count(&self) -> usize {
            0
        }
        fn sections_presentation(&self, _window: u64) -> String {
            "bar".into()
        }
        fn appearance(&self) -> String {
            "light system".into()
        }
        fn active_section_title(&self) -> String {
            String::new()
        }
        // The switcher row's glyph, the way menu_symbol's mock answers:
        // one row this stage claims to draw, everything else absent, so
        // the hit and the miss are both exercisable.
        fn section_symbol(&self, title: &str) -> String {
            if title == "Feed" { "home".to_owned() } else { "no such section row".to_owned() }
        }
        fn section_badge(&self, _: &str) -> String {
            "0".to_owned()
        }
        fn select_section(&self, _: usize) {}
        fn menu_activate(&self, path: &str) {
            self.seen.lock().unwrap().push(format!("menu_activate {path}"));
        }
        fn swipe_actions(&self, _: Target) -> String {
            String::new()
        }
        fn context_items(&self, _: Target) -> String {
            String::new()
        }
        fn context_open(&self, t: Target) {
            self.seen.lock().unwrap().push(format!("context_open {t:?}"));
        }
        fn menu_count(&self) -> usize {
            3
        }
        fn menu_presentation(&self) -> String {
            "regular/bar".to_owned()
        }
        fn resize_window(&self, _: u64, _: f64, _: f64) {}
        fn drag_sidebar(&self, _: f64) -> Result<(), String> {
            Ok(())
        }
        fn sidebar_width(&self) -> Result<f64, String> {
            Err(String::new())
        }
        fn split_presentation(&self) -> String {
            "unknown/stacked".to_owned()
        }
        fn panes_reading(&self) -> String {
            "unknown/0".to_owned()
        }
        fn ax(&self, _: Target) -> String {
            "button/Save".to_owned()
        }
        fn ax_hint(&self, _: Target) -> String {
            "save the draft".to_owned()
        }
        fn help_text(&self, _: Target) -> String {
            "Saves the draft".to_string()
        }
        fn tooltip_at(&self, _: Target) -> String {
            String::new()
        }
        fn clear_search(&self, _: Target) {}
        fn placeholder_text(&self, _: Target) -> String {
            String::new()
        }
        fn masked_len(&self, _: Target) -> Result<usize, MaskRead> {
            let n = MOCK_TYPED.with(|t| t.borrow().chars().count());
            if MOCK_REVEALED.with(|r| r.get()) { Err(MaskRead::Unmasked(n)) } else { Ok(n) }
        }
        fn unmasked_len(&self, _: Target) -> Result<usize, MaskRead> {
            let n = MOCK_TYPED.with(|t| t.borrow().chars().count());
            if MOCK_REVEALED.with(|r| r.get()) { Ok(n) } else { Err(MaskRead::Masked(n)) }
        }
        fn eye_focused(&self, _: Target) -> Result<bool, String> {
            Ok(false)
        }
        fn toggle_reveal(&self, _: Target, on: bool) {
            MOCK_REVEALED.with(|r| r.set(on));
        }
        fn expanded(&self, _: Target) -> Result<(bool, bool), String> {
            Ok(MOCK_EXPANDED.with(|e| e.get()))
        }
        fn collapsed_ancestor(&self, _: Target) -> Option<usize> {
            MOCK_COLLAPSED.with(|c| c.get())
        }
        fn keyboard(&self) -> Result<bool, String> {
            Ok(MOCK_KEYBOARD.with(|k| k.get()))
        }
        fn safe(&self, t: Target) -> Result<SafeWord, String> {
            match t.kind {
                TargetKind::Image => Ok(SafeWord::Bleeds),
                TargetKind::Label => Err("label#0 is covered: frame (0,500,100,20) under the keyboard (0,476,375,336)".to_owned()),
                _ => Ok(SafeWord::Safe),
            }
        }
        fn insets(&self) -> Result<(String, String), String> {
            Ok(("bar".to_owned(), "none".to_owned()))
        }
        fn content_type(&self, target: Target) -> Result<&'static str, String> {
            match target.kind {
                TargetKind::Entry => Ok("username"),
                TargetKind::SecureField => Ok("password"),
                _ => Err("no such target".to_owned()),
            }
        }
        fn secure_focused(&self) -> bool {
            MOCK_SECURE_FOCUS.with(|f| f.get())
        }
        fn href(&self, _: Target) -> String {
            String::new()
        }
        // The range reads answer NOTHING here on purpose: these mocks
        // exist for the parse/flow tests, and a mock that invented a
        // highlight would be a fixture pretending to be a platform.
        fn highlights(&self, _: Target) -> String {
            String::new()
        }
        fn selection(&self, _: Target) -> String {
            String::new()
        }
        fn revealed(&self, _: Target, _: TextRange) -> String {
            "offscreen".to_owned()
        }
        fn compose(&self, _: Target, _: &str) {}
        fn format(&self, _: Target, _: TextRange, _: &str, _: &str, _: bool) {}
        fn rich_runs(&self, _: Target) -> String {
            String::new()
        }
        fn last_edit(&self, _: Target) -> String {
            String::new()
        }
        fn press(&self, _: &str) {}
        fn menu_state(&self, _: &str, aspect: MenuAspect) -> String {
            match aspect {
                MenuAspect::Enablement => "disabled".to_owned(),
                MenuAspect::Checkedness => "checked".to_owned(),
                MenuAspect::Value => "value 1".to_owned(),
                MenuAspect::Title => "titled".to_owned(),
            }
        }
        fn menu_symbol(&self, _: &str) -> String {
            "copy".to_owned()
        }
        // A chrome that took the promotion list, and the remainder in the
        // menu bar — the macOS shape.
        fn toolbar_chrome(&self) -> String {
            "2/2/2/menubar".to_owned()
        }
        fn toolbar_item(&self, _: &str, aspect: &str) -> String {
            // Answers the two axes the way menu_state's mock does: the
            // glyph it drew, and a button the catalog disabled.
            match aspect {
                "enabled" | "disabled" => "disabled".to_owned(),
                _ => "done".to_owned(),
            }
        }
        fn shortcut(&self, spelling: &str) {
            self.seen.lock().unwrap().push(format!("shortcut {spelling}"));
        }
        fn finish(&self, code: i32, verdict: &str) {
            let _ = self.verdict.send((code, verdict.to_owned()));
            // The exit hop's wedge: `finish` prints the verdict and then
            // asks the UI thread to end the process, and THAT hop wedges
            // too (the linux lane's N=6000 — verdict at 103.63s, no exit
            // ever, killed from outside).
            while WEDGE_EXIT.load(std::sync::atomic::Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(25));
            }
        }
    }

    static SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());
    static RESOLVE_SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());
    static NORMALIZED_SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());
    static SUPERSEDED_ASKS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    static LATE_ASKS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    static WEDGE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    /// The scene-ready wait's negative: a stage that never mounts a root.
    static UNMOUNTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    static WEDGE_EXIT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    /// What MockStage::canvas_ink answers. Held for the whole of the
    /// one test that writes it, so two tests in the same binary cannot
    /// read each other's answer.
    static INK_ANSWER: Mutex<Option<String>> = Mutex::new(None);
    /// How many frames MockStage was driven. The `frame` verb's only
    /// observable in this suite — the mock has no core to tick.
    static FRAMES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    static INK_SERIAL: Mutex<()> = Mutex::new(());
    /// The picker and the save panel MockStage answers with, and how
    /// many reads each has left. Written only by the verb trace's child
    /// processes, where nothing else runs.
    static DIALOG: Mutex<Option<(String, Vec<String>)>> = Mutex::new(None);
    static SAVE: Mutex<Option<(String, String)>> = Mutex::new(None);
    static DIALOG_READS: std::sync::atomic::AtomicUsize =
        std::sync::atomic::AtomicUsize::new(0);
    static SAVE_READS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    /// One read off a dialog's remaining budget; false once it is spent.
    fn countdown(left: &std::sync::atomic::AtomicUsize) -> bool {
        use std::sync::atomic::Ordering::Relaxed;
        left.fetch_update(Relaxed, Relaxed, |n| n.checked_sub(1)).is_ok()
    }

    /// A WEDGED STEP ENDS THE RUN LEGIBLY. Before the step ceiling a
    /// step that never returned printed NOTHING, because the retry
    /// deadline is read only after a step returns (measured on all four
    /// platforms 2026-08-24, docs/measurements/choke-*-2026-08-24.txt).
    /// IN A CHILD PROCESS, because what the guard promises is that the
    /// harness LEAVES — which the process it ends cannot report.
    #[test]
    fn a_wedged_step_publishes_a_verdict_and_leaves() {
        use std::sync::atomic::Ordering::Relaxed;
        const CHILD: &str = "KAYA_HARNESS_WEDGE_CHILD";
        const CEILING: Duration = Duration::from_millis(1500);
        let me = format!(
            "{}::a_wedged_step_publishes_a_verdict_and_leaves",
            module_path!().splitn(2, "::").nth(1).unwrap()
        );
        // BOTH HOPS, because the measurement found both: a step that
        // never answers (no verdict at all) and, once a verdict IS out,
        // an exit that never runs (linux N=6000, verdict at 103.63s).
        match std::env::var(CHILD).as_deref() {
            Ok("step") => {
                WEDGE.store(true, Relaxed);
                let (tx, _rx) = std::sync::mpsc::channel();
                run(
                    parse("expect label#0 \"ok-text\"").unwrap(),
                    MockStage { seen: &SEEN, verdict: tx },
                );
                // Only reachable if the ceiling did NOT fire — the
                // parent reads this line as the failure it is.
                println!("KAYA_TEST: the wedged run returned on its own");
                return;
            }
            Ok("exit") => {
                WEDGE_EXIT.store(true, Relaxed);
                let (tx, _rx) = std::sync::mpsc::channel();
                run(
                    parse("expect label#0 \"ok-text\"").unwrap(),
                    MockStage { seen: &SEEN, verdict: tx },
                );
                println!("KAYA_TEST: the wedged finish returned on its own");
                return;
            }
            _ => {}
        }
        // The cap is the OLD behavior's stand-in for "something outside
        // kills it"; reaching it is the pre-fix red.
        let cap = Duration::from_secs(30);
        let drive = |mode: &str| -> (Option<std::process::ExitStatus>, String, Duration) {
            let log_path = std::env::temp_dir()
                .join(format!("kaya-wedge-{}-{mode}.log", std::process::id()));
            let log_file = std::fs::File::create(&log_path).unwrap();
            let mut child = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "--nocapture", "--test-threads=1", &me])
                .env(CHILD, mode)
                .env("KAYA_STEP_CEILING_MS", CEILING.as_millis().to_string())
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::from(log_file.try_clone().unwrap()))
                .stderr(std::process::Stdio::from(log_file))
                .spawn()
                .unwrap();
            let started = Instant::now();
            let status = loop {
                match child.try_wait().unwrap() {
                    Some(status) => break Some(status),
                    None if started.elapsed() > cap => {
                        let _ = child.kill();
                        let _ = child.wait();
                        break None;
                    }
                    None => std::thread::sleep(Duration::from_millis(25)),
                }
            };
            let waited = started.elapsed();
            let log = std::fs::read_to_string(&log_path).unwrap_or_default();
            let _ = std::fs::remove_file(&log_path);
            (status, log, waited)
        };

        let (status, log, waited) = drive("step");
        let status = status.unwrap_or_else(|| {
            panic!("the wedged child never left in {cap:?} — the step ceiling did not fire, \
                    which is the silence this test exists for. Its log:\n{log}")
        });
        assert_eq!(status.code(), Some(1), "the wedged child left with the wrong code:\n{log}");
        assert!(
            log.contains("KAYA_SELFTEST: FAILED (no verdict"),
            "the wedged child left without publishing a verdict:\n{log}"
        );
        // The sentence NAMES THE STEP: a fixed sentence would be printed
        // for every wedge and name none of them.
        assert!(
            log.contains(r#"Expect(label#0"#),
            "the verdict does not name the step:\n{log}"
        );
        assert!(waited >= CEILING, "the ceiling fired before its own deadline ({waited:?})");
        assert!(waited < cap, "{waited:?}");

        let (status, log, waited) = drive("exit");
        let status = status.unwrap_or_else(|| {
            panic!("the child never left in {cap:?} though its verdict was published — \
                    the exit grace did not fire. Its log:\n{log}")
        });
        // UNDER THE VERDICT'S OWN CODE: this run PASSED, and a wedged
        // exit must not turn a pass into a failure.
        assert_eq!(status.code(), Some(0), "the wedged exit left with the wrong code:\n{log}");
        assert!(
            log.contains("the verdict is published and the platform's exit path has not run"),
            "the exit grace left without saying why:\n{log}"
        );
        assert!(waited >= EXIT_GRACE, "the exit grace fired early ({waited:?})");
        assert!(waited < cap, "{waited:?}");
    }

    /// THE VERB TRACE's four promises: a failing run writes the
    /// attempts, a passing one writes nothing, the ring says how much it
    /// dropped, and a WEDGED step dumps from the watchdog
    /// (crates/kaya/src/vtrace.rs). IN CHILD PROCESSES for the
    /// parallelism: the ring and the env var that arms it are
    /// process-global, and every other test that calls `run` resets it.
    #[test]
    fn the_verb_trace_is_written_on_failure_only() {
        use std::sync::atomic::Ordering::Relaxed;
        const CHILD: &str = "KAYA_VERB_TRACE_CHILD";
        let me = format!(
            "{}::the_verb_trace_is_written_on_failure_only",
            module_path!().splitn(2, "::").nth(1).unwrap()
        );
        // Every ghost-family verb in one run, then an ACTION whose id
        // resolves only after the waiting resolver's retries, then an
        // action that fails at once (the mock's drag_file refuses).
        let dialog_stage = || {
            *DIALOG.lock().unwrap() = Some((
                "/nowhere".to_owned(),
                vec!["wanted.txt".to_owned(), "stale-sibling.txt".to_owned()],
            ));
            *SAVE.lock().unwrap() = Some(("/nowhere".to_owned(), "suggested.txt".to_owned()));
            // The picker answers the goto's breadcrumb read, the
            // file_choose row check and two dismissal attempts, then it
            // is gone — so the third attempt is the one that passes.
            DIALOG_READS.store(4, Relaxed);
            // The name read, file_save's check, and one dismissal
            // attempt.
            SAVE_READS.store(3, Relaxed);
            let (tx, _rx) = std::sync::mpsc::channel();
            run(
                parse(&format!(
                    "expect label#0 \"ok-text\"\nfile_dialog_goto {}\nfile_choose wanted.txt\n\
                     file_dialog_name final\nfile_save\nclick button@late\n\
                     drag_file \"/nowhere\" to label#0",
                    std::env::temp_dir().to_string_lossy()
                ))
                .unwrap(),
                MockStage { seen: &SEEN, verdict: tx },
            );
        };
        match std::env::var(CHILD).as_deref() {
            Ok("fail") => {
                dialog_stage();
                return;
            }
            Ok("pass") => {
                let (tx, _rx) = std::sync::mpsc::channel();
                run(
                    parse("expect label#0 \"ok-text\"").unwrap(),
                    MockStage { seen: &SEEN, verdict: tx },
                );
                return;
            }
            Ok("cap") => {
                crate::vtrace::begin(Instant::now());
                crate::vtrace::step(0, format_args!("Overflow"));
                for i in 0..crate::vtrace::STEP_HEAD + crate::vtrace::STEP_TAIL + 50 {
                    crate::vtrace::note("cap", format_args!("record {i}"));
                }
                crate::vtrace::step(1, format_args!("Next"));
                crate::vtrace::note("cap", format_args!("next step"));
                crate::vtrace::dump("the ring test");
                return;
            }
            Ok("evict") => {
                crate::vtrace::begin(Instant::now());
                let per = crate::vtrace::STEP_HEAD + crate::vtrace::STEP_TAIL;
                for step in 0..=crate::vtrace::CAP / per {
                    crate::vtrace::step(step, format_args!("Step"));
                    for i in 0..per {
                        crate::vtrace::note("cap", format_args!("s{step} r{i}"));
                    }
                }
                crate::vtrace::dump("the eviction test");
                return;
            }
            Ok("unmounted") => {
                // The scene-ready wait's loss path: no root ever comes,
                // and the verdict is that one sentence, not a step's.
                UNMOUNTED.store(true, Relaxed);
                let (tx, rx) = std::sync::mpsc::channel();
                run(
                    parse("expect label#0 \"ok-text\"").unwrap(),
                    MockStage { seen: &SEEN, verdict: tx },
                );
                // The mock's finish hands the verdict to this channel;
                // the parent reads it off stdout.
                if let Ok((code, verdict)) = rx.try_recv() {
                    println!("KAYA_TEST: verdict {code} {verdict}");
                }
                return;
            }
            Ok("wedge") => {
                // The highest-value dump: the harness thread is still
                // inside the verb, so nothing else knows what it was
                // doing.
                WEDGE.store(true, Relaxed);
                let (tx, _rx) = std::sync::mpsc::channel();
                run(
                    parse("expect label#0 \"ok-text\"").unwrap(),
                    MockStage { seen: &SEEN, verdict: tx },
                );
                println!("KAYA_TEST: the wedged run returned on its own");
                return;
            }
            _ => {}
        }
        let drive = |mode: &str| -> (std::process::Output, std::path::PathBuf, String) {
            let trace = std::env::temp_dir()
                .join(format!("kaya-vtrace-{}-{mode}.log", std::process::id()));
            let _ = std::fs::remove_file(&trace);
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "--nocapture", "--test-threads=1", &me])
                .env(CHILD, mode)
                .env("KAYA_VERB_TRACE", &trace)
                .env("KAYA_STEP_CEILING_MS", "800")
                .output()
                .unwrap();
            let text = std::fs::read_to_string(&trace).unwrap_or_default();
            (out, trace, text)
        };

        let (out, trace, _) = drive("unmounted");
        let _ = std::fs::remove_file(&trace);
        let unmounted_text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            unmounted_text.contains(SCENE_READY_MISS),
            "a stage that never mounts must end in the scene-ready sentence, got: {unmounted_text}"
        );
        assert!(
            !unmounted_text.contains("no such target"),
            "the first step ran against an unmounted scene: {unmounted_text}"
        );

        let (out, trace, text) = drive("fail");
        let _ = std::fs::remove_file(&trace);
        assert!(
            out.status.success(),
            "the failing-run child did not finish: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        for want in [
            // The dump says why it was written and what it lost.
            "dump reason=\"the verdict failed",
            "dropped=0",
            // The step boundary, so a record knows what it was inside.
            "step=5 text=\"Click(",
            // The picker's own listing: "six stale siblings" is this
            // family's failure face and nothing else keeps it.
            "stale-sibling.txt",
            // EVERY attempt of the dismissal poll — the FAILING ones by
            // name, since asserting on the last attempt alone passes with
            // the per-attempt records deleted (watched 2026-08-27).
            "verb=file_choose try=2 what=\"<- not yet: file_choose 'wanted.txt': the dialog \
             is still up",
            "verb=file_choose try=3",
            // The press, paired with the read that preceded it.
            // A `what` is one key=value field, so its own quotes are
            // flattened to `'` (vtrace's `quoted`, simdrive's rule).
            "-> stage.choose_file(Some('wanted.txt'))",
            // The aim beside the answer (docs/deferred.md's iOS-sheets
            // WATCH entry asked for exactly this).
            "the picker's breadcrumb right after the call reads",
            // The name the panel already carried, which the verb used
            // to throw away as `Some(_)`.
            "already names 'suggested.txt'",
            "verb=file_save try=1 what=\"<- not yet: file_save: the dialog is still up",
            "verb=file_save try=2",
            // The waiting resolver, and each attempt that resolved nothing.
            "-> waiting for button@late",
            "verb=resolve try=1 what=\"<- not yet\"",
            "verb=resolve try=4 what=\"<- resolved to index 5\"",
        ] {
            assert!(text.contains(want), "the trace has no {want:?}:\n{text}");
        }

        let (out, trace, text) = drive("pass");
        let existed = trace.exists();
        let _ = std::fs::remove_file(&trace);
        assert!(out.status.success(), "the passing-run child did not finish");
        assert!(
            !existed && text.is_empty(),
            "a PASSING run wrote a trace — retention is failure-only:\n{text}"
        );

        let (head, tail) = (crate::vtrace::STEP_HEAD, crate::vtrace::STEP_TAIL);
        let (out, trace, text) = drive("cap");
        let _ = std::fs::remove_file(&trace);
        assert!(out.status.success(), "the ring child did not finish");
        assert!(
            text.contains(&format!("records={} dropped=50", head + tail + 1)),
            "the ring does not report what it dropped:\n{}",
            text.lines().next().unwrap_or_default()
        );
        assert!(text.contains("what=\"record 0\""), "a step's first record was dropped");
        assert!(
            text.contains(&format!("what=\"record {}\"", head - 1)),
            "a step's first records were not all kept"
        );
        assert!(!text.contains(&format!("what=\"record {head}\"")), "the middle was not dropped");
        assert!(
            text.contains(&format!("what=\"record {}\"", head + 50)),
            "the ring dropped more than it said"
        );
        assert!(
            text.contains(&format!("what=\"record {}\"", head + tail + 49)),
            "the newest record is missing"
        );
        let gap = text.find("KAYA_VERB_TRACE: step=0 dropped=50\n").expect("the gap names its step and count");
        assert!(
            text[..gap].contains(&format!("what=\"record {}\"", head - 1))
                && text[gap..].contains(&format!("what=\"record {}\"", head + 50)),
            "the gap line is not between the step's first and last records"
        );
        assert!(text.contains("what=\"next step\""), "the next step's record is missing");

        let (out, trace, text) = drive("evict");
        let _ = std::fs::remove_file(&trace);
        assert!(out.status.success(), "the eviction child did not finish");
        let last = crate::vtrace::CAP / (head + tail);
        assert!(
            text.contains(&format!("KAYA_VERB_TRACE: step=0 dropped={}\n", head + tail)),
            "the oldest step was not evicted whole and named"
        );
        assert!(!text.contains("what=\"s0 r0\""), "the evicted step's records are still there");
        assert!(text.contains("what=\"s1 r0\""), "eviction went past the oldest step");
        assert!(
            text.contains(&format!("what=\"s{last} r{}\"", head + tail - 1)),
            "the newest step lost its records"
        );

        let (out, trace, text) = drive("wedge");
        let _ = std::fs::remove_file(&trace);
        assert_eq!(
            out.status.code(),
            Some(1),
            "the wedged child left with the wrong code: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            text.contains("dump reason=\"the step ceiling fired"),
            "the step ceiling ended the run and wrote no trace — that is the case the \
             trace exists for:\n{text}"
        );
        assert!(
            text.contains("step=0 text=\"Expect(label#"),
            "the wedge dump does not name the step it was inside:\n{text}"
        );
    }

    /// The failure sentence names its target as the scene wrote it: the
    /// windows lane's media_feed red printed `Target { kind: Label, ... }`.
    #[test]
    fn a_failure_names_its_target_as_the_scene_spells_it() {
        for (script, want, rx) in [
            ("expect label#1 \"r9 whole\"", "label#1 reads \"ok-text\", wanted \"r9 whole\""),
            ("expect label@row \"r9 whole\"", "label@row reads \"ok-text\", wanted \"r9 whole\""),
            ("expect label#last \"r9 whole\"", "label#last reads \"ok-text\", wanted \"r9 whole\""),
        ]
        .map(|(script, want)| {
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || run(parse(script).unwrap(), MockStage { seen: &SEEN, verdict: tx }));
            (script, want, rx)
        }) {
            let (code, verdict) = rx.recv().unwrap();
            assert_eq!(code, 1, "{verdict}");
            assert!(verdict.contains(want), "{script}: the verdict does not say {want:?}: {verdict}");
            assert!(!verdict.contains("Target {"), "{script}: the verdict prints a Rust struct: {verdict}");
        }
        assert_eq!(replace_spelling("label#3 and label#30, xlabel#3", "label#3", "label@row"),
            "label@row and label#30, xlabel#3");
    }

    /// The zero-expect guard fires: a script a transport mangled into
    /// nothing (or someone forgot to assert in) must fail, not pass.
    #[test]
    fn a_script_with_no_expects_fails() {
        let (tx, rx) = std::sync::mpsc::channel();
        run(
            parse("click button#0").unwrap(),
            MockStage { seen: &SEEN, verdict: tx },
        );
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 1);
        assert!(verdict.contains("no expects"), "{verdict}");
    }

    /// THE INK COMPARE IS ±1 PER CHANNEL AND NOT ±2 (ruled 2026-08-26,
    /// docs/canvas-plan.md §7.2): one unit is the macOS display-profile
    /// round trip, two is a different colour, and every failure the verb
    /// was built for moves a channel by far more than either.
    #[test]
    fn ink_tolerates_one_channel_unit_and_no_more() {
        // ONE STRING, BOTH MODES — the scene's own frozen spelling.
        let want = "light FFFFFF/D2E3F7 dark 16181C/2B3B4F";
        // THE TWO MEASURED CASES FIRST: what the mac actually reads back
        // off its own window for the bytes the core wrote, in each
        // appearance (2026-08-26 light, 2026-08-27 dark).
        assert!(ink_matches("light FFFFFF/D2E2F7", want));
        assert!(ink_matches("dark 17181D/2B3A4F", want));
        // Every channel of every colour, both directions, at the edge —
        // in BOTH modes, since the tolerance is per mode.
        for got in [
            "light FEFFFF/D2E3F7", "light FFFEFF/D2E3F7", "light FFFFFE/D2E3F7",
            "light FFFFFF/D1E3F7", "light FFFFFF/D2E2F7", "light FFFFFF/D2E3F6",
            "light FFFFFF/D3E4F8",
            "dark 15181C/2B3B4F", "dark 16171C/2B3B4F", "dark 16181B/2B3B4F",
            "dark 16181C/2A3B4F", "dark 16181C/2B3A4F", "dark 16181C/2B3B4E",
            "dark 17191D/2C3C50",
        ] {
            assert!(ink_matches(got, want), "{got} is one unit away and must pass");
        }
        // And one past it, on each side of each mode's pair.
        for got in [
            "light FDFFFF/D2E3F7", "light FFFFFF/D0E3F7", "light FFFFFF/D2E5F7",
            "light FFFFFF/D2E3F9",
            "dark 14181C/2B3B4F", "dark 16181C/293B4F", "dark 16181C/2B3D4F",
            "dark 18181C/2B3B4F",
        ] {
            assert!(!ink_matches(got, want), "{got} is two units away and must fail");
        }
        // THE MODES DO NOT BORROW EACH OTHER'S VALUES, which is the whole
        // point of naming both: the light palette's bytes measured under a
        // dark appearance is the defect that shipped, and it must fail even
        // though every one of those bytes appears in this string.
        assert!(!ink_matches("dark FFFFFF/D2E3F7", want));
        assert!(!ink_matches("light 16181C/2B3B4F", want));
        // A mode the expectation does not name never matches — it is not
        // silently treated as either half.
        assert!(!ink_matches("sepia FFFFFF/D2E3F7", want));
        // Neither is the SHAPE: a diagnostic answer, a missing colour,
        // an extra one and a value that is not six hex digits are all
        // non-matches, so they reach the failure text whole.
        for got in [
            "<mock stage blits nothing>",
            "light FFFFFF",
            "light FFFFFF/D2E3F7/D2E3F7",
            "light FFFFFF/D2E3F",
            "light FFFFFF/D2E3FZ",
            "",
        ] {
            assert!(!ink_matches(got, want), "{got:?} must not match {want:?}");
        }
    }

    /// AND THE REAL VERB SAYS BOTH VALUES when it refuses: the
    /// tolerance's whole risk is a scene going quietly green against a
    /// colour nobody meant.
    #[test]
    fn the_ink_verb_passes_at_one_unit_and_names_both_colours_at_two() {
        let _serial = INK_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let script =
            "expect_ink canvas@chart \"15,20 70,63 = light FFFFFF/D2E3F7 dark 16181C/2B3B4F\"";
        let drive = |answer: &str| -> (i32, String) {
            *INK_ANSWER.lock().unwrap() = Some(answer.to_owned());
            let (tx, rx) = std::sync::mpsc::channel();
            run(parse(script).unwrap(), MockStage { seen: &SEEN, verdict: tx });
            *INK_ANSWER.lock().unwrap() = None;
            rx.recv().unwrap()
        };
        // The mac's own reading, which is the case the ruling is for.
        let (code, verdict) = drive("light FFFFFF/D2E2F7");
        assert_eq!(code, 0, "{verdict}");
        // THE OBSERVATION IS THE WHOLE FROZEN TEXT, never the sampled
        // bytes and never just the mode that ran: the platforms
        // legitimately sample different values AND run in different
        // appearances, and the verdict is byte-compared across all of
        // them (invariant 6).
        assert!(
            verdict.contains("ink light FFFFFF/D2E3F7 dark 16181C/2B3B4F"),
            "{verdict}"
        );
        assert!(!verdict.contains("D2E2F7"), "the verdict leaked the sampled bytes: {verdict}");

        // THE SAME SCENE ON A DARK HOST publishes that same line — the
        // failure this per-mode form closes.
        let (code, dark_verdict) = drive("dark 17181D/2B3A4F");
        assert_eq!(code, 0, "{dark_verdict}");
        assert_eq!(
            verdict, dark_verdict,
            "the two appearances must publish a byte-identical verdict (invariant 6)"
        );

        let (code, verdict) = drive("light FFFFFF/D2E5F7");
        assert_eq!(code, 1, "two units must not pass: {verdict}");
        assert!(
            verdict.contains("ink light FFFFFF/D2E5F7 at 15,20 70,63, \
                              wanted light FFFFFF/D2E3F7 dark 16181C/2B3B4F"),
            "the refusal must name what was read AND what was wanted: {verdict}"
        );

        // AND THE WRONG MODE'S VALUES FAIL, which is the defect that
        // shipped: the light palette's bytes measured under a dark
        // appearance.
        let (code, verdict) = drive("dark FFFFFF/D2E3F7");
        assert_eq!(code, 1, "the light palette under a dark appearance must fail: {verdict}");
        assert!(verdict.contains("ink dark FFFFFF/D2E3F7 at 15,20 70,63"), "{verdict}");
    }

    /// expect_order parses like expect, counts as an expect for the
    /// zero-expect guard, and compares against the stage's child_texts.
    #[test]
    fn expect_order_is_an_expect() {
        let steps = parse("expect_order column#0 \"a|b\"").unwrap();
        assert_eq!(
            steps[0],
            Step::ExpectOrder(Target { kind: TargetKind::Column, index: 0, id: None, keys: None }, "a|b".into())
        );
        let (tx, rx) = std::sync::mpsc::channel();
        run(steps, MockStage { seen: &SEEN, verdict: tx });
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 0, "{verdict}");
        assert_eq!(verdict, "KAYA_SELFTEST: OK (a|b)");
        let (tx, rx) = std::sync::mpsc::channel();
        run(
            parse("expect_order column#0 \"b|a\"").unwrap(),
            MockStage { seen: &SEEN, verdict: tx },
        );
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 1);
        assert!(verdict.contains("ordered"), "{verdict}");
    }

    /// expect_shares counts as an expect for the zero-expect guard.
    /// That half is load-bearing: a scene whose only assertion is a
    /// layout one — a conformance scene — would otherwise be rejected as
    /// asserting nothing.
    #[test]
    fn expect_shares_is_an_expect() {
        let steps = parse("expect_shares column#0 \"25,75\"").unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        run(steps, MockStage { seen: &SEEN, verdict: tx });
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 0, "{verdict}");
        assert_eq!(verdict, "KAYA_SELFTEST: OK (25,75)");
        // A wrong split fails loudly rather than being tolerated: the
        // whole point of the verb is that an ordinal or equal-split
        // implementation cannot pass.
        let (tx, rx) = std::sync::mpsc::channel();
        run(
            parse("expect_shares column#0 \"50,50\"").unwrap(),
            MockStage { seen: &SEEN, verdict: tx },
        );
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 1);
        assert!(verdict.contains("splits"), "{verdict}");
    }

    /// docs/editor-plan.md E7: each branch of the two editor reads.
    #[test]
    fn overscroll_and_caret_verdicts() {
        let foot = |viewport, offset, end| TextFoot { viewport, offset, end, line: 16.0 };
        assert!(overscroll_verdict(&foot(360.0, 472.0, 832.0)).is_ok());
        assert!(overscroll_verdict(&foot(360.0, 480.0, 832.0)).is_ok());
        assert!(overscroll_verdict(&foot(360.0, 736.0, 832.0)).unwrap_err().starts_with("is scrolled past its end: 264.0 empty below"));
        assert!(overscroll_verdict(&foot(360.0, 0.0, 200.0)).is_ok());
        assert!(overscroll_verdict(&foot(360.0, 20.0, 200.0)).unwrap_err().starts_with("is scrolled 20.0 though its text fits"));
        assert!(overscroll_verdict(&foot(0.0, 0.0, 200.0)).unwrap_err().starts_with("has no viewport"));
        assert!(parse("expect_no_overscroll textarea@buffer-2").is_ok());
        let caret = |caret, ground| CaretColors { caret, ground, source: "test".into() };
        assert_eq!(caret_verdict(&caret(0x000000, 0x323534)).unwrap_err(),
            "is 000000 on 323534, 1.69:1 (test), under the 3:1 floor");
        assert!(caret_verdict(&caret(0x4FDBC8, 0x323534)).is_ok());
        assert!((contrast_ratio(0xFFFFFF, 0x000000) - 21.0).abs() < 1e-9);
        assert!(parse("expect_caret_contrast textarea#0").is_ok());
        let bar = |fade, past| BarFade { fade, past, width: KEYBOARD_BAR_FADE };
        assert!(fade_verdict(&bar(true, 80.0), true).is_ok());
        assert!(fade_verdict(&bar(false, 0.0), false).is_ok());
        assert_eq!(fade_verdict(&bar(false, 80.0), true).unwrap_err(),
            "keyboard bar disagrees with itself: fade not drawn, the row runs 80.0 past its right edge");
        assert!(fade_verdict(&bar(true, 0.0), true).unwrap_err().starts_with("keyboard bar disagrees"));
        assert!(fade_verdict(&bar(true, 80.0), false).unwrap_err().ends_with("wanted the fade off"));
        assert_eq!(fade_verdict(&BarFade { fade: true, past: 80.0, width: 24.0 }, true).unwrap_err(),
            "keyboard bar fade drawn 24.0 wide, wanted 48.0");
        assert!(parse("expect_keyboard_bar_fade maybe").is_err());
        assert!(parse("scroll_keyboard_bar end").is_ok());
    }

    /// docs/code-surface-plan.md G5: the column check, each disagreement
    /// marked, and the four clauses.
    #[test]
    fn expect_gutter_holds_every_row_to_its_number() {
        let read = pair_gutter(
            &[(0.0, 10.0, 1, true), (10.0, 20.0, 2, true), (20.0, 30.0, 2, false), (30.0, 40.0, 3, true)],
            &[(1, 5.0), (2, 15.0), (3, 35.0)],
        );
        assert_eq!(gutter_line(&read), "1 2 · 3");
        assert!(gutter_verdict(Some(&read), GutterClause::On).is_ok());
        assert!(gutter_verdict(Some(&read), GutterClause::Shows(3)).is_ok());
        assert!(gutter_verdict(Some(&read), GutterClause::Wraps(2)).is_ok());
        assert!(gutter_verdict(Some(&read), GutterClause::Hides(4)).is_ok());
        assert!(gutter_verdict(Some(&read), GutterClause::Wraps(3)).is_err());
        assert!(gutter_verdict(Some(&read), GutterClause::Hides(2)).is_err());
        assert_eq!(gutter_verdict(Some(&read), GutterClause::Off).unwrap_err(), "is drawn: 1 2 · 3");
        assert!(gutter_verdict(None, GutterClause::Off).is_ok());
        assert_eq!(gutter_verdict(None, GutterClause::On).unwrap_err(), "draws no gutter");
        // A number beside a continuation, a missing number, a wrong one, a stray.
        let bad = pair_gutter(
            &[(0.0, 10.0, 1, true), (10.0, 20.0, 1, false), (20.0, 30.0, 2, true), (30.0, 40.0, 3, true)],
            &[(1, 5.0), (2, 15.0), (4, 35.0), (9, 38.0), (7, 50.0)],
        );
        assert_eq!(
            gutter_verdict(Some(&bad), GutterClause::On).unwrap_err(),
            "disagrees with its text: 1 ·!2 2!- 3!4 (beside no line: 9)"
        );
        assert!(parse("expect_gutter textarea@code shows 0").is_err());
        assert!(parse("expect_gutter textarea@code wraps").is_err());
        assert!(parse("expect_gutter textarea@code on 3").is_err());
        assert_eq!(
            parse("expect_gutter textarea@code hides 40").unwrap()[0],
            Step::ExpectGutter(parse_target("textarea@code").unwrap(), GutterClause::Hides(40))
        );
    }

    /// docs/font-picker-plan.md §2.5, §7: the face words, the drawn face
    /// (a synthesized bold draws at 700), the picker's code-only read, and
    /// the three new verbs' grammar.
    #[test]
    fn the_font_face_and_picker_verbs_read_what_was_drawn() {
        use crate::protocol::{FontChoice, FontFace};
        let face = |weight, italic, width| FontFace { weight, italic, width };
        assert_eq!(
            parse_face_words("700 italic 5 synthesized").unwrap(),
            FaceWords { face: face(700, true, 5), synthesized: true }
        );
        for bad in ["700 italic", "0 upright 5", "1001 upright 5", "400 oblique 5", "400 upright 10", "400 upright 5 fake"] {
            assert!(parse_face_words(bad).is_err(), "{bad}");
        }
        assert_eq!(
            parse_font_choice("300 upright 5 IBM Plex Mono").unwrap(),
            FontChoice { family: "IBM Plex Mono".into(), face: face(300, false, 5) }
        );
        assert!(parse_font_choice("300 upright 5").is_err());
        let drawn = |w, i, sb, si| DrawnFace {
            family: "Monaco".into(),
            face: face(w, i, 5),
            synthetic_italic: si,
            synthetic_bold: sb,
            detail: "probe".into(),
        };
        assert_eq!(
            drawn_face_verdict(&drawn(400, false, true, false), &parse_face_words("700 upright 5 synthesized").unwrap())
                .unwrap(),
            "700 upright 5 synthesized (Monaco, probe)"
        );
        assert!(drawn_face_verdict(&drawn(400, false, false, true), &parse_face_words("400 italic 5").unwrap())
            .unwrap_err()
            .contains("reads 400 italic 5 synthesized"));
        assert!(drawn_face_verdict(&drawn(300, false, false, false), &parse_face_words("300 upright 5").unwrap()).is_ok());
        // docs/looks-plan.md §3.8: the reading measure's verdict and grammar.
        let m = |column, leading, trailing, unmeasured| MeasureRead { column, leading, trailing, unmeasured };
        assert!(measure_verdict(&m(640.0, 180.0, 180.0, 1000.0), 640.0).is_ok());
        assert!(measure_verdict(&m(343.0, 0.0, 0.0, 343.0), 640.0).is_ok(), "a phone narrower than the measure");
        assert!(measure_verdict(&m(1000.0, 0.0, 0.0, 1000.0), 640.0).unwrap_err().contains("wanted a 640-unit column"));
        assert!(measure_verdict(&m(640.0, 300.0, 60.0, 1000.0), 640.0).unwrap_err().contains("wanted it centred"));
        assert!(parse("expect_measure textarea@buffer-1 640").is_ok());
        assert!(parse("expect_measure textarea@buffer-1 0").is_err());
        let listed = |name: &str, fixed, alias| ListedFamily { name: name.into(), fixed, alias };
        let mono = vec![listed("Menlo", true, false), listed("Monaco", true, false)];
        assert!(font_dialog_verdict(Some(&mono), "code_only").is_ok());
        let mixed = vec![listed("Menlo", true, false), listed("Helvetica", false, false)];
        assert!(font_dialog_verdict(Some(&mixed), "code_only").unwrap_err().contains("Helvetica"));
        let aliased = vec![listed("Droid Sans Mono", true, false), listed("monospace", true, true)];
        assert!(font_dialog_verdict(Some(&aliased), "code_only").unwrap_err().contains("generic aliases, not installed families (1 of 2): monospace"));
        assert!(font_dialog_verdict(Some(&[]), "code_only").is_err());
        assert!(font_dialog_verdict(None, "open").is_err());
        assert!(font_dialog_verdict(None, "closed").is_ok());
        let sel = |asked: &str, selected: Option<&str>, shown| SelectedFamily {
            asked: asked.into(),
            selected: selected.map(Into::into),
            shown,
        };
        assert_eq!(font_dialog_selected_verdict(Some(&sel("Menlo", Some("Menlo"), true))).unwrap(), "selects Menlo");
        assert!(font_dialog_selected_verdict(Some(&sel("", Some("Menlo"), true))).unwrap_err().contains("no family"));
        assert!(font_dialog_selected_verdict(Some(&sel("Menlo", None, true))).unwrap_err().contains("selects no family"));
        assert!(font_dialog_selected_verdict(Some(&sel("Menlo", Some("Monaco"), true))).unwrap_err().contains("selects Monaco"));
        assert!(font_dialog_selected_verdict(Some(&sel("Menlo", Some("Menlo"), false))).unwrap_err().contains("out of the list's view"));
        assert!(font_dialog_selected_verdict(None).is_err());
        let steps = parse(
            "expect_face label@x face 300 upright 5\nexpect_face textarea@d 0:4 face label@want\n\
             pick_font \"Menlo\" 700 italic 5\npick_font cancel\npick_font label@pick\nexpect_font_dialog code_only\n\
             pick_font first 400 upright 5\nexpect_font_dialog selected",
        )
        .unwrap();
        assert!(matches!(&steps[0], Step::ExpectFontFace(_, None, Some(_), None)));
        assert!(matches!(&steps[1], Step::ExpectFontFace(_, Some(TextRange { start: 0, stop: 4 }), None, Some(_))));
        assert!(matches!(&steps[2], Step::PickFont(PickWant::Choice(c)) if c.family == "Menlo"));
        assert!(matches!(&steps[3], Step::PickFont(PickWant::Cancel)));
        assert!(matches!(&steps[4], Step::PickFont(PickWant::Label(_))));
        assert!(matches!(&steps[5], Step::ExpectFontDialog(s) if s == "code_only"));
        assert!(matches!(&steps[6], Step::PickFont(PickWant::First(f)) if f.weight == 400 && !f.italic));
        assert!(matches!(&steps[7], Step::ExpectFontDialog(s) if s == "selected"));
        assert!(parse("pick_font first 400 upright").is_err());
        assert!(parse("expect_font_dialog shown").is_err());
        assert!(parse("expect_face label@x face 300 upright").is_err());
        assert!(parse("expect_face label@x monospaced").is_ok());
    }

    /// docs/code-surface-plan.md M4, S3.
    #[test]
    fn expect_face_reads_the_resolved_family() {
        let read = |monospaced, family: &str, asked: &str| FaceRead {
            monospaced,
            family: family.into(),
            asked: asked.into(),
        };
        assert_eq!(face_verdict(&read(true, "SF Mono", ""), "monospaced").unwrap(), "monospaced SF Mono");
        assert_eq!(
            face_verdict(&read(false, "Helvetica", ""), "monospaced").unwrap_err(),
            "reads proportional Helvetica, wanted monospaced"
        );
        assert!(face_verdict(&read(false, "Georgia", "georgia"), "named").is_ok());
        assert_eq!(
            face_verdict(&read(false, "Helvetica", "Georgia"), "named").unwrap_err(),
            "reads proportional Helvetica, wanted the family \"Georgia\""
        );
        assert!(face_verdict(&read(false, "Helvetica", ""), "named").unwrap_err().contains("asked for no family"));
        assert!(parse("expect_face label@x serif").is_err());
        assert!(parse("expect_weight textarea#0 0:4 heavy").is_err());
        assert!(parse("expect_weight textarea#0 4:0 bold").is_err());
        assert!(parse("expect_weight textarea#0 bold").is_err());
        assert_eq!(
            parse("expect_weight textarea#0 0:4 bold").unwrap()[0],
            Step::ExpectWeight(parse_target("textarea#0").unwrap(), TextRange { start: 0, stop: 4 }, "bold".into())
        );
        assert!(parse("expect_scaled label@x 0").is_err());
        assert_eq!(
            parse("expect_scaled label@x 1.5").unwrap()[0],
            Step::ExpectScaled(parse_target("label@x").unwrap(), 1.5)
        );
    }

    /// expect_typeface puts the RESOLVED family in its failure text
    /// rather than the requested one, because that name IS the
    /// diagnosis: the platform's default means the presence gate refused
    /// the request, `Helvetica` on Apple means a CoreText fallback
    /// swallowed it, and the request echoed back means the read is wired
    /// to the model.
    #[test]
    fn expect_typeface_reports_the_resolved_family() {
        let steps = parse(r#"expect_typeface "Georgia""#).unwrap();
        assert_eq!(steps[0], Step::ExpectTypeface("Georgia".into()));
        assert!(parse("expect_typeface Georgia").is_err(), "the family is quoted");
        let (tx, rx) = std::sync::mpsc::channel();
        run(steps, MockStage { seen: &SEEN, verdict: tx });
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 1, "the mock resolved nothing, so this must fail");
        assert!(
            verdict.contains("typeface MockSystemFont, wanted Georgia"),
            "the failure names what the stage RESOLVED: {verdict}"
        );
        // And the passing spelling is the byte-compared observation
        // every backend has to reproduce.
        let (tx, rx) = std::sync::mpsc::channel();
        run(
            parse(r#"expect_typeface "MockSystemFont""#).unwrap(),
            MockStage { seen: &SEEN, verdict: tx },
        );
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 0, "{verdict}");
        assert_eq!(verdict, "KAYA_SELFTEST: OK (typeface MockSystemFont)");
    }

    /// expect_root_fills parses bare (the mounted root is the only
    /// thing it can mean) and reads the stage's root_fills: empty is the
    /// fill, anything else is the hug's description.
    #[test]
    fn expect_root_fills_is_an_expect() {
        let steps = parse("expect_root_fills").unwrap();
        assert_eq!(steps[0], Step::ExpectRootFills);
        assert!(parse("expect_root_fills column#0").is_err());
        let (tx, rx) = std::sync::mpsc::channel();
        run(steps, MockStage { seen: &SEEN, verdict: tx });
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 0, "{verdict}");
        assert_eq!(verdict, "KAYA_SELFTEST: OK (root fills)");
        struct Hugger(Sender<(i32, String)>);
        impl Stage for Hugger {
            fn expanded(&self, _: Target) -> Result<(bool, bool), String> {
                Err("no expander".to_owned())
            }
            fn collapsed_ancestor(&self, _: Target) -> Option<usize> {
                None
            }
            fn keyboard(&self) -> Result<bool, String> {
                Ok(false)
            }
            fn safe(&self, _: Target) -> Result<SafeWord, String> {
                Ok(SafeWord::Safe)
            }
            fn insets(&self) -> Result<(String, String), String> {
                Ok(("none".to_owned(), "none".to_owned()))
            }
            fn clipboard_seed(&self, _: &str, _: &str) {}
            fn clipboard_read(&self, _: &str) -> String {
                String::new()
            }
            fn click(&self, _: Target) {}
            fn toggle(&self, _: Target, _: bool) {}
            fn set_value(&self, _: Target, _: f64) {}
            fn hold(&self, _: Target, _: Option<f64>) -> Result<(), String> {
                Ok(())
            }
            fn release(&self, _: Target) -> Result<(), String> {
                Ok(())
            }
            fn set_date(&self, _: Target, _: crate::Date) {}
            fn set_time(&self, _: Target, _: crate::Time) {}
            fn set_color(&self, _: Target, _: crate::Color) {}
            fn color_value(&self, _: Target) -> String {
                String::new()
            }
            fn picker_value(&self, _: Target) -> String {
                String::new()
            }
            fn control_value(&self, _: Target) -> String {
                String::new()
            }
            fn unfocus(&self, _: Target) {}
            fn nudge(&self, _: Target, _: bool) {}
            fn set_thumb(&self, _: Target, _: Thumb, _: f64) {}
            fn nudge_thumb(&self, _: Target, _: Thumb, _: bool) {}
            fn thumb_fraction(&self, _: Target, _: Option<Thumb>) -> String {
                String::new()
            }
            fn ax_thumb(&self, _: Target, _: Thumb) -> String {
                String::new()
            }
            fn press_takes(&self, _: Target, _: f64) -> String {
                String::new()
            }
            fn set_text(&self, _: Target, _: &str) {}
            fn type_text(&self, _: &str) {}
            fn read_label(&self, _: Target) -> String {
                String::new()
            }
            fn read_text(&self, _: Target) -> String {
                String::new()
            }
            fn is_focused(&self, _: Target) -> bool {
                false
            }
            fn image_size(&self, _: Target) -> String {
                String::new()
            }
            fn image_phase(&self, _: Target) -> String {
                String::new()
            }
            fn image_drawn(&self, _: Target) -> String {
                String::new()
            }
            fn child_texts(&self, _: Target) -> String {
                String::new()
            }
            fn columns_presented(&self, _: Target) -> String {
                String::new()
            }
            fn row_cells(&self, _: Target) -> String {
                String::new()
            }
            fn column_edges(&self, _: Target, _: usize) -> String {
                String::new()
            }
            fn header_shown(&self, _: Target) -> String {
                String::new()
            }
            fn window_band(&self, _: Target) -> String {
                String::new()
            }
            fn scroll_to_row(&self, _: Target, _: &str) -> String {
                String::new()
            }
            fn resolve_id(&self, _: TargetKind, _: &str, _: Option<&str>) -> Option<isize> {
                Some(0)
            }
            fn kind_count(&self, _: TargetKind) -> usize {
                64
            }
            fn header_click(&self, _: Target, _: u32) {}
            fn child_shares(&self, _: Target) -> String {
                String::new()
            }
            fn window_title(&self, _: u64) -> String {
            "mock".to_owned()
        }
        fn window_content_size(&self, _: u64) -> (f64, f64) {
            (540.0, 330.0)
        }
        fn window_dirty(&self, _: u64) -> bool {
            false
        }
        fn window_fullscreen(&self, _: u64) -> bool {
            false
        }
        fn user_fullscreen(&self, _: u64, _: bool) {}
        fn window_titlebar(&self, _: u64) -> Option<Titlebar> {
            None
        }
        fn move_pointer(&self, _: u64, _: PointerSpot) {}
        fn close_window(&self, _: u64) {}
        fn entry_count(&self, _: u64) -> usize {
            0
        }
        fn back(&self, _: u64) {}
        fn sheet_count(&self) -> usize {
            0
        }
        fn text_scale(&self) -> f64 {
            1.0
        }
        fn clipping(&self) -> String {
            String::new()
        }
        fn direction(&self) -> String {
            "ltr".to_owned()
        }
        fn mirrored(&self, _: Target) -> String {
            String::new()
        }
        fn platform_locale(&self) -> String {
            "en-US".to_owned()
        }
        fn hour_cycle(&self) -> String {
            "12".to_owned()
        }
        fn formatted(&self, _: &str, _: &str, _: &str) -> String {
            String::new()
        }
        fn sheet_title(&self) -> Option<String> {
            None
        }
        fn sheet_detent(&self) -> String {
            "none".to_owned()
        }
        fn dismiss_sheet(&self) {}
        fn document_titles(&self) -> Option<Vec<String>> {
            None
        }
        fn active_document(&self) -> Option<String> {
            None
        }
        fn document_dirty(&self, _: &str) -> Result<bool, String> {
            Ok(false)
        }
        fn select_document(&self, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn close_document(&self, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn new_document(&self) -> Result<(), String> {
            Ok(())
        }
        fn move_to_new_window(&self, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn close_native_window(&self) -> Result<(), String> {
            Ok(())
        }
        fn toast(&self) -> Option<(String, String)> {
            None
        }
        fn toast_over_dock(&self) -> Option<String> {
            None
        }
        fn toast_under_sheet(&self) -> Option<String> {
            None
        }
        fn toast_announced(&self, _: &str, _: &str) -> Result<(), Vec<String>> {
            Err(Vec::new())
        }
        fn toast_action(&self) -> bool {
            true
        }
        fn toast_close(&self) -> bool {
            true
        }
        fn scroll_overflow(&self, _: Target) -> String {
            String::new()
        }
        fn scroll_end(&self, _: Target) {}
        fn scroll_at_end(&self, _: Target) -> String {
            String::new()
        }
        fn scroll_at_start(&self, _: Target) -> String {
            String::new()
        }
        fn scrolled_to(&self, _: Target, _: &str) -> String {
            String::new()
        }
        fn choose(&self, _: Target, _: usize) {}
        fn selected_label(&self, _: Target) -> String {
            String::new()
        }
        fn segments(&self, _: Target) -> String {
            String::new()
        }
        fn segment_symbol(&self, _: Target, _: usize) -> String {
            String::new()
        }
        fn button_symbol(&self, _: Target) -> String {
            String::new()
        }
        fn grid_columns(&self, _: Target, _: usize) -> String {
            String::new()
        }
        fn grid_cell_frames(&self, _: Target) -> Result<Vec<(f64, f64, f64, f64)>, String> {
            Ok(vec![(0.0, 0.0, 100.0, 50.0), (112.0, 0.0, 100.0, 50.0)])
        }
        fn text_lines(&self, _: Target) -> Result<(usize, bool), String> {
            Ok((2, true))
        }
        fn window_frame(&self, _: Target) -> Result<(f64, f64, f64, f64), String> {
            Err("<the mock lays nothing out>".to_owned())
        }
        fn width_of(&self, _: Target) -> Result<f64, String> {
            Ok(120.0)
        }
        fn laid_out_frames(&self) -> Vec<(String, u64, (f64, f64, f64, f64))> {
            Vec::new()
        }
        fn ground_top(&self, _: Target) -> Result<(u32, bool), String> {
            Ok((0x673946, false))
        }
        fn ground_fade(&self, _: Target) -> Result<(u32, u32, bool), String> {
            Ok((0xFFFFFF, 0xFFFFFF, false))
        }
        fn corner(&self, _: Target) -> Result<(f64, f64, f64), String> {
            Ok((18.0, 36.0, 12.0))
        }
        fn fill_color(&self, _: Target) -> Result<(u32, u32), String> {
            Ok((0xF2B01E, 0x000000))
        }
        fn progress_state(&self, _: Target) -> String {
            String::new()
        }
        fn window_count(&self) -> usize {
            1
        }
        fn root_fills(&self) -> String {
                "34x27pt inside 390x844pt".into()
            }
            fn container_fills(&self, _: Target) -> String {
                "children span 92pt of 298pt".into()
            }
            fn widget_fills(&self, _: Target) -> String {
                "draws 96pt of a 126pt track".into()
            }
            fn widget_spans_breadth(&self, _: Target) -> String {
                String::new()
            }
            fn not_taller_than(&self, _: Target, _: Target) -> String {
                String::new()
            }
            fn row_inset(&self, _: Target) -> String {
                String::new()
            }
            fn row_centered(&self, _: Target) -> String {
                String::new()
            }
            fn text_left(&self, _: Target) -> Result<f64, String> {
                Err("<the mock lays nothing out>".to_owned())
            }
            fn height_fits(&self, _: Target) -> String {
                String::new()
            }
            fn fill_tint(&self, _: Target) -> String {
                String::new()
            }
            fn hover(&self, _: Target) {}
            fn rest_pointer(&self, _: Target) -> Result<(), String> {
                Ok(())
            }
            fn pointer_down(&self, _: Target) -> Result<(), String> {
                Ok(())
            }
            fn pointer_up(&self) -> Result<(), String> {
                Ok(())
            }
            fn back_help(&self, _: u64) -> String {
                String::new()
            }
            fn ground_read(&self, _: Target) -> String {
                String::new()
            }
            fn shape_read(&self, _: Target) -> String {
                String::new()
            }
            fn selected_read(&self, _: Target) -> String {
                String::new()
            }
            fn checked_read(&self, _: Target) -> String {
                String::new()
            }
            fn label_tint(&self, _: Target) -> String {
                String::new()
            }
            fn dock_read(&self) -> String {
                String::new()
            }
            fn dock_player_read(&self) -> String {
                String::new()
            }
            fn dock_line_read(&self) -> String {
                String::new()
            }
            fn dock_height_read(&self) -> String {
                String::new()
            }
            fn cross_mode(&self, _: Target) -> String {
                "start".into()
            }
            fn row_lines(&self, _: Target, _: usize) -> String {
                String::new()
            }
            fn container_axis(&self, _: Target) -> String {
                "start".into()
            }
            fn alert_title(&self, _window: u64) -> Option<String> {
            None
        }
        fn mounted(&self) -> bool {
            true
        }
        fn fold_state(&self, _: Target, _: Option<Target>) -> String {
            "<mock stage folds nothing>".into()
        }
        fn inset(&self) -> String {
            "16".into()
        }
        /// A family NAME rather than an empty string, which would pass
        /// an `expect_typeface ""` nobody would write.
        fn typeface(&self) -> String {
            "MockSystemFont".into()
        }
        /// A sentence rather than four colours: a colour string could
        /// accidentally equal a scene's expectation.
        fn app_icon(&self) -> String {
            "<mock stage draws no app icon>".into()
        }
        /// Same rule as the icon: a sentence, never a shape that could
        /// accidentally equal a scene's expectation.
        fn canvas_probe(&self, _target: Target) -> String {
            "<mock stage rasterizes nothing>".into()
        }
        fn canvas_ink(&self, _target: Target, _points: &str) -> String {
            "<mock stage blits nothing>".into()
        }
        fn canvas_raster_shape(&self, _target: Target) -> String {
            "<mock stage rasterizes nothing>".into()
        }
        fn frame(&self) {}
        fn container_inset(&self, _target: Target) -> String {
            "0".into()
        }
        fn choose_alert(&self, _choice: u32) {}
        fn notification_title(&self, _notification: u64) -> Option<String> {
            None
        }
        fn badge(&self) -> String {
            String::new()
        }
        fn video_ink(&self, _target: Target) -> String {
            String::new()
        }
        fn video_ground(&self, _target: Target) -> String {
            String::new()
        }
        fn video_box(&self, _target: Target) -> String {
            String::new()
        }
        fn video_corner(&self, _target: Target) -> String {
            String::new()
        }
        fn caption(&self, _target: Target) -> String {
            String::new()
        }
        fn ax_action(&self, _target: Target, _name: &str) -> Result<(), String> {
            Ok(())
        }
        fn session_send(&self, _action: &str) -> Result<(), String> {
            Ok(())
        }
        fn now_playing(&self) -> String {
            String::new()
        }
        fn now_playing_art(&self) -> String {
            "none".into()
        }
        fn now_playing_app(&self) -> String {
            String::new()
        }
        fn player_open(&self, _: usize) -> Result<bool, String> {
            Err("a mock stage holds no player".into())
        }
        fn display_awake(&self) -> bool {
            false
        }
        fn media_refusal(&self, _item: &str) -> Option<String> {
            None
        }
        fn captions_absent(&self, _item: &str) -> bool {
            false
        }
        fn pick_color(&self, _target: Target, _color: crate::Color) -> Result<(), String> {
            Ok(())
        }
        fn pick_emoji(&self, _emoji: &str) -> Result<(), String> {
            Ok(())
        }
        fn activate_notification(&self, _notification: u64) {}
        fn reply_notification(&self, _notification: u64, _text: &str) -> String {
            String::new()
        }
        fn open_link(&self, _url: &str) {}
        fn file_dialog_state(&self) -> Option<(String, Vec<String>)> {
            None
        }
        fn choose_file(&self, _: Option<&str>) {}
        fn goto_directory(&self, _: &str) {}
        fn save_dialog_state(&self) -> Option<(String, String)> {
            None
        }
        fn set_save_name(&self, _: &str) {}
        fn confirm_save(&self, _: bool) {}
        fn alert_count(&self) -> usize {
            0
        }
        fn section_count(&self) -> usize {
            0
        }
        fn sections_presentation(&self, _window: u64) -> String {
            "bar".into()
        }
        fn appearance(&self) -> String {
            "light system".into()
        }
        fn active_section_title(&self) -> String {
            String::new()
        }
        fn section_badge(&self, _: &str) -> String {
            "0".to_owned()
        }
        fn section_symbol(&self, _: &str) -> String {
            String::new()
        }
        fn select_section(&self, _: usize) {}
        fn menu_activate(&self, _: &str) {}
        fn context_open(&self, _: Target) {}
        fn swipe_actions(&self, _: Target) -> String {
            String::new()
        }
        fn context_items(&self, _: Target) -> String {
            String::new()
        }
        fn menu_count(&self) -> usize {
            0
        }
        fn menu_presentation(&self) -> String {
            "regular/none".to_owned()
        }
        fn resize_window(&self, _: u64, _: f64, _: f64) {}
        fn drag_sidebar(&self, _: f64) -> Result<(), String> {
            Ok(())
        }
        fn sidebar_width(&self) -> Result<f64, String> {
            Err(String::new())
        }
        fn split_presentation(&self) -> String {
            "unknown/stacked".to_owned()
        }
        fn panes_reading(&self) -> String {
            "unknown/0".to_owned()
        }
        fn ax(&self, _: Target) -> String {
            "unknown/".to_owned()
        }
        fn ax_hint(&self, _: Target) -> String {
            String::new()
        }
        fn help_text(&self, _: Target) -> String {
            String::new()
        }
        fn tooltip_at(&self, _: Target) -> String {
            String::new()
        }
        fn clear_search(&self, _: Target) {}
        fn placeholder_text(&self, _: Target) -> String {
            String::new()
        }
        fn masked_len(&self, _: Target) -> Result<usize, MaskRead> {
            Err(MaskRead::NoSuchTarget)
        }
        fn unmasked_len(&self, _: Target) -> Result<usize, MaskRead> {
            Err(MaskRead::NoSuchTarget)
        }
        fn toggle_reveal(&self, _: Target, _: bool) {}
        fn eye_focused(&self, _: Target) -> Result<bool, String> {
            Ok(false)
        }
        fn content_type(&self, _: Target) -> Result<&'static str, String> {
            Err("no such target".to_owned())
        }
        fn secure_focused(&self) -> bool {
            false
        }
        fn href(&self, _: Target) -> String {
            String::new()
        }
        // The range reads answer NOTHING here on purpose: these mocks
        // exist for the parse/flow tests, and a mock that invented a
        // highlight would be a fixture pretending to be a platform.
        fn highlights(&self, _: Target) -> String {
            String::new()
        }
        fn selection(&self, _: Target) -> String {
            String::new()
        }
        fn revealed(&self, _: Target, _: TextRange) -> String {
            "offscreen".to_owned()
        }
        fn compose(&self, _: Target, _: &str) {}
        fn format(&self, _: Target, _: TextRange, _: &str, _: &str, _: bool) {}
        fn rich_runs(&self, _: Target) -> String {
            String::new()
        }
        fn last_edit(&self, _: Target) -> String {
            String::new()
        }
        fn press(&self, _: &str) {}
        fn menu_state(&self, _: &str, _: MenuAspect) -> String {
            String::new()
        }
        fn menu_symbol(&self, _: &str) -> String {
            String::new()
        }
        fn toolbar_chrome(&self) -> String {
            String::new()
        }
        fn toolbar_item(&self, _: &str, _: &str) -> String {
            String::new()
        }
        fn shortcut(&self, _: &str) {}
        fn finish(&self, code: i32, verdict: &str) {
                let _ = self.0.send((code, verdict.to_owned()));
            }
        }
        let (tx, rx) = std::sync::mpsc::channel();
        run(parse("expect_root_fills").unwrap(), Hugger(tx));
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 1);
        assert!(verdict.contains("root hugs"), "{verdict}");
    }

    /// expect_fills takes a container target and fails with the
    /// platform's slack description. The pass half is load-bearing:
    /// growers that hold their ratio at natural size pass every share
    /// assertion while consuming nothing — this is the verb that sees
    /// the leftover (the AppKit gravity-areas miss, found only because a
    /// 540x330 window made 200pt of slack impossible to overlook).
    #[test]
    fn expect_fills_is_an_expect() {
        let steps = parse("expect_fills column#0").unwrap();
        assert_eq!(
            steps[0],
            Step::ExpectFills(Target { kind: TargetKind::Column, index: 0, id: None, keys: None })
        );
        let (tx, rx) = std::sync::mpsc::channel();
        run(steps, MockStage { seen: &SEEN, verdict: tx });
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 0, "{verdict}");
        assert_eq!(verdict, "KAYA_SELFTEST: OK (column#0 fills)");
        // Slack fails loudly: the whole point of the verb is that
        // ratio-at-minimum cannot pass it.
        struct Pooler(Sender<(i32, String)>);
        impl Stage for Pooler {
            fn expanded(&self, _: Target) -> Result<(bool, bool), String> {
                Err("no expander".to_owned())
            }
            fn collapsed_ancestor(&self, _: Target) -> Option<usize> {
                None
            }
            fn keyboard(&self) -> Result<bool, String> {
                Ok(false)
            }
            fn safe(&self, _: Target) -> Result<SafeWord, String> {
                Ok(SafeWord::Safe)
            }
            fn insets(&self) -> Result<(String, String), String> {
                Ok(("none".to_owned(), "none".to_owned()))
            }
            fn clipboard_seed(&self, _: &str, _: &str) {}
            fn clipboard_read(&self, _: &str) -> String {
                String::new()
            }
            fn click(&self, _: Target) {}
            fn toggle(&self, _: Target, _: bool) {}
            fn set_value(&self, _: Target, _: f64) {}
            fn hold(&self, _: Target, _: Option<f64>) -> Result<(), String> {
                Ok(())
            }
            fn release(&self, _: Target) -> Result<(), String> {
                Ok(())
            }
            fn set_date(&self, _: Target, _: crate::Date) {}
            fn set_time(&self, _: Target, _: crate::Time) {}
            fn set_color(&self, _: Target, _: crate::Color) {}
            fn color_value(&self, _: Target) -> String {
                String::new()
            }
            fn picker_value(&self, _: Target) -> String {
                String::new()
            }
            fn control_value(&self, _: Target) -> String {
                String::new()
            }
            fn unfocus(&self, _: Target) {}
            fn nudge(&self, _: Target, _: bool) {}
            fn set_thumb(&self, _: Target, _: Thumb, _: f64) {}
            fn nudge_thumb(&self, _: Target, _: Thumb, _: bool) {}
            fn thumb_fraction(&self, _: Target, _: Option<Thumb>) -> String {
                String::new()
            }
            fn ax_thumb(&self, _: Target, _: Thumb) -> String {
                String::new()
            }
            fn press_takes(&self, _: Target, _: f64) -> String {
                String::new()
            }
            fn set_text(&self, _: Target, _: &str) {}
            fn type_text(&self, _: &str) {}
            fn read_label(&self, _: Target) -> String {
                String::new()
            }
            fn read_text(&self, _: Target) -> String {
                String::new()
            }
            fn is_focused(&self, _: Target) -> bool {
                false
            }
            fn image_size(&self, _: Target) -> String {
                String::new()
            }
            fn image_phase(&self, _: Target) -> String {
                String::new()
            }
            fn image_drawn(&self, _: Target) -> String {
                String::new()
            }
            fn child_texts(&self, _: Target) -> String {
                String::new()
            }
            fn columns_presented(&self, _: Target) -> String {
                String::new()
            }
            fn row_cells(&self, _: Target) -> String {
                String::new()
            }
            fn column_edges(&self, _: Target, _: usize) -> String {
                String::new()
            }
            fn header_shown(&self, _: Target) -> String {
                String::new()
            }
            fn window_band(&self, _: Target) -> String {
                String::new()
            }
            fn scroll_to_row(&self, _: Target, _: &str) -> String {
                String::new()
            }
            fn resolve_id(&self, _: TargetKind, _: &str, _: Option<&str>) -> Option<isize> {
                Some(0)
            }
            fn kind_count(&self, _: TargetKind) -> usize {
                64
            }
            fn header_click(&self, _: Target, _: u32) {}
            fn child_shares(&self, _: Target) -> String {
                String::new()
            }
            fn window_title(&self, _: u64) -> String {
            "mock".to_owned()
        }
        fn window_content_size(&self, _: u64) -> (f64, f64) {
            (540.0, 330.0)
        }
        fn window_dirty(&self, _: u64) -> bool {
            false
        }
        fn window_fullscreen(&self, _: u64) -> bool {
            false
        }
        fn user_fullscreen(&self, _: u64, _: bool) {}
        fn window_titlebar(&self, _: u64) -> Option<Titlebar> {
            None
        }
        fn move_pointer(&self, _: u64, _: PointerSpot) {}
        fn close_window(&self, _: u64) {}
        fn entry_count(&self, _: u64) -> usize {
            0
        }
        fn back(&self, _: u64) {}
        fn sheet_count(&self) -> usize {
            0
        }
        fn text_scale(&self) -> f64 {
            1.0
        }
        fn clipping(&self) -> String {
            String::new()
        }
        fn direction(&self) -> String {
            "ltr".to_owned()
        }
        fn mirrored(&self, _: Target) -> String {
            String::new()
        }
        fn platform_locale(&self) -> String {
            "en-US".to_owned()
        }
        fn hour_cycle(&self) -> String {
            "12".to_owned()
        }
        fn formatted(&self, _: &str, _: &str, _: &str) -> String {
            String::new()
        }
        fn sheet_title(&self) -> Option<String> {
            None
        }
        fn sheet_detent(&self) -> String {
            "none".to_owned()
        }
        fn dismiss_sheet(&self) {}
        fn document_titles(&self) -> Option<Vec<String>> {
            None
        }
        fn active_document(&self) -> Option<String> {
            None
        }
        fn document_dirty(&self, _: &str) -> Result<bool, String> {
            Ok(false)
        }
        fn select_document(&self, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn close_document(&self, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn new_document(&self) -> Result<(), String> {
            Ok(())
        }
        fn move_to_new_window(&self, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn close_native_window(&self) -> Result<(), String> {
            Ok(())
        }
        fn toast(&self) -> Option<(String, String)> {
            None
        }
        fn toast_over_dock(&self) -> Option<String> {
            None
        }
        fn toast_under_sheet(&self) -> Option<String> {
            None
        }
        fn toast_announced(&self, _: &str, _: &str) -> Result<(), Vec<String>> {
            Err(Vec::new())
        }
        fn toast_action(&self) -> bool {
            true
        }
        fn toast_close(&self) -> bool {
            true
        }
        fn scroll_overflow(&self, _: Target) -> String {
            String::new()
        }
        fn scroll_end(&self, _: Target) {}
        fn scroll_at_end(&self, _: Target) -> String {
            String::new()
        }
        fn scroll_at_start(&self, _: Target) -> String {
            String::new()
        }
        fn scrolled_to(&self, _: Target, _: &str) -> String {
            String::new()
        }
        fn choose(&self, _: Target, _: usize) {}
        fn selected_label(&self, _: Target) -> String {
            String::new()
        }
        fn segments(&self, _: Target) -> String {
            String::new()
        }
        fn segment_symbol(&self, _: Target, _: usize) -> String {
            String::new()
        }
        fn button_symbol(&self, _: Target) -> String {
            String::new()
        }
        fn grid_columns(&self, _: Target, _: usize) -> String {
            String::new()
        }
        fn grid_cell_frames(&self, _: Target) -> Result<Vec<(f64, f64, f64, f64)>, String> {
            Ok(vec![(0.0, 0.0, 100.0, 50.0), (112.0, 0.0, 100.0, 50.0)])
        }
        fn text_lines(&self, _: Target) -> Result<(usize, bool), String> {
            Ok((2, true))
        }
        fn window_frame(&self, _: Target) -> Result<(f64, f64, f64, f64), String> {
            Err("<the mock lays nothing out>".to_owned())
        }
        fn width_of(&self, _: Target) -> Result<f64, String> {
            Ok(120.0)
        }
        fn laid_out_frames(&self) -> Vec<(String, u64, (f64, f64, f64, f64))> {
            Vec::new()
        }
        fn ground_top(&self, _: Target) -> Result<(u32, bool), String> {
            Ok((0x673946, false))
        }
        fn ground_fade(&self, _: Target) -> Result<(u32, u32, bool), String> {
            Ok((0xFFFFFF, 0xFFFFFF, false))
        }
        fn corner(&self, _: Target) -> Result<(f64, f64, f64), String> {
            Ok((18.0, 36.0, 12.0))
        }
        fn fill_color(&self, _: Target) -> Result<(u32, u32), String> {
            Ok((0xF2B01E, 0x000000))
        }
        fn progress_state(&self, _: Target) -> String {
            String::new()
        }
        fn window_count(&self) -> usize {
            1
        }
        fn root_fills(&self) -> String {
                String::new()
            }
            fn container_fills(&self, _: Target) -> String {
                "children span 92pt of 298pt".into()
            }
            fn widget_fills(&self, _: Target) -> String {
                "draws 96pt of a 126pt track".into()
            }
            fn widget_spans_breadth(&self, _: Target) -> String {
                String::new()
            }
            fn not_taller_than(&self, _: Target, _: Target) -> String {
                String::new()
            }
            fn row_inset(&self, _: Target) -> String {
                String::new()
            }
            fn row_centered(&self, _: Target) -> String {
                String::new()
            }
            fn text_left(&self, _: Target) -> Result<f64, String> {
                Err("<the mock lays nothing out>".to_owned())
            }
            fn height_fits(&self, _: Target) -> String {
                String::new()
            }
            fn fill_tint(&self, _: Target) -> String {
                String::new()
            }
            fn hover(&self, _: Target) {}
            fn rest_pointer(&self, _: Target) -> Result<(), String> {
                Ok(())
            }
            fn pointer_down(&self, _: Target) -> Result<(), String> {
                Ok(())
            }
            fn pointer_up(&self) -> Result<(), String> {
                Ok(())
            }
            fn back_help(&self, _: u64) -> String {
                String::new()
            }
            fn ground_read(&self, _: Target) -> String {
                String::new()
            }
            fn shape_read(&self, _: Target) -> String {
                String::new()
            }
            fn selected_read(&self, _: Target) -> String {
                String::new()
            }
            fn checked_read(&self, _: Target) -> String {
                String::new()
            }
            fn label_tint(&self, _: Target) -> String {
                String::new()
            }
            fn dock_read(&self) -> String {
                String::new()
            }
            fn dock_player_read(&self) -> String {
                String::new()
            }
            fn dock_line_read(&self) -> String {
                String::new()
            }
            fn dock_height_read(&self) -> String {
                String::new()
            }
            fn cross_mode(&self, _: Target) -> String {
                "start".into()
            }
            fn row_lines(&self, _: Target, _: usize) -> String {
                String::new()
            }
            fn container_axis(&self, _: Target) -> String {
                "start".into()
            }
            fn alert_title(&self, _window: u64) -> Option<String> {
            None
        }
        fn mounted(&self) -> bool {
            true
        }
        fn fold_state(&self, _: Target, _: Option<Target>) -> String {
            "<mock stage folds nothing>".into()
        }
        fn inset(&self) -> String {
            "16".into()
        }
        /// A family NAME rather than an empty string, which would pass
        /// an `expect_typeface ""` nobody would write.
        fn typeface(&self) -> String {
            "MockSystemFont".into()
        }
        /// A sentence rather than four colours: a colour string could
        /// accidentally equal a scene's expectation.
        fn app_icon(&self) -> String {
            "<mock stage draws no app icon>".into()
        }
        /// Same rule as the icon: a sentence, never a shape that could
        /// accidentally equal a scene's expectation.
        fn canvas_probe(&self, _target: Target) -> String {
            "<mock stage rasterizes nothing>".into()
        }
        fn canvas_ink(&self, _target: Target, _points: &str) -> String {
            "<mock stage blits nothing>".into()
        }
        fn canvas_raster_shape(&self, _target: Target) -> String {
            "<mock stage rasterizes nothing>".into()
        }
        fn frame(&self) {}
        fn container_inset(&self, _target: Target) -> String {
            "0".into()
        }
        fn choose_alert(&self, _choice: u32) {}
        fn notification_title(&self, _notification: u64) -> Option<String> {
            None
        }
        fn badge(&self) -> String {
            String::new()
        }
        fn video_ink(&self, _target: Target) -> String {
            String::new()
        }
        fn video_ground(&self, _target: Target) -> String {
            String::new()
        }
        fn video_box(&self, _target: Target) -> String {
            String::new()
        }
        fn video_corner(&self, _target: Target) -> String {
            String::new()
        }
        fn caption(&self, _target: Target) -> String {
            String::new()
        }
        fn ax_action(&self, _target: Target, _name: &str) -> Result<(), String> {
            Ok(())
        }
        fn session_send(&self, _action: &str) -> Result<(), String> {
            Ok(())
        }
        fn now_playing(&self) -> String {
            String::new()
        }
        fn now_playing_art(&self) -> String {
            "none".into()
        }
        fn now_playing_app(&self) -> String {
            String::new()
        }
        fn player_open(&self, _: usize) -> Result<bool, String> {
            Err("a mock stage holds no player".into())
        }
        fn display_awake(&self) -> bool {
            false
        }
        fn media_refusal(&self, _item: &str) -> Option<String> {
            None
        }
        fn captions_absent(&self, _item: &str) -> bool {
            false
        }
        fn pick_color(&self, _target: Target, _color: crate::Color) -> Result<(), String> {
            Ok(())
        }
        fn pick_emoji(&self, _emoji: &str) -> Result<(), String> {
            Ok(())
        }
        fn activate_notification(&self, _notification: u64) {}
        fn reply_notification(&self, _notification: u64, _text: &str) -> String {
            String::new()
        }
        fn open_link(&self, _url: &str) {}
        fn file_dialog_state(&self) -> Option<(String, Vec<String>)> {
            None
        }
        fn choose_file(&self, _: Option<&str>) {}
        fn goto_directory(&self, _: &str) {}
        fn save_dialog_state(&self) -> Option<(String, String)> {
            None
        }
        fn set_save_name(&self, _: &str) {}
        fn confirm_save(&self, _: bool) {}
        fn alert_count(&self) -> usize {
            0
        }
        fn section_count(&self) -> usize {
            0
        }
        fn sections_presentation(&self, _window: u64) -> String {
            "bar".into()
        }
        fn appearance(&self) -> String {
            "light system".into()
        }
        fn active_section_title(&self) -> String {
            String::new()
        }
        fn section_badge(&self, _: &str) -> String {
            "0".to_owned()
        }
        fn section_symbol(&self, _: &str) -> String {
            String::new()
        }
        fn select_section(&self, _: usize) {}
        fn menu_activate(&self, _: &str) {}
        fn context_open(&self, _: Target) {}
        fn swipe_actions(&self, _: Target) -> String {
            String::new()
        }
        fn context_items(&self, _: Target) -> String {
            String::new()
        }
        fn menu_count(&self) -> usize {
            0
        }
        fn menu_presentation(&self) -> String {
            "regular/none".to_owned()
        }
        fn resize_window(&self, _: u64, _: f64, _: f64) {}
        fn drag_sidebar(&self, _: f64) -> Result<(), String> {
            Ok(())
        }
        fn sidebar_width(&self) -> Result<f64, String> {
            Err(String::new())
        }
        fn split_presentation(&self) -> String {
            "unknown/stacked".to_owned()
        }
        fn panes_reading(&self) -> String {
            "unknown/0".to_owned()
        }
        fn ax(&self, _: Target) -> String {
            "unknown/".to_owned()
        }
        fn ax_hint(&self, _: Target) -> String {
            String::new()
        }
        fn help_text(&self, _: Target) -> String {
            String::new()
        }
        fn tooltip_at(&self, _: Target) -> String {
            String::new()
        }
        fn clear_search(&self, _: Target) {}
        fn placeholder_text(&self, _: Target) -> String {
            String::new()
        }
        fn masked_len(&self, _: Target) -> Result<usize, MaskRead> {
            Err(MaskRead::NoSuchTarget)
        }
        fn unmasked_len(&self, _: Target) -> Result<usize, MaskRead> {
            Err(MaskRead::NoSuchTarget)
        }
        fn toggle_reveal(&self, _: Target, _: bool) {}
        fn eye_focused(&self, _: Target) -> Result<bool, String> {
            Ok(false)
        }
        fn content_type(&self, _: Target) -> Result<&'static str, String> {
            Err("no such target".to_owned())
        }
        fn secure_focused(&self) -> bool {
            false
        }
        fn href(&self, _: Target) -> String {
            String::new()
        }
        // The range reads answer NOTHING here on purpose: these mocks
        // exist for the parse/flow tests, and a mock that invented a
        // highlight would be a fixture pretending to be a platform.
        fn highlights(&self, _: Target) -> String {
            String::new()
        }
        fn selection(&self, _: Target) -> String {
            String::new()
        }
        fn revealed(&self, _: Target, _: TextRange) -> String {
            "offscreen".to_owned()
        }
        fn compose(&self, _: Target, _: &str) {}
        fn format(&self, _: Target, _: TextRange, _: &str, _: &str, _: bool) {}
        fn rich_runs(&self, _: Target) -> String {
            String::new()
        }
        fn last_edit(&self, _: Target) -> String {
            String::new()
        }
        fn press(&self, _: &str) {}
        fn menu_state(&self, _: &str, _: MenuAspect) -> String {
            String::new()
        }
        fn menu_symbol(&self, _: &str) -> String {
            String::new()
        }
        fn toolbar_chrome(&self) -> String {
            String::new()
        }
        fn toolbar_item(&self, _: &str, _: &str) -> String {
            String::new()
        }
        fn shortcut(&self, _: &str) {}
        fn finish(&self, code: i32, verdict: &str) {
                let _ = self.0.send((code, verdict.to_owned()));
            }
        }
        let (tx, rx) = std::sync::mpsc::channel();
        run(parse("expect_fills row#0").unwrap(), Pooler(tx));
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 1);
        assert!(verdict.contains("row#0 leaves leftover"), "{verdict}");
        assert!(verdict.contains("92pt of 298pt"), "{verdict}");
    }

    /// expect_breadth reads widget_spans_breadth and refuses a
    /// container; index 0 spans, index 1 is short, so all three answers
    /// are walked on one mock.
    #[test]
    fn expect_breadth_reads_a_widget_against_its_container_breadth() {
        let steps = parse("expect_breadth scroll#0").unwrap();
        assert_eq!(
            steps[0],
            Step::ExpectBreadth(Target { kind: TargetKind::Scroll, index: 0, id: None, keys: None })
        );
        let (tx, rx) = std::sync::mpsc::channel();
        run(steps, MockStage { seen: &SEEN, verdict: tx });
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 0, "{verdict}");
        assert_eq!(verdict, "KAYA_SELFTEST: OK (scroll#0 spans its breadth)");
        let steps = parse("expect_breadth scroll#1").unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        run(steps, MockStage { seen: &SEEN, verdict: tx });
        let (code, verdict) = rx.recv().unwrap();
        assert_ne!(code, 0);
        assert!(verdict.contains("short of its breadth (spans 79pt of its parent's 375pt breadth)"), "{verdict}");
        // A nested container is a target too (2026-09-05, docs/tasks-plan.md
        // R7): a hugging list hides behind rows that fill it.
        let steps = parse("expect_breadth column#0").unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        run(steps, MockStage { seen: &SEEN, verdict: tx });
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 0, "{verdict}");
        assert!(verdict.contains("column#0 spans its breadth"), "{verdict}");
    }

    #[test]
    fn a_hover_under_the_floor_reads_faint() {
        let faint = faint_hover([213.0, 215.0, 215.0], [219.0, 221.0, 221.0]).expect("the old mac hover is faint");
        assert!(faint.starts_with("faint "), "{faint}");
        assert!(faint_hover([244.0; 3], [253.0; 3]).is_none(), "WinUI's PointerOver is the visible reference");
        assert!((lightness([255.0; 3]) - 100.0).abs() < 0.01 && lightness([0.0; 3]).abs() < 0.01);
    }

    #[test]
    fn expect_fill_compares_the_nearest_tint_by_name() {
        let steps = parse("expect_fill row#0 accent").unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        run(steps, MockStage { seen: &SEEN, verdict: tx });
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 0, "{verdict}");
        assert_eq!(verdict, "KAYA_SELFTEST: OK (row#0 filled accent)");
        let steps = parse("expect_fill row#1 accent").unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        run(steps, MockStage { seen: &SEEN, verdict: tx });
        let (code, verdict) = rx.recv().unwrap();
        assert_ne!(code, 0);
        assert!(verdict.contains("row#1 reads filled none, wanted accent"), "{verdict}");
        assert!(parse("expect_fill row#0 blue").unwrap_err().contains("got \"blue\""));
    }

    #[test]
    fn expect_height_fits_reads_one_row_against_its_own_content() {
        let steps = parse("expect_height_fits row#0").unwrap();
        assert_eq!(
            steps[0],
            Step::ExpectHeightFits(Target { kind: TargetKind::Row, index: 0, id: None, keys: None })
        );
        let (tx, rx) = std::sync::mpsc::channel();
        run(steps, MockStage { seen: &SEEN, verdict: tx });
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 0, "{verdict}");
        assert_eq!(verdict, "KAYA_SELFTEST: OK (row#0 fits its content)");
        let steps = parse("expect_height_fits row#1").unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        run(steps, MockStage { seen: &SEEN, verdict: tx });
        let (code, verdict) = rx.recv().unwrap();
        assert_ne!(code, 0);
        assert!(
            verdict.contains("row#1 spends height its content did not ask for (62pt around 43pt of content)"),
            "{verdict}"
        );
    }

    #[test]
    fn expect_fills_reads_a_widget_against_its_track() {
        let steps = parse("expect_fills textarea#0").unwrap();
        assert_eq!(
            steps[0],
            Step::ExpectFills(Target { kind: TargetKind::Textarea, index: 0, id: None, keys: None })
        );
        let (tx, rx) = std::sync::mpsc::channel();
        run(steps, MockStage { seen: &SEEN, verdict: tx });
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 0, "{verdict}");
        assert_eq!(verdict, "KAYA_SELFTEST: OK (textarea#0 fills)");
        // A widget short of its track fails loudly, and says so in the
        // widget's own words rather than the container's ("leaves
        // leftover" would name the wrong subject).
        let (tx, rx) = std::sync::mpsc::channel();
        run(
            parse("expect_fills textarea#1").unwrap(),
            MockStage { seen: &SEEN, verdict: tx },
        );
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 1);
        assert!(verdict.contains("textarea#1 is short of its track"), "{verdict}");
        assert!(verdict.contains("96pt of a 126pt track"), "{verdict}");
    }

    /// expect_window compares the first VISIBLE row and the declared
    /// total — the pair a byte-shared scene can freeze (ruled
    /// 2026-08-25; the realized count is a viewport metric).
    #[test]
    fn expect_window_compares_first_visible_and_total() {
        let steps = parse("expect_window column#0 4 12").unwrap();
        assert_eq!(
            steps[0],
            Step::ExpectWindow(
                Target { kind: TargetKind::Column, index: 0, id: None, keys: None },
                4,
                12
            )
        );
        let (tx, rx) = std::sync::mpsc::channel();
        run(steps, MockStage { seen: &SEEN, verdict: tx });
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 0, "{verdict}");
        assert!(verdict.contains("column#0 window 4 12"), "{verdict}");

        let (tx, rx) = std::sync::mpsc::channel();
        run(
            parse("expect_window column#0 0 12").unwrap(),
            MockStage { seen: &SEEN, verdict: tx },
        );
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 1, "{verdict}");
        assert!(verdict.contains("\"4 12\""), "{verdict}");
        assert!(verdict.contains("wanted \"0 12\""), "{verdict}");
    }

    /// Both numbers are required, and nothing else is — a third number
    /// is the realized count this verb deliberately cannot say.
    #[test]
    fn expect_window_wants_exactly_two_numbers() {
        for line in [
            "expect_window column#0",
            "expect_window column#0 4",
            "expect_window column#0 4 3 12",
            "expect_window column#0 4 many",
            "expect_window column#0 -1 12",
        ] {
            assert!(parse(line).is_err(), "accepted {line:?}");
        }
        assert!(parse("expect_window column@ledger[august] 0 15000").is_ok());
    }

    /// scroll_to_row is an ACTION, but a backend that cannot do it
    /// reddens the step with its own sentence rather than passing.
    #[test]
    fn scroll_to_row_drives_the_stage_and_reports_a_refusal() {
        let steps = parse("scroll_to_row column#0 tx-4200").unwrap();
        assert_eq!(
            steps[0],
            Step::ScrollToRow(
                Target { kind: TargetKind::Column, index: 0, id: None, keys: None },
                "tx-4200".to_owned()
            )
        );
        SEEN.lock().unwrap().clear();
        let (tx, rx) = std::sync::mpsc::channel();
        run(
            parse("expect_window column#0 4 12\nscroll_to_row column#0 tx-4200").unwrap(),
            MockStage { seen: &SEEN, verdict: tx },
        );
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 0, "{verdict}");
        assert!(
            SEEN.lock().unwrap().iter().any(|s| s == "scroll_to_row tx-4200"),
            "{:?}",
            SEEN.lock().unwrap()
        );

        let (tx, rx) = std::sync::mpsc::channel();
        run(
            parse("expect_window column#0 4 12\nscroll_to_row column#0 missing").unwrap(),
            MockStage { seen: &SEEN, verdict: tx },
        );
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 1, "{verdict}");
        assert!(verdict.contains("no row carries that key"), "{verdict}");
        assert!(verdict.contains("\"missing\""), "{verdict}");
    }

    /// A key with spaces has to be quoted, and a bare one may not be
    /// two words — refused at parse rather than scrolling nowhere.
    #[test]
    fn scroll_to_row_takes_one_key() {
        assert!(parse("scroll_to_row column#0").is_err());
        assert!(parse("scroll_to_row column#0 a b").is_err());
        assert_eq!(
            parse("scroll_to_row column#0 \"a b\"").unwrap()[0],
            Step::ScrollToRow(
                Target { kind: TargetKind::Column, index: 0, id: None, keys: None },
                "a b".to_owned()
            )
        );
    }

    /// Authored targets preserve their script spelling, and malformed
    /// copy suffixes never degrade into a bare authored id.
    #[test]
    fn authored_key_targets_parse() {
        let bare = parse("expect_columns column@positions \"A|B\"").unwrap();
        let Step::ExpectColumns(bare, _) = &bare[0] else {
            panic!("parsed {:?}", bare[0]);
        };
        assert_eq!(bare.id, Some("positions"));
        assert_eq!(bare.keys, None);
        assert_eq!(target_spec(bare), "column@positions");

        let steps = parse(
            "expect_columns column@positions[brokerage.taxable] \"A|B\"",
        )
        .unwrap();
        match &steps[0] {
            Step::ExpectColumns(t, _) => {
                assert_eq!(t.kind, TargetKind::Column);
                assert_eq!(t.id, Some("positions"));
                assert_eq!(t.keys, Some("brokerage.taxable"));
                assert_eq!(target_spec(t), "column@positions[brokerage.taxable]");
            }
            other => panic!("parsed {other:?}"),
        }
        for target in [
            "column@",
            "column@positions[]",
            "column@positions[.a]",
            "column@positions[a.]",
            "column@positions[a..b]",
            "column@positions[a",
            "column@positions[a]]",
            "column@positions[[a]",
            "column@positions][a]",
            "column@positions[a][b]",
        ] {
            assert!(
                parse(&format!("expect_columns {target} \"A|B\"")).is_err(),
                "accepted {target}"
            );
        }
    }

    /// The core-minted sort tag is decoded without trusting its length;
    /// numeric keys never collide with numeric-looking string keys.
    #[test]
    fn table_tags_match_string_copy_paths() {
        use crate::protocol::Value;

        let exact = crate::wire::click_tag(
            41,
            &[Value::Str("brokerage".into()), Value::Str("taxable".into())],
        );
        assert_eq!(table_tag_node(&exact), Some(41));
        assert!(table_tag_matches_keys(&exact, 41, "brokerage.taxable"));
        assert!(!table_tag_matches_keys(&exact, 42, "brokerage.taxable"));
        assert!(!table_tag_matches_keys(&exact, 41, "brokerage.retirement"));
        assert!(!table_tag_matches_keys(&exact, 41, "brokerage"));

        let numeric = crate::wire::click_tag(41, &[Value::I64(3)]);
        assert_eq!(table_tag_node(&numeric), Some(41));
        assert!(!table_tag_matches_keys(&numeric, 41, "3"));

        let pathless = crate::wire::click_tag(41, &[]);
        assert_eq!(table_tag_node(&pathless), None);
        assert!(!table_tag_matches_keys(&pathless, 41, "brokerage"));

        // The self-matching form reads the node off the tag itself, so two
        // templates' copies each answer under their own node.
        assert!(table_tag_keys_match(&exact, "brokerage.taxable"));
        assert!(!table_tag_keys_match(&exact, "brokerage"));
        assert!(!table_tag_keys_match(&numeric, "3"));
        assert!(!table_tag_keys_match(&pathless, "brokerage"));
        let other = crate::wire::click_tag(
            42,
            &[Value::Str("brokerage".into()), Value::Str("taxable".into())],
        );
        assert!(table_tag_keys_match(&other, "brokerage.taxable"));

        assert_eq!(table_tag_node(&exact[..exact.len() - 1]), None);
        assert!(!table_tag_matches_keys(&exact[..16], 41, "brokerage.taxable"));
    }

    /// Resolution sees the full keyed target; every downstream Stage
    /// method sees only the normalized creation index.
    #[test]
    fn authored_copy_target_resolves_then_normalizes() {
        RESOLVE_SEEN.lock().unwrap().clear();
        NORMALIZED_SEEN.lock().unwrap().clear();
        let (tx, rx) = std::sync::mpsc::channel();
        run(
            parse("expect_columns column@positions[brokerage.taxable] \"\"").unwrap(),
            MockStage { seen: &SEEN, verdict: tx },
        );
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 0, "{verdict}");
        assert_eq!(
            *RESOLVE_SEEN.lock().unwrap(),
            vec!["Column positions brokerage.taxable".to_owned()]
        );
        assert_eq!(
            *NORMALIZED_SEEN.lock().unwrap(),
            vec!["column#7".to_owned()]
        );
        assert_eq!(verdict, "KAYA_SELFTEST: OK ()");
    }

    /// An observation's kind@id target that resolves to a widget the scene
    /// then supersedes is re-resolved while it polls, so the step reads the
    /// live replacement instead of the dead copy until the deadline.
    #[test]
    fn observation_rebinds_a_superseded_id() {
        let (tx, rx) = std::sync::mpsc::channel();
        let began = Instant::now();
        run(
            parse("expect_checked checkbox@superseded on").unwrap(),
            MockStage { seen: &SEEN, verdict: tx },
        );
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 0, "{verdict}");
        assert!(SUPERSEDED_ASKS.load(std::sync::atomic::Ordering::SeqCst) >= 2);
        assert!(
            began.elapsed() < POLL_DEADLINE / 2,
            "the rebind took {:?}, so it did not happen at the slice",
            began.elapsed()
        );
    }

    /// An action waits for a target the app makes after the step is issued
    /// (docs/traps.md, a click on a row the step before it creates).
    #[test]
    fn an_action_waits_for_a_target_the_app_makes_late() {
        let (tx, rx) = std::sync::mpsc::channel();
        run(parse("expect_columns column#0 \"\"\nclick button@late").unwrap(), MockStage { seen: &SEEN, verdict: tx });
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 0, "{verdict}");
        assert!(LATE_ASKS.load(std::sync::atomic::Ordering::SeqCst) >= 4);
        assert!(SEEN.lock().unwrap().iter().any(|s| s == "click button#5"), "{:?}", SEEN.lock().unwrap());
    }

    /// Every branch of the waiting resolver's miss, made to print: the
    /// index past its registry, the id no live widget carries, and the id
    /// a live copy carries under other keys.
    #[test]
    fn an_unresolved_target_names_its_wait_and_the_registry() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let stage = MockStage { seen: &SEEN, verdict: tx };
        let miss = |script: &str| {
            let mut step = parse(script).unwrap().remove(0);
            let said = await_targets(&stage, &mut step, Instant::now()).unwrap_err();
            println!("{said}");
            said
        };
        let said = miss("click button#99");
        assert!(said.starts_with("no such target button#99 after "), "{said}");
        assert!(said.ends_with("ms: the button registry holds 64"), "{said}");
        let said = miss("click column@missing[brokerage.taxable]");
        assert!(said.starts_with("no such target column@missing[brokerage.taxable] after "), "{said}");
        assert!(said.ends_with("the column registry holds 64, no live one carrying a11y_id \"missing\""), "{said}");
        let said = miss("drag label#0 to row@unkeyed[p1]");
        assert!(said.starts_with("no such target row@unkeyed[p1] after "), "{said}");
        assert!(
            said.ends_with("the row registry holds 64, a live one carries a11y_id \"unkeyed\" but none is keyed [p1]"),
            "{said}"
        );
        // An observation's index target stays the backend read's business.
        let mut step = parse("expect label#99 \"x\"").unwrap().remove(0);
        assert_eq!(await_targets(&stage, &mut step, Instant::now()), Ok(()));
    }

    /// expect_aligned emits the byte-identical "column#0 aligns center"
    /// observation on match and fails with the stage's classification,
    /// which comes from geometry — so a backend that ignores the prop
    /// cannot pass by echoing the model.
    #[test]
    fn expect_aligned_is_an_expect() {
        let steps = parse("expect_aligned column#0 \"center\"").unwrap();
        assert_eq!(
            steps[0],
            Step::ExpectAligned(
                Target { kind: TargetKind::Column, index: 0, id: None, keys: None },
                "center".into()
            )
        );
        let (tx, rx) = std::sync::mpsc::channel();
        run(steps, MockStage { seen: &SEEN, verdict: tx });
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 0, "{verdict}");
        assert_eq!(verdict, "KAYA_SELFTEST: OK (column#0 aligns center)");
        let (tx, rx) = std::sync::mpsc::channel();
        run(
            parse("expect_aligned label#0 \"center\"").unwrap(),
            MockStage { seen: &SEEN, verdict: tx },
        );
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 1);
        assert!(verdict.contains("not a container target"), "{verdict}");
        let (tx, rx) = std::sync::mpsc::channel();
        run(
            parse("expect_aligned column#0 \"end\"").unwrap(),
            MockStage { seen: &SEEN, verdict: tx },
        );
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 1);
        assert!(verdict.contains("aligns \"center\", wanted \"end\""), "{verdict}");
    }

    /// The verdict format is load-bearing: the suites grep
    /// "KAYA_SELFTEST: OK" and the parenthesized text is the observed
    /// expects joined with ", ".
    #[test]
    fn verdict_joins_observed_expects() {
        let (tx, rx) = std::sync::mpsc::channel();
        run(
            parse("expect label#0 \"ok-text\";expect label#1 \"ok-text\"").unwrap(),
            MockStage { seen: &SEEN, verdict: tx },
        );
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 0);
        assert_eq!(verdict, "KAYA_SELFTEST: OK (ok-text, ok-text)");
    }

    /// The five menu verbs parse into their Step arms, including a
    /// label with an internal space and each state spelling.
    #[test]
    fn menu_grammar_parses() {
        let steps = parse(
            "menu_activate \"File>Save\"\n\
             context_open label#1\n\
             expect_menu \"File>Save As\" enabled\n\
             expect_menu \"File>Export\" disabled\n\
             expect_menu \"View>Details\" checked\n\
             expect_menu \"View>Details\" unchecked\n\
             expect_menu \"Sort\" value 1\n\
             expect_menus 3\n\
             shortcut \"primary+s\"",
        )
        .unwrap();
        assert_eq!(steps[0], Step::MenuActivate("File>Save".into()));
        assert_eq!(
            steps[1],
            Step::ContextOpen(Target { kind: TargetKind::Label, index: 1, id: None, keys: None })
        );
        assert_eq!(
            steps[2],
            Step::ExpectMenu("File>Save As".into(), MenuState::Enabled)
        );
        assert_eq!(
            steps[3],
            Step::ExpectMenu("File>Export".into(), MenuState::Disabled)
        );
        assert_eq!(
            steps[4],
            Step::ExpectMenu("View>Details".into(), MenuState::Checked)
        );
        assert_eq!(
            steps[5],
            Step::ExpectMenu("View>Details".into(), MenuState::Unchecked)
        );
        assert_eq!(steps[6], Step::ExpectMenu("Sort".into(), MenuState::Value(1)));
        assert_eq!(steps[7], Step::ExpectMenus(3));
        assert_eq!(steps[8], Step::Shortcut("primary+s".into()));
        // The state's axis is derivable from its spelling — what
        // menu_state is asked for — and the spelling round-trips.
        assert_eq!(MenuState::Disabled.aspect(), MenuAspect::Enablement);
        assert_eq!(MenuState::Unchecked.aspect(), MenuAspect::Checkedness);
        assert_eq!(MenuState::Value(0).aspect(), MenuAspect::Value);
        assert_eq!(MenuState::Value(2).spelling(), "value 2");
        assert_eq!(
            parse("expect_menu \"View>Font\" titled").unwrap(),
            vec![Step::ExpectMenu("View>Font".into(), MenuState::Titled)]
        );
        assert_eq!(MenuState::Titled.aspect(), MenuAspect::Title);
        assert!(parse("expect_menu \"View>Font\" titled \"Font\"").is_err());
    }

    /// Malformed paths die at parse, not as a bewildering "no such
    /// item" at runtime.
    #[test]
    fn malformed_menu_paths_rejected() {
        for bad in [
            "menu_activate \"\"",
            "menu_activate \"File>\"",
            "menu_activate \">File\"",
            "menu_activate \"File>>Save\"",
            "menu_activate \"File> Save\"",
            "menu_activate \"File >Save\"",
            "menu_activate File>Save",
            "menu_activate",
            "expect_menu \"\" enabled",
            "expect_menu \"File>\" enabled",
            "expect_menu \"File>Save disabled",
            "menu_open \"Format>\"",
            "menu_open Format",
            "menu_open",
            "expect_caption_menu \"Close\"",
        ] {
            assert!(parse(bad).is_err(), "{bad} should not parse");
        }
        assert_eq!(
            parse("menu_open \"Format>Paragraph Style\"").unwrap(),
            vec![Step::MenuOpen("Format>Paragraph Style".into())]
        );
        assert_eq!(parse("expect_caption_menu").unwrap(), vec![Step::ExpectCaptionMenu]);
    }

    /// Menu-chrome spellings are a closed set on BOTH halves, checked
    /// at parse.
    #[test]
    fn menu_presentation_spellings() {
        for good in [
            "expect_menu_presentation \"regular/bar\"",
            "expect_menu_presentation \"compact/overflow\"",
            "expect_menu_presentation \"regular/none\"",
            // Legal on purpose: a backend that has not observed its
            // window yet must be able to say so rather than guess.
            "expect_menu_presentation \"unknown/none\"",
            // The BARE form: the invariant a shared scene can carry,
            // since the exact literal differs per lane.
            "expect_menu_presentation",
        ] {
            assert!(parse(good).is_ok(), "{good} should parse");
        }
        for bad in [
            // No separator, either half unknown, empty halves, the
            // halves swapped, a third component, and an unquoted arg.
            "expect_menu_presentation \"regular\"",
            "expect_menu_presentation \"regular/overflowed\"",
            "expect_menu_presentation \"wide/bar\"",
            "expect_menu_presentation \"/bar\"",
            "expect_menu_presentation \"regular/\"",
            "expect_menu_presentation \"bar/regular\"",
            "expect_menu_presentation \"regular/bar/extra\"",
            "expect_menu_presentation regular/bar",
        ] {
            assert!(parse(bad).is_err(), "{bad} should not parse");
        }
    }

    /// The bare form's invariant, both directions. The failing case is
    /// the iPadOS 26 defect exactly: a regular window whose catalog sits
    /// behind the compact overflow.
    #[test]
    fn menu_presentation_invariant() {
        assert!(!menu_presentation_fits("regular/overflow"));
        // Every legitimate combination, including the asymmetry: a
        // compact window MAY show a bar (a narrow desktop window does).
        for good in [
            "regular/bar",
            "regular/none",
            "compact/overflow",
            "compact/bar",
            "compact/none",
            "unknown/none",
        ] {
            assert!(menu_presentation_fits(good), "{good} should fit");
        }
    }

    /// The toolbar verbs' grammar. `expect_toolbar` is BARE — a count
    /// there would be a per-lane literal in a byte-frozen scene.
    #[test]
    fn toolbar_spellings() {
        for good in [
            "expect_toolbar",
            "expect_toolbar_item \"Save\" \"done\"",
            "expect_toolbar_item \"Find\" \"search\"",
            "expect_toolbar_item \"Save\" \"enabled\"",
            "expect_toolbar_item \"Save\" \"disabled\"",
        ] {
            assert!(parse(good).is_ok(), "{good} should parse");
        }
        for bad in [
            // A count (the whole reason the verb is bare), an aspect
            // outside the vocabulary, a misspelled symbol, the two
            // arguments unquoted, and each half missing.
            "expect_toolbar 2",
            "expect_toolbar_item \"Save\" \"checked\"",
            "expect_toolbar_item \"Save\" \"serach\"",
            "expect_toolbar_item Save done",
            "expect_toolbar_item \"Save\"",
            "expect_toolbar_item",
        ] {
            assert!(parse(bad).is_err(), "{bad} should not parse");
        }
    }

    /// The bare form's invariant, both directions: a promotion list
    /// that reached no chrome, and a remainder with nowhere to be.
    #[test]
    fn toolbar_chrome_invariant() {
        for good in ["2/2/2/menubar", "2/2/3/more", "3/3/9/overflow", "0/0/0/menubar"] {
            assert!(toolbar_chrome_fits(good).is_ok(), "{good} should fit");
        }
        // THE TWO SENTENCES THE ITEM COUNT BUYS: "no chrome at all" and
        // "a chrome whose items are not these" are different measurements
        // and must read differently. The second was printed as the first
        // by the first cut of this rule, on a real perturbed run.
        let nothing = toolbar_chrome_fits("0/2/0/menubar").unwrap_err();
        assert!(nothing.contains("holds 0 items, and 0 of the 2"), "{nothing}");
        let unlabelled = toolbar_chrome_fits("0/2/2/menubar").unwrap_err();
        assert!(unlabelled.contains("holds 2 items, and 0 of the 2"), "{unlabelled}");
        let homeless = toolbar_chrome_fits("2/2/2/none").unwrap_err();
        assert!(homeless.contains("no home in this window"), "{homeless}");
        // A reading that is not the spelling at all fails NAMING what
        // was read, rather than being coerced into a verdict.
        for bad in ["2/2/menubar", "2/2/2/menubar/extra", "two/2/2/menubar", "2/2/2/sidebar"] {
            let why = toolbar_chrome_fits(bad).unwrap_err();
            assert!(why.contains(bad), "{why} should quote the reading");
        }
    }

    /// The toolbar verbs poll the stage's real-chrome reads and report
    /// a LANE-INDEPENDENT verdict for the bare form.
    #[test]
    fn toolbar_expects_poll_the_real_chrome() {
        static TOOLBAR_SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());
        let steps = parse(
            "expect label#0 \"ok-text\"\n\
             expect_toolbar\n\
             expect_toolbar_item \"Save\" \"done\"\n\
             expect_toolbar_item \"Save\" \"disabled\"",
        )
        .unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        run(steps, MockStage { seen: &TOOLBAR_SEEN, verdict: tx });
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 0, "{verdict}");
        assert_eq!(
            verdict,
            "KAYA_SELFTEST: OK (ok-text, toolbar, toolbar item Save done, \
             toolbar item Save disabled)"
        );
        // The mismatch half: the mock's enablement reads "disabled", so
        // asserting enabled fails with the read.
        let (tx, rx) = std::sync::mpsc::channel();
        run(
            parse("expect label#0 \"ok-text\"\nexpect_toolbar_item \"Save\" \"enabled\"")
                .unwrap(),
            MockStage { seen: &TOOLBAR_SEEN, verdict: tx },
        );
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 1);
        assert!(
            verdict.contains("toolbar item Save reads \"disabled\", wanted \"enabled\""),
            "{verdict}"
        );
    }

    /// The section-symbol verb takes two QUOTED arguments: a title may
    /// carry spaces, and an unquoted tail would silently assert only its
    /// first word.
    #[test]
    fn section_symbol_spellings() {
        for good in [
            "expect_section_symbol \"Feed\" \"home\"",
            "expect_section_symbol \"Archive\" \"star\"",
            // A title with a space, which is the case the quoting is for.
            "expect_section_symbol \"Recently Played\" \"star\"",
        ] {
            assert!(parse(good).is_ok(), "{good} should parse");
        }
        for bad in [
            // Both unquoted, each half missing, and neither present.
            "expect_section_symbol Feed home",
            "expect_section_symbol \"Feed\" home",
            "expect_section_symbol \"Feed\"",
            "expect_section_symbol",
        ] {
            assert!(parse(bad).is_err(), "{bad} should not parse");
        }
    }

    /// The verb polls the stage's REAL-switcher read and fails with the
    /// measured answer — the property the +20/+24 decode needed and
    /// nobody had (see Step::ExpectSectionSymbol).
    #[test]
    fn section_symbol_expects_poll_the_real_switcher() {
        static SECTION_SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());
        let (tx, rx) = std::sync::mpsc::channel();
        run(
            parse("expect_section_symbol \"Feed\" \"home\"").unwrap(),
            MockStage { seen: &SECTION_SEEN, verdict: tx },
        );
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 0, "{verdict}");
        assert_eq!(verdict, "KAYA_SELFTEST: OK (section \"Feed\" symbol \"home\")");
        // The miss carries WHAT WAS MEASURED, which is the whole point:
        // "wrong glyph", "no glyph" and "no such row" have to read
        // differently or the reader chases the wrong thing.
        let (tx, rx) = std::sync::mpsc::channel();
        run(
            parse("expect_section_symbol \"Archive\" \"star\"").unwrap(),
            MockStage { seen: &SECTION_SEEN, verdict: tx },
        );
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 1);
        assert!(
            verdict
                .contains("section \"Archive\" symbol \"no such section row\", wanted \"star\""),
            "{verdict}"
        );
    }

    /// The hint verb is deliberately NOT the `<role>/<label>` shape — a
    /// hint is one free-text phrase.
    #[test]
    fn ax_hint_spellings() {
        for good in [
            "expect_ax_hint button#0 \"save the draft\"",
            "expect_ax_hint checkbox#0 \"show more detail\"",
            // Empty is a real assertion: the platform speaks no hint.
            "expect_ax_hint button#last \"\"",
        ] {
            assert!(parse(good).is_ok(), "{good} should parse");
        }
        for bad in [
            // No hint, no target, and an unquoted phrase (which would
            // otherwise silently assert only its first word).
            "expect_ax_hint button#0",
            "expect_ax_hint \"save the draft\"",
            "expect_ax_hint button#0 save the draft",
            "expect_ax_hint",
        ] {
            assert!(parse(bad).is_err(), "{bad} should not parse");
        }
    }

    /// The ax spelling's closed role set, both directions. An EMPTY
    /// label is a real assertion: the platform speaks nothing here.
    #[test]
    fn ax_spellings() {
        for good in [
            "expect_ax button#0 \"button/Save\"",
            "expect_ax label#0 \"label/Ready\"",
            "expect_ax entry#0 \"field/\"",
            "expect_ax column#0 \"group/Controls\"",
            "expect_ax image#0 \"unknown/\"",
            // A label may itself contain a slash — only the FIRST
            // separator splits, or any spoken name with punctuation
            // would be unassertable.
            "expect_ax label#0 \"label/on/off\"",
        ] {
            assert!(parse(good).is_ok(), "{good} should parse");
        }
        for bad in [
            "expect_ax button#0 \"widget/Save\"",
            "expect_ax button#0 \"Save\"",
            "expect_ax button#0 \"/Save\"",
            "expect_ax button#0 button/Save",
            "expect_ax button#0",
            "expect_ax",
        ] {
            assert!(parse(bad).is_err(), "{bad} should not parse");
        }
    }

    /// Malformed states die at parse too.
    #[test]
    fn malformed_menu_states_rejected() {
        for bad in [
            "expect_menu \"File>Save\" toggled",
            "expect_menu \"File>Save\" value",
            "expect_menu \"File>Save\" value x",
            "expect_menu \"File>Save\" value -1",
            "expect_menu \"File>Save\" value 1 junk",
            "expect_menu \"File>Save\" enabled junk",
            "expect_menu \"File>Save\"",
            "expect_menus",
            "expect_menus x",
        ] {
            assert!(parse(bad).is_err(), "{bad} should not parse");
        }
    }

    /// The shortcut verb's GRAMMAR floor only. The policy floor is the
    /// root's one checker in scene.rs, and a spelling it rejects never
    /// reaches a dispatch table.
    #[test]
    fn shortcut_grammar_rejects_line_noise() {
        assert!(parse("shortcut \"\"").is_err());
        assert!(parse("shortcut \"primary +s\"").is_err());
        assert!(parse("shortcut primary+s").is_err());
        assert!(parse("shortcut").is_err());
    }

    /// expect_menus and expect_menu poll the stage's real-chrome reads
    /// and join the byte-identical pass observations into the verdict.
    #[test]
    fn menu_expects_poll_the_real_chrome() {
        let steps = parse(
            "expect label#0 \"ok-text\"\n\
             expect_menus 3\n\
             expect_menu \"File>Save\" disabled\n\
             expect_menu \"View>Details\" checked\n\
             expect_menu \"Sort\" value 1",
        )
        .unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        run(steps, MockStage { seen: &SEEN, verdict: tx });
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 0, "{verdict}");
        assert_eq!(
            verdict,
            "KAYA_SELFTEST: OK (ok-text, 3 menus, menu \"File>Save\" disabled, \
             menu \"View>Details\" checked, menu \"Sort\" value 1)"
        );
        // The mismatch half: the mock's enablement reads "disabled",
        // so asserting enabled fails with the last read's text.
        let (tx, rx) = std::sync::mpsc::channel();
        run(
            parse("expect label#0 \"ok-text\"\nexpect_menu \"File>Save\" enabled").unwrap(),
            MockStage { seen: &SEEN, verdict: tx },
        );
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 1);
        assert!(
            verdict.contains("menu \"File>Save\" reads \"disabled\", wanted \"enabled\""),
            "{verdict}"
        );
    }

    /// The action verbs drive their Stage methods, in step order, with
    /// the parsed path/target/spelling. A dedicated registry: SEEN is
    /// shared across parallel tests.
    #[test]
    fn menu_actions_drive_the_stage() {
        static MENU_SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());
        let steps = parse(
            "context_open label#1\n\
             menu_activate \"Rename\"\n\
             shortcut \"primary+s\"\n\
             expect label#0 \"ok-text\"",
        )
        .unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        run(steps, MockStage { seen: &MENU_SEEN, verdict: tx });
        let (code, verdict) = rx.recv().unwrap();
        assert_eq!(code, 0, "{verdict}");
        assert_eq!(
            *MENU_SEEN.lock().unwrap(),
            vec![
                "context_open label#1".to_owned(),
                "menu_activate Rename".to_owned(),
                "shortcut primary+s".to_owned(),
            ]
        );
    }

    /// context_open on editable text fails loudly: v1's context menus
    /// there are dress (scene.rs refuses the attach). Parse accepts the
    /// target — the grammar is kind-agnostic — and the run arm holds the
    /// line.
    #[test]
    fn context_spec_spells_separators_and_an_empty_menu() {
        assert_eq!(super::context_spec(&[]), "none");
        assert_eq!(
            super::context_spec(&[Some("Play".to_owned()), None, Some("Go to Artist".to_owned())]),
            "Play|-|Go to Artist"
        );
    }

    /// The spelling all three harnesses share: edges by name, catalog order
    /// kept within one edge, `none` for a row with none.
    #[test]
    fn swipe_spec_orders_by_edge_and_keeps_catalog_order() {
        use crate::wire::{SWIPE_LEADING, SWIPE_LEADING_FULL, SWIPE_TRAILING, SWIPE_TRAILING_FULL};
        let item = |swipe: u32, label: &str| (i64::from(swipe), label.to_owned());
        assert_eq!(super::swipe_spec(Vec::new()), "none");
        assert_eq!(
            super::swipe_spec(vec![
                item(SWIPE_TRAILING_FULL, "Archive"),
                item(SWIPE_TRAILING, "Mute"),
                item(SWIPE_LEADING, "Pin"),
                item(SWIPE_TRAILING, "Flag"),
                item(SWIPE_LEADING_FULL, "Read"),
            ]),
            "leading:Pin/leading_full:Read/trailing:Mute/trailing:Flag/trailing_full:Archive"
        );
    }

    #[test]
    fn context_open_rejects_editable_text() {
        for bad in ["context_open entry#0", "context_open textarea#0"] {
            let script = format!("{bad}\nexpect label#0 \"ok-text\"");
            let (tx, rx) = std::sync::mpsc::channel();
            run(parse(&script).unwrap(), MockStage { seen: &SEEN, verdict: tx });
            let (code, verdict) = rx.recv().unwrap();
            assert_eq!(code, 1, "{verdict}");
            assert!(verdict.contains("not a context_open target"), "{verdict}");
        }
    }

    /// Every shared scene parses in THIS parser: the two interpreters parse
    /// their own copies, so a verb argument this arm refuses (`expect_appearance
    /// "system"`, 2026-09-08) was green on the mac and died on windows at
    /// parse time, a full lane later.
    #[test]
    fn every_scene_parses_here() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/scenes");
        let mut seen = 0;
        let mut bad = Vec::new();
        for entry in std::fs::read_dir(dir).expect("tools/scenes") {
            let path = entry.expect("entry").path();
            if path.extension().and_then(|e| e.to_str()) != Some("steps") {
                continue;
            }
            seen += 1;
            let text = std::fs::read_to_string(&path).expect("read");
            if let Err(e) = parse(&text) {
                bad.push(format!("{}: {e}", path.display()));
            }
        }
        assert!(seen >= 40, "a census that read {seen} scenes agrees with everything");
        assert!(bad.is_empty(), "scenes this parser refuses:\n{}", bad.join("\n"));
    }
}

/// Runs ONLY on the windows guest (tools/deploy-win.py's unit phase); no
/// unix build compiles it. The wedge is teardown that never returns, armed
/// on a hook `ExitProcess` RUNS and `TerminateProcess` skips. NOT atexit:
/// `std::process::exit` on this OS never runs CRT atexit handlers — the
/// first draft wedged atexit and the guest FALSIFIED it (the hostage child
/// exited clean in 4s), which would have made the escapes test vacuous.
#[cfg(all(test, windows))]
mod win_exit_tests {
    use std::time::{Duration, Instant};

    unsafe extern "system" fn wedge(_: *mut core::ffi::c_void) {
        loop {
            std::thread::sleep(Duration::from_secs(3600));
        }
    }

    fn arm_wedge() {
        // Function scope: a module-level extern ships into kaya.h
        // (gates.py's stale-header refusal caught exactly that).
        unsafe extern "system" {
            fn FlsAlloc(
                cb: Option<unsafe extern "system" fn(*mut core::ffi::c_void)>,
            ) -> u32;
            fn FlsSetValue(index: u32, value: *mut core::ffi::c_void) -> i32;
        }
        unsafe {
            let idx = FlsAlloc(Some(wedge));
            assert_ne!(idx, u32::MAX, "FlsAlloc failed");
            // The callback fires at loader shutdown only for a
            // non-null slot value.
            assert_ne!(FlsSetValue(idx, 1 as *mut core::ffi::c_void), 0);
        }
    }

    fn child(mode: &str) -> std::process::Child {
        std::process::Command::new(std::env::current_exe().unwrap())
            .args(["harness::win_exit_tests::child_body", "--exact", "--test-threads=1", "--nocapture"])
            .env("KAYA_TEST_WEDGE", mode)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap()
    }

    #[test]
    fn child_body() {
        let Ok(mode) = std::env::var("KAYA_TEST_WEDGE") else {
            return;
        };
        arm_wedge();
        match mode.as_str() {
            "harness" => super::harness_exit(7),
            "std" => std::process::exit(7),
            other => panic!("unknown wedge mode {other}"),
        }
    }

    #[test]
    fn harness_exit_escapes_wedged_teardown() {
        let t0 = Instant::now();
        let mut c = child("harness");
        let deadline = t0 + Duration::from_secs(10);
        loop {
            if let Some(status) = c.try_wait().unwrap() {
                assert_eq!(status.code(), Some(7), "wrong exit code");
                assert!(t0.elapsed() < Duration::from_secs(5), "took {:?}", t0.elapsed());
                return;
            }
            if Instant::now() > deadline {
                let _ = c.kill();
                panic!("harness_exit did not end the wedged child within 10s");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn std_exit_is_the_hostage() {
        // The negative that keeps harness_exit honest: the primitive it
        // replaced really is held by the same wedge.
        let mut c = child("std");
        std::thread::sleep(Duration::from_secs(4));
        let held = c.try_wait().unwrap().is_none();
        let _ = c.kill();
        let _ = c.wait();
        assert!(held, "std::process::exit escaped the atexit wedge — the platform changed; re-derive harness_exit");
    }
}

#[cfg(test)]
mod cells_even_tests {
    use super::{cells_even, corner_is_capsule, corner_radius_px, parse, Step};

    const EVEN: [(f64, f64, f64, f64); 4] =
        [(0.0, 0.0, 150.0, 80.0), (162.0, 0.0, 150.0, 80.0), (324.0, 0.0, 150.0, 80.0), (0.0, 92.0, 150.0, 60.0)];

    #[test]
    fn an_even_grid_reads_even_and_a_last_short_row_keeps_its_own_height() {
        assert_eq!(cells_even(&EVEN, 2.0), Ok(()));
    }

    #[test]
    fn a_hugging_card_a_centred_card_and_an_odd_gap_each_say_which() {
        let mut narrow = EVEN;
        narrow[1].2 = 120.0;
        assert!(cells_even(&narrow, 2.0).unwrap_err().contains("the widths differ"));
        let mut centred = EVEN;
        centred[2] = (324.0, 10.0, 150.0, 60.0);
        assert!(cells_even(&centred, 2.0).unwrap_err().contains("the tops differ in one row"));
        let mut short = EVEN;
        short[2].3 = 60.0;
        assert!(cells_even(&short, 2.0).unwrap_err().contains("the heights differ in one row"));
        let mut over = EVEN;
        over[1].0 = 100.0;
        over[2].0 = 200.0;
        assert!(cells_even(&over, 2.0).unwrap_err().contains("cell 2 overlaps cell 1 by 50"));
        let mut wide = EVEN;
        wide[2].0 = 340.0;
        assert!(cells_even(&wide, 2.0).unwrap_err().contains("the gap before cell 3"));
        assert!(cells_even(&EVEN[..1], 2.0).unwrap_err().contains("wanted two at least"));
    }

    #[test]
    fn an_overlap_names_both_and_touching_frames_do_not_count() {
        use super::first_overlap;
        let a = ("label 1".to_owned(), 0, (0.0, 0.0, 100.0, 20.0));
        let touching = ("label 2".to_owned(), 0, (0.0, 20.0, 100.0, 20.0));
        let under = ("label 3".to_owned(), 0, (10.0, 10.0, 50.0, 20.0));
        let other_window = ("label 4".to_owned(), 1, (10.0, 10.0, 50.0, 20.0));
        assert_eq!(first_overlap(&[a.clone(), touching.clone(), other_window], 1.0), None);
        let why = first_overlap(&[a, touching, under], 1.0).expect("an overlap");
        assert!(why.contains("label 1") && why.contains("label 3") && why.contains("share 50x10"), "{why}");
    }

    #[test]
    fn the_step_parses_one_grid_target() {
        let steps = parse("expect_cells_even grid@cards").expect("parses");
        assert!(matches!(steps.as_slice(), [Step::ExpectCellsEven(_)]));
        assert!(parse("expect_cells_even").is_err());
        assert!(parse("expect_cells_even grid@a grid@b").is_err());
        let lines = parse("expect_text_lines label@blurb 2 truncated").expect("parses");
        assert!(matches!(lines.as_slice(), [Step::ExpectTextLines(_, 2, true)]));
        assert!(parse("expect_text_lines label@blurb two truncated").is_err());
        assert!(parse("expect_text_lines label@blurb 2 cut").is_err());
        assert!(matches!(parse("expect_width slider@capped 120").expect("parses").as_slice(), [Step::ExpectWidth(_, w)] if *w == 120.0));
        assert!(matches!(parse("expect_gap label@above label@below 8").expect("parses").as_slice(), [Step::ExpectGap(_, _, g)] if *g == 8.0));
        assert!(parse("expect_gap label@above 8").is_err());
        assert!(parse("expect_width slider@capped wide").is_err());
        assert!(matches!(parse("expect_dock_height 64").expect("parses").as_slice(), [Step::ExpectDockHeight(h)] if *h == 64.0));
        assert!(matches!(parse("expect_row_inset row@track[1860160]").expect("parses").as_slice(), [Step::ExpectRowInset(_)]));
        assert!(matches!(parse("expect_row_centered row@track[1860160]").expect("parses").as_slice(), [Step::ExpectRowCentered(_)]));
        assert!(parse("expect_row_inset column@tracks").is_err());
        assert!(parse("expect_row_centered label@x").is_err());
        assert!(matches!(parse("expect_text_aligned button@album_artist label@album_title").expect("parses").as_slice(), [Step::ExpectTextAligned(_, _)]));
        assert!(parse("expect_text_aligned button@album_artist").is_err());
        assert!(parse("expect_text_aligned row@track label@album_title").is_err());
        assert!(matches!(parse("expect_same_width column@found_album[154466] column@found_artist[476280]").expect("parses").as_slice(), [Step::ExpectSameWidth(_, _)]));
        assert!(parse("expect_same_width column@a").is_err());
        assert!(parse("expect_same_width button@a column@b").is_err());
        assert!(matches!(parse("expect_same_height column@found_album[154466] column@found_album[149020]").expect("parses").as_slice(), [Step::ExpectSameHeight(_, _)]));
        assert!(parse("expect_same_height column@a").is_err());
        assert!(parse("expect_same_height button@a column@b").is_err());
        assert!(parse("expect_dock_height tall").is_err());
        assert!(matches!(
            parse("expect_ground_color column@header \"light 673946 dark 3B2128\"").expect("parses").as_slice(),
            [Step::ExpectGroundColor(_, 0x673946, 0x3B2128)]
        ));
        assert!(parse("expect_ground_color column@header \"light 673946\"").is_err());
        assert!(matches!(parse("expect_ground_fade column@header").expect("parses").as_slice(), [Step::ExpectGroundFade(_)]));
        assert!(parse("expect_ground_fade").is_err());
        assert!(matches!(parse("expect_corner column@pill capsule").expect("parses").as_slice(), [Step::ExpectCorner(_, true)]));
        assert!(matches!(parse("expect_corner row@tile card").expect("parses").as_slice(), [Step::ExpectCorner(_, false)]));
        assert!(parse("expect_corner row@tile round").is_err());
        assert!(parse("expect_corner row@tile").is_err());
        assert!(parse("expect_ground_fade column@header column@hero").is_err());
    }

    /// docs/looks-plan.md §6: the diagonal reading recovers a drawn radius, and
    /// the nearer of the two shapes wins.
    #[test]
    fn a_corner_radius_reads_off_its_diagonal() {
        for r in [8.0_f64, 12.0, 18.0, 26.0] {
            let coverage: Vec<f64> = (0..40)
                .map(|k| {
                    let c = k as f64 + 0.5;
                    let dist = ((c - r).powi(2) * 2.0).sqrt();
                    let inside = if c >= r { 1.0 } else { (0.5 + (r - dist)).clamp(0.0, 1.0) };
                    inside
                })
                .collect();
            let got = corner_radius_px(&coverage).expect("crosses");
            assert!((got - r).abs() < 1.0, "radius {r} read as {got}");
        }
        assert!(corner_radius_px(&[0.0, 0.1, 0.2]).is_none());
        assert!(corner_is_capsule(17.0, 36.0, 12.0));
        assert!(!corner_is_capsule(12.5, 36.0, 12.0));
        assert!(!corner_is_capsule(13.0, 60.0, 12.0));
        assert!(corner_is_capsule(12.0, 24.0, 12.0), "half the height is the card radius: both");
    }
}
