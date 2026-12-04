//! The protocol, as data: the root document the binding generator walks
//! (invariant 7); wire.rs is the hand-written implementation and the
//! tests at the bottom hold the two together. New vocabulary is new
//! RECORDS over the existing field types, never new types.

/// THE SAFE-INTEGER CONTRACT (ruled 2026-08-31): a kaya integer is a
/// COUNT or a QUANTITY, exact to ±(2^53 − 1) in every binding, and the
/// wire refuses one beyond that at the value-decode chokepoint
/// (wire.rs). Identity rides as a string or an opaque tag instead.
/// pub(crate): a bare `pub` exports it into kaya.h, where cbindgen's
/// transliteration `((1 << 53) - 1)` shifts a 32-bit int — UB — and the
/// unprefixed name lands in every C guest.
pub(crate) const MAX_SAFE_INTEGER: i64 = (1 << 53) - 1;

/// A record field: its name (for generated helper signatures and docs)
/// and its wire type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Field {
    pub name: &'static str,
    pub ty: FieldTy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldTy {
    /// Little-endian u32.
    U32,
    /// Little-endian u64 (ids of every space).
    U64,
    /// { u32 type; u32 len; payload padded to 8 }.
    Value,
    /// { u32 count; u32 reserved; count values }: a key path or an
    /// entry's record — one encoding, named by the field.
    Values,
    /// { u32 variant_count; u32 reserved; per variant: u32 field_count,
    /// field_count u32 value-type tags; padded to 8 }: one schema per
    /// variant of a collection's element sum. A record collection is
    /// the one-variant case.
    VariantSchemas,
}

/// One record kind of a channel. `payload` is the type of the one
/// trailing value an occurrence carries after its key path (None for
/// clicks and every non-occurrence record).
#[derive(Debug, Clone, Copy)]
pub struct Record {
    pub kind: u16,
    pub name: &'static str,
    pub fields: &'static [Field],
    pub payload: Option<PropKind>,
    pub doc: &'static str,
}

/// A named constant group (widget kinds, value types, ...).
#[derive(Debug, Clone, Copy)]
pub struct EnumSpec {
    pub name: &'static str,
    pub variants: &'static [(&'static str, u32)],
}

/// The whole vocabulary. One value, walked by the generator.
#[derive(Debug, Clone, Copy)]
pub struct ProtocolSpec {
    /// Transaction records (guest -> core, via kaya_submit).
    pub tx: &'static [Record],
    /// Apply records (core -> presentation pump, via kaya_next_commands).
    pub apply: &'static [Record],
    /// Occurrence records (core -> guest, via the ring or
    /// kaya_next_occurrence). The record header is shared by all
    /// channels: { u32 size; u16 kind; u16 flags }, 8-aligned.
    pub occurrence: &'static [Record],
    pub enums: &'static [EnumSpec],
}

const fn f(name: &'static str, ty: FieldTy) -> Field {
    Field { name, ty }
}

/// A typed wire slot's value type: drives the generated typed setters
/// and names occurrence payload types (Record::payload).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PropKind {
    Str,
    Bool,
    F64,
    /// Bulk payload bytes BY HANDLE: the typed setter takes the
    /// language's bytes form, the wire carries the registration handle.
    Blob,
    /// One of the spec's enums, named here. Rides the wire as I64.
    Enum(&'static str),
    /// A civil calendar date — proleptic Gregorian year, month 1–12,
    /// day 1–31 — riding the wire as ONE I64 packed decimal
    /// (`year * 10000 + month * 100 + day`, so 2026-09-04 is 20260904):
    /// the enum precedent, a label the generators turn into
    /// component-taking setters and decoders in every binding, while the
    /// integer is a correct sort and row key for free
    /// (docs/datetime-plan.md D2). No zone, no instant, by design.
    Date,
    /// A civil time of day — hour 0–23, minute 0–59 — packed
    /// `hour * 100 + minute` (14:30 is 1430). Minutes are the unit; no
    /// slot for seconds (docs/datetime-plan.md D3).
    Time,
    /// An sRGB colour, 8 bits a channel with straight alpha, packed
    /// `0xRRGGBBAA` into the I64 (docs/color-picker-plan.md §2): the Date
    /// precedent, a label the generators turn into a component-taking
    /// setter and decoder in every binding.
    Color,
    /// A media player's id (docs/media-plan.md §7b), riding the wire as
    /// an I64, 0 for none: the Date precedent, the label a generator turns
    /// into a setter taking the binding's player handle, and the type a
    /// collection row's player field has.
    Player,
    /// A capture's id (docs/capture-plan.md §3), riding the wire as an I64,
    /// 0 for none: the player's label one source over, the setter a
    /// generator turns into one taking the binding's capture handle. Live
    /// zone only: no row field holds one.
    Capture,
    /// A width:height ratio (docs/media-plan.md §3, RULED 2026-10-03), one
    /// I64: the width in the high 32 bits and the height in the low 32, each
    /// a SIGNED 32-bit integer, so a zero or negative part reaches the root
    /// intact and is refused there by name. No value means "unset": 0 is the
    /// pair 0:0 and is refused, the max_width precedent.
    Aspect,
}

/// Properties with their wire ids and value kinds; kept in lockstep
/// with the "prop" enum (pinned by test).
pub const PROPS: &[(&'static str, u32, PropKind)] = &[
    ("text", 1, PropKind::Str),
    ("checked", 2, PropKind::Bool),
    ("value", 3, PropKind::F64),
    ("min", 4, PropKind::F64),
    ("max", 5, PropKind::F64),
    ("source", 6, PropKind::Blob),
    ("grow", 7, PropKind::F64),
    ("spacing", 8, PropKind::F64),
    ("align", 9, PropKind::Enum("align")),
    // Progress-only: activity without a fraction. Value carries the
    // determinate fraction (0..=1, domain-checked at the root).
    ("indeterminate", 10, PropKind::Bool),
    // Grid-only: how many columns children fill row-major (integral
    // >= 1, domain-checked at the root).
    ("columns", 11, PropKind::F64),
    // The accessibility IDENTIFIER: a stable authored key, NEVER
    // spoken. Maps to accessibilityIdentifier, testTag,
    // AutomationProperties.AutomationId.
    ("a11y_id", 12, PropKind::Str),
    // The accessibility LABEL: what an assistive client SPEAKS. Kept
    // separate from a11y_id, which would otherwise be read aloud.
    ("a11y_label", 13, PropKind::Str),
    // The accessibility HINT: what happens when the user ACTIVATES this
    // control. ACTIVATION KINDS ONLY (button, checkbox, select, radio;
    // the root rejects it elsewhere) — on Android it rides an ACTION and
    // has no target without one. Authored text should be a VERB PHRASE
    // ("save the draft"): Apple speaks it as written, TalkBack prefixes
    // "double tap to", and only a verb phrase reads on both.
    ("a11y_hint", 14, PropKind::Str),
    // WHICH CLIP REPRESENTATIONS THIS WIDGET ACCEPTS: a space-separated
    // accept list, closed kinds plus open custom ids, so it cannot be a
    // mask. The id's grammar is MIME-SHAPED, validated at apply
    // (docs/clipboard-plan.md §5b finding 4).
        ("accepts", 15, PropKind::Str),
    // SEMANTIC EMPHASIS (docs/styling-plan.md D4): what this widget
    // MEANS, never how it looks. Which VARIANT fits which kind is the
    // root's check, not a type — the prop is one wire slot.
    ("role", 16, PropKind::Enum("role")),
    // A CONTAINER'S OWN PADDING, the window inset one level down
    // (docs/styling-plan.md D3): space between a container's bounds and
    // its children, in DIP, uniform on all four sides. LAYOUT, not
    // appearance — carried by the same kinds spacing is.
    ("inset", 17, PropKind::F64),
    // A CONTAINER'S ARRANGEMENT AXIS (docs/adaptive-layout-plan.md D1/D2):
    // row and column stay the wire's two constructor spellings — each
    // names the INITIAL axis, and the harness addresses by creation
    // kind — while every backend implements ONE node this prop
    // parameterizes. Mutable like any prop, which is what makes both
    // the breakpoint diff and the user-driven orientation toggle
    // ordinary property writes.
    ("axis", 18, PropKind::Enum("axis")),
    // The pickers (docs/datetime-plan.md §3): a date picker's value and
    // inclusive range, a time picker's value and its minute step.
    ("date", 19, PropKind::Date),
    ("time", 20, PropKind::Time),
    ("min_date", 21, PropKind::Date),
    ("max_date", 22, PropKind::Date),
    ("minute_step", 23, PropKind::F64),
    // The slider's contract (docs/slider-plan.md S1, S5): `step` is the
    // granularity the thumb rests on (0 = continuous) and `tick_spacing`
    // the distance between drawn ticks in value units (0 = none); each
    // divides the range evenly and the spacing is a multiple of the step,
    // all domain-checked at the root.
    ("step", 24, PropKind::F64),
    ("tick_spacing", 25, PropKind::F64),
    // HELP TEXT (docs/tooltip-plan.md T1): one short sentence saying what
    // the control is or does, UNIVERSAL like the a11y props. Each platform
    // offers it in its own way — a tooltip on hover and keyboard focus on
    // the desktops, on long press where the toolkit does that (Android,
    // Windows), nothing visible on the phones or the iPad (iPadOS draws no
    // tooltip at all — Apple's documentation, measured to match 2026-09-05)
    // — and hands it to its assistive reader itself (T2, T3). kaya draws none.
    // A desktop's button-like control defaults to its name; an empty help
    // hides that (T6).
    ("help", 26, PropKind::Str),
    // ONE CHILD'S CROSS-AXIS STRETCH (docs/layout-knobs-plan.md §1): true
    // spans the container's cross axis (a column's width, a row's height)
    // whatever the container's `align`; false hugs. Never set, the kind's
    // own default holds — a scroll, a text field in a column, a crossing
    // container and a derived form span, everything else hugs — and those
    // defaults are what `fill = false` exists to opt out of.
    ("fill", 27, PropKind::Bool),
    // THE GRID THAT FITS (docs/layout-knobs-plan.md §3): with `columns` at
    // 0 the grid takes as many columns as fit its width at this minimum
    // (DIP, finite, > 0), each sharing the extra; an explicit count or a
    // `columns_when` still wins. Grid-only, and a grid at 0 without it
    // dies at the end of the transaction.
    ("min_column_width", 28, PropKind::F64),
    // A ROW THAT FLOWS (docs/layout-knobs-plan.md §2): children keep their
    // natural size and move onto the next line when the row runs out of
    // width, leading-aligned, the row's spacing on both axes. Row-only;
    // a weight inside one has no track to take, so grow is refused at the
    // end of the transaction.
    ("wrap", 29, PropKind::Bool),
    // THE PROMPT AN EMPTY TEXT FIELD SHOWS (docs/search-plan.md S3): the
    // platform's own placeholder, never part of the text and never
    // emitted. Legal on the text kinds; the root refuses an empty one.
    ("placeholder", 30, PropKind::Str),
    // docs/tasks-s2-plan.md T3.
    ("href", 31, PropKind::Str),
    // docs/rich-text-plan.md R1.
    ("rich", 32, PropKind::Bool),
    // docs/rich-text-plan.md R6, §14: the app owns this rich textarea's
    // undo — the native stack is off, the core's ledger never banks it, and
    // Edit>Undo/Redo reach the app through the role item's own activation
    // while `can_undo`/`can_redo` say whether they are enabled.
    ("own_undo", 33, PropKind::Bool),
    ("can_undo", 34, PropKind::Bool),
    ("can_redo", 35, PropKind::Bool),
    // docs/rich-text-plan.md §19: a stamped copy's document, bound to a
    // Blob field of its row, laid out as DOCUMENT_FIELD. Template zone only;
    // the live zone's document is set_rich_text.
    ("document", 36, PropKind::Blob),
    // docs/submit-plan.md S2: a textarea whose Return SUBMITS (Shift+Return
    // inserts the newline; the phone keyboard's key says Send). Off, Return
    // is the newline it always was. Legal on the textarea alone.
    ("submits", 37, PropKind::Bool),
    // docs/tints-plan.md T1/T2: a row or column FILLED with a platform
    // tint, kaya choosing the fill, radius, inset and foreground from the
    // platform's own pair. One prop so a tint cannot exist unfilled.
    ("filled", 38, PropKind::Enum("tint")),
    // docs/follow-end-plan.md: a scroll that keeps its end in view while
    // its content grows, until the user scrolls away from the end.
    ("follows_end", 39, PropKind::Bool),
    // docs/grow-lines-plan.md: a textarea one line tall at rest that grows
    // with its text to this many lines, then scrolls; a label drawn in at
    // most this many lines, the rest truncated with the platform's ellipsis
    // (docs/media-player-plan.md M16 (2)). Whole, at least 1.
    ("max_lines", 40, PropKind::F64),
    // An icon-only button (docs/composer-plan.md §2): the closed symbol
    // vocabulary each backend draws in its own glyphs; the title stays the
    // accessible name.
    ("symbol", 41, PropKind::Enum("symbol")),
    // docs/photo-attach-plan.md §2, §5: an image's bound in points. The
    // picture scales down to fit inside both with its shape kept and never
    // scales up. Positive. max_width also caps a slider's width
    // (docs/media-player-plan.md M16 (17)). On a textarea it is the reading
    // measure, the text column at most this wide and centred, 0 lifting it
    // (docs/looks-plan.md §3.8).
    ("max_width", 42, PropKind::F64),
    ("max_height", 43, PropKind::F64),
    // docs/color-picker-plan.md §2: a colour picker's committed value, and
    // whether its user may choose translucency (off: the alpha is FF).
    ("color", 44, PropKind::Color),
    ("alpha", 45, PropKind::Bool),
    // docs/range-plan.md §2: a range's two thumbs, the least distance
    // between them, and what each thumb speaks.
    ("low", 46, PropKind::F64),
    ("high", 47, PropKind::F64),
    ("min_gap", 48, PropKind::F64),
    ("low_label", 49, PropKind::Str),
    ("high_label", 50, PropKind::Str),
    // docs/media-plan.md §3: how a video view fits its picture.
    ("fit", 51, PropKind::Enum("fit")),
    // docs/media-plan.md §7b: the player a video view shows, a constant or
    // a row's player field; a player is shown by one view at a time.
    ("player", 52, PropKind::Player),
    // docs/capture-plan.md §3: the capture a video view previews, the
    // player's prop one source over (§9 ruling 1); a view shows a player or
    // a capture, and a capture is shown by one view at a time.
    ("capture", 53, PropKind::Capture),
    // docs/media-plan.md §3 (RULED 2026-10-03): the ratio a video view's box
    // takes, whatever its picture's own shape; `fit` places the picture in it.
    ("aspect", 54, PropKind::Aspect),
    // docs/number-field-plan.md §10.
    ("format", 55, PropKind::Str),
    // docs/autofill-plan.md A1-A3: what a credential field holds, so the
    // platform's password manager, code autofill and keyboard can act on it.
    ("content_type", 56, PropKind::Enum("content_type")),
    // docs/reveal-plan.md V1: a secure field shows its text, and carries
    // the platform's own show/hide toggle.
    ("revealed", 57, PropKind::Bool),
    ("revealable", 58, PropKind::Bool),
    // docs/expander-plan.md K3, K4: an expander's second header line, and
    // whether its body shows.
    ("summary", 59, PropKind::Str),
    ("expanded", 60, PropKind::Bool),
    // docs/safe-area-plan.md A3: an image, video view or canvas extends past
    // kaya\'s inset and the safe area to the window\'s edge where it touches.
    ("bleed", 61, PropKind::Bool),
    // docs/network-images-plan.md N2: what an image is waiting for, the app's
    // own knowledge of its fetch; a busy phase needs a declared box (N3).
    ("phase", 62, PropKind::Enum("image_phase")),
    // docs/styling-pass-plan.md Y2, Y3: what a row or column paints behind
    // its children. A gradient takes `color`, an image `source`. On a row or
    // column the core sends `color` on as the two clamped top stops, the
    // light one in bits 24-47 and the dark one in bits 0-23 (Y2's clamp).
    ("ground", 63, PropKind::Enum("ground")),
    // docs/styling-pass-plan.md Y6: an image's clip, the platform's corner.
    ("shape", 64, PropKind::Enum("shape")),
    // docs/styling-pass-plan.md Y4: an activatable container wears the
    // platform's selected surface; the app's state, never kaya's.
    ("selected", 65, PropKind::Bool),
    // docs/styling-pass-plan.md Y7: a label in the tint's standalone colour.
    ("tint", 66, PropKind::Enum("tint")),
    // docs/styling-pass-plan.md Y4: a row or column takes a click as a whole
    // and emits `activated`. The binding lowers `on_activate` to it; the
    // guest never spells it, the canvas size policy's precedent.
    ("activatable", 67, PropKind::Bool),
    // DESIGN.md, Structural operators: `When` controls existence, `hidden`
    // controls space. A hidden widget of any kind is not drawn and takes no
    // extent and no gap (docs/media-player-plan.md M16 (3)); its state stays.
    ("hidden", 68, PropKind::Bool),
    // docs/code-surface-plan.md G1: a textarea numbers its logical lines in
    // a gutter beside the text, a wrapped line's continuation unnumbered.
    ("line_numbers", 69, PropKind::Bool),
    // docs/code-surface-plan.md M1: a text kind draws in the platform's own
    // monospaced face, the family and never the size; it wins over the brand
    // typeface on that widget.
    ("monospaced", 70, PropKind::Bool),
    // docs/code-surface-plan.md M2: a text kind draws in this installed
    // family, the user's pick; a family the platform lacks falls back to
    // the role (`monospaced`, else the platform's face). Empty is unset.
    ("family", 71, PropKind::Str),
    // docs/code-surface-plan.md S1 (RULED 2026-10-27, option b): a text
    // kind's size as a multiple of the size the platform gives it, so it
    // composes with the user's text-size setting. 0.5 to 3; 1 is unset.
    ("text_scale", 72, PropKind::F64),
    // docs/font-picker-plan.md §2.3: a text kind's face on the family it
    // resolves to, matched by §2.4 and synthesized where the family lacks it.
    // Weight is an integral 1 to 1000 (the role's own when unset), width an
    // integral 1 to 9 (5 when unset).
    ("font_weight", 73, PropKind::F64),
    ("font_italic", 74, PropKind::Bool),
    ("font_width", 75, PropKind::F64),
    // THE INSET PAIR (docs/styling-plan.md D3, ruled 2026-10-30): a
    // container's leading and trailing padding apart from `inset`'s top and
    // bottom, in DIP; unset, the sides take `inset`. The bindings spell the
    // two as one inset with a vertical and a horizontal value.
    ("inset_x", 76, PropKind::F64),
    // A symbol button that draws its title beside the glyph rather than in
    // place of it (docs/composer-plan.md §2, the maintainer 2026-11-01).
    ("titled", 77, PropKind::Bool),
    // docs/layering-plan.md LY3: where an overlay of a layers container sits
    // in its base's box; the core emits `center` when an overlay joins.
    ("place", 78, PropKind::Enum("place")),
];

/// Window properties: the presentation-context twin of PROPS, in its
/// own table because windows are not widgets (DESIGN.md, Presentation
/// contexts). `width`/`height` are ADVISORY initial content size in DIP.
/// Window 0 is the primary surface and always exists.
pub const WINDOW_PROPS: &[(&'static str, u32, PropKind)] = &[
    ("title", 1, PropKind::Str),
    ("width", 2, PropKind::F64),
    ("height", 3, PropKind::F64),
    // Who owns the chrome close. False (the default): native — an aux
    // window just closes (window_closed reports it), and closing the
    // primary exits the app. True: the close button EMITS
    // close_requested and nothing closes until the app answers with
    // destroy_window. Inert on mobile: no chrome close, and back is not
    // close (DESIGN.md, Presentation contexts).
    ("veto_close", 4, PropKind::Bool),
    // How this window presents its sections (DESIGN.md, Sections).
    // ADVISORY, the width/height precedent. Scoped to the window
    // because the GROUP is the unit — no platform mixes per-section
    // presentations. `auto` (the default) resolves to each platform's
    // dominant idiom.
    ("sections_presentation", 5, PropKind::Enum("sections_presentation")),
    // How this window presents its ENTRY STACK (DESIGN.md; the ruling,
    // the mechanics and their measurements are docs/multicolumn-plan.md's
    // Status block). The DECLARED CEILING on how many stack entries
    // present side by side: 1 (the default) is the serial stack, and the
    // shallowest column sheds first as the window narrows. The root wall
    // refuses 0 and anything above 3.
    ("panes", 6, PropKind::Enum("panes")),
    // WHETHER THIS SURFACE HOLDS UNSAVED WORK (docs/dirty-plan.md
    // D1-D4, which carries the per-backend chrome, the Qt `[*]`
    // rejection and the mobile carve-out). The app declares STATE and
    // never spells chrome; it arms nothing.
    ("dirty", 7, PropKind::Bool),
    // THE WINDOW CONTENT INSET, in layout units — LAYOUT, not
    // appearance (docs/styling-plan.md D3). Defaults to 16. KAYA'S OWN
    // padding inside the root, so 0 is honored unconditionally; it does
    // NOT remove a platform's safe area.
    ("inset", 8, PropKind::F64),
    // THE APP'S OWN APPEARANCE, applied process-wide from the default
    // window (docs/tasks-s2b-plan.md R1-R3): system (the default) defers
    // to KAYA_APPEARANCE and then the OS; light and dark win over both.
    ("appearance", 9, PropKind::Enum("appearance")),
    // WHETHER THE DESKTOPS REMEMBER THIS WINDOW'S FRAME across launches
    // (docs/tasks-s4-plan.md P4). Defaults to true; inert on the phones.
    ("remember_frame", 10, PropKind::Bool),
    // docs/fullscreen-plan.md §1.
    ("fullscreen", 11, PropKind::Bool),
    // docs/doctabs-plan.md §2.1: draws the platform's "+" for a window with
    // documents; pressing it emits new_document_requested.
    ("new_document", 12, PropKind::Bool),
];

/// Navigation-entry properties: their own typed table, deliberately
/// not WINDOW_PROPS with applicability checks, so a wrong-surface prop
/// dies at compile time in every binding rather than at the scene.
/// `intercept_back` is the close-veto class transplanted to POP: true
/// means the back affordance emits back_requested and nothing pops
/// until the app answers with pop_entry (DESIGN.md, Navigation).
pub const ENTRY_PROPS: &[(&'static str, u32, PropKind)] = &[
    ("title", 1, PropKind::Str),
    ("intercept_back", 2, PropKind::Bool),
];

/// Sheet properties (docs/sheet-plan.md §3): the ENTRY_PROPS stance one
/// context over. `intercept_dismiss` is the dismiss-veto class;
/// `detent` is the height the phones honor and the desktops state
/// nothing about.
pub const SHEET_PROPS: &[(&'static str, u32, PropKind)] = &[
    ("title", 1, PropKind::Str),
    ("intercept_dismiss", 2, PropKind::Bool),
    ("detent", 3, PropKind::Enum("detent")),
];

/// Section properties: the third typed surface table (the ENTRY_PROPS
/// stance — spec facts with typed setters, never applicability checks).
pub const SECTION_PROPS: &[(&'static str, u32, PropKind)] = &[
    ("title", 1, PropKind::Str),
    ("icon", 2, PropKind::Blob),
    // THE SEMANTIC ICON NAME (docs/styling-plan.md D6): a closed
    // vocabulary each backend maps to its own symbol set, BESIDE the
    // Blob above, which stays for app-specific art.
    ("symbol", 3, PropKind::Enum("symbol")),
    // docs/tasks-s2-plan.md T2; the prop kinds have no integer.
    ("badge", 4, PropKind::F64),
];

/// Document properties (docs/doctabs-plan.md §2.1): the fourth typed
/// surface table. `intercept_close` is the close-veto class.
pub const DOCUMENT_PROPS: &[(&'static str, u32, PropKind)] = &[
    ("title", 1, PropKind::Str),
    ("tooltip", 2, PropKind::Str),
    ("dirty", 3, PropKind::Bool),
    ("intercept_close", 4, PropKind::Bool),
];

/// Menu-item properties (DESIGN.md, Menus), a flat spec fact: the scene
/// core enforces the per-kind scoping. `label`/`enabled`/`checked`/`value`
/// are signal-bindable, `icon`/`primary`/`shortcut` const-only.
pub const MENU_PROPS: &[(&'static str, u32, PropKind)] = &[
    ("label", 1, PropKind::Str),
    ("enabled", 2, PropKind::Bool),
    ("checked", 3, PropKind::Bool),
    ("value", 4, PropKind::F64),
    ("icon", 5, PropKind::Blob),
    ("primary", 6, PropKind::Bool),
    ("shortcut", 7, PropKind::Str),
    ("role", 8, PropKind::Str),
    // The semantic icon name (docs/styling-plan.md D6) — const-only.
    // NOT id 6: these ids are wire facts and APPEND-ONLY.
    ("symbol", 9, PropKind::Enum("symbol")),
    // A context item a row's swipe runs (docs/swipe-actions-plan.md §1):
    // the edge, and whether a full swipe runs it. Const-only; actions in a
    // context catalog only.
    ("swipe", 10, PropKind::Enum("swipe")),
    // docs/phone-format-plan.md §2: a top-level window menu whose items the
    // bar above a software keyboard carries while a textarea is edited;
    // inert where there is no software keyboard. Const-only.
    ("keyboard_bar", 11, PropKind::Bool),
];

/// Player properties (docs/media-plan.md §2): the fourth typed surface
/// table. `volume` is 0..1 relative to the system volume everywhere.
pub const PLAYER_PROPS: &[(&'static str, u32, PropKind)] = &[
    ("source", 1, PropKind::Str),
    ("speed", 2, PropKind::F64),
    ("volume", 3, PropKind::F64),
    ("muted", 4, PropKind::Bool),
    ("loop", 5, PropKind::Bool),
    // docs/media-plan.md §3: a sidecar WebVTT file (an asset name, an
    // http(s) URL or a picked file's I64 handle, "" for none) and its BCP 47
    // language.
    // kaya parses it and draws its cues on every platform.
    ("captions", 6, PropKind::Str),
    ("captions_language", 7, PropKind::Str),
];

/// Capture properties (docs/capture-plan.md §2): what a capture opens and
/// the format it wishes for. `camera` and `microphone` are a device's id
/// from capture_devices, "" for none; `width`, `height` and `frame_rate`
/// are wishes the platform meets with its nearest format (0: the
/// platform's own choice), the chosen one read back in capture_changed;
/// `muted` keeps the microphone open and delivers silence.
pub const CAPTURE_PROPS: &[(&'static str, u32, PropKind)] = &[
    ("camera", 1, PropKind::Str),
    ("microphone", 2, PropKind::Str),
    ("width", 3, PropKind::F64),
    ("height", 4, PropKind::F64),
    ("frame_rate", 5, PropKind::F64),
    ("muted", 6, PropKind::Bool),
];

/// The variable tail of SET_PROPERTY, after `source`. The one record
/// whose layout depends on a discriminant; generators emit one helper
/// per source rather than a union type.
pub const SET_PROPERTY_NOTE: &str =
    "tail after `source`: value (SOURCE_CONST) | u64 signal_id (SOURCE_SIGNAL) \
     | u32 level, u32 field (SOURCE_ELEMENT — which field of the element's \
     record; 0 for a scalar collection)";

/// The layout of `undone`/`redone`'s one flat `delta` list, read as four
/// runs in this order. A FINGERPRINTED STRING because a reader with the
/// wrong shape decodes garbage silently — the counts still parse and only
/// the meanings slide — so a layout described in a doc comment alone
/// could change under a binding without the spec hash moving. Keep it in
/// step with the `undone` record's doc (docs/undo-plan.md).
pub const UNDO_DELTA_RUNS: &str = "\
    signals: pairs(i64 signal_id, value); \
    texts: groups(i64 size, i64 id, i64 path_len, path_len key values, str text); \
    entries: groups(i64 size, i64 collection, i64 flags, i64 variant, \
    i64 path_len, path_len key values, key, record fields); \
    orders: groups(i64 size, i64 collection, i64 path_len, path_len key values, keys)";

/// The bytes a Document field holds (the `document` prop's Blob, and the
/// `.kdoc` pair's document): one flat value list in this order, fingerprinted
/// for UNDO_DELTA_RUNS' reason (docs/rich-document-plan.md RD20).
pub const DOCUMENT_FIELD: &str = "\
    str extra (one JSON object's text, compact with sorted keys, \"\" for none); \
    str text; \
    runs: fours(i64 start, i64 end, str name, str value)";

/// A deterministic fingerprint of the whole vocabulary: every record
/// kind, field name and type, enum variant, and prop. The core exports
/// it (capi::kaya_spec_hash), the generator bakes it into every wire
/// file, and every runtime asserts the two agree at load.
pub fn hash() -> u64 {
    // FNV-1a over a canonical walk: stable across platforms and builds
    // by construction.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |bytes: &[u8]| {
        for b in bytes {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        h ^= 0xff; // separator
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    };
    for (channel, records) in [("tx", SPEC.tx), ("apply", SPEC.apply), ("occ", SPEC.occurrence)] {
        eat(channel.as_bytes());
        for r in records {
            eat(&r.kind.to_le_bytes());
            eat(r.name.as_bytes());
            for f in r.fields {
                eat(f.name.as_bytes());
                eat(format!("{:?}", f.ty).as_bytes());
            }
            eat(format!("{:?}", r.payload).as_bytes());
        }
    }
    for e in SPEC.enums {
        eat(e.name.as_bytes());
        for (name, value) in e.variants {
            eat(name.as_bytes());
            eat(&value.to_le_bytes());
        }
    }
    for (name, id, kind) in PROPS {
        eat(name.as_bytes());
        eat(&id.to_le_bytes());
        eat(format!("{kind:?}").as_bytes());
    }
    eat(b"window_props");
    for (name, id, kind) in WINDOW_PROPS {
        eat(name.as_bytes());
        eat(&id.to_le_bytes());
        eat(format!("{kind:?}").as_bytes());
    }
    eat(b"document_props");
    for (name, id, kind) in DOCUMENT_PROPS {
        eat(name.as_bytes());
        eat(&id.to_le_bytes());
        eat(format!("{kind:?}").as_bytes());
    }
    eat(b"sheet_props");
    for (name, id, kind) in SHEET_PROPS {
        eat(name.as_bytes());
        eat(&id.to_le_bytes());
        eat(format!("{kind:?}").as_bytes());
    }
    eat(b"entry_props");
    for (name, id, kind) in ENTRY_PROPS {
        eat(name.as_bytes());
        eat(&id.to_le_bytes());
        eat(format!("{kind:?}").as_bytes());
    }
    eat(b"menu_props");
    for (name, id, kind) in MENU_PROPS {
        eat(name.as_bytes());
        eat(&id.to_le_bytes());
        eat(format!("{kind:?}").as_bytes());
    }
    eat(b"player_props");
    for (name, id, kind) in PLAYER_PROPS {
        eat(name.as_bytes());
        eat(&id.to_le_bytes());
        eat(format!("{kind:?}").as_bytes());
    }
    eat(b"capture_props");
    for (name, id, kind) in CAPTURE_PROPS {
        eat(name.as_bytes());
        eat(&id.to_le_bytes());
        eat(format!("{kind:?}").as_bytes());
    }
    // The undo payload's runs are a LAYOUT rather than a field, and are
    // hashed for the same reason the fields are: a binding reading the
    // old shape out of new bytes gets values of the right types in the
    // wrong places, which no assertion downstream can catch.
    eat(b"undo_delta_runs");
    eat(UNDO_DELTA_RUNS.as_bytes());
    eat(b"document_field");
    eat(DOCUMENT_FIELD.as_bytes());
    h
}

/// The presentation facets kaya restores on its own, by kind
/// (docs/restoration-plan.md SR1). tools/check-restore.py holds this table,
/// session::Facet's variants and every backend's report to one census; a
/// secure_field has no row, ever (SR7). Outside SPEC: it moves no hash.
pub const RESTORE_FACETS: &[(&str, &str)] = &[("textarea", "caret"), ("for", "row")];

pub const SPEC: ProtocolSpec = ProtocolSpec {
    tx: &[
        Record {
            kind: 1,
            name: "create_signal",
            fields: &[f("signal_id", FieldTy::U64), f("initial", FieldTy::Value)],
            payload: None,
            doc: "Create a signal holding `initial`.",
        },
        Record {
            kind: 2,
            name: "write_signal",
            fields: &[f("signal_id", FieldTy::U64), f("value", FieldTy::Value)],
            payload: None,
            doc: "Replace a signal's value; keep-latest per batch.",
        },
        Record {
            kind: 3,
            name: "create_widget",
            fields: &[
                f("widget_id", FieldTy::U64),
                f("kind", FieldTy::U32),
                f("reserved", FieldTy::U32),
            ],
            payload: None,
            doc: "Create a live widget, or declare a template node inside a scope.",
        },
        Record {
            kind: 4,
            name: "set_property",
            fields: &[
                f("widget_id", FieldTy::U64),
                f("prop", FieldTy::U32),
                f("source", FieldTy::U32),
            ],
            payload: None,
            doc: "Bind a property; see SET_PROPERTY_NOTE for the tail.",
        },
        Record {
            kind: 5,
            name: "add_child",
            fields: &[f("parent", FieldTy::U64), f("child", FieldTy::U64)],
            payload: None,
            doc: "Append `child` to `parent` (same zone only).",
        },
        Record {
            kind: 6,
            name: "mount",
            fields: &[f("window", FieldTy::U64), f("root", FieldTy::U64)],
            payload: None,
            doc: "Mount a root into a window (0 = the default window).",
        },
        Record {
            kind: 7,
            name: "create_collection",
            fields: &[
                f("collection_id", FieldTy::U64),
                f("variants", FieldTy::VariantSchemas),
            ],
            payload: None,
            doc: "Declare a collection and its schema: one ordered \
                  field-type list per variant of the element sum. A record \
                  collection is the one-variant case and a scalar collection \
                  the one-variant one-field case. Variants are indices; \
                  names never travel. A blueprint when inside a template.",
        },
        Record {
            kind: 8,
            name: "collection_insert",
            fields: &[
                f("collection_id", FieldTy::U64),
                f("path", FieldTy::Values),
                f("key", FieldTy::Value),
                f("variant", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("fields", FieldTy::Values),
            ],
            payload: None,
            doc: "Insert an entry into the instance at `path`; the fields \
                  match `variant`'s schema positionally. Stamps a copy from \
                  that variant's case.",
        },
        Record {
            kind: 9,
            name: "collection_update",
            fields: &[
                f("collection_id", FieldTy::U64),
                f("path", FieldTy::Values),
                f("key", FieldTy::Value),
                f("variant", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("fields", FieldTy::Values),
            ],
            payload: None,
            doc: "Replace an entry's record; every element binding follows. \
                  A different `variant` than the entry's current one tears \
                  down its stamped copy and restamps from the new variant's \
                  case, in place.",
        },
        Record {
            kind: 10,
            name: "collection_remove",
            fields: &[
                f("collection_id", FieldTy::U64),
                f("path", FieldTy::Values),
                f("key", FieldTy::Value),
            ],
            payload: None,
            doc: "Remove an entry; its stamped copy tears down.",
        },
        Record {
            kind: 11,
            name: "create_for",
            fields: &[f("id", FieldTy::U64), f("collection_id", FieldTy::U64)],
            payload: None,
            doc: "A For over a collection; opens a template scope until template_end.",
        },
        Record {
            kind: 12,
            name: "create_when",
            fields: &[f("id", FieldTy::U64), f("signal_id", FieldTy::U64)],
            payload: None,
            doc: "A When over a Bool signal; opens a template scope until template_end.",
        },
        Record {
            kind: 13,
            name: "template_end",
            fields: &[],
            payload: None,
            doc: "Close the innermost template scope.",
        },
        Record {
            kind: 15,
            name: "collection_move",
            fields: &[
                f("collection_id", FieldTy::U64),
                f("path", FieldTy::Values),
                f("key", FieldTy::Value),
                f("before", FieldTy::Values),
            ],
            payload: None,
            doc: "Move an entry so it sits before the entry whose key is the \
                  one value in `before`, or to the end when `before` is \
                  empty. Keys, never indices: order is data, and indices \
                  would race the very deltas that change them.",
        },
        Record {
            kind: 14,
            name: "collection_update_field",
            fields: &[
                f("collection_id", FieldTy::U64),
                f("path", FieldTy::Values),
                f("key", FieldTy::Value),
                f("field", FieldTy::U32),
                f("variant", FieldTy::U32),
                f("value", FieldTy::Value),
            ],
            payload: None,
            doc: "Set one field of an entry's record; only bindings on that \
                  field re-resolve. `variant` is the discriminant the guest \
                  witnessed in the match that produced this write — the \
                  scene asserts it against the entry's stored variant, so a \
                  drifted model fails loudly; it never changes a \
                  constructor (update does).",
        },
        Record {
            kind: 16,
            name: "variant_case",
            fields: &[
                f("variant", FieldTy::U32),
                f("reserved", FieldTy::U32),
            ],
            payload: None,
            doc: "Inside a For over a sum: the records that follow (until \
                  the next variant_case or template_end) are the blueprint \
                  for this variant. Cases must be total at template_end; an \
                  empty case renders a constructor as nothing, explicitly.",
        },
        Record {
            kind: 17,
            name: "widget_command",
            fields: &[
                f("widget_id", FieldTy::U64),
                f("command", FieldTy::U32),
                f("reserved", FieldTy::U32),
            ],
            payload: None,
            doc: "A one-shot command aimed at a live widget: momentary, \
                  fire-and-forget, never state at rest — the app's \
                  sanctioned crossing into widget-owned state (clear, \
                  focus). The widget answers through its normal occurrence \
                  path; nothing is recorded and nothing replays on rebuild. \
                  The command enum is the closed vocabulary; each verb is \
                  admitted by a real artifact, per the escalation policy.",
        },
        Record {
            kind: 18,
            name: "set_window_prop",
            fields: &[
                f("window", FieldTy::U64),
                f("prop", FieldTy::U32),
                f("source", FieldTy::U32),
            ],
            payload: None,
            doc: "Bind a window property (WINDOW_PROPS; window 0 = the \
                  primary surface). Same tail convention as \
                  SET_PROPERTY_NOTE, except SOURCE_ELEMENT is rejected — \
                  windows are not collection elements.",
        },
        Record {
            kind: 19,
            name: "create_window",
            fields: &[f("window_id", FieldTy::U64)],
            payload: None,
            doc: "Create an auxiliary window (capability-gated: a host \
                  without KAYA_CAP_AUX_WINDOWS rejects it at the root). \
                  Materializes hidden; mounting a root presents it. Ids are \
                  guest-allocated, below the internal bit; 0 is the primary \
                  and always exists.",
        },
        Record {
            kind: 20,
            name: "destroy_window",
            fields: &[f("window_id", FieldTy::U64)],
            payload: None,
            doc: "Close and forget an auxiliary window: the native window \
                  and its views are released wholesale, and the scene \
                  forgets the mounted tree (widget ids are never reused, so \
                  stale entries are inert). The primary is not destroyable: \
                  the process owns it.",
        },
        Record {
            kind: 21,
            name: "show_alert",
            fields: &[
                f("window", FieldTy::U64),
                f("alert", FieldTy::U64),
                f("actions", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("title", FieldTy::Value),
                f("message", FieldTy::Value),
                f("action0", FieldTy::Value),
                f("action1", FieldTy::Value),
                f("cancel", FieldTy::Value),
            ],
            payload: None,
            doc: "Request a modal alert over a live window (0 = primary): \
                  the request/result grammar's first client (DESIGN.md, \
                  Presentation contexts). One atomic record: title, \
                  message, `actions` action labels (0..=2 — the platform \
                  floor; ContentDialog's three slots are two actions plus \
                  close), and the always-present cancel slot, which is \
                  what EVERY platform-native dismissal (Esc, back, outside \
                  tap) resolves to. All five Values are Str; action slots \
                  beyond `actions` ride empty and are ignored. Alert ids \
                  are guest-chosen; one alert may be live per process, and \
                  the id retires when its result fires.",
        },
        Record {
            kind: 22,
            name: "push_entry",
            fields: &[f("window", FieldTy::U64), f("entry", FieldTy::U64)],
            payload: None,
            doc: "Push a navigation entry onto `window`'s stack (0 = the \
                  primary surface; no capability gate — every host \
                  materializes a serial stack natively). Entry ids share \
                  the surface namespace with windows: one guest-side \
                  allocator, and mount's target field addresses either. \
                  Materializes covered/incoming; mounting a root into it \
                  presents it. The covered root below stays alive — \
                  retained until popped (DESIGN.md, Navigation).",
        },
        Record {
            kind: 23,
            name: "pop_entry",
            fields: &[f("window", FieldTy::U64)],
            payload: None,
            doc: "Pop the top navigation entry from `window`'s stack and \
                  forget its mounted tree, exactly as destroy_window does \
                  (ids are never reused, so stale targets fail loudly). \
                  Popping an empty stack is a scene error. Multi-pop is \
                  binding sugar: N of these in one transaction, animated \
                  by backends as the NET stack change per batch.",
        },
        Record {
            kind: 24,
            name: "set_entry_prop",
            fields: &[
                f("entry", FieldTy::U64),
                f("prop", FieldTy::U32),
                f("source", FieldTy::U32),
            ],
            payload: None,
            doc: "Bind a navigation-entry property (ENTRY_PROPS). Same tail \
                  convention as SET_PROPERTY_NOTE, except SOURCE_ELEMENT is \
                  rejected — entries are not collection elements.",
        },
        Record {
            kind: 25,
            name: "add_section",
            fields: &[f("window", FieldTy::U64), f("section", FieldTy::U64)],
            payload: None,
            doc: "Append a section to `window`'s section set (0 = the \
                  primary surface; no capability gate — every platform has \
                  a sections idiom). Section ids share the surface \
                  namespace with windows and entries: one guest-side \
                  allocator, and mount's target field addresses any of \
                  them. The first section added becomes the selected one; \
                  the set is APPEND-ONLY — this grammar has no destruction \
                  verbs by design, and every section's root is retained \
                  while covered (DESIGN.md, Sections).",
        },
        Record {
            kind: 26,
            name: "select_section",
            fields: &[f("window", FieldTy::U64), f("section", FieldTy::U64)],
            payload: None,
            doc: "Select a section programmatically: configuration, not a \
                  user act — it never echoes section_selected (the echo \
                  doctrine). The section must already be added to \
                  `window`; switching is SELECTION, not lifecycle — the \
                  covered root stays alive.",
        },
        Record {
            kind: 27,
            name: "set_section_prop",
            fields: &[
                f("section", FieldTy::U64),
                f("prop", FieldTy::U32),
                f("source", FieldTy::U32),
            ],
            payload: None,
            doc: "Bind a section property (SECTION_PROPS). Same tail \
                  convention as SET_PROPERTY_NOTE, except SOURCE_ELEMENT is \
                  rejected — sections are not collection elements.",
        },
        Record {
            kind: 28,
            name: "menu_item_create",
            fields: &[
                f("item", FieldTy::U64),
                f("kind", FieldTy::U32),
                f("reserved", FieldTy::U32),
            ],
            payload: None,
            doc: "Create a menu item of `kind` (menu_kind) in the menu-item \
                  id space — its own guest allocator (c_menu_item), distinct \
                  from every widget, node, and surface space. Items are \
                  live, append-only, and never removed in v1 (DESIGN.md, \
                  Menus).",
        },
        Record {
            kind: 29,
            name: "menu_item_append",
            fields: &[f("parent", FieldTy::U64), f("child", FieldTy::U64)],
            payload: None,
            doc: "Append `child` under grouping node `parent`. Single-parent: \
                  an item acquires exactly one parent or anchor and ids are \
                  never reused. The closed parent/child grammar (menu accepts \
                  menu/radio_group/action/toggle/separator; radio_group \
                  accepts only radio_option; leaves accept nothing) and the \
                  depth cap are validated at the root.",
        },
        Record {
            kind: 30,
            name: "menubar_append",
            fields: &[f("window", FieldTy::U64), f("item", FieldTy::U64)],
            payload: None,
            doc: "Append a top-level grouping node (menu or radio_group) to \
                  `window`'s command catalog — the window anchor, riding the \
                  window construct under the window-attribute unification \
                  rule (0 = the primary surface). The bar accepts only \
                  grouping nodes; duplicate shortcuts within the window's \
                  catalog are a root error.",
        },
        Record {
            kind: 31,
            name: "context_attach",
            fields: &[f("widget", FieldTy::U64), f("item", FieldTy::U64)],
            payload: None,
            doc: "Attach a context catalog rooted at `item` to a live \
                  widget — the same command vocabulary scoped to a noun. The \
                  editable text controls (entry, textarea) reject attachment \
                  (their native edit menus are dress), a context root cannot \
                  be a radio_option, and a shortcut anywhere in the subtree \
                  is a root error (shortcuts need a window catalog home).",
        },
        Record {
            kind: 32,
            name: "context_attach_node",
            fields: &[f("node", FieldTy::U64), f("item", FieldTy::U64)],
            payload: None,
            doc: "Attach a context catalog to a template node (the Tpl \
                  zone): every stamped copy shows the same catalog, and an \
                  activation carries that copy's key path — the keys ARE the \
                  noun (the on_click_node encoding). Same rejections as \
                  context_attach.",
        },
        Record {
            kind: 33,
            name: "set_menu_prop",
            fields: &[
                f("item", FieldTy::U64),
                f("prop", FieldTy::U32),
                f("source", FieldTy::U32),
            ],
            payload: None,
            doc: "Bind a menu property (MENU_PROPS). Same tail convention as \
                  SET_PROPERTY_NOTE, except SOURCE_ELEMENT is rejected — menu \
                  items are not collection elements — and icon/primary/ \
                  shortcut reject SOURCE_SIGNAL (const-only). label and \
                  enabled fan out through the signal-write path; the domain \
                  of a signal-bound value is validated on the COMPLETE \
                  coalesced value at the transaction barrier.",
        },
        Record {
            kind: 34,
            name: "show_file_dialog",
            fields: &[
                f("window", FieldTy::U64),
                f("dialog", FieldTy::U64),
                f("multiple", FieldTy::U32),
                f("content", FieldTy::U32),
                f("filters", FieldTy::Values),
            ],
            payload: None,
            doc: "Request the platform's file picker over a live window \
                  (0 = primary), on the alert's request/result grammar \
                  (DESIGN.md, File dialogs). Dialog ids are guest-chosen; \
                  one dialog may be live per process, and the id retires \
                  when its result fires. `multiple` is 0 or 1 — every \
                  backend supports both, spelled four ways (a flag on \
                  SwiftUI and AppKit, a different METHOD on GTK and \
                  WinUI, a different CONTRACT on Android). `filters` is \
                  advisory and rides as alternating Str values, a label \
                  then its space-separated extensions: every platform \
                  treats them as a default view rather than a guarantee, \
                  so the guest still validates what it got. `content` is a \
                  file_content: `images` opens the photo library's own \
                  picker on the phones and filters to images on the \
                  desktops (docs/photo-attach-plan.md §1).",
        },
        Record {
            kind: 35,
            name: "copy",
            fields: &[
                f("present", FieldTy::U32),
                f("file_count", FieldTy::U32),
                f("custom_count", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("reps", FieldTy::Values),
            ],
            payload: None,
            doc: "Put one clip on the system clipboard, offered in \
                  several REPRESENTATIONS at once (DESIGN.md, Clipboard; \
                  docs/clipboard-plan.md). A clip is not a string: every \
                  platform models it as one item available in several \
                  types, and the consumer takes the richest it \
                  understands — so an app offers html AND text, and \
                  pasting into Pages keeps the formatting while a plain \
                  field still works. A RECORD RATHER THAN A LIST, which \
                  is what makes at-most-one-per-kind structural instead \
                  of a runtime duplicate check. `present` is a mask over \
                  the `clip` enum for the single-valued kinds; the two \
                  plural ones carry counts. `reps` holds the populated \
                  ones in the CANONICAL ORDER, which kaya fixes once \
                  because richness \
                  is a property of the kind rather than of the app's \
                  intent, and the wire's preference order (macOS type \
                  order, X11 TARGETS) has to be right whoever wrote the \
                  guest. THE ORDER IS DESCENDING CLIP VALUE, which is \
                  descending richness, so a backend writes what it is \
                  handed in the order it is handed: `custom_count` pairs \
                  of Str id and I64 blob, `file_count` I64 handles, I64 \
                  image blob, Str html, Str text. Files are the SAME \
                  CAPABILITY the picker returns — a handle redeemed with \
                  kaya_open_picked — so copying a file and picking one \
                  are one currency and the bytes never move through \
                  kaya.",
        },
        Record {
            kind: 36,
            name: "read_clipboard",
            fields: &[
                f("request", FieldTy::U64),
                f("accepting", FieldTy::Value),
            ],
            payload: None,
            doc: "Read the clipboard OUTSIDE any paste gesture, on the \
                  alert's request/result grammar. `accepting` is an \
                  ACCEPT LIST, the same space-separated Str the widget \
                  prop carries: the closed kinds by name plus any custom \
                  ids, which are open and so could never be a mask. The \
                  answer carries the first match by canonical richness, \
                  so exactly one representation is ever materialised. THIS IS THE \
                  PRIVILEGED ONE, and it is named for what it is rather \
                  than for pasting. A user's paste arrives at the \
                  widget's hook and costs nothing; this asks without a \
                  gesture, which the platforms have deliberately made \
                  expensive — iOS 16 PROMPTS when the content came from \
                  another app, and the read blocks until the user \
                  answers (measured); Android returns nothing unless the \
                  app has focus; Wayland delivers no offer to an \
                  unfocused client. Reaching for a thing called paste in \
                  an editor would have cost a permission prompt for \
                  content the hook delivers free, which is why this name \
                  is not that one. An empty answer covers denied, \
                  absent, and nothing-we-accept alike.",
        },
        Record {
            kind: 37,
            name: "undo_group",
            fields: &[f("window", FieldTy::U64), f("label", FieldTy::Value)],
            payload: None,
            doc: "Mark this transaction as ONE undoable step in `window`'s \
                  ledger, under `label` (a non-empty Str, validated at the \
                  root like every other authored grammar). MUST BE THE \
                  FIRST RECORD OF THE BATCH and may appear once: a \
                  transaction is a bare list with no header, so \
                  per-transaction metadata has nowhere else to live, and \
                  head-of-batch is the one position that cannot be \
                  ambiguous (docs/undo-plan.md D2). A WIRE FACT AND NOT A \
                  BINDING CONVENTION, so both interpreters and check-verbs \
                  see it and a binding that forgets to emit it fails a \
                  byte-compared scene instead of grouping wrong in \
                  silence.\n\n\
                  THE UNDOABLE SET IS THE REACTIVE HALF (D4): a marked \
                  batch may hold signal writes and the five collection \
                  deltas, whose inverse the core derives from state it \
                  already keeps. PURE EFFECTS — focus today, scroll when \
                  it lands — are permitted and simply not restored (A2): \
                  undo restores state, not where you were looking. \
                  Anything else (const prop sets, create/destroy/mount, \
                  window/nav/section/menu structure, clear, commands, \
                  dialog and clipboard requests) is REFUSED at apply, \
                  loudly, naming the op — an app that wants a widget \
                  property undoable binds it to a signal, which is the \
                  reactive doctrine saying what it already said. A refused \
                  group leaves the scene exactly as it was.\n\n\
                  The window is explicit because the core cannot derive \
                  it: a signal write names no surface, and the scene keeps \
                  no widget-to-window map. 0 is the primary.",
        },
        Record {
            kind: 38,
            name: "highlight_ranges",
            fields: &[
                f("widget_id", FieldTy::U64),
                f("count", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("ranges", FieldTy::Values),
            ],
            payload: None,
            doc: "DECLARE the set of decorated ranges on a textarea, \
                  replacing whatever was declared before (docs/ranges-plan.md \
                  D1/D2). `ranges` holds 2*`count` I64 values — start then \
                  end, in UTF-8 BYTE offsets into the widget's current \
                  guest-visible text; an empty set is the clear.\n\n\
                  THE OFFSET UNIT AND ITS THREE RULES, once, here, because \
                  four of the five platforms answer a malformed offset \
                  differently and one of them ABORTS THE PROCESS \
                  (docs/ranges-units.md §3: an out-of-range \
                  NSTextStorage attribute is an NSRangeException, exit 134). \
                  The core refuses before lowering: `start <= end`, `end <= \
                  text.len()`, and both endpoints on a CODE-POINT boundary. \
                  A GRAPHEME split is deliberately NOT refused and is the \
                  stated carve-out — the platforms disagree about what a \
                  grapheme is (java.text.BreakIterator counts the ZWJ family \
                  as 11 clusters where .NET and Swift count 5, measured), so \
                  a core that refused by its own table would refuse ranges \
                  three platforms honor. The range covers exactly the code \
                  points it names; a platform may widen what it PAINTS to \
                  the whole cluster.\n\n\
                  APP-OWNED AND NEVER TRACKED. kaya adjusts nothing across \
                  edits: a declared set is bound to the text it was \
                  declared against, and a backend paints it only while the \
                  widget still holds that text — the first keystroke, \
                  programmatic write or native undo drops the set with \
                  nothing said. The app re-declares from the fold \
                  `text_changed` already drives, which is the same \
                  uncontrolled contract the text itself has. Range \
                  tracking is editor-component work and lives in the app.\n\n\
                  TEXTAREA ONLY this milestone. The entry is deferred with \
                  measured per-platform reasons (docs/deferred.md): GTK's \
                  entry highlight rides absolute byte offsets that do not \
                  follow edits and is not readable over AT-SPI, macOS \
                  destroys an entry's highlight the moment it loses focus \
                  (the field editor is the window's, not the field's), and \
                  no consumer wants it — an editor's find bar decorates a \
                  document.",
        },
        Record {
            kind: 39,
            name: "select_range",
            fields: &[
                f("widget_id", FieldTy::U64),
                f("start", FieldTy::U64),
                f("stop", FieldTy::U64),
            ],
            payload: None,
            doc: "Put the textarea's SELECTION at one range (UTF-8 byte \
                  offsets, validated exactly as highlight_ranges is). \
                  `start == end` is a caret and is legal — every platform's \
                  text object models a degenerate range.\n\n\
                  ITS OWN RECORD RATHER THAN A `widget_command`, which it \
                  otherwise is exactly (momentary, fire-and-forget, the \
                  app's sanctioned crossing into widget-owned state): that \
                  record's layout has nowhere to put offsets, and growing \
                  it two U64s would hang two dead fields on `clear` and \
                  `focus` and make `focus(w, 0, 0)` representable.\n\n\
                  REFUSED DURING AN INPUT-METHOD COMPOSITION, in every \
                  backend, under the reason `ime_composition` \
                  (docs/ranges-plan.md D4). Measured on macOS: honoring it \
                  COMMITS the marked text into the document and into the \
                  app's model mid-word, which is data loss shaped like a \
                  feature, and it shifts every later offset by the \
                  committed length. A refusal here is a NO-OP AND NOT A \
                  PANIC — unlike undo's D4, which refuses an app-programming \
                  error the app can fix. Composition state is on no kaya \
                  channel and never will be (there are no widget mirror \
                  reads), so the same app code is correct one millisecond \
                  and refused the next; the app that wants the selection \
                  waits for the composition to end, which `text_changed` \
                  announces anyway. HIGHLIGHT and REVEAL do not disturb a \
                  composition and are not refused (measured, same probe).",
        },
        Record {
            kind: 40,
            name: "reveal_range",
            fields: &[
                f("widget_id", FieldTy::U64),
                f("start", FieldTy::U64),
                f("stop", FieldTy::U64),
            ],
            payload: None,
            doc: "Scroll the textarea so a range is inside the viewport \
                  (UTF-8 byte offsets, validated exactly as \
                  highlight_ranges is). A PURE EFFECT: it moves no state, \
                  the selection is untouched, and per docs/undo-plan.md A2 \
                  undo does not restore it — undo restores state, not where \
                  you were looking, which is why it is permitted inside an \
                  undo group and simply not inverted.\n\n\
                  WHAT `inside the viewport` MEANS IS THE PLATFORM'S, not \
                  kaya's: each backend calls its own scroll-to-range \
                  (scrollRangeToVisible, ScrollIntoView, \
                  gtk_text_view_scroll_to_iter, bringIntoView), so how much \
                  context lands around the range is native behaviour. The \
                  observable kaya fixes is containment, which is the only \
                  thing every platform agrees on.",
        },
        Record {
            kind: 41,
            name: "show_save_dialog",
            fields: &[
                f("window", FieldTy::U64),
                f("dialog", FieldTy::U64),
                f("suggested_name", FieldTy::Value),
                f("filters", FieldTy::Values),
            ],
            payload: None,
            doc: "Request the platform's save dialog over a live window \
                  (0 = primary), on the SAME request/result grammar as the \
                  open picker (docs/save-plan.md D2): guest-chosen dialog \
                  ids out of the one id space, one dialog live per process \
                  whichever kind it is, and the answer arriving as a \
                  file_dialog_result whose id retires there. `filters` is \
                  the picker's advisory encoding unchanged — alternating \
                  Str values, a label then its space-separated extensions. \
                  `suggested_name` is the name the dialog opens with, which \
                  every platform takes (nameFieldStringValue, \
                  GtkFileDialog's initial name, IFileSaveDialog's \
                  SetFileName, EXTRA_TITLE, the export controller's \
                  filename) and none guarantees: the user renames it, and \
                  Android may append an extension matching the mime type, \
                  so a guest reads the name it GOT rather than the name it \
                  asked for.\n\n\
                  THE ANSWER IS EXACTLY ONE LOCATOR OR NONE, and there is \
                  no `multiple` twin of the picker's flag: no platform's \
                  save dialog names two destinations. Cancel is the empty \
                  answer, the picker's rule verbatim.\n\n\
                  WHAT THE DESTINATION IS FOR is the decision with the \
                  semantics in it (docs/save-plan.md D1): the result's \
                  handle opens with CREATE, so opening a name the dialog \
                  invented succeeds and yields an EMPTY file on every \
                  platform. Android and iOS hand back a document that \
                  already exists; macOS, GTK and Windows hand back a name \
                  for a file nobody has made (measured: macOS does not even \
                  truncate on Replace). The core absorbs that, not the \
                  guest, and NOT a fourth file mode — creation is a property \
                  of the destination the dialog promised, never of the \
                  caller's intent, and a mode would let a guest ask for it \
                  on a file it merely opened.",
        },
        Record {
            kind: 42,
            name: "set_brand_accent",
            fields: &[
                f("seed", FieldTy::U32),
                f("mask", FieldTy::U32),
                f("light", FieldTy::U32),
                f("dark", FieldTy::U32),
            ],
            payload: None,
            doc: "REQUEST the app's brand accent (docs/styling-plan.md D1/D2). \
                  `seed` is one packed sRGB (0xRRGGBB) — the only value most \
                  apps write; `mask` says which per-appearance overrides are \
                  present (bit 0 = light, bit 1 = dark) and `light`/`dark` \
                  carry them when set, 0 otherwise. Per-PLATFORM values never \
                  ride the wire: the binding resolves its platform at runtime \
                  and sends one resolved trio (values may vary per platform; \
                  code and wire shape never do).\n\n\
                  A REQUEST, uniformly: a platform may let its user override \
                  the app's accent — macOS does today (an app accent applies \
                  only while the system accent is multicolor), and the \
                  semantics does not change if another platform grows the \
                  preference. The app states a brand; the platform stays the \
                  judge of its chrome.\n\n\
                  SET ONCE, before the first mount: the root refuses a second \
                  write and a late one — brand is identity, not state, and a \
                  slot that could flip at runtime would promise a theme- \
                  switching surface the vocabulary deliberately does not \
                  have.\n\n\
                  The app NEVER writes a foreground and NEVER writes contrast \
                  variants; the core derives fill/on-fill/standalone and a \
                  hover/pressed ramp per appearance (the danger-band clamp, \
                  docs/styling-plan.md D1) and hands every backend VALUES. \
                  Backends do not re-derive — except Compose, which receives \
                  the SEED as well because Material 3's own documented flow \
                  derives a full role scheme from it, and kaya defers to the \
                  platform's derivation where one exists.",
        },
        Record {
            kind: 43,
            name: "set_brand_typeface",
            fields: &[
                f("mask", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("family", FieldTy::Value),
                f("platforms", FieldTy::Values),
                f("font", FieldTy::Value),
            ],
            payload: None,
            doc: "REQUEST the app's brand typeface (docs/styling-plan.md D6, \
                  Slice 2b). `family` is the default family name every \
                  platform falls back to; `platforms` carries the optional \
                  per-platform overrides as PAIRS — an I64 platform tag from \
                  the `platform` enum, then that platform's family as a Str — \
                  and `mask` bit 0 says a `font` BLOB is present (an empty \
                  Str rides in its slot when it is not).\n\n\
                  THE FAMILY, NEVER THE SCALE (ratified DESIGN.md): sizes, \
                  weights, metrics and the whole type ramp stay the \
                  platform's. Substituting a family into the platform's own \
                  ramp is what makes the swap safe, and it is the role tier — \
                  not a font size — that carries emphasis.\n\n\
                  PER-PLATFORM VALUES RIDE THE WIRE, unlike the accent's, and \
                  the asymmetry is the design (Slice 2b): a BINDING cannot \
                  know its platform — the JVM says \"Linux\" on Android — but \
                  a LOWERING is its platform, so each backend picks its own \
                  row out of `platforms` and no platform id is ever needed on \
                  the guest side. A colour resolves to one number a binding \
                  can compute anywhere; a family name has to survive to the \
                  backend that will look it up.\n\n\
                  FONT BYTES RIDE THE BLOB CHANNEL, register-then-resolve: \
                  when `font` carries bytes the backend hands them to its \
                  platform's app-font API (CTFontManager, fontconfig, the \
                  Compose/DWrite routes), reads back the family name the \
                  registration produced, and the NAME machinery takes over \
                  unchanged — one resolution, one observation, one fallback \
                  for both forms. A registered blob's own family wins over \
                  `family` on the backend that registered it.\n\n\
                  SET ONCE, before the first mount — the accent's wall \
                  verbatim, and for its reason: a typeface that could flip at \
                  runtime would promise the theme-switching surface the \
                  vocabulary deliberately does not have.\n\n\
                  THE RISK IS THE SILENT FALLBACK. Every platform's font API \
                  renders SOMETHING for a family it does not have, so a typo \
                  is invisible to every other observation: each backend gates \
                  on the family being PRESENT and otherwise leaves the \
                  platform default in place, and `expect_typeface` reads the \
                  RESOLVED family off the real views rather than echoing the \
                  request.",
        },
        Record {
            kind: 44,
            name: "set_app_identity",
            fields: &[
                f("mask", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("name", FieldTy::Value),
                f("icon", FieldTy::Value),
            ],
            payload: None,
            doc: "DECLARE the app's identity — the name it goes by and the \
                  picture that stands for it (docs/app-identity-plan.md, \
                  ratified 2026-08-18). `name` is a Str; `mask` bit 0 says an \
                  `icon` BLOB is present, and an empty Str rides its slot when \
                  it is not — the typeface's mask-plus-always-written-slot \
                  convention, copied rather than reinvented, so the two \
                  records decode the same way and one mask/slot disagreement \
                  test covers the shape.\n\n\
                  A TRANSACTION VERB AND NOT A WINDOW PROP, because identity \
                  is per-APP where WINDOW_PROPS is per-window. `title` already \
                  lives there and is the WINDOW's title; the identity name is \
                  a different thing and the vocabulary must not conflate them \
                  (on Windows the two meet in one string, and it is the \
                  backend's single caption writer that composes them, never \
                  two authors).\n\n\
                  ONE PICTURE, FIVE ROUTES. The same PNG reaches the macOS \
                  Dock, the Windows taskbar/alt-tab and caption, an X11 \
                  window's _NET_WM_ICON, the Android launcher and the iOS Home \
                  Screen — each by its platform's own route, some at runtime \
                  off these bytes and some at build time off the same file in \
                  the tree. One PNG goes in and each lowering converts \
                  (NSImage(data:), BitmapImage.SetSource, an HICON, a \
                  GdkTexture); no .ico, no .icns, no per-platform artwork on \
                  the wire.\n\n\
                  THE FOUR WALLS ARE THE BRAND'S, VERBATIM, and for the \
                  brand's reasons. SET ONCE: a second write dies in the root, \
                  in every language at once. BEFORE THE FIRST MOUNT: so no \
                  backend shows an unidentified frame it must repaint. EMPTY \
                  IS REFUSED: an app that wants the platform's own identity \
                  declares none at all, and an empty string would sail through \
                  five lowerings indistinguishable from a default. NOT \
                  UNDOABLE: identity is not state.\n\n\
                  THE BYTES ARE NOT INSPECTED IN THE CORE — the typeface's \
                  rule transfers exactly. Whether a blob is an image is a \
                  question only the platform's own decoder can answer, and a \
                  guess that disagreed with the decoder would be worse than no \
                  answer. Each backend decodes, and the observation reports \
                  what the DECODER produced (a size, sampled pixels) rather \
                  than echoing the request, so bytes that are not an image \
                  fail exactly like an icon that never applied.",
        },
        Record {
            kind: 45,
            name: "set_column_headers",
            fields: &[
                f("widget_id", FieldTy::U64),
                f("sorted", FieldTy::U32),
                f("direction", FieldTy::U32),
                f("count", FieldTy::U32),
                f("path_len", FieldTy::U32),
                f("titles", FieldTy::Values),
            ],
            payload: None,
            doc: "DECLARE the column header bar on a For's container, \
                  replacing whatever was declared before \
                  (docs/tables-plan.md). `titles` holds `count` Str values, \
                  one per column in visual order; `sorted` is the 0-based \
                  index of the column showing the sort indicator, or \
                  u32::MAX for none (alert_choice's cancel-sentinel \
                  precedent); `direction` is 0 ascending, 1 descending, \
                  read only when `sorted` names a column.\n\n\
                  ONE RECORD FOR THE WHOLE BAR, titles and indicator \
                  together, because the header's state is one declaration: \
                  a sort flip re-sends a handful of short strings and buys \
                  atomicity — no window where new titles show a stale \
                  indicator. A dedicated record and not a prop because a \
                  prop carries ONE Value and titles are many, with spaces \
                  (`accepts`' space-separated trick is out); the carrier is \
                  highlight_ranges' count-plus-Values shape.\n\n\
                  THE TARGET IS THE FOR'S CONTAINER — there is no List \
                  widget; a For materializes as a Column and this record is \
                  what turns that container into a table where the size \
                  class and the platform have the idiom (DESIGN.md's \
                  column-props ruling). The root refuses a target that is \
                  not a For container, a `count` of 0, an empty title, a \
                  `sorted` outside 0..count that is not the sentinel, and a \
                  `direction` past 1.\n\n\
                  PATH ADDRESSING (dynamic tables, docs/tables-plan.md): \
                  the Values carry `path_len` KEY values FIRST, then the \
                  `count` titles — sort_requested's identity convention \
                  pointed the other way. path_len 0 with a live For's \
                  container id is the flat case above; path_len 0 with a \
                  nested For's TEMPLATE NODE id declares the bar for EVERY \
                  copy (stored on the site, applied at each stamp); \
                  path_len > 0 with the template node id and keys \
                  outermost-first re-declares ONE stamped copy's bar — the \
                  per-copy sort indicator. A keyed target that names no \
                  stamped copy is refused loudly.\n\n\
                  ROWS MUST FIT THE COLUMNS: with N columns declared, every \
                  stamped row's template root must be a Row with exactly N \
                  children, checked at stamp time in the core so every \
                  backend inherits the wall — a mismatched template dies \
                  naming the row and both counts instead of rendering N-1 \
                  cells under N headers on some platforms and not others.\n\n\
                  THE INDICATOR IS THE GUEST'S: a header click emits \
                  sort_requested and changes nothing; the guest reorders \
                  its collection by key and re-declares this record with \
                  the new indicator. Configuration, not an occurrence \
                  source — the echo doctrine. Not undoable: the header bar \
                  is not state, and the order underneath it already rides \
                  collection_move's undo run.",
        },
        Record {
            kind: 46,
            name: "set_drawing",
            fields: &[
                f("widget_id", FieldTy::U64),
                f("vb_w", FieldTy::Value),
                f("vb_h", FieldTy::Value),
                f("count", FieldTy::U32),
                f("path_len", FieldTy::U32),
                f("ops", FieldTy::Values),
            ],
            payload: None,
            doc: "DECLARE the whole drawing on a canvas widget, replacing \
                  whatever was declared before (docs/canvas-plan.md §3.1). \
                  `ops` holds `path_len` KEY values FIRST, then `count` op \
                  values — set_column_headers' convention verbatim, and what \
                  lets a canvas live inside a For row template: path_len 0 \
                  with a live widget id is the flat case, path_len 0 with a \
                  template node id declares the drawing for every stamped \
                  copy, path_len > 0 re-declares one copy's.\n\n\
                  THE OP STREAM IS A FLAT RUN OF TAGGED VALUES: an i64 \
                  `draw_op` opcode followed by its operands (§3.3). \
                  `vb_w`/`vb_h` are the VIEWBOX — the coordinate system the \
                  guest draws in AND the canvas's natural size in \
                  device-independent points — which is what keeps one op \
                  stream identical on five platforms (§3.2, invariant 6).\n\n\
                  ONE RECORD FOR THE WHOLE DRAWING, never a patch, on \
                  set_column_headers' reasoning: a half-updated chart is the \
                  same defect as new titles under a stale indicator. NOT \
                  UNDOABLE: a drawing renders app state, it is not state.\n\n\
                  THE CORE RASTERIZES AND THE BACKEND BLITS (ruling 1). No \
                  backend interprets an op, so every refusal in §3.5 happens \
                  in the only place that draws.",
        },
        Record {
            kind: 47,
            name: "set_size_policy",
            fields: &[
                f("widget_id", FieldTy::U64),
                f("policy", FieldTy::U32),
                f("reserved", FieldTy::U32),
            ],
            payload: None,
            doc: "WHAT THIS CANVAS DOES WITH A TRACK THAT IS NOT ITS VIEWBOX \
                  (`size_policy`; docs/canvas-plan.md §3.2.1). A drawing is a \
                  FUNCTION OF SIZE and `redraw`/`tick` say so: the core hands \
                  the canvas the size it was assigned, through \
                  draw_requested/tick, and rasterizes what comes back at that \
                  size. `scale` and `fixed` DECLARE THE FUNCTION CONSTANT, \
                  which is what lets the core answer a size change by itself — \
                  `scale` re-rasterizes the held display list under a UNIFORM \
                  FIT with a letterbox, `fixed` never adapts at all.\n\n\
                  NOT SENT FOR `scale`: it is the default a guest that \
                  declares nothing gets. THE GUEST NEVER SPELLS THIS NUMBER — \
                  the binding lowers `fixed` (the one true property) and the \
                  presence of an on_draw/on_tick handler; a canvas with no \
                  policy record is `scale`.\n\n\
                  LIVE CANVASES ONLY in this slice: a template node is refused \
                  by name (docs/deferred.md's template-zone size policy entry).",
        },
        Record {
            kind: 48,
            name: "create_breakpoint",
            fields: &[
                f("window", FieldTy::U64),
                f("size_class", FieldTy::Value),
                f("count", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("setters", FieldTy::Values),
            ],
            payload: None,
            doc: "A size-class breakpoint on a window: while the window's \
                  size class equals `size_class` (i64; SIZE_CLASS_COMPACT is \
                  the only class a guest may name today), the core applies the \
                  setter list; leaving the class it restores the \
                  guest-authored value, or the widget's own default where the \
                  guest never wrote one — the adaptation is a DIFF against \
                  the base declaration (docs/adaptive-layout-plan.md D3, \
                  size classes ruled 2026-08-31). The guest NEVER writes a \
                  width: iOS answers with the platform's own size class, and \
                  every other platform derives it from the latched width at \
                  the kaya-owned SIZE_CLASS_COMPACT_BELOW boundary.\n\n\
                  THE CORE EVALUATES THE CONDITION, never the platform's \
                  breakpoint machinery and never a guest round trip: width \
                  and platform class are LATCHED from the backend's metrics \
                  reports, a breakpoint declared before any report applies \
                  at the first — the phone that never resizes — and a \
                  same-metrics report moves nothing.\n\n\
                  `setters` is count triples flat: widgets (i64), then props \
                  (i64), then values, thirds by position. Setters may name \
                  `axis` only until the settable-prop ruling widens the list; \
                  anything else fails the batch by name.",
        },
        Record {
            kind: 49,
            name: "set_drag_source",
            fields: &[
                f("widget", FieldTy::U64),
                f("present", FieldTy::U32),
                f("file_count", FieldTy::U32),
                f("custom_count", FieldTy::U32),
                f("operations", FieldTy::U32),
                f("path_len", FieldTy::U32),
                f("bound", FieldTy::U32),
                f("reps", FieldTy::Values),
            ],
            payload: None,
            doc: "DECLARE that `widget` can be dragged, and what it hands over \
                  (docs/dnd-plan.md D1): the copy record's body — a clip in \
                  several representations, descending clip value, `present` \
                  a mask over the single-valued kinds and the two plural \
                  ones counted — plus `operations`, a mask over the drag_op \
                  enum naming what the source allows (copy 1, move 2). \
                  App-updated state: a widget whose payload changes \
                  re-declares, and a `present` of zero with no files and no \
                  custom ids withdraws the declaration. The core answers \
                  every hover from this and the destination's own \
                  declaration with no app round trip (D2). `path_len` keys \
                  after the header address ONE stamped copy the way \
                  set_column_headers' do. INSIDE A FOR'S BODY the widget is \
                  a template node and `bound` is a mask over the reps' slot \
                  indices (canonical order: custom id and bytes per pair, \
                  then files, image, html, text): a bound slot carries an \
                  i64 `level << 32 | field` — set_property's element source \
                  — and every stamped copy resolves it from its own row, \
                  re-declaring when that field changes (docs/dnd-plan.md \
                  §4). A live widget refuses a bound slot by name; a file \
                  slot never binds.",
        },
        Record {
            kind: 50,
            name: "set_drop_target",
            fields: &[
                f("widget", FieldTy::U64),
                f("operations", FieldTy::U32),
                f("path_len", FieldTy::U32),
                f("keys", FieldTy::Values),
            ],
            payload: None,
            doc: "DECLARE that `widget` receives drops, with `operations` a \
                  mask over the drag_op enum naming what it will perform \
                  (copy 1, move 2; copy alone by default). WHAT it accepts \
                  is the existing `accepts` prop — the same list a paste \
                  consults, so a widget declares its vocabulary once. The \
                  hover verdict is the intersection of the source's \
                  operations with these, over a type the accept list names; \
                  a foreign source into kaya is always answered copy (D2). A \
                  zero mask withdraws the declaration. Keys as in \
                  set_drag_source.",
        },
        Record {
            kind: 51,
            name: "set_reorderable",
            fields: &[
                f("container", FieldTy::U64),
                f("enabled", FieldTy::U32),
                f("reserved", FieldTy::U32),
            ],
            payload: None,
            doc: "Make every stamped row of a live For draggable within its \
                  own collection (docs/dnd-plan.md D8): each row is a source \
                  whose payload is its key, and a destination that accepts \
                  only its own collection's rows. The drop arrives as \
                  `dropped` with the ANCHOR — the key of the row it landed \
                  on and a before/onto bit — and the app confirms with the \
                  collection_move it already has; the core reorders nothing \
                  on its own. `enabled` 0 withdraws it.",
        },
        Record {
            kind: 52,
            name: "show_notification",
            fields: &[
                f("notification", FieldTy::U64),
                f("at", FieldTy::U64),
                f("title", FieldTy::Value),
                f("body", FieldTy::Value),
                f("reply", FieldTy::Value),
            ],
            payload: None,
            doc: "Post a local notification (docs/tasks-s3-plan.md N1, N2): the \
                  alert grammar without a window — the platform shows it \
                  outside the app, and the one answer is notification_result \
                  when the user activates it or the platform refuses to post. \
                  `at` is a UNIX time in seconds handed to the OS scheduler \
                  where one exists (0 = now); title and body are Str values. \
                  Ids are guest-chosen; many may be live, and an id retires \
                  on its result or its cancel. `reply` is a Str placeholder: \
                  non-empty puts a text field on the notification where the \
                  process can show one (the notification_reply capability), \
                  and what the user types answers `replied` with the text \
                  (docs/notification-reply-plan.md).",
        },
        Record {
            kind: 53,
            name: "cancel_notification",
            fields: &[f("notification", FieldTy::U64)],
            payload: None,
            doc: "Withdraw a pending or delivered notification by id (a \
                  reminder that was cleared). No answer follows; an unknown \
                  id is ignored.",
        },
        Record {
            kind: 54,
            name: "declare_link_route",
            fields: &[f("route", FieldTy::U64), f("pattern", FieldTy::Value)],
            payload: None,
            doc: "Declare one app-link route (docs/app-links-plan.md §4): \
                  `route` is the app's own id for it, `pattern` a Str. The \
                  MATCH HAPPENS ONCE, IN THE CORE — the patterns come here \
                  so a URL the platform hands over is turned into a route \
                  and its captures by one matcher rather than by nine. \
                  The grammar: segments split on `/`, a literal segment \
                  matches itself, `{name}` captures one segment. REFUSED AT \
                  THE DECLARATION, a fault like every other declaration \
                  refusal: an empty pattern, an empty segment, a brace a \
                  segment never closes, and a pattern already declared. \
                  Routes are declared at startup, before or inside the \
                  app's first transaction: the core matches a link that \
                  STARTED the process once that transaction lands.",
        },
        Record {
            kind: 55,
            name: "set_rich_text",
            fields: &[
                f("widget_id", FieldTy::U64),
                f("count", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("runs", FieldTy::Values),
            ],
            payload: Some(PropKind::Str),
            doc: "The WHOLE attributed document of a `rich` textarea \
                  (docs/rich-text-plan.md R1): the text as the payload, and \
                  `runs` holding 4*`count` values read in FOURS — I64 start, \
                  I64 end, Str name, Str value — each run one attribute over \
                  one range in UTF-8 BYTE offsets into that text, validated \
                  at the ranges' chokepoint (docs/ranges-units.md §7) and \
                  allowed to overlap (bold and italic over one range are \
                  two runs). A CONFIGURATION WRITE: it echoes nothing, and \
                  it resets the widget's native undo history where that \
                  tier is on (docs/undo-plan.md D7). The vocabulary is \
                  wire::RICH_ATTRS; a `block` run must start and end on \
                  paragraph boundaries. Refused on a textarea that is not \
                  `rich`.",
        },
        Record {
            kind: 56,
            name: "apply_edit",
            fields: &[
                f("widget_id", FieldTy::U64),
                f("start", FieldTy::U64),
                f("stop", FieldTy::U64),
                f("count", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("runs", FieldTy::Values),
            ],
            payload: Some(PropKind::Str),
            doc: "ONE edit into a `rich` textarea, the app's own or a \
                  collaborator's (docs/rich-text-plan.md R1, R5): replace \
                  `start..end` (UTF-8 byte offsets into the widget's \
                  current text, validated as a range is) with the payload \
                  text, whose attribute runs are `runs` in fours as \
                  set_rich_text's, with offsets RELATIVE to the inserted \
                  text. Keeps the selection: unchanged before the edit, \
                  shifted after it, a caret at `start` ending AFTER the \
                  insertion. Echoes nothing and never resets undo. QUEUED \
                  while an input-method composition is live and applied \
                  when it ends, since a refusal would drop a \
                  collaborator's edit.",
        },
        Record {
            kind: 57,
            name: "format_text",
            fields: &[
                f("widget_id", FieldTy::U64),
                f("removed", FieldTy::U32),
                f("ranged", FieldTy::U32),
                f("start", FieldTy::U64),
                f("stop", FieldTy::U64),
                f("attr", FieldTy::Values),
            ],
            payload: None,
            doc: "Format a `rich` textarea's CURRENT SELECTION through the \
                  widget's own act — what an app's toolbar button sends \
                  (docs/rich-text-plan.md R1): `attr` is two Str values, name \
                  then value; `removed` 1 takes the attribute off. `ranged` 1 \
                  formats `start..stop` (UTF-8 bytes) INSTEAD of the selection, \
                  which stays where it is: a document write, echoed by nothing, \
                  legal on a rich label too (docs/rich-text-plan.md §17, the \
                  notes demo's remote mark). The widget \
                  answers with text_formatted over the range it formatted, \
                  which is how the mirror moves; a collapsed selection arms \
                  the typing attribute and answers nothing until the next \
                  edit. A `block` act covers the selection's whole paragraphs, \
                  and `block` with value `body` removes. Refused on a textarea \
                  that is not `rich` and for a name outside wire::RICH_ATTRS.",
        },
        Record {
            kind: 58,
            name: "present_sheet",
            fields: &[f("parent", FieldTy::U64), f("sheet", FieldTy::U64)],
            payload: None,
            doc: "Request a sheet over `parent` — any live surface: a window (0 = \
                  the primary), a pushed entry, a section, or a live sheet, so \
                  modal-over-modal is a chain (docs/sheet-plan.md §1). `sheet` is a guest-allocated surface id in the one \
                  namespace windows and entries share. Materializes hidden; \
                  mounting a root into it presents it. A second live sheet over \
                  the same parent is refused at the root, as a second alert is; \
                  no capability gate, every host has one.",
        },
        Record {
            kind: 59,
            name: "dismiss_sheet",
            fields: &[f("sheet", FieldTy::U64)],
            payload: None,
            doc: "Dismiss a live sheet and forget its tree, exactly as pop_entry \
                  does, its child sheets with it; also the dismiss-veto grammar's \
                  confirmation. An unknown or already-gone sheet is a scene error.",
        },
        Record {
            kind: 60,
            name: "set_sheet_prop",
            fields: &[
                f("sheet", FieldTy::U64),
                f("prop", FieldTy::U32),
                f("source", FieldTy::U32),
            ],
            payload: None,
            doc: "Bind a sheet property (SHEET_PROPS). Same tail convention as \
                  SET_PROPERTY_NOTE, except SOURCE_ELEMENT is rejected — sheets \
                  are not collection elements.",
        },
        Record {
            kind: 61,
            name: "scroll_to_row",
            fields: &[f("widget_id", FieldTy::U64), f("key", FieldTy::Value)],
            payload: None,
            doc: "Scroll the For mounted in `widget_id` so the row keyed `key` \
                  has its top at the viewport's top, clamped at the content's \
                  end (docs/scroll-to-plan.md S1, S2). THE LIST HALF OF \
                  DESIGN.md's scrollTo: its own record rather than a \
                  widget_command because the key is a payload that record \
                  has no room for. A PURE EFFECT like reveal_range: no state, \
                  permitted inside an undo group and not inverted (S5). A \
                  container that hosts no For, or a key the collection does \
                  not hold, applies NOTHING, silently — an instance-addressed \
                  command's rule, since a copy legitimately vanishes under \
                  rebuild (S3). Issued before the container's first layout it \
                  is held by the backend and lands after it (S4).",
        },
        Record {
            kind: 62,
            name: "set_badge",
            fields: &[f("count", FieldTy::U32), f("reserved", FieldTy::U32)],
            payload: None,
            doc: "Ask the platform to show `count` on the app's icon, 0 \
                  clearing it (docs/app-badge-plan.md). Never refused: what \
                  appears is the platform's decision (the Dock tile's label, \
                  the home screen's badge, a taskbar overlay kaya draws, a \
                  Linux dock's LauncherEntry count, the number on Android's \
                  showing notifications), and the `badge` capability says \
                  whether a number will. Last write wins.",
        },
        Record {
            kind: 63,
            name: "create_player",
            fields: &[f("player", FieldTy::U64)],
            payload: None,
            doc: "Create a media player (docs/media-plan.md §2): an app-held \
                  object with no place in the layout, its id guest-chosen in \
                  its own space. It starts `idle`; a `source` write loads it. \
                  An audio-only player is the same object shown by no video \
                  view. A second create of a live id is a scene error.",
        },
        Record {
            kind: 64,
            name: "set_player_prop",
            fields: &[
                f("player", FieldTy::U64),
                f("prop", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("value", FieldTy::Value),
            ],
            payload: None,
            doc: "Write a player property (PLAYER_PROPS) once: a player is an \
                  object the app commands, so its props are written, never \
                  bound to a signal or a row. `source` is an asset \
                  name or an http(s) URL as a Str, or a picked file's \
                  handle as an I64, which the core resolves where the \
                  picked table lives (the clipboard's rule); the core \
                  checks a local path exists and publishes \
                  failed(not_found) itself rather than hand a missing file \
                  to the platform (docs/media-plan.md §7a). `captions` \
                  takes the same three forms.",
        },
        Record {
            kind: 65,
            name: "player_command",
            fields: &[
                f("player", FieldTy::U64),
                f("command", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("at_ms", FieldTy::U64),
            ],
            payload: None,
            doc: "play, pause, or seek to `at_ms` (PLAYER_COMMAND; `at_ms` is \
                  0 for the other two). The app owns play state \
                  (docs/media-plan.md §2 rule 3): the answer is the player's \
                  own occurrences, never an echo of the command.",
        },
        Record {
            kind: 66,
            name: "release_player",
            fields: &[f("player", FieldTy::U64)],
            payload: None,
            doc: "Stop and forget a player. A video view showing it goes \
                  blank, the session detaches it, and no occurrence of its \
                  follows. An unknown id is a scene error.",
        },
        Record {
            kind: 67,
            name: "select_track",
            fields: &[
                f("player", FieldTy::U64),
                f("kind", FieldTy::U32),
                f("index", FieldTy::U32),
            ],
            payload: None,
            doc: "Select one of the player's tracks (docs/media-plan.md §3): \
                  `kind` is TRACK_KIND and `index` counts from 1 in the \
                  player_tracks listing, 0 selecting no caption track. A \
                  sidecar file's caption track is in the listing like the \
                  platform's own. An index past the listing, or 0 for audio, \
                  is a scene error.",
        },
        Record {
            kind: 68,
            name: "set_session",
            fields: &[
                f("player", FieldTy::U64),
                f("actions", FieldTy::U32),
                f("playback_state", FieldTy::U32),
                f("title", FieldTy::Value),
                f("artist", FieldTy::Value),
                f("album", FieldTy::Value),
                f("artwork", FieldTy::Value),
            ],
            payload: None,
            doc: "Declare the app's ONE media session (docs/media-plan.md §5), \
                  replacing the last declaration: the attached `player` (0 \
                  attaches none and withdraws the app from the system's \
                  controls), `actions` a mask of 1 << SESSION_ACTION for the \
                  actions the app handles itself, `playback_state` the \
                  PLAYBACK_STATE the app states while no player is attached, \
                  and the metadata as Str values, `artwork` an asset name \
                  (Str, empty for none) or the picture's bytes (Blob, \
                  docs/media-player-plan.md M7). With a player attached, play, pause and seek_to \
                  the app does not handle apply to that player.",
        },
        Record {
            kind: 69,
            name: "open_reader",
            fields: &[f("reader", FieldTy::U64), f("source", FieldTy::Value)],
            payload: None,
            doc: "Open a media READER (docs/media-plan.md §8 ruling 4): an \
                  object separate from any player that extracts frames and \
                  peaks, its id guest-chosen in its own space. `source` is the \
                  player's: an asset name or http(s) URL as Str, or a picked \
                  file's handle as I64. A local source that is not there \
                  fails every read not_found without reaching the platform. A \
                  second open of a live id is a scene error.",
        },
        Record {
            kind: 70,
            name: "read_frames",
            fields: &[
                f("reader", FieldTy::U64),
                f("read", FieldTy::U64),
                f("first_image", FieldTy::U64),
                f("accuracy", FieldTy::U32),
                f("max_width", FieldTy::U32),
                f("max_height", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("times", FieldTy::Values),
            ],
            payload: None,
            doc: "Ask for one picture per time (`times`, I64 milliseconds), \
                  each answered by reader_frame with the time of the picture \
                  the platform returned and a core-held image, then one \
                  reader_done. FRAME_ACCURACY keyframe is the keyframe AT OR \
                  BEFORE the time on every platform, exact the frame shown at \
                  it. `max_width`/`max_height` bound the picture, aspect kept, \
                  0 for no bound on that axis. Frame i becomes image \
                  `first_image + i`, ids that must not be live. ONE READ IN \
                  FLIGHT PER READER: a second while one runs is a scene error, \
                  and nothing is cancelled implicitly.",
        },
        Record {
            kind: 71,
            name: "read_peaks",
            fields: &[
                f("reader", FieldTy::U64),
                f("read", FieldTy::U64),
                f("samples_per_pair", FieldTy::U32),
                f("reserved", FieldTy::U32),
            ],
            payload: None,
            doc: "Decode the first audio track on the platform and reduce it \
                  IN THE CORE to a min/max pair per channel per \
                  `samples_per_pair` frames (audiowaveform's .dat shape), \
                  answered by reader_progress, reader_peaks and reader_done.",
        },
        Record {
            kind: 72,
            name: "cancel_read",
            fields: &[f("reader", FieldTy::U64), f("read", FieldTy::U64)],
            payload: None,
            doc: "Stop a read in flight: reader_done(cancelled) follows at once \
                  and nothing of the read after it. A read already done is not \
                  an error, since an app races its own answers.",
        },
        Record {
            kind: 73,
            name: "close_reader",
            fields: &[f("reader", FieldTy::U64)],
            payload: None,
            doc: "Forget a reader, cancelling its read in flight. The images it \
                  answered with stay the app's.",
        },
        Record {
            kind: 74,
            name: "load_image",
            fields: &[f("image", FieldTy::U64), f("source", FieldTy::Value)],
            payload: None,
            doc: "Decode an image IN THE CORE (PNG or JPEG) from an asset name \
                  (Str) or a picked file's handle (I64) into a core-held \
                  premultiplied RGBA8 image, answered by image_loaded. One \
                  decoder on every platform is what keeps a drawing that names \
                  it one canonical hash (docs/canvas-plan.md §7.1).",
        },
        Record {
            kind: 75,
            name: "release_image",
            fields: &[f("image", FieldTy::U64)],
            payload: None,
            doc: "Forget a core-held image. A drawing declared before keeps \
                  showing it until it is declared again; a drawing declared \
                  after that names it is refused.",
        },
        Record {
            kind: 76,
            name: "create_capture",
            fields: &[f("capture", FieldTy::U64)],
            payload: None,
            doc: "Create a CAPTURE (docs/capture-plan.md §2): an app-held object \
                  with no place in the layout that holds at most one camera \
                  and one microphone, its id guest-chosen in its own space. It \
                  starts `idle` with neither device; a video view previews it \
                  through its `capture` prop. A second create of a live id is \
                  a scene error.",
        },
        Record {
            kind: 77,
            name: "set_capture_prop",
            fields: &[
                f("capture", FieldTy::U64),
                f("prop", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("value", FieldTy::Value),
            ],
            payload: None,
            doc: "Write a capture property (CAPTURE_PROPS) once, as a player's \
                  are written. A device change while running reopens that \
                  device; `camera` set to \"\" closes the camera and puts its \
                  indicator out.",
        },
        Record {
            kind: 78,
            name: "capture_command",
            fields: &[f("capture", FieldTy::U64), f("command", FieldTy::U32), f("reserved", FieldTy::U32)],
            payload: None,
            doc: "start or stop (CAPTURE_COMMAND). `start` asks for each kind's \
                  permission still at `prompt`, as getUserMedia does, and \
                  fails `denied` when either kind it opens is denied; the \
                  answer is capture_changed, never an echo of the command.",
        },
        Record {
            kind: 79,
            name: "release_capture",
            fields: &[f("capture", FieldTy::U64)],
            payload: None,
            doc: "Stop and forget a capture: its devices close, a video view \
                  previewing it goes blank, its frame and sample callbacks are \
                  dropped and no occurrence of its follows.",
        },
        Record {
            kind: 80,
            name: "request_permission",
            fields: &[f("kind", FieldTy::U32), f("reserved", FieldTy::U32)],
            payload: None,
            doc: "Ask the user for a CAPTURE_KIND's permission before any \
                  capture starts (a call screen asking early); answered by \
                  capture_permission. A kind already decided is answered \
                  with its decision and nothing is asked.",
        },
        Record {
            kind: 81,
            name: "watch_capture_devices",
            fields: &[f("on", FieldTy::U32), f("reserved", FieldTy::U32)],
            payload: None,
            doc: "1: list the cameras and microphones now (capture_devices), \
                  report each kind's permission as it stands \
                  (capture_permission), and list again whenever a device \
                  comes or goes; 0: stop. Listing asks for no permission.",
        },
        Record {
            kind: 82,
            name: "show_toast",
            fields: &[
                f("window", FieldTy::U64),
                f("toast", FieldTy::U64),
                f("duration", FieldTy::U32),
                f("action", FieldTy::U32),
                f("text", FieldTy::Value),
                f("action_label", FieldTy::Value),
            ],
            payload: None,
            doc: "Show a toast in `window` (0 = the primary; docs/toast-plan.md \
                  T1-T7): a short message over the content that goes by itself. \
                  `toast` is a guest-chosen id answered once by toast_result. \
                  `duration` a TOAST_DURATION, `action` a TOAST_ACTION; `text` \
                  and `action_label` are Str, the label empty exactly when the \
                  action is `none`. One toast per window: a second replaces \
                  the shown one, which answers `closed`. An `undo` action is \
                  refused outside an undo group and binds the toast to that \
                  group's ledger step (T4).",
        },
        Record {
            kind: 83,
            name: "dismiss_toast",
            fields: &[f("toast", FieldTy::U64)],
            payload: None,
            doc: "Withdraw a shown toast. Like cancel_notification it retires \
                  the id with NO answer; an unknown or retired id is ignored \
                  (docs/toast-plan.md T5).",
        },
        Record {
            kind: 84,
            name: "collection_patch_if",
            fields: &[
                f("collection_id", FieldTy::U64),
                f("path", FieldTy::Values),
                f("key", FieldTy::Value),
                f("guard_field", FieldTy::U32),
                f("variant", FieldTy::U32),
                f("guard_value", FieldTy::Value),
                f("fields", FieldTy::Values),
                f("values", FieldTy::Values),
            ],
            payload: None,
            doc: "A conditional row write (docs/network-images-plan.md N7): \
                  when the entry at `key` exists, holds `variant`, and its \
                  field `guard_field` equals `guard_value`, each I64 in `fields` \
                  names a field set to the value at the same place in \
                  `values`, as collection_update_field would; otherwise the \
                  record does NOTHING and the transaction goes on. The guard \
                  is read from the model this transaction commits to.",
        },
        Record {
            kind: 85,
            name: "attach_dock",
            fields: &[f("window", FieldTy::U64), f("dock", FieldTy::U64)],
            payload: None,
            doc: "Give `window` its DOCK (docs/styling-pass-plan.md Y8): one \
                  surface under every pane, above a phone's tab bar, filled by \
                  `mount(dock, root)`. Dock ids share the surface namespace with \
                  windows, entries, sections and sheets. One per window, a \
                  second refused at the root; it goes when its window does.",
        },
        Record {
            kind: 86,
            name: "set_dock_player",
            fields: &[f("dock", FieldTy::U64), f("player", FieldTy::U64)],
            payload: None,
            doc: "The dock `dock` shows `player` (docs/media-player-plan.md \
                  M17), 0 for none: the backend draws its own idiom from that \
                  player, Android a progress line at the dock's top edge and \
                  the others nothing. The root refuses an unknown dock or a \
                  player that is not live; releasing the player detaches it.",
        },
        Record {
            kind: 87,
            name: "context_label_node",
            fields: &[
                f("node", FieldTy::U64),
                f("item", FieldTy::U64),
                f("level", FieldTy::U32),
                f("field", FieldTy::U32),
            ],
            payload: None,
            doc: "Inside a template, after the node's context_attach_node: \
                  on each stamped copy of `node`, the context item `item` \
                  reads the string field `field` of the record `level` Fors \
                  up, resolved per copy by the core and followed when the \
                  field changes (docs/media-player-plan.md M26). The root \
                  refuses an item outside the node's catalog, an item that \
                  takes no label, and a field that is not a string.",
        },
        Record {
            kind: 88,
            name: "list_font_families",
            fields: &[],
            payload: None,
            doc: "List the font families installed on this device, answered \
                  once by font_families (docs/code-surface-plan.md M3): what \
                  an app's own font setting offers its user.",
        },
        Record {
            kind: 89,
            name: "add_document",
            fields: &[f("window", FieldTy::U64), f("document", FieldTy::U64)],
            payload: None,
            doc: "Append a document to `window`'s active strip (docs/doctabs-plan.md \
                  §2.1). Document ids share the surface namespace; mount fills \
                  one. The first document added becomes the active one; any \
                  other stays behind until select_document. The root refuses a \
                  document on a window with sections, a stack or panes.",
        },
        Record {
            kind: 90,
            name: "select_document",
            fields: &[f("document", FieldTy::U64)],
            payload: None,
            doc: "Make a document the active one: its tab selected and its \
                  native window brought forward. Configuration: it never \
                  echoes document_selected.",
        },
        Record {
            kind: 91,
            name: "close_document",
            fields: &[f("document", FieldTy::U64)],
            payload: None,
            doc: "Close a document and forget its tree, as pop_entry does; also \
                  the answer that agrees to a close request. Never echoes \
                  document_closed. A window left with no documents closes \
                  (docs/doctabs-plan.md §1.5); a phone shows its empty state.",
        },
        Record {
            kind: 92,
            name: "set_document_prop",
            fields: &[
                f("document", FieldTy::U64),
                f("prop", FieldTy::U32),
                f("source", FieldTy::U32),
            ],
            payload: None,
            doc: "Bind a document property (DOCUMENT_PROPS). Same tail \
                  convention as SET_PROPERTY_NOTE, except SOURCE_ELEMENT is \
                  rejected: documents are not collection elements.",
        },
        Record {
            kind: 93,
            name: "add_region",
            fields: &[
                f("window", FieldTy::U64),
                f("region", FieldTy::U64),
                f("edge", FieldTy::U32),
                f("reserved", FieldTy::U32),
            ],
            payload: None,
            doc: "Declare a shared region of a window with documents at an \
                  edge (enum region_edge; docs/doctabs-plan.md §1.7): a \
                  surface every document's tab shares, filled by mount. One \
                  per edge, never removed.",
        },
        Record {
            kind: 94,
            name: "show_font_dialog",
            fields: &[
                f("window", FieldTy::U64),
                f("dialog", FieldTy::U64),
                f("code_only", FieldTy::U32),
                f("faces", FieldTy::U32),
                f("weight", FieldTy::U32),
                f("italic", FieldTy::U32),
                f("width", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("family", FieldTy::Value),
            ],
            payload: None,
            doc: "Request the font picker over a live window (0 = primary), \
                  on the file dialog's request/result grammar and in its one \
                  live slot (docs/font-picker-plan.md §4.2): one request, one \
                  answer, a font_dialog_result whose id retires there. \
                  `code_only` (0 or 1) lists monospaced families only; \
                  `faces` (0 or 1) asks for a face as well as a family. \
                  `family` (a Str, empty for none) is the family the picker \
                  opens on, `weight` (1 to 1000, 0 for 400), `italic` (0 or \
                  1) and `width` (1 to 9, 0 for 5) its face.",
        },
        Record {
            kind: 95,
            name: "list_font_faces",
            fields: &[f("family", FieldTy::Value)],
            payload: None,
            doc: "List one installed family's faces, answered once by \
                  font_faces (docs/font-picker-plan.md §4.4).",
        },
        Record {
            kind: 96,
            name: "create_voice",
            fields: &[f("voice", FieldTy::U64)],
            payload: None,
            doc: "Create a VOICE OUTPUT (docs/capture-plan.md §5): an app-held \
                  object with no place in the layout that plays the 48 kHz \
                  mono s16 samples the app writes from any thread \
                  (kaya_voice_write) on the platform's voice path, the one \
                  its echo canceller takes as the far end. Its id is \
                  guest-chosen in its own space; a second create of a live \
                  id is a scene error. Its route reports in voice_changed.",
        },
        Record {
            kind: 97,
            name: "release_voice",
            fields: &[f("voice", FieldTy::U64)],
            payload: None,
            doc: "Stop and forget a voice output: what it still holds is \
                  dropped, a later write is refused, and no occurrence of its \
                  follows.",
        },
        Record {
            kind: 98,
            name: "register_typeface",
            fields: &[f("font", FieldTy::Value)],
            payload: None,
            doc: "Register a font FILE the app ships (a Blob) with this \
                  process's text system, so a `family` prop naming its family \
                  resolves on every platform (docs/looks-plan.md §3.7). It \
                  changes nothing else: the brand typeface is set_brand_typeface. \
                  Any time, any number of fonts; a second registration of the \
                  same bytes is harmless.",
        },
    ],
    apply: &[
        Record {
            kind: 1,
            name: "create",
            fields: &[
                f("widget_id", FieldTy::U64),
                f("kind", FieldTy::U32),
                f("tag_len", FieldTy::U32),
            ],
            payload: None,
            doc: "Create a widget; tag_len bytes follow (padded to 8): the \
                  identity tag the widget's occurrences carry verbatim. A \
                  live widget carries one where its kind reports; a STAMPED \
                  copy of any kind carries (template node, keys), which is \
                  what a keyed harness target and a reorder's row identity \
                  read.",
        },
        Record {
            kind: 2,
            name: "set_prop",
            fields: &[
                f("widget_id", FieldTy::U64),
                f("prop", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("value", FieldTy::Value),
            ],
            payload: None,
            doc: "Set a property to an already-resolved value.",
        },
        Record {
            kind: 3,
            name: "add_child",
            fields: &[f("parent", FieldTy::U64), f("child", FieldTy::U64)],
            payload: None,
            doc: "Append `child` to `parent`.",
        },
        Record {
            kind: 4,
            name: "mount",
            fields: &[f("window", FieldTy::U64), f("root", FieldTy::U64)],
            payload: None,
            doc: "Mount a root into a window.",
        },
        Record {
            kind: 6,
            name: "move_child",
            fields: &[
                f("parent", FieldTy::U64),
                f("child", FieldTy::U64),
                f("before", FieldTy::U64),
            ],
            payload: None,
            doc: "Reposition `child` among `parent`'s children: before the \
                  sibling `before`, or to the end when `before` is 0 (widget \
                  ids start at 1).",
        },
        Record {
            kind: 5,
            name: "destroy",
            fields: &[f("widget_id", FieldTy::U64)],
            payload: None,
            doc: "Remove the widget from its parent and forget it; \
                  teardown arrives children-first.",
        },
        Record {
            kind: 7,
            name: "command",
            fields: &[
                f("widget_id", FieldTy::U64),
                f("command", FieldTy::U32),
                f("reserved", FieldTy::U32),
            ],
            payload: None,
            doc: "Execute a one-shot command on a widget, then let the \
                  widget report the result through its normal occurrence \
                  path (a clear arrives back as text_changed with empty \
                  text, through the same delegate a keystroke uses).",
        },
        Record {
            kind: 8,
            name: "set_window_prop",
            fields: &[
                f("window", FieldTy::U64),
                f("prop", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("value", FieldTy::Value),
            ],
            payload: None,
            doc: "Set a window property to an already-resolved value.",
        },
        Record {
            kind: 9,
            name: "create_window",
            fields: &[f("window_id", FieldTy::U64)],
            payload: None,
            doc: "Create the native window, hidden until a mount presents it.",
        },
        Record {
            kind: 10,
            name: "destroy_window",
            fields: &[f("window_id", FieldTy::U64)],
            payload: None,
            doc: "Close and release the native window.",
        },
        Record {
            kind: 11,
            name: "present_alert",
            fields: &[
                f("window", FieldTy::U64),
                f("alert", FieldTy::U64),
                f("actions", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("title", FieldTy::Value),
                f("message", FieldTy::Value),
                f("action0", FieldTy::Value),
                f("action1", FieldTy::Value),
                f("cancel", FieldTy::Value),
            ],
            payload: None,
            doc: "Present the platform's real modal dialog over the window \
                  (SHOW_ALERT, already validated by the core). The \
                  presentation answers with kaya_emit_alert_result exactly \
                  once — an action index, or the cancel sentinel for every \
                  platform-native dismissal.",
        },
        Record {
            kind: 12,
            name: "push_entry",
            fields: &[f("window", FieldTy::U64), f("entry", FieldTy::U64)],
            payload: None,
            doc: "Push a navigation entry onto the window's stack, hidden \
                  until a mount presents it. The covered root stays alive.",
        },
        Record {
            kind: 13,
            name: "pop_entry",
            fields: &[f("window", FieldTy::U64)],
            payload: None,
            doc: "Pop the window's top entry and release its views; the \
                  net stack change of the whole batch animates as ONE \
                  transition (the multi-pop obligation).",
        },
        Record {
            kind: 14,
            name: "set_entry_prop",
            fields: &[
                f("entry", FieldTy::U64),
                f("prop", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("value", FieldTy::Value),
            ],
            payload: None,
            doc: "Set a navigation-entry property to an already-resolved \
                  value.",
        },
        Record {
            kind: 15,
            name: "add_section",
            fields: &[f("window", FieldTy::U64), f("section", FieldTy::U64)],
            payload: None,
            doc: "Append a section to a window's section set; the first \
                  added becomes selected.",
        },
        Record {
            kind: 16,
            name: "select_section",
            fields: &[f("window", FieldTy::U64), f("section", FieldTy::U64)],
            payload: None,
            doc: "Select a section, quietly: programmatic selection never \
                  echoes section_selected.",
        },
        Record {
            kind: 17,
            name: "set_section_prop",
            fields: &[
                f("section", FieldTy::U64),
                f("prop", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("value", FieldTy::Value),
            ],
            payload: None,
            doc: "Set a section property to an already-resolved value.",
        },
        Record {
            kind: 18,
            name: "menu_item_create",
            fields: &[
                f("item", FieldTy::U64),
                f("kind", FieldTy::U32),
                f("reserved", FieldTy::U32),
            ],
            payload: None,
            doc: "Create a presentation-side menu item; the backend keys its \
                  dispatch by item id and emits menu occurrences carrying it.",
        },
        Record {
            kind: 19,
            name: "menu_item_append",
            fields: &[f("parent", FieldTy::U64), f("child", FieldTy::U64)],
            payload: None,
            doc: "Append `child` under grouping node `parent`.",
        },
        Record {
            kind: 20,
            name: "menubar_append",
            fields: &[f("window", FieldTy::U64), f("item", FieldTy::U64)],
            payload: None,
            doc: "Append a top-level grouping node to the window's catalog; \
                  the bar materializes per platform (native menu chrome on \
                  desktop, top-bar overflow on the phones).",
        },
        Record {
            kind: 21,
            name: "context_attach",
            fields: &[f("widget", FieldTy::U64), f("item", FieldTy::U64)],
            payload: None,
            doc: "Attach a context catalog to a live widget.",
        },
        Record {
            kind: 22,
            name: "context_attach_node",
            fields: &[
                f("widget", FieldTy::U64),
                f("item", FieldTy::U64),
                f("path", FieldTy::Values),
            ],
            payload: None,
            doc: "Attach a context catalog to a stamped widget, carrying the \
                  anchor copy's key path — the noun every activation from \
                  this attachment stamps into its occurrence (the \
                  on_click_node encoding). One of these per stamped copy.",
        },
        Record {
            kind: 23,
            name: "set_menu_prop",
            fields: &[
                f("item", FieldTy::U64),
                f("prop", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("value", FieldTy::Value),
            ],
            payload: None,
            doc: "Set a menu property to an already-resolved value.",
        },
        Record {
            kind: 24,
            name: "present_file_dialog",
            fields: &[
                f("window", FieldTy::U64),
                f("dialog", FieldTy::U64),
                f("multiple", FieldTy::U32),
                f("content", FieldTy::U32),
                f("filters", FieldTy::Values),
            ],
            payload: None,
            doc: "Present the platform's real file picker over the window \
                  (SHOW_FILE_DIALOG, already validated by the core). The \
                  presentation answers with kaya_emit_file_dialog_result \
                  exactly once — the chosen files, or an EMPTY list for \
                  cancel.",
        },
        Record {
            kind: 25,
            name: "copy",
            fields: &[
                f("present", FieldTy::U32),
                f("file_count", FieldTy::U32),
                f("custom_count", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("reps", FieldTy::Values),
            ],
            payload: None,
            doc: "The tx record's twin, byte-identical in layout \
                  (one encoder writes both, so the canonical order \
                  cannot drift between the channels): put this clip on \
                  the system clipboard. THE VALUES ARRIVE IN PREFERENCE \
                  ORDER, descending richness, so a backend offers them \
                  in the order it reads them and needs no table of its \
                  own. Blob values are batch-local out-table handles \
                  here, resolved with kaya_blob_data like any other \
                  apply-side blob.\n\n\
                  FILES ARE STR LOCATORS ON THIS CHANNEL and I64 picked \
                  handles on the tx one — the single difference between \
                  the twins, and it is the difference between what a \
                  GUEST names (a capability it can open) and what a \
                  BACKEND needs (a file URL, a content:// URI, a path \
                  inside a DROPFILES struct). The core resolves it once, \
                  where the picked table lives. The bytes never move \
                  through kaya either way.",
        },
        Record {
            kind: 26,
            name: "read_clipboard",
            fields: &[
                f("request", FieldTy::U64),
                f("accepting", FieldTy::Value),
            ],
            payload: None,
            doc: "Read the clipboard and answer this request with at \
                  most one representation, through \
                  kaya_emit_clipboard_result (rust-native backends send \
                  ClipboardResult on their own sink). `accepting` is the \
                  accept list; the backend takes the FIRST match in \
                  descending richness, which is the same order copy \
                  writes, and custom ids lead. \
                  ANSWERING EMPTY IS ALWAYS CORRECT and is what a \
                  backend does when the platform declines — an iOS \
                  prompt the user refused, an unfocused Android or \
                  Wayland reader, an empty clipboard, or content in no \
                  accepted kind. Exactly one answer per request, always: \
                  the guest's handler retires on it.",
        },
        Record {
            kind: 27,
            name: "clear_undo",
            fields: &[f("window", FieldTy::U64)],
            payload: None,
            doc: "Reset the NATIVE undo history of whatever editable holds \
                  the keyboard focus in this window; do nothing if that is \
                  nothing (docs/undo-plan.md A1). TARGETLESS ON PURPOSE — \
                  the core does not know what is focused and by doctrine \
                  never will (there are no widget mirror reads), while \
                  every backend already asks itself exactly this question \
                  to compute role enablement. Per-platform spelling, one \
                  semantics: GTK's begin/end_irreversible_action bracket, \
                  WinUI's ClearUndoRedoHistory, Compose's \
                  undoState.clearHistory, AppKit's removeAllActions on the \
                  first responder's manager AFTER the value has reached \
                  AppKit.\n\n\
                  THE KEYSTONE OF THE LEDGER (docs/undo-plan.md §3): the \
                  core emits this when an undo GROUP commits, so \
                  everything left in a native stack is strictly newer than \
                  everything in the core's ledger. The episode was banked \
                  before the clear, so the clear costs no history — it \
                  costs GRANULARITY, and it is what makes \"ask the \
                  focused text first\" mean \"ask the most recent first\". \
                  The OTHER trigger — a programmatic write that CHANGES a \
                  field's text (D7, narrowed by A3) — rides no record: the \
                  backend is already standing at its set_prop/command arm \
                  with the widget in hand and the old text to compare \
                  against, which is a comparison the core cannot make.",
        },
        Record {
            kind: 28,
            name: "highlight_ranges",
            fields: &[
                f("widget_id", FieldTy::U64),
                f("count", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("ranges", FieldTy::Values),
            ],
            payload: None,
            doc: "The tx record's twin in layout, and NOT in unit: these \
                  offsets are already in THIS BACKEND'S NATIVE UNIT, \
                  converted by the core against the same text it validated \
                  them against (docs/ranges-units.md §7). UTF-16 code \
                  units on mac, iOS, Windows and Android; CODE POINTS on \
                  GTK. A backend does no Unicode arithmetic on this path and \
                  must not: the two interpreters are string-matched rather \
                  than compile-checked, and an off-by-one in one of them is \
                  invisible to every gate the compiler runs.\n\n\
                  THE LOWERING CONTRACT, one sentence for five backends: \
                  REPLACE the widget's decorated set with these ranges, and \
                  RECORD THE WIDGET'S TEXT AS IT IS AT THIS MOMENT. Paint \
                  the set only while the widget still holds that text; on \
                  the first edit of any kind, drop it. That compare is what \
                  makes D2's clear-on-edit structural rather than a message \
                  that can arrive late — and late is this milestone's \
                  measured hazard (range-probe-mac.md H2: SwiftUI's own \
                  text push landed 11ms after the app's write and destroyed \
                  everything declared before it). The invariant it buys, \
                  stated as the reader wants it: PAINTED OFFSETS WERE \
                  VALIDATED AGAINST THE TEXT THEY ARE PAINTED ON.\n\n\
                  WHAT TO PAINT WITH is per platform and is decided by what \
                  the platform's own ACCESSIBILITY layer publishes, because \
                  that is what a harness leg reads: a background colour on \
                  the text runs (NSTextStorage's .backgroundColor, a \
                  GtkTextTag, a SpanStyle, a CharacterFormat.BackColor). On \
                  macOS the alternatives were measured and rejected — \
                  TextKit 2 rendering attributes and NSTextHighlightStyle \
                  both render and are both INVISIBLE to accessibility, and \
                  TextKit 1 temporary attributes require reading \
                  `.layoutManager`, which silently and permanently \
                  downgrades the view (range-probe-mac.md §1).",
        },
        Record {
            kind: 29,
            name: "select_range",
            fields: &[
                f("widget_id", FieldTy::U64),
                f("start", FieldTy::U64),
                f("stop", FieldTy::U64),
            ],
            payload: None,
            doc: "Move the widget's selection, in the backend's native \
                  unit (see the highlight twin). REFUSE IT SILENTLY, under \
                  the reason `ime_composition`, while an input-method \
                  composition is active on that widget — the one thing on \
                  this channel a backend is expected NOT to do, and the \
                  only party that can know it (composition state is on no \
                  kaya channel).",
        },
        Record {
            kind: 30,
            name: "reveal_range",
            fields: &[
                f("widget_id", FieldTy::U64),
                f("start", FieldTy::U64),
                f("stop", FieldTy::U64),
            ],
            payload: None,
            doc: "Scroll the range into the widget's viewport, in the \
                  backend's native unit (see the highlight twin). Touches \
                  no selection and no composition.",
        },
        Record {
            kind: 31,
            name: "present_save_dialog",
            fields: &[
                f("window", FieldTy::U64),
                f("dialog", FieldTy::U64),
                f("suggested_name", FieldTy::Value),
                f("filters", FieldTy::Values),
            ],
            payload: None,
            doc: "Present the platform's real save dialog over the window \
                  (SHOW_SAVE_DIALOG, already validated by the core). The \
                  presentation answers with kaya_emit_save_dialog_result \
                  exactly once — ONE locator, or a null one for cancel. \
                  That entry is what makes the destination a destination: \
                  it registers a source whose open creates, so the two \
                  platforms that hand back a name for a file nobody has \
                  made behave like the two that hand back a document.",
        },
        Record {
            kind: 32,
            name: "set_brand",
            fields: &[
                f("seed", FieldTy::U32),
                f("light_fill", FieldTy::U32),
                f("light_on_fill", FieldTy::U32),
                f("light_standalone", FieldTy::U32),
                f("light_hover", FieldTy::U32),
                f("light_pressed", FieldTy::U32),
                f("dark_fill", FieldTy::U32),
                f("dark_on_fill", FieldTy::U32),
                f("dark_standalone", FieldTy::U32),
                f("dark_hover", FieldTy::U32),
                f("dark_pressed", FieldTy::U32),
            ],
            payload: None,
            doc: "The brand accent, DERIVED — eleven packed sRGB words \
                  (docs/styling-plan.md D1). Backends apply VALUES and \
                  re-derive nothing: fill is the accent as a background, \
                  on_fill its fixed foreground (chosen by the core's \
                  danger-band clamp so every platform's own foreground rule \
                  agrees with it), standalone is accent-colored text on a \
                  neutral surface (a different number than a fill — \
                  libadwaita's clamp verbatim), hover/pressed the \
                  interaction ramp. The SEED rides along for the one \
                  platform whose own documented derivation kaya defers to: \
                  Material builds its role scheme from the seed. Emitted \
                  once, before the first mount; a backend never sees a \
                  brand it must un-apply.",
        },
        Record {
            kind: 33,
            name: "set_typeface",
            fields: &[
                f("mask", FieldTy::U32),
                f("platform", FieldTy::U32),
                f("family", FieldTy::Value),
                f("platforms", FieldTy::Values),
                f("font", FieldTy::Value),
            ],
            payload: None,
            doc: "The brand typeface, as REQUESTED (docs/styling-plan.md D6, \
                  Slice 2b). The tx record's body verbatim — the default \
                  family, every per-platform pair, and the font blob when one \
                  was sent — because THE LOWERING IS WHAT RESOLVES IT: a \
                  backend picks its own row out of `platforms` (falling back \
                  to `family`), registers `font` with its platform's app-font \
                  API when present and prefers the family that registration \
                  named, then gates on the family being installed and applies \
                  it into its platform's own type ramp. The core resolves \
                  nothing here, which is the opposite of set_brand and for \
                  the reason Slice 2b gives: a colour is a number every \
                  platform means the same way, a family name is a lookup only \
                  the platform can do.\n\n\
                  `platform` IS THE ONE WORD THE CORE FILLS: the tag of the \
                  platform this core was compiled for, so a lowering asks \
                  \"is this row mine?\" without carrying a copy of the \
                  vocabulary. The two INTERPRETER backends are not Rust and \
                  cannot read the spec's constants, and a private copy in \
                  Swift and another in Kotlin is the CLIP_* mirror trap — a \
                  drifted value picking the wrong row with nothing pinning \
                  either side. The core may answer this where a BINDING may \
                  not: a guest cannot tell (the JVM says \"Linux\" on \
                  Android) while this crate is compiled once per target.\n\n\
                  Emitted once, before the first mount's ops, by the root's \
                  set-once arm — a backend never sees a typeface it must \
                  un-apply.",
        },
        Record {
            kind: 34,
            name: "set_app_identity",
            fields: &[
                f("mask", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("name", FieldTy::Value),
                f("icon", FieldTy::Value),
            ],
            payload: None,
            doc: "The app's identity, as DECLARED (docs/app-identity-plan.md). \
                  The tx record's body verbatim — the core resolves nothing \
                  here, the typeface's rule and for its reason: whether a blob \
                  is an image, and what picture it holds, is a question only \
                  the platform's own decoder can answer.\n\n\
                  EACH BACKEND ROUTES IT ITSELF, and the routes are not alike: \
                  the Windows one is TWO sinks from one declaration (the \
                  window's icon, which the system caption, the taskbar and \
                  alt-tab all read, and the XAML TitleBar's IconSource, which \
                  repairs what a custom caption takes away from the first); \
                  macOS hands the picture to the Dock under the regular \
                  activation policy declaring an identity implies; GTK decodes \
                  to textures and hands them to the toplevel. What a person \
                  sees is one mark on every platform.\n\n\
                  Emitted once, before the first mount's ops, by the root's \
                  set-once arm — a backend never sees an identity it must \
                  un-apply.",
        },
        Record {
            kind: 35,
            name: "set_column_headers",
            fields: &[
                f("widget_id", FieldTy::U64),
                f("sorted", FieldTy::U32),
                f("direction", FieldTy::U32),
                f("count", FieldTy::U32),
                f("tag_len", FieldTy::U32),
                f("titles", FieldTy::Values),
            ],
            payload: None,
            doc: "The tx record's body with the target resolved to the live \
                  container's widget id (a nested For's declaration reaches \
                  each stamped copy through the ordinary template replay), \
                  plus `tag_len` bytes of core-minted SORT TAG after the \
                  titles — the click-tag mechanism (create's convention): a \
                  header click hands the tag to kaya_emit_sort_requested \
                  verbatim with the column index, because a stamped copy's \
                  identity is a node id plus key path no backend can \
                  compute. The backend that has the idiom and a regular \
                  size class presents the container as a table — native \
                  headers, platform-managed resize, the indicator on \
                  `sorted` — and the one that does not synthesizes a header \
                  row above the stack or, on compact, shows none: \
                  presentation degrades, the declaration does not \
                  (docs/tables-plan.md). Nothing here reorders anything.",
        },
        Record {
            kind: 36,
            name: "set_drawing",
            fields: &[
                f("widget_id", FieldTy::U64),
                f("width", FieldTy::U32),
                f("height", FieldTy::U32),
                f("scale", FieldTy::Value),
                f("pixels", FieldTy::Value),
                f("nat_w", FieldTy::Value),
                f("nat_h", FieldTy::Value),
            ],
            payload: None,
            doc: "THE RASTER, not the ops (docs/canvas-plan.md §1.1): \
                  `pixels` is a blob of `width` x `height` PREMULTIPLIED \
                  RGBA8 device pixels — tiny-skia's Pixmap layout — and \
                  `scale` is the display scale they were drawn at, so the \
                  logical size is width/scale by height/scale. The backend's \
                  arm is the raw-pixel sibling of its Image arm; it \
                  interprets no op and owns no drawing API (§8).\n\n\
                  RE-EMITTED WHENEVER THE RASTER CHANGES: a new declaration, \
                  a scale report, or an appearance flip. A width or height of \
                  0 means the drawing is declared and empty — the node stays \
                  present with no picture, never absent \
                  (tools/check-empty-child.py's rule).\n\n\
                  `nat_w`/`nat_h` are the canvas's NATURAL SIZE in points, \
                  the viewbox it was first declared at (every binding \
                  declares a canvas at its viewbox, empty), whatever size it \
                  is drawn at now: a backend measures an unclaimed axis from \
                  it, so a canvas squeezed and redrawn small comes back to its \
                  viewbox when the room does.",
        },
        Record {
            kind: 37,
            name: "fold",
            fields: &[f("child", FieldTy::U64), f("table", FieldTy::U64)],
            payload: None,
            doc: "THE STACKED FOLD (docs/adaptive-layout-plan.md D7): render \
                  `child` inside the viewport of the grown table `table` as \
                  scroll-away content above row 0, in sibling order; `table` \
                  0 restores the child to its structural parent's layout. \
                  APPLY-ONLY AND DERIVED: no guest spells this — the core \
                  computes it from a `stack_when` row's own shape when the \
                  breakpoint crosses, which is why it is a record here and \
                  not a prop (a PROPS entry generates a guest setter in \
                  every binding). The tree does not change: the child keeps \
                  its parent, its id and its addressing; only where it \
                  RENDERS moves, exactly as the axis prop moves arrangement \
                  without moving identity.",
        },
        Record {
            kind: 38,
            name: "set_drag_source",
            fields: &[
                f("widget_id", FieldTy::U64),
                f("present", FieldTy::U32),
                f("file_count", FieldTy::U32),
                f("custom_count", FieldTy::U32),
                f("operations", FieldTy::U32),
                f("tag_len", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("reps", FieldTy::Values),
            ],
            payload: None,
            doc: "The tx record's twin with the target resolved to a live \
                  widget id, files as Str locators the way the copy twin \
                  carries them, and the widget's identity TAG riding after \
                  the values, 8-aligned (set_column_headers' shape): the \
                  backend installs the platform's drag source over this \
                  payload and hands the tag to kaya_emit_drag_ended verbatim \
                  when the session ends.",
        },
        Record {
            kind: 39,
            name: "set_drop_target",
            fields: &[
                f("widget_id", FieldTy::U64),
                f("operations", FieldTy::U32),
                f("tag_len", FieldTy::U32),
            ],
            payload: None,
            doc: "The tx record's twin: the backend registers the widget as a \
                  platform drop destination and asks the core, at every hover \
                  and at the drop, through kaya_drag_verdict — it decides \
                  nothing itself. The identity tag rides after the header, \
                  8-aligned, and goes to kaya_emit_dropped verbatim.",
        },
        Record {
            kind: 40,
            name: "set_reorderable",
            fields: &[
                f("widget_id", FieldTy::U64),
                f("enabled", FieldTy::U32),
                f("tag_len", FieldTy::U32),
            ],
            payload: None,
            doc: "Rows of this live For container become drag sources and \
                  destinations within the collection, in the platform's own \
                  reorder idiom (docs/dnd-plan.md D8). The container's \
                  identity tag rides after the header, 8-aligned, and is the \
                  identity of every landing the backend reports through \
                  kaya_emit_dropped: the moved row's key rides as the clip's \
                  custom representation under the kaya-private id, the row it \
                  landed on as the anchor (its own create tag — every stamped \
                  copy carries one), and the model does not move until the \
                  app's collection_move.",
        },
        Record {
            kind: 43,
            name: "set_rich_text",
            fields: &[
                f("widget_id", FieldTy::U64),
                f("count", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("runs", FieldTy::Values),
            ],
            payload: Some(PropKind::Str),
            doc: "The tx record's twin in layout, and NOT in unit: the run \
                  offsets are already in THIS BACKEND'S NATIVE UNIT, converted \
                  by the core against the text it validated them against \
                  (docs/ranges-units.md §7), exactly as highlight_ranges' \
                  are. REPLACE the widget's whole attributed content with this \
                  text and these runs; the backend does no Unicode arithmetic \
                  and derives no attribute of its own. `block` runs are the \
                  paragraph layer and are DRAWN (a heading's size and weight, \
                  a quote's indent and rule, a code block's face and ground) \
                  with nothing added to the text, so the bytes an app and a \
                  backend count are the same bytes.",
        },
        Record {
            kind: 44,
            name: "apply_edit",
            fields: &[
                f("widget_id", FieldTy::U64),
                f("start", FieldTy::U64),
                f("stop", FieldTy::U64),
                f("sel_start", FieldTy::U64),
                f("sel_stop", FieldTy::U64),
                f("count", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("runs", FieldTy::Values),
            ],
            payload: Some(PropKind::Str),
            doc: "One edit into the widget's content, native units: replace \
                  `start..end` with the payload text carrying `runs` (offsets \
                  RELATIVE to that text), then put the selection at \
                  `sel_start..sel_end`. THE CORE COMPUTED THE SELECTION — \
                  R5's transform against the selection it last heard of — so \
                  the backend sets it rather than reasoning about it \
                  (docs/rich-text-plan.md R5). The core also holds the edit \
                  back while an input-method composition is live, so a \
                  backend that receives one may apply it.",
        },
        Record {
            kind: 45,
            name: "format_text",
            fields: &[
                f("widget_id", FieldTy::U64),
                f("removed", FieldTy::U32),
                f("ranged", FieldTy::U32),
                f("start", FieldTy::U64),
                f("stop", FieldTy::U64),
                f("attr", FieldTy::Values),
            ],
            payload: None,
            doc: "The tx record with the range in the backend's NATIVE unit: \
                  `ranged` 0 applies `attr` to the widget's own selection (or \
                  arms its typing attributes when the selection is collapsed) \
                  and reports the range through kaya_text_formatted in bytes, \
                  as a user's own act would; `ranged` 1 applies it over \
                  `start..stop` without touching the selection and reports \
                  NOTHING — the core moved its mirror before sending this.",
        },
        Record {
            kind: 46,
            name: "present_sheet",
            fields: &[f("parent", FieldTy::U64), f("sheet", FieldTy::U64)],
            payload: None,
            doc: "Materialize a sheet over the parent surface, hidden until a \
                  mount presents it.",
        },
        Record {
            kind: 47,
            name: "dismiss_sheet",
            fields: &[f("sheet", FieldTy::U64)],
            payload: None,
            doc: "Dismiss the sheet and release its views, child sheets first; \
                  a programmatic dismissal echoes nothing.",
        },
        Record {
            kind: 48,
            name: "set_sheet_prop",
            fields: &[
                f("sheet", FieldTy::U64),
                f("prop", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("value", FieldTy::Value),
            ],
            payload: None,
            doc: "Set a sheet property to an already-resolved value.",
        },
        Record {
            kind: 49,
            name: "scroll_to_row",
            fields: &[
                f("widget_id", FieldTy::U64),
                f("copy", FieldTy::U64),
                f("index", FieldTy::U32),
                f("reserved", FieldTy::U32),
            ],
            payload: None,
            doc: "Scroll the For in `widget_id` to the row the core resolved: \
                  `index` is its place in the collection's current order (a \
                  windowed tier parks its band there) and `copy` is the id of \
                  the realized copy's root widget, or 0 when the row is not \
                  realized (a realized tier scrolls that widget's top to the \
                  viewport's top). Instant, never animated (S6); held until \
                  the container has laid out (S4).",
        },
        Record {
            kind: 50,
            name: "set_badge",
            fields: &[f("count", FieldTy::U32), f("reserved", FieldTy::U32)],
            payload: None,
            doc: "Show `count` on the app's icon through the platform's own \
                  route, 0 clearing it (docs/app-badge-plan.md §2).",
        },
        Record {
            kind: 51,
            name: "create_player",
            fields: &[f("player", FieldTy::U64)],
            payload: None,
            doc: "Make a platform player for `player`, idle (docs/media-plan.md §2).",
        },
        Record {
            kind: 52,
            name: "set_player_prop",
            fields: &[
                f("player", FieldTy::U64),
                f("prop", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("value", FieldTy::Value),
            ],
            payload: None,
            doc: "One player property's resolved value: `source` arrives as a \
                  URL string (file:// for a local file the core found, \
                  http(s) as written, a picked file's own platform reference \
                  where it has no path — a content:// URI, an iOS file URL \
                  — empty for none), the rest as written.",
        },
        Record {
            kind: 53,
            name: "player_command",
            fields: &[
                f("player", FieldTy::U64),
                f("command", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("at_ms", FieldTy::U64),
            ],
            payload: None,
            doc: "play, pause, or seek to `at_ms` on the platform player.",
        },
        Record {
            kind: 54,
            name: "release_player",
            fields: &[f("player", FieldTy::U64)],
            payload: None,
            doc: "Stop the platform player and drop it.",
        },
        Record {
            kind: 55,
            name: "set_video_player",
            fields: &[f("widget_id", FieldTy::U64), f("player", FieldTy::U64)],
            payload: None,
            doc: "The video view `widget_id` shows `player` (0: none).",
        },
        Record {
            kind: 56,
            name: "set_session",
            fields: &[
                f("player", FieldTy::U64),
                f("offered", FieldTy::U32),
                f("playback_state", FieldTy::U32),
                f("title", FieldTy::Value),
                f("artist", FieldTy::Value),
                f("album", FieldTy::Value),
                f("artwork", FieldTy::Value),
            ],
            payload: None,
            doc: "The session as the system sees it: `offered` is the mask of \
                  actions the CORE decided the system may send (the app's own \
                  handlers plus the attached player's defaults), `artwork` \
                  resolved to a file:// URL or empty, or the app's bytes as \
                  a Blob. The backend publishes \
                  it and follows the attached player's state \
                  (docs/media-plan.md §5).",
        },
        Record {
            kind: 57,
            name: "select_track",
            fields: &[
                f("player", FieldTy::U64),
                f("kind", FieldTy::U32),
                f("index", FieldTy::U32),
            ],
            payload: None,
            doc: "Select the platform's own track: `index` counts from 1 in \
                  the listing the backend last reported through \
                  kaya_player_tracks, 0 turning its captions off. A sidecar \
                  caption track is the core's and never arrives here; \
                  selecting it arrives as caption 0 and a caption_times.",
        },
        Record {
            kind: 58,
            name: "caption_times",
            fields: &[f("player", FieldTy::U64), f("times", FieldTy::Values)],
            payload: None,
            doc: "The player's kaya-drawn captions (a sidecar file's, \
                  docs/media-plan.md §3): every cue's start and end in ms as \
                  I64 values, ascending, empty for none. The backend asks \
                  kaya_caption_at at each of these times on its own clock, \
                  and after every seek and load, and draws the text it is \
                  answered over each video view showing the player.",
        },
        Record {
            kind: 59,
            name: "open_reader",
            fields: &[f("reader", FieldTy::U64), f("url", FieldTy::Value)],
            payload: None,
            doc: "Make a platform reader on `url`, resolved as a player's \
                  source is (docs/media-plan.md §8 ruling 4). Its reads report \
                  through kaya_reader_frame, kaya_reader_pcm, \
                  kaya_reader_finished and kaya_reader_failed.",
        },
        Record {
            kind: 60,
            name: "read_frames",
            fields: &[
                f("reader", FieldTy::U64),
                f("read", FieldTy::U64),
                f("accuracy", FieldTy::U32),
                f("max_width", FieldTy::U32),
                f("max_height", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("times", FieldTy::Values),
            ],
            payload: None,
            doc: "Extract one picture per time, I64 ms, answering each through \
                  kaya_reader_frame by its index as premultiplied RGBA8.",
        },
        Record {
            kind: 61,
            name: "read_peaks",
            fields: &[f("reader", FieldTy::U64), f("read", FieldTy::U64)],
            payload: None,
            doc: "Decode the first audio track to float PCM at its own channel \
                  count, handing it over through kaya_reader_pcm, then \
                  kaya_reader_finished; the core reduces it.",
        },
        Record {
            kind: 62,
            name: "cancel_read",
            fields: &[f("reader", FieldTy::U64), f("read", FieldTy::U64)],
            payload: None,
            doc: "Stop the read: the core has already answered it cancelled \
                  and drops whatever arrives for it after this.",
        },
        Record {
            kind: 63,
            name: "close_reader",
            fields: &[f("reader", FieldTy::U64)],
            payload: None,
            doc: "Stop any read and drop the platform reader.",
        },
        Record {
            kind: 64,
            name: "create_capture",
            fields: &[f("capture", FieldTy::U64)],
            payload: None,
            doc: "Make a platform capture for `capture`, idle, no device \
                  (docs/capture-plan.md §2).",
        },
        Record {
            kind: 65,
            name: "set_capture_prop",
            fields: &[
                f("capture", FieldTy::U64),
                f("prop", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("value", FieldTy::Value),
            ],
            payload: None,
            doc: "One capture property as written (CAPTURE_PROPS).",
        },
        Record {
            kind: 66,
            name: "capture_command",
            fields: &[f("capture", FieldTy::U64), f("command", FieldTy::U32), f("reserved", FieldTy::U32)],
            payload: None,
            doc: "start or stop the platform capture; its states report \
                  through kaya_capture_state, its frames through \
                  kaya_capture_frame and its samples through \
                  kaya_capture_samples.",
        },
        Record {
            kind: 67,
            name: "release_capture",
            fields: &[f("capture", FieldTy::U64)],
            payload: None,
            doc: "Stop the platform capture, close its devices and drop it.",
        },
        Record {
            kind: 68,
            name: "request_permission",
            fields: &[f("kind", FieldTy::U32), f("reserved", FieldTy::U32)],
            payload: None,
            doc: "Ask the platform for a CAPTURE_KIND's permission; the answer \
                  reports through kaya_capture_permission.",
        },
        Record {
            kind: 69,
            name: "watch_capture_devices",
            fields: &[f("on", FieldTy::U32), f("reserved", FieldTy::U32)],
            payload: None,
            doc: "1: report the device list through kaya_capture_devices_* \
                  now and on every change; 0: stop.",
        },
        Record {
            kind: 70,
            name: "set_video_capture",
            fields: &[f("widget_id", FieldTy::U64), f("capture", FieldTy::U64)],
            payload: None,
            doc: "The video view `widget_id` previews `capture` (0: none), \
                  mirrored for a front or desktop camera (docs/capture-plan.md \
                  §2 rule 4).",
        },
        Record {
            kind: 71,
            name: "present_toast",
            fields: &[
                f("window", FieldTy::U64),
                f("toast", FieldTy::U64),
                f("duration", FieldTy::U32),
                f("action", FieldTy::U32),
                f("text", FieldTy::Value),
                f("action_label", FieldTy::Value),
            ],
            payload: None,
            doc: "Show the validated toast in `window`, REPLACING whatever toast \
                  that window shows (the core has already answered the old one). \
                  The arm starts the duration's timer once the toast is on \
                  screen, reports a press of the action through \
                  kaya_toast_action and every other way it goes through \
                  kaya_emit_toast_result with `closed`.",
        },
        Record {
            kind: 72,
            name: "withdraw_toast",
            fields: &[f("window", FieldTy::U64), f("toast", FieldTy::U64)],
            payload: None,
            doc: "Take the toast off screen if it is still the one shown; the \
                  core has retired it, so the arm reports nothing.",
        },
        Record {
            kind: 73,
            name: "attach_dock",
            fields: &[f("window", FieldTy::U64), f("dock", FieldTy::U64)],
            payload: None,
            doc: "The window's dock surface (docs/styling-pass-plan.md Y8); \
                  its root arrives by `mount` like any surface's.",
        },
        Record {
            kind: 74,
            name: "set_dock_player",
            fields: &[f("dock", FieldTy::U64), f("player", FieldTy::U64)],
            payload: None,
            doc: "The dock `dock` shows `player` (0: none; \
                  docs/media-player-plan.md M17).",
        },
        Record {
            kind: 75,
            name: "context_label_node",
            fields: &[
                f("widget", FieldTy::U64),
                f("item", FieldTy::U64),
                f("label", FieldTy::Value),
            ],
            payload: None,
            doc: "The stamped copy `widget`'s context menu shows `item` as \
                  `label` (a string), in place of the item's own label; sent \
                  after the copy's context_attach_node and again whenever \
                  the row's field changes.",
        },
        Record {
            kind: 76,
            name: "list_font_families",
            fields: &[],
            payload: None,
            doc: "Enumerate the installed font families and answer through \
                  kaya_font_families (docs/code-surface-plan.md M3).",
        },
        Record {
            kind: 77,
            name: "add_document",
            fields: &[f("window", FieldTy::U64), f("document", FieldTy::U64)],
            payload: None,
            doc: "Add a document to the window's active strip, its root hidden \
                  until a mount fills it; the first added becomes active.",
        },
        Record {
            kind: 78,
            name: "select_document",
            fields: &[f("window", FieldTy::U64), f("document", FieldTy::U64)],
            payload: None,
            doc: "Make the document active; echoes nothing.",
        },
        Record {
            kind: 79,
            name: "close_document",
            fields: &[f("window", FieldTy::U64), f("document", FieldTy::U64)],
            payload: None,
            doc: "Close the document and release its views; echoes nothing. A \
                  native window left with none closes.",
        },
        Record {
            kind: 80,
            name: "set_document_prop",
            fields: &[
                f("document", FieldTy::U64),
                f("prop", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("value", FieldTy::Value),
            ],
            payload: None,
            doc: "Set a document property to an already-resolved value.",
        },
        Record {
            kind: 81,
            name: "add_region",
            fields: &[
                f("window", FieldTy::U64),
                f("region", FieldTy::U64),
                f("edge", FieldTy::U32),
                f("reserved", FieldTy::U32),
            ],
            payload: None,
            doc: "Declare a shared region at an edge of the window, hidden \
                  until a mount fills it; one instance per strip.",
        },
        Record {
            kind: 82,
            name: "present_font_dialog",
            fields: &[
                f("window", FieldTy::U64),
                f("dialog", FieldTy::U64),
                f("code_only", FieldTy::U32),
                f("faces", FieldTy::U32),
                f("weight", FieldTy::U32),
                f("italic", FieldTy::U32),
                f("width", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("family", FieldTy::Value),
            ],
            payload: None,
            doc: "Present the font picker over the window (SHOW_FONT_DIALOG, \
                  already validated by the core, `weight` and `width` \
                  resolved to 400 and 5 when unset). The presentation \
                  answers with kaya_emit_font_dialog_result exactly once: \
                  the chosen family and face, or an EMPTY family for cancel.",
        },
        Record {
            kind: 83,
            name: "list_font_faces",
            fields: &[f("family", FieldTy::Value)],
            payload: None,
            doc: "Enumerate one family's faces and answer through \
                  kaya_font_faces (docs/font-picker-plan.md §4.4).",
        },
        Record {
            kind: 84,
            name: "create_voice",
            fields: &[f("voice", FieldTy::U64)],
            payload: None,
            doc: "Open a platform voice output for `voice` on the voice path \
                  the platform's captures use, pulling its samples through \
                  kaya_voice_pull and reporting its route through \
                  kaya_voice_route (docs/capture-plan.md §5).",
        },
        Record {
            kind: 85,
            name: "release_voice",
            fields: &[f("voice", FieldTy::U64)],
            payload: None,
            doc: "Stop the platform voice output and drop it.",
        },
        Record {
            kind: 86,
            name: "register_typeface",
            fields: &[f("font", FieldTy::Value)],
            payload: None,
            doc: "The tx record's font, verbatim: the backend hands the bytes to \
                  its platform's app-font API and adds the family they carry to \
                  what `family` resolves and to the family lists it answers.",
        },
    ],
    occurrence: &[
        Record {
            kind: 1,
            name: "button_clicked",
            fields: &[
                f("id", FieldTy::U64),
                f("path_len", FieldTy::U32),
                f("reserved", FieldTy::U32),
            ],
            payload: None,
            doc: "path_len key values follow. path_len 0: id is a widget id. \
                  Otherwise: id is a template node id and the values are the \
                  copy's key path, outermost first.",
        },
        Record {
            kind: 2,
            name: "text_changed",
            fields: &[
                f("id", FieldTy::U64),
                f("path_len", FieldTy::U32),
                f("reserved", FieldTy::U32),
            ],
            payload: Some(PropKind::Str),
            doc: "path_len key values follow, then the entry's new text as \
                  one value. Identity reads as in button_clicked. The widget \
                  owns its text; the app folds these into its own model. \
                  USER edits and commands (clear acts like the user) emit; \
                  a property write is configuration and never echoes.",
        },
        Record {
            kind: 3,
            name: "toggled",
            fields: &[
                f("id", FieldTy::U64),
                f("path_len", FieldTy::U32),
                f("reserved", FieldTy::U32),
            ],
            payload: Some(PropKind::Bool),
            doc: "path_len key values follow, then the checkbox's new state \
                  as one Bool value, or a secure field's new revealed state \
                  when the user flipped its own toggle (docs/reveal-plan.md \
                  V2), or an expander's new expanded state when the user \
                  activated its header (docs/expander-plan.md K4). Same shape, ownership, and user-only-emits stance as \
                  text_changed.",
        },
        Record {
            kind: 4,
            name: "value_changed",
            fields: &[
                f("id", FieldTy::U64),
                f("path_len", FieldTy::U32),
                f("reserved", FieldTy::U32),
            ],
            payload: Some(PropKind::F64),
            doc: "path_len key values follow, then the widget's new value as \
                  one F64 value: the slider's position, or the select's new \
                  selected index (integral, 0-based; the radio group and \
                  the segmented control are the same contract in their \
                  own presentations). One \
                  occurrence per USER change (programmatic writes never \
                  echo — without that, a handler writing back a different \
                  value would ping-pong forever); same ownership stance.",
        },
        Record {
            kind: 5,
            name: "close_requested",
            fields: &[f("window_id", FieldTy::U64)],
            payload: None,
            doc: "The user asked a veto_close window to close. Nothing has \
                  closed; the app answers with destroy_window if it agrees. \
                  No response is required and there are no correlation ids \
                  — the request/confirm veto class (see DESIGN.md).",
        },
        Record {
            kind: 6,
            name: "window_closed",
            fields: &[f("window_id", FieldTy::U64)],
            payload: None,
            doc: "A non-veto auxiliary window was closed by its chrome. \
                  Informational and post-fact: the native window is gone \
                  and the core has already pruned its tree.",
        },
        Record {
            kind: 7,
            name: "alert_result",
            fields: &[
                f("alert", FieldTy::U64),
                f("choice", FieldTy::U32),
                f("reserved", FieldTy::U32),
            ],
            payload: None,
            doc: "The alert's one answer: choice is an ALERT_CHOICE value — \
                  an action index (0 or 1), or `cancel` for every \
                  platform-native dismissal (Esc, back, outside tap, the \
                  cancel button itself). The alert id retires here; the \
                  dialog is already gone when this fires.",
        },
        Record {
            kind: 8,
            name: "entry_popped",
            fields: &[f("entry", FieldTy::U64)],
            payload: None,
            doc: "The user's back affordance popped an entry natively \
                  (predictive back, swipe-back, the desktop back button) \
                  — informational and post-fact, the window_closed \
                  precedent; the core's stack has already reconciled. A \
                  programmatic pop_entry does not echo here: its caller \
                  already knows.",
        },
        Record {
            kind: 9,
            name: "back_requested",
            fields: &[f("entry", FieldTy::U64)],
            payload: None,
            doc: "The user drove the back affordance on an entry whose \
                  intercept_back is armed. Nothing has popped; the app \
                  answers with pop_entry if it agrees — the veto class, \
                  the close_requested precedent.",
        },
        Record {
            kind: 10,
            name: "section_selected",
            fields: &[f("window", FieldTy::U64), f("section", FieldTy::U64)],
            payload: None,
            doc: "The user switched sections through the platform's own \
                  switcher (tab bar, toolbar tabs, NavigationView, stack \
                  switcher). Only the user's act emits — a programmatic \
                  select_section is configuration and stays silent (the \
                  echo doctrine). Informational and post-fact: the \
                  selection has already changed on screen.",
        },
        Record {
            kind: 11,
            name: "menu_activated",
            fields: &[
                f("id", FieldTy::U64),
                f("path_len", FieldTy::U32),
                f("reserved", FieldTy::U32),
            ],
            payload: None,
            doc: "An action fired — clicked OR invoked through its shortcut: \
                  ONE occurrence, one dispatch path. path_len 0: id is the \
                  menu item id (a bar or live-widget context action). \
                  Otherwise id is the item id and the values are the anchor \
                  copy's key path, outermost first (the on_click_node \
                  encoding — the keys are the noun).",
        },
        Record {
            kind: 12,
            name: "menu_toggled",
            fields: &[
                f("id", FieldTy::U64),
                f("path_len", FieldTy::U32),
                f("reserved", FieldTy::U32),
            ],
            payload: Some(PropKind::Bool),
            doc: "path_len key values follow, then the toggle's new state as \
                  one Bool value. Identity reads as in menu_activated. The \
                  Checkbox contract: user activation emits; a programmatic \
                  checked write is configuration and never echoes.",
        },
        Record {
            kind: 13,
            name: "menu_value_changed",
            fields: &[
                f("id", FieldTy::U64),
                f("path_len", FieldTy::U32),
                f("reserved", FieldTy::U32),
            ],
            payload: Some(PropKind::F64),
            doc: "path_len key values follow, then the radio group's new \
                  selected option index as one F64 value (integral, 0-based; \
                  the Choice contract, the select's precedent). id is the \
                  group. User picks only emit; a programmatic value write \
                  never echoes.",
        },
        Record {
            kind: 14,
            name: "file_dialog_result",
            fields: &[
                f("dialog", FieldTy::U64),
                f("count", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("files", FieldTy::Values),
            ],
            payload: None,
            doc: "The picker's one answer: `count` files, each three \
                  consecutive values in `files` — an I64 handle, a Str \
                  display name, and a Str `local_path`. THE GROUPING IS \
                  THE ENCODING: Values already carries \"an entry's \
                  record\", so N files ride one flat list read in threes \
                  rather than needing a repeated-record field type. \
                  CANCEL IS COUNT ZERO, faithfully — no platform can \
                  confirm an empty selection, so the empty list needs no \
                  sentinel (contrast alert_choice, where dismissal is not \
                  an action index). `local_path` is a RE-OPENABLE NAME, \
                  empty unless re-opening it actually works — measured \
                  EPERM on iOS once the security scope drops, so it is \
                  empty on both phones. The handle is redeemed with \
                  kaya_open_picked; the dialog id retires here.",
        },
        Record {
            kind: 15,
            name: "clipboard_result",
            fields: &[
                f("request", FieldTy::U64),
                f("clip", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("value", FieldTy::Values),
            ],
            payload: None,
            doc: "The privileged read's one answer. `clip` is a SINGLE \
                  member of the clip enum and not a mask — the request \
                  said which representations it could use, and exactly \
                  one is ever materialised, so the answer names which \
                  one arrived. `value` carries it: a Str for text and \
                  html, a Blob for image and custom, an I64 handle per \
                  file. EMPTY IS THE UNIVERSAL NO, with `clip` zero: it \
                  covers a denied prompt on iOS, an unfocused reader on \
                  Android or Wayland, an empty clipboard, and content in \
                  no representation this request accepted. The guest \
                  cannot tell those apart and should not try — the \
                  platforms deliberately refuse to say which, and a \
                  binding that invented a distinction would be inventing \
                  it.",
        },
        Record {
            kind: 16,
            name: "pasted",
            fields: &[
                f("id", FieldTy::U64),
                f("path_len", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("clip", FieldTy::U32),
                f("clip_reserved", FieldTy::U32),
                f("value", FieldTy::Values),
            ],
            payload: None,
            doc: "Content arriving at a widget because the USER pasted, \
                  which is the path an editor actually takes. The same \
                  one-representation answer the privileged read gives, \
                  reaching the widget that declared it accepts that kind \
                  — so a guest matches one shape whether it asked or was \
                  told, and only the trigger differs.\n\n\
                  COSTS NOTHING ON ANY PLATFORM, unlike the read: it is \
                  a user gesture, so iOS raises no prompt and the \
                  focus rules are satisfied by construction. An editor \
                  that reaches for the read instead pays a permission \
                  prompt for content this delivers free.\n\n\
                  IDENTITY READS AS IN button_clicked, and the identity \
                  tag is byte-identical to one: path_len key values \
                  follow the header (path_len 0 meaning `id` is a widget \
                  id), and `clip` sits AFTER them, the way text_changed's \
                  payload does. A paste onto a stamped row is the same \
                  event as a paste onto a live one, exactly as a click \
                  is. Drag and drop \
                  lands here too when it comes: Android built \
                  onReceiveContent as ONE api for paste, drop and \
                  autofill, and Wayland uses one data offer for both.",
        },
        Record {
            kind: 17,
            name: "undone",
            fields: &[
                f("window", FieldTy::U64),
                f("signals", FieldTy::U32),
                f("texts", FieldTy::U32),
                f("entries", FieldTy::U32),
                f("orders", FieldTy::U32),
                f("label", FieldTy::Value),
                f("delta", FieldTy::Values),
            ],
            payload: None,
            doc: "kaya routed an undo, and this is what the CORE put back \
                  (docs/undo-plan.md D5). `label` is the group's authored \
                  name, or EMPTY for a typing episode — kaya invents no \
                  user-facing strings, and \"Undo Typing\" is an Apple \
                  convention scene strings do not carry.\n\n\
                  APPLYING AN INVERSE EMITS NOTHING ELSE. It is \
                  programmatic by construction, so the echo doctrine \
                  covers it — no text_changed for the text this restores, \
                  no value_changed for the signals, no section_selected. \
                  That is exactly why the payload is fat: this record is \
                  the ONLY thing the app hears, so the eight bindings \
                  update their mirrors from it the way they already \
                  journal a rollback, and mirror drift across eight \
                  languages has ONE source instead of eight \
                  reimplementations.\n\n\
                  A STATEMENT OF THE RESTORED STATE, NOT A REPLAY OF OPS. \
                  The reader does not re-derive anything: every group says \
                  what a thing now IS, so applying the payload twice is \
                  the same as applying it once. `delta` is one flat list \
                  read as FOUR RUNS in this order — the \
                  grouping-is-the-encoding shape file_dialog_result uses, \
                  with the counts in the fixed head the way copy carries \
                  them:\n\n\
                  1. `signals` PAIRS: I64 signal id, then its restored \
                  value.\n\
                  2. `texts` GROUPS, arity-first like the two below: I64 \
                  size, I64 id, I64 path_len, path_len instance-path key \
                  values, then the restored Str. IDENTITY READS AS IN \
                  button_clicked and text_changed: path_len 0 means `id` is \
                  a live widget id, and a non-empty path means `id` is the \
                  TEMPLATE NODE of a stamped copy addressed by that key \
                  path — the same identity the edit arrived under, so an \
                  app folds the restore into the model its own occurrence \
                  handler fills. A coarse episode restore is a \
                  programmatic write, so nothing else would ever tell an \
                  app that folds text_changed into its model. THE GROUP \
                  SHAPE IS NECESSARY RATHER THAN TIDY: this run was fixed \
                  arity pairs, which had nowhere to put a path, so a \
                  collection row's typing could not be named here and was \
                  not banked at all (docs/undo-plan.md §3b; RULED \
                  2026-08-06).\n\
                  3. `entries` GROUPS, each ARITY-FIRST so a reader needs \
                  no schema: I64 size (values in this group, including the \
                  size itself), I64 collection, I64 flags (bit 0 = the \
                  entry EXISTS; clear means it is gone), I64 variant, I64 \
                  path_len, path_len instance-path key values, the entry's \
                  key value, then the record's fields — size says how \
                  many, and an absent entry carries none.\n\
                  4. `orders` GROUPS, arity-first likewise: I64 size, I64 \
                  collection, I64 path_len, path_len path key values, then \
                  the instance's keys IN ORDER. Present only for \
                  instances whose order the step changed, because \
                  position is the one thing per-entry statements cannot \
                  carry — and an insert or a remove CHANGES the order \
                  (every key after it moves), so those emit one too; \
                  move-only is a misreading this sentence has already \
                  cost one binding author.",
        },
        Record {
            kind: 18,
            name: "redone",
            fields: &[
                f("window", FieldTy::U64),
                f("signals", FieldTy::U32),
                f("texts", FieldTy::U32),
                f("entries", FieldTy::U32),
                f("orders", FieldTy::U32),
                f("label", FieldTy::Value),
                f("delta", FieldTy::Values),
            ],
            payload: None,
            doc: "The undone record's twin, byte-identical in layout (one \
                  encoder writes both, so the two directions cannot \
                  drift): kaya routed a redo, and this is the state the \
                  core put back. Symmetric in every respect — same silence \
                  from the echo doctrine, same four runs, same \
                  statement-not-replay reading. A redo of a group restores \
                  the values that group wrote; a redo of a banked typing \
                  episode restores its after-image. Only the FRONTIER \
                  episode redoes natively, and that one does not come \
                  through here: it is the platform's own stack moving, \
                  which emits its ordinary text_changed (the A6 gap, \
                  bounded by the clear).",
        },
        Record {
            kind: 19,
            name: "sort_requested",
            fields: &[
                f("id", FieldTy::U64),
                f("path_len", FieldTy::U32),
                f("column", FieldTy::U32),
            ],
            payload: None,
            doc: "The user clicked a column header. path_len key values \
                  follow; identity reads as in button_clicked (path_len 0: \
                  id is the For container's widget id; otherwise a template \
                  node id plus the copy's key path, outermost first). \
                  `column` is the 0-based index in the declared order.\n\n\
                  A REQUEST, NOT A REPORT: nothing has changed on screen. \
                  The platform never sorts the model — the guest reorders \
                  its collection by key (collection_move: order is data) \
                  and re-declares set_columns with the new indicator, the \
                  same one-way flow as every control. Direction cycling is \
                  guest policy, which is why no direction rides here. Only \
                  the user's gesture emits — a programmatic set_columns is \
                  configuration and stays silent (the echo doctrine). \
                  Unclaimed, it drops like any unhandled occurrence.",
        },
        Record {
            kind: 20,
            name: "draw_requested",
            fields: &[
                f("id", FieldTy::U64),
                f("path_len", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("size", FieldTy::Values),
            ],
            payload: None,
            doc: "A `redraw` canvas is asked for its drawing AT THE SIZE IT \
                  WAS ASSIGNED (docs/canvas-plan.md §3.2.1). path_len key \
                  values follow, then WIDTH and HEIGHT as two f64 values in \
                  device-independent points; identity reads as in \
                  button_clicked. The size is the guest's next viewbox: it \
                  answers with set_drawing and the core rasterizes that \
                  stream at that size, 1:1.\n\n\
                  LATEST-WINS MAILBOX. The pending request is a SINGLE ENTRY \
                  that a newer size REPLACES rather than queues behind, and \
                  sizes the guest never caught up with are DROPPED, not drawn \
                  late — Vulkan's word for exactly this shape, and the \
                  alternative is the buffer-stuffing defect Android's frame \
                  pacing library exists to name (§15).",
        },
        Record {
            kind: 21,
            name: "tick",
            fields: &[
                f("id", FieldTy::U64),
                f("path_len", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("frame", FieldTy::Values),
            ],
            payload: None,
            doc: "A FRAME for a canvas with an on_tick handler: \
                  draw_requested's body plus a third f64 value, the frame's \
                  TIME in seconds.\n\n\
                  THE TIME IS THE PLATFORM'S, never the guest's own clock. \
                  Android documents that Choreographer.doFrame's frame time \
                  \"should be used instead of uptimeMillis() or nanoTime()\" \
                  because it is fixed at schedule time, and CADisplayLink \
                  exposes targetTimestamp; a guest reading its own clock \
                  re-imports exactly the jitter both platforms removed \
                  (§15.4). Under the harness the clock is the CORE'S OWN \
                  deterministic step, advanced by a verb, so a leg's frame \
                  count is part of the scene and never a fact about the \
                  machine's load.",
        },
        Record {
            kind: 22,
            name: "dropped",
            fields: &[
                f("id", FieldTy::U64),
                f("path_len", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("operation", FieldTy::U32),
                f("before", FieldTy::U32),
                f("anchor_len", FieldTy::U32),
                f("clip", FieldTy::U32),
                f("value", FieldTy::Values),
            ],
            payload: None,
            doc: "Content DROPPED on a widget (docs/dnd-plan.md D1): the \
                  paste occurrence with a position, an operation and, for a \
                  reorder, an anchor. IDENTITY READS AS IN button_clicked — \
                  path_len key values follow the header — then the four \
                  words: `operation` from the drag_op enum (copy or move, the \
                  one the core settled on), `before` 1 when a reorder lands \
                  before its anchor row and 0 onto it, `anchor_len` the \
                  anchor row's key count (0 when there is no anchor), `clip` \
                  the single representation kind that arrived; then the \
                  point as two F64 values in the destination's own \
                  coordinates, the anchor's keys, and the representation's \
                  values in pasted's own layout. THE APP'S TRANSACTION AFTER \
                  THIS IS THE VISIBLE EFFECT: a same-app move removes its \
                  original in the same batch; a reorder confirms with \
                  collection_move against the anchor. Files are picked \
                  handles, redeemed with kaya_open_picked (D6).",
        },
        Record {
            kind: 23,
            name: "drag_ended",
            fields: &[
                f("id", FieldTy::U64),
                f("path_len", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("operation", FieldTy::U32),
                f("reserved2", FieldTy::U32),
            ],
            payload: None,
            doc: "A drag that began on this widget has ended, and this is \
                  what the destination did with it: `operation` from the \
                  drag_op enum, `none` for a cancelled or refused drag. The \
                  source of a move removes its original HERE for a drop that \
                  landed outside this app; a same-app move was already one \
                  transaction with its `dropped`. Identity as in \
                  button_clicked, key values after the header.",
        },
        Record {
            kind: 24,
            name: "date_changed",
            fields: &[
                f("id", FieldTy::U64),
                f("path_len", FieldTy::U32),
                f("reserved", FieldTy::U32),
            ],
            payload: Some(PropKind::Date),
            doc: "path_len key values follow, then the date picker's new \
                  COMMITTED value as one Date (an I64 value, packed decimal). \
                  The user's intermediate movements inside the control never \
                  emit; a property write never echoes; the widget owns its \
                  value, the slider's stance (docs/datetime-plan.md D7).",
        },
        Record {
            kind: 25,
            name: "time_changed",
            fields: &[
                f("id", FieldTy::U64),
                f("path_len", FieldTy::U32),
                f("reserved", FieldTy::U32),
            ],
            payload: Some(PropKind::Time),
            doc: "path_len key values follow, then the time picker's new \
                  committed value as one Time (an I64 value, packed decimal). \
                  Same stance as date_changed.",
        },
        Record {
            kind: 26,
            name: "value_committed",
            fields: &[
                f("id", FieldTy::U64),
                f("path_len", FieldTy::U32),
                f("reserved", FieldTy::U32),
            ],
            payload: Some(PropKind::F64),
            doc: "path_len key values follow, then the slider's position as \
                  one F64 value, ONCE PER GESTURE: when the thumb is released, \
                  or a keyboard change lands (docs/slider-plan.md S2). \
                  value_changed carries every movement inside the gesture; \
                  this carries the value the user settled on. A programmatic \
                  write never echoes; same ownership stance. On a number \
                  field it is the ONLY value occurrence: once per commit \
                  (Return, focus loss, one step), never per keystroke, and \
                  not when the committed value is unchanged \
                  (docs/number-field-plan.md §2).",
        },
        Record {
            kind: 27,
            name: "notification_result",
            fields: &[
                f("notification", FieldTy::U64),
                f("outcome", FieldTy::U32),
                f("reserved", FieldTy::U32),
            ],
            payload: None,
            doc: "A notification's one answer (docs/tasks-s3-plan.md N1): \
                  outcome is a NOTIFICATION_OUTCOME value — activated when \
                  the user opened it, refused when the platform would not \
                  post it (permission denied, no identity, no registry to \
                  remember it). A reply from its field arrives as \
                  notification_replied instead, which carries the text. \
                  Dismissal is not an outcome: two platforms never report \
                  it. The id retires here.",
        },
        Record {
            kind: 28,
            name: "link_opened",
            fields: &[
                f("route", FieldTy::U64),
                f("url", FieldTy::Value),
                f("params", FieldTy::Values),
            ],
            payload: None,
            doc: "The platform handed this app a URL (docs/app-links-plan.md \
                  §4). `route` is the DECLARED id of the pattern that \
                  matched — 0 when none did, and then `params` is empty and \
                  the core has already ANNOUNCED the miss on stderr naming \
                  the URL and every pattern it tried (the standing \
                  silent-drop rule). `url` is the URL as the platform \
                  delivered it, unparsed. `params` is a flat list of Str \
                  values read in PAIRS, name then value — the grouping-is-the-encoding \
                  shape file_dialog_result reads in threes: the pattern's \
                  captures first, then the query's own pairs, and a capture \
                  WINS a name clash. The fragment is dropped.\n\n\
                  ONE OCCURRENCE FOR BOTH DOORS: a link that reached a \
                  RUNNING process and a link that STARTED one arrive here \
                  the same way — the second waits in the core's early queue \
                  and is delivered first, once the app's first transaction \
                  has landed and its routes are declared.",
        },
        Record {
            kind: 29,
            name: "text_edited",
            fields: &[
                f("id", FieldTy::U64),
                f("path_len", FieldTy::U32),
                f("source", FieldTy::U32),
                f("start", FieldTy::U64),
                f("stop", FieldTy::U64),
                f("count", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("runs", FieldTy::Values),
            ],
            payload: Some(PropKind::Str),
            doc: "ONE USER EDIT of a `rich` textarea, addressed \
                  (docs/rich-text-plan.md R1, R4): `start..end` in UTF-8 \
                  byte offsets into the text BEFORE the edit was replaced \
                  by the payload text, whose attribute runs follow in \
                  `runs` (4*`count` values in fours, offsets relative to the \
                  inserted text; the runs of typed text are the widget's \
                  own inheritance: inline styles carry on, a link does not). \
                  `path_len` key values precede the runs, as text_changed's \
                  do. `source` is wire::EDIT_SOURCE_*: user, ime_commit, \
                  paste, native_undo, drop — the core derives the edit from \
                  its own text mirror on every platform and the platform's \
                  channel names the source. Emitted BESIDE text_changed, \
                  which still carries the plain text; a programmatic write \
                  emits neither.",
        },
        Record {
            kind: 30,
            name: "text_formatted",
            fields: &[
                f("id", FieldTy::U64),
                f("path_len", FieldTy::U32),
                f("removed", FieldTy::U32),
                f("start", FieldTy::U64),
                f("stop", FieldTy::U64),
                f("attr", FieldTy::Values),
            ],
            payload: None,
            doc: "The user FORMATTED a range of a `rich` textarea — a \
                  toolbar act or a platform shortcut (docs/rich-text-plan.md \
                  R1): `attr` is two Str values, name then value; `removed` \
                  is 1 when the attribute was taken off the range. Offsets \
                  are UTF-8 bytes into the current text. A format over a \
                  collapsed caret is widget-local pending state and emits \
                  nothing: it becomes the runs of the next text_edited.",
        },
        Record {
            kind: 31,
            name: "sheet_dismissed",
            fields: &[f("sheet", FieldTy::U64)],
            payload: None,
            doc: "The user's cancel path closed a sheet natively (Esc, the back \
                  gesture, a swipe, a tap outside) — informational and post-fact, \
                  the entry_popped precedent; the core has already forgotten the \
                  tree. A programmatic dismiss_sheet does not echo here.",
        },
        Record {
            kind: 32,
            name: "dismiss_requested",
            fields: &[f("sheet", FieldTy::U64)],
            payload: None,
            doc: "The user drove the cancel path on a sheet whose \
                  intercept_dismiss is armed. Nothing has gone; the app answers \
                  with dismiss_sheet if it agrees — the back_requested veto class.",
        },
        Record {
            kind: 33,
            name: "submitted",
            fields: &[
                f("id", FieldTy::U64),
                f("path_len", FieldTy::U32),
                f("reserved", FieldTy::U32),
            ],
            payload: Some(PropKind::Str),
            doc: "path_len key values follow, then the field's text as one \
                  value: the user SUBMITTED it (docs/submit-plan.md S1) — \
                  Return in an entry, a search field or a secure field, the send gesture on a \
                  textarea that says `submits`. The gesture alone publishes, \
                  never an edit; the field keeps its text and its focus, and \
                  a programmatic write never echoes — text_changed's stance.",
        },
        Record {
            kind: 34,
            name: "notification_replied",
            fields: &[f("notification", FieldTy::U64), f("text", FieldTy::Value)],
            payload: None,
            doc: "A notification's answer when the user sent text from its \
                  reply field (docs/notification-reply-plan.md): `text` is a \
                  Str. The bindings hand it to the same handlers as \
                  notification_result, as the `replied` outcome, and the id \
                  retires here as it does there.",
        },
        Record {
            kind: 35,
            name: "fullscreen_changed",
            fields: &[f("window", FieldTy::U64), f("on", FieldTy::Value)],
            payload: None,
            doc: "The user took a window into or out of fullscreen through \
                  the platform's own door (docs/fullscreen-plan.md): `on` \
                  is a Bool. Post-fact and user-only, section_selected's \
                  rule: the window has already changed, and an app's own \
                  write of the fullscreen window prop never echoes.",
        },
        Record {
            kind: 36,
            name: "color_changed",
            fields: &[
                f("id", FieldTy::U64),
                f("path_len", FieldTy::U32),
                f("reserved", FieldTy::U32),
            ],
            payload: Some(PropKind::Color),
            doc: "path_len key values follow, then the colour picker's new \
                  COMMITTED value as one Color (an I64 value, 0xRRGGBBAA, \
                  sRGB, straight alpha): a settled choice, never a drag's \
                  intermediate colour, and never a value equal to the one \
                  held. A property write never echoes \
                  (docs/color-picker-plan.md §2, §3).",
        },
        Record {
            kind: 37,
            name: "range_changed",
            fields: &[
                f("id", FieldTy::U64),
                f("path_len", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("span", FieldTy::Values),
            ],
            payload: None,
            doc: "path_len key values follow, then the range's LOW and HIGH \
                  as two F64 values, on every movement of either thumb \
                  (docs/range-plan.md §2). A handler never sees half a \
                  trim. A property write never echoes.",
        },
        Record {
            kind: 38,
            name: "range_committed",
            fields: &[
                f("id", FieldTy::U64),
                f("path_len", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("span", FieldTy::Values),
            ],
            payload: None,
            doc: "range_changed's body, ONCE PER GESTURE on either thumb: a \
                  release, a key, an assistive adjust (docs/range-plan.md \
                  §3 rule 3). Not sent when the pair equals the last \
                  committed one; a property write never echoes.",
        },
        Record {
            kind: 39,
            name: "player_changed",
            fields: &[
                f("player", FieldTy::U64),
                f("state", FieldTy::U32),
                f("failure", FieldTy::U32),
                f("duration_ms", FieldTy::U64),
                f("width", FieldTy::U32),
                f("height", FieldTy::U32),
                f("source", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("detail", FieldTy::Value),
            ],
            payload: None,
            doc: "A player's state moved (PLAYER_STATE), with the readings the \
                  bindings mirror: the duration and the media size (0x0 for \
                  audio). `failure` is MEDIA_FAILURE, `none` unless the state \
                  is failed, and `detail` the platform's own sentence as a \
                  Str, which no scene compares (docs/media-plan.md §7a). The \
                  bindings hand `ended` and `failed` to the app as their own \
                  occurrences. `source` counts the source changes applied to \
                  the player: a binding hears nothing of a source its app has \
                  replaced, dropping a player_changed whose `source` is below \
                  kaya_player_sources and every other player occurrence until \
                  the current source's first player_changed (docs/media-plan.md \
                  §2 rule 7).",
        },
        Record {
            kind: 40,
            name: "player_position",
            fields: &[f("player", FieldTy::U64), f("position_ms", FieldTy::U64)],
            payload: None,
            doc: "The playhead, ticking every KAYA_MEDIA_POSITION_TICK_MS while \
                  the player plays, and once when it stops.",
        },
        Record {
            kind: 41,
            name: "seek_completed",
            fields: &[f("player", FieldTy::U64), f("position_ms", FieldTy::U64)],
            payload: None,
            doc: "A seek the app asked for has landed, at `position_ms`.",
        },
        Record {
            kind: 42,
            name: "session_action",
            fields: &[
                f("action", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("at_ms", FieldTy::U64),
            ],
            payload: None,
            doc: "The system's media controls sent an action the app handles \
                  (SESSION_ACTION; `at_ms` for seek_to, else 0). An action \
                  the app does not handle never arrives: with a player \
                  attached, play, pause and seek_to apply to it, and the rest \
                  are not offered (docs/media-plan.md §5).",
        },
        Record {
            kind: 43,
            name: "player_tracks",
            fields: &[
                f("player", FieldTy::U64),
                f("audio_selected", FieldTy::U32),
                f("caption_selected", FieldTy::U32),
                f("audio", FieldTy::Values),
                f("captions", FieldTy::Values),
            ],
            payload: None,
            doc: "The player's tracks (docs/media-plan.md §3): each list's \
                  BCP 47 language tags as Str values in the platform's order, \
                  a sidecar caption track last, and the selections counting \
                  from 1, 0 for none. Sent when the listing or a selection \
                  moves.",
        },
        Record {
            kind: 44,
            name: "caption_cue",
            fields: &[f("player", FieldTy::U64), f("text", FieldTy::Value)],
            payload: None,
            doc: "The text of the caption cue current on the player's clock, \
                  a Str, \"\" between cues or with no caption track selected; \
                  sent only when it changes, whoever draws it.",
        },
        Record {
            kind: 45,
            name: "video_visibility",
            fields: &[
                f("id", FieldTy::U64),
                f("path_len", FieldTy::U32),
                f("reserved", FieldTy::U32),
            ],
            payload: Some(PropKind::F64),
            doc: "path_len key values follow, then how much of the video \
                  view shows in its viewport as one F64, 0 to 1 \
                  (docs/media-plan.md §7b). Coalesced by the core: sent when \
                  the view enters or leaves, when the tenth it shows moves, \
                  and when it shows whole; a copy torn down while shown \
                  sends 0.",
        },
        Record {
            kind: 46,
            name: "reader_frame",
            fields: &[
                f("reader", FieldTy::U64),
                f("read", FieldTy::U64),
                f("image", FieldTy::U64),
                f("index", FieldTy::U32),
                f("width", FieldTy::U32),
                f("height", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("requested_ms", FieldTy::U64),
                f("actual_ms", FieldTy::U64),
            ],
            payload: None,
            doc: "One time of a read_frames answered (docs/media-plan.md §8 \
                  ruling 4): `index` into its times, the time asked and the \
                  ACTUAL time of the picture the platform returned, and the \
                  core-held image, `width` x `height` pixels, the canvas's \
                  draw_image draws. In the platform's order, not the times'.",
        },
        Record {
            kind: 47,
            name: "reader_progress",
            fields: &[
                f("reader", FieldTy::U64),
                f("read", FieldTy::U64),
                f("done_ms", FieldTy::U64),
                f("total_ms", FieldTy::U64),
            ],
            payload: None,
            doc: "How far a read_peaks has decoded, sent as each tenth of the \
                  duration passes.",
        },
        Record {
            kind: 48,
            name: "reader_peaks",
            fields: &[
                f("reader", FieldTy::U64),
                f("read", FieldTy::U64),
                f("sample_rate", FieldTy::U32),
                f("samples_per_pair", FieldTy::U32),
                f("channels", FieldTy::U32),
                f("length", FieldTy::U32),
            ],
            payload: None,
            doc: "A read_peaks' answer, just before its reader_done: \
                  audiowaveform's .dat header. The `length` pairs per channel \
                  are too many for one ring record, so they are read with \
                  kaya_reader_peaks into a buffer of `length * channels * 2` \
                  i16, pair-major, min then max, until the reader's next read \
                  or its close.",
        },
        Record {
            kind: 49,
            name: "reader_done",
            fields: &[
                f("reader", FieldTy::U64),
                f("read", FieldTy::U64),
                f("outcome", FieldTy::U32),
                f("failure", FieldTy::U32),
                f("detail", FieldTy::Value),
            ],
            payload: None,
            doc: "A read's last occurrence (READ_OUTCOME): completed, \
                  cancelled, or failed with `failure` from the player's closed \
                  MEDIA_FAILURE vocabulary, timeout included, and the \
                  platform's sentence as a Str `detail`.",
        },
        Record {
            kind: 50,
            name: "image_loaded",
            fields: &[
                f("image", FieldTy::U64),
                f("width", FieldTy::U32),
                f("height", FieldTy::U32),
                f("failure", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("detail", FieldTy::Value),
            ],
            payload: None,
            doc: "A load_image's answer: the decoded size, or a MEDIA_FAILURE \
                  (not_found, unsupported_container for bytes that are neither \
                  PNG nor JPEG, decode_error) and the decoder's sentence; a \
                  drawing naming a failed image is refused.",
        },
        Record {
            kind: 51,
            name: "capture_changed",
            fields: &[
                f("capture", FieldTy::U64),
                f("state", FieldTy::U32),
                f("failure", FieldTy::U32),
                f("interruption", FieldTy::U32),
                f("width", FieldTy::U32),
                f("height", FieldTy::U32),
                f("frame_rate", FieldTy::U32),
                f("detail", FieldTy::Value),
            ],
            payload: None,
            doc: "A capture's state moved (CAPTURE_STATE) with the format the \
                  platform chose (0x0 at 0 fps with no camera running). \
                  `failure` is CAPTURE_FAILURE, `none` unless failed; \
                  `interruption` CAPTURE_INTERRUPTION, `none` unless \
                  interrupted, an interruption being a state that ends by \
                  itself (docs/capture-plan.md §2 rules 2 and 3). `detail` is \
                  the platform's own sentence as a Str.",
        },
        Record {
            kind: 52,
            name: "capture_permission",
            fields: &[f("kind", FieldTy::U32), f("permission", FieldTy::U32), f("detail", FieldTy::Value)],
            payload: None,
            doc: "A CAPTURE_KIND's PERMISSION, the web's three: prompt, granted, \
                  denied, Apple's `restricted` being denied with the \
                  platform's sentence as a Str `detail`. Sent when it moves \
                  and in answer to request_permission.",
        },
        Record {
            kind: 53,
            name: "capture_devices",
            fields: &[f("devices", FieldTy::Values)],
            payload: None,
            doc: "Every camera and microphone, five values a device: its \
                  platform id (Str, stable across launches), its localized \
                  name (Str), its CAPTURE_KIND (I64), its CAMERA_FACING (I64, \
                  unknown for a microphone) and whether it is the platform's \
                  preferred device of its kind (Bool). Sent when watching \
                  starts and when one comes or goes.",
        },
        Record {
            kind: 54,
            name: "capture_overrun",
            fields: &[f("capture", FieldTy::U64), f("behind_ms", FieldTy::U64)],
            payload: None,
            doc: "The app's sample callback has fallen `behind_ms` behind the \
                  microphone (docs/capture-plan.md §4): samples are never \
                  dropped, so a slow callback is told. Sent once as it falls \
                  behind by more than KAYA_CAPTURE_OVERRUN_MS, and again only \
                  after it has caught up.",
        },
        Record {
            kind: 55,
            name: "toast_result",
            fields: &[
                f("toast", FieldTy::U64),
                f("outcome", FieldTy::U32),
                f("reserved", FieldTy::U32),
            ],
            payload: None,
            doc: "A toast's one answer (docs/toast-plan.md T5): outcome a \
                  TOAST_OUTCOME, `action` when the user pressed its action and \
                  `closed` for every other way it went (timed out, closed by \
                  the user, replaced, its window closed, an undo toast's step \
                  undone another way or overtaken by a newer one). The id \
                  retires here; an `undo` toast's press is preceded by the \
                  `undone` it caused.",
        },
        Record {
            kind: 56,
            name: "image_needed",
            fields: &[
                f("node", FieldTy::U64),
                f("path_len", FieldTy::U32),
                f("reserved", FieldTy::U32),
            ],
            payload: None,
            doc: "path_len key values follow: a stamped copy of the template \
                  image `node` was realized while its phase is `loading` and \
                  it has no source (docs/network-images-plan.md N8). Sent by \
                  the core once per row until image_released for that row.",
        },
        Record {
            kind: 57,
            name: "image_released",
            fields: &[
                f("node", FieldTy::U64),
                f("path_len", FieldTy::U32),
                f("reserved", FieldTy::U32),
            ],
            payload: None,
            doc: "path_len key values follow: the copy of a row's template \
                  image that image_needed was sent for was torn down while its \
                  phase is still `loading` (docs/network-images-plan.md N8).",
        },
        Record {
            kind: 58,
            name: "activated",
            fields: &[
                f("id", FieldTy::U64),
                f("path_len", FieldTy::U32),
                f("reserved", FieldTy::U32),
            ],
            payload: None,
            doc: "An activatable row or column was pressed as a whole \
                  (docs/styling-pass-plan.md Y4); button_clicked's encoding: \
                  path_len 0 names a widget, otherwise a template node and the \
                  copy's key path, outermost first.",
        },
        Record {
            kind: 59,
            name: "selection_changed",
            fields: &[
                f("id", FieldTy::U64),
                f("path_len", FieldTy::U32),
                f("reserved", FieldTy::U32),
            ],
            payload: None,
            doc: "The user picked an activatable row or column \
                  (docs/styling-pass-plan.md Y4, AMENDED 2026-10-17): the macOS \
                  native table's own selection moved onto it, or elsewhere a \
                  press reached one not carrying `selected`, sent before that \
                  press's activated. activated's encoding. Selection stays the \
                  app's: kaya writes no `selected`.",
        },
        Record {
            kind: 60,
            name: "font_families",
            fields: &[f("families", FieldTy::Values)],
            payload: None,
            doc: "The answer to list_font_families: every installed family \
                  an app may name in `family`, one Str each, without the \
                  platform's private ones, unique and in code-point order \
                  (docs/code-surface-plan.md M3).",
        },
        Record {
            kind: 61,
            name: "text_selected",
            fields: &[
                f("id", FieldTy::U64),
                f("path_len", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("selection", FieldTy::Values),
            ],
            payload: None,
            doc: "Where a `rich` textarea's selection is and the formatting \
                  that holds over ALL of it (docs/phone-format-plan.md §3). \
                  path_len key values follow, identity as in text_formatted, \
                  then BARE values to the record's end (draw_requested's \
                  shape): START and STOP as two I64 UTF-8 byte offsets, then \
                  each attribute as two Str values, name then value. Over a \
                  range an inline attribute counts when every byte that is \
                  not a newline carries it; at a caret, what the next typed \
                  character takes; `block` when every paragraph touched \
                  shares one kind. Sent whenever the pair changes, the app's \
                  own selection and format acts included.",
        },
        Record {
            kind: 62,
            name: "document_selected",
            fields: &[f("window", FieldTy::U64), f("document", FieldTy::U64)],
            payload: None,
            doc: "The active document changed through the user's act: a tab, a \
                  key-window change between the window's native windows, a \
                  phone's list row. Post-fact; select_document never echoes.",
        },
        Record {
            kind: 63,
            name: "document_close_requested",
            fields: &[f("document", FieldTy::U64)],
            payload: None,
            doc: "The user closed a document whose intercept_close is armed \
                  (its tab, Close Tab, a phone row). Nothing has closed; the \
                  app answers with close_document if it agrees.",
        },
        Record {
            kind: 64,
            name: "documents_close_requested",
            fields: &[f("window", FieldTy::U64), f("documents", FieldTy::Values)],
            payload: None,
            doc: "The user closed a native window of `window` that shows at \
                  least one armed document: nothing has closed, and \
                  `documents` lists every document that native window shows, \
                  as I64 ids in strip order, so the app asks one dialog at a \
                  time and answers with close_document for each it agrees to.",
        },
        Record {
            kind: 65,
            name: "document_closed",
            fields: &[f("document", FieldTy::U64)],
            payload: None,
            doc: "An unarmed document closed through the user's act. \
                  Post-fact: the core has already forgotten its tree.",
        },
        Record {
            kind: 66,
            name: "new_document_requested",
            fields: &[f("window", FieldTy::U64)],
            payload: None,
            doc: "The user pressed the window's \"+\" (armed by the window's \
                  new_document prop).",
        },
        Record {
            kind: 67,
            name: "document_moved",
            fields: &[
                f("document", FieldTy::U64),
                f("window", FieldTy::U64),
                f("index", FieldTy::U32),
                f("reserved", FieldTy::U32),
            ],
            payload: None,
            doc: "The user reordered a document, or dragged it into another \
                  existing window (Merge All Windows included): `window` holds \
                  it now and `index` is its place in that window's tabs \
                  (docs/doctabs-plan.md §1.2).",
        },
        Record {
            kind: 68,
            name: "documents_detached",
            fields: &[
                f("source", FieldTy::U64),
                f("window", FieldTy::U64),
                f("documents", FieldTy::Values),
            ],
            payload: None,
            doc: "The user tore documents out of `source` into a NEW window \
                  kaya made (docs/doctabs-plan.md §1.2, Q1 ruled anew): \
                  `window` is its fresh id, core-allocated in the internal \
                  range, and `documents` the moved ones as I64 ids in tab \
                  order. The app declares the new window's chrome and regions \
                  and binds its handlers.",
        },
        Record {
            kind: 69,
            name: "font_dialog_result",
            fields: &[
                f("dialog", FieldTy::U64),
                f("weight", FieldTy::U32),
                f("italic", FieldTy::U32),
                f("width", FieldTy::U32),
                f("reserved", FieldTy::U32),
                f("family", FieldTy::Value),
            ],
            payload: None,
            doc: "The font picker's one answer (docs/font-picker-plan.md \
                  §4.2): the chosen `family` (a Str) and its face, `weight` \
                  1 to 1000, `italic` 0 or 1, `width` 1 to 9. CANCEL IS AN \
                  EMPTY FAMILY, with the face fields 0. A request that asked \
                  for no face answers the family's regular face as the \
                  platform resolves it. The dialog id retires here.",
        },
        Record {
            kind: 70,
            name: "font_faces",
            fields: &[f("family", FieldTy::Value), f("faces", FieldTy::Values)],
            payload: None,
            doc: "The answer to list_font_faces: the family asked for (a Str) \
                  and its faces, each four consecutive values in `faces`, \
                  the file dialog's grouping: an I64 weight (1 to 1000), a \
                  Bool italic, an I64 width (1 to 9) and the platform's Str \
                  display name, for showing only. Faces the platform would \
                  synthesize are not listed; one per weight, slope and width, \
                  sorted by weight, then upright first, then width. A family \
                  the platform lacks answers no faces.",
        },
        Record {
            kind: 71,
            name: "voice_changed",
            fields: &[f("voice", FieldTy::U64), f("route", FieldTy::U32), f("reserved", FieldTy::U32), f("detail", FieldTy::Value)],
            payload: None,
            doc: "A voice output's ROUTE (VOICE_ROUTE) as the platform opened \
                  it (docs/capture-plan.md §5): `voice` on the platform's \
                  voice path, where its echo canceller hears it; `plain` \
                  played where no canceller hears it (Linux without an \
                  echo-cancel module, the one carve-out); `synthetic` the \
                  harness's in-process engine; `failed` not playing. \
                  `detail` is what the backend measured, as a Str.",
        },
        Record {
            kind: 72,
            name: "backup_left",
            fields: &[
                f("backup", FieldTy::U64),
                f("backup_file", FieldTy::U64),
                f("document", FieldTy::U64),
                f("name", FieldTy::Value),
                f("measured", FieldTy::Value),
            ],
            payload: None,
            doc: "A safe save that did not finish left a backup this launch \
                  could not prove redundant (docs/rich-document-plan.md §4.1, \
                  RD15 B), delivered before the app reads anything else, one \
                  per backup. `backup` is the id kaya_answer_backup takes; \
                  `backup_file` a picked handle on the backup, readable and \
                  never writable; `document` a picked handle on the document \
                  when it still opens, 0 when it does not; both handles' \
                  local_path is empty. `name` is the document's display name \
                  and `measured` what kaya read (\"holds neither ...\", or \
                  \"does not open ...\"), each a Str. The app answers restore \
                  or discard (BACKUP_ANSWER), or nothing, and a backup nobody \
                  answered is delivered again at the next launch. ANDROID \
                  ONLY: a rename cannot leave a backup, so on iOS and the \
                  desktops this never fires.",
        },
    ],
    enums: &[
        EnumSpec {
            name: "value",
            variants: &[("bool", 1), ("i64", 2), ("f64", 3), ("str", 4), ("blob", 5)],
        },
        EnumSpec {
            // What a clip can be offered as. Closed on purpose
            // (docs/clipboard-plan.md §0); `custom` is the escape
            // hatch, passed through opaquely under an app-chosen id.
            //
            // The VALUES DOUBLE AS BIT POSITIONS: a copy says which
            // representations it carries, and a widget says which it
            // accepts, as a mask over these.
            name: "clip",
            variants: &[
                ("text", 1),
                ("html", 2),
                ("image", 4),
                ("files", 8),
                ("custom", 16),
            ],
        },
        EnumSpec {
            // What a drop settles on (docs/dnd-plan.md D3): the source's
            // mask and the destination's meet here, and `none` is the
            // outcome of a cancelled or refused drag. copy and move only;
            // link and ask are refused on the record.
            name: "drag_op",
            variants: &[("none", 0), ("copy", 1), ("move", 2)],
        },
        EnumSpec {
            name: "kind",
            variants: &[
                ("column", 1),
                ("button", 2),
                ("label", 3),
                ("entry", 4),
                ("row", 5),
                ("checkbox", 6),
                ("slider", 7),
                ("image", 8),
                ("scroll", 9),
                ("progress", 10),
                ("select", 11),
                ("radio", 12),
                ("grid", 13),
                ("textarea", 14),
                ("canvas", 15),
                ("date_picker", 16),
                ("time_picker", 17),
                ("labeled", 18),
                ("search", 19),
                ("number_field", 20),
                ("color_picker", 21),
                ("range", 22),
                ("video", 23),
                ("secure_field", 24),
                ("segmented", 25),
                ("expander", 26),
                // docs/capture-plan.md §5: the peer's picture, NV12 frames
                // the app submits from any thread (kaya_surface_submit).
                ("surface", 27),
                // docs/looks-plan.md §3.1: one symbol of the vocabulary drawn on
                // its own, sized by text_scale, coloured by tint.
                ("icon", 28),
                // docs/layering-plan.md LY1: children sharing the first
                // child's box, later ones drawn over earlier ones.
                ("layers", 29),
            ],
        },
        EnumSpec {
            // THE DRAW OPCODES (docs/canvas-plan.md §3.3): five geometry
            // ops, two text ops and the image op, each followed on the wire
            // by its own operands as tagged values. Curves, dashes, joins, blends,
            // gradients and antialiasing control are refusals, not
            // omissions (§3.3). THE IDS ARE APPEND-ONLY: wire values in
            // eight bindings and three interpreter copies.
            name: "draw_op",
            variants: &[
                ("move_to", 1),
                ("line_to", 2),
                ("close", 3),
                ("stroke", 4),
                ("fill", 5),
                ("font", 6),
                ("text", 7),
                // The ruling's draw_image (docs/media-plan.md §8 ruling 3): a
                // core-held image into a rectangle, `i64 image, f64 x, f64 y,
                // f64 w, f64 h`.
                ("image", 8),
            ],
        },
        EnumSpec {
            // PAINT IS A ROLE, NEVER RGB (§3.4): the roles resolve in the
            // core, per appearance, so a series line is legible in both
            // modes and the buffer is byte-identical per mode. Literal
            // RGB is the named escalation, gated on an artifact.
            name: "paint",
            variants: &[
                ("series", 1),
                ("series_fill", 2),
                ("grid", 3),
                ("axis", 4),
                ("ground", 5),
                // docs/looks-plan.md §3.3: a series in the day's direction,
                // kaya's own green and red per mode, each with its fill.
                ("up", 6),
                ("down", 7),
                ("up_fill", 8),
                ("down_fill", 9),
            ],
        },
        EnumSpec {
            name: "fill_rule",
            variants: &[("nonzero", 0), ("even_odd", 1)],
        },
        EnumSpec {
            // WHAT A CANVAS DOES WITH A TRACK THAT IS NOT ITS VIEWBOX
            // (docs/canvas-plan.md §3.2.1). `scale` and `fixed` declare
            // the drawing CONSTANT in size, which licenses the core to
            // answer a size change by itself. `scale` is 0 because it is
            // what a guest that declares nothing gets; `tick` IS `redraw`
            // plus the frame drive, not a fourth geometry (§15.4).
            name: "size_policy",
            variants: &[("scale", 0), ("fixed", 1), ("redraw", 2), ("tick", 3)],
        },
        EnumSpec {
            // SVG's `text-anchor`, deliberately. Separate from the
            // `align` enum, which is a layout cross-axis rule and has no
            // `middle`.
            name: "text_align",
            variants: &[("start", 0), ("middle", 1), ("end", 2)],
        },
        EnumSpec {
            // SVG's `dominant-baseline`, same reasoning as text_align.
            name: "text_baseline",
            variants: &[("alphabetic", 0), ("middle", 1), ("top", 2), ("bottom", 3)],
        },
        EnumSpec {
            name: "prop",
            variants: &[
                ("text", 1),
                ("checked", 2),
                ("value", 3),
                ("min", 4),
                ("max", 5),
                ("source", 6),
                ("grow", 7),
                ("spacing", 8),
                ("align", 9),
                ("indeterminate", 10),
                ("columns", 11),
                ("a11y_id", 12),
                ("a11y_label", 13),
                ("a11y_hint", 14),
                ("accepts", 15),
                ("role", 16),
                ("inset", 17),
                ("axis", 18),
                ("date", 19),
                ("time", 20),
                ("min_date", 21),
                ("max_date", 22),
                ("minute_step", 23),
                ("step", 24),
                ("tick_spacing", 25),
                ("help", 26),
                ("fill", 27),
                ("min_column_width", 28),
                ("wrap", 29),
                ("placeholder", 30),
                ("href", 31),
                ("rich", 32),
                ("own_undo", 33),
                ("can_undo", 34),
                ("can_redo", 35),
                ("document", 36),
                ("submits", 37),
                ("filled", 38),
                ("follows_end", 39),
                ("max_lines", 40),
                ("symbol", 41),
                ("max_width", 42),
                ("max_height", 43),
                ("color", 44),
                ("alpha", 45),
                ("low", 46),
                ("high", 47),
                ("min_gap", 48),
                ("low_label", 49),
                ("high_label", 50),
                ("fit", 51),
                ("player", 52),
                ("capture", 53),
                ("aspect", 54),
                ("format", 55),
                ("content_type", 56),
                ("revealed", 57),
                ("revealable", 58),
                ("summary", 59),
                ("expanded", 60),
                ("bleed", 61),
                ("phase", 62),
                ("ground", 63),
                ("shape", 64),
                ("selected", 65),
                ("tint", 66),
                ("activatable", 67),
                ("hidden", 68),
                ("line_numbers", 69),
                ("monospaced", 70),
                ("family", 71),
                ("text_scale", 72),
                ("font_weight", 73),
                ("font_italic", 74),
                ("font_width", 75),
                ("inset_x", 76),
                ("titled", 77),
                ("place", 78),
            ],
        },
        EnumSpec {
            name: "wprop",
            variants: &[
                ("title", 1),
                ("width", 2),
                ("height", 3),
                ("veto_close", 4),
                ("sections_presentation", 5),
                ("panes", 6),
                ("dirty", 7),
                ("inset", 8),
                ("appearance", 9),
                ("remember_frame", 10),
                ("fullscreen", 11),
                ("new_document", 12),
            ],
        },
        EnumSpec {
            name: "eprop",
            variants: &[("title", 1), ("intercept_back", 2)],
        },
        EnumSpec {
            name: "shprop",
            variants: &[("title", 1), ("intercept_dismiss", 2), ("detent", 3)],
        },
        EnumSpec {
            // docs/sheet-plan.md §1.4: the two heights both phones share.
            name: "detent",
            variants: &[("medium", 1), ("large", 2)],
        },
        EnumSpec {
            name: "sprop",
            variants: &[("title", 1), ("icon", 2), ("symbol", 3), ("badge", 4)],
        },
        EnumSpec {
            name: "dprop",
            variants: &[("title", 1), ("tooltip", 2), ("dirty", 3), ("intercept_close", 4)],
        },
        EnumSpec {
            // docs/doctabs-plan.md §1.7.
            name: "region_edge",
            variants: &[("leading", 1), ("trailing", 2), ("bottom", 3)],
        },
        EnumSpec {
            // The menu item vocabulary (DESIGN.md, Menus). `menu` and
            // `radio_group` are the grouping nodes; the rest are leaves.
            name: "menu_kind",
            variants: &[
                ("menu", 1),
                ("action", 2),
                ("toggle", 3),
                ("radio_group", 4),
                ("radio_option", 5),
                ("separator", 6),
            ],
        },
        EnumSpec {
            // Menu-item properties, in lockstep with MENU_PROPS (pinned
            // by test): the enum feeds constants, MENU_PROPS feeds the
            // typed setter generation.
            name: "mprop",
            variants: &[
                ("label", 1),
                ("enabled", 2),
                ("checked", 3),
                ("value", 4),
                ("icon", 5),
                ("primary", 6),
                ("shortcut", 7),
                ("role", 8),
                ("symbol", 9),
                ("swipe", 10),
                ("keyboard_bar", 11),
            ],
        },
        EnumSpec {
            // Which edge of its row a context item is a swipe action on, and
            // whether a full swipe runs it (docs/swipe-actions-plan.md §1).
            name: "swipe",
            variants: &[("leading", 1), ("trailing", 2), ("leading_full", 3), ("trailing_full", 4)],
        },
        EnumSpec {
            // DESIGN.md, Sections: auto = the platform's dominant
            // idiom, bar = horizontal, sidebar = the leading-edge list.
            name: "sections_presentation",
            variants: &[("auto", 0), ("bar", 1), ("sidebar", 2)],
        },
        EnumSpec {
            name: "appearance",
            variants: &[("system", 0), ("light", 1), ("dark", 2)],
        },
        EnumSpec {
            // The sentinel is deliberately not an index: any
            // platform-native dismissal resolves to it, and action
            // indices can grow without colliding.
            name: "alert_choice",
            variants: &[
                ("action0", 0),
                ("action1", 1),
                ("cancel", 4294967295),
            ],
        },
        EnumSpec {
            // docs/tasks-s3-plan.md N1: activated or refused, nothing else.
            name: "notification_outcome",
            variants: &[("activated", 0), ("refused", 1), ("replied", 2)],
        },
        EnumSpec {
            // kaya_answer_backup's answer to a backup_left
            // (docs/rich-document-plan.md RD15 B).
            name: "backup_answer",
            variants: &[("restore", 0), ("discard", 1)],
        },
        EnumSpec {
            // docs/toast-plan.md T6: named, the platform's own seconds.
            name: "toast_duration",
            variants: &[("short", 0), ("long", 1)],
        },
        EnumSpec {
            // docs/toast-plan.md T4: `undo` is the window's undo, bound to the
            // step the toast was shown in.
            name: "toast_action",
            variants: &[("none", 0), ("app", 1), ("undo", 2)],
        },
        EnumSpec {
            // docs/toast-plan.md T5.
            name: "toast_outcome",
            variants: &[("action", 0), ("closed", 1)],
        },
        EnumSpec {
            // What kaya_open_picked opens a handle for (Android's
            // openFileDescriptor mode string, WinUI's FileAccessMode,
            // ordinary open flags elsewhere). Writability is
            // DISCOVERABLE but not REQUESTABLE — no open picker on any
            // platform takes an access mode — so the open is fallible
            // in ways the pick is not.
            name: "file_mode",
            variants: &[("read", 0), ("write", 1), ("read_write", 2)],
        },
        EnumSpec {
            // What an open dialog offers (docs/photo-attach-plan.md §1):
            // `images` opens the photo library's own picker on the phones
            // and filters to images on the desktops.
            name: "file_content",
            variants: &[("any", 0), ("images", 1)],
        },
        EnumSpec {
            // WHICH PLATFORM A PER-PLATFORM BRAND VALUE IS FOR
            // (docs/styling-plan.md Slice 2b), one entry per BACKEND
            // ROSTER row. A TAG NEVER REACHES A GUEST'S PLATFORM
            // QUESTION: the binding cannot resolve it (the JVM says
            // "Linux" on Android). The ids are APPEND-ONLY.
            name: "platform",
            variants: &[
                ("mac", 1),
                ("ios", 2),
                ("linux", 3),
                ("windows", 4),
                ("android", 5),
            ],
        },
        EnumSpec {
            name: "align",
            variants: &[
                ("start", 0),
                ("center", 1),
                ("end", 2),
                ("stretch", 3),
                ("baseline", 4),
            ],
        },
        EnumSpec {
            // The arrangement axis (docs/adaptive-layout-plan.md D1).
            // horizontal = row's initial value, vertical = column's.
            name: "axis",
            variants: &[
                ("horizontal", 0),
                ("vertical", 1),
            ],
        },
        EnumSpec {
            // A window's named size class (ruled 2026-08-31): what a
            // breakpoint's `size_class` value and the metrics report's
            // platform class speak. `none` is the report's "this
            // platform has no class of its own — derive from the
            // width"; a breakpoint may name `compact` alone today.
            name: "size_class",
            variants: &[
                ("none", 0),
                ("compact", 1),
                ("regular", 2),
            ],
        },
        EnumSpec {
            name: "tint",
            variants: &[
                // A label's untinted text (docs/styling-pass-plan.md Y7); no
                // fill is `none`.
                ("none", 0),
                ("accent", 1),
                ("success", 2),
                ("warning", 3),
                ("critical", 4),
                ("neutral", 5),
                // The platform's panel over media (docs/styling-pass-plan.md Y3).
                ("overlay", 6),
                // docs/looks-plan.md §3.2: a fill in the app's own colour, the
                // `color` prop, kaya choosing the text colour on it.
                ("color", 7),
                // docs/layering-plan.md LY9: the overlay panel as a scrim
                // fading from clear to kaya's darkness at the picture's edge.
                ("overlay_fade", 8),
            ],
        },
        EnumSpec {
            // docs/layering-plan.md LY3, the keypad order.
            name: "place",
            variants: &[
                ("top_leading", 1),
                ("top", 2),
                ("top_trailing", 3),
                ("leading", 4),
                ("center", 5),
                ("trailing", 6),
                ("bottom_leading", 7),
                ("bottom", 8),
                ("bottom_trailing", 9),
            ],
        },
        EnumSpec {
            // docs/styling-pass-plan.md Y2, Y3.
            name: "ground",
            variants: &[("none", 0), ("gradient", 1), ("image", 2)],
        },
        EnumSpec {
            // docs/styling-pass-plan.md Y6.
            name: "shape",
            variants: &[("rect", 0), ("rounded", 1), ("circle", 2)],
        },
        EnumSpec {
            name: "role",
            variants: &[
                ("destructive", 1),
                ("prominent", 2),
                ("heading", 3),
                ("caption", 4),
                ("plain", 5),
                ("switch", 6),
                ("link", 7),
                ("composer", 8),
                ("toggle", 9),
            ],
        },
        EnumSpec {
            // THE SEMANTIC ICON VOCABULARY (docs/styling-plan.md D6;
            // DESIGN.md, "Icons want names, not bytes"): an app names a
            // CONCEPT and each backend draws its own platform's glyph.
            // THE IDS ARE APPEND-ONLY, FOREVER: wire values in eight
            // generated bindings and four backends' lowering tables, so
            // a renumber would silently redraw every shipped app's menus.
            // A new concept takes 49.
            name: "symbol",
            variants: &[
                ("add", 1),
                ("remove", 2),
                ("delete", 3),
                ("edit", 4),
                ("done", 5),
                ("close", 6),
                ("search", 7),
                ("settings", 8),
                ("refresh", 9),
                ("info", 10),
                ("warning", 11),
                ("back", 12),
                ("forward", 13),
                ("more", 14),
                ("copy", 15),
                ("paste", 16),
                ("star", 17),
                ("lock", 18),
                ("person", 19),
                ("home", 20),
                ("emoji", 21),
                ("send", 22),
                ("attach", 23),
                ("mic", 24),
                ("image_missing", 25),
                ("play", 26),
                ("pause", 27),
                ("next", 28),
                ("previous", 29),
                ("shuffle", 30),
                ("repeat", 31),
                ("repeat_one", 32),
                ("volume", 33),
                ("queue", 34),
                ("favorite", 35),
                ("muted", 36),
                ("bold", 37),
                ("italic", 38),
                ("underline", 39),
                ("strikethrough", 40),
                ("save", 41),
                ("phone", 42),
                ("video", 43),
                ("mic_off", 44),
                ("video_off", 45),
                ("hang_up", 46),
                ("mark_unread", 47),
                ("archive", 48),
            ],
        },
        EnumSpec {
            name: "source",
            variants: &[("const", 0), ("signal", 1), ("element", 2)],
        },
        EnumSpec {
            name: "rich_attr",
            variants: &[
                ("bold", 1),
                ("italic", 2),
                ("underline", 3),
                ("strike", 4),
                ("code", 5),
                ("link", 6),
                ("block", 7),
                ("list", 8),
                ("indent", 9),
                ("checked", 10),
                ("start", 11),
                ("align", 12),
                ("color", 13),
                ("highlight", 14),
            ],
        },
        EnumSpec {
            // docs/rich-document-plan.md RD2: a `list` run's value.
            name: "list_kind",
            variants: &[("none", 0), ("bullet", 1), ("numbered", 2), ("check", 3)],
        },
        EnumSpec {
            // docs/rich-document-plan.md RD1: an `align` run's value.
            name: "paragraph_align",
            variants: &[("start", 0), ("center", 1), ("end", 2), ("justify", 3)],
        },
        EnumSpec {
            // docs/highlight-plan.md H1, H5: a `highlight` run's value.
            name: "highlight_color",
            variants: &[
                ("none", 0),
                ("yellow", 1),
                ("orange", 2),
                ("pink", 3),
                ("purple", 4),
                ("blue", 5),
                ("green", 6),
            ],
        },
        EnumSpec {
            name: "block_kind",
            variants: &[
                ("body", 0),
                ("heading1", 1),
                ("heading2", 2),
                ("heading3", 3),
                ("quote", 4),
                ("code_block", 5),
            ],
        },
        EnumSpec {
            name: "edit_source",
            variants: &[
                ("user", 0),
                ("ime_commit", 1),
                ("paste", 2),
                ("native_undo", 3),
                ("drop", 4),
            ],
        },
        EnumSpec {
            name: "occurrence",
            variants: &[
                ("pad", 0),
                ("button_clicked", 1),
                ("text_changed", 2),
                ("toggled", 3),
                ("value_changed", 4),
            ],
        },
        EnumSpec {
            // docs/media-plan.md §2: what a player reads, whatever the
            // platform reported (rule 1).
            name: "player_state",
            variants: &[
                ("idle", 0),
                ("loading", 1),
                ("ready", 2),
                ("playing", 3),
                ("paused", 4),
                ("ended", 5),
                ("failed", 6),
            ],
        },
        EnumSpec {
            // docs/media-plan.md §7a: CLOSED; the platform's sentence rides
            // beside it as `detail`.
            name: "media_failure",
            variants: &[
                ("none", 0),
                ("unsupported_codec", 1),
                ("unsupported_container", 2),
                ("not_found", 3),
                ("network", 4),
                ("decode_error", 5),
                ("resources", 6),
                ("timeout", 7),
                // A reader's read for a track its source lacks; never a
                // player's (docs/media-plan.md §8 ruling 4).
                ("no_track", 8),
            ],
        },
        EnumSpec {
            name: "player_command",
            variants: &[("play", 1), ("pause", 2), ("seek", 3)],
        },
        EnumSpec {
            // docs/media-plan.md §8 ruling 4: `keyframe` is the keyframe AT
            // OR BEFORE the time on every platform (the extraction probe's
            // measured common default).
            name: "frame_accuracy",
            variants: &[("keyframe", 0), ("exact", 1)],
        },
        EnumSpec {
            name: "read_outcome",
            variants: &[("completed", 0), ("cancelled", 1), ("failed", 2)],
        },
        EnumSpec {
            // docs/capture-plan.md §2: a capture's states; an interruption
            // ends by itself, a failure does not.
            name: "capture_state",
            variants: &[("idle", 0), ("starting", 1), ("running", 2), ("interrupted", 3), ("failed", 4)],
        },
        EnumSpec {
            // docs/capture-plan.md §2 rule 2: CLOSED, one vocabulary in nine
            // bindings; the platform's sentence rides beside it as `detail`.
            name: "capture_failure",
            variants: &[
                ("none", 0),
                ("denied", 1),
                ("not_found", 2),
                ("in_use", 3),
                ("disconnected", 4),
                ("unsupported", 5),
                ("hardware_error", 6),
                ("timeout", 7),
            ],
        },
        EnumSpec {
            // docs/capture-plan.md §2 rule 3.
            name: "capture_interruption",
            variants: &[("none", 0), ("background", 1), ("another_app", 2), ("system_pressure", 3)],
        },
        EnumSpec {
            // docs/capture-plan.md §5: where a voice output plays.
            name: "voice_route",
            variants: &[("none", 0), ("voice", 1), ("plain", 2), ("synthetic", 3), ("failed", 4)],
        },
        EnumSpec {
            name: "capture_kind",
            variants: &[("camera", 0), ("microphone", 1)],
        },
        EnumSpec {
            // The web's three PermissionState names.
            name: "permission",
            variants: &[("prompt", 0), ("granted", 1), ("denied", 2)],
        },
        EnumSpec {
            name: "camera_facing",
            variants: &[("unknown", 0), ("front", 1), ("back", 2), ("external", 3)],
        },
        EnumSpec {
            name: "capture_command",
            variants: &[("start", 1), ("stop", 2)],
        },
        EnumSpec {
            name: "cprop",
            variants: &[
                ("camera", 1),
                ("microphone", 2),
                ("width", 3),
                ("height", 4),
                ("frame_rate", 5),
                ("muted", 6),
            ],
        },
        EnumSpec {
            // docs/media-plan.md §5, the web's MediaSessionAction names. A
            // session's `actions` mask is 1 << value.
            name: "session_action",
            variants: &[
                ("play", 1),
                ("pause", 2),
                ("stop", 3),
                ("seek_to", 4),
                ("seek_forward", 5),
                ("seek_backward", 6),
                ("next", 7),
                ("previous", 8),
            ],
        },
        EnumSpec {
            name: "playback_state",
            variants: &[("none", 0), ("playing", 1), ("paused", 2)],
        },
        EnumSpec {
            // docs/media-plan.md §3: the video view's fit.
            name: "fit",
            variants: &[("contain", 0), ("cover", 1), ("fill", 2)],
        },
        EnumSpec {
            // docs/network-images-plan.md N2.
            name: "image_phase",
            variants: &[("shown", 0), ("loading", 1), ("failed", 2)],
        },
        EnumSpec {
            // docs/autofill-plan.md A2.
            name: "content_type",
            variants: &[
                ("none", 0),
                ("username", 1),
                ("password", 2),
                ("new_password", 3),
                ("one_time_code", 4),
                ("email", 5),
                ("phone", 6),
            ],
        },
        EnumSpec {
            // docs/media-plan.md §3: which of a player's track lists.
            name: "track_kind",
            variants: &[("audio", 0), ("caption", 1)],
        },
        EnumSpec {
            name: "pprop",
            variants: &[
                ("source", 1),
                ("speed", 2),
                ("volume", 3),
                ("muted", 4),
                ("loop", 5),
                ("captions", 6),
                ("captions_language", 7),
            ],
        },
        EnumSpec {
            name: "command",
            variants: &[("clear", 1), ("focus", 2), ("emoji_picker", 3), ("text_color", 4)],
        },
    ],
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{
        AlertId, AlertSpec, Blob, CollectionId, CommandKind, MenuItemId, MenuItemKind, MenuProp,
        Prop, PropValue, SignalId, TemplateNodeId, TextRange, TxOp, Value, ValueType, WidgetId,
        WidgetKind, WindowId,
    };
    use crate::wire;

    /// A spec-driven generic encoder: what any generated binding does,
    /// expressed once here.
    struct GenericWriter {
        buf: Vec<u8>,
        // The batch's blob table, exactly as a generated binding and
        // the pump keep one: values reference bytes by 1-based index.
        blobs: Vec<std::sync::Arc<[u8]>>,
    }

    enum Arg {
        U32(u32),
        U64(u64),
        Value(Value),
        Values(Vec<Value>),
        VariantSchemas(Vec<Vec<u32>>),
    }

    impl GenericWriter {
        fn record(&mut self, rec: &Record, args: &[Arg]) {
            assert_eq!(rec.fields.len(), args.len(), "{} arity", rec.name);
            let start = self.buf.len();
            self.buf.extend_from_slice(&[0u8; 8]);
            for (field, arg) in rec.fields.iter().zip(args) {
                match (field.ty, arg) {
                    (FieldTy::U32, Arg::U32(v)) => self.buf.extend_from_slice(&v.to_le_bytes()),
                    (FieldTy::U64, Arg::U64(v)) => self.buf.extend_from_slice(&v.to_le_bytes()),
                    (FieldTy::Value, Arg::Value(v)) => self.value(v),
                    (FieldTy::Values, Arg::Values(p)) => {
                        self.buf.extend_from_slice(&(p.len() as u32).to_le_bytes());
                        self.buf.extend_from_slice(&0u32.to_le_bytes());
                        for v in p {
                            self.value(v);
                        }
                    }
                    (FieldTy::VariantSchemas, Arg::VariantSchemas(variants)) => {
                        self.buf
                            .extend_from_slice(&(variants.len() as u32).to_le_bytes());
                        self.buf.extend_from_slice(&0u32.to_le_bytes());
                        for schema in variants {
                            self.buf
                                .extend_from_slice(&(schema.len() as u32).to_le_bytes());
                            for tag in schema {
                                self.buf.extend_from_slice(&tag.to_le_bytes());
                            }
                        }
                        while self.buf.len() % 8 != 0 {
                            self.buf.push(0);
                        }
                    }
                    (ty, _) => panic!("{}.{}: wrong arg for {ty:?}", rec.name, field.name),
                }
            }
            while self.buf.len() % 8 != 0 {
                self.buf.push(0);
            }
            let size = (self.buf.len() - start) as u32;
            self.buf[start..start + 4].copy_from_slice(&size.to_le_bytes());
            self.buf[start + 4..start + 6].copy_from_slice(&rec.kind.to_le_bytes());
        }

        fn value(&mut self, v: &Value) {
            let (ty, payload): (u32, Vec<u8>) = match v {
                Value::Bool(b) => (1, vec![*b as u8]),
                Value::I64(n) => (2, n.to_le_bytes().to_vec()),
                Value::F64(x) => (3, x.to_le_bytes().to_vec()),
                Value::Str(s) => (4, s.as_bytes().to_vec()),
                // What a generated binding writes for a blob: the u64
                // registration handle, never the bytes. The test's
                // decode resolver maps handles back to bytes.
                Value::Blob(b) => {
                    self.blobs.push(b.0.clone());
                    (5, (self.blobs.len() as u64).to_le_bytes().to_vec())
                }
            };
            self.buf.extend_from_slice(&ty.to_le_bytes());
            self.buf.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            self.buf.extend_from_slice(&payload);
            while self.buf.len() % 8 != 0 {
                self.buf.push(0);
            }
        }
    }

    fn tx_record(name: &str) -> &'static Record {
        SPEC.tx.iter().find(|r| r.name == name).unwrap()
    }

    /// The fingerprint is stable and nonzero; a spec edit that failed to
    /// change it would let revisions collide.
    #[test]
    fn spec_hash_is_stable() {
        assert_ne!(hash(), 0);
        assert_eq!(hash(), hash());
    }

    /// Every tx record kind pins to wire.rs's constants.
    #[test]
    fn tx_kinds_match_wire() {
        let pins: &[(&str, u16)] = &[
            ("create_signal", wire::TX_CREATE_SIGNAL),
            ("write_signal", wire::TX_WRITE_SIGNAL),
            ("create_widget", wire::TX_CREATE_WIDGET),
            ("set_property", wire::TX_SET_PROPERTY),
            ("add_child", wire::TX_ADD_CHILD),
            ("mount", wire::TX_MOUNT),
            ("create_collection", wire::TX_CREATE_COLLECTION),
            ("collection_insert", wire::TX_COLLECTION_INSERT),
            ("collection_update", wire::TX_COLLECTION_UPDATE),
            ("collection_remove", wire::TX_COLLECTION_REMOVE),
            ("create_for", wire::TX_CREATE_FOR),
            ("create_when", wire::TX_CREATE_WHEN),
            ("template_end", wire::TX_TEMPLATE_END),
            ("collection_update_field", wire::TX_COLLECTION_UPDATE_FIELD),
            ("collection_move", wire::TX_COLLECTION_MOVE),
            ("variant_case", wire::TX_VARIANT_CASE),
            ("widget_command", wire::TX_WIDGET_COMMAND),
            ("set_window_prop", wire::TX_SET_WINDOW_PROP),
            ("create_window", wire::TX_CREATE_WINDOW),
            ("destroy_window", wire::TX_DESTROY_WINDOW),
            ("show_alert", wire::TX_SHOW_ALERT),
            ("push_entry", wire::TX_PUSH_ENTRY),
            ("pop_entry", wire::TX_POP_ENTRY),
            ("set_entry_prop", wire::TX_SET_ENTRY_PROP),
            ("add_section", wire::TX_ADD_SECTION),
            ("select_section", wire::TX_SELECT_SECTION),
            ("set_section_prop", wire::TX_SET_SECTION_PROP),
            ("menu_item_create", wire::TX_MENU_ITEM_CREATE),
            ("menu_item_append", wire::TX_MENU_ITEM_APPEND),
            ("menubar_append", wire::TX_MENUBAR_APPEND),
            ("context_attach", wire::TX_CONTEXT_ATTACH),
            ("context_attach_node", wire::TX_CONTEXT_ATTACH_NODE),
            ("set_menu_prop", wire::TX_SET_MENU_PROP),
            ("show_file_dialog", wire::TX_SHOW_FILE_DIALOG),
            ("copy", wire::TX_COPY),
            ("read_clipboard", wire::TX_READ_CLIPBOARD),
            ("undo_group", wire::TX_UNDO_GROUP),
            ("highlight_ranges", wire::TX_HIGHLIGHT_RANGES),
            ("select_range", wire::TX_SELECT_RANGE),
            ("reveal_range", wire::TX_REVEAL_RANGE),
            ("show_save_dialog", wire::TX_SHOW_SAVE_DIALOG),
            ("set_brand_accent", wire::TX_SET_BRAND_ACCENT),
            ("set_brand_typeface", wire::TX_SET_BRAND_TYPEFACE),
            ("set_app_identity", wire::TX_SET_APP_IDENTITY),
            ("set_column_headers", wire::TX_SET_COLUMN_HEADERS),
            ("set_drawing", wire::TX_SET_DRAWING),
            ("set_size_policy", wire::TX_SET_SIZE_POLICY),
            ("create_breakpoint", wire::TX_CREATE_BREAKPOINT),
            ("set_drag_source", wire::TX_SET_DRAG_SOURCE),
            ("set_drop_target", wire::TX_SET_DROP_TARGET),
            ("set_reorderable", wire::TX_SET_REORDERABLE),
            ("show_notification", wire::TX_SHOW_NOTIFICATION),
            ("cancel_notification", wire::TX_CANCEL_NOTIFICATION),
            ("declare_link_route", wire::TX_DECLARE_LINK_ROUTE),
            ("set_rich_text", wire::TX_SET_RICH_TEXT),
            ("apply_edit", wire::TX_APPLY_EDIT),
            ("format_text", wire::TX_FORMAT_TEXT),
            ("present_sheet", wire::TX_PRESENT_SHEET),
            ("dismiss_sheet", wire::TX_DISMISS_SHEET),
            ("set_sheet_prop", wire::TX_SET_SHEET_PROP),
            ("scroll_to_row", wire::TX_SCROLL_TO_ROW),
            ("set_badge", wire::TX_SET_BADGE),
            ("create_player", wire::TX_CREATE_PLAYER),
            ("set_player_prop", wire::TX_SET_PLAYER_PROP),
            ("player_command", wire::TX_PLAYER_COMMAND),
            ("release_player", wire::TX_RELEASE_PLAYER),
            ("select_track", wire::TX_SELECT_TRACK),
            ("set_session", wire::TX_SET_SESSION),
            ("open_reader", wire::TX_OPEN_READER),
            ("read_frames", wire::TX_READ_FRAMES),
            ("read_peaks", wire::TX_READ_PEAKS),
            ("cancel_read", wire::TX_CANCEL_READ),
            ("close_reader", wire::TX_CLOSE_READER),
            ("load_image", wire::TX_LOAD_IMAGE),
            ("release_image", wire::TX_RELEASE_IMAGE),
            ("create_capture", wire::TX_CREATE_CAPTURE),
            ("set_capture_prop", wire::TX_SET_CAPTURE_PROP),
            ("capture_command", wire::TX_CAPTURE_COMMAND),
            ("release_capture", wire::TX_RELEASE_CAPTURE),
            ("request_permission", wire::TX_REQUEST_PERMISSION),
            ("watch_capture_devices", wire::TX_WATCH_CAPTURE_DEVICES),
            ("show_toast", wire::TX_SHOW_TOAST),
            ("dismiss_toast", wire::TX_DISMISS_TOAST),
            ("collection_patch_if", wire::TX_COLLECTION_PATCH_IF),
            ("attach_dock", wire::TX_ATTACH_DOCK),
            ("set_dock_player", wire::TX_SET_DOCK_PLAYER),
            ("context_label_node", wire::TX_CONTEXT_LABEL_NODE),
            ("list_font_families", wire::TX_LIST_FONT_FAMILIES),
            ("add_document", wire::TX_ADD_DOCUMENT),
            ("select_document", wire::TX_SELECT_DOCUMENT),
            ("close_document", wire::TX_CLOSE_DOCUMENT),
            ("set_document_prop", wire::TX_SET_DOCUMENT_PROP),
            ("add_region", wire::TX_ADD_REGION),
            ("show_font_dialog", wire::TX_SHOW_FONT_DIALOG),
            ("list_font_faces", wire::TX_LIST_FONT_FACES),
            ("create_voice", wire::TX_CREATE_VOICE),
            ("release_voice", wire::TX_RELEASE_VOICE),
            ("register_typeface", wire::TX_REGISTER_TYPEFACE),
        ];
        assert_eq!(pins.len(), SPEC.tx.len());
        for (name, kind) in pins {
            assert_eq!(tx_record(name).kind, *kind, "{name}");
        }
    }

    #[test]
    fn apply_and_occurrence_kinds_match_wire() {
        let apply: Vec<(&str, u16)> = SPEC.apply.iter().map(|r| (r.name, r.kind)).collect();
        assert_eq!(
            apply,
            vec![
                ("create", wire::APPLY_CREATE),
                ("set_prop", wire::APPLY_SET_PROP),
                ("add_child", wire::APPLY_ADD_CHILD),
                ("mount", wire::APPLY_MOUNT),
                ("move_child", wire::APPLY_MOVE_CHILD),
                ("destroy", wire::APPLY_DESTROY),
                ("command", wire::APPLY_COMMAND),
                ("set_window_prop", wire::APPLY_SET_WINDOW_PROP),
                ("create_window", wire::APPLY_CREATE_WINDOW),
                ("destroy_window", wire::APPLY_DESTROY_WINDOW),
                ("present_alert", wire::APPLY_PRESENT_ALERT),
                ("push_entry", wire::APPLY_PUSH_ENTRY),
                ("pop_entry", wire::APPLY_POP_ENTRY),
                ("set_entry_prop", wire::APPLY_SET_ENTRY_PROP),
                ("add_section", wire::APPLY_ADD_SECTION),
                ("select_section", wire::APPLY_SELECT_SECTION),
                ("set_section_prop", wire::APPLY_SET_SECTION_PROP),
                ("menu_item_create", wire::APPLY_MENU_ITEM_CREATE),
                ("menu_item_append", wire::APPLY_MENU_ITEM_APPEND),
                ("menubar_append", wire::APPLY_MENUBAR_APPEND),
                ("context_attach", wire::APPLY_CONTEXT_ATTACH),
                ("context_attach_node", wire::APPLY_CONTEXT_ATTACH_NODE),
                ("set_menu_prop", wire::APPLY_SET_MENU_PROP),
                ("present_file_dialog", wire::APPLY_PRESENT_FILE_DIALOG),
                ("copy", wire::APPLY_COPY),
                ("read_clipboard", wire::APPLY_READ_CLIPBOARD),
                ("clear_undo", wire::APPLY_CLEAR_UNDO),
                ("highlight_ranges", wire::APPLY_HIGHLIGHT_RANGES),
                ("select_range", wire::APPLY_SELECT_RANGE),
                ("reveal_range", wire::APPLY_REVEAL_RANGE),
                ("present_save_dialog", wire::APPLY_PRESENT_SAVE_DIALOG),
            ("set_brand", wire::APPLY_SET_BRAND),
            ("set_typeface", wire::APPLY_SET_TYPEFACE),
            ("set_app_identity", wire::APPLY_SET_APP_IDENTITY),
                ("set_column_headers", wire::APPLY_SET_COLUMN_HEADERS),
                ("set_drawing", wire::APPLY_SET_DRAWING),
                ("fold", wire::APPLY_FOLD),
                ("set_drag_source", wire::APPLY_SET_DRAG_SOURCE),
                ("set_drop_target", wire::APPLY_SET_DROP_TARGET),
                ("set_reorderable", wire::APPLY_SET_REORDERABLE),
                ("set_rich_text", wire::APPLY_SET_RICH_TEXT),
                ("apply_edit", wire::APPLY_APPLY_EDIT),
                ("format_text", wire::APPLY_FORMAT_TEXT),
                ("present_sheet", wire::APPLY_PRESENT_SHEET),
                ("dismiss_sheet", wire::APPLY_DISMISS_SHEET),
                ("set_sheet_prop", wire::APPLY_SET_SHEET_PROP),
                ("scroll_to_row", wire::APPLY_SCROLL_TO_ROW),
                ("set_badge", wire::APPLY_SET_BADGE),
                ("create_player", wire::APPLY_CREATE_PLAYER),
                ("set_player_prop", wire::APPLY_SET_PLAYER_PROP),
                ("player_command", wire::APPLY_PLAYER_COMMAND),
                ("release_player", wire::APPLY_RELEASE_PLAYER),
                ("set_video_player", wire::APPLY_SET_VIDEO_PLAYER),
                ("set_session", wire::APPLY_SET_SESSION),
                ("select_track", wire::APPLY_SELECT_TRACK),
                ("caption_times", wire::APPLY_CAPTION_TIMES),
                ("open_reader", wire::APPLY_OPEN_READER),
                ("read_frames", wire::APPLY_READ_FRAMES),
                ("read_peaks", wire::APPLY_READ_PEAKS),
                ("cancel_read", wire::APPLY_CANCEL_READ),
                ("close_reader", wire::APPLY_CLOSE_READER),
                ("create_capture", wire::APPLY_CREATE_CAPTURE),
                ("set_capture_prop", wire::APPLY_SET_CAPTURE_PROP),
                ("capture_command", wire::APPLY_CAPTURE_COMMAND),
                ("release_capture", wire::APPLY_RELEASE_CAPTURE),
                ("request_permission", wire::APPLY_REQUEST_PERMISSION),
                ("watch_capture_devices", wire::APPLY_WATCH_CAPTURE_DEVICES),
                ("set_video_capture", wire::APPLY_SET_VIDEO_CAPTURE),
                ("present_toast", wire::APPLY_PRESENT_TOAST),
                ("withdraw_toast", wire::APPLY_WITHDRAW_TOAST),
                ("attach_dock", wire::APPLY_ATTACH_DOCK),
                ("set_dock_player", wire::APPLY_SET_DOCK_PLAYER),
                ("context_label_node", wire::APPLY_CONTEXT_LABEL_NODE),
                ("list_font_families", wire::APPLY_LIST_FONT_FAMILIES),
                ("add_document", wire::APPLY_ADD_DOCUMENT),
                ("select_document", wire::APPLY_SELECT_DOCUMENT),
                ("close_document", wire::APPLY_CLOSE_DOCUMENT),
                ("set_document_prop", wire::APPLY_SET_DOCUMENT_PROP),
                ("add_region", wire::APPLY_ADD_REGION),
                ("present_font_dialog", wire::APPLY_PRESENT_FONT_DIALOG),
                ("list_font_faces", wire::APPLY_LIST_FONT_FACES),
                ("create_voice", wire::APPLY_CREATE_VOICE),
                ("release_voice", wire::APPLY_RELEASE_VOICE),
                ("register_typeface", wire::APPLY_REGISTER_TYPEFACE),
            ]
        );
        // The WHOLE list, not indexed asserts: an indexed pin says
        // nothing about a record appended past its last index.
        let occurrence: Vec<(&str, u16)> =
            SPEC.occurrence.iter().map(|r| (r.name, r.kind)).collect();
        assert_eq!(
            occurrence,
            vec![
                ("button_clicked", crate::ring::REC_BUTTON_CLICKED),
                ("text_changed", crate::ring::REC_TEXT_CHANGED),
                ("toggled", crate::ring::REC_TOGGLED),
                ("value_changed", crate::ring::REC_VALUE_CHANGED),
                ("close_requested", crate::ring::REC_CLOSE_REQUESTED),
                ("window_closed", crate::ring::REC_WINDOW_CLOSED),
                ("alert_result", crate::ring::REC_ALERT_RESULT),
                ("entry_popped", crate::ring::REC_ENTRY_POPPED),
                ("back_requested", crate::ring::REC_BACK_REQUESTED),
                ("section_selected", crate::ring::REC_SECTION_SELECTED),
                ("menu_activated", crate::ring::REC_MENU_ACTIVATED),
                ("menu_toggled", crate::ring::REC_MENU_TOGGLED),
                ("menu_value_changed", crate::ring::REC_MENU_VALUE_CHANGED),
                ("file_dialog_result", crate::ring::REC_FILE_DIALOG_RESULT),
                ("clipboard_result", crate::ring::REC_CLIPBOARD_RESULT),
                ("pasted", crate::ring::REC_PASTED),
                ("undone", crate::ring::REC_UNDONE),
                ("redone", crate::ring::REC_REDONE),
                ("sort_requested", crate::ring::REC_SORT_REQUESTED),
                ("draw_requested", crate::ring::REC_DRAW_REQUESTED),
                ("tick", crate::ring::REC_TICK),
                ("dropped", crate::ring::REC_DROPPED),
                ("drag_ended", crate::ring::REC_DRAG_ENDED),
                ("date_changed", crate::ring::REC_DATE_CHANGED),
                ("time_changed", crate::ring::REC_TIME_CHANGED),
                ("value_committed", crate::ring::REC_VALUE_COMMITTED),
                ("notification_result", crate::ring::REC_NOTIFICATION_RESULT),
                ("link_opened", crate::ring::REC_LINK_OPENED),
                ("text_edited", crate::ring::REC_TEXT_EDITED),
                ("text_formatted", crate::ring::REC_TEXT_FORMATTED),
                ("sheet_dismissed", crate::ring::REC_SHEET_DISMISSED),
                ("dismiss_requested", crate::ring::REC_DISMISS_REQUESTED),
                ("submitted", crate::ring::REC_SUBMITTED),
                ("notification_replied", crate::ring::REC_NOTIFICATION_REPLIED),
                ("fullscreen_changed", crate::ring::REC_FULLSCREEN_CHANGED),
                ("color_changed", crate::ring::REC_COLOR_CHANGED),
                ("range_changed", crate::ring::REC_RANGE_CHANGED),
                ("range_committed", crate::ring::REC_RANGE_COMMITTED),
                ("player_changed", crate::ring::REC_PLAYER_CHANGED),
                ("player_position", crate::ring::REC_PLAYER_POSITION),
                ("seek_completed", crate::ring::REC_SEEK_COMPLETED),
                ("session_action", crate::ring::REC_SESSION_ACTION),
                ("player_tracks", crate::ring::REC_PLAYER_TRACKS),
                ("caption_cue", crate::ring::REC_CAPTION_CUE),
                ("video_visibility", crate::ring::REC_VIDEO_VISIBILITY),
                ("reader_frame", crate::ring::REC_READER_FRAME),
                ("reader_progress", crate::ring::REC_READER_PROGRESS),
                ("reader_peaks", crate::ring::REC_READER_PEAKS),
                ("reader_done", crate::ring::REC_READER_DONE),
                ("image_loaded", crate::ring::REC_IMAGE_LOADED),
                ("capture_changed", crate::ring::REC_CAPTURE_CHANGED),
                ("capture_permission", crate::ring::REC_CAPTURE_PERMISSION),
                ("capture_devices", crate::ring::REC_CAPTURE_DEVICES),
                ("capture_overrun", crate::ring::REC_CAPTURE_OVERRUN),
                ("toast_result", crate::ring::REC_TOAST_RESULT),
                ("image_needed", crate::ring::REC_IMAGE_NEEDED),
                ("image_released", crate::ring::REC_IMAGE_RELEASED),
                ("activated", crate::ring::REC_ACTIVATED),
                ("selection_changed", crate::ring::REC_SELECTION_CHANGED),
                ("font_families", crate::ring::REC_FONT_FAMILIES),
                ("text_selected", crate::ring::REC_TEXT_SELECTED),
                ("document_selected", crate::ring::REC_DOCUMENT_SELECTED),
                ("document_close_requested", crate::ring::REC_DOCUMENT_CLOSE_REQUESTED),
                ("documents_close_requested", crate::ring::REC_DOCUMENTS_CLOSE_REQUESTED),
                ("document_closed", crate::ring::REC_DOCUMENT_CLOSED),
                ("new_document_requested", crate::ring::REC_NEW_DOCUMENT_REQUESTED),
                ("document_moved", crate::ring::REC_DOCUMENT_MOVED),
                ("documents_detached", crate::ring::REC_DOCUMENTS_DETACHED),
                ("font_dialog_result", crate::ring::REC_FONT_DIALOG_RESULT),
                ("font_faces", crate::ring::REC_FONT_FACES),
                ("voice_changed", crate::ring::REC_VOICE_CHANGED),
                ("backup_left", crate::ring::REC_BACKUP_LEFT),
            ]
        );
    }

    /// A BACKEND MAY ONLY UNWRAP A TAG THE CORE PROMISES TO SET — the
    /// scene.rs sibling holds the two CORE paths together, which is not
    /// the same thing: flip `carries_tag` to false and both still agree,
    /// on None, while `tag.expect(...)` aborts on GTK and WinUI, a line
    /// no mac build compiles.
    #[test]
    fn backends_only_unwrap_tags_the_core_sets() {
        let sources: &[(&str, &str)] = &[
            ("gtk.rs", include_str!("gtk.rs")),
            ("winui/mod.rs", include_str!("winui/mod.rs")),
        ];
        // The match is on the kind's name rather than on a list this
        // test would carry.
        let mut seen = 0usize;
        for (file, src) in sources {
            for (i, line) in src.lines().enumerate() {
                let Some(rest) = line.split("expect(\"").nth(1) else {
                    continue;
                };
                let Some(sentence) = rest.split('"').next() else {
                    continue;
                };
                if !sentence.contains("carry a tag") {
                    continue;
                }
                seen += 1;
                // The sentences are English, so the noun is plural AND a
                // two-word kind is two words: match the sentence's opening
                // noun against each kind's spellings rather than making a
                // backend write "entrys" or "datepickers".
                let named = WidgetKind::ALL.iter().find(|k| {
                    let camel = format!("{k:?}");
                    let base = camel.to_lowercase();
                    let mut spaced = String::new();
                    for (i, ch) in camel.chars().enumerate() {
                        if ch.is_uppercase() && i > 0 {
                            spaced.push(' ');
                        }
                        spaced.push(ch.to_ascii_lowercase());
                    }
                    [&base, &spaced].iter().any(|stem| {
                        let plural_y = stem
                            .strip_suffix('y')
                            .map(|head| format!("{head}ies "))
                            .unwrap_or_default();
                        sentence.starts_with(&format!("{stem} "))
                            || sentence.starts_with(&format!("{stem}s "))
                            || sentence.starts_with(&format!("{stem}es "))
                            || (!plural_y.is_empty() && sentence.starts_with(&plural_y))
                    })
                });
                let kind = named.unwrap_or_else(|| {
                    panic!(
                        "kaya: {file}:{} unwraps a tag with the sentence {sentence:?}, \
                         which names no widget kind. A tag `expect` says which kind \
                         it speaks for so this pairing can read it.",
                        i + 1
                    )
                });
                assert!(
                    kind.carries_tag(),
                    "kaya: {file}:{} unwraps the identity tag for {kind:?}, but \
                     WidgetKind::carries_tag says {kind:?} carries none — the core \
                     sends None and this line aborts the process on that backend. \
                     Either the kind reports (add it to carries_tag) or this \
                     backend must handle the absent tag.",
                    i + 1
                );
            }
        }
        // ANTI-VACUITY: this reads source text through a substring, the
        // shape that rots into "always green" when a backend rewords
        // its expects (docs/traps.md).
        assert!(
            seen >= 6,
            "kaya: found only {seen} tag `expect`s across the two backends that \
             have them — this pairing has stopped seeing the lines it exists to \
             check, so it can no longer fail"
        );
    }

    /// `WidgetKind::ALL` IS THE SPEC'S KIND LIST, one entry per variant:
    /// a kind added to the spec and NOT to ALL would join the wire
    /// vocabulary while sitting outside every sweep that walks ALL.
    #[test]
    fn all_widget_kinds_are_the_spec_s_kinds() {
        let kind_enum = SPEC
            .enums
            .iter()
            .find(|e| e.name == "kind")
            .expect("spec has a kind enum");
        assert_eq!(
            WidgetKind::ALL.len(),
            kind_enum.variants.len(),
            "kaya: the spec declares {} widget kinds and WidgetKind::ALL lists {} \
             — a kind added to the spec must join ALL, or every sweep that walks \
             ALL skips it silently",
            kind_enum.variants.len(),
            WidgetKind::ALL.len()
        );
        // Same order, so the pairing below is the spec's own and not a
        // coincidence of two lists that happen to be the same length.
        for (kind, (name, _)) in WidgetKind::ALL.iter().zip(kind_enum.variants) {
            // The variant's snake_case: DatePicker is spelled date_picker.
            let mut spelled = String::new();
            for (i, ch) in format!("{kind:?}").chars().enumerate() {
                if ch.is_uppercase() && i > 0 {
                    spelled.push('_');
                }
                spelled.push(ch.to_ascii_lowercase());
            }
            assert_eq!(
                &spelled, name,
                "kaya: WidgetKind::ALL is out of order with the spec's kind enum \
                 ({spelled} sits where {name} is declared)"
            );
        }
    }

    /// ids, same order — the enum feeds constants, PROPS feeds the
    /// typed setter generation.
    #[test]
    fn props_match_prop_enum() {
        let prop_enum = SPEC
            .enums
            .iter()
            .find(|e| e.name == "prop")
            .expect("spec has a prop enum");
        assert_eq!(PROPS.len(), prop_enum.variants.len());
        for ((name, id, _), (ename, eid)) in PROPS.iter().zip(prop_enum.variants) {
            assert_eq!(name, ename);
            assert_eq!(id, eid);
        }
        let wprop_enum = SPEC
            .enums
            .iter()
            .find(|e| e.name == "wprop")
            .expect("spec has a wprop enum");
        assert_eq!(WINDOW_PROPS.len(), wprop_enum.variants.len());
        for ((name, id, _), (ename, eid)) in WINDOW_PROPS.iter().zip(wprop_enum.variants) {
            assert_eq!(name, ename);
            assert_eq!(id, eid);
        }
        let eprop_enum = SPEC
            .enums
            .iter()
            .find(|e| e.name == "eprop")
            .expect("spec has an eprop enum");
        assert_eq!(ENTRY_PROPS.len(), eprop_enum.variants.len());
        for ((name, id, _), (ename, eid)) in ENTRY_PROPS.iter().zip(eprop_enum.variants) {
            assert_eq!(name, ename);
            assert_eq!(id, eid);
        }
        let shprop_enum = SPEC
            .enums
            .iter()
            .find(|e| e.name == "shprop")
            .expect("spec has a shprop enum");
        assert_eq!(SHEET_PROPS.len(), shprop_enum.variants.len());
        for ((name, id, _), (ename, eid)) in SHEET_PROPS.iter().zip(shprop_enum.variants) {
            assert_eq!(name, ename);
            assert_eq!(id, eid);
        }
        let sprop_enum = SPEC
            .enums
            .iter()
            .find(|e| e.name == "sprop")
            .expect("spec has an sprop enum");
        assert_eq!(SECTION_PROPS.len(), sprop_enum.variants.len());
        for ((name, id, _), (ename, eid)) in SECTION_PROPS.iter().zip(sprop_enum.variants) {
            assert_eq!(name, ename);
            assert_eq!(id, eid);
        }
        let dprop_enum = SPEC
            .enums
            .iter()
            .find(|e| e.name == "dprop")
            .expect("spec has a dprop enum");
        assert_eq!(DOCUMENT_PROPS.len(), dprop_enum.variants.len());
        for ((name, id, _), (ename, eid)) in DOCUMENT_PROPS.iter().zip(dprop_enum.variants) {
            assert_eq!(name, ename);
            assert_eq!(id, eid);
        }
        let pprop_enum = SPEC
            .enums
            .iter()
            .find(|e| e.name == "pprop")
            .expect("spec has a pprop enum");
        assert_eq!(PLAYER_PROPS.len(), pprop_enum.variants.len());
        for ((name, id, _), (ename, eid)) in PLAYER_PROPS.iter().zip(pprop_enum.variants) {
            assert_eq!(name, ename);
            assert_eq!(id, eid);
        }
        let cprop_enum = SPEC
            .enums
            .iter()
            .find(|e| e.name == "cprop")
            .expect("spec has a cprop enum");
        assert_eq!(CAPTURE_PROPS.len(), cprop_enum.variants.len());
        for ((name, id, _), (ename, eid)) in CAPTURE_PROPS.iter().zip(cprop_enum.variants) {
            assert_eq!(name, ename);
            assert_eq!(id, eid);
        }
        let mprop_enum = SPEC
            .enums
            .iter()
            .find(|e| e.name == "mprop")
            .expect("spec has an mprop enum");
        assert_eq!(MENU_PROPS.len(), mprop_enum.variants.len());
        for ((name, id, _), (ename, eid)) in MENU_PROPS.iter().zip(mprop_enum.variants) {
            assert_eq!(name, ename);
            assert_eq!(id, eid);
        }
    }

    #[test]
    fn enums_match_wire() {
        for e in SPEC.enums {
            for (name, value) in e.variants {
                let expected = match (e.name, *name) {
                    ("value", "bool") => wire::VALUE_BOOL,
                    ("value", "i64") => wire::VALUE_I64,
                    ("value", "f64") => wire::VALUE_F64,
                    ("value", "str") => wire::VALUE_STR,
                    ("value", "blob") => wire::VALUE_BLOB,
                    ("kind", "column") => wire::KIND_COLUMN,
                    ("kind", "button") => wire::KIND_BUTTON,
                    ("kind", "label") => wire::KIND_LABEL,
                    ("kind", "entry") => wire::KIND_ENTRY,
                    ("kind", "row") => wire::KIND_ROW,
                    ("kind", "checkbox") => wire::KIND_CHECKBOX,
                    ("kind", "slider") => wire::KIND_SLIDER,
                    ("kind", "image") => wire::KIND_IMAGE,
                    ("kind", "scroll") => wire::KIND_SCROLL,
                    ("kind", "progress") => wire::KIND_PROGRESS,
                    ("kind", "select") => wire::KIND_SELECT,
                    ("kind", "radio") => wire::KIND_RADIO,
                    ("kind", "grid") => wire::KIND_GRID,
                    ("kind", "textarea") => wire::KIND_TEXTAREA,
                    ("kind", "canvas") => wire::KIND_CANVAS,
                    ("kind", "date_picker") => wire::KIND_DATE_PICKER,
                    ("kind", "time_picker") => wire::KIND_TIME_PICKER,
                    ("kind", "labeled") => wire::KIND_LABELED,
                    ("kind", "search") => wire::KIND_SEARCH,
                    ("kind", "number_field") => wire::KIND_NUMBER_FIELD,
                    ("kind", "secure_field") => wire::KIND_SECURE_FIELD,
                    ("kind", "segmented") => wire::KIND_SEGMENTED,
                    ("kind", "expander") => wire::KIND_EXPANDER,
                    ("kind", "surface") => wire::KIND_SURFACE,
                    ("kind", "icon") => wire::KIND_ICON,
                    ("kind", "layers") => wire::KIND_LAYERS,
                    ("kind", "color_picker") => wire::KIND_COLOR_PICKER,
                    ("kind", "range") => wire::KIND_RANGE,
                    ("kind", "video") => wire::KIND_VIDEO,
                    ("player_state", _) => canvas_pin(wire::PLAYER_STATES, name),
                    ("media_failure", _) => canvas_pin(wire::MEDIA_FAILURES, name),
                    ("player_command", _) => canvas_pin(wire::PLAYER_COMMANDS, name),
                    ("session_action", _) => canvas_pin(wire::SESSION_ACTIONS, name),
                    ("playback_state", _) => canvas_pin(wire::PLAYBACK_STATES, name),
                    ("fit", _) => canvas_pin(wire::FITS, name),
                    ("image_phase", _) => canvas_pin(wire::IMAGE_PHASES, name),
                    ("ground", _) => canvas_pin(wire::GROUNDS, name),
                    ("shape", _) => canvas_pin(wire::SHAPES, name),
                    ("place", _) => canvas_pin(wire::PLACES, name),
                    ("content_type", _) => canvas_pin(wire::CONTENT_TYPES, name),
                    ("pprop", _) => canvas_pin(wire::PPROPS, name),
                    ("track_kind", _) => canvas_pin(wire::TRACK_KINDS, name),
                    ("frame_accuracy", _) => canvas_pin(wire::FRAME_ACCURACIES, name),
                    ("read_outcome", _) => canvas_pin(wire::READ_OUTCOMES, name),
                    ("capture_state", _) => canvas_pin(wire::CAPTURE_STATES, name),
                    ("capture_failure", _) => canvas_pin(wire::CAPTURE_FAILURES, name),
                    ("capture_interruption", _) => canvas_pin(wire::CAPTURE_INTERRUPTIONS, name),
                    ("capture_kind", _) => canvas_pin(wire::CAPTURE_KINDS, name),
                    ("permission", _) => canvas_pin(wire::PERMISSIONS, name),
                    ("camera_facing", _) => canvas_pin(wire::CAMERA_FACINGS, name),
                    ("capture_command", _) => canvas_pin(wire::CAPTURE_COMMANDS, name),
                    ("cprop", _) => canvas_pin(wire::CPROPS, name),
                    ("voice_route", _) => canvas_pin(wire::VOICE_ROUTES, name),
                    ("draw_op", _) => canvas_pin(wire::DRAW_OPS, name),
                    ("paint", _) => canvas_pin(wire::PAINTS, name),
                    ("fill_rule", _) => canvas_pin(wire::FILL_RULES, name),
                    ("text_align", _) => canvas_pin(wire::TEXT_ALIGNS, name),
                    ("text_baseline", _) => canvas_pin(wire::TEXT_BASELINES, name),
                    ("size_policy", _) => canvas_pin(wire::SIZE_POLICIES, name),
                    ("rich_attr", _) => canvas_pin(wire::RICH_ATTRS, name),
                    ("block_kind", _) => canvas_pin(wire::BLOCK_KINDS, name),
                    ("list_kind", _) => canvas_pin(wire::LIST_KINDS, name),
                    ("paragraph_align", _) => canvas_pin(wire::PARAGRAPH_ALIGNS, name),
                    ("highlight_color", _) => canvas_pin(wire::HIGHLIGHT_COLORS, name),
                    ("edit_source", _) => canvas_pin(wire::EDIT_SOURCES, name),
                    ("prop", "text") => wire::PROP_TEXT,
                    ("prop", "checked") => wire::PROP_CHECKED,
                    ("prop", "value") => wire::PROP_VALUE,
                    ("prop", "min") => wire::PROP_MIN,
                    ("prop", "max") => wire::PROP_MAX,
                    ("prop", "source") => wire::PROP_SOURCE,
                    ("prop", "grow") => wire::PROP_GROW,
                    ("prop", "spacing") => wire::PROP_SPACING,
                    ("prop", "align") => wire::PROP_ALIGN,
                    ("prop", "indeterminate") => wire::PROP_INDETERMINATE,
                    ("prop", "columns") => wire::PROP_COLUMNS,
                    ("prop", "a11y_id") => wire::PROP_A11Y_ID,
                    ("prop", "a11y_label") => wire::PROP_A11Y_LABEL,
                    ("prop", "a11y_hint") => wire::PROP_A11Y_HINT,
                    ("prop", "accepts") => wire::PROP_ACCEPTS,
                    ("prop", "role") => wire::PROP_ROLE,
                    ("prop", "inset") => wire::PROP_INSET,
                    ("prop", "axis") => wire::PROP_AXIS,
                    ("prop", "date") => wire::PROP_DATE,
                    ("prop", "time") => wire::PROP_TIME,
                    ("prop", "min_date") => wire::PROP_MIN_DATE,
                    ("prop", "max_date") => wire::PROP_MAX_DATE,
                    ("prop", "minute_step") => wire::PROP_MINUTE_STEP,
                    ("prop", "step") => wire::PROP_STEP,
                    ("prop", "tick_spacing") => wire::PROP_TICK_SPACING,
                    ("prop", "help") => wire::PROP_HELP,
                    ("prop", "fill") => wire::PROP_FILL,
                    ("prop", "min_column_width") => wire::PROP_MIN_COLUMN_WIDTH,
                    ("prop", "wrap") => wire::PROP_WRAP,
                    ("prop", "placeholder") => wire::PROP_PLACEHOLDER,
                    ("prop", "href") => wire::PROP_HREF,
                    ("prop", "rich") => wire::PROP_RICH,
                    ("prop", "own_undo") => wire::PROP_OWN_UNDO,
                    ("prop", "can_undo") => wire::PROP_CAN_UNDO,
                    ("prop", "can_redo") => wire::PROP_CAN_REDO,
                    ("prop", "document") => wire::PROP_DOCUMENT,
                    ("prop", "submits") => wire::PROP_SUBMITS,
                    ("prop", "filled") => wire::PROP_FILLED,
                    ("prop", "follows_end") => wire::PROP_FOLLOWS_END,
                    ("prop", "max_lines") => wire::PROP_MAX_LINES,
                    ("prop", "symbol") => wire::PROP_SYMBOL,
                    ("prop", "max_width") => wire::PROP_MAX_WIDTH,
                    ("prop", "max_height") => wire::PROP_MAX_HEIGHT,
                    ("prop", "color") => wire::PROP_COLOR,
                    ("prop", "alpha") => wire::PROP_ALPHA,
                    ("prop", "low") => wire::PROP_LOW,
                    ("prop", "high") => wire::PROP_HIGH,
                    ("prop", "min_gap") => wire::PROP_MIN_GAP,
                    ("prop", "low_label") => wire::PROP_LOW_LABEL,
                    ("prop", "high_label") => wire::PROP_HIGH_LABEL,
                    ("prop", "fit") => wire::PROP_FIT,
                    ("prop", "player") => wire::PROP_PLAYER,
                    ("prop", "capture") => wire::PROP_CAPTURE,
                    ("prop", "aspect") => wire::PROP_ASPECT,
                    ("prop", "format") => wire::PROP_FORMAT,
                    ("prop", "content_type") => wire::PROP_CONTENT_TYPE,
                    ("prop", "revealed") => wire::PROP_REVEALED,
                    ("prop", "revealable") => wire::PROP_REVEALABLE,
                    ("prop", "summary") => wire::PROP_SUMMARY,
                    ("prop", "expanded") => wire::PROP_EXPANDED,
                    ("prop", "bleed") => wire::PROP_BLEED,
                    ("prop", "phase") => wire::PROP_PHASE,
                    ("prop", "ground") => wire::PROP_GROUND,
                    ("prop", "shape") => wire::PROP_SHAPE,
                    ("prop", "selected") => wire::PROP_SELECTED,
                    ("prop", "tint") => wire::PROP_TINT,
                    ("prop", "activatable") => wire::PROP_ACTIVATABLE,
                    ("prop", "hidden") => wire::PROP_HIDDEN,
                    ("prop", "line_numbers") => wire::PROP_LINE_NUMBERS,
                    ("prop", "monospaced") => wire::PROP_MONOSPACED,
                    ("prop", "family") => wire::PROP_FAMILY,
                    ("prop", "text_scale") => wire::PROP_TEXT_SCALE,
                    ("prop", "font_weight") => wire::PROP_FONT_WEIGHT,
                    ("prop", "font_italic") => wire::PROP_FONT_ITALIC,
                    ("prop", "font_width") => wire::PROP_FONT_WIDTH,
                    ("prop", "inset_x") => wire::PROP_INSET_X,
                    ("prop", "titled") => wire::PROP_TITLED,
                    ("prop", "place") => wire::PROP_PLACE,
                    ("wprop", "title") => wire::WPROP_TITLE,
                    ("wprop", "width") => wire::WPROP_WIDTH,
                    ("wprop", "height") => wire::WPROP_HEIGHT,
                    ("wprop", "veto_close") => wire::WPROP_VETO_CLOSE,
                    ("wprop", "panes") => wire::WPROP_PANES,
                    ("wprop", "dirty") => wire::WPROP_DIRTY,
                    ("wprop", "inset") => wire::WPROP_INSET,
                    ("wprop", "sections_presentation") => wire::WPROP_SECTIONS_PRESENTATION,
                    ("wprop", "appearance") => wire::WPROP_APPEARANCE,
                    ("wprop", "remember_frame") => wire::WPROP_REMEMBER_FRAME,
                    ("wprop", "fullscreen") => wire::WPROP_FULLSCREEN,
                    ("wprop", "new_document") => wire::WPROP_NEW_DOCUMENT,
                    ("dprop", "title") => wire::DPROP_TITLE,
                    ("dprop", "tooltip") => wire::DPROP_TOOLTIP,
                    ("dprop", "dirty") => wire::DPROP_DIRTY,
                    ("dprop", "intercept_close") => wire::DPROP_INTERCEPT_CLOSE,
                    ("region_edge", "leading") => wire::REGION_EDGE_LEADING,
                    ("region_edge", "trailing") => wire::REGION_EDGE_TRAILING,
                    ("region_edge", "bottom") => wire::REGION_EDGE_BOTTOM,
                    ("eprop", "title") => wire::EPROP_TITLE,
                    ("eprop", "intercept_back") => wire::EPROP_INTERCEPT_BACK,
                    ("shprop", "title") => wire::SHPROP_TITLE,
                    ("shprop", "intercept_dismiss") => wire::SHPROP_INTERCEPT_DISMISS,
                    ("shprop", "detent") => wire::SHPROP_DETENT,
                    ("detent", "medium") => wire::DETENT_MEDIUM,
                    ("detent", "large") => wire::DETENT_LARGE,
                    ("sprop", "title") => wire::SPROP_TITLE,
                    ("sprop", "icon") => wire::SPROP_ICON,
                    ("sprop", "symbol") => wire::SPROP_SYMBOL,
                    ("sprop", "badge") => wire::SPROP_BADGE,
                    ("menu_kind", "menu") => wire::MENU_KIND_MENU,
                    ("menu_kind", "action") => wire::MENU_KIND_ACTION,
                    ("menu_kind", "toggle") => wire::MENU_KIND_TOGGLE,
                    ("menu_kind", "radio_group") => wire::MENU_KIND_RADIO_GROUP,
                    ("menu_kind", "radio_option") => wire::MENU_KIND_RADIO_OPTION,
                    ("menu_kind", "separator") => wire::MENU_KIND_SEPARATOR,
                    ("mprop", "label") => wire::MPROP_LABEL,
                    ("mprop", "enabled") => wire::MPROP_ENABLED,
                    ("mprop", "checked") => wire::MPROP_CHECKED,
                    ("mprop", "value") => wire::MPROP_VALUE,
                    ("mprop", "icon") => wire::MPROP_ICON,
                    ("mprop", "primary") => wire::MPROP_PRIMARY,
                    ("mprop", "shortcut") => wire::MPROP_SHORTCUT,
                    ("mprop", "role") => wire::MPROP_ROLE,
                    ("mprop", "symbol") => wire::MPROP_SYMBOL,
                    ("mprop", "swipe") => wire::MPROP_SWIPE,
                    ("mprop", "keyboard_bar") => wire::MPROP_KEYBOARD_BAR,
                    ("swipe", "leading") => wire::SWIPE_LEADING,
                    ("swipe", "trailing") => wire::SWIPE_TRAILING,
                    ("swipe", "leading_full") => wire::SWIPE_LEADING_FULL,
                    ("swipe", "trailing_full") => wire::SWIPE_TRAILING_FULL,
                    ("sections_presentation", "auto") => wire::SECTIONS_PRESENTATION_AUTO,
                    ("sections_presentation", "bar") => wire::SECTIONS_PRESENTATION_BAR,
                    ("sections_presentation", "sidebar") => {
                        wire::SECTIONS_PRESENTATION_SIDEBAR
                    }
                    ("appearance", "system") => wire::APPEARANCE_SYSTEM,
                    ("appearance", "light") => wire::APPEARANCE_LIGHT,
                    ("appearance", "dark") => wire::APPEARANCE_DARK,
                    ("alert_choice", "action0") => wire::ALERT_CHOICE_ACTION0,
                    ("alert_choice", "action1") => wire::ALERT_CHOICE_ACTION1,
                    ("alert_choice", "cancel") => wire::ALERT_CHOICE_CANCEL,
                    ("notification_outcome", "activated") => wire::NOTIFICATION_OUTCOME_ACTIVATED,
                    ("notification_outcome", "refused") => wire::NOTIFICATION_OUTCOME_REFUSED,
                    ("notification_outcome", "replied") => wire::NOTIFICATION_OUTCOME_REPLIED,
                    ("backup_answer", "restore") => wire::BACKUP_ANSWER_RESTORE,
                    ("backup_answer", "discard") => wire::BACKUP_ANSWER_DISCARD,
                    ("toast_duration", "short") => wire::TOAST_DURATION_SHORT,
                    ("toast_duration", "long") => wire::TOAST_DURATION_LONG,
                    ("toast_action", "none") => wire::TOAST_ACTION_NONE,
                    ("toast_action", "app") => wire::TOAST_ACTION_APP,
                    ("toast_action", "undo") => wire::TOAST_ACTION_UNDO,
                    ("toast_outcome", "action") => wire::TOAST_OUTCOME_ACTION,
                    ("toast_outcome", "closed") => wire::TOAST_OUTCOME_CLOSED,
                    ("axis", "horizontal") => wire::AXIS_HORIZONTAL,
                    ("axis", "vertical") => wire::AXIS_VERTICAL,
                    ("size_class", "none") => wire::SIZE_CLASS_NONE,
                    ("size_class", "compact") => wire::SIZE_CLASS_COMPACT,
                    ("size_class", "regular") => wire::SIZE_CLASS_REGULAR,
                    ("align", "start") => wire::ALIGN_START,
                    ("align", "center") => wire::ALIGN_CENTER,
                    ("align", "end") => wire::ALIGN_END,
                    ("align", "stretch") => wire::ALIGN_STRETCH,
                    ("align", "baseline") => wire::ALIGN_BASELINE,
                    ("command", "clear") => wire::COMMAND_CLEAR,
                    ("command", "focus") => wire::COMMAND_FOCUS,
                    ("command", "emoji_picker") => wire::COMMAND_EMOJI_PICKER,
                    ("command", "text_color") => wire::COMMAND_TEXT_COLOR,
                    ("source", "const") => wire::SOURCE_CONST,
                    ("source", "signal") => wire::SOURCE_SIGNAL,
                    ("source", "element") => wire::SOURCE_ELEMENT,
                    ("occurrence", "pad") => crate::ring::REC_PAD as u32,
                    ("occurrence", "button_clicked") => crate::ring::REC_BUTTON_CLICKED as u32,
                    ("occurrence", "text_changed") => crate::ring::REC_TEXT_CHANGED as u32,
                    ("occurrence", "toggled") => crate::ring::REC_TOGGLED as u32,
                    ("occurrence", "value_changed") => crate::ring::REC_VALUE_CHANGED as u32,
                    ("drag_op", "none") => wire::DRAG_OP_NONE,
                    ("drag_op", "copy") => wire::DRAG_OP_COPY,
                    ("drag_op", "move") => wire::DRAG_OP_MOVE,
                    ("clip", "text") => wire::CLIP_TEXT,
                    ("clip", "html") => wire::CLIP_HTML,
                    ("clip", "image") => wire::CLIP_IMAGE,
                    ("clip", "files") => wire::CLIP_FILES,
                    ("clip", "custom") => wire::CLIP_CUSTOM,
                    ("role", "destructive") => wire::ROLE_DESTRUCTIVE,
                    ("role", "prominent") => wire::ROLE_PROMINENT,
                    ("role", "heading") => wire::ROLE_HEADING,
                    ("role", "caption") => wire::ROLE_CAPTION,
                    ("role", "plain") => wire::ROLE_PLAIN,
                    ("role", "switch") => wire::ROLE_SWITCH,
                    ("role", "link") => wire::ROLE_LINK,
                    ("role", "composer") => wire::ROLE_COMPOSER,
                    ("role", "toggle") => wire::ROLE_TOGGLE,
                    ("tint", "accent") => wire::TINT_ACCENT,
                    ("tint", "success") => wire::TINT_SUCCESS,
                    ("tint", "warning") => wire::TINT_WARNING,
                    ("tint", "critical") => wire::TINT_CRITICAL,
                    ("tint", "neutral") => wire::TINT_NEUTRAL,
                    ("tint", "none") => wire::TINT_NONE,
                    ("tint", "overlay") => wire::TINT_OVERLAY,
                    ("tint", "color") => wire::TINT_COLOR,
                    ("tint", "overlay_fade") => wire::TINT_OVERLAY_FADE,
                    ("symbol", "add") => wire::SYMBOL_ADD,
                    ("symbol", "remove") => wire::SYMBOL_REMOVE,
                    ("symbol", "delete") => wire::SYMBOL_DELETE,
                    ("symbol", "edit") => wire::SYMBOL_EDIT,
                    ("symbol", "done") => wire::SYMBOL_DONE,
                    ("symbol", "close") => wire::SYMBOL_CLOSE,
                    ("symbol", "search") => wire::SYMBOL_SEARCH,
                    ("symbol", "settings") => wire::SYMBOL_SETTINGS,
                    ("symbol", "refresh") => wire::SYMBOL_REFRESH,
                    ("symbol", "info") => wire::SYMBOL_INFO,
                    ("symbol", "warning") => wire::SYMBOL_WARNING,
                    ("symbol", "back") => wire::SYMBOL_BACK,
                    ("symbol", "forward") => wire::SYMBOL_FORWARD,
                    ("symbol", "more") => wire::SYMBOL_MORE,
                    ("symbol", "copy") => wire::SYMBOL_COPY,
                    ("symbol", "paste") => wire::SYMBOL_PASTE,
                    ("symbol", "star") => wire::SYMBOL_STAR,
                    ("symbol", "lock") => wire::SYMBOL_LOCK,
                    ("symbol", "person") => wire::SYMBOL_PERSON,
                    ("symbol", "home") => wire::SYMBOL_HOME,
                    ("symbol", "emoji") => wire::SYMBOL_EMOJI,
                    ("symbol", "send") => wire::SYMBOL_SEND,
                    ("symbol", "attach") => wire::SYMBOL_ATTACH,
                    ("symbol", "mic") => wire::SYMBOL_MIC,
                    ("symbol", "image_missing") => wire::SYMBOL_IMAGE_MISSING,
                    ("symbol", "play") => wire::SYMBOL_PLAY,
                    ("symbol", "pause") => wire::SYMBOL_PAUSE,
                    ("symbol", "next") => wire::SYMBOL_NEXT,
                    ("symbol", "previous") => wire::SYMBOL_PREVIOUS,
                    ("symbol", "shuffle") => wire::SYMBOL_SHUFFLE,
                    ("symbol", "repeat") => wire::SYMBOL_REPEAT,
                    ("symbol", "repeat_one") => wire::SYMBOL_REPEAT_ONE,
                    ("symbol", "volume") => wire::SYMBOL_VOLUME,
                    ("symbol", "queue") => wire::SYMBOL_QUEUE,
                    ("symbol", "favorite") => wire::SYMBOL_FAVORITE,
                    ("symbol", "muted") => wire::SYMBOL_MUTED,
                    ("symbol", "bold") => wire::SYMBOL_BOLD,
                    ("symbol", "italic") => wire::SYMBOL_ITALIC,
                    ("symbol", "underline") => wire::SYMBOL_UNDERLINE,
                    ("symbol", "strikethrough") => wire::SYMBOL_STRIKETHROUGH,
                    ("symbol", "save") => wire::SYMBOL_SAVE,
                    ("symbol", "phone") => wire::SYMBOL_PHONE,
                    ("symbol", "video") => wire::SYMBOL_VIDEO,
                    ("symbol", "mic_off") => wire::SYMBOL_MIC_OFF,
                    ("symbol", "video_off") => wire::SYMBOL_VIDEO_OFF,
                    ("symbol", "hang_up") => wire::SYMBOL_HANG_UP,
                    ("symbol", "mark_unread") => wire::SYMBOL_MARK_UNREAD,
                    ("symbol", "archive") => wire::SYMBOL_ARCHIVE,
                    ("file_mode", "read") => wire::FILE_MODE_READ,
                    ("file_mode", "write") => wire::FILE_MODE_WRITE,
                    ("file_mode", "read_write") => wire::FILE_MODE_READ_WRITE,
                    ("file_content", "any") => wire::FILE_CONTENT_ANY,
                    ("file_content", "images") => wire::FILE_CONTENT_IMAGES,
                    ("platform", "mac") => wire::PLATFORM_MAC,
                    ("platform", "ios") => wire::PLATFORM_IOS,
                    ("platform", "linux") => wire::PLATFORM_LINUX,
                    ("platform", "windows") => wire::PLATFORM_WINDOWS,
                    ("platform", "android") => wire::PLATFORM_ANDROID,
                    other => panic!("unpinned enum variant {other:?}"),
                };
                assert_eq!(*value, expected, "{}::{}", e.name, name);
            }
        }
    }

    /// Look one canvas enum variant up in wire.rs's own (value, name)
    /// table BY NAME, so a variant the table does not carry fails here
    /// rather than resolving to some other variant's number.
    fn canvas_pin(table: &[(i64, &str)], name: &str) -> u32 {
        let (value, _) = table
            .iter()
            .find(|(_, n)| *n == name)
            .unwrap_or_else(|| panic!("wire.rs's table carries no {name:?}"));
        u32::try_from(*value).expect("a canvas enum value is a small non-negative number")
    }

    /// The numeric vocabularies that ride the wire as i64 are each spelled
    /// TWICE — the spec's enum and wire.rs's (value, name) table, which the
    /// core's refusals and every diagnostic print from. enums_match_wire
    /// pins the VALUES; this pins the NAMES and the COVERAGE, because a
    /// drifted name leaves a refusal naming what the app never wrote.
    #[test]
    fn canvas_names_match_the_spec_enums() {
        let pairs: &[(&str, &[(i64, &str)])] = &[
            ("draw_op", wire::DRAW_OPS),
            ("paint", wire::PAINTS),
            ("fill_rule", wire::FILL_RULES),
            ("text_align", wire::TEXT_ALIGNS),
            ("text_baseline", wire::TEXT_BASELINES),
            ("size_policy", wire::SIZE_POLICIES),
            ("rich_attr", wire::RICH_ATTRS),
            ("block_kind", wire::BLOCK_KINDS),
            ("list_kind", wire::LIST_KINDS),
            ("paragraph_align", wire::PARAGRAPH_ALIGNS),
            ("highlight_color", wire::HIGHLIGHT_COLORS),
            ("edit_source", wire::EDIT_SOURCES),
            ("player_state", wire::PLAYER_STATES),
            ("media_failure", wire::MEDIA_FAILURES),
            ("player_command", wire::PLAYER_COMMANDS),
            ("session_action", wire::SESSION_ACTIONS),
            ("playback_state", wire::PLAYBACK_STATES),
            ("fit", wire::FITS),
            ("image_phase", wire::IMAGE_PHASES),
            ("ground", wire::GROUNDS),
            ("shape", wire::SHAPES),
            ("place", wire::PLACES),
            ("content_type", wire::CONTENT_TYPES),
            ("pprop", wire::PPROPS),
            ("track_kind", wire::TRACK_KINDS),
            ("frame_accuracy", wire::FRAME_ACCURACIES),
            ("read_outcome", wire::READ_OUTCOMES),
            ("capture_state", wire::CAPTURE_STATES),
            ("capture_failure", wire::CAPTURE_FAILURES),
            ("capture_interruption", wire::CAPTURE_INTERRUPTIONS),
            ("capture_kind", wire::CAPTURE_KINDS),
            ("permission", wire::PERMISSIONS),
            ("camera_facing", wire::CAMERA_FACINGS),
            ("capture_command", wire::CAPTURE_COMMANDS),
            ("cprop", wire::CPROPS),
            ("voice_route", wire::VOICE_ROUTES),
        ];
        for (enum_name, table) in pairs {
            let e = SPEC
                .enums
                .iter()
                .find(|e| e.name == *enum_name)
                .unwrap_or_else(|| panic!("spec has a {enum_name} enum"));
            assert_eq!(e.variants.len(), table.len(), "{enum_name} coverage");
            for ((name, value), (id, table_name)) in e.variants.iter().zip(*table) {
                assert_eq!(name, table_name, "{enum_name} name drift at id {id}");
                assert_eq!(i64::from(*value), *id, "{enum_name} id drift at {name}");
            }
        }
        // Nothing outside a table resolves, including the neighbours and
        // the negative a signed wire slot can carry.
        for (table, outside) in [
            (wire::DRAW_OPS, [0i64, 9, -1].as_slice()),
            (wire::PAINTS, &[0, 10, -1]),
            (wire::FILL_RULES, &[-1, 2, 3]),
            (wire::TEXT_ALIGNS, &[-1, 3, 4]),
            (wire::TEXT_BASELINES, &[-1, 4, 5]),
            (wire::SIZE_POLICIES, &[-1, 4, 5]),
            (wire::RICH_ATTRS, &[-1, 0, 15]),
            (wire::LIST_KINDS, &[-1, 4, 5]),
            (wire::PARAGRAPH_ALIGNS, &[-1, 4, 5]),
            (wire::HIGHLIGHT_COLORS, &[-1, 7, 8]),
            (wire::BLOCK_KINDS, &[-1, 6, 7]),
            (wire::EDIT_SOURCES, &[-1, 5, 6]),
        ] {
            for value in outside {
                assert_eq!(wire::vocab_name(table, *value), None, "{value} resolved");
            }
        }
    }

    /// The media records (docs/media-plan.md): what a binding writes from
    /// the spec is what the core reads, and the core's own encoder agrees.
    #[test]
    fn media_records_round_trip_through_wire() {
        use crate::protocol::{Artwork, PlaybackState, PlayerCommand, PlayerId, PlayerProp, SessionSpec, TrackKind};
        let mut w = GenericWriter { buf: Vec::new(), blobs: Vec::new() };
        let s = |t: &str| Arg::Value(Value::from(t));
        w.record(tx_record("create_player"), &[Arg::U64(4)]);
        w.record(tx_record("set_player_prop"), &[Arg::U64(4), Arg::U32(1), Arg::U32(0), s("media/a.mp4")]);
        w.record(
            tx_record("set_player_prop"),
            &[Arg::U64(4), Arg::U32(3), Arg::U32(0), Arg::Value(Value::F64(0.5))],
        );
        w.record(tx_record("player_command"), &[Arg::U64(4), Arg::U32(3), Arg::U32(0), Arg::U64(1500)]);
        w.record(tx_record("select_track"), &[Arg::U64(4), Arg::U32(1), Arg::U32(2)]);
        w.record(tx_record("set_player_prop"), &[Arg::U64(4), Arg::U32(6), Arg::U32(0), s("media/captions.vtt")]);
        w.record(
            tx_record("set_session"),
            &[Arg::U64(4), Arg::U32(1 << 7), Arg::U32(2), s("T"), s("A"), s("B"), s("")],
        );
        w.record(
            tx_record("set_session"),
            &[Arg::U64(4), Arg::U32(0), Arg::U32(0), s(""), s(""), s(""), s("covers/cover-600.jpg")],
        );
        w.record(tx_record("release_player"), &[Arg::U64(4)]);
        let want = vec![
            TxOp::CreatePlayer { player: PlayerId(4) },
            TxOp::SetPlayerProp { player: PlayerId(4), prop: PlayerProp::Source, value: Value::from("media/a.mp4") },
            TxOp::SetPlayerProp { player: PlayerId(4), prop: PlayerProp::Volume, value: Value::F64(0.5) },
            TxOp::PlayerCommand { player: PlayerId(4), command: PlayerCommand::Seek(1500) },
            TxOp::SelectTrack { player: PlayerId(4), kind: TrackKind::Caption, index: 2 },
            TxOp::SetPlayerProp {
                player: PlayerId(4),
                prop: PlayerProp::Captions,
                value: Value::from("media/captions.vtt"),
            },
            TxOp::SetSession(SessionSpec {
                player: Some(PlayerId(4)),
                actions: 1 << 7,
                playback_state: PlaybackState::Paused,
                title: "T".into(),
                artist: "A".into(),
                album: "B".into(),
                artwork: Artwork::None,
            }),
            TxOp::SetSession(SessionSpec {
                player: Some(PlayerId(4)),
                artwork: Artwork::Asset("covers/cover-600.jpg".into()),
                ..SessionSpec::default()
            }),
            TxOp::ReleasePlayer { player: PlayerId(4) },
        ];
        let decoded = wire::decode_transaction(&w.buf);
        assert_eq!(format!("{decoded:?}"), format!("{want:?}"));
        let mut ours = wire::Writer::new();
        for op in &want {
            ours.tx_op(op);
        }
        assert_eq!(ours.into_bytes(), w.buf, "the core's encoder and the spec's disagree");
    }

    /// The reader's and the images' records (docs/media-plan.md §8), the
    /// media records' round trip one feature over.
    #[test]
    fn reader_records_round_trip_through_wire() {
        use crate::protocol::{FrameAccuracy, ImageId, ReadId, ReaderId};
        let mut w = GenericWriter { buf: Vec::new(), blobs: Vec::new() };
        let ms = |v: &[i64]| Arg::Values(v.iter().map(|t| Value::I64(*t)).collect());
        w.record(tx_record("open_reader"), &[Arg::U64(2), Arg::Value(Value::from("media/a.mp4"))]);
        w.record(
            tx_record("read_frames"),
            &[
                Arg::U64(2),
                Arg::U64(9),
                Arg::U64(40),
                Arg::U32(1),
                Arg::U32(80),
                Arg::U32(0),
                Arg::U32(0),
                ms(&[480, 1480]),
            ],
        );
        w.record(tx_record("read_peaks"), &[Arg::U64(2), Arg::U64(10), Arg::U32(480), Arg::U32(0)]);
        w.record(tx_record("cancel_read"), &[Arg::U64(2), Arg::U64(10)]);
        w.record(tx_record("close_reader"), &[Arg::U64(2)]);
        w.record(tx_record("load_image"), &[Arg::U64(7), Arg::Value(Value::I64(3))]);
        w.record(tx_record("release_image"), &[Arg::U64(7)]);
        let want = vec![
            TxOp::OpenReader { reader: ReaderId(2), source: Value::from("media/a.mp4") },
            TxOp::ReadFrames {
                reader: ReaderId(2),
                read: ReadId(9),
                first_image: ImageId(40),
                accuracy: FrameAccuracy::Exact,
                max_size: (80, 0),
                times_ms: vec![480, 1480],
            },
            TxOp::ReadPeaks { reader: ReaderId(2), read: ReadId(10), samples_per_pair: 480 },
            TxOp::CancelRead { reader: ReaderId(2), read: ReadId(10) },
            TxOp::CloseReader { reader: ReaderId(2) },
            TxOp::LoadImage { image: ImageId(7), source: Value::I64(3) },
            TxOp::ReleaseImage { image: ImageId(7) },
        ];
        let decoded = wire::decode_transaction(&w.buf);
        assert_eq!(format!("{decoded:?}"), format!("{want:?}"));
        let mut ours = wire::Writer::new();
        for op in &want {
            ours.tx_op(op);
        }
        assert_eq!(ours.into_bytes(), w.buf, "the core's encoder and the spec's disagree");
    }

    /// The capture's records (docs/capture-plan.md §2), the reader's round
    /// trip one feature over.
    /// docs/network-images-plan.md N7: the conditional row write.
    #[test]
    fn patch_if_round_trips_through_wire() {
        let mut w = GenericWriter { buf: Vec::new(), blobs: Vec::new() };
        w.record(
            tx_record("collection_patch_if"),
            &[
                Arg::U64(3),
                Arg::Values(vec![Value::from("album")]),
                Arg::Value(Value::from("t1")),
                Arg::U32(0),
                Arg::U32(0),
                Arg::Value(Value::from("http://h/a.jpg")),
                Arg::Values(vec![Value::I64(2), Value::I64(1)]),
                Arg::Values(vec![Value::I64(0), Value::from("ok")]),
            ],
        );
        let want = vec![TxOp::CollectionPatchIf {
            id: CollectionId(3),
            path: vec![Value::from("album")],
            key: Value::from("t1"),
            variant: 0,
            guard_field: 0,
            guard: Value::from("http://h/a.jpg"),
            changes: vec![(2, Value::I64(0)), (1, Value::from("ok"))],
        }];
        let decoded = wire::decode_transaction(&w.buf);
        assert_eq!(format!("{decoded:?}"), format!("{want:?}"));
        let mut ours = wire::Writer::new();
        for op in &want {
            ours.tx_op(op);
        }
        assert_eq!(ours.into_bytes(), w.buf, "the core's encoder and the spec's disagree");
    }

    #[test]
    fn toast_records_round_trip_through_wire() {
        use crate::protocol::{ToastAction, ToastDuration, ToastId, ToastSpec};
        let mut w = GenericWriter { buf: Vec::new(), blobs: Vec::new() };
        w.record(
            tx_record("show_toast"),
            &[
                Arg::U64(0),
                Arg::U64(4),
                Arg::U32(wire::TOAST_DURATION_LONG),
                Arg::U32(wire::TOAST_ACTION_UNDO),
                Arg::Value(Value::from("Deleted Milk")),
                Arg::Value(Value::from("Undo")),
            ],
        );
        w.record(tx_record("dismiss_toast"), &[Arg::U64(4)]);
        let want = vec![
            TxOp::ShowToast(ToastSpec {
                window: WindowId(0),
                toast: ToastId(4),
                duration: ToastDuration::Long,
                action: ToastAction::Undo,
                text: "Deleted Milk".into(),
                action_label: "Undo".into(),
            }),
            TxOp::DismissToast(ToastId(4)),
        ];
        let decoded = wire::decode_transaction(&w.buf);
        assert_eq!(format!("{decoded:?}"), format!("{want:?}"));
        let mut ours = wire::Writer::new();
        for op in &want {
            ours.tx_op(op);
        }
        assert_eq!(ours.into_bytes(), w.buf, "the core's encoder and the spec's disagree");
    }

    #[test]
    fn capture_records_round_trip_through_wire() {
        use crate::protocol::{CaptureCommand, CaptureId, CaptureKind, CaptureProp};
        let mut w = GenericWriter { buf: Vec::new(), blobs: Vec::new() };
        w.record(tx_record("create_capture"), &[Arg::U64(3)]);
        w.record(
            tx_record("set_capture_prop"),
            &[Arg::U64(3), Arg::U32(1), Arg::U32(0), Arg::Value(Value::from("kaya-synthetic-camera-1"))],
        );
        w.record(tx_record("set_capture_prop"), &[Arg::U64(3), Arg::U32(5), Arg::U32(0), Arg::Value(Value::F64(30.0))]);
        w.record(tx_record("set_capture_prop"), &[Arg::U64(3), Arg::U32(6), Arg::U32(0), Arg::Value(Value::Bool(true))]);
        w.record(tx_record("capture_command"), &[Arg::U64(3), Arg::U32(1), Arg::U32(0)]);
        w.record(tx_record("capture_command"), &[Arg::U64(3), Arg::U32(2), Arg::U32(0)]);
        w.record(tx_record("request_permission"), &[Arg::U32(1), Arg::U32(0)]);
        w.record(tx_record("watch_capture_devices"), &[Arg::U32(1), Arg::U32(0)]);
        w.record(tx_record("release_capture"), &[Arg::U64(3)]);
        let want = vec![
            TxOp::CreateCapture { capture: CaptureId(3) },
            TxOp::SetCaptureProp {
                capture: CaptureId(3),
                prop: CaptureProp::Camera,
                value: Value::from("kaya-synthetic-camera-1"),
            },
            TxOp::SetCaptureProp { capture: CaptureId(3), prop: CaptureProp::FrameRate, value: Value::F64(30.0) },
            TxOp::SetCaptureProp { capture: CaptureId(3), prop: CaptureProp::Muted, value: Value::Bool(true) },
            TxOp::CaptureCommand { capture: CaptureId(3), command: CaptureCommand::Start },
            TxOp::CaptureCommand { capture: CaptureId(3), command: CaptureCommand::Stop },
            TxOp::RequestPermission { kind: CaptureKind::Microphone },
            TxOp::WatchCaptureDevices { on: true },
            TxOp::ReleaseCapture { capture: CaptureId(3) },
        ];
        let decoded = wire::decode_transaction(&w.buf);
        assert_eq!(format!("{decoded:?}"), format!("{want:?}"));
        let mut ours = wire::Writer::new();
        for op in &want {
            ours.tx_op(op);
        }
        assert_eq!(ours.into_bytes(), w.buf, "the core's encoder and the spec's disagree");
    }

    /// wire::SYMBOLS is a SECOND spelling of the symbol vocabulary — the
    /// (id, name) table the root's wall and every diagnostic print from.
    /// enums_match_wire pins the VALUES; this pins the NAMES, because a
    /// drifted name leaves the wall naming a concept the app never wrote.
    #[test]
    fn symbol_names_match_the_spec_enum() {
        let e = SPEC
            .enums
            .iter()
            .find(|e| e.name == "symbol")
            .expect("spec has a symbol enum");
        assert_eq!(e.variants.len(), wire::SYMBOLS.len());
        for ((name, value), (id, table_name)) in e.variants.iter().zip(wire::SYMBOLS) {
            assert_eq!(name, table_name, "symbol name drift at id {id}");
            assert_eq!(value, id, "symbol id drift at {name}");
            assert_eq!(wire::symbol_name(i64::from(*value)), Some(*name));
        }
        // Nothing outside the table resolves, including the off-by-one
        // neighbours and the negative a signed wire slot can carry.
        assert_eq!(wire::symbol_name(0), None);
        assert_eq!(wire::symbol_name(49), None);
        assert_eq!(wire::symbol_name(-1), None);
    }

    /// Encode every fixed-layout tx record through the spec and decode
    /// through wire.rs: what a generated binding writes is what the core
    /// reads.
    #[test]
    fn spec_encoding_round_trips_through_wire() {
        let mut w = GenericWriter { buf: Vec::new(), blobs: Vec::new() };
        w.record(
            tx_record("create_signal"),
            &[Arg::U64(1), Arg::Value(Value::from("step 0"))],
        );
        w.record(
            tx_record("create_widget"),
            &[Arg::U64(2), Arg::U32(wire::KIND_BUTTON), Arg::U32(0)],
        );
        w.record(
            tx_record("create_collection"),
            &[
                Arg::U64(3),
                // A sum: Note{Str} | Todo{Str, Bool} — the record
                // collection is the one-variant case of this encoding.
                Arg::VariantSchemas(vec![
                    vec![wire::VALUE_STR],
                    vec![wire::VALUE_STR, wire::VALUE_BOOL],
                ]),
            ],
        );
        w.record(
            tx_record("collection_insert"),
            &[
                Arg::U64(3),
                Arg::Values(vec![Value::from("g1")]),
                Arg::Value(Value::from("a")),
                Arg::U32(1),
                Arg::U32(0),
                Arg::Values(vec![Value::from("send report"), Value::Bool(false)]),
            ],
        );
        w.record(
            tx_record("collection_update_field"),
            &[
                Arg::U64(3),
                Arg::Values(vec![Value::from("g1")]),
                Arg::Value(Value::from("a")),
                Arg::U32(1),
                Arg::U32(1),
                Arg::Value(Value::Bool(true)),
            ],
        );
        w.record(tx_record("variant_case"), &[Arg::U32(1), Arg::U32(0)]);
        w.record(
            tx_record("collection_remove"),
            &[
                Arg::U64(3),
                Arg::Values(vec![]),
                Arg::Value(Value::from("g1")),
            ],
        );
        w.record(tx_record("create_for"), &[Arg::U64(4), Arg::U64(3)]);
        w.record(tx_record("template_end"), &[]);
        w.record(tx_record("mount"), &[Arg::U64(0), Arg::U64(2)]);
        w.record(
            tx_record("widget_command"),
            &[Arg::U64(2), Arg::U32(wire::COMMAND_FOCUS), Arg::U32(0)],
        );
        w.record(
            tx_record("show_alert"),
            &[
                Arg::U64(0),
                Arg::U64(9),
                Arg::U32(2),
                Arg::U32(0),
                Arg::Value(Value::from("delete item?")),
                Arg::Value(Value::from("this cannot be undone")),
                Arg::Value(Value::from("Delete")),
                Arg::Value(Value::from("Archive")),
                Arg::Value(Value::from("Keep")),
            ],
        );

        w.record(tx_record("present_sheet"), &[Arg::U64(0), Arg::U64(11)]);
        {
            let start = w.buf.len();
            w.buf.extend_from_slice(&[0u8; 8]);
            w.buf.extend_from_slice(&11u64.to_le_bytes());
            w.buf.extend_from_slice(&wire::SHPROP_DETENT.to_le_bytes());
            w.buf.extend_from_slice(&wire::SOURCE_CONST.to_le_bytes());
            w.value(&Value::I64(i64::from(wire::DETENT_MEDIUM)));
            let size = (w.buf.len() - start) as u32;
            w.buf[start..start + 4].copy_from_slice(&size.to_le_bytes());
            w.buf[start + 4..start + 6].copy_from_slice(&wire::TX_SET_SHEET_PROP.to_le_bytes());
        }
        w.record(tx_record("dismiss_sheet"), &[Arg::U64(11)]);
        w.record(tx_record("push_entry"), &[Arg::U64(0), Arg::U64(7)]);
        // set_entry_prop carries the SET_PROPERTY variable tail after
        // its fixed fields — spliced by hand, as a generated helper
        // would (the set_property arm below is the same shape).
        {
            let start = w.buf.len();
            w.buf.extend_from_slice(&[0u8; 8]);
            w.buf.extend_from_slice(&7u64.to_le_bytes());
            w.buf.extend_from_slice(&wire::EPROP_TITLE.to_le_bytes());
            w.buf.extend_from_slice(&wire::SOURCE_CONST.to_le_bytes());
            w.value(&Value::from("detail"));
            let size = (w.buf.len() - start) as u32;
            w.buf[start..start + 4].copy_from_slice(&size.to_le_bytes());
            w.buf[start + 4..start + 6].copy_from_slice(&wire::TX_SET_ENTRY_PROP.to_le_bytes());
        }
        w.record(tx_record("pop_entry"), &[Arg::U64(0)]);

        // Menus: a bar catalog (File > Save), a context attach on a live
        // widget and a template node, and a const-tail set_menu_prop.
        w.record(
            tx_record("menu_item_create"),
            &[Arg::U64(100), Arg::U32(wire::MENU_KIND_ACTION), Arg::U32(0)],
        );
        w.record(
            tx_record("menu_item_create"),
            &[Arg::U64(101), Arg::U32(wire::MENU_KIND_MENU), Arg::U32(0)],
        );
        w.record(tx_record("menu_item_append"), &[Arg::U64(101), Arg::U64(100)]);
        w.record(tx_record("menubar_append"), &[Arg::U64(0), Arg::U64(101)]);
        w.record(tx_record("context_attach"), &[Arg::U64(5), Arg::U64(101)]);
        w.record(tx_record("context_attach_node"), &[Arg::U64(8), Arg::U64(101)]);
        w.record(
            tx_record("context_label_node"),
            &[Arg::U64(8), Arg::U64(100), Arg::U32(0), Arg::U32(1)],
        );
        // set_menu_prop carries the SET_PROPERTY variable tail (spliced
        // by hand, as a generated helper would).
        {
            let start = w.buf.len();
            w.buf.extend_from_slice(&[0u8; 8]);
            w.buf.extend_from_slice(&100u64.to_le_bytes());
            w.buf.extend_from_slice(&wire::MPROP_LABEL.to_le_bytes());
            w.buf.extend_from_slice(&wire::SOURCE_CONST.to_le_bytes());
            w.value(&Value::from("Save"));
            let size = (w.buf.len() - start) as u32;
            w.buf[start..start + 4].copy_from_slice(&size.to_le_bytes());
            w.buf[start + 4..start + 6].copy_from_slice(&wire::TX_SET_MENU_PROP.to_le_bytes());
        }

        // Text ranges: a two-range declaration through the Values list,
        // then the two single-range commands. The offsets are UTF-8 BYTE
        // offsets — this test proves the ENCODING round-trips; the core's
        // validation and unit conversion are scene.rs's tests.
        w.record(
            tx_record("highlight_ranges"),
            &[
                Arg::U64(2),
                Arg::U32(2),
                Arg::U32(0),
                Arg::Values(vec![
                    Value::I64(4),
                    Value::I64(9),
                    Value::I64(20),
                    Value::I64(25),
                ]),
            ],
        );
        w.record(tx_record("select_range"), &[Arg::U64(2), Arg::U64(20), Arg::U64(25)]);
        w.record(tx_record("reveal_range"), &[Arg::U64(2), Arg::U64(20), Arg::U64(25)]);
        w.record(tx_record("scroll_to_row"), &[Arg::U64(4), Arg::Value(Value::Str("m10".into()))]);

        // The brand typeface. The PAIR SHAPE is what this proves: the
        // spec says `platforms` is one Values field and wire.rs reads
        // it in twos, and nothing but a round trip holds the two
        // readings together.
        w.record(
            tx_record("set_brand_typeface"),
            &[
                Arg::U32(0),
                Arg::U32(0),
                Arg::Value(Value::from("Georgia")),
                Arg::Values(vec![
                    Value::I64(i64::from(wire::PLATFORM_LINUX)),
                    Value::from("DejaVu Serif"),
                    Value::I64(i64::from(wire::PLATFORM_ANDROID)),
                    Value::from("serif"),
                ]),
                Arg::Value(Value::from("")),
            ],
        );

        // The app identity: no icon — mask bit 0 clear and an empty Str
        // riding the always-written blob slot. Written through the SAME
        // generic writer as the typeface, because two records claiming
        // one shape have to decode through one reader to prove it.
        w.record(
            tx_record("set_app_identity"),
            &[
                Arg::U32(0),
                Arg::U32(0),
                Arg::Value(Value::from("Aurora Notes")),
                Arg::Value(Value::from("")),
            ],
        );

        let ops = wire::decode_transaction(&w.buf);
        let expected: Vec<TxOp> = vec![
            TxOp::CreateSignal {
                id: SignalId(1),
                initial: Value::from("step 0"),
            },
            TxOp::CreateWidget {
                id: WidgetId(2),
                kind: WidgetKind::Button,
            },
            TxOp::CreateCollection {
                id: CollectionId(3),
                variants: vec![
                    vec![ValueType::Str],
                    vec![ValueType::Str, ValueType::Bool],
                ],
            },
            TxOp::CollectionInsert {
                id: CollectionId(3),
                path: vec![Value::from("g1")],
                key: Value::from("a"),
                variant: 1,
                record: vec![Value::from("send report"), Value::Bool(false)],
            },
            TxOp::CollectionUpdateField {
                id: CollectionId(3),
                path: vec![Value::from("g1")],
                key: Value::from("a"),
                variant: 1,
                field: 1,
                value: Value::Bool(true),
            },
            TxOp::VariantCase { variant: 1 },
            TxOp::CollectionRemove {
                id: CollectionId(3),
                path: vec![],
                key: Value::from("g1"),
            },
            TxOp::CreateFor {
                id: 4,
                collection: CollectionId(3),
            },
            TxOp::TemplateEnd,
            TxOp::Mount {
                window: WindowId(0),
                root: WidgetId(2),
            },
            TxOp::WidgetCommand {
                widget: WidgetId(2),
                command: CommandKind::Focus,
            },
            TxOp::ShowAlert(AlertSpec {
                window: WindowId(0),
                alert: AlertId(9),
                title: "delete item?".into(),
                message: "this cannot be undone".into(),
                actions: vec!["Delete".into(), "Archive".into()],
                cancel: "Keep".into(),
            }),
            TxOp::PresentSheet {
                parent: WindowId(0),
                sheet: WindowId(11),
            },
            TxOp::SetSheetProp {
                sheet: WindowId(11),
                prop: crate::protocol::SheetProp::Detent,
                value: PropValue::Const(Value::I64(i64::from(wire::DETENT_MEDIUM))),
            },
            TxOp::DismissSheet { sheet: WindowId(11) },
            TxOp::PushEntry {
                window: WindowId(0),
                entry: WindowId(7),
            },
            TxOp::SetEntryProp {
                entry: WindowId(7),
                prop: crate::protocol::EntryProp::Title,
                value: PropValue::Const(Value::from("detail")),
            },
            TxOp::PopEntry {
                window: WindowId(0),
            },
            TxOp::MenuItemCreate {
                item: MenuItemId(100),
                kind: MenuItemKind::Action,
            },
            TxOp::MenuItemCreate {
                item: MenuItemId(101),
                kind: MenuItemKind::Menu,
            },
            TxOp::MenuItemAppend {
                parent: MenuItemId(101),
                child: MenuItemId(100),
            },
            TxOp::MenubarAppend {
                window: WindowId(0),
                item: MenuItemId(101),
            },
            TxOp::ContextAttach {
                widget: WidgetId(5),
                item: MenuItemId(101),
            },
            TxOp::ContextAttachNode {
                node: TemplateNodeId(8),
                item: MenuItemId(101),
            },
            TxOp::ContextLabelNode {
                node: TemplateNodeId(8),
                item: MenuItemId(100),
                level: 0,
                field: 1,
            },
            TxOp::SetMenuProp {
                item: MenuItemId(100),
                prop: MenuProp::Label,
                value: PropValue::Const(Value::from("Save")),
            },
            TxOp::HighlightRanges {
                widget: WidgetId(2),
                ranges: vec![TextRange::new(4, 9), TextRange::new(20, 25)],
            },
            TxOp::SelectRange {
                widget: WidgetId(2),
                range: TextRange::new(20, 25),
            },
            TxOp::RevealRange {
                widget: WidgetId(2),
                range: TextRange::new(20, 25),
            },
            TxOp::ScrollToRow {
                widget: WidgetId(4),
                key: Value::Str("m10".into()),
            },
            TxOp::SetBrandTypeface(crate::protocol::TypefaceRequest {
                family: "Georgia".into(),
                platforms: vec![
                    (wire::PLATFORM_LINUX, "DejaVu Serif".into()),
                    (wire::PLATFORM_ANDROID, "serif".into()),
                ],
                font: None,
            }),
            TxOp::SetAppIdentity(crate::protocol::AppIdentity {
                name: "Aurora Notes".into(),
                icon: None,
            }),
        ];
        assert_eq!(ops.len(), expected.len());
        for (a, b) in ops.iter().zip(expected.iter()) {
            assert_eq!(format!("{a:?}"), format!("{b:?}"));
        }
        // And the variable-tail record, one arm per source.
        let mut w = GenericWriter { buf: Vec::new(), blobs: Vec::new() };
        w.record(
            tx_record("set_property"),
            &[Arg::U64(2), Arg::U32(wire::PROP_TEXT), Arg::U32(wire::SOURCE_CONST)],
        );
        // Splice the const tail in by hand, as a generated helper would.
        let mut buf = w.buf;
        buf.truncate(buf.len()); // record already padded; rebuild with tail
        let mut w = GenericWriter { buf: Vec::new(), blobs: Vec::new() };
        let start = 0;
        w.buf.extend_from_slice(&[0u8; 8]);
        w.buf.extend_from_slice(&2u64.to_le_bytes());
        w.buf.extend_from_slice(&wire::PROP_TEXT.to_le_bytes());
        w.buf.extend_from_slice(&wire::SOURCE_CONST.to_le_bytes());
        w.value(&Value::from("step"));
        let size = (w.buf.len() - start) as u32;
        w.buf[0..4].copy_from_slice(&size.to_le_bytes());
        w.buf[4..6].copy_from_slice(&wire::TX_SET_PROPERTY.to_le_bytes());
        match &wire::decode_transaction(&w.buf)[0] {
            TxOp::SetProperty {
                widget,
                prop,
                value: PropValue::Const(v),
            } => {
                assert_eq!(*widget, WidgetId(2));
                assert_eq!(*prop, Prop::Text);
                assert_eq!(*v, Value::from("step"));
            }
            other => panic!("wrong op: {other:?}"),
        }
    }

    /// THE MASK AND THE SLOT MAY NOT DISAGREE: a clear mask bit with a
    /// real blob in the font slot would drop the brand's licensed face
    /// with no error anywhere. wire.rs dies on the disagreement, and
    /// the record below is exactly what a buggy encoder would emit.
    #[test]
    #[should_panic(expected = "carries a font blob but its mask")]
    fn typeface_mask_slot_disagreement_is_loud() {
        let mut w = GenericWriter { buf: Vec::new(), blobs: Vec::new() };
        w.record(
            tx_record("set_brand_typeface"),
            &[
                Arg::U32(0), // mask bit 0 CLEAR: "no font present"
                Arg::U32(0),
                Arg::Value(Value::from("Sora")),
                Arg::Values(vec![]),
                // ...while the always-written slot carries a real blob.
                Arg::Value(Value::Blob(Blob::from(&b"not a font"[..]))),
            ],
        );
        let blobs = w.blobs.clone();
        wire::decode_transaction_with_blobs(&w.buf, &move |h| {
            blobs.get(h as usize - 1).cloned()
        });
    }

    /// THE IDENTITY'S SLOT, THE SAME WALL: the record copies the
    /// typeface's mask-plus-always-written-slot convention, so a clear
    /// mask bit over a real blob would drop the app's MARK silently.
    #[test]
    #[should_panic(expected = "carries an icon blob but its mask")]
    fn identity_mask_slot_disagreement_is_loud() {
        let mut w = GenericWriter { buf: Vec::new(), blobs: Vec::new() };
        w.record(
            tx_record("set_app_identity"),
            &[
                Arg::U32(0), // mask bit 0 CLEAR: "no icon present"
                Arg::U32(0),
                Arg::Value(Value::from("Aurora Notes")),
                // ...while the always-written slot carries a real blob.
                Arg::Value(Value::Blob(Blob::from(&b"not an icon"[..]))),
            ],
        );
        let blobs = w.blobs.clone();
        wire::decode_transaction_with_blobs(&w.buf, &move |h| {
            blobs.get(h as usize - 1).cloned()
        });
    }
}
