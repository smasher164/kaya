// kaya's idiomatic surface for C#, over the runtime (Kaya.cs) and the
// generated wire vocabulary (KayaWire.cs). See DESIGN.md's binding
// conventions. Dispatch runs on the app thread; the core never calls
// into the guest.

using System;
using System.Collections.Generic;
using System.IO;
using System.Runtime.CompilerServices;
using System.Threading;
using System.Threading.Tasks;

readonly struct Signal
{
    /// Mint a derived signal: recomputed when the source is written, the
    /// write batched into the same transaction.
    public Signal Derive(Func<object, object> compute)
    {
        var app = KayaApp.Ambient
            ?? throw new InvalidOperationException(
                "kaya: a derived signal is minted inside a transaction (build or handler)");
        var tx = app.CurrentTx ?? throw new InvalidOperationException(
            "kaya: a derived signal is minted inside a transaction (build or handler)");
        var source = this;
        var d = tx.Signal(compute(app.SignalMirrors[source.Id]));
        tx.RegisterSignalDep(source.Id, t =>
        {
            object v = compute(app.SignalMirrors[source.Id]);
            if (!Equals(v, app.SignalMirrors[d.Id]))
                t.Write(d, v);
        });
        return d;
    }

    /// The derive vocabulary (the cross-language canon: eq, ne, lt, fmt).
    public Signal Eq(object other) => Derive(v => ValuesEqual(v, other));

    public Signal Ne(object other) => Derive(v => !ValuesEqual(v, other));

    public Signal Lt(object other) => Derive(v => CompareValues(v, other) < 0);

    public Signal Gt(object other) => Derive(v => CompareValues(v, other) > 0);

    public Signal Le(object other) => Derive(v => CompareValues(v, other) <= 0);

    public Signal Ge(object other) => Derive(v => CompareValues(v, other) >= 0);

    public Signal Fmt(string template) => Derive(v => string.Format(template, v));

    // Wire scalars compare across numeric representations: a guest that
    // wrote an int and compares to a long must not get a silent false.
    static bool IsNumber(object v) =>
        v is sbyte or byte or short or ushort or int or uint or long or ulong
            or float or double or decimal;

    static bool ValuesEqual(object a, object b) =>
        IsNumber(a) && IsNumber(b)
            ? Convert.ToDouble(a) == Convert.ToDouble(b)
            : Equals(a, b);

    static int CompareValues(object a, object b) =>
        IsNumber(a) && IsNumber(b)
            ? Convert.ToDouble(a).CompareTo(Convert.ToDouble(b))
            : Comparer<object>.Default.Compare(a, b);

    // The documented sharp edge: == no longer answers identity, so
    // `signal == null` mints a derived — reference checks use `is null`,
    // which bypasses user operators.
    public static Signal operator ==(Signal s, object v) => s.Eq(v);

    public static Signal operator !=(Signal s, object v) => s.Ne(v);

    public static Signal operator <(Signal s, object v) => s.Lt(v);

    public static Signal operator >(Signal s, object v) => s.Gt(v);

    public static Signal operator <=(Signal s, object v) => s.Le(v);

    public static Signal operator >=(Signal s, object v) => s.Ge(v);

    public override bool Equals(object? obj) => obj is Signal other && Id == other.Id;

    public override int GetHashCode() => Id.GetHashCode();

    internal readonly ulong Id;

    internal Signal(ulong id) => Id = id;
}

/// A live widget: exactly one thing on screen.
readonly struct Widget
{
    internal readonly ulong Id;

    internal Widget(ulong id) => Id = id;

    /// <summary>THIS CANVAS REFUSES COERCION: it draws at its viewbox and
    /// is placed in whatever track layout gives it, never adapting to it
    /// (docs/canvas-plan.md §3.2.1, ruling 2). A canvas that declares
    /// nothing is `scale`, which has no spelling on purpose.</summary>
    public Widget Fixed()
    {
        KayaApp.AmbientTx("Fixed()").SizePolicy(this, KayaWire.SizePolicyFixed);
        return this;
    }

    /// <summary>This image, video view or canvas extends past the window's
    /// inset and the safe area to the window's edge on each side it
    /// touches, never under the keyboard (docs/safe-area-plan.md A3). Live
    /// zone only: Node has no Bleed (A16).</summary>
    public Widget Bleed()
    {
        KayaApp.AmbientTx("Bleed()").SetBleed(this);
        return this;
    }

    /// <summary>THIS CANVAS'S DRAWING IS A FUNCTION OF ITS SIZE: `f` is
    /// handed the size layout assigned, which becomes the viewbox it draws
    /// in, and the core takes back what it drew for that size. Registering
    /// the handler and declaring the policy are ONE act
    /// (docs/canvas-plan.md §3.2.1). The binding answers inside a
    /// transaction IT opens (tools/check-ambient-tx.py).</summary>
    public Widget OnDraw(Action<Draw, Viewbox> f)
    {
        var tx = KayaApp.AmbientTx("OnDraw()");
        tx.App.RegisterDraw(this, (d, size, _) => f(d, size));
        tx.SizePolicy(this, KayaWire.SizePolicyRedraw);
        return this;
    }

    /// <summary>The same, on the platform's FRAME CLOCK: `f` is handed the
    /// assigned size and the frame's time in seconds. A tick canvas is a
    /// redraw canvas too — the core asks it once before its first frame.
    /// THE TIME IS THE PLATFORM'S; a guest that reads its own clock
    /// re-imports the jitter the frame time exists to remove.</summary>
    public Widget OnTick(Action<Draw, Viewbox, double> f)
    {
        var tx = KayaApp.AmbientTx("OnTick()");
        tx.App.RegisterDraw(this, f);
        tx.SizePolicy(this, KayaWire.SizePolicyTick);
        return this;
    }
}

/// A half-open span, Start up to but not including Stop, in UTF-8 BYTE
/// offsets — kaya's unit on the wire, where a .NET index counts UTF-16
/// code units and the disagreement is silent (docs/traps.md, "A range
/// offset is a UTF-8 BYTE offset"); `In` converts. The core refuses
/// endpoints out of order, past the end or inside a character; a split
/// GRAPHEME CLUSTER is accepted (docs/ranges-units.md).
readonly struct TextRange
{
    internal readonly ulong Start;
    internal readonly ulong Stop;

    internal TextRange(ulong start, ulong stop)
    {
        Start = start;
        Stop = stop;
    }

    /// Empty: a caret, or a span the fold clipped away.
    internal bool IsEmpty => Start >= Stop;

    /// Covers one UTF-8 byte offset (half-open, so Stop does not).
    internal bool Covers(ulong at) => Start <= at && at < Stop;

    /// The same span `by` bytes along; the splice's arithmetic, so the
    /// runs move with the text rather than being rebuilt at every site.
    internal TextRange Shifted(long by) =>
        new TextRange((ulong)((long)Start + by), (ulong)((long)Stop + by));

    /// The same span with one end moved.
    internal TextRange WithStart(ulong start) => new TextRange(start, Stop);

    internal TextRange WithStop(ulong stop) => new TextRange(Start, stop);

    /// The range covering `length` .NET chars from `index` — the
    /// conversion from C#'s unit into kaya's. The text is an argument
    /// rather than remembered state: a byte offset means nothing without
    /// the string it indexes.
    public static TextRange In(string text, int index, int length)
    {
        if (text == null)
            throw new ArgumentNullException(
                nameof(text), "kaya: a range is measured against the text it indexes");
        if (index < 0 || length < 0 || index > text.Length - length)
            throw new ArgumentOutOfRangeException(
                nameof(index),
                $"kaya: range {index}..{index + (long)length} is outside a text of "
                    + $"{text.Length} chars");
        ulong start = ByteOffset(text, index);
        return new TextRange(start, start + Utf8Length(text, index, length));
    }

    /// Offsets that are ALREADY UTF-8 byte offsets — for an app whose
    /// positions came out of something byte-oriented rather than out of
    /// a .NET string.
    public static TextRange Bytes(long start, long stop)
    {
        if (start < 0 || stop < 0)
            throw new ArgumentOutOfRangeException(
                nameof(start), $"kaya: a text range offset is negative ({start}..{stop})");
        if (start > stop)
            throw new ArgumentOutOfRangeException(
                nameof(start), $"kaya: a text range runs {start}..{stop}, a reversed span");
        return new TextRange((ulong)start, (ulong)stop);
    }

    static ulong ByteOffset(string text, int at) =>
        Utf8Length(text, 0, at);

    static ulong Utf8Length(string text, int at, int length)
    {
        // A .NET INDEX INSIDE A SURROGATE PAIR: Encoding.UTF8 encodes the
        // orphaned half as U+FFFD, three bytes where the whole character
        // is four, so the core would refuse a number this method invented
        // rather than the index the app was thinking in.
        Boundary(text, at);
        Boundary(text, at + length);
        return (ulong)System.Text.Encoding.UTF8.GetByteCount(text.AsSpan(at, length));
    }

    static void Boundary(string text, int at)
    {
        // BOTH HALVES, not just the low one: testing only the low half
        // would make this very message throw — ConvertToUtf32 refuses the
        // pair it was handed.
        if (at > 0 && at < text.Length
            && char.IsHighSurrogate(text[at - 1]) && char.IsLowSurrogate(text[at]))
            throw new ArgumentException(
                $"kaya: char index {at} is inside the surrogate pair at {at - 1}..{at + 1} "
                    + $"('{char.ConvertFromUtf32(char.ConvertToUtf32(text[at - 1], text[at]))}'), "
                    + "which is half a character");
    }
}

/// The app's OWN light/dark choice, applied process-wide from the
/// default window (docs/tasks-s2b-plan.md R1-R3). System falls back to
/// the platform's own setting and to KAYA_APPEARANCE.
enum Appearance : long
{
    System = KayaWire.AppearanceSystem,
    Light = KayaWire.AppearanceLight,
    Dark = KayaWire.AppearanceDark,
}

/// The height the phones open a sheet at (docs/sheet-plan.md §1.4); the
/// desktops have nothing to say and ignore it.
enum Detent : long
{
    Medium = KayaWire.DetentMedium,
    Large = KayaWire.DetentLarge,
}

/// Where a window's shared region sits beside its documents
/// (docs/doctabs-plan.md §1.7).
enum RegionEdge : uint
{
    Leading = KayaWire.RegionEdgeLeading,
    Trailing = KayaWire.RegionEdgeTrailing,
    Bottom = KayaWire.RegionEdgeBottom,
}

/// THE CLOSED MENU-ROLE VOCABULARY (DESIGN.md, Menus;
/// crates/kaya/src/scene.rs MENU_ROLES). Settings: macOS places it in the
/// application menu and every other host leaves the item where the app
/// declared it. Cut/Copy/Paste are THE GESTURE LAYER — they lower to the
/// platform's own, act on the FOCUSED widget, and work out their own
/// enablement from what the clipboard offers and what that widget
/// accepts. Undo/Redo ask the focused widget's own stack before the
/// core's ledger (docs/undo-plan.md D6); an app declares the two items
/// and writes nothing else.
enum MenuRole { Settings, Cut, Copy, Paste, Undo, Redo }

static class MenuRoles
{
    /// The wire's own name for a role.
    internal static string Name(this MenuRole role) => role switch
    {
        MenuRole.Settings => "settings",
        MenuRole.Cut => "cut",
        MenuRole.Copy => "copy",
        MenuRole.Paste => "paste",
        MenuRole.Undo => "undo",
        MenuRole.Redo => "redo",
        _ => throw new ArgumentOutOfRangeException(
            nameof(role), $"kaya: {role} is no menu role"),
    };
}

/// One paragraph kind; drawn, never stored (docs/rich-text-plan.md R3).
enum BlockKind { Body, Heading1, Heading2, Heading3, Quote, CodeBlock }

static class BlockKinds
{
    /// The `block` attribute's value for a kind.
    internal static string Name(this BlockKind kind) => kind switch
    {
        BlockKind.Body => "body",
        BlockKind.Heading1 => "heading1",
        BlockKind.Heading2 => "heading2",
        BlockKind.Heading3 => "heading3",
        BlockKind.Quote => "quote",
        BlockKind.CodeBlock => "code_block",
        _ => throw new ArgumentOutOfRangeException(
            nameof(kind), $"kaya: {kind} is no block kind"),
    };
}

/// A list item's kind, the `list` attribute's value
/// (docs/rich-document-plan.md RD2); None is its absence, as Body is a
/// block's.
enum ListKind { None, Bullet, Numbered, Check }

static class ListKinds
{
    internal static string Name(this ListKind kind) => kind switch
    {
        ListKind.None => "none",
        ListKind.Bullet => "bullet",
        ListKind.Numbered => "numbered",
        ListKind.Check => "check",
        _ => throw new ArgumentOutOfRangeException(
            nameof(kind), $"kaya: {kind} is no list kind"),
    };
}

/// A highlighter's colour, the `highlight` attribute's value
/// (docs/highlight-plan.md H1); None is its absence.
enum HighlightColor { None, Yellow, Orange, Pink, Purple, Blue, Green }

static class HighlightColors
{
    internal static string Name(this HighlightColor color) => color switch
    {
        HighlightColor.None => "none",
        HighlightColor.Yellow => "yellow",
        HighlightColor.Orange => "orange",
        HighlightColor.Pink => "pink",
        HighlightColor.Purple => "purple",
        HighlightColor.Blue => "blue",
        HighlightColor.Green => "green",
        _ => throw new ArgumentOutOfRangeException(
            nameof(color), $"kaya: {color} is no highlight colour"),
    };
}

/// A paragraph's alignment, the `align` attribute's value; Start is its
/// absence. Not Align, which places a container's children.
enum ParagraphAlign { Start, Center, End, Justify }

static class ParagraphAligns
{
    internal static string Name(this ParagraphAlign align) => align switch
    {
        ParagraphAlign.Start => "start",
        ParagraphAlign.Center => "center",
        ParagraphAlign.End => "end",
        ParagraphAlign.Justify => "justify",
        _ => throw new ArgumentOutOfRangeException(
            nameof(align), $"kaya: {align} is no paragraph alignment"),
    };
}

/// The rich document's attribute rules a binding's own fold applies before
/// the core sees an act (crates/kaya/src/richdoc.rs).
static class RichAttrs
{
    /// The attributes that cover whole paragraphs (RD1, RD17;
    /// crates/kaya/src/richdoc.rs is_paragraph_attr).
    internal static bool IsParagraph(string name) =>
        IsKaya(name) || name.StartsWith("para:", StringComparison.Ordinal)
            && name.Substring("para:".Length) is var key && key != "" && key != "spans" && !IsKaya(key);

    static bool IsKaya(string name) =>
        name is "block" or "list" or "indent" or "checked" or "start" or "align";

    /// A value's one spelling: a colour in upper case.
    internal static string Canonical(string name, string value) =>
        name == "color" ? value.ToUpperInvariant() : value;

    /// Whether value spells the attribute's absence.
    internal static bool IsAbsence(string name, string value) => (name, value) switch
    {
        ("block", "body") or ("list", "none") or ("indent", "0") or ("align", "start") => true,
        _ => false,
    };
}

/// A `.kdoc` file read (docs/rich-document-plan.md §4): the document, and
/// ReadOnly naming why it may only be read when it carries a name this
/// kaya cannot keep through an edit (RD8); null when editable.
sealed record Kdoc(Document Document, string? ReadOnly);

/// What provoked an edit the widget reports (docs/rich-text-plan.md §2;
/// the review page's ruling 3).
enum EditSource { User, ImeCommit, Paste, NativeUndo, Drop }

static class EditSources
{
    /// The wire's own name for a source.
    internal static string Name(this EditSource source) => source switch
    {
        EditSource.User => "user",
        EditSource.ImeCommit => "ime_commit",
        EditSource.Paste => "paste",
        EditSource.NativeUndo => "native_undo",
        EditSource.Drop => "drop",
        _ => throw new ArgumentOutOfRangeException(
            nameof(source), $"kaya: {source} is no edit source"),
    };

    /// The wire's number, refused naming one this build does not know.
    internal static EditSource FromWire(uint source) => source switch
    {
        KayaWire.EditSourceUser => EditSource.User,
        KayaWire.EditSourceImeCommit => EditSource.ImeCommit,
        KayaWire.EditSourcePaste => EditSource.Paste,
        KayaWire.EditSourceNativeUndo => EditSource.NativeUndo,
        KayaWire.EditSourceDrop => EditSource.Drop,
        _ => throw new InvalidOperationException(
            $"kaya: text_edited carries edit source {source}, which this "
                + "build does not know"),
    };
}

/// A mark or format attribute's value: the wire spells a flag attribute
/// ("bold", "italic", ...) with the string "true", and every binding
/// takes and answers a bool over it (DESIGN.md, Binding conventions).
static class MarkValue
{
    internal const string Flag = "true";

    internal static string Of(bool on) => on ? Flag : "false";
}

/// One attribute over one span, in TextRange's unit (UTF-8 bytes):
/// Value is a URL for a link, a BlockKind's own spelling for a block,
/// and the wire's flag string for the rest — which IsFlag reads back.
readonly record struct TextRun(TextRange Range, string Name, string Value)
{
    /// A flag attribute, on: bold, italic, underline, strike, code.
    public bool IsFlag => Value == MarkValue.Flag;
}

/// A toolbar act over a range; Value null is the attribute taken off.
readonly record struct Format(TextRange Range, string Name, string? Value)
{
    /// A flag attribute, on.
    public bool IsFlag => Value == MarkValue.Flag;
}

/// Where a `rich` textarea's selection is and the attributes that hold
/// over ALL of it, in name order (docs/phone-format-plan.md §3).
sealed record Selection(TextRange Range, IReadOnlyList<TextRun> Attrs)
{
    /// Whether name holds over the whole selection (at a caret: whether
    /// the next typed character takes it).
    public bool Has(string name)
    {
        foreach (var a in Attrs)
            if (a.Name == name) return true;
        return false;
    }

    /// The paragraph kind every touched paragraph shares; Body for body
    /// text and for paragraphs of different kinds.
    public BlockKind Block()
    {
        foreach (var a in Attrs)
            if (a.Name == "block")
                foreach (var kind in Enum.GetValues<BlockKind>())
                    if (kind.Name() == a.Value) return kind;
        return BlockKind.Body;
    }

    /// The list kind every touched paragraph shares; None otherwise.
    public ListKind List()
    {
        foreach (var a in Attrs)
            if (a.Name == "list")
                foreach (var kind in Enum.GetValues<ListKind>())
                    if (kind.Name() == a.Value) return kind;
        return ListKind.None;
    }

    /// The alignment every touched paragraph shares; Start otherwise.
    public ParagraphAlign ParagraphAlign()
    {
        foreach (var a in Attrs)
            if (a.Name == "align")
                foreach (var align in Enum.GetValues<global::ParagraphAlign>())
                    if (align.Name() == a.Value) return align;
        return global::ParagraphAlign.Start;
    }

    /// The colour holding over the whole selection, `#RRGGBB`, or null.
    public string? Color()
    {
        foreach (var a in Attrs)
            if (a.Name == "color") return a.Value;
        return null;
    }

    /// The highlight holding over the whole selection; None otherwise.
    public HighlightColor Highlight()
    {
        foreach (var a in Attrs)
            if (a.Name == "highlight")
                foreach (var color in Enum.GetValues<HighlightColor>())
                    if (color.Name() == a.Value) return color;
        return HighlightColor.None;
    }
}

/// A `rich` textarea's text and runs, kept current by the binding from
/// every edit it delivers (docs/rich-text-plan.md R1). Read the app's
/// copy with KayaApp.Document.
sealed class Document
{
    internal readonly List<TextRun> Marks = new List<TextRun>();

    public Document(string text) => Text = text;

    internal Document(string text, List<TextRun> runs, string extra = "")
    {
        Text = text;
        Marks = runs;
        Extra = extra;
    }

    public string Text { get; internal set; }

    public IReadOnlyList<TextRun> Runs => Marks;

    /// A `.kdoc`'s top-level members this kaya does not know, as one JSON
    /// object's text; "" when none (docs/rich-document-plan.md RD17).
    public string Extra { get; internal set; } = "";

    /// Value equality: the same text, the same runs in order and the same
    /// extra (Rust's ==).
    public override bool Equals(object? obj) =>
        obj is Document other && Text == other.Text && Marks.SequenceEqual(other.Marks)
            && Extra == other.Extra;

    public override int GetHashCode() => HashCode.Combine(Text, Marks.Count);

    /// Paint one attribute over one range. Every chain method below is
    /// this one with a name and a value filled in.
    public Document Mark(TextRange range, string name, string value)
    {
        Marks.Add(new TextRun(range, name, value));
        return this;
    }

    /// A flag attribute, on or off.
    public Document Mark(TextRange range, string name, bool on) =>
        Mark(range, name, MarkValue.Of(on));

    public Document Bold(TextRange range) => Mark(range, "bold", MarkValue.Flag);

    public Document Italic(TextRange range) => Mark(range, "italic", MarkValue.Flag);

    public Document Underline(TextRange range) => Mark(range, "underline", MarkValue.Flag);

    public Document Strike(TextRange range) => Mark(range, "strike", MarkValue.Flag);

    public Document Code(TextRange range) => Mark(range, "code", MarkValue.Flag);

    public Document Link(TextRange range, string url) => Mark(range, "link", url);

    /// A range's paragraphs; it covers whole paragraphs or the core
    /// refuses it, naming the byte.
    public Document Block(TextRange range, BlockKind kind) =>
        Mark(range, "block", kind.Name());

    /// A list item over whole paragraphs (docs/rich-document-plan.md RD2).
    public Document List(TextRange range, ListKind kind) =>
        Mark(range, "list", kind.Name());

    /// An indent level, 1 to 8, over whole paragraphs (RD3).
    public Document Indent(TextRange range, int level) =>
        Mark(range, "indent", level.ToString(System.Globalization.CultureInfo.InvariantCulture));

    /// A checklist item checked, over whole paragraphs.
    public Document Checked(TextRange range) => Mark(range, "checked", MarkValue.Flag);

    /// A numbered list's first number, on its first item.
    public Document Start(TextRange range, long first) =>
        Mark(range, "start", first.ToString(System.Globalization.CultureInfo.InvariantCulture));

    public Document Align(TextRange range, ParagraphAlign align) =>
        Mark(range, "align", align.Name());

    /// A text colour, `#RRGGBB` as it reads on a light page (RD4, RD5).
    public Document Color(TextRange range, string rgb) =>
        Mark(range, "color", rgb.ToUpperInvariant());

    /// A highlighter's ground behind the range (docs/highlight-plan.md H7).
    public Document Highlight(TextRange range, HighlightColor color) =>
        Mark(range, "highlight", color.Name());

    /// A `.kdoc` file's bytes read (docs/rich-document-plan.md §4); throws
    /// ArgumentException carrying the core's one sentence when they are not
    /// one, or name a newer major version.
    public static Kdoc FromKdoc(byte[] bytes)
    {
        List<object> values = Kaya.KdocRead(bytes);
        if ((string)values[0] != "")
            throw new ArgumentException((string)values[0]);
        var runs = new List<TextRun>();
        for (int i = 4; i + 3 < values.Count; i += 4)
            runs.Add(new TextRun(
                TextRange.Bytes((long)values[i], (long)values[i + 1]),
                (string)values[i + 2], (string)values[i + 3]));
        string why = (string)values[1];
        return new Kdoc(new Document((string)values[3], runs, (string)values[2]), why == "" ? null : why);
    }

    /// The document as a `.kdoc` file, the same bytes in nine bindings
    /// (RD13); throws InvalidOperationException naming the run when it
    /// breaks a wall Tx.SetDocument holds.
    public byte[] ToKdoc()
    {
        List<object> values = Kaya.KdocWrite(KayaApp.DocumentBlob(this));
        if ((string)values[0] != "")
            throw new InvalidOperationException("kaya: ToKdoc: " + (string)values[0]);
        return System.Text.Encoding.UTF8.GetBytes((string)values[1]);
    }

    /// The attribute covering one UTF-8 byte offset, or null.
    public string? AttrAt(long byteOffset, string name)
    {
        foreach (TextRun run in Marks)
            if (run.Name == name && run.Range.Covers((ulong)byteOffset))
                return run.Value;
        return null;
    }

    /// The core's normal form (crates/kaya/src/scene.rs,
    /// RichDoc::normalize), so the mirror and the core's spell the same
    /// string: one entry per (range, attribute), disjoint per attribute,
    /// a later run winning, adjacent-and-equal merged, ordered by start
    /// then name.
    internal static List<TextRun> Normalize(List<TextRun> runs)
    {
        var names = new List<string>();
        foreach (TextRun run in runs)
            if (!names.Contains(run.Name))
                names.Add(run.Name);
        names.Sort(string.CompareOrdinal);
        var one = new List<TextRun>();
        foreach (string name in names)
        {
            var painted = new List<TextRun>();
            foreach (TextRun run in runs)
            {
                if (run.Name != name || run.Range.IsEmpty) continue;
                var kept = new List<TextRun>();
                foreach (TextRun old in painted)
                {
                    if (old.Range.Stop <= run.Range.Start || old.Range.Start >= run.Range.Stop)
                    {
                        kept.Add(old);
                        continue;
                    }
                    if (old.Range.Start < run.Range.Start)
                        kept.Add(old with { Range = old.Range.WithStop(run.Range.Start) });
                    if (old.Range.Stop > run.Range.Stop)
                        kept.Add(old with { Range = old.Range.WithStart(run.Range.Stop) });
                }
                kept.Add(run);
                painted = kept;
            }
            foreach (TextRun run in Ordered(painted,
                (a, b) => a.Range.Start.CompareTo(b.Range.Start)))
            {
                if (one.Count > 0 && one[one.Count - 1].Name == name
                    && one[one.Count - 1].Range.Stop == run.Range.Start
                    && one[one.Count - 1].Value == run.Value)
                {
                    one[one.Count - 1] = one[one.Count - 1] with
                    {
                        Range = one[one.Count - 1].Range.WithStop(run.Range.Stop),
                    };
                    continue;
                }
                one.Add(run);
            }
        }
        return Ordered(one, (a, b) =>
        {
            int by = a.Range.Start.CompareTo(b.Range.Start);
            return by != 0 ? by : string.CompareOrdinal(a.Name, b.Name);
        });
    }

    /// List.Sort is UNSTABLE, so the index carries the paint order into
    /// every tie rather than leaving it to the comparer.
    static List<TextRun> Ordered(List<TextRun> runs, Comparison<TextRun> by)
    {
        var index = new int[runs.Count];
        for (int i = 0; i < index.Length; i++) index[i] = i;
        Array.Sort(index, (a, b) =>
        {
            int cmp = by(runs[a], runs[b]);
            return cmp != 0 ? cmp : a.CompareTo(b);
        });
        var sorted = new List<TextRun>(runs.Count);
        foreach (int i in index) sorted.Add(runs[i]);
        return sorted;
    }
}

/// Replace Range with Inserted, whose Runs carry offsets RELATIVE
/// to the inserted text.
sealed class Edit
{
    internal readonly List<TextRun> Marks = new List<TextRun>();

    internal Edit(TextRange range, string inserted, List<TextRun>? runs,
        EditSource? source = null)
    {
        Range = range;
        Inserted = inserted;
        Source = source;
        if (runs != null) Marks = runs;
    }

    public TextRange Range { get; }

    public string Inserted { get; }

    public IReadOnlyList<TextRun> Runs => Marks;

    /// What provoked it; null on an edit the app builds, and ignored by
    /// ApplyEdit (nothing on the wire carries it downward).
    public EditSource? Source { get; }

    /// Put text at one offset; `at` is a caret, so a range with a width
    /// is refused naming both ends (Replace is the verb for that).
    public static Edit Insert(TextRange at, string text)
    {
        if (at.Start != at.Stop)
            throw new ArgumentException(
                $"kaya: Edit.Insert takes a caret and got {at.Start}..{at.Stop} — "
                    + "Edit.Replace swaps a range for text", nameof(at));
        return new Edit(at, text, null);
    }

    public static Edit Delete(TextRange range) => new Edit(range, "", null);

    public static Edit Replace(TextRange range, string text) =>
        new Edit(range, text, null);

    /// One attribute over the INSERTED text's own offsets.
    public Edit Mark(TextRange range, string name, string value)
    {
        Marks.Add(new TextRun(range, name, value));
        return this;
    }

    /// A flag attribute, on or off, over the inserted text.
    public Edit Mark(TextRange range, string name, bool on) =>
        Mark(range, name, MarkValue.Of(on));
}

/// A template node: a blueprint entry, stamped per collection entry.
/// Never on screen by itself; clicks on its copies arrive with the
/// copy's key path.
readonly struct Node
{
    internal readonly ulong Id;

    internal Node(ulong id) => Id = id;
}

/// A collection instance handle: the collection plus the key path
/// selecting one stamped copy's table. Tx.Collection() returns the
/// root (empty-path, live-zone) handle; At steps into a copy, one key
/// per enclosing For.
readonly struct Collection
{
    internal readonly ulong Id;
    internal readonly object[] Path;

    internal Collection(ulong id, object[] path)
    {
        Id = id;
        Path = path;
    }

    /// The instance of this collection inside the copy keyed by
    /// `key` of the next enclosing For; chain for deeper nesting.
    public Collection At(object key)
    {
        var path = new object[Path.Length + 1];
        Path.CopyTo(path, 0);
        path[Path.Length] = key;
        return new Collection(Id, path);
    }

    /// A For binds the collection itself — its template stamps per
    /// entry of every instance — so handing it an At(...) handle is a
    /// bug. (A default-constructed handle has a null Path; both are
    /// rejected here.)
    internal void AssertRoot()
    {
        if (Path == null || Path.Length > 0)
            throw new InvalidOperationException(
                "kaya: ForEach binds the collection itself, not an instance — drop the At(...)");
    }
}

/// A live menu item. One command identity: exactly one parent or
/// anchor, forever (append-only; nothing is removed in v1). Reopen a
/// retained item with tx.Menu(item, ...).
readonly struct MenuItem
{
    internal readonly ulong Id;

    internal MenuItem(ulong id) => Id = id;
}

/// A context catalog built UNANCHORED (tx.ContextCatalog) for a
/// template node: the catalog is built in the live zone and
/// Tpl.ContextMenu attaches it inside the template. An item takes
/// exactly one anchor — a second attach throws.
sealed class ContextCatalog
{
    internal readonly MenuItem[] Roots;
    internal bool Attached;

    internal ContextCatalog(MenuItem[] roots) => Roots = roots;
}

/// One of the TWO addressable sources a menu text property binds to —
/// a constant or a signal (menu items are not collection elements, so
/// there is no element arm).
readonly struct TextSource
{
    internal readonly string? Text;
    internal readonly Signal? Bind;

    TextSource(string? text, Signal? bind)
    {
        Text = text;
        Bind = bind;
    }

    public static implicit operator TextSource(string text) => new(text, null);

    public static implicit operator TextSource(Signal s) => new(null, s);
}

/// The Bool twin of TextSource, for enabled/isChecked.
readonly struct BoolSource
{
    internal readonly bool Value;
    internal readonly Signal? Bind;

    BoolSource(bool value, Signal? bind)
    {
        Value = value;
        Bind = bind;
    }

    public static implicit operator BoolSource(bool value) => new(value, null);

    public static implicit operator BoolSource(Signal s) => new(false, s);
}

/// The index twin, for a radio group's value (a 0-based option
/// index under the Choice contract).
readonly struct IndexSource
{
    internal readonly double Value;
    internal readonly Signal? Bind;

    IndexSource(double value, Signal? bind)
    {
        Value = value;
        Bind = bind;
    }

    public static implicit operator IndexSource(int index) => new(index, null);

    public static implicit operator IndexSource(double index) => new(index, null);

    public static implicit operator IndexSource(Signal s) => new(0, s);
}

/// A container's cross-axis child placement. Baseline is rows-only —
/// the root rejects it on columns.
enum Align : long
{
    Start = 0,
    Center = 1,
    End = 2,
    Stretch = 3,
    Baseline = 4,
}

/// What a filled container's surface means (docs/tints-plan.md T1): each
/// backend draws it in the platform's own fill and foreground pair.
enum Tint : long
{
    Accent = KayaWire.TintAccent,
    Success = KayaWire.TintSuccess,
    Warning = KayaWire.TintWarning,
    Critical = KayaWire.TintCritical,
    Neutral = KayaWire.TintNeutral,
    /// A label's untinted text (docs/styling-pass-plan.md Y7).
    None = KayaWire.TintNone,
    /// The platform's panel over media (docs/styling-pass-plan.md Y3).
    Overlay = KayaWire.TintOverlay,
    /// The overlay panel as a scrim, kaya choosing its darkness
    /// (docs/layering-plan.md LY9).
    OverlayFade = KayaWire.TintOverlayFade,
}

/// Where an overlay of a layers container sits in its base's box
/// (docs/layering-plan.md LY3); leading and trailing follow the layout's
/// direction.
enum Place : long
{
    TopLeading = KayaWire.PlaceTopLeading,
    Top = KayaWire.PlaceTop,
    TopTrailing = KayaWire.PlaceTopTrailing,
    Leading = KayaWire.PlaceLeading,
    Center = KayaWire.PlaceCenter,
    Trailing = KayaWire.PlaceTrailing,
    BottomLeading = KayaWire.PlaceBottomLeading,
    Bottom = KayaWire.PlaceBottom,
    BottomTrailing = KayaWire.PlaceBottomTrailing,
}

/// An image's clip (docs/styling-pass-plan.md Y6): Rounded is the
/// platform's own medium corner, Circle the inscribed circle, covering.
enum Shape : long
{
    Rect = KayaWire.ShapeRect,
    Rounded = KayaWire.ShapeRounded,
    Circle = KayaWire.ShapeCircle,
}

/// A container's arrangement axis (docs/adaptive-layout-plan.md D1/D2).
/// A widget stays addressable by its CREATION kind whatever the axis
/// says today.
enum Axis : long
{
    Horizontal = KayaWire.AxisHorizontal,
    Vertical = KayaWire.AxisVertical,
}

/// A window's named SIZE CLASS (spec enum "size_class"): what
/// `Row(stackWhen:)` speaks in place of an author-invented width.
/// Compact is the whole surface today — the platform's own class on iOS,
/// narrower than 600 points everywhere else.
enum SizeClass : long
{
    Compact = KayaWire.SizeClassCompact,
}

/// SEMANTIC EMPHASIS (docs/styling-plan.md D4): what a widget MEANS,
/// never how it looks. Each variant belongs to one kind and the root
/// refuses the misfits at declare time.
enum Role : long
{
    /// An action whose press destroys something.
    Destructive = KayaWire.RoleDestructive,
    /// THE primary action — the default-button treatment.
    Prominent = KayaWire.RoleProminent,
    /// A text hierarchy heading: the platform's heading text style AND
    /// the accessibility heading trait.
    Heading = KayaWire.RoleHeading,
    /// A heading's counterpart under the content it explains: the
    /// platform's caption/footnote text tier.
    Caption = KayaWire.RoleCaption,
    /// An action at low emphasis: a row's accessory (Details, Open).
    /// Buttons only.
    Plain = KayaWire.RolePlain,
    /// A checkbox drawn as the platform's SWITCH and reporting its trait
    /// (docs/tasks-s2-plan.md T1): a setting that takes effect at once.
    Switch = KayaWire.RoleSwitch,
    /// A label drawn as the platform's LINK, opening its Href through
    /// the platform's own opener (docs/tasks-s2-plan.md T3).
    Link = KayaWire.RoleLink,
    /// A row drawn as ONE text field in the platform's own style around its
    /// field and buttons (docs/composer-plan.md §4).
    Composer = KayaWire.RoleComposer,
    /// A checkbox drawn as the platform's toggle button, its glyph its
    /// Symbol (docs/media-player-plan.md M8).
    Toggle = KayaWire.RoleToggle,
}

/// What an open dialog offers (docs/photo-attach-plan.md §1): Images opens
/// the photo library's own picker on the phones and filters to images on the
/// desktops.
/// A context action's swipe on its row: at most one item per edge takes the
/// full swipe; where a platform has no row swipe the action stays in the
/// context menu (docs/swipe-actions-plan.md R1-R3).
/// <summary>A container's inset (docs/styling-plan.md D3): a number for all
/// four sides, or <c>(6, 14)</c> for the top and bottom then the leading and
/// trailing sides, CSS padding's two-value form.</summary>
public readonly record struct Inset(double Vertical, double? Horizontal)
{
    public static implicit operator Inset(double all) => new(all, null);
    public static implicit operator Inset((double Vertical, double Horizontal) pair) =>
        new(pair.Vertical, pair.Horizontal);
}

public enum Swipe : long
{
    Leading = KayaWire.SwipeLeading,
    Trailing = KayaWire.SwipeTrailing,
    LeadingFull = KayaWire.SwipeLeadingFull,
    TrailingFull = KayaWire.SwipeTrailingFull,
}

public enum FileContent : uint
{
    Any = KayaWire.FileContentAny,
    Images = KayaWire.FileContentImages,
}

/// THE SEMANTIC ICON VOCABULARY (docs/styling-plan.md D6, DESIGN.md
/// "Icons want names, not bytes"). An app names a CONCEPT and each
/// backend draws its own platform's glyph.
///
/// The values are APPEND-ONLY: a new concept takes the next number,
/// because renumbering silently redraws every shipped app's menus.
enum Symbol : long
{
    Add = KayaWire.SymbolAdd,
    Remove = KayaWire.SymbolRemove,
    /// Destroying something, the wastebasket idiom — distinct from
    /// Remove, which takes an item out of a list.
    Delete = KayaWire.SymbolDelete,
    Edit = KayaWire.SymbolEdit,
    /// Confirmation, the checkmark idiom.
    Done = KayaWire.SymbolDone,
    /// Dismissal, the ✕ idiom — not Delete.
    Close = KayaWire.SymbolClose,
    Search = KayaWire.SymbolSearch,
    Settings = KayaWire.SymbolSettings,
    Refresh = KayaWire.SymbolRefresh,
    Info = KayaWire.SymbolInfo,
    Warning = KayaWire.SymbolWarning,
    /// The direction-relative pair: every platform mirrors these under
    /// a right-to-left layout, so they mean BACKWARD and FORWARD in
    /// reading order, never "left" and "right".
    Back = KayaWire.SymbolBack,
    Forward = KayaWire.SymbolForward,
    /// The overflow affordance (the ellipsis idiom).
    More = KayaWire.SymbolMore,
    Copy = KayaWire.SymbolCopy,
    Paste = KayaWire.SymbolPaste,
    /// Favourite.
    Star = KayaWire.SymbolStar,
    Lock = KayaWire.SymbolLock,
    /// A person or account.
    Person = KayaWire.SymbolPerson,
    Home = KayaWire.SymbolHome,
    Emoji = KayaWire.SymbolEmoji,
    Send = KayaWire.SymbolSend,
    Attach = KayaWire.SymbolAttach,
    Mic = KayaWire.SymbolMic,
    ImageMissing = KayaWire.SymbolImageMissing,
    Play = KayaWire.SymbolPlay,
    Pause = KayaWire.SymbolPause,
    Next = KayaWire.SymbolNext,
    Previous = KayaWire.SymbolPrevious,
    Shuffle = KayaWire.SymbolShuffle,
    Repeat = KayaWire.SymbolRepeat,
    RepeatOne = KayaWire.SymbolRepeatOne,
    Volume = KayaWire.SymbolVolume,
    Queue = KayaWire.SymbolQueue,
    Favorite = KayaWire.SymbolFavorite,
    Muted = KayaWire.SymbolMuted,
    Bold = KayaWire.SymbolBold,
    Italic = KayaWire.SymbolItalic,
    Underline = KayaWire.SymbolUnderline,
    Strikethrough = KayaWire.SymbolStrikethrough,
    Save = KayaWire.SymbolSave,
    Phone = KayaWire.SymbolPhone,
    Video = KayaWire.SymbolVideo,
    MicOff = KayaWire.SymbolMicOff,
    VideoOff = KayaWire.SymbolVideoOff,
    HangUp = KayaWire.SymbolHangUp,
    MarkUnread = KayaWire.SymbolMarkUnread,
    Archive = KayaWire.SymbolArchive,
}

/// WHICH PLATFORM A PER-PLATFORM BRAND VALUE IS FOR (the spec's
/// `platform` enum; docs/styling-plan.md Slice 2b). AN APP NAMES THESE,
/// IT NEVER ASKS WHICH ONE IT IS: there is no Platform.Current() and
/// there will not be.
enum Platform : long
{
    Mac = KayaWire.PlatformMac,
    Ios = KayaWire.PlatformIos,
    Linux = KayaWire.PlatformLinux,
    Windows = KayaWire.PlatformWindows,
    Android = KayaWire.PlatformAndroid,
}

/// A media player the app holds (docs/media-plan.md §2): an id in its own
/// space, with no place in the layout. Tx.Player makes one, a video view
/// shows it, and a record field of this type is a row's player (§7b).
readonly record struct Player(ulong Id);

/// Where a player reads its media from: an asset under the app's asset
/// root, an http(s) URL, or a file the user picked. Never bytes.
readonly record struct MediaSource
{
    readonly object value;

    MediaSource(object value) => this.value = value;

    public static MediaSource Asset(string name) => new(name);

    public static MediaSource Url(string url) => new(url);

    /// The picked file itself, which the platform's player opens however
    /// the platform names it: a path, a content:// URI, an iOS URL.
    public static MediaSource Picked(PickedFile file) => new((long)file.Handle);

    internal object Value => value ?? "";
}

enum PlayerState : uint
{
    Idle = KayaWire.PlayerStateIdle,
    Loading = KayaWire.PlayerStateLoading,
    Ready = KayaWire.PlayerStateReady,
    Playing = KayaWire.PlayerStatePlaying,
    Paused = KayaWire.PlayerStatePaused,
    Ended = KayaWire.PlayerStateEnded,
    Failed = KayaWire.PlayerStateFailed,
}

/// Why a player cannot play: the closed reason (docs/media-plan.md §7a).
enum MediaFailure : uint
{
    UnsupportedCodec = KayaWire.MediaFailureUnsupportedCodec,
    UnsupportedContainer = KayaWire.MediaFailureUnsupportedContainer,
    NotFound = KayaWire.MediaFailureNotFound,
    Network = KayaWire.MediaFailureNetwork,
    DecodeError = KayaWire.MediaFailureDecodeError,
    Resources = KayaWire.MediaFailureResources,
    Timeout = KayaWire.MediaFailureTimeout,
    /// A reader's read for a track its source lacks (§8 ruling 4).
    NoTrack = KayaWire.MediaFailureNoTrack,
}

enum SessionActionKind : uint
{
    Play = KayaWire.SessionActionPlay,
    Pause = KayaWire.SessionActionPause,
    Stop = KayaWire.SessionActionStop,
    SeekTo = KayaWire.SessionActionSeekTo,
    SeekForward = KayaWire.SessionActionSeekForward,
    SeekBackward = KayaWire.SessionActionSeekBackward,
    Next = KayaWire.SessionActionNext,
    Previous = KayaWire.SessionActionPrevious,
}

/// What the system's media controls sent; AtMs is seek_to's target.
readonly record struct SessionAction(SessionActionKind Kind, ulong AtMs = 0);

/// What the system shows while no player is attached to the session.
enum PlaybackState : uint
{
    None = KayaWire.PlaybackStateNone,
    Playing = KayaWire.PlaybackStatePlaying,
    Paused = KayaWire.PlaybackStatePaused,
}

/// What a credential field holds (docs/autofill-plan.md A2): the
/// passwords on a secure field only, username, email and phone on an entry
/// only, a one-time code on either (A3), refused at the root otherwise.
/// None takes the hint away.
enum ContentType : long
{
    None = KayaWire.ContentTypeNone,
    Username = KayaWire.ContentTypeUsername,
    Password = KayaWire.ContentTypePassword,
    NewPassword = KayaWire.ContentTypeNewPassword,
    OneTimeCode = KayaWire.ContentTypeOneTimeCode,
    Email = KayaWire.ContentTypeEmail,
    Phone = KayaWire.ContentTypePhone,
}

/// How a video view fits its picture (docs/media-plan.md §3).
enum Fit : uint
{
    Contain = KayaWire.FitContain,
    Cover = KayaWire.FitCover,
    Fill = KayaWire.FitFill,
}

/// What an image shows while its bytes are the app's to fetch
/// (docs/network-images-plan.md N2): its picture, the loading look, or the
/// failed look. Settable, bindable to a signal, and a row field.
enum ImagePhase : long
{
    Shown = KayaWire.ImagePhaseShown,
    Loading = KayaWire.ImagePhaseLoading,
    Failed = KayaWire.ImagePhaseFailed,
}

/// A player's readings, as the core last published them.
readonly record struct PlayerReading(PlayerState State, MediaFailure? Failure,
    ulong PositionMs, ulong DurationMs, uint Width, uint Height);

/// A player's tracks (docs/media-plan.md §3): language tags in the
/// platform's order, a sidecar caption track last, the selections 0-based.
sealed record PlayerTracks(IReadOnlyList<string> Audio, IReadOnlyList<string> Captions,
    int? AudioSelected, int? CaptionSelected)
{
    public static readonly PlayerTracks None =
        new(Array.Empty<string>(), Array.Empty<string>(), null, null);
}

/// A media reader the app holds (docs/media-plan.md §8 ruling 4): frames
/// and peaks from a source, with no player.
readonly record struct Reader(ulong Id);

/// One frames or peaks request on a reader.
readonly record struct Read(ulong Id);

/// A core-held picture, a frame a read answered or a LoadImage, which
/// Draw.Image draws. It is the app's until ReleaseImage.
readonly record struct Image(ulong Id);

/// Keyframe is the keyframe at or before the time, Exact the frame shown at it.
enum FrameAccuracy : uint
{
    Keyframe = KayaWire.FrameAccuracyKeyframe,
    Exact = KayaWire.FrameAccuracyExact,
}

/// One requested time answered: which of the times it is, the time asked,
/// the time of the picture the platform returned, and the image holding it.
readonly record struct Frame(int Index, ulong RequestedMs, ulong ActualMs, Image Image,
    uint Width, uint Height);

/// A read's audio peaks: a min/max pair per channel for every
/// SamplesPerPair frames (audiowaveform's .dat shape).
sealed class Peaks(uint sampleRate, uint samplesPerPair, uint channels, int count, short[] pairs)
{
    public static readonly Peaks None = new(0, 0, 0, 0, Array.Empty<short>());

    public uint SampleRate => sampleRate;
    public uint SamplesPerPair => samplesPerPair;
    public uint Channels => channels;

    /// The number of pairs per channel.
    public int Count => count;

    public (short Min, short Max) Pair(int i, int channel)
    {
        int at = (i * (int)channels + channel) * 2;
        return (pairs[at], pairs[at + 1]);
    }
}

/// How a read ended.
abstract record ReadOutcome
{
    public sealed record Completed() : ReadOutcome;

    public sealed record Cancelled() : ReadOutcome;

    /// The player's closed reason, and the platform's sentence.
    public sealed record Failed(MediaFailure Why, string Detail) : ReadOutcome;
}

/// An awaited read the platform failed (FramesAsync, PeaksAsync).
sealed class MediaReadException(MediaFailure why, string detail)
    : Exception($"kaya: the read failed {why.Name()}: {detail}")
{
    public MediaFailure Why => why;
    public string Detail => detail;
}

/// The wire's words for the media vocabularies.
static class MediaWords
{
    public static string Name(this PlayerState s) => s switch
    {
        PlayerState.Idle => "idle",
        PlayerState.Loading => "loading",
        PlayerState.Ready => "ready",
        PlayerState.Playing => "playing",
        PlayerState.Paused => "paused",
        PlayerState.Ended => "ended",
        _ => "failed",
    };

    public static string Name(this MediaFailure f) => f switch
    {
        MediaFailure.UnsupportedCodec => "unsupported_codec",
        MediaFailure.UnsupportedContainer => "unsupported_container",
        MediaFailure.NotFound => "not_found",
        MediaFailure.Network => "network",
        MediaFailure.DecodeError => "decode_error",
        MediaFailure.Resources => "resources",
        MediaFailure.Timeout => "timeout",
        MediaFailure.NoTrack => "no_track",
        _ => throw new ArgumentOutOfRangeException(nameof(f), f, "kaya: a media failure this build does not know"),
    };
}

/// A capture (docs/capture-plan.md §2): at most one camera and one
/// microphone in an object the app holds, an id in its own space, with no
/// place in the layout. Tx.Capture makes one; a video view previews it.
readonly record struct Capture(ulong Id);

/// A voice output (docs/capture-plan.md §5): plays the 48 kHz mono s16
/// samples its writer writes on the platform's voice path, an id in its own
/// space, with no place in the layout. Tx.Voice makes one.
readonly record struct Voice(ulong Id)
{
    /// The sample handle, for the thread the samples arrive on.
    public VoiceWriter Writer() => new(Id);
}

/// Where a voice output plays: Voice on the platform's voice path, Plain
/// where no echo canceller hears it, Synthetic the harness's own engine,
/// Failed not at all, None until the platform opens it.
enum VoiceRoute : uint
{
    None = KayaWire.VoiceRouteNone,
    Voice = KayaWire.VoiceRouteVoice,
    Plain = KayaWire.VoiceRoutePlain,
    Synthetic = KayaWire.VoiceRouteSynthetic,
    Failed = KayaWire.VoiceRouteFailed,
}

/// Where a voice output's samples go, from any thread.
readonly record struct VoiceWriter(ulong Id)
{
    /// Queue 48 kHz mono s16 samples for the platform's voice path; past
    /// 200 ms ahead of it the oldest are dropped. False once the voice
    /// output is released. Any thread; no transaction.
    public unsafe bool Write(ReadOnlySpan<short> samples)
    {
        fixed (short* p = samples) return Kaya.kaya_voice_write(Id, p, (nuint)samples.Length) == 1;
    }
}

/// Where a surface's frames go, from any thread (docs/capture-plan.md §5).
readonly record struct SurfaceFrames(ulong Id)
{
    /// Show `frame` (NV12, as a capture hands one) once the surface's display
    /// clock next ticks, replacing any frame not yet shown; the planes are
    /// copied before it returns. False when the surface is gone. Any thread.
    public unsafe bool Submit(CaptureFrame frame)
    {
        if ((ulong)frame.Y.Length < (ulong)frame.YStride * frame.Height
            || (ulong)frame.UV.Length < (ulong)frame.UVStride * (frame.Height / 2))
            throw new ArgumentException(
                "kaya: a surface frame's planes are shorter than its strides and height say (docs/capture-plan.md §4)");
        fixed (byte* y = frame.Y)
        fixed (byte* uv = frame.UV)
            return Kaya.kaya_surface_submit(Id, frame.Width, frame.Height, y, frame.YStride, uv, frame.UVStride,
                frame.TimestampNs, frame.Rotation) == 1;
    }
}

enum CaptureState : uint
{
    Idle = KayaWire.CaptureStateIdle,
    Starting = KayaWire.CaptureStateStarting,
    Running = KayaWire.CaptureStateRunning,
    Interrupted = KayaWire.CaptureStateInterrupted,
    Failed = KayaWire.CaptureStateFailed,
}

/// Why a capture cannot run: the closed reason (docs/capture-plan.md §2
/// rule 2).
enum CaptureFailure : uint
{
    Denied = KayaWire.CaptureFailureDenied,
    NotFound = KayaWire.CaptureFailureNotFound,
    InUse = KayaWire.CaptureFailureInUse,
    Disconnected = KayaWire.CaptureFailureDisconnected,
    Unsupported = KayaWire.CaptureFailureUnsupported,
    HardwareError = KayaWire.CaptureFailureHardwareError,
    Timeout = KayaWire.CaptureFailureTimeout,
}

/// Why a capture is interrupted, a state that ends by itself (§2 rule 3).
enum CaptureInterruption : uint
{
    Background = KayaWire.CaptureInterruptionBackground,
    AnotherApp = KayaWire.CaptureInterruptionAnotherApp,
    SystemPressure = KayaWire.CaptureInterruptionSystemPressure,
}

enum CaptureKind : uint
{
    Camera = KayaWire.CaptureKindCamera,
    Microphone = KayaWire.CaptureKindMicrophone,
}

/// A kind's permission: the web's three.
enum Permission : uint
{
    Prompt = KayaWire.PermissionPrompt,
    Granted = KayaWire.PermissionGranted,
    Denied = KayaWire.PermissionDenied,
}

enum CameraFacing : uint
{
    Unknown = KayaWire.CameraFacingUnknown,
    Front = KayaWire.CameraFacingFront,
    Back = KayaWire.CameraFacingBack,
    External = KayaWire.CameraFacingExternal,
}

/// A capture's readings, as the core last published them: the format the
/// platform chose, 0x0 at 0 with no camera running.
readonly record struct CaptureReading(CaptureState State, CaptureFailure? Failure,
    CaptureInterruption? Interruption, uint Width, uint Height, uint FrameRate);

/// One camera or microphone; Preferred marks the one the user chose in the
/// platform's settings.
readonly record struct CaptureDevice(string Id, string Name, CaptureKind Kind,
    CameraFacing Facing, bool Preferred);

/// One NV12 frame (docs/capture-plan.md §4): the Y plane YStride bytes a
/// row, then the interleaved UV plane at half resolution UVStride bytes a
/// row; its time on the capture's monotonic clock and the rotation (0, 90,
/// 180, 270) that stands it upright. Y and UV are YOUR OWN COPY, made before
/// the callback ran, so keeping them past the call is safe.
sealed record CaptureFrame(uint Width, uint Height, byte[] Y, byte[] UV, uint YStride,
    uint UVStride, ulong TimestampNs, uint Rotation);

/// The wire's words for the capture vocabularies.
static class CaptureWords
{
    public static string Name(this CaptureState s) => s switch
    {
        CaptureState.Idle => "idle",
        CaptureState.Starting => "starting",
        CaptureState.Running => "running",
        CaptureState.Interrupted => "interrupted",
        _ => "failed",
    };

    public static string Name(this CaptureFailure f) => f switch
    {
        CaptureFailure.Denied => "denied",
        CaptureFailure.NotFound => "not_found",
        CaptureFailure.InUse => "in_use",
        CaptureFailure.Disconnected => "disconnected",
        CaptureFailure.Unsupported => "unsupported",
        CaptureFailure.HardwareError => "hardware_error",
        CaptureFailure.Timeout => "timeout",
        _ => throw new ArgumentOutOfRangeException(nameof(f), f, "kaya: a capture failure this build does not know"),
    };

    public static string Name(this CaptureInterruption i) => i switch
    {
        CaptureInterruption.Background => "background",
        CaptureInterruption.AnotherApp => "another_app",
        CaptureInterruption.SystemPressure => "system_pressure",
        _ => throw new ArgumentOutOfRangeException(nameof(i), i, "kaya: an interruption this build does not know"),
    };

    public static string Name(this CaptureKind k) => k == CaptureKind.Camera ? "camera" : "microphone";

    public static string Name(this Permission p) => p switch
    {
        Permission.Prompt => "prompt",
        Permission.Granted => "granted",
        _ => "denied",
    };

    public static string Name(this CameraFacing f) => f switch
    {
        CameraFacing.Front => "front",
        CameraFacing.Back => "back",
        CameraFacing.External => "external",
        _ => "unknown",
    };
}

/// The capture's frame and sample callbacks (docs/capture-plan.md §4). kaya's
/// ctx is the capture id and the trampolines are static, so nothing is pinned
/// or kept alive: the core calls a sink it took under its own lock, so a
/// released or replaced callback can be looked up once more, and an id that
/// answers nothing is the safe late answer where a freed GCHandle is not.
static unsafe partial class Kaya
{
    [System.Runtime.InteropServices.StructLayout(System.Runtime.InteropServices.LayoutKind.Sequential)]
    internal struct NativeCaptureFrame
    {
        public uint Width, Height;
        public byte* Y, UV;
        public uint YStride, UVStride;
        public ulong TimestampNs;
        public uint Rotation, Reserved;
    }

    [System.Runtime.InteropServices.DllImport("kaya")]
    static extern void kaya_capture_on_frame(ulong capture,
        delegate* unmanaged[Cdecl]<IntPtr, NativeCaptureFrame*, void> callback, IntPtr ctx);

    [System.Runtime.InteropServices.DllImport("kaya")]
    internal static extern uint kaya_voice_write(ulong voice, short* samples, nuint count);

    [System.Runtime.InteropServices.DllImport("kaya")]
    internal static extern uint kaya_surface_submit(ulong widget, uint width, uint height, byte* y, uint yStride,
        byte* uv, uint uvStride, ulong timestampNs, uint rotation);

    [System.Runtime.InteropServices.DllImport("kaya")]
    static extern void kaya_capture_on_samples(ulong capture,
        delegate* unmanaged[Cdecl]<IntPtr, short*, nuint, ulong, void> callback, IntPtr ctx);

    static readonly object captureLock = new();
    static readonly Dictionary<ulong, Action<CaptureFrame>> frameSinks = new();
    static readonly Dictionary<ulong, Action<short[], ulong>> sampleSinks = new();

    internal static void SetFrameSink(ulong capture, Action<CaptureFrame>? sink)
    {
        lock (captureLock)
        {
            if (sink == null) frameSinks.Remove(capture);
            else frameSinks[capture] = sink;
        }
        if (sink == null) kaya_capture_on_frame(capture, null, IntPtr.Zero);
        else kaya_capture_on_frame(capture, &CaptureFrameArrived, (IntPtr)(long)capture);
    }

    internal static void SetSampleSink(ulong capture, Action<short[], ulong>? sink)
    {
        lock (captureLock)
        {
            if (sink == null) sampleSinks.Remove(capture);
            else sampleSinks[capture] = sink;
        }
        if (sink == null) kaya_capture_on_samples(capture, null, IntPtr.Zero);
        else kaya_capture_on_samples(capture, &CaptureSamplesArrived, (IntPtr)(long)capture);
    }

    /// A released capture's callbacks, forgotten once its release commits;
    /// the core drops its own references at the release.
    internal static void DropCaptureSinks(ulong capture)
    {
        lock (captureLock)
        {
            frameSinks.Remove(capture);
            sampleSinks.Remove(capture);
        }
    }

    internal static bool HoldsCaptureSinks(ulong capture)
    {
        lock (captureLock) return frameSinks.ContainsKey(capture) || sampleSinks.ContainsKey(capture);
    }

    /// The frame trampoline's own address, for the checks to call as the
    /// core does.
    internal static delegate* unmanaged[Cdecl]<IntPtr, NativeCaptureFrame*, void> FrameTrampoline =>
        &CaptureFrameArrived;

    internal static delegate* unmanaged[Cdecl]<IntPtr, short*, nuint, ulong, void> SamplesTrampoline =>
        &CaptureSamplesArrived;

    [System.Runtime.InteropServices.UnmanagedCallersOnly(CallConvs = new[] { typeof(System.Runtime.CompilerServices.CallConvCdecl) })]
    static void CaptureFrameArrived(IntPtr ctx, NativeCaptureFrame* f)
    {
        Action<CaptureFrame>? sink;
        lock (captureLock) frameSinks.TryGetValue((ulong)(long)ctx, out sink);
        if (sink == null) return;
        int ySize = checked((int)(f->YStride * f->Height));
        int uvSize = checked((int)(f->UVStride * ((f->Height + 1) / 2)));
        var y = new ReadOnlySpan<byte>(f->Y, ySize).ToArray();
        var uv = new ReadOnlySpan<byte>(f->UV, uvSize).ToArray();
        var frame = new CaptureFrame(f->Width, f->Height, y, uv, f->YStride, f->UVStride,
            f->TimestampNs, f->Rotation);
        Survive((ulong)(long)ctx, "frame", () => sink(frame));
    }

    /// DESIGN.md's abort rule on the capture thread (the core's
    /// crate::capture::survive): a callback that throws is logged naming the
    /// capture and the capture keeps running. Caught here because an
    /// exception out of an [UnmanagedCallersOnly] method kills the process.
    static void Survive(ulong capture, string what, Action call)
    {
        try { call(); }
        catch (Exception e)
        {
            Console.Error.WriteLine(
                $"kaya: capture {capture}'s {what} callback threw ({e.Message}); the capture keeps running");
        }
    }

    [System.Runtime.InteropServices.UnmanagedCallersOnly(CallConvs = new[] { typeof(System.Runtime.CompilerServices.CallConvCdecl) })]
    static void CaptureSamplesArrived(IntPtr ctx, short* samples, nuint count, ulong timestampNs)
    {
        Action<short[], ulong>? sink;
        lock (captureLock) sampleSinks.TryGetValue((ulong)(long)ctx, out sink);
        if (sink == null) return;
        var chunk = new ReadOnlySpan<short>(samples, checked((int)count)).ToArray();
        Survive((ulong)(long)ctx, "samples", () => sink(chunk, timestampNs));
    }
}

static partial class Kaya
{
    [System.Runtime.InteropServices.DllImport("kaya")]
    static extern byte kaya_can_play(byte[] mime, nuint mimeLen, byte[] codecs, nuint codecsLen);

    [System.Runtime.InteropServices.DllImport("kaya")]
    static extern nuint kaya_reader_peaks(ulong reader, ulong read, short[]? pairs, nuint cap);

    [System.Runtime.InteropServices.DllImport("kaya")]
    static extern nuint kaya_image_pixels(ulong image, byte[]? pixels, nuint cap,
        out uint width, out uint height);

    /// An image's size and premultiplied RGBA8 bytes, null for an image
    /// holding no picture. Any thread, no transaction.
    public static (uint Width, uint Height, byte[] Pixels)? ImagePixels(Image image)
    {
        nuint n = kaya_image_pixels(image.Id, null, 0, out _, out _);
        if (n == 0) return null;
        var pixels = new byte[n];
        nuint got = kaya_image_pixels(image.Id, pixels, n, out uint w, out uint h);
        return (w, h, got < n ? pixels[..(int)got] : pixels);
    }

    /// A finished peaks read's pairs, pulled when its reader_peaks is heard.
    internal static Peaks PulledPeaks(ulong reader, ReaderPeaked p)
    {
        int want = p.Count * (int)p.Channels * 2;
        var pairs = new short[want];
        nuint got = want == 0 ? 0 : kaya_reader_peaks(reader, p.ReadId, pairs, (nuint)want);
        if ((int)got != want)
            throw new InvalidOperationException(
                $"kaya: read {p.ReadId}'s peaks hold {got} values, its reader_peaks promised {want}");
        return new Peaks(p.SampleRate, p.SamplesPerPair, p.Channels, p.Count, pairs);
    }

    /// Whether this platform plays `mime` with `codecs` (an RFC 6381 list,
    /// "" for none): true exactly when loading such media would not fail as
    /// unsupported_codec or unsupported_container (docs/media-plan.md §8
    /// ruling 1). Any thread, no transaction.
    public static bool CanPlay(string mime, string codecs = "")
    {
        var m = System.Text.Encoding.UTF8.GetBytes(mime);
        var c = System.Text.Encoding.UTF8.GetBytes(codecs);
        return kaya_can_play(m, (nuint)m.Length, c, (nuint)c.Length) != 0;
    }
}

/// ONE OCCURRENCE, TYPED. The ring hands over a kind, an id, a key path
/// and an `object?` whose shape the KIND implies; KayaApp.OccurrenceOf is
/// the ONE place that implication is cashed in, so no dispatch arm
/// narrows a payload by hand and the switch does the narrowing the `!`
/// used to (the idiom review's C4). A kind with no arm here decodes to
/// null and is dropped, as an unregistered one already is.
abstract record Occurrence(ulong Id, List<object> Keys)
{
    /// No key path: the occurrence is a live-zone widget's, not a
    /// stamped copy's.
    internal bool Live => Keys.Count == 0;
}

sealed record ButtonClicked(ulong Id, List<object> Keys) : Occurrence(Id, Keys);
sealed record Activated(ulong Id, List<object> Keys) : Occurrence(Id, Keys);
sealed record SelectionChanged(ulong Id, List<object> Keys) : Occurrence(Id, Keys);

sealed record TextChanged(ulong Id, List<object> Keys, string Text) : Occurrence(Id, Keys);

sealed record Submitted(ulong Id, List<object> Keys, string Text) : Occurrence(Id, Keys);

sealed record Toggled(ulong Id, List<object> Keys, bool Checked) : Occurrence(Id, Keys);

sealed record ValueChanged(ulong Id, List<object> Keys, double Value) : Occurrence(Id, Keys);

sealed record ValueCommitted(ulong Id, List<object> Keys, double Value) : Occurrence(Id, Keys);

sealed record DateChanged(ulong Id, List<object> Keys, DateOnly Date) : Occurrence(Id, Keys);

sealed record TimeChanged(ulong Id, List<object> Keys, TimeOnly Time) : Occurrence(Id, Keys);

sealed record ColorChanged(ulong Id, List<object> Keys, Color Color) : Occurrence(Id, Keys);

sealed record RangeChanged(ulong Id, List<object> Keys, double Low, double High) : Occurrence(Id, Keys);

sealed record RangeCommitted(ulong Id, List<object> Keys, double Low, double High)
    : Occurrence(Id, Keys);

sealed record TextEdited(ulong Id, List<object> Keys, Edit Act) : Occurrence(Id, Keys);

sealed record TextFormatted(ulong Id, List<object> Keys, Format Act) : Occurrence(Id, Keys);

sealed record TextSelected(ulong Id, List<object> Keys, Selection Sel) : Occurrence(Id, Keys);

sealed record SortRequested(ulong Id, List<object> Keys, uint Column) : Occurrence(Id, Keys);

sealed record DrawRequested(ulong Id, List<object> Keys, List<object> Ask) : Occurrence(Id, Keys);

sealed record CloseRequested(ulong Id, List<object> Keys) : Occurrence(Id, Keys);

sealed record WindowClosed(ulong Id, List<object> Keys) : Occurrence(Id, Keys);

sealed record SectionSelected(ulong Id, List<object> Keys) : Occurrence(Id, Keys);

/// The document occurrences (docs/doctabs-plan.md §2.3): Id is the
/// document, or the window for the "+" and the two window-level ones.
sealed record DocumentSelected(ulong Id, List<object> Keys) : Occurrence(Id, Keys);

sealed record DocumentCloseRequested(ulong Id, List<object> Keys) : Occurrence(Id, Keys);

sealed record DocumentClosed(ulong Id, List<object> Keys) : Occurrence(Id, Keys);

sealed record NewDocumentRequested(ulong Id, List<object> Keys) : Occurrence(Id, Keys);

sealed record DocumentMoved(ulong Id, List<object> Keys, ulong Window, uint Index)
    : Occurrence(Id, Keys);

sealed record DocumentsCloseRequested(ulong Id, List<object> Keys, List<ulong> Documents)
    : Occurrence(Id, Keys);

sealed record DocumentsDetached(ulong Id, List<object> Keys, ulong Window, List<ulong> Documents)
    : Occurrence(Id, Keys);

sealed record FullscreenChanged(ulong Id, List<object> Keys, bool On) : Occurrence(Id, Keys);

sealed record EntryPopped(ulong Id, List<object> Keys) : Occurrence(Id, Keys);

sealed record BackRequested(ulong Id, List<object> Keys) : Occurrence(Id, Keys);

sealed record SheetDismissed(ulong Id, List<object> Keys) : Occurrence(Id, Keys);

sealed record DismissRequested(ulong Id, List<object> Keys) : Occurrence(Id, Keys);

sealed record AlertAnswered(ulong Id, List<object> Keys, AlertChoice Choice) : Occurrence(Id, Keys);

sealed record ToastAnswered(ulong Id, List<object> Keys, ToastOutcome Outcome) : Occurrence(Id, Keys);

sealed record LinkArrived(ulong Id, List<object> Keys, string Url,
    IReadOnlyDictionary<string, string> Params) : Occurrence(Id, Keys);

sealed record NotificationAnswered(ulong Id, List<object> Keys, NotificationOutcome Outcome)
    : Occurrence(Id, Keys);

sealed record FilesPicked(ulong Id, List<object> Keys, List<PickedFile> Files)
    : Occurrence(Id, Keys);

sealed record BackupLeft(ulong Id, List<object> Keys, LeftoverBackup Left)
    : Occurrence(Id, Keys);

sealed record ClipboardRead(ulong Id, List<object> Keys, Representation? Clip)
    : Occurrence(Id, Keys);

sealed record Pasted(ulong Id, List<object> Keys, Representation? Clip) : Occurrence(Id, Keys);

sealed record DropLanded(ulong Id, List<object> Keys, Dropped Answer) : Occurrence(Id, Keys);

sealed record DragEnded(ulong Id, List<object> Keys, Op? Operation) : Occurrence(Id, Keys);

sealed record MenuActivated(ulong Id, List<object> Keys) : Occurrence(Id, Keys);

sealed record MenuToggled(ulong Id, List<object> Keys, bool Checked) : Occurrence(Id, Keys);

sealed record MenuValueChanged(ulong Id, List<object> Keys, int Index) : Occurrence(Id, Keys);

/// An undo or a redo, as the CORE put it back; Redo tells them apart,
/// because one ledger walk is the same fold either way.
sealed record HistoryWalked(ulong Id, List<object> Keys, UndoStep Step, bool Redo)
    : Occurrence(Id, Keys);

// The media occurrences (docs/media-plan.md): Id is the PLAYER, the
// session's the app's one.
sealed record PlayerMoved(ulong Id, List<object> Keys, PlayerState State, MediaFailure? Failure,
    ulong DurationMs, uint Width, uint Height, uint Source, string Detail) : Occurrence(Id, Keys);

sealed record PlayerAt(ulong Id, List<object> Keys, ulong PositionMs, bool Seeked)
    : Occurrence(Id, Keys);

sealed record TracksListed(ulong Id, List<object> Keys, PlayerTracks Tracks)
    : Occurrence(Id, Keys);

sealed record CueChanged(ulong Id, List<object> Keys, string Text) : Occurrence(Id, Keys);

sealed record VideoShown(ulong Id, List<object> Keys, double Shown) : Occurrence(Id, Keys);

// A stamped image realized loading with no source, and its last loading
// copy torn down (docs/network-images-plan.md N8): Id is the template node.
sealed record ImageNeeded(ulong Id, List<object> Keys) : Occurrence(Id, Keys);

sealed record ImageReleased(ulong Id, List<object> Keys) : Occurrence(Id, Keys);

sealed record SessionActed(ulong Id, List<object> Keys, SessionAction Action)
    : Occurrence(Id, Keys);

// The reader's answers (docs/media-plan.md §8 ruling 4): Id is the READER,
// an image_loaded's the image.
sealed record ReaderFramed(ulong Id, List<object> Keys, ulong ReadId, Frame Frame)
    : Occurrence(Id, Keys);

sealed record ReaderProgressed(ulong Id, List<object> Keys, ulong ReadId, ulong DoneMs,
    ulong TotalMs) : Occurrence(Id, Keys);

sealed record ReaderPeaked(ulong Id, List<object> Keys, ulong ReadId, uint SampleRate,
    uint SamplesPerPair, uint Channels, int Count) : Occurrence(Id, Keys);

sealed record ReaderEnded(ulong Id, List<object> Keys, ulong ReadId, ReadOutcome Outcome)
    : Occurrence(Id, Keys);

sealed record ImageLoaded(ulong Id, List<object> Keys, uint Width, uint Height,
    MediaFailure? Failure, string Detail) : Occurrence(Id, Keys);

// The capture's (docs/capture-plan.md §2): Id is the CAPTURE; a permission's
// and a device list's are 0.
sealed record CaptureMoved(ulong Id, List<object> Keys, CaptureReading Reading, string Detail)
    : Occurrence(Id, Keys);

sealed record CaptureOverran(ulong Id, List<object> Keys, ulong BehindMs) : Occurrence(Id, Keys);

// The voice output's route (docs/capture-plan.md §5): Id is the VOICE.
sealed record VoiceRouted(ulong Id, List<object> Keys, VoiceRoute Route, string Detail) : Occurrence(Id, Keys);

sealed record PermissionHeard(ulong Id, List<object> Keys, CaptureKind Kind, Permission Permission)
    : Occurrence(Id, Keys);

sealed record DevicesListed(ulong Id, List<object> Keys, IReadOnlyList<CaptureDevice> Devices)
    : Occurrence(Id, Keys);

sealed record FamiliesListed(ulong Id, List<object> Keys, IReadOnlyList<string> Families)
    : Occurrence(Id, Keys);

sealed record FontFacesListed(ulong Id, List<object> Keys, string Family, IReadOnlyList<FontFace> Faces)
    : Occurrence(Id, Keys);

sealed record FontChosen(ulong Id, List<object> Keys, FontChoice? Choice) : Occurrence(Id, Keys);

/// One face of a family: the OpenType weight class (1 to 1000), the slope,
/// the width class (1 to 9, 5 normal), and the platform's name for it, for
/// showing only (docs/font-picker-plan.md §2.2).
public sealed record FontFace(int Weight, bool Italic, int Width, string Name);

/// A family and one of its faces: the font picker's answer.
public sealed record FontChoice(string Family, int Weight, bool Italic, int Width);

sealed class KayaInstance
{
    internal readonly List<object> Path;

    // Insertion-ordered AND keyed: every reader here walks it in order
    // and every keyed read is a lookup
    // (System.Collections.Generic.OrderedDictionary, .NET 9+).
    internal OrderedDictionary<object, object?> Entries = new();

    internal KayaInstance(IEnumerable<object> path) => Path = new List<object>(path);

    internal KayaInstance Clone() =>
        new(Path) { Entries = new OrderedDictionary<object, object?>(Entries) };
}

/// WHAT THIS HOST CAN DO — crates/kaya/src/app.rs carries the canonical
/// note. Named booleans, never the bits. CAPABILITIES INFORM; WALLS
/// REFUSE: a false here is not what makes a call illegal, it lets a guest
/// ask before it walks into the wall. AuxWindows: false on iOS and
/// Android, whose systems own surface geometry; there CreateWindow aborts
/// at the root. Notifications: a RUNTIME bit the host measures — this
/// process can post a local notification the desktop will show
/// (docs/tasks-s3-plan.md N3). Badge: SetBadge will show a number on the
/// app's icon (docs/app-badge-plan.md).
readonly record struct Caps(
    bool AuxWindows, bool Notifications, bool Badge, bool EmojiPicker, bool NotificationReply);

/// <summary>The header bar's sort indicator (docs/tables-plan.md):
/// which column shows it, in which direction — the GUEST's
/// declaration, re-sent with the new state after it handles a sort
/// request. The platform never sorts; a header click only asks.</summary>
readonly struct Sort
{
    internal readonly uint Sorted;
    internal readonly uint Direction;

    Sort(uint sorted, uint direction) { Sorted = sorted; Direction = direction; }

    /// <summary>The no-indicator bar.</summary>
    public static Sort None => new(0xFFFF_FFFF, 0);

    /// <summary>Ascending on <paramref name="column"/> (0-based).</summary>
    public static Sort Asc(uint column) => new(column, 0);

    /// <summary>Descending on <paramref name="column"/>.</summary>
    public static Sort Desc(uint column) => new(column, 1);
}

/// <summary>A canvas's coordinate system AND its natural size in
/// device-independent points (docs/canvas-plan.md §3.2). The op stream is
/// written in these units on every platform and in every language, so a
/// scene can freeze it.</summary>
readonly struct Viewbox
{
    internal readonly double W;
    internal readonly double H;

    public Viewbox(double w, double h) { W = w; H = h; }
}

/// <summary>The paint ROLE an op names. Never RGB: the roles resolve in
/// the core per appearance (docs/canvas-plan.md §3.4).</summary>
enum Paint : long
{
    /// The line.
    Series = KayaWire.PaintSeries,
    /// The area under it.
    SeriesFill = KayaWire.PaintSeriesFill,
    /// Gridlines.
    Grid = KayaWire.PaintGrid,
    /// Axis lines and tick labels.
    Axis = KayaWire.PaintAxis,
    /// The plot background.
    Ground = KayaWire.PaintGround,
    /// A series in the day's direction and the area under it (docs/looks-plan.md §3.3).
    Up = KayaWire.PaintUp,
    Down = KayaWire.PaintDown,
    UpFill = KayaWire.PaintUpFill,
    DownFill = KayaWire.PaintDownFill,
}

/// <summary>Which way a fill resolves its own crossings.</summary>
enum FillRule : long
{
    Nonzero = KayaWire.FillRuleNonzero,
    EvenOdd = KayaWire.FillRuleEvenOdd,
}

/// <summary>SVG's text-anchor: which end of the run sits at the anchor
/// point.</summary>
enum TextAlign : long
{
    Start = KayaWire.TextAlignStart,
    Middle = KayaWire.TextAlignMiddle,
    End = KayaWire.TextAlignEnd,
}

/// <summary>SVG's dominant-baseline: which horizontal line of the run
/// sits at the anchor point.</summary>
enum TextBaseline : long
{
    Alphabetic = KayaWire.TextBaselineAlphabetic,
    Middle = KayaWire.TextBaselineMiddle,
    Top = KayaWire.TextBaselineTop,
    Bottom = KayaWire.TextBaselineBottom,
}

/// An alert's answer: one of up to two named actions, or the platform's
/// own dismissal (Escape, a titlebar close, tapping outside a sheet).
enum AlertChoice : uint
{
    Action0 = 0,
    Action1 = 1,
    Cancel = KayaWire.AlertChoiceCancel,
}

static class AlertChoices
{
    /// The wire's number, refused naming one this build does not know
    /// (EditSources.FromWire's shape).
    internal static AlertChoice FromWire(uint choice) => choice switch
    {
        0 => AlertChoice.Action0,
        1 => AlertChoice.Action1,
        KayaWire.AlertChoiceCancel => AlertChoice.Cancel,
        _ => throw new InvalidOperationException(
            $"kaya: alert_result carries choice {choice}, which this build "
                + "does not know"),
    };
}

/// docs/toast-plan.md T5.
enum ToastOutcome : uint
{
    Action = KayaWire.ToastOutcomeAction,
    Closed = KayaWire.ToastOutcomeClosed,
}

/// docs/toast-plan.md T6.
enum ToastDuration : uint
{
    Short = KayaWire.ToastDurationShort,
    Long = KayaWire.ToastDurationLong,
}

static class ToastOutcomes
{
    internal static ToastOutcome FromWire(uint outcome) => outcome switch
    {
        KayaWire.ToastOutcomeAction => ToastOutcome.Action,
        KayaWire.ToastOutcomeClosed => ToastOutcome.Closed,
        _ => throw new InvalidOperationException(
            $"kaya: toast_result carries outcome {outcome}, which this build "
                + "does not know"),
    };
}

/// A posted notification's outcome (docs/tasks-s3-plan.md N1, N2): opened,
/// refused, or a reply from its field carrying the text the user sent
/// (docs/notification-reply-plan.md). Compared by value, so
/// `outcome is NotificationOutcome.Replied(var text)` reads it.
abstract record NotificationOutcome
{
    public sealed record Activated() : NotificationOutcome
    {
        public override string ToString() => "activated";
    }

    public sealed record Refused() : NotificationOutcome
    {
        public override string ToString() => "refused";
    }

    public sealed record Replied(string Text) : NotificationOutcome
    {
        public override string ToString() => "replied";
    }
}

static class NotificationOutcomes
{
    /// The wire's number, refused naming one this build does not know
    /// (EditSources.FromWire's shape). A reply arrives as its own record.
    internal static NotificationOutcome FromWire(uint outcome) => outcome switch
    {
        KayaWire.NotificationOutcomeActivated => new NotificationOutcome.Activated(),
        KayaWire.NotificationOutcomeRefused => new NotificationOutcome.Refused(),
        _ => throw new InvalidOperationException(
            $"kaya: notification_result carries outcome {outcome}, which this "
                + "build does not know"),
    };
}

/// A window's sections chrome (docs/tasks-s2b-plan.md).
enum SectionsPresentation : long
{
    Auto = KayaWire.SectionsPresentationAuto,
    Bar = KayaWire.SectionsPresentationBar,
    Sidebar = KayaWire.SectionsPresentationSidebar,
}

/// <summary>The drawing scope's recorder. The calls read as
/// immediate-mode drawing; they are recorded, and ONE record is submitted
/// when the scope closes — the For template trace's fiction with a
/// drawing scope instead of a loop (docs/canvas-plan.md §2.1).</summary>
sealed class Draw
{
    internal readonly List<object> Ops = new();

    internal Draw(Viewbox viewbox) => Viewbox = viewbox;

    /// <summary>The box this drawing is written in, so a chart can
    /// compute its own extents without the app carrying the numbers
    /// twice.</summary>
    public Viewbox Viewbox { get; }

    Draw Op(long code, params object[] operands)
    {
        Ops.Add(code);
        Ops.AddRange(operands);
        return this;
    }

    /// <summary>Start a subpath at (x, y).</summary>
    public Draw MoveTo(double x, double y) => Op(KayaWire.DrawOpMoveTo, x, y);

    /// <summary>Extend the current subpath to (x, y).</summary>
    public Draw LineTo(double x, double y) => Op(KayaWire.DrawOpLineTo, x, y);

    /// <summary>Close the current subpath.</summary>
    public Draw Close() => Op(KayaWire.DrawOpClose);

    /// <summary>MoveTo the first point and LineTo the rest — the chart's
    /// own shape, spelled once.</summary>
    public Draw Polyline(IReadOnlyList<(double X, double Y)> points)
    {
        for (int i = 0; i < points.Count; i++)
        {
            if (i == 0) MoveTo(points[i].X, points[i].Y);
            else LineTo(points[i].X, points[i].Y);
        }
        return this;
    }

    /// <summary>Stroke the built path and clear it. `width` is in
    /// device-independent points and does NOT carry the viewbox stretch,
    /// so a 1pt gridline is 1pt at every canvas size (§3.2).</summary>
    public Draw Stroke(Paint paint, double width) =>
        Op(KayaWire.DrawOpStroke, (long)paint, width);

    /// <summary>Fill the built path and clear it.</summary>
    public Draw Fill(Paint paint, FillRule rule = FillRule.Nonzero) =>
        Op(KayaWire.DrawOpFill, (long)paint, (long)rule);

    /// <summary>Select the face for subsequent text ops. `asset` is an
    /// ordinary asset name; "" is kaya's own embedded default face, which
    /// is why a canvas can always draw text (§4.2). `size` is in
    /// device-independent points.</summary>
    public Draw Font(double size, string asset = "", long weight = 400) =>
        Op(KayaWire.DrawOpFont, asset, size, weight);

    /// <summary>Draw ONE LINE with its anchor at (x, y). A line break in
    /// `s` is refused by the core (§3.3).</summary>
    public Draw Text(double x, double y, string s, Paint paint,
        TextAlign align = TextAlign.Start,
        TextBaseline baseline = TextBaseline.Alphabetic) =>
        Op(KayaWire.DrawOpText, x, y, (long)paint, (long)align, (long)baseline, s);

    /// <summary>Draw a core-held image into the rectangle at (x, y), `w` by
    /// `h` (docs/media-plan.md §8 ruling 3); one holding no picture, or
    /// released, is refused.</summary>
    public Draw Image(Image image, double x, double y, double w, double h) =>
        Op(KayaWire.DrawOpImage, (long)image.Id, x, y, w, h);
}

/// The app's preferences store (docs/tasks-s4-plan.md P2/P3): a small
/// typed key-value record under the app's id, the platform's own where
/// the platform has one — UserDefaults on Apple, SharedPreferences on
/// Android, a key file on Linux and Windows.
///
/// A PULL, NOT A SIGNAL: a setting is read when the app builds and
/// written when the user changes it. Every Get takes the default it
/// answers when the key is absent OR holds another type. Writes are
/// durable when they return, and the store may be used from any thread.
readonly struct PrefsHandle
{
    /// A guest may READ any key and WRITE any key kaya has not reserved
    /// (docs/tasks-s4-plan.md P4: window memory lives under `kaya.`).
    static string Key(string key)
    {
        if (string.IsNullOrEmpty(key))
            throw new ArgumentException("kaya: a preference key must not be empty");
        return key;
    }

    static string WriteKey(string key)
    {
        Key(key);
        if (key.StartsWith("kaya.", StringComparison.Ordinal))
            throw new ArgumentException(
                $"kaya: preference key \"{key}\" is reserved "
                + "(the kaya. prefix is kaya's own)");
        return key;
    }

    public string GetString(string key, string def) =>
        Kaya.PrefGetString(Key(key)) ?? def;

    public long GetI64(string key, long def) =>
        Kaya.PrefGetI64(Key(key)) ?? def;

    public double GetF64(string key, double def) =>
        Kaya.PrefGetF64(Key(key)) ?? def;

    public bool GetBool(string key, bool def) =>
        Kaya.PrefGetBool(Key(key)) ?? def;

    public void SetString(string key, string value) =>
        Kaya.PrefSetString(WriteKey(key), value);

    public void SetI64(string key, long value) =>
        Kaya.PrefSetI64(WriteKey(key), value);

    public void SetF64(string key, double value) =>
        Kaya.PrefSetF64(WriteKey(key), value);

    public void SetBool(string key, bool value) =>
        Kaya.PrefSetBool(WriteKey(key), value);

    public void Remove(string key) => Kaya.PrefRemove(WriteKey(key));
}

/// The session store (docs/restoration-plan.md SR3): Prefs' four types with a
/// session's lifetime, scoped to the app, a window or a document, read before
/// the first build and written whenever a value changes. The platform decides
/// whether a launch continues the last (KayaApp.Restored). Do not put secrets
/// in it (SR7).
readonly struct SessionHandle
{
    readonly uint scope;
    readonly ulong id;

    internal SessionHandle(uint scope, ulong id)
    {
        this.scope = scope;
        this.id = id;
    }

    static string Key(string key)
    {
        if (string.IsNullOrEmpty(key))
            throw new ArgumentException("kaya: a session key must not be empty");
        return key;
    }

    static string WriteKey(string key)
    {
        Key(key);
        if (key.StartsWith("kaya.", StringComparison.Ordinal))
            throw new ArgumentException(
                $"kaya: session key \"{key}\" is reserved (the kaya. prefix is kaya's own)");
        return key;
    }

    public string GetString(string key, string def) => Kaya.SessionGetString(scope, id, Key(key)) ?? def;

    public long GetI64(string key, long def) => Kaya.SessionGetI64(scope, id, Key(key)) ?? def;

    public double GetF64(string key, double def) => Kaya.SessionGetF64(scope, id, Key(key)) ?? def;

    public bool GetBool(string key, bool def) => Kaya.SessionGetBool(scope, id, Key(key)) ?? def;

    public void SetString(string key, string value) => Kaya.SessionSetString(scope, id, WriteKey(key), value);

    public void SetI64(string key, long value) => Kaya.SessionSetI64(scope, id, WriteKey(key), value);

    public void SetF64(string key, double value) => Kaya.SessionSetF64(scope, id, WriteKey(key), value);

    public void SetBool(string key, bool value) => Kaya.SessionSetBool(scope, id, WriteKey(key), value);

    public void Remove(string key) => Kaya.SessionRemove(scope, id, WriteKey(key));
}

/// One window as the last launch left it (docs/restoration-plan.md SR9):
/// recreate it from its scope's values and hand the id back through
/// CreateWindow's restore. ActiveDocument and Section are 0 for none.
public readonly record struct RestoredWindow(
    ulong Id, IReadOnlyList<ulong> Documents, ulong ActiveDocument, ulong Section, uint Depth);

/// A durable reference that did not mint or redeem (docs/restoration-plan.md
/// SR12): Refusal is one of missing, revoked, provider_gone, foreign, cap. A
/// failed redeem does not forget the token.
sealed class ReferenceException(string refusal, string message) : Exception(message)
{
    internal static readonly string[] Refusals = ["", "missing", "revoked", "provider_gone", "foreign", "cap"];

    public string Refusal { get; } = refusal;
}

/// A redeemed reference: the file, and the token to keep, which is a new one
/// when the platform re-minted it.
public readonly record struct Redeemed(PickedFile File, string Token);

sealed class KayaApp
{
    /// This host's capabilities. Constant for the life of the process,
    /// so asking once and remembering is fine.
    public static Caps Capabilities()
    {
        ulong bits = Kaya.CapabilityBits();
        return new Caps(
            (bits & Kaya.CAP_AUX_WINDOWS) != 0,
            (bits & Kaya.CAP_NOTIFICATIONS) != 0,
            (bits & Kaya.CAP_BADGE) != 0,
            (bits & Kaya.CAP_EMOJI_PICKER) != 0,
            (bits & Kaya.CAP_NOTIFICATION_REPLY) != 0);
    }

    /// The notification_result decision, in a method of its own because
    /// the ring loop's switch has no seam a test can reach (the ring is
    /// raw memory) — Go's `notificationResult` for the same reason, and
    /// tools/checks/csharp-notify drives the three cases through here.
    /// THE ORDER IS THE SEMANTICS (docs/tasks-s9-plan.md R1) and
    /// tools/check-sugar-surface.py reads it out of this body: the
    /// one-shot handler bound at the show first, retiring with the
    /// result; else the process-level one, which does not; else the drop
    /// is announced.
    internal void FullscreenChangedTo(ulong window, bool on)
    {
        if (fullscreenChanged.TryGetValue(window, out var fn)) Dispatch(tx => fn(tx, on));
    }

    /// The backup_left arm: the process-level handler, or the announced
    /// drop, and the backup stays for the next launch.
    internal void BackupLeftArrived(LeftoverBackup left)
    {
        if (backupLeft is { } handler)
            Dispatch(tx => handler(tx, left));
        else
            Console.Error.WriteLine(
                $"kaya: a save of {left.Name} did not finish and left a backup, and no "
                + "handler is registered (App.OnBackupLeft); it stays for the next launch");
    }

    internal void NotificationResult(ulong id, NotificationOutcome outcome)
    {
        if (notifications.Remove(id, out var fn))
            Dispatch(tx => fn(tx, outcome));
        else if (notificationActivation is { } act)
            Dispatch(tx => act(tx, id, outcome));
        else
        {
            string word = outcome.ToString();
            Console.Error.WriteLine(
                $"kaya: notification {id} outcome {word} reached no "
                + "handler — none was bound at the show and no "
                + "process-level handler is registered "
                + "(App.OnNotificationActivation)");
        }
    }

    /// The app's OWN writable directory (docs/tasks-s4-plan.md P1):
    /// Application Support/&lt;id&gt; on macOS, Documents on iOS, the files
    /// directory on Android, $XDG_DATA_HOME/&lt;id&gt; on Linux,
    /// %LOCALAPPDATA%\&lt;id&gt; on Windows. Created on first ask.
    ///
    /// KAYA OWNS THE PLACE AND NOTHING ELSE: the app's document is the
    /// app's, written the standard way (Microsoft.Data.Sqlite is the
    /// recommendation). Settings are small and typed and belong in Prefs.
    ///
    /// THROWS where the platform has handed no directory over — an error
    /// state a guest cannot plan around, so all nine bindings refuse
    /// rather than answering an absent value (ruled 2026-09-09).
    public static string AppDataDir()
    {
        string dir = Kaya.AppDataDir();
        if (dir.Length == 0)
            throw new InvalidOperationException(
                "kaya: app_data_dir asked before the platform handed one "
                + "over (Android before attach)");
        return dir;
    }

    /// The app's preferences store — one per process.
    public static PrefsHandle Prefs() => default;

    /// The session store's app scope (docs/restoration-plan.md SR3).
    public static SessionHandle Session() => new(0, 0);

    /// A window's session scope, discarded with the window (SR9).
    public static SessionHandle WindowSession(ulong window) => new(1, window);

    /// A document's session scope, discarded with the document (SR9).
    public static SessionHandle DocumentSession(ulong document) => new(2, document);

    /// Which launch this is (SR6): "fresh", "resumed" or "recovered", final
    /// before the first build.
    public static string Restored() => new[] { "fresh", "resumed", "recovered" }[Kaya.kaya_session_restored()];

    /// The windows the last launch left, the primary first; empty on a fresh
    /// launch. A scope not taken back is discarded at the first idle after the
    /// first build (SR9).
    public static IReadOnlyList<RestoredWindow> RestoredWindows() => Kaya.SessionWindows();

    /// An ordinary picked file for a token PickedFile.Reference minted, at this
    /// launch or an earlier one (SR11). Throws ReferenceException.
    public static Redeemed Redeem(string token)
    {
        var (code, handle, text) = Kaya.ReferenceRedeem(token);
        if (code != 0) throw new ReferenceException(ReferenceException.Refusals[code], text);
        var file = new PickedFile(handle, Kaya.PickedText(handle, 0) ?? "", Kaya.PickedText(handle, 1));
        return new Redeemed(file, text);
    }

    /// Releases a reference from kaya's durable count (SR13).
    public static void Forget(string token) => Kaya.ReferenceForget(token);

    /// What Run does first (kaya_prepare_process): a host that picks its scene
    /// from the environment calls it before reading, since act two of a
    /// relaunch learns its scene only from the marker this adopts (docs/traps.md,
    /// a Python guest read the session store before kaya_run).
    /// An environment variable as the process holds it now, which a host that
    /// picks its scene after PrepareProcess reads (docs/traps.md, a Python guest
    /// read the session store before kaya_run).
    public static string? Env(string name) => Kaya.Env(name);

    public static void PrepareProcess()
    {
        Kaya.Init();
        Kaya.kaya_prepare_process();
    }

    // Work handed over by other threads, waiting to run as transactions
    // on the app thread. THE ONLY STATE HERE TOUCHED FROM ANOTHER THREAD,
    // and the only reason this class carries a lock at all.
    readonly object postLock = new object();
    List<Action<Tx>> posted = new List<Action<Tx>>();
    List<Action> asyncJobs = new();

    sealed class AppThreadContext(KayaApp app) : SynchronizationContext
    {
        public override void Post(SendOrPostCallback callback, object? state) =>
            app.QueueAsync(() => callback(state));
    }

    internal void InstallAsyncContext() =>
        SynchronizationContext.SetSynchronizationContext(new AppThreadContext(this));

    internal void QueueAsync(Action job)
    {
        lock (postLock) asyncJobs.Add(job);
        Kaya.Wake();
    }

    internal void DrainAsync()
    {
        RequireAppThread();
        if (CurrentTx != null)
            throw new InvalidOperationException("kaya: async work cannot run inside a transaction");
        List<Action> batch;
        lock (postLock)
        {
            batch = asyncJobs;
            asyncJobs = new();
        }
        foreach (var job in batch)
        {
            try { job(); }
            catch (Exception e)
            {
                Console.Error.WriteLine(e);
                Console.Error.WriteLine(
                    "kaya: async handler failed; no transaction was rolled back by this reporter; completed transactions remain committed");
            }
        }
    }

    // Signals recomputed from a collection after each of its
    // mutations, written into the same transaction.
    internal readonly Dictionary<ulong, List<Action<Tx>>> Derived = new();

    // Each canvas's declared viewbox, so a redraw in a LATER transaction
    // does not have to repeat it (docs/canvas-plan.md §2.2).
    internal readonly Dictionary<ulong, Viewbox> CanvasViewboxes = new();

    // The canvas's drawing-as-a-function-of-size (docs/canvas-plan.md
    // §3.2.1), keyed by canvas widget id. DispatchLoop answers the ask
    // itself and the guest never sees it. ONE ARITY FOR BOTH POLICIES —
    // the third argument is the frame's time in seconds, 0 for a plain
    // redraw — because a TICK canvas is asked as a `draw_requested` once
    // before its first frame.
    readonly Dictionary<ulong, Action<Draw, Viewbox, double>> draws = new();

    // No `nodes`: template nodes draw from `widgets`, one sequence per
    // app (DESIGN.md, Binding conventions).
    ulong signals, widgets, collections, menuItems;
    readonly Dictionary<ulong, Action<Tx>> widgetHandlers = new();
    readonly Dictionary<ulong, Action<Tx>> widgetActivates = new();
    readonly Dictionary<ulong, Action<Tx, List<object>>> nodeActivates = new();
    readonly Dictionary<ulong, Action<Tx>> widgetSelects = new();
    readonly Dictionary<ulong, Action<Tx, List<object>>> nodeSelects = new();
    // Table sort requests, keyed by the For container's widget id
    // (docs/tables-plan.md): the handler receives the 0-based column.
    readonly Dictionary<ulong, Action<Tx, uint>> sortHandlers = new();
    // The same, keyed by a NESTED For's template node: one bar per
    // stamped copy, so the handler also receives that copy's key path.
    readonly Dictionary<ulong, Action<Tx, List<object>, uint>> nodeSorts = new();
    // Menu dispatch tables, keyed by MENU ITEM id — their own id space,
    // separate from every widget/node table. The node flavors receive
    // the stamped copy's key path.
    internal readonly Dictionary<ulong, Action<Tx>> menuActivated = new();
    internal readonly Dictionary<ulong, Action<Tx, List<object>>> menuActivatedNode = new();
    internal readonly Dictionary<ulong, Action<Tx, bool>> menuToggled = new();
    internal readonly Dictionary<ulong, Action<Tx, List<object>, bool>> menuToggledNode = new();
    internal readonly Dictionary<ulong, Action<Tx, int>> menuSelected = new();
    internal readonly Dictionary<ulong, Action<Tx, List<object>, int>> menuSelectedNode = new();
    readonly Dictionary<ulong, Action<Tx, List<object>>> nodeHandlers = new();
    readonly Dictionary<ulong, Action<Tx, string>> widgetChanges = new();
    readonly Dictionary<ulong, Action<Tx, List<object>, string>> nodeChanges = new();
    readonly Dictionary<ulong, Action<Tx, string>> widgetSubmits = new();
    readonly Dictionary<ulong, Action<Tx, List<object>, string>> nodeSubmits = new();
    // A rich textarea's addressed edits and toolbar acts, plus the
    // mirror both fold into (docs/rich-text-plan.md R1).
    readonly Dictionary<ulong, Action<Tx, Edit>> widgetEdits = new();
    readonly Dictionary<ulong, Action<Tx, Format>> widgetFormats = new();
    readonly Dictionary<ulong, Document> documents = new();
    // A stamped copy's own acts (docs/rich-text-plan.md §19): the
    // handlers, and the template node -> (collection, field) every
    // document-bound textarea registers so the act folds into its row.
    readonly Dictionary<ulong, Action<Tx, List<object>, Edit>> nodeEdits = new();
    readonly Dictionary<ulong, Action<Tx, List<object>, Format>> nodeFormats = new();
    readonly Dictionary<ulong, Action<Tx, Selection>> widgetSelections = new();
    readonly Dictionary<ulong, Action<Tx, List<object>, Selection>> nodeSelections = new();
    internal readonly Dictionary<ulong, (ulong Collection, uint Field)> DocumentBinds = new();
    readonly Dictionary<ulong, Action<Tx, bool>> widgetToggles = new();
    readonly Dictionary<ulong, Action<Tx, double>> widgetValues = new();
    readonly Dictionary<ulong, Action<Tx, List<object>, bool>> nodeToggles = new();
    readonly Dictionary<ulong, Action<Tx, List<object>, double>> nodeValues = new();
    readonly Dictionary<ulong, Action<Tx, double>> widgetCommits = new();
    readonly Dictionary<ulong, Action<Tx, List<object>, double>> nodeCommits = new();
    readonly Dictionary<ulong, Action<Tx, DateOnly>> widgetDates = new();
    readonly Dictionary<ulong, Action<Tx, List<object>, DateOnly>> nodeDates = new();
    readonly Dictionary<ulong, Action<Tx, TimeOnly>> widgetTimes = new();
    readonly Dictionary<ulong, Action<Tx, List<object>, TimeOnly>> nodeTimes = new();
    readonly Dictionary<ulong, Action<Tx, Color>> widgetColors = new();
    readonly Dictionary<ulong, Action<Tx, List<object>, Color>> nodeColors = new();
    readonly Dictionary<ulong, Action<Tx, double, double>> widgetRanges = new();
    readonly Dictionary<ulong, Action<Tx, List<object>, double, double>> nodeRanges = new();
    readonly Dictionary<ulong, Action<Tx, double, double>> widgetRangeCommits = new();
    readonly Dictionary<ulong, Action<Tx, List<object>, double, double>> nodeRangeCommits = new();
    // Each player's mirror and occurrence handlers, keyed by player id,
    // and the video views' visibility (docs/media-plan.md §2, §3, §7b).
    ulong players;
    readonly Dictionary<ulong, PlayerReading> playerReadings = new();
    readonly Dictionary<ulong, PlayerTracks> playerTracks = new();
    readonly Dictionary<ulong, string> playerCues = new();
    readonly Dictionary<ulong, Action<Tx, PlayerState>> playerStates = new();
    readonly Dictionary<ulong, Action<Tx>> playerEnded = new();
    readonly Dictionary<ulong, Action<Tx, MediaFailure, string>> playerFailed = new();
    readonly Dictionary<ulong, Action<Tx, ulong>> playerSeeks = new();
    readonly Dictionary<ulong, Action<Tx, ulong>> playerPositions = new();
    readonly Dictionary<ulong, Action<Tx, PlayerTracks>> playerTracksHandlers = new();
    readonly Dictionary<ulong, Action<Tx, string>> playerCueHandlers = new();
    readonly Dictionary<ulong, Action<Tx, double>> widgetVisibility = new();
    readonly Dictionary<ulong, Action<Tx, List<object>, double>> nodeVisibility = new();
    Action<Tx, SessionAction>? sessionHandler;
    // The reader's three id spaces (docs/media-plan.md §8 ruling 4), the
    // read each reader has in flight, the reads the app gave up on, and the
    // one-shot registrations, retired by the read's end or the image's load.
    ulong readers, reads, images;
    readonly Dictionary<ulong, ulong> readsInFlight = new();
    internal readonly HashSet<ulong> abandonedReads = new();
    internal readonly Dictionary<ulong, ReadHandlers> readHandlers = new();
    internal readonly Dictionary<ulong, (Action<Tx, uint, uint>? Loaded,
        Action<Tx, MediaFailure, string>? Failed)> imageLoads = new();

    internal sealed record ReadHandlers(Action<Tx, Frame>? OnFrame = null,
        Action<Tx, ulong, ulong>? OnProgress = null, Action<Tx, Peaks>? OnPeaks = null,
        Action<Tx, ReadOutcome>? OnDone = null);
    // Window lifecycle: one handler each, receiving the window id.
    internal readonly Dictionary<ulong, Action<Tx>> closeRequested = new();
    internal readonly Dictionary<ulong, Action<Tx>> entryPopped = new();
    internal readonly Dictionary<ulong, Action<Tx>> backRequested = new();
    // Per-sheet, keyed by sheet surface id (docs/sheet-plan.md).
    internal readonly Dictionary<ulong, Action<Tx>> sheetDismissed = new();
    internal readonly Dictionary<ulong, Action<Tx>> dismissRequested = new();
    internal readonly Dictionary<ulong, Action<Tx>> sectionSelected = new();
    // Per document and per window (docs/doctabs-plan.md §2.3).
    internal readonly Dictionary<ulong, Action<Tx>> documentSelected = new();
    internal readonly Dictionary<ulong, Action<Tx>> documentCloseRequested = new();
    internal readonly Dictionary<ulong, Action<Tx>> documentClosed = new();
    internal readonly Dictionary<ulong, Action<Tx, ulong, uint>> documentMoved = new();
    internal readonly Dictionary<ulong, Action<Tx>> newDocument = new();
    internal readonly Dictionary<ulong, Action<Tx, List<ulong>>> documentsCloseRequested = new();
    internal readonly Dictionary<ulong, Action<Tx, ulong, List<ulong>>> documentsDetached = new();
    internal readonly Dictionary<ulong, Action<Tx>> windowClosed = new();
    // NOT one-shot (docs/fullscreen-plan.md).
    internal readonly Dictionary<ulong, Action<Tx, bool>> fullscreenChanged = new();
    // The ledger's two reports, keyed by WINDOW because the ledger is
    // (docs/undo-plan.md §3). NOT one-shot, unlike the alert's table: a
    // history is walked as often as the user likes.
    internal readonly Dictionary<ulong, Action<Tx, string, UndoDelta>> undone = new();
    internal readonly Dictionary<ulong, Action<Tx, string, UndoDelta>> redone = new();
    internal readonly Dictionary<ulong, Action<Tx, AlertChoice>> alerts = new();
    internal readonly Dictionary<ulong, Action<Tx, ToastOutcome>> toasts = new();

    // One-shot, keyed by the GUEST's notification id (the alert's
    // grammar; many may be live at once).
    internal readonly Dictionary<ulong, Action<Tx, NotificationOutcome>> notifications = new();
    // NOT one-shot, and not keyed at all: the process-level handler for
    // a result whose id has none above (docs/tasks-s9-plan.md R1). A
    // relaunched process never called ShowNotification.
    internal Action<Tx, ulong, NotificationOutcome>? notificationActivation;
    internal Action<Tx, LeftoverBackup>? backupLeft;
    // NOT one-shot either: a route declared by Link answers every URL
    // that matches it, for the life of the process
    // (docs/app-links-plan.md §4), and the core owns the pattern table —
    // nothing is kept here but the handler.
    internal readonly Dictionary<ulong, Action<Tx, IReadOnlyDictionary<string, string>>> links = new();
    internal ulong nextLinkRoute;
    // Link may be called before the first transaction, so its record
    // waits here for one (Tx.SubmitIfAny drains it head-first).
    internal readonly List<byte[]> pendingRecords = new();
    // BOTH DIALOG KINDS LIVE HERE: a save request answers on the
    // picker's grammar out of the picker's id space (docs/save-plan.md
    // D2), narrowed to "one or none" at Tx.SaveFile.
    internal readonly Dictionary<ulong, Action<Tx, List<PickedFile>>> fileDialogs = new();
    internal readonly Dictionary<ulong, Action<Tx, FontChoice?>> fontDialogs = new();
    // Clipboard reads share the alert's request/result grammar: one-shot,
    // keyed by request id.
    internal readonly Dictionary<ulong, Action<Tx, Representation?>> clipboardReads = new();
    internal readonly Dictionary<ulong, Action<Tx, Representation>> widgetPastes = new();
    internal readonly Dictionary<ulong, Action<Tx, List<object>, Representation>> nodePastes = new();
    internal readonly Dictionary<ulong, Action<Tx, Dropped>> widgetDrops = new();
    internal readonly Dictionary<ulong, Action<Tx, List<object>, Dropped>> nodeDrops = new();
    internal readonly Dictionary<ulong, Action<Tx, Op?>> dragEnded = new();
    internal readonly Dictionary<ulong, Action<Tx, List<object>, Op?>> nodeDragEnded = new();
    internal ulong nextAlert;
    internal ulong nextFileDialog;
    internal ulong nextClipboardRead;
    internal ulong liveAlert, liveFileDialog;

    // The collection is the model — the only copy: every mutation op
    // edits it and queues the wire delta in the same call. Children
    // records the declared-inside-a-For edges the model purges along
    // when a parent entry's copy is torn down.
    internal readonly Dictionary<ulong, List<KayaInstance>> Model = new();
    // The fresh-key minter's counters, one per collection INSTANCE —
    // keyed by (collection, PATH), because an instance is a table and
    // keys are unique within one. OUTSIDE the rollback journal on
    // purpose: a minted key is spent, so an abandoned transaction leaves
    // the counter where it is and no key is handed out twice
    // (docs/fresh-key-plan.md).
    readonly Dictionary<ulong, List<(List<object> Path, long Counter)>> fresh = new();
    // How to turn one collection's WIRE fields back into the object the
    // model keeps, per collection id. Registered where the type is known
    // (KayaRecords.CollectionOf, KayaSums.SumOf, the scalar
    // Tx.Collection), because only an undo travels this direction.
    internal readonly Dictionary<ulong, Func<uint, List<object>, object?, object?>> Rehydrate = new();
    // The ambient app/tx pair exists because the comparison operators
    // are static and a Signal is only an id (one app per guest process).
    internal static KayaApp? Ambient;
    internal Tx? CurrentTx;
    internal readonly Dictionary<ulong, object> SignalMirrors = new();
    internal readonly Dictionary<ulong, List<Action<Tx>>> SignalDeps = new();
    // The ambient parent stack: containers push their id around their
    // body, constructors parent to the top, and 0 is the template-root
    // sentinel.
    internal readonly List<ulong> Parents = new();
    internal readonly Dictionary<ulong, List<ulong>> Children = new();
    internal readonly List<ulong> OpenFors = new();
    // >0 while a template body is being declared (a For body, a When
    // body, or an open row trace); OpenFors tracks Fors only. The
    // template records once and replays, so a model read inside its body
    // would bake one snapshot into every stamp — mirror reads throw
    // while this is armed; live-zone, handler and build reads stay legal.
    internal int TplDepth;

    public KayaApp()
    {
        Ambient = this;
        Kaya.Init();
    }

    internal Signal NextSignal() => new(++signals);

    internal Widget NextWidget() => new(++widgets);

    internal MenuItem NextMenuItem() => new(++menuItems);

    internal Node NextNode() => new(++widgets);

    internal Player NextPlayer() => new(++players);

    internal Reader NextReader() => new(++readers);

    internal Read NextRead(Reader reader)
    {
        var read = new Read(++reads);
        readsInFlight[reader.Id] = read.Id;
        return read;
    }

    internal ulong NextImages(int n)
    {
        ulong first = images + 1;
        images += (ulong)n;
        return first;
    }

    internal ulong? ReadInFlight(Reader reader) =>
        readsInFlight.TryGetValue(reader.Id, out var read) ? read : null;

    /// The app gave up on `read`: answers of it still in the ring are not
    /// heard, and the images they carry are released by the next commit.
    internal void Abandon(ulong read)
    {
        abandonedReads.Add(read);
        foreach (var (reader, r) in readsInFlight)
            if (r == read) readsInFlight.Remove(reader);
    }

    internal Collection NextCollection() => new(++collections, Array.Empty<object>());

    /// A collection declared inside a For's template is torn down with
    /// its copies: record the edge so the model purges along it.
    internal void RegisterCollection(ulong id)
    {
        if (OpenFors.Count == 0)
            return;
        ulong parent = OpenFors[^1];
        if (!Children.TryGetValue(parent, out var kids))
            Children[parent] = kids = new List<ulong>();
        kids.Add(id);
    }

    internal static bool PathEq(IReadOnlyList<object> a, IReadOnlyList<object> b, int len)
    {
        if (a.Count < len || b.Count < len)
            return false;
        for (int i = 0; i < len; i++)
            if (!Equals(a[i], b[i]))
                return false;
        return true;
    }

    internal KayaInstance? InstanceOf(ulong coll, IReadOnlyList<object> path)
    {
        if (!Model.TryGetValue(coll, out var instances))
            return null;
        foreach (var instance in instances)
            if (instance.Path.Count == path.Count && PathEq(instance.Path, path, path.Count))
                return instance;
        return null;
    }

    /// One instance's fresh-key counter, made if this is the first anyone
    /// has asked. A List entry is a value tuple, so the new count is
    /// written back rather than mutated through the indexer.
    long WithCounter(ulong coll, IReadOnlyList<object> path, Func<long, long> body)
    {
        if (!fresh.TryGetValue(coll, out var instances))
            fresh[coll] = instances = new List<(List<object>, long)>();
        int at = instances.FindIndex(i =>
            i.Path.Count == path.Count && PathEq(i.Path, path, path.Count));
        if (at < 0)
        {
            instances.Add((new List<object>(path), 0));
            at = instances.Count - 1;
        }
        long next = body(instances[at].Counter);
        instances[at] = (instances[at].Path, next);
        return next;
    }

    /// The next fresh key for one instance: counter+1, and the counter
    /// keeps it. Monotonic by construction — nothing else writes it
    /// downwards (see Tx.InsertFresh).
    internal long MintKey(ulong coll, IReadOnlyList<object> path) =>
        WithCounter(coll, path, counter => counter + 1);

    /// An explicit key, shown to the minter on its way into the table. A
    /// numeric key at or above the counter carries it up; anything else
    /// moves nothing, having no way to collide with an I64. BOTH C#
    /// INTEGER SPELLINGS COUNT: KayaWire.Encode widens an int to the
    /// wire's I64, so `Insert(c, 5, ...)` and `Insert(c, 5L, ...)` name
    /// one entry, while the mirror's Equals says 5 and 5L differ.
    internal void AbsorbKey(ulong coll, IReadOnlyList<object> path, object key)
    {
        long n;
        if (key is long l)
            n = l;
        else if (key is int i)
            n = i;
        else
            return;
        WithCounter(coll, path, counter => counter > n ? counter : n);
    }

    /// Fold an undo's payload into the mirrors. The payload is
    /// core-authoritative, so nothing here re-derives anything. NO DERIVED
    /// RECOMPUTE, deliberately: a derived signal's write rode the same
    /// transaction as the mutation that caused it, so the core restored it
    /// too — recomputing here would write a value the ledger never banked,
    /// outside any transaction.
    internal void AbsorbUndo(UndoDelta delta)
    {
        foreach (var signal in delta.Signals)
            SignalMirrors[signal.Signal] = signal.Value;
        foreach (var entry in delta.Entries)
        {
            if (!Model.TryGetValue(entry.Collection, out var instances))
                Model[entry.Collection] = instances = new List<KayaInstance>();
            var instance = InstanceOf(entry.Collection, entry.Path);
            if (instance == null)
                instances.Add(instance = new KayaInstance(entry.Path));
            int at = instance.Entries.IndexOf(entry.Key);
            if (entry.State is { } state)
            {
                object? current = at >= 0 ? instance.Entries.GetAt(at).Value : null;
                object? value =
                    Rehydrate.TryGetValue(entry.Collection, out var rehydrate)
                        ? rehydrate(state.Variant, state.Fields, current)
                        : (state.Fields.Count > 0 ? state.Fields[0] : null);
                if (at >= 0)
                    instance.Entries.SetAt(at, value);
                else
                    instance.Entries.Add(entry.Key, value);
            }
            else if (at >= 0)
            {
                instance.Entries.RemoveAt(at);
            }
        }
        foreach (var order in delta.Orders)
        {
            var instance = InstanceOf(order.Collection, order.Path);
            if (instance == null)
                continue;
            // Position by the payload's list, keeping anything it does
            // not name at the end.
            var sorted = new OrderedDictionary<object, object?>(instance.Entries.Count);
            foreach (var key in order.Keys)
            {
                int at = instance.Entries.IndexOf(key);
                if (at < 0)
                    continue;
                sorted.Add(key, instance.Entries.GetAt(at).Value);
                instance.Entries.RemoveAt(at);
            }
            foreach (var rest in instance.Entries)
                sorted.Add(rest.Key, rest.Value);
            instance.Entries = sorted;
        }
    }

    /// Run `build` with a fresh transaction and submit it atomically. A
    /// handler that throws abandons its records, and the model abandons
    /// the same writes before the exception continues.
    public void Build(Action<Tx> build)
    {
        RequireSynchronousBuild(build);
        Build<object?>(tx => { build(tx); return null; });
    }

    static void RequireSynchronousBuild(Delegate build)
    {
        if (build.Method.IsDefined(typeof(AsyncStateMachineAttribute), false)
            || typeof(Task).IsAssignableFrom(build.Method.ReturnType))
            throw new ArgumentException("kaya: Build requires a synchronous body; await outside it and open a new Build for writes");
    }

    /// The same, answering what the body answered — how a handle made
    /// inside the scope reaches the code outside it.
    public T Build<T>(Func<Tx, T> build)
    {
        RequireAppThread();
        RequireSynchronousBuild(build);
        using var tx = new Tx(this);
        CurrentTx = tx;
        T out_;
        try
        {
            out_ = build(tx);
        }
        catch
        {
            tx.Rollback();
            throw;
        }
        finally
        {
            CurrentTx = null;
        }
        tx.SubmitIfAny();
        return out_;
    }

    public void OnClick(Widget w, Action<Tx> handler) => widgetHandlers[w.Id] = handler;

    // Private to the binding: declaring the container activatable and
    // registering its handler are one act (Tx.OnActivate, Tpl.OnActivate).
    internal void OnActivate(Widget w, Action<Tx> handler) => widgetActivates[w.Id] = handler;

    internal void OnActivate(Node n, Action<Tx, List<object>> handler) => nodeActivates[n.Id] = handler;

    internal void OnSelect(Widget w, Action<Tx> handler) => widgetSelects[w.Id] = handler;

    internal void OnSelect(Node n, Action<Tx, List<object>> handler) => nodeSelects[n.Id] = handler;

    Task<T> RequestAsync<T>(Action<Tx, Action<T>> send)
    {
        RequireAppThread();
        if (TplDepth != 0)
            throw new InvalidOperationException("kaya: async dialogs cannot be requested inside a template body");
        var answer = new TaskCompletionSource<T>();
        void Request(Tx tx)
        {
            send(tx, value => QueueAsync(() => answer.SetResult(value)));
            tx.RollbackActions.Add(() => QueueAsync(() => answer.SetException(
                new InvalidOperationException("kaya: the dialog request transaction was rolled back"))));
        }
        if (CurrentTx is { } current) Request(current);
        else Build(Request);
        return answer.Task;
    }

    public Task<AlertChoice> ShowAlertAsync(
        string title = "", string message = "", string? action0 = null,
        string? action1 = null, string? cancel = null, ulong window = 0) =>
        RequestAsync<AlertChoice>((tx, resolve) => tx.ShowAlert(
            title, message, action0, action1, cancel, (_, choice) => resolve(choice), window));

    public Task<ToastOutcome> ShowToastAsync(
        string text, string? action = null, bool undo = false,
        ToastDuration duration = ToastDuration.Short, ulong window = 0) =>
        RequestAsync<ToastOutcome>((tx, resolve) => tx.ShowToast(
            text, action, undo, duration, (_, outcome) => resolve(outcome), window));

    public Task<List<PickedFile>> PickFileAsync(
        (string Label, string Extensions)[]? filters = null, ulong window = 0,
        FileContent content = FileContent.Any) =>
        RequestAsync<List<PickedFile>>((tx, resolve) => tx.PickFile(
            filters, (_, files) => resolve(files), window, content));

    public Task<List<PickedFile>> PickFilesAsync(
        (string Label, string Extensions)[]? filters = null, ulong window = 0,
        FileContent content = FileContent.Any) =>
        RequestAsync<List<PickedFile>>((tx, resolve) => tx.PickFiles(
            filters, (_, files) => resolve(files), window, content));

    public Task<PickedFile?> SaveFileAsync(string suggestedName,
        (string Label, string Extensions)[]? filters = null, ulong window = 0) =>
        RequestAsync<PickedFile?>((tx, resolve) => tx.SaveFile(
            suggestedName, filters, (_, file) => resolve(file), window));

    public Task<FontChoice?> ChooseFontAsync(bool codeOnly = false, bool faces = false,
        FontChoice? initial = null, ulong window = 0) =>
        RequestAsync<FontChoice?>((tx, resolve) => tx.ChooseFont(
            codeOnly, faces, initial, (_, choice) => resolve(choice), window));

    public Task<Representation?> ReadClipboardAsync(params string[] accepting) =>
        RequestAsync<Representation?>((tx, resolve) =>
        {
            var request = tx.ReadClipboard();
            foreach (string kind in accepting) request.Accept(kind);
            request.OnResult((_, clip) => resolve(clip)).Send();
        });

    /// The frames at `timesMs` as one awaited read, in index order
    /// (docs/async-dialogs-plan.md §2.2's tier). Cancelling `cancel`
    /// cancels the read and releases the images it had carried; a read the
    /// platform failed throws MediaReadException, one cancelled under it
    /// (CancelRead, CloseReader) OperationCanceledException, and either
    /// releases what it had carried.
    public Task<List<Frame>> FramesAsync(Reader reader, IReadOnlyList<ulong> timesMs,
        uint maxWidth = 0, uint maxHeight = 0, FrameAccuracy accuracy = FrameAccuracy.Exact,
        CancellationToken cancel = default)
    {
        var carried = new List<Frame>();
        return AwaitRead(reader, cancel, carried,
            (tx, done) => tx.ReadFrames(reader, timesMs, maxWidth, maxHeight, accuracy,
                onFrame: (_, f) => carried.Add(f), onDone: done),
            () =>
            {
                var frames = new List<Frame>(carried);
                frames.Sort((a, b) => a.Index.CompareTo(b.Index));
                return frames;
            });
    }

    /// The reader's peaks as one awaited read, FramesAsync's rules.
    public Task<Peaks> PeaksAsync(Reader reader, uint samplesPerPair,
        CancellationToken cancel = default)
    {
        Peaks? peaks = null;
        return AwaitRead(reader, cancel, null,
            (tx, done) => tx.ReadPeaks(reader, samplesPerPair, onPeaks: (_, p) => peaks = p,
                onDone: done),
            () => peaks ?? Peaks.None);
    }

    Task<T> AwaitRead<T>(Reader reader, CancellationToken cancel, List<Frame>? carried,
        Func<Tx, Action<Tx, ReadOutcome>, Read> send, Func<T> answer)
    {
        RequireAppThread();
        if (TplDepth != 0)
            throw new InvalidOperationException("kaya: an awaited read cannot be requested inside a template body");
        if (cancel.IsCancellationRequested) return Task.FromCanceled<T>(cancel);
        var result = new TaskCompletionSource<T>();
        var read = default(Read);
        var stop = default(CancellationTokenRegistration);
        // Run as an async job, outside every transaction: what the read
        // carried goes back with the next commit, which the post makes.
        void GiveBack(params byte[][] also)
        {
            foreach (var f in carried ?? new List<Frame>())
                pendingRecords.Add(KayaWire.TxReleaseImage(f.Image.Id));
            carried?.Clear();
            pendingRecords.AddRange(also);
            Post(_ => { });
        }
        void Done(Tx tx, ReadOutcome outcome)
        {
            stop.Dispose();
            switch (outcome)
            {
                case ReadOutcome.Completed:
                    var value = answer();
                    QueueAsync(() => result.TrySetResult(value));
                    break;
                case ReadOutcome.Failed failed:
                    QueueAsync(() =>
                    {
                        GiveBack();
                        result.TrySetException(new MediaReadException(failed.Why, failed.Detail));
                    });
                    break;
                default:
                    QueueAsync(() =>
                    {
                        GiveBack();
                        result.TrySetCanceled();
                    });
                    break;
            }
        }
        void Request(Tx tx)
        {
            read = send(tx, Done);
            tx.RollbackActions.Add(() => QueueAsync(() => result.TrySetException(
                new InvalidOperationException("kaya: the read request transaction was rolled back"))));
        }
        if (CurrentTx is { } current) Request(current);
        else Build(Request);
        if (cancel.CanBeCanceled)
            stop = cancel.Register(() => QueueAsync(() =>
            {
                if (result.Task.IsCompleted || !readHandlers.Remove(read.Id)) return;
                Abandon(read.Id);
                GiveBack(KayaWire.TxCancelRead(reader.Id, read.Id));
                result.TrySetCanceled(cancel);
            }));
        return result.Task;
    }

    internal void AlertResult(ulong id, AlertChoice choice)
    {
        if (liveAlert == id) liveAlert = 0;
        if (alerts.Remove(id, out var handler)) Dispatch(tx => handler(tx, choice));
    }

    internal void ToastResult(ulong id, ToastOutcome outcome)
    {
        if (toasts.Remove(id, out var handler)) Dispatch(tx => handler(tx, outcome));
    }

    internal void FileDialogResult(ulong id, List<PickedFile> files)
    {
        if (liveFileDialog == id) liveFileDialog = 0;
        if (fileDialogs.Remove(id, out var handler)) Dispatch(tx => handler(tx, files));
    }

    internal void FontDialogResult(ulong id, FontChoice? choice)
    {
        if (liveFileDialog == id) liveFileDialog = 0;
        if (fontDialogs.Remove(id, out var handler)) Dispatch(tx => handler(tx, choice));
    }

    internal void ClipboardResult(ulong id, Representation? clip)
    {
        if (clipboardReads.Remove(id, out var handler)) Dispatch(tx => handler(tx, clip));
    }

    /// <summary>Register the PROCESS-LEVEL notification handler
    /// (docs/tasks-s9-plan.md R1): it receives every result whose id has
    /// no one-shot handler bound at ShowNotification — which is the
    /// whole of a process the platform RELAUNCHED for a tap, since it
    /// never called ShowNotification. It does not retire, and a one-shot
    /// handler for the same id still wins.</summary>
    public void OnNotificationActivation(Action<Tx, ulong, NotificationOutcome> handler) =>
        notificationActivation = handler;

    /// <summary>Register the PROCESS-LEVEL leftover-backup handler
    /// (docs/rich-document-plan.md RD15 B): it receives each backup a safe
    /// save left that this launch could not prove redundant, and answers
    /// Restore() or Discard() (both block, so off the app thread), or
    /// nothing, which keeps it for the next launch. Register it before the
    /// first build. ANDROID ONLY: a rename cannot leave a backup, so on iOS
    /// and the desktops it never fires.</summary>
    public void OnBackupLeft(Action<Tx, LeftoverBackup> handler) => backupLeft = handler;

    /// <summary>Declare a link ROUTE and the handler that answers it
    /// (docs/app-links-plan.md §4): Link("task/{key}", f) matches
    /// &lt;scheme&gt;://task/t1 and calls f with {"key": "t1"}. Segments
    /// split on `/`, {name} captures one segment, a literal segment
    /// matches itself; the query's pairs join the params and a capture
    /// wins a name clash.
    ///
    /// PROCESS-LEVEL, OnNotificationActivation's shape: it does not
    /// retire and it needs no transaction — declared before the first
    /// one the record waits and rides the head of it, declared inside a
    /// handler it rides that handler's. A URL that arrives before the
    /// app thread exists is delivered first, and one no route matched is
    /// announced by the core and reaches nothing here.
    ///
    /// <para>NOTHING HERE READS THE PATTERN. The core is the one parser
    /// and the one author of every refusal — an empty pattern, an empty
    /// segment, a malformed one, a duplicate — and it faults at apply
    /// with the whole sentence, where every other declaration refusal in
    /// kaya lands (tools/check-sugar-surface.py refuses a reason spelled
    /// here).</para></summary>
    public void Link(string pattern, Action<Tx, IReadOnlyDictionary<string, string>> handler)
    {
        ulong route = ++nextLinkRoute;
        links[route] = handler;
        pendingRecords.Add(KayaWire.TxDeclareLinkRoute(route, pattern));
    }

    /// The link_opened payload's captured pairs, as the map a Link
    /// handler receives. The URL rides beside them and the handler does
    /// not take it (docs/app-links-plan.md §4: kaya matches once, in the
    /// core, and hands over the captures).
    /// The payload is ONE FLAT RUN of Str values: the url, then the
    /// params in name/value pairs (KayaWire's arm).
    static IReadOnlyDictionary<string, string> LinkParamsOf(object? payload)
    {
        var captured = new Dictionary<string, string>();
        if (payload is List<object> flat)
            for (int i = 1; i + 1 < flat.Count; i += 2)
                captured[(string)flat[i]] = (string)flat[i + 1];
        return captured;
    }

    /// The URL as delivered, for the drop sentence alone.
    static string LinkUrlOf(object? payload) =>
        payload is List<object> flat && flat.Count > 0 ? (string)flat[0] : "";

    /// The link_opened decision, in a method of its own because the ring
    /// loop's switch has no seam a runnable proof can reach (the ring is
    /// raw memory) — NotificationResult for the same reason, and
    /// guests/csharp/NotifyOrderCheck.cs drives it.
    internal void LinkOpened(ulong route, string url,
                            IReadOnlyDictionary<string, string> captured)
    {
        if (links.TryGetValue(route, out var fn))
            Dispatch(tx => fn(tx, captured));
        else if (route != 0)
            System.Console.Error.WriteLine(
                $"kaya: link {url} matched route {route} and reached no "
                + "handler — none is registered for it (App.Link)");
    }

    /// <summary>Register the table's header-click handler at its For —
    /// the handler receives the 0-based column of a sort REQUEST:
    /// nothing has changed on screen; reorder the collection by key and
    /// re-declare the header with Columns (docs/tables-plan.md).</summary>
    public void OnSort(Widget w, Action<Tx, uint> handler) => sortHandlers[w.Id] = handler;

    /// <summary>The nested table's header-click handler, registered at
    /// the For's template node: every stamped copy has its own bar, so
    /// the handler receives that copy's keys, outermost first, and then
    /// the 0-based column. Re-declare THAT copy's indicator with
    /// tx.Columns(node, keys, ...) (docs/tables-plan.md).</summary>
    public void OnSort(Node n, Action<Tx, List<object>, uint> handler) =>
        nodeSorts[n.Id] = handler;

    /// Register a click handler for a template node; it also receives
    /// the stamped copy's keys, outermost first.
    public void OnClick(Node n, Action<Tx, List<object>> handler) => nodeHandlers[n.Id] = handler;

    /// Register a change handler for a live entry: the widget owns its
    /// text and reports each edit here. There is no read-back.
    public void OnChange(Widget w, Action<Tx, string> handler) => widgetChanges[w.Id] = handler;

    /// The field's text when the user SUBMITTED it — Return in an entry or
    /// a search field, the send gesture on a `submits` textarea
    /// (docs/submit-plan.md S1); OnChange has already carried every edit.
    public void OnSubmitted(Widget w, Action<Tx, string> handler) =>
        widgetSubmits[w.Id] = handler;

    /// One addressed user edit of a `rich` textarea; OnChange still
    /// fires beside it (docs/rich-text-plan.md R1).
    public void OnEdit(Widget w, Action<Tx, Edit> handler) => widgetEdits[w.Id] = handler;

    /// The user formatted a range. A format over a COLLAPSED caret is
    /// pending state and arrives as the next edit's runs, never here.
    public void OnFormat(Widget w, Action<Tx, Format> handler) => widgetFormats[w.Id] = handler;

    /// One addressed user edit of a STAMPED copy's rich textarea: the
    /// handler receives that copy's keys, outermost first. The row's
    /// Document field already carries the edit when it fires, so the app
    /// reads the row and never the widget (docs/rich-text-plan.md §19).
    public void OnEdit(Node n, Action<Tx, List<object>, Edit> handler) =>
        nodeEdits[n.Id] = handler;

    /// The same for a stamped copy's toolbar act.
    public void OnFormat(Node n, Action<Tx, List<object>, Format> handler) =>
        nodeFormats[n.Id] = handler;

    /// Where a rich textarea's selection is and what holds over it, sent
    /// whenever either changes (docs/phone-format-plan.md §3).
    public void OnSelection(Widget w, Action<Tx, Selection> handler) =>
        widgetSelections[w.Id] = handler;

    /// The same for a stamped copy, with its keys, outermost first.
    public void OnSelection(Node n, Action<Tx, List<object>, Selection> handler) =>
        nodeSelections[n.Id] = handler;

    /// This app's copy of a rich textarea's content, folded from every
    /// edit and format the core delivered; empty until the first of them
    /// or the first Tx.SetDocument.
    public Document Document(Widget w) =>
        documents.TryGetValue(w.Id, out var doc)
            ? new global::Document(doc.Text, new List<TextRun>(doc.Marks), doc.Extra)
            : new global::Document("");

    /// The mirror lives while `rich` is on, as the core's does.
    internal void MirrorRich(ulong widget, string seed)
    {
        if (!documents.ContainsKey(widget)) documents[widget] = new global::Document(seed);
    }

    /// A plain write on a rich widget is a whole document with no runs, as
    /// the core folds it (docs/traps.md, the binding's document after set_text).
    internal void MirrorText(ulong widget, string text)
    {
        if (documents.TryGetValue(widget, out var doc) && doc.Text != text)
            documents[widget] = new global::Document(text);
    }

    internal void SeedDocument(ulong widget, Document document) =>
        documents[widget] = new global::Document(document.Text,
            new List<TextRun>(document.Marks), document.Extra);

    /// A Document's BYTES as a record field holds them
    /// (docs/rich-text-plan.md §19, crates/kaya/src/wire.rs
    /// `document_blob`): one counted value list laid out as
    /// crates/kaya/src/spec.rs' DOCUMENT_FIELD — the extra, the text, then
    /// four values per run. Hand-packed because KayaWire's value encoder is
    /// the generated file's own; guests/csharp/AbortCheck.cs compares
    /// these bytes against the wire rules read off by hand.
    internal static byte[] DocumentBlob(Document document)
    {
        var values = new List<object> { document.Extra, document.Text };
        foreach (TextRun run in document.Runs)
        {
            values.Add((long)run.Range.Start);
            values.Add((long)run.Range.Stop);
            values.Add(run.Name);
            values.Add(run.Value);
        }
        var stream = new MemoryStream();
        var w = new BinaryWriter(stream);
        w.Write((uint)values.Count);
        w.Write(0u);
        foreach (object v in values)
        {
            if (v is string s)
            {
                byte[] utf8 = System.Text.Encoding.UTF8.GetBytes(s);
                w.Write(KayaWire.ValueStr);
                w.Write((uint)utf8.Length);
                w.Write(utf8);
            }
            else
            {
                w.Write(KayaWire.ValueI64);
                w.Write(8u);
                w.Write((long)v);
            }
            while (stream.Position % 8 != 0)
                w.Write((byte)0);
        }
        w.Flush();
        return stream.ToArray();
    }

    /// `DocumentBlob`'s inverse, for a row an undo restored: the delta
    /// carries a Document field as a blob and the decoder redeems it to
    /// these bytes (crates/kaya/src/wire.rs, `read_document_blob`).
    internal static Document DocumentOfBlob(object value)
    {
        if (value is not byte[] bytes)
            throw new ArgumentException(
                "kaya: a restored Document field carries bytes, not "
                    + (value?.GetType().Name ?? "null"));
        int count = bytes.Length < 8 ? 0 : (int)BitConverter.ToUInt32(bytes, 0);
        var values = new List<object>(count);
        int at = 8;
        for (int i = 0; i < count; i++)
        {
            uint vtype = BitConverter.ToUInt32(bytes, at);
            int vlen = (int)BitConverter.ToUInt32(bytes, at + 4);
            values.Add(vtype == KayaWire.ValueI64
                ? BitConverter.ToInt64(bytes, at + 8)
                : System.Text.Encoding.UTF8.GetString(bytes, at + 8, vlen));
            at += 8 + ((vlen + 7) & ~7);
        }
        if (values.Count < 2 || values[0] is not string extra || values[1] is not string text)
            throw new ArgumentException(
                "kaya: a document blob starts with its extra and its text (spec.rs DOCUMENT_FIELD); this one holds "
                    + values.Count + " value(s)");
        var runs = new List<TextRun>();
        for (int i = 2; i + 3 < values.Count; i += 4)
            runs.Add(new TextRun(
                TextRange.Bytes((long)values[i], (long)values[i + 1]),
                (string)values[i + 2], (string)values[i + 3]));
        return new Document(text, runs, extra);
    }

    /// One delivered edit, folded into the live widget's mirror.
    internal void AbsorbEdit(ulong widget, TextRange range, string inserted,
        List<TextRun> runs)
    {
        if (!documents.TryGetValue(widget, out var doc))
            documents[widget] = doc = new global::Document("");
        FoldEdit(doc, range, inserted, runs);
    }

    /// The core's own fold rule over ANY document — a live widget's
    /// mirror or a stamped copy's ROW FIELD (crates/kaya/src/app.rs,
    /// AppCtx::fold_edit; docs/rich-text-plan.md §19). THE SPLICE IS IN
    /// UTF-8 BYTES, which a .NET string is not: the offsets are the
    /// core's (docs/ranges-units.md), so the text is cut as bytes and
    /// decoded back.
    internal static void FoldEdit(Document doc, TextRange range, string inserted,
        List<TextRun> runs)
    {
        byte[] was = System.Text.Encoding.UTF8.GetBytes(doc.Text);
        byte[] put = System.Text.Encoding.UTF8.GetBytes(inserted);
        long start = (long)range.Start;
        long stop = (long)range.Stop;
        if (start > stop || stop > was.Length
            || !Boundary(was, start) || !Boundary(was, stop))
        {
            // A mirror out of step with the core would splice a character
            // in half.
            doc.Text = inserted;
            doc.Marks.Clear();
            doc.Marks.AddRange(runs);
            return;
        }
        long shift = put.Length - (stop - start);
        var next = new List<TextRun>();
        foreach (TextRun run in doc.Marks)
        {
            if ((long)run.Range.Start < start)
                next.Add(run with
                {
                    Range = run.Range.WithStop((ulong)Math.Min((long)run.Range.Stop, start)),
                });
            if ((long)run.Range.Stop > stop)
                next.Add(run with
                {
                    Range = run.Range
                        .WithStart((ulong)Math.Max((long)run.Range.Start, stop))
                        .Shifted(shift),
                });
        }
        foreach (TextRun run in runs)
            next.Add(run with { Range = run.Range.Shifted(start) });
        var merged = new byte[was.Length - (stop - start) + put.Length];
        Array.Copy(was, 0, merged, 0, start);
        Array.Copy(put, 0, merged, start, put.Length);
        Array.Copy(was, stop, merged, start + put.Length, was.Length - stop);
        doc.Text = System.Text.Encoding.UTF8.GetString(merged);
        doc.Marks.Clear();
        doc.Marks.AddRange(global::Document.Normalize(next));
    }

    /// A UTF-8 offset is a character boundary unless it lands on a
    /// continuation byte.
    static bool Boundary(byte[] utf8, long at) =>
        at == utf8.Length || (utf8[at] & 0xC0) != 0x80;

    /// A ranged act's range in the fold's text: a paragraph attribute covers
    /// the whole paragraphs it touches, as the core snaps it
    /// (docs/rich-text-plan.md §17, docs/rich-document-plan.md §11).
    internal TextRange RangedActBounds(ulong widget, TextRange range, string name)
    {
        if (!RichAttrs.IsParagraph(name)) return range;
        byte[] utf8 = System.Text.Encoding.UTF8.GetBytes(
            documents.TryGetValue(widget, out var doc) ? doc.Text : "");
        long start = Math.Min((long)range.Start, utf8.Length);
        long stop = Math.Min((long)range.Stop, utf8.Length);
        long paraStart = 0;
        for (long at = start - 1; at >= 0; at--)
            if (utf8[at] == (byte)'\n') { paraStart = at + 1; break; }
        long paraEnd = utf8.Length;
        for (long at = stop; at < utf8.Length; at++)
            if (utf8[at] == (byte)'\n') { paraEnd = at; break; }
        return TextRange.Bytes(paraStart, paraEnd);
    }

    /// One delivered format, folded into the live widget's mirror.
    internal void AbsorbFormat(ulong widget, Format act)
    {
        if (act.Range.IsEmpty) return;
        if (!documents.TryGetValue(widget, out var doc))
            documents[widget] = doc = new global::Document("");
        FoldFormat(doc, act);
    }

    /// A stamped copy's edit or format act reaches its ROW's Document
    /// field (docs/rich-text-plan.md §19, crates/kaya/src/app.rs
    /// `fold_row_document`): the node is bound to (collection, field) by
    /// the document-bound template textarea, and the occurrence's keys
    /// name the row. A row that is gone has no field to fold into, and
    /// that is not a fault.
    internal void FoldRowDocument(ulong node, List<object> keys, Action<Document> fold)
    {
        if (!DocumentBinds.TryGetValue(node, out var bind) || keys.Count == 0)
            return;
        var instance = InstanceOf(bind.Collection, keys.GetRange(0, keys.Count - 1));
        if (instance == null)
            return;
        object key = keys[^1];
        if (!instance.Entries.TryGetValue(key, out var held) || held is not { } record)
            return;
        var info = RecordInfo.Of(record.GetType());
        if (info.FieldOfWire(record, bind.Field) is not Document field)
            return;
        var doc = new global::Document(field.Text, new List<TextRun>(field.Marks));
        fold(doc);
        instance.Entries[key] = info.WithField(record, bind.Field, doc);
    }

    /// FoldEdit's twin one act over: put the attribute over the range or
    /// take it off, clipping THIS attribute's runs
    /// (AppCtx::fold_format).
    internal static void FoldFormat(Document doc, Format act)
    {
        if (act.Range.IsEmpty) return;
        var next = new List<TextRun>();
        foreach (TextRun run in doc.Marks)
        {
            if (run.Name != act.Name || run.Range.Stop <= act.Range.Start
                || run.Range.Start >= act.Range.Stop)
            {
                next.Add(run);
                continue;
            }
            if (run.Range.Start < act.Range.Start)
                next.Add(run with { Range = run.Range.WithStop(act.Range.Start) });
            if (run.Range.Stop > act.Range.Stop)
                next.Add(run with { Range = run.Range.WithStart(act.Range.Stop) });
        }
        if (act.Value != null)
            next.Add(new TextRun(act.Range, act.Name, act.Value));
        doc.Marks.Clear();
        doc.Marks.AddRange(global::Document.Normalize(next));
    }

    /// Register a change handler for a template entry; it also receives
    /// the stamped copy's keys, outermost first.
    public void OnChange(Node n, Action<Tx, List<object>, string> handler) =>
        nodeChanges[n.Id] = handler;

    /// A stamped field's submit; the handler also receives that copy's keys,
    /// outermost first (docs/submit-plan.md S7).
    public void OnSubmitted(Node n, Action<Tx, List<object>, string> handler) =>
        nodeSubmits[n.Id] = handler;

    /// Register a toggle handler for a live checkbox or a revealable
    /// secure field (docs/reveal-plan.md V2): the widget owns its bit and
    /// reports each flip here.
    public void OnToggle(Widget w, Action<Tx, bool> handler) => widgetToggles[w.Id] = handler;

    /// A live slider's change handler: the bar owns its position and
    /// reports each move with the new value.
    public void OnValueChanged(Widget w, Action<Tx, double> handler) =>
        widgetValues[w.Id] = handler;

    /// Register a toggle handler for a template checkbox or revealable
    /// secure field; it also receives the stamped copy's keys, outermost
    /// first.
    public void OnToggle(Node n, Action<Tx, List<object>, bool> handler) =>
        nodeToggles[n.Id] = handler;

    /// A template slider's or choice widget's change handler; it also
    /// receives the stamped copy's keys, outermost first.
    public void OnValueChanged(Node n, Action<Tx, List<object>, double> handler) =>
        nodeValues[n.Id] = handler;

    /// The value a live slider's gesture SETTLED ON — once per release
    /// or key move, after that gesture's moves (docs/slider-plan.md S2).
    public void OnValueCommitted(Widget w, Action<Tx, double> handler) =>
        widgetCommits[w.Id] = handler;

    /// A template slider's settled value; the handler also receives the
    /// stamped copy's keys, outermost first.
    public void OnValueCommitted(Node n, Action<Tx, List<object>, double> handler) =>
        nodeCommits[n.Id] = handler;

    /// A live date picker's COMMITTED picks (docs/datetime-plan.md D7):
    /// the control owns its value and a programmatic write never echoes.
    public void OnDate(Widget w, Action<Tx, DateOnly> handler) => widgetDates[w.Id] = handler;

    /// A template date picker's picks; the handler also receives the
    /// stamped copy's keys, outermost first.
    public void OnDate(Node n, Action<Tx, List<object>, DateOnly> handler) =>
        nodeDates[n.Id] = handler;

    /// A live time picker's committed picks.
    public void OnTime(Widget w, Action<Tx, TimeOnly> handler) => widgetTimes[w.Id] = handler;

    /// A template time picker's picks, keys first.
    public void OnTime(Node n, Action<Tx, List<object>, TimeOnly> handler) =>
        nodeTimes[n.Id] = handler;

    /// A live colour picker's settled choices (docs/color-picker-plan.md §3).
    public void OnColor(Widget w, Action<Tx, Color> handler) => widgetColors[w.Id] = handler;

    /// A template colour picker's settled choices, keys first.
    public void OnColor(Node n, Action<Tx, List<object>, Color> handler) =>
        nodeColors[n.Id] = handler;

    /// A live range's moves, both thumbs (docs/range-plan.md §2).
    public void OnRangeChanged(Widget w, Action<Tx, double, double> handler) =>
        widgetRanges[w.Id] = handler;

    /// A template range's moves, keys first.
    public void OnRangeChanged(Node n, Action<Tx, List<object>, double, double> handler) =>
        nodeRanges[n.Id] = handler;

    /// The pair a live range's gesture SETTLED ON, once per gesture.
    public void OnRangeCommitted(Widget w, Action<Tx, double, double> handler) =>
        widgetRangeCommits[w.Id] = handler;

    /// A template range's settled pair, keys first.
    public void OnRangeCommitted(Node n, Action<Tx, List<object>, double, double> handler) =>
        nodeRangeCommits[n.Id] = handler;

    /// A player's readings: its state, where it is, how long it is and its
    /// picture's size (0x0 for audio), as of the last occurrence taken.
    public PlayerReading Player(Player p) => PlayerReadingOf(p.Id);

    PlayerReading PlayerReadingOf(ulong player) =>
        playerReadings.TryGetValue(player, out var r) ? r : default;

    /// A player's tracks (docs/media-plan.md §3).
    public PlayerTracks Tracks(Player p) =>
        playerTracks.TryGetValue(p.Id, out var t) ? t : PlayerTracks.None;

    /// The caption cue current on the player's clock, "" for none.
    public string Cue(Player p) => playerCues.TryGetValue(p.Id, out var c) ? c : "";

    /// Every state the player moves to, ended and failed included.
    public void OnPlayerState(Player p, Action<Tx, PlayerState> handler) =>
        playerStates[p.Id] = handler;

    /// The player reached its end (never, while it loops).
    public void OnEnded(Player p, Action<Tx> handler) => playerEnded[p.Id] = handler;

    /// The player cannot play: the closed reason, and the platform's
    /// sentence, which no two platforms word alike.
    public void OnFailed(Player p, Action<Tx, MediaFailure, string> handler) =>
        playerFailed[p.Id] = handler;

    /// Where a seek the app asked for landed, in ms.
    public void OnSeekCompleted(Player p, Action<Tx, ulong> handler) =>
        playerSeeks[p.Id] = handler;

    /// The playhead, every KAYA_MEDIA_POSITION_TICK_MS while playing.
    public void OnPosition(Player p, Action<Tx, ulong> handler) =>
        playerPositions[p.Id] = handler;

    /// The player's track listing or a selection moved.
    public void OnTracks(Player p, Action<Tx, PlayerTracks> handler) =>
        playerTracksHandlers[p.Id] = handler;

    /// The current caption cue changed ("" between cues), whoever draws it.
    public void OnCue(Player p, Action<Tx, string> handler) => playerCueHandlers[p.Id] = handler;

    /// How much of a live video view shows, 0 to 1, as it enters, leaves,
    /// moves by a tenth and shows whole (docs/media-plan.md §7b).
    public void OnVisibility(Widget w, Action<Tx, double> handler) =>
        widgetVisibility[w.Id] = handler;

    /// A stamped video view's visibility, keys first.
    public void OnVisibility(Node n, Action<Tx, List<object>, double> handler) =>
        nodeVisibility[n.Id] = handler;

    /// The actions the declared session handles, from the system's media
    /// controls (docs/media-plan.md §5).
    public void OnSession(Action<Tx, SessionAction> handler) => sessionHandler = handler;

    /// A stamped image realized `ImagePhase.Loading` with no source: the
    /// row's bytes are wanted now, about a screen before it is seen. Once
    /// per row until OnReleased fires for it (docs/network-images-plan.md
    /// N8). The keys are the copy's, outermost first.
    public void OnNeeded(Node image, Action<Tx, List<object>> handler) =>
        imageNeeded[image.Id] = handler;

    /// The last realized copy of a row's image was torn down while still
    /// loading: its fetch may stop.
    public void OnReleased(Node image, Action<Tx, List<object>> handler) =>
        imageReleased[image.Id] = handler;

    readonly Dictionary<ulong, Action<Tx, List<object>>> imageNeeded = new();
    readonly Dictionary<ulong, Action<Tx, List<object>>> imageReleased = new();

    // A RowImages helper's own pair, run before the app's handler so a later
    // OnNeeded never shadows a helper (crates/kaya/src/app/images.rs's rule).
    internal readonly Dictionary<ulong, List<(Action<Tx, List<object>> Needed,
        Action<Tx, List<object>> Released)>> ImageFeeds = new();

    /// The two N8 occurrences: the helpers' feeds, then the app's handler,
    /// in one transaction.
    internal void DispatchImage(Occurrence? occurrence)
    {
        bool needed = occurrence is ImageNeeded;
        if (occurrence is not (ImageNeeded or ImageReleased)) return;
        var keys = occurrence.Keys;
        ImageFeeds.TryGetValue(occurrence.Id, out var feeds);
        (needed ? imageNeeded : imageReleased).TryGetValue(occurrence.Id, out var handler);
        if (feeds == null && handler == null) return;
        Dispatch(tx =>
        {
            foreach (var feed in feeds ?? new())
                (needed ? feed.Needed : feed.Released)(tx, keys);
            handler?.Invoke(tx, keys);
        });
    }

    internal Capture NextCapture() => new(++captures);

    internal Voice NextVoice() => new(++voices);

    ulong voices;
    readonly Dictionary<ulong, VoiceRoute> voiceRoutes = new();
    readonly Dictionary<ulong, Action<Tx, VoiceRoute, string>> voiceHandlers = new();

    /// A voice output's route as last heard: None until the platform opens it.
    public VoiceRoute VoiceRoute(Voice v) => voiceRoutes.TryGetValue(v.Id, out var r) ? r : global::VoiceRoute.None;

    /// The route the platform opened the voice output on, and what the
    /// backend measured of it.
    public void OnVoiceRoute(Voice v, Action<Tx, VoiceRoute, string> handler) => voiceHandlers[v.Id] = handler;

    ulong captures;
    readonly Dictionary<ulong, CaptureReading> captureReadings = new();
    readonly Dictionary<ulong, Action<Tx, CaptureReading>> captureStates = new();
    readonly Dictionary<ulong, Action<Tx, CaptureFailure, string>> captureFailed = new();
    readonly Dictionary<ulong, Action<Tx, ulong>> captureOverruns = new();
    readonly Dictionary<CaptureKind, Permission> permissions = new();
    IReadOnlyList<CaptureDevice> captureDevices = Array.Empty<CaptureDevice>();
    Action<Tx, CaptureKind, Permission>? permissionHandler;
    Action<Tx, IReadOnlyList<CaptureDevice>>? devicesHandler;

    /// A capture's readings as of the last occurrence taken.
    public CaptureReading Capture(Capture c) =>
        captureReadings.TryGetValue(c.Id, out var r) ? r : default;

    /// A kind's permission as last heard: Prompt until the platform says.
    public Permission Permission(CaptureKind kind) =>
        permissions.TryGetValue(kind, out var p) ? p : global::Permission.Prompt;

    /// The cameras and microphones as last listed (Tx.WatchCaptureDevices).
    public IReadOnlyList<CaptureDevice> CaptureDevices() => captureDevices;

    /// Every state the capture moves to, failed included.
    public void OnCaptureState(Capture c, Action<Tx, CaptureReading> handler) =>
        captureStates[c.Id] = handler;

    /// The capture cannot run: the closed reason, and the platform's
    /// sentence, which no two platforms word alike.
    public void OnCaptureFailed(Capture c, Action<Tx, CaptureFailure, string> handler) =>
        captureFailed[c.Id] = handler;

    /// The sample callback fell this many ms behind the microphone.
    public void OnCaptureOverrun(Capture c, Action<Tx, ulong> handler) =>
        captureOverruns[c.Id] = handler;

    /// A kind's permission moved or was asked about.
    public void OnPermission(Action<Tx, CaptureKind, Permission> handler) =>
        permissionHandler = handler;

    /// The device list, as watching starts and whenever it changes.
    public void OnCaptureDevices(Action<Tx, IReadOnlyList<CaptureDevice>> handler) =>
        devicesHandler = handler;

    Action<Tx, IReadOnlyList<string>>? familiesHandler;

    /// The installed font families, answering Tx.ListFontFamilies: unique,
    /// in code-point order, the names Tx.SetFamily takes
    /// (docs/code-surface-plan.md M3).
    public void OnFontFamilies(Action<Tx, IReadOnlyList<string>> handler) =>
        familiesHandler = handler;

    Action<Tx, string, IReadOnlyList<FontFace>>? facesHandler;

    /// One family's faces, answering Tx.ListFontFaces: the family asked for
    /// and its faces, sorted by weight, then upright first, then width; none
    /// when the family is not installed (docs/font-picker-plan.md §4.4).
    public void OnFontFaces(Action<Tx, string, IReadOnlyList<FontFace>> handler) =>
        facesHandler = handler;

    /// Run `callback` ON KAYA'S CAPTURE THREAD, NOT THE APP THREAD, for each
    /// frame of `c`, the next frame dropped while it still runs
    /// (docs/capture-plan.md §4). It holds no transaction: a Build from it is
    /// refused, and to touch the scene it posts (App.Post). The frame is
    /// YOUR OWN COPY, made before the call, so it may be kept. An exception
    /// out of it is logged naming the capture, which keeps running. Any
    /// thread; null drops it, and a released capture's is dropped with it.
    public void OnCaptureFrame(Capture c, Action<CaptureFrame>? callback) =>
        Kaya.SetFrameSink(c.Id, callback);

    /// Run `callback` on kaya's capture thread, not the app thread, for
    /// every 10 ms of `c`'s microphone: 480 samples of 48 kHz mono s16 (your
    /// own copy) and the first one's time on the capture's clock. None is
    /// dropped; a callback slower than the microphone is told through
    /// OnCaptureOverrun. It holds no transaction and posts to touch the
    /// scene. Any thread; null drops it.
    public void OnCaptureSamples(Capture c, Action<short[], ulong>? callback) =>
        Kaya.SetSampleSink(c.Id, callback);

    /// The capture's occurrences: THE MIRROR FOLLOWS FIRST, handlers or
    /// none (DispatchMedia's rule). The ring loop's arm and
    /// guests/csharp/MediaCheck.cs's CaptureCheck both come through here.
    internal void DispatchCapture(Occurrence? occurrence)
    {
        switch (occurrence)
        {
            case CaptureMoved moved:
            {
                captureReadings[moved.Id] = moved.Reading;
                captureStates.TryGetValue(moved.Id, out var onState);
                Action<Tx, CaptureFailure, string>? onFailed =
                    moved.Reading is { State: CaptureState.Failed, Failure: not null }
                    && captureFailed.TryGetValue(moved.Id, out var f) ? f : null;
                if (onState == null && onFailed == null) break;
                Dispatch(tx =>
                {
                    onState?.Invoke(tx, moved.Reading);
                    onFailed?.Invoke(tx, moved.Reading.Failure!.Value, moved.Detail);
                });
                break;
            }
            case CaptureOverran over when captureOverruns.TryGetValue(over.Id, out var onOver):
                Dispatch(tx => onOver(tx, over.BehindMs));
                break;
            case PermissionHeard heard:
                permissions[heard.Kind] = heard.Permission;
                if (permissionHandler is { } onPermission)
                    Dispatch(tx => onPermission(tx, heard.Kind, heard.Permission));
                break;
            case DevicesListed listed:
                captureDevices = listed.Devices;
                if (devicesHandler is { } onDevices)
                    Dispatch(tx => onDevices(tx, listed.Devices));
                break;
        }
    }

    /// A player's occurrences, the visibility and the session: THE MIRROR
    /// FOLLOWS FIRST, handlers or none, so a handler reads the readings the
    /// occurrence brought (docs/media-plan.md §2). The ring loop's arm and
    /// guests/csharp/MediaCheck.cs both come through here.
    internal void DispatchMedia(Occurrence? occurrence)
    {
        if (StalePlayer(occurrence))
            return;
        switch (occurrence)
        {
            case PlayerMoved moved:
                AbsorbPlayer(moved);
                DispatchPlayer(moved);
                break;
            case PlayerAt at:
                playerReadings[at.Id] = PlayerReadingOf(at.Id) with { PositionMs = at.PositionMs };
                if ((at.Seeked ? playerSeeks : playerPositions)
                    .TryGetValue(at.Id, out var onAt))
                    Dispatch(tx => onAt(tx, at.PositionMs));
                break;
            case TracksListed listed:
                playerTracks[listed.Id] = listed.Tracks;
                if (playerTracksHandlers.TryGetValue(listed.Id, out var onTracks))
                    Dispatch(tx => onTracks(tx, listed.Tracks));
                break;
            case CueChanged cue:
                playerCues[cue.Id] = cue.Text;
                if (playerCueHandlers.TryGetValue(cue.Id, out var onCue))
                    Dispatch(tx => onCue(tx, cue.Text));
                break;
            case VideoShown { Live: true } shownLive
                when widgetVisibility.TryGetValue(shownLive.Id, out var onShown):
                Dispatch(tx => onShown(tx, shownLive.Shown));
                break;
            case VideoShown shownRow
                when nodeVisibility.TryGetValue(shownRow.Id, out var onShownRow):
                Dispatch(tx => onShownRow(tx, shownRow.Keys, shownRow.Shown));
                break;
            case SessionActed acted when sessionHandler is { } onSession:
                Dispatch(tx => onSession(tx, acted.Action));
                break;
            case ReaderFramed or ReaderProgressed or ReaderPeaked or ReaderEnded or ImageLoaded:
                DispatchReader(occurrence);
                break;
        }
    }

    [System.Runtime.InteropServices.DllImport("kaya")]
    static extern uint kaya_player_sources(ulong player);

    /// kaya_player_sources, a field so MediaCheck can stand in for it.
    internal static Func<ulong, uint> PlayerSources = kaya_player_sources;

    readonly Dictionary<ulong, uint> heardSources = new();

    /// An occurrence of a source the app has replaced (docs/media-plan.md §2
    /// rule 7).
    bool StalePlayer(Occurrence? occurrence)
    {
        switch (occurrence)
        {
            case PlayerMoved moved:
                if (moved.Source < PlayerSources(moved.Id))
                    return true;
                heardSources[moved.Id] = moved.Source;
                return false;
            case PlayerAt or TracksListed or CueChanged:
                return heardSources.GetValueOrDefault(occurrence.Id) < PlayerSources(occurrence.Id);
        }
        return false;
    }

    /// The reader's answers. A read the app gave up on is heard only at its
    /// end, and an image one of its late answers carried is released at the
    /// next commit, since the app never learned it.
    void DispatchReader(Occurrence occurrence)
    {
        switch (occurrence)
        {
            case ReaderEnded ended:
                if (readsInFlight.TryGetValue(ended.Id, out var flying) && flying == ended.ReadId)
                    readsInFlight.Remove(ended.Id);
                abandonedReads.Remove(ended.ReadId);
                if (readHandlers.Remove(ended.ReadId, out var gone) && gone.OnDone is { } onDone)
                    Dispatch(tx => onDone(tx, ended.Outcome));
                break;
            case ImageLoaded loaded when imageLoads.Remove(loaded.Id, out var load):
                if (loaded.Failure is { } why)
                {
                    if (load.Failed is { } onFailed) Dispatch(tx => onFailed(tx, why, loaded.Detail));
                }
                else if (load.Loaded is { } onLoaded)
                    Dispatch(tx => onLoaded(tx, loaded.Width, loaded.Height));
                break;
            case ReaderFramed late when abandonedReads.Contains(late.ReadId):
                pendingRecords.Add(KayaWire.TxReleaseImage(late.Frame.Image.Id));
                break;
            case ReaderProgressed lateProgress when abandonedReads.Contains(lateProgress.ReadId):
                break;
            case ReaderPeaked latePeaks when abandonedReads.Contains(latePeaks.ReadId):
                break;
            case ReaderFramed framed
                when readHandlers.TryGetValue(framed.ReadId, out var h) && h.OnFrame is { } onFrame:
                Dispatch(tx => onFrame(tx, framed.Frame));
                break;
            case ReaderProgressed progress
                when readHandlers.TryGetValue(progress.ReadId, out var h)
                    && h.OnProgress is { } onProgress:
                Dispatch(tx => onProgress(tx, progress.DoneMs, progress.TotalMs));
                break;
            case ReaderPeaked peaked
                when readHandlers.TryGetValue(peaked.ReadId, out var h) && h.OnPeaks is { } onPeaks:
                var pulled = Kaya.PulledPeaks(peaked.Id, peaked);
                Dispatch(tx => onPeaks(tx, pulled));
                break;
        }
    }

    /// The ring's decode of one record, for guests/csharp/MediaCheck.cs.
    internal static Occurrence? DecodeRecord(byte[] rec) =>
        KayaWire.ParseOccurrence(rec, out var kind, out var id, out var keys, out var payload)
            ? OccurrenceOf(kind, id, keys, payload)
            : null;

    void AbsorbPlayer(PlayerMoved m)
    {
        var r = PlayerReadingOf(m.Id);
        playerReadings[m.Id] = r with
        {
            State = m.State,
            Failure = m.Failure,
            DurationMs = m.DurationMs,
            Width = m.Width,
            Height = m.Height,
            PositionMs = m.State is PlayerState.Loading or PlayerState.Idle ? 0 : r.PositionMs,
        };
    }

    /// One transaction for a state move: the state handler, then ended's or
    /// failed's own.
    void DispatchPlayer(PlayerMoved m)
    {
        playerStates.TryGetValue(m.Id, out var onState);
        Action<Tx>? onEnded = m.State == PlayerState.Ended
            && playerEnded.TryGetValue(m.Id, out var e) ? e : null;
        Action<Tx, MediaFailure, string>? onFailed = m.State == PlayerState.Failed
            && m.Failure is not null && playerFailed.TryGetValue(m.Id, out var f) ? f : null;
        if (onState == null && onEnded == null && onFailed == null) return;
        Dispatch(tx =>
        {
            onState?.Invoke(tx, m.State);
            onEnded?.Invoke(tx);
            if (onFailed != null) onFailed(tx, m.Failure!.Value, m.Detail);
        });
    }

    /// The open transaction, reached ambiently by the chained canvas
    /// declarations (Widget.Fixed, OnDraw, OnTick) — Signal.Derive's route
    /// and for the same reason: the handle is an id alone.
    internal static Tx AmbientTx(string what) =>
        Ambient?.CurrentTx ?? throw new InvalidOperationException(
            $"kaya: {what} is a declaration and belongs inside a transaction "
            + "(a build or a handler)");

    /// The registration half of Widget.OnDraw and Widget.OnTick. NOT
    /// PUBLIC on purpose: registering the handler and declaring the policy
    /// are ONE act (docs/canvas-plan.md §3.2.1).
    internal void RegisterDraw(Widget canvas, Action<Draw, Viewbox, double> f) =>
        draws[canvas.Id] = f;

    /// One handler dispatch: an exception crosses the Build boundary
    /// (which rolled the mirrors back and dropped the records), is
    /// logged, and the loop moves to the next occurrence. Fatal runtime
    /// errors (stack overflow, access violation) still die.
    void Dispatch(Action<Tx> fn)
    {
        try
        {
            Build<object?>(tx => { fn(tx); return null; });
        }
        catch (Exception e)
        {
            Console.Error.WriteLine(
                $"kaya: handler threw (transaction rolled back): {e}");
        }
    }

    /// Run body as a transaction on the app thread, soon. THE ONE method
    /// safe to call from another thread. The Tx is made where it is used
    /// and never crosses a thread; ids are values and are meant to be
    /// captured. A posted body runs in its OWN transaction, after whatever
    /// is running now, so posting from inside a handler queues for after,
    /// never nests.
    public void Post(Action<Tx> body)
    {
        lock (postLock) posted.Add(body);
        // The app thread may be parked in C waiting on the ring. Posted
        // work never enters that ring, so this is the only way it hears
        // about it.
        Kaya.Wake();
    }

    /// Run everything posted, each as its own transaction, in order. The
    /// batch is taken and the lock released BEFORE any of it runs, so a
    /// body that posts again lands in the NEXT batch — holding the lock
    /// across the calls would let a self-posting body starve the
    /// occurrence loop.
    internal void DrainPosted()
    {
        List<Action<Tx>> batch;
        lock (postLock)
        {
            batch = posted;
            posted = new List<Action<Tx>>();
        }
        foreach (var body in batch)
            Dispatch(tx => body(tx));
    }

    // The app thread, claimed by the dispatch loop and read at every
    // transaction gate (RequireAppThread). 0 until then, which is what
    // lets the guest's opening Build run on the main thread before Run —
    // Python's `_app_thread = None` arm, same rule.
    static int appThread;

    /// Called by the dispatch loop on the way in: from here on that
    /// thread IS the app thread.
    internal static void ClaimAppThread() => appThread = Thread.CurrentThread.ManagedThreadId;

    /// The other half of the rule Tx.Alive states: OPEN is not enough, a
    /// transaction also belongs to the app thread. `closed` cannot see a
    /// Task continuation writing through a transaction that is still
    /// open, nor a background Build opening one of its own — both race
    /// the app thread's model. tools/check-tx-liveness.py holds it.
    internal static void RequireAppThread()
    {
        int owner = appThread;
        if (owner == 0)
            return;
        int here = Thread.CurrentThread.ManagedThreadId;
        if (here != owner)
            throw new InvalidOperationException(
                $"kaya: a transaction belongs to the app thread — this is thread {here}, "
                    + $"the app thread is {owner}. To mutate from a background thread use "
                    + "App.Post, which runs your function as a transaction over there.");
    }

    /// Answer one canvas ask inside the binding's own transaction: the
    /// ASSIGNED SIZE becomes this canvas's viewbox — so a later plain
    /// Tx.Draw uses it too — and exactly one drawing goes back for it.
    void AnswerCanvasAsk(
        Tx tx, ulong canvas, Action<Draw, Viewbox, double> f, List<object> ask)
    {
        var size = new Viewbox(AskNumber(ask, 0), AskNumber(ask, 1));
        // A `draw_requested` carries no time, and a TICK canvas is handed
        // one of those before its first frame: that frame is time 0.
        double time = ask.Count > 2 ? AskNumber(ask, 2) : 0.0;
        CanvasViewboxes[canvas] = size;
        tx.Draw(new Widget(canvas), d => f(d, size, time));
    }

    /// One value out of the ask's bare tail. A refusal rather than a
    /// silent zero: the tail is f64 by construction
    /// (crates/kaya/src/protocol.rs), so any other shape means the wire
    /// moved under this arm — Dispatch logs the throw and rolls back.
    static double AskNumber(List<object> ask, int at)
    {
        if (at < ask.Count && ask[at] is double d)
            return d;
        string got = at < ask.Count ? ask[at]?.GetType().Name ?? "null" : "absent";
        throw new InvalidOperationException(
            "kaya: a canvas ask carries width, height (and a tick's time) as f64 — "
                + $"value {at} of {ask.Count} is {got}");
    }

    /// text_edited's decoded values (KayaWire.ParseOccurrence) cut into
    /// the app-facing record; a tail that does not say what the record
    /// declares is the core disagreeing with this binding, so it refuses
    /// naming what it read.
    static Edit EditOf(List<object>? tail)
    {
        if (tail == null || tail.Count < 4 || (tail.Count - 4) % 4 != 0)
            throw new InvalidOperationException(
                "kaya: a text_edited carries "
                    + (tail == null ? "nothing" : tail.Count.ToString())
                    + " values, want 4 plus four per run");
        var runs = new List<TextRun>();
        for (int at = 4; at < tail.Count; at += 4)
            runs.Add(RunOf(tail, at));
        return new Edit(SpanOf("text_edited", tail[1], tail[2]),
            tail[3] as string ?? "", runs, EditSources.FromWire((uint)tail[0]));
    }

    static Format FormatOf(List<object>? tail)
    {
        if (tail == null || tail.Count != 5)
            throw new InvalidOperationException(
                "kaya: a text_formatted carries "
                    + (tail == null ? "nothing" : tail.Count.ToString())
                    + " values, want 5");
        bool removed = tail[0] is uint r && r != 0;
        return new Format(SpanOf("text_formatted", tail[1], tail[2]),
            tail[3] as string ?? "", removed ? null : tail[4] as string ?? "");
    }

    static Selection SelectionOf(List<object>? tail)
    {
        int count = tail?.Count ?? 0;
        if (tail == null || count < 2 || count % 2 != 0)
            throw new InvalidOperationException(
                $"kaya: a text_selected carries {count} values, want 2 plus two per attribute");
        if (tail[0] is not long start || tail[1] is not long stop)
            throw new InvalidOperationException(
                $"kaya: a text_selected's offsets are a {tail[0]?.GetType().Name ?? "null"} "
                    + $"and a {tail[1]?.GetType().Name ?? "null"}, want two long");
        if (start < 0 || start > stop)
            throw new InvalidOperationException(
                $"kaya: a text_selected carries {start}..{stop}, a reversed span");
        var range = new TextRange((ulong)start, (ulong)stop);
        var attrs = new List<TextRun>();
        for (int at = 2; at < count; at += 2)
            attrs.Add(new TextRun(range, tail[at] as string ?? "", tail[at + 1] as string ?? ""));
        return new Selection(range, attrs);
    }

    /// One decoded span. A REVERSED one is refused NAMING BOTH ENDS: the
    /// range type's own constructor would otherwise be the only thing to
    /// notice, and it has no record to name (the C# twin of the Swift
    /// arm's guard; no scene can produce it — the core always sends an
    /// ordered span).
    static TextRange SpanOf(string what, object start, object stop)
    {
        long from = start is ulong a ? (long)a : 0;
        long to = stop is ulong b ? (long)b : 0;
        if (from > to)
            throw new InvalidOperationException(
                $"kaya: a {what} carries {from}..{to}, a reversed span");
        return TextRange.Bytes(from, to);
    }

    /// A flat record's fields in wire order (tools/kaya-bindgen's
    /// flat_occurrence_names), refused by name when short.
    static List<object> FlatTail(string what, List<object>? tail, int atLeast)
    {
        if (tail == null || tail.Count < atLeast)
            throw new InvalidOperationException(
                $"kaya: a {what} carries {tail?.Count ?? 0} values, want {atLeast} or more");
        return tail;
    }

    static long Int(object v) => v switch
    {
        long l => l,
        ulong u => (long)u,
        uint u => u,
        _ => throw new InvalidOperationException(
            $"kaya: a media record's field is a {v?.GetType().Name ?? "null"}, want an integer"),
    };

    /// player_changed's tail: state, failure, duration_ms, width, height,
    /// detail.
    static PlayerMoved PlayerMovedOf(ulong player, List<object> keys, List<object>? payload)
    {
        var tail = FlatTail("player_changed", payload, 7);
        var failure = (uint)Int(tail[1]);
        return new PlayerMoved(player, keys, (PlayerState)(uint)Int(tail[0]),
            failure == KayaWire.MediaFailureNone ? null : (MediaFailure)failure,
            (ulong)Int(tail[2]), (uint)Int(tail[3]), (uint)Int(tail[4]), (uint)Int(tail[5]),
            tail[6] as string ?? "");
    }

    /// player_tracks' tail: the two selections counting from 1 (0 none),
    /// then each list as its count and its tags.
    static PlayerTracks TracksOf(List<object>? payload)
    {
        var tail = FlatTail("player_tracks", payload, 4);
        int at = 2;
        List<string> List()
        {
            int n = (int)Int(tail[at++]);
            var tags = new List<string>(n);
            for (int i = 0; i < n; i++)
                tags.Add(tail[at++] as string ?? "");
            return tags;
        }
        var audio = List();
        var captions = List();
        int? Selected(object v) => Int(v) is var one and > 0 ? (int)one - 1 : null;
        return new PlayerTracks(audio, captions, Selected(tail[0]), Selected(tail[1]));
    }

    static List<ulong> SurfaceIds(List<object> tail, int from)
    {
        var ids = new List<ulong>();
        for (int i = from; i < tail.Count; i++)
            if (tail[i] is long id) ids.Add((ulong)id);
        return ids;
    }

    static TextRun RunOf(List<object> tail, int at)
    {
        if (tail[at] is not long start || tail[at + 1] is not long stop)
            throw new InvalidOperationException(
                $"kaya: a run's offsets are a {tail[at]?.GetType().Name ?? "null"} and a "
                    + $"{tail[at + 1]?.GetType().Name ?? "null"}, want two I64");
        if (start > stop)
            throw new InvalidOperationException(
                $"kaya: a run carries {start}..{stop}, a reversed span");
        return new TextRun(TextRange.Bytes(start, stop), tail[at + 2] as string ?? "",
            tail[at + 3] as string ?? "");
    }

    /// The ring's four values as the kind says they are shaped. THE ONE
    /// NARROWING SITE (the review's C4): every `payload as`/cast in the
    /// dispatch lives here, with the shape stated in the record's own
    /// type rather than suppressed at a leaf.
    static Occurrence? OccurrenceOf(ushort kind, ulong id, List<object> keys, object? payload)
    {
        double number = payload is double d ? d : 0.0;
        bool flag = payload is bool b && b;
        uint code = payload is uint u ? u : 0;
        switch (kind)
        {
            case KayaWire.OccKindButtonClicked: return new ButtonClicked(id, keys);
            case KayaWire.OccKindActivated: return new Activated(id, keys);
            case KayaWire.OccKindSelectionChanged: return new SelectionChanged(id, keys);
            case KayaWire.OccKindTextChanged:
                return new TextChanged(id, keys, payload as string ?? "");
            case KayaWire.OccKindSubmitted:
                return new Submitted(id, keys, payload as string ?? "");
            case KayaWire.OccKindToggled: return new Toggled(id, keys, flag);
            case KayaWire.OccKindValueChanged: return new ValueChanged(id, keys, number);
            case KayaWire.OccKindValueCommitted: return new ValueCommitted(id, keys, number);
            case KayaWire.OccKindDateChanged:
                return new DateChanged(id, keys, KayaRecords.DateOf(payload));
            case KayaWire.OccKindTimeChanged:
                return new TimeChanged(id, keys, KayaRecords.TimeOf(payload));
            case KayaWire.OccKindColorChanged:
                return new ColorChanged(id, keys, Color.Of(payload));
            case KayaWire.OccKindRangeChanged:
            case KayaWire.OccKindRangeCommitted:
            {
                var span = payload as List<object>;
                double low = span is { Count: 2 } && span[0] is double l ? l : 0.0;
                double high = span is { Count: 2 } && span[1] is double h ? h : 0.0;
                return kind == KayaWire.OccKindRangeChanged
                    ? new RangeChanged(id, keys, low, high)
                    : new RangeCommitted(id, keys, low, high);
            }
            case KayaWire.OccKindTextEdited:
                return new TextEdited(id, keys, EditOf(payload as List<object>));
            case KayaWire.OccKindTextFormatted:
                return new TextFormatted(id, keys, FormatOf(payload as List<object>));
            case KayaWire.OccKindTextSelected:
                return new TextSelected(id, keys, SelectionOf(payload as List<object>));
            case KayaWire.OccKindSortRequested: return new SortRequested(id, keys, code);
            // A tick canvas is a redraw canvas too, and both asks are
            // answered the same way (docs/canvas-plan.md §3.2.1).
            case KayaWire.OccKindDrawRequested:
            case KayaWire.OccKindTick:
                return new DrawRequested(id, keys, payload as List<object> ?? new List<object>());
            case KayaWire.OccKindCloseRequested: return new CloseRequested(id, keys);
            case KayaWire.OccKindWindowClosed: return new WindowClosed(id, keys);
            case KayaWire.OccKindSectionSelected: return new SectionSelected(id, keys);
            case KayaWire.OccKindDocumentSelected: return new DocumentSelected(id, keys);
            case KayaWire.OccKindDocumentCloseRequested: return new DocumentCloseRequested(id, keys);
            case KayaWire.OccKindDocumentClosed: return new DocumentClosed(id, keys);
            case KayaWire.OccKindNewDocumentRequested: return new NewDocumentRequested(id, keys);
            case KayaWire.OccKindDocumentMoved:
            {
                var tail = payload as List<object> ?? new List<object>();
                return new DocumentMoved(id, keys, tail is [long w, ..] ? (ulong)w : 0,
                    tail is [_, long at, ..] ? (uint)at : 0);
            }
            case KayaWire.OccKindDocumentsCloseRequested:
            {
                var tail = payload as List<object> ?? new List<object>();
                return new DocumentsCloseRequested(id, keys, SurfaceIds(tail, 1));
            }
            case KayaWire.OccKindDocumentsDetached:
            {
                var tail = payload as List<object> ?? new List<object>();
                return new DocumentsDetached(id, keys, tail is [long w, ..] ? (ulong)w : 0,
                    SurfaceIds(tail, 2));
            }
            case KayaWire.OccKindFullscreenChanged: return new FullscreenChanged(id, keys, flag);
            case KayaWire.OccKindEntryPopped: return new EntryPopped(id, keys);
            case KayaWire.OccKindBackRequested: return new BackRequested(id, keys);
            case KayaWire.OccKindSheetDismissed: return new SheetDismissed(id, keys);
            case KayaWire.OccKindDismissRequested: return new DismissRequested(id, keys);
            case KayaWire.OccKindAlertResult:
                return new AlertAnswered(id, keys, AlertChoices.FromWire(code));
            case KayaWire.OccKindToastResult:
                return new ToastAnswered(id, keys, ToastOutcomes.FromWire(code));
            case KayaWire.OccKindLinkOpened:
                return new LinkArrived(id, keys, LinkUrlOf(payload), LinkParamsOf(payload));
            case KayaWire.OccKindNotificationResult:
                return new NotificationAnswered(id, keys, NotificationOutcomes.FromWire(code));
            case KayaWire.OccKindNotificationReplied:
                return new NotificationAnswered(
                    id, keys, new NotificationOutcome.Replied(payload as string ?? ""));
            case KayaWire.OccKindFileDialogResult:
                return new FilesPicked(id, keys,
                    payload as List<PickedFile> ?? new List<PickedFile>());
            case KayaWire.OccKindClipboardResult:
                return new ClipboardRead(id, keys,
                    Representation.From(payload as KayaWire.ClipValues));
            case KayaWire.OccKindPasted:
                return new Pasted(id, keys, Representation.From(payload as KayaWire.ClipValues));
            case KayaWire.OccKindDropped:
                return payload is KayaWire.DropValues drop
                    ? new DropLanded(id, keys, Dropped.From(drop))
                    : null;
            case KayaWire.OccKindDragEnded:
                return new DragEnded(id, keys, Dropped.Operate(code));
            case KayaWire.OccKindMenuActivated: return new MenuActivated(id, keys);
            case KayaWire.OccKindMenuToggled: return new MenuToggled(id, keys, flag);
            case KayaWire.OccKindMenuValueChanged:
                return new MenuValueChanged(id, keys, (int)number);
            case KayaWire.OccKindUndone:
            case KayaWire.OccKindRedone:
                // Refused by name rather than dropped: a ledger walk the
                // mirror never folded is a model out of step with the core.
                return new HistoryWalked(id, keys,
                    payload as UndoStep ?? throw new InvalidOperationException(
                        "kaya: an undone/redone occurrence carries no step"),
                    kind == KayaWire.OccKindRedone);
            case KayaWire.OccKindPlayerChanged:
                return PlayerMovedOf(id, keys, payload as List<object>);
            // The surface-pair shape: the SECOND u64 (the position) keys
            // the record and the player rides as the payload.
            case KayaWire.OccKindPlayerPosition:
            case KayaWire.OccKindSeekCompleted:
                return new PlayerAt(payload is ulong player ? player : 0, keys, id,
                    kind == KayaWire.OccKindSeekCompleted);
            case KayaWire.OccKindPlayerTracks:
                return new TracksListed(id, keys, TracksOf(payload as List<object>));
            case KayaWire.OccKindCaptionCue:
                return new CueChanged(id, keys, payload as string ?? "");
            case KayaWire.OccKindVideoVisibility: return new VideoShown(id, keys, number);
            case KayaWire.OccKindImageNeeded: return new ImageNeeded(id, keys);
            case KayaWire.OccKindImageReleased: return new ImageReleased(id, keys);
            case KayaWire.OccKindCaptureChanged:
            {
                var tail = FlatTail("capture_changed", payload as List<object>, 7);
                var failure = (uint)Int(tail[1]);
                var interruption = (uint)Int(tail[2]);
                return new CaptureMoved(id, keys, new CaptureReading((CaptureState)(uint)Int(tail[0]),
                    failure == KayaWire.CaptureFailureNone ? null : (CaptureFailure)failure,
                    interruption == KayaWire.CaptureInterruptionNone ? null
                        : (CaptureInterruption)interruption,
                    (uint)Int(tail[3]), (uint)Int(tail[4]), (uint)Int(tail[5])), tail[6] as string ?? "");
            }
            // The surface-pair shape: behind_ms keys the record and the
            // capture rides as the payload.
            case KayaWire.OccKindCaptureOverrun:
                return new CaptureOverran(payload is ulong capture ? capture : 0, keys, id);
            case KayaWire.OccKindBackupLeft:
            {
                var tail = FlatTail("backup_left", payload as List<object>, 4);
                string name = tail[2] as string ?? "";
                ulong document = (ulong)Int(tail[1]);
                return new BackupLeft(id, keys, new LeftoverBackup(id, name,
                    new PickedFile((ulong)Int(tail[0]), name, null),
                    document == 0 ? null : new PickedFile(document, name, null),
                    tail[3] as string ?? ""));
            }
            case KayaWire.OccKindVoiceChanged:
            {
                var tail = FlatTail("voice_changed", payload as List<object>, 2);
                return new VoiceRouted(id, keys, (VoiceRoute)(uint)Int(tail[0]), tail[1] as string ?? "");
            }
            case KayaWire.OccKindCapturePermission:
            {
                var tail = FlatTail("capture_permission", payload as List<object>, 2);
                return new PermissionHeard(id, keys, (CaptureKind)(uint)Int(tail[0]),
                    (Permission)(uint)Int(tail[1]));
            }
            case KayaWire.OccKindCaptureDevices:
            {
                var tail = FlatTail("capture_devices", payload as List<object>, 1);
                int count = (int)Int(tail[0]);
                if (count % 5 != 0 || tail.Count < 1 + count)
                    throw new InvalidOperationException(
                        $"kaya: a capture_devices carries {count} values, want five per device");
                var devices = new List<CaptureDevice>(count / 5);
                for (int at = 1; at < 1 + count; at += 5)
                    devices.Add(new CaptureDevice(tail[at] as string ?? "", tail[at + 1] as string ?? "",
                        (CaptureKind)(uint)Int(tail[at + 2]), (CameraFacing)(uint)Int(tail[at + 3]),
                        tail[at + 4] is true));
                return new DevicesListed(id, keys, devices);
            }
            case KayaWire.OccKindFontFaces:
            {
                var tail = FlatTail("font_faces", payload as List<object>, 2);
                var faces = new List<FontFace>();
                for (int at = 2; at + 3 < tail.Count; at += 4)
                    faces.Add(new FontFace((int)Int(tail[at]), tail[at + 1] is true, (int)Int(tail[at + 2]),
                        tail[at + 3] as string ?? ""));
                return new FontFacesListed(id, keys, tail[0] as string ?? "", faces);
            }
            case KayaWire.OccKindFontDialogResult:
            {
                // CANCEL IS AN EMPTY FAMILY, delivered as null.
                var tail = FlatTail("font_dialog_result", payload as List<object>, 4);
                string family = tail[3] as string ?? "";
                return new FontChosen(id, keys, family.Length == 0 ? null
                    : new FontChoice(family, (int)Int(tail[0]), Int(tail[1]) != 0, (int)Int(tail[2])));
            }
            case KayaWire.OccKindFontFamilies:
            {
                var tail = FlatTail("font_families", payload as List<object>, 1);
                int count = (int)Int(tail[0]);
                var families = new List<string>(count);
                for (int at = 1; at < 1 + count && at < tail.Count; at++)
                    families.Add(tail[at] as string ?? "");
                return new FamiliesListed(id, keys, families);
            }
            case KayaWire.OccKindReaderFrame:
            {
                var tail = FlatTail("reader_frame", payload as List<object>, 7);
                return new ReaderFramed(id, keys, (ulong)Int(tail[0]), new Frame((int)Int(tail[2]),
                    (ulong)Int(tail[5]), (ulong)Int(tail[6]), new Image((ulong)Int(tail[1])),
                    (uint)Int(tail[3]), (uint)Int(tail[4])));
            }
            case KayaWire.OccKindReaderProgress:
            {
                var tail = FlatTail("reader_progress", payload as List<object>, 3);
                return new ReaderProgressed(id, keys, (ulong)Int(tail[0]), (ulong)Int(tail[1]),
                    (ulong)Int(tail[2]));
            }
            case KayaWire.OccKindReaderPeaks:
            {
                var tail = FlatTail("reader_peaks", payload as List<object>, 5);
                return new ReaderPeaked(id, keys, (ulong)Int(tail[0]), (uint)Int(tail[1]),
                    (uint)Int(tail[2]), (uint)Int(tail[3]), (int)Int(tail[4]));
            }
            case KayaWire.OccKindReaderDone:
            {
                var tail = FlatTail("reader_done", payload as List<object>, 4);
                ReadOutcome outcome = (uint)Int(tail[1]) switch
                {
                    KayaWire.ReadOutcomeCompleted => new ReadOutcome.Completed(),
                    KayaWire.ReadOutcomeCancelled => new ReadOutcome.Cancelled(),
                    _ => new ReadOutcome.Failed((MediaFailure)(uint)Int(tail[2]),
                        tail[3] as string ?? ""),
                };
                return new ReaderEnded(id, keys, (ulong)Int(tail[0]), outcome);
            }
            case KayaWire.OccKindImageLoaded:
            {
                var tail = FlatTail("image_loaded", payload as List<object>, 4);
                var failure = (uint)Int(tail[2]);
                return new ImageLoaded(id, keys, (uint)Int(tail[0]), (uint)Int(tail[1]),
                    failure == KayaWire.MediaFailureNone ? null : (MediaFailure)failure,
                    tail[3] as string ?? "");
            }
            case KayaWire.OccKindSessionAction:
            {
                var tail = FlatTail("session_action", payload as List<object>, 2);
                return new SessionActed(id, keys,
                    new SessionAction((SessionActionKind)(uint)(long)tail[0], (ulong)(long)tail[1]));
            }
            default: return null;
        }
    }

    void DispatchLoop()
    {
        ClaimAppThread();
        InstallAsyncContext();
        while (true)
        {
            // Posted work first, then the ring, then park. Draining at
            // the TOP is what makes a wake sufficient: whatever brought
            // this thread back, it looks here before anywhere else.
            DrainPosted();
            DrainAsync();
            if (!Kaya.PollOccurrence(
                out ushort kind, out ulong id, out List<object> keys, out object? payload))
            {
                if (!Kaya.WaitOccurrences()) return; // shutdown
                continue;
            }
            var occurrence = OccurrenceOf(kind, id, keys, payload);
            switch (occurrence)
            {
                // THE CANVAS'S TWO ASKS ARE ANSWERED HERE AND NEVER HANDED
                // OVER (docs/canvas-plan.md §3.2.1). No registration means
                // DROP, like any unclaimed occurrence. AN EMPTY KEY PATH IS
                // THE WHOLE RULE HERE: the size policy is a live-zone
                // declaration and the core refuses one against a template node
                // by name (docs/deferred.md, THE TEMPLATE ZONE IS REFUSED).
                case DrawRequested { Live: true } ask
                    when draws.TryGetValue(ask.Id, out var onDraw):
                    Dispatch(tx => AnswerCanvasAsk(tx, ask.Id, onDraw, ask.Ask));
                    break;
                case SortRequested { Live: true } sortLive
                    when sortHandlers.TryGetValue(sortLive.Id, out var onSort):
                    Dispatch(tx => onSort(tx, sortLive.Column));
                    break;
                case SortRequested sortRow when nodeSorts.TryGetValue(sortRow.Id, out var onSortRow):
                    Dispatch(tx => onSortRow(tx, sortRow.Keys, sortRow.Column));
                    break;
                case ButtonClicked { Live: true } clickLive
                    when widgetHandlers.TryGetValue(clickLive.Id, out var onClick):
                    Dispatch(onClick);
                    break;
                case ButtonClicked clickRow
                    when nodeHandlers.TryGetValue(clickRow.Id, out var onClickRow):
                    Dispatch(tx => onClickRow(tx, clickRow.Keys));
                    break;
                case Activated { Live: true } activeLive
                    when widgetActivates.TryGetValue(activeLive.Id, out var onActivate):
                    Dispatch(onActivate);
                    break;
                case Activated activeRow
                    when nodeActivates.TryGetValue(activeRow.Id, out var onActivateRow):
                    Dispatch(tx => onActivateRow(tx, activeRow.Keys));
                    break;
                case SelectionChanged { Live: true } pickLive
                    when widgetSelects.TryGetValue(pickLive.Id, out var onSelect):
                    Dispatch(onSelect);
                    break;
                case SelectionChanged pickRow
                    when nodeSelects.TryGetValue(pickRow.Id, out var onSelectRow):
                    Dispatch(tx => onSelectRow(tx, pickRow.Keys));
                    break;
                case TextChanged { Live: true } textLive
                    when widgetChanges.TryGetValue(textLive.Id, out var onText):
                    Dispatch(tx => onText(tx, textLive.Text));
                    break;
                case TextChanged textRow
                    when nodeChanges.TryGetValue(textRow.Id, out var onTextRow):
                    Dispatch(tx => onTextRow(tx, textRow.Keys, textRow.Text));
                    break;
                case Submitted { Live: true } sentLive
                    when widgetSubmits.TryGetValue(sentLive.Id, out var onSent):
                    Dispatch(tx => onSent(tx, sentLive.Text));
                    break;
                case Submitted sentRow
                    when nodeSubmits.TryGetValue(sentRow.Id, out var onSentRow):
                    Dispatch(tx => onSentRow(tx, sentRow.Keys, sentRow.Text));
                    break;
                // THE MIRROR FOLLOWS FIRST, and unconditionally — before the
                // handler lookup, so a rich textarea nobody registered for
                // still keeps its document in step
                // (docs/rich-text-plan.md R1).
                case TextEdited { Live: true } editLive:
                    AbsorbEdit(editLive.Id, editLive.Act.Range, editLive.Act.Inserted,
                        editLive.Act.Marks);
                    if (widgetEdits.TryGetValue(editLive.Id, out var onEditLive))
                        Dispatch(tx => onEditLive(tx, editLive.Act));
                    break;
                // A STAMPED COPY FOLDS INTO ITS ROW, never into a mirror the
                // app cannot address (docs/rich-text-plan.md §19).
                case TextEdited editRow:
                    FoldRowDocument(editRow.Id, editRow.Keys,
                        doc => FoldEdit(doc, editRow.Act.Range, editRow.Act.Inserted,
                            editRow.Act.Marks));
                    if (nodeEdits.TryGetValue(editRow.Id, out var onEditRow))
                        Dispatch(tx => onEditRow(tx, editRow.Keys, editRow.Act));
                    break;
                case TextFormatted { Live: true } actLive:
                    AbsorbFormat(actLive.Id, actLive.Act);
                    if (widgetFormats.TryGetValue(actLive.Id, out var onActLive))
                        Dispatch(tx => onActLive(tx, actLive.Act));
                    break;
                case TextFormatted actRow:
                    FoldRowDocument(actRow.Id, actRow.Keys, doc => FoldFormat(doc, actRow.Act));
                    if (nodeFormats.TryGetValue(actRow.Id, out var onActRow))
                        Dispatch(tx => onActRow(tx, actRow.Keys, actRow.Act));
                    break;
                case TextSelected { Live: true } selLive
                    when widgetSelections.TryGetValue(selLive.Id, out var onSelLive):
                    Dispatch(tx => onSelLive(tx, selLive.Sel));
                    break;
                case TextSelected selRow
                    when nodeSelections.TryGetValue(selRow.Id, out var onSelRow):
                    Dispatch(tx => onSelRow(tx, selRow.Keys, selRow.Sel));
                    break;
                case Toggled { Live: true } toggleLive
                    when widgetToggles.TryGetValue(toggleLive.Id, out var onToggle):
                    Dispatch(tx => onToggle(tx, toggleLive.Checked));
                    break;
                case Toggled toggleRow
                    when nodeToggles.TryGetValue(toggleRow.Id, out var onToggleRow):
                    Dispatch(tx => onToggleRow(tx, toggleRow.Keys, toggleRow.Checked));
                    break;
                case ValueChanged { Live: true } valueLive
                    when widgetValues.TryGetValue(valueLive.Id, out var onValue):
                    Dispatch(tx => onValue(tx, valueLive.Value));
                    break;
                case ValueChanged valueRow
                    when nodeValues.TryGetValue(valueRow.Id, out var onValueRow):
                    Dispatch(tx => onValueRow(tx, valueRow.Keys, valueRow.Value));
                    break;
                case ValueCommitted { Live: true } commitLive
                    when widgetCommits.TryGetValue(commitLive.Id, out var onCommit):
                    Dispatch(tx => onCommit(tx, commitLive.Value));
                    break;
                case ValueCommitted commitRow
                    when nodeCommits.TryGetValue(commitRow.Id, out var onCommitRow):
                    Dispatch(tx => onCommitRow(tx, commitRow.Keys, commitRow.Value));
                    break;
                case DateChanged { Live: true } dateLive
                    when widgetDates.TryGetValue(dateLive.Id, out var onDate):
                    Dispatch(tx => onDate(tx, dateLive.Date));
                    break;
                case DateChanged dateRow when nodeDates.TryGetValue(dateRow.Id, out var onDateRow):
                    Dispatch(tx => onDateRow(tx, dateRow.Keys, dateRow.Date));
                    break;
                case TimeChanged { Live: true } timeLive
                    when widgetTimes.TryGetValue(timeLive.Id, out var onTime):
                    Dispatch(tx => onTime(tx, timeLive.Time));
                    break;
                case TimeChanged timeRow when nodeTimes.TryGetValue(timeRow.Id, out var onTimeRow):
                    Dispatch(tx => onTimeRow(tx, timeRow.Keys, timeRow.Time));
                    break;
                case ColorChanged { Live: true } colorLive
                    when widgetColors.TryGetValue(colorLive.Id, out var onColor):
                    Dispatch(tx => onColor(tx, colorLive.Color));
                    break;
                case ColorChanged colorRow when nodeColors.TryGetValue(colorRow.Id, out var onColorRow):
                    Dispatch(tx => onColorRow(tx, colorRow.Keys, colorRow.Color));
                    break;
                case RangeChanged { Live: true } rangeLive
                    when widgetRanges.TryGetValue(rangeLive.Id, out var onRange):
                    Dispatch(tx => onRange(tx, rangeLive.Low, rangeLive.High));
                    break;
                case RangeChanged rangeRow when nodeRanges.TryGetValue(rangeRow.Id, out var onRangeRow):
                    Dispatch(tx => onRangeRow(tx, rangeRow.Keys, rangeRow.Low, rangeRow.High));
                    break;
                case RangeCommitted { Live: true } rangeCommitLive
                    when widgetRangeCommits.TryGetValue(rangeCommitLive.Id, out var onRangeCommit):
                    Dispatch(tx => onRangeCommit(tx, rangeCommitLive.Low, rangeCommitLive.High));
                    break;
                case RangeCommitted rangeCommitRow
                    when nodeRangeCommits.TryGetValue(rangeCommitRow.Id, out var onRangeCommitRow):
                    Dispatch(tx => onRangeCommitRow(tx, rangeCommitRow.Keys, rangeCommitRow.Low,
                        rangeCommitRow.High));
                    break;
                case CloseRequested close when closeRequested.TryGetValue(close.Id, out var onClose):
                    Dispatch(tx => onClose(tx));
                    break;
                case WindowClosed gone:
                    // One-shot: the window is gone; both registrations
                    // retire with it.
                    closeRequested.Remove(gone.Id);
                    if (windowClosed.Remove(gone.Id, out var onGone))
                        Dispatch(tx => onGone(tx));
                    break;
                // NOT one-shot: sections never die, and the user can
                // return any number of times (id is the section; the
                // window rides as the payload). A programmatic
                // SelectSection never lands here (the echo doctrine).
                case SectionSelected section
                    when sectionSelected.TryGetValue(section.Id, out var onSection):
                    Dispatch(onSection);
                    break;
                // NOT one-shot (docs/doctabs-plan.md §2.3); a programmatic
                // select or close never lands here.
                case DocumentSelected picked
                    when documentSelected.TryGetValue(picked.Id, out var onPicked):
                    Dispatch(onPicked);
                    break;
                case DocumentCloseRequested asked
                    when documentCloseRequested.TryGetValue(asked.Id, out var onAsked):
                    Dispatch(onAsked);
                    break;
                case NewDocumentRequested plus
                    when newDocument.TryGetValue(plus.Id, out var onPlus):
                    Dispatch(onPlus);
                    break;
                case DocumentClosed closedDoc:
                    // One-shot: the document is gone; its registrations retire.
                    documentSelected.Remove(closedDoc.Id);
                    documentCloseRequested.Remove(closedDoc.Id);
                    documentMoved.Remove(closedDoc.Id);
                    if (documentClosed.Remove(closedDoc.Id, out var onClosedDoc))
                        Dispatch(onClosedDoc);
                    break;
                case DocumentMoved moved when documentMoved.TryGetValue(moved.Id, out var onMoved):
                    Dispatch(tx => onMoved(tx, moved.Window, moved.Index));
                    break;
                case DocumentsCloseRequested closing
                    when documentsCloseRequested.TryGetValue(closing.Id, out var onClosing):
                    Dispatch(tx => onClosing(tx, closing.Documents));
                    break;
                case DocumentsDetached torn when documentsDetached.TryGetValue(torn.Id, out var onTorn):
                    Dispatch(tx => onTorn(tx, torn.Window, torn.Documents));
                    break;
                case FullscreenChanged fullscreen:
                    FullscreenChangedTo(fullscreen.Id, fullscreen.On);
                    break;
                case EntryPopped popped:
                    // One-shot: the entry is gone; both registrations
                    // retire with it.
                    backRequested.Remove(popped.Id);
                    if (entryPopped.Remove(popped.Id, out var onPopped))
                        Dispatch(tx => onPopped(tx));
                    break;
                case BackRequested back when backRequested.TryGetValue(back.Id, out var onBack):
                    Dispatch(tx => onBack(tx));
                    break;
                case SheetDismissed gone:
                    // One-shot: the sheet is gone; both registrations
                    // retire with it.
                    dismissRequested.Remove(gone.Id);
                    if (sheetDismissed.Remove(gone.Id, out var onDismissed))
                        Dispatch(tx => onDismissed(tx));
                    break;
                case DismissRequested ask when dismissRequested.TryGetValue(ask.Id, out var onAsk):
                    Dispatch(tx => onAsk(tx));
                    break;
                // One-shot: the registration retires with the result.
                case AlertAnswered alert:
                    AlertResult(alert.Id, alert.Choice);
                    break;
                case ToastAnswered toast:
                    ToastResult(toast.Id, toast.Outcome);
                    break;
                // id is the ROUTE the core matched
                // (docs/app-links-plan.md §4), and NOT one-shot. TWO
                // DROPS WITH DISJOINT CAUSES: route 0 is a URL NO ROUTE
                // TOOK, which the core announced naming every declared
                // pattern, so it is silent here; a route that matched
                // and reached no handler is this binding's to announce.
                case LinkArrived link:
                    LinkOpened(link.Id, link.Url, link.Params);
                    break;
                case NotificationAnswered notified:
                    NotificationResult(notified.Id, notified.Outcome);
                    break;
                case BackupLeft left:
                    BackupLeftArrived(left.Left);
                    break;
                // One-shot like the alert, and the id retires with it.
                // EMPTY IS CANCEL, for a save dialog too (it reaches the
                // guest as null, narrowed at SaveFile).
                case FilesPicked picked:
                    FileDialogResult(picked.Id, picked.Files);
                    break;
                // One-shot like the alert, and the request retires with
                // it. EMPTY IS THE UNIVERSAL NO and arrives as null —
                // denied, unfocused, absent and nothing-we-accept alike,
                // because no platform says which.
                case ClipboardRead read:
                    ClipboardResult(read.Id, read.Clip);
                    break;
                // An undo (or redo), as the CORE put it back. The id is the
                // WINDOW: one ledger per window. THE MIRROR FOLLOWS FIRST, and
                // unconditionally — before the handler lookup, so a window
                // that registered no handler still keeps its mirror in step.
                case HistoryWalked walk:
                    AbsorbUndo(walk.Step.Delta);
                    // NOT one-shot: a history is walked as often as the user
                    // likes, so the registration outlives every step.
                    var table = walk.Redo ? redone : undone;
                    if (table.TryGetValue(walk.Id, out var onWalk))
                        Dispatch(tx => onWalk(tx, walk.Step.Label, walk.Step.Delta));
                    break;
                case PlayerMoved or PlayerAt or TracksListed or CueChanged or VideoShown
                    or SessionActed or ReaderFramed or ReaderProgressed or ReaderPeaked
                    or ReaderEnded or ImageLoaded:
                    DispatchMedia(occurrence);
                    break;
                case ImageNeeded or ImageReleased:
                    DispatchImage(occurrence);
                    break;
                case CaptureMoved or CaptureOverran or PermissionHeard or DevicesListed:
                    DispatchCapture(occurrence);
                    break;
                case VoiceRouted routed:
                    voiceRoutes[routed.Id] = routed.Route;
                    if (voiceHandlers.TryGetValue(routed.Id, out var onRoute))
                        Dispatch(tx => onRoute(tx, routed.Route, routed.Detail));
                    break;
                case FamiliesListed listedFamilies:
                    if (familiesHandler is { } onFamilies)
                        Dispatch(tx => onFamilies(tx, listedFamilies.Families));
                    break;
                case FontFacesListed listedFaces:
                    if (facesHandler is { } onFaces)
                        Dispatch(tx => onFaces(tx, listedFaces.Family, listedFaces.Faces));
                    break;
                // One-shot like the file dialog, out of its one live slot.
                case FontChosen chosen:
                    FontDialogResult(chosen.Id, chosen.Choice);
                    break;
                // A paste rides a click tag verbatim, so it arrives on the
                // ordinary widget/node split. Never empty: a paste that
                // delivered nothing is not an occurrence.
                case Pasted { Live: true, Clip: { } clipLive } pasteLive
                    when widgetPastes.TryGetValue(pasteLive.Id, out var onPaste):
                    Dispatch(tx => onPaste(tx, clipLive));
                    break;
                case Pasted { Clip: { } clipRow } pasteRow
                    when nodePastes.TryGetValue(pasteRow.Id, out var onPasteRow):
                    Dispatch(tx => onPasteRow(tx, pasteRow.Keys, clipRow));
                    break;
                // A drop rides the same tag with four more words
                // (docs/dnd-plan.md D1), so it arrives on the ordinary
                // widget/node split — a stamped copy's landing and a
                // reorderable row's own drag_ended carry the copy's keys (§4).
                case DropLanded { Live: true } dropLive
                    when widgetDrops.TryGetValue(dropLive.Id, out var onDrop):
                    Dispatch(tx => onDrop(tx, dropLive.Answer));
                    break;
                case DropLanded dropRow when nodeDrops.TryGetValue(dropRow.Id, out var onDropRow):
                    Dispatch(tx => onDropRow(tx, dropRow.Keys, dropRow.Answer));
                    break;
                case DragEnded { Live: true } dragLive
                    when dragEnded.TryGetValue(dragLive.Id, out var onDrag):
                    Dispatch(tx => onDrag(tx, dragLive.Operation));
                    break;
                case DragEnded dragRow
                    when nodeDragEnded.TryGetValue(dragRow.Id, out var onDragRow):
                    Dispatch(tx => onDragRow(tx, dragRow.Keys, dragRow.Operation));
                    break;
                // Menu occurrences key the menu-item tables — their own id
                // space. Node-anchored context items carry the stamped
                // copy's keys; toggles carry the new state, radio groups the
                // new 0-based index.
                case MenuActivated { Live: true } menuLive
                    when menuActivated.TryGetValue(menuLive.Id, out var onMenu):
                    Dispatch(onMenu);
                    break;
                case MenuActivated menuRow
                    when menuActivatedNode.TryGetValue(menuRow.Id, out var onMenuRow):
                    Dispatch(tx => onMenuRow(tx, menuRow.Keys));
                    break;
                case MenuToggled { Live: true } menuFlagLive
                    when menuToggled.TryGetValue(menuFlagLive.Id, out var onMenuFlag):
                    Dispatch(tx => onMenuFlag(tx, menuFlagLive.Checked));
                    break;
                case MenuToggled menuFlagRow
                    when menuToggledNode.TryGetValue(menuFlagRow.Id, out var onMenuFlagRow):
                    Dispatch(tx => onMenuFlagRow(tx, menuFlagRow.Keys, menuFlagRow.Checked));
                    break;
                case MenuValueChanged { Live: true } menuPickLive
                    when menuSelected.TryGetValue(menuPickLive.Id, out var onMenuPick):
                    Dispatch(tx => onMenuPick(tx, menuPickLive.Index));
                    break;
                case MenuValueChanged menuPickRow
                    when menuSelectedNode.TryGetValue(menuPickRow.Id, out var onMenuPickRow):
                    Dispatch(tx => onMenuPickRow(tx, menuPickRow.Keys, menuPickRow.Index));
                    break;
            }
        }
    }

    /// Enter the core on the calling thread (must be the process main
    /// thread), dispatching occurrences on the app thread; returns the
    /// exit code.
    public int Run()
    {
        var appThread = new Thread(DispatchLoop);
        appThread.Start();
        int code = Kaya.Run();
        appThread.Join();
        return code;
    }
}

/// One transaction: everything queued inside Build (or a handler)
/// applies atomically when it returns.
sealed class Tx : IDisposable
{
    internal readonly KayaApp App;

    // THE ONE CHOKEPOINT. Every write in this file is `Records.Add(...)`,
    // so the property checks liveness first and guards the next callsite
    // too. A write through a Tx that outlived its Build vanishes with no
    // error, which is why a check spread over callsites will not do
    // (tools/check-tx-liveness.py).
    readonly List<byte[]> records = new();
    internal List<byte[]> Records
    {
        get
        {
            Alive();
            return records;
        }
    }

    // Set when Build finishes with this transaction, committed or not.
    bool disposed;

    /// A Tx is valid ONLY inside the Build or handler that made it, on
    /// the app thread. To mutate from anywhere else, post.
    internal void Alive()
    {
        ObjectDisposedException.ThrowIf(disposed, this);
        KayaApp.RequireAppThread();
    }

    /// Called by Build on the way out, on every path. EXPLICIT: `using
    /// var tx` binds the interface, and the guest handed a live Tx has no
    /// Dispose to call.
    void IDisposable.Dispose() => disposed = true;

    // How to undo this transaction's model edits: a snapshot per
    // touched collection, taken on first touch.
    readonly Dictionary<ulong, List<KayaInstance>> journal = new();

    // Deriveds registered in this transaction: promoted to the app
    // registry on submit, abandoned with a rolled-back Tx (their
    // signals were never created).
    readonly List<(ulong Coll, Action<Tx> Recompute)> pendingDerived = new();

    // Signal-derived twins of the above, keyed by the source signal,
    // plus the mirror journal (what to restore on rollback; absent =
    // the mirror was created this transaction).
    readonly List<(ulong Source, Action<Tx> Recompute)> pendingSignalDeps = new();
    readonly Dictionary<ulong, (bool Existed, object? Old)> signalJournal = new();

    internal Tx(KayaApp app) => App = app;
    internal readonly List<Action> RollbackActions = new();
    // Run once the transaction's records are submitted: a released
    // capture's callbacks are dropped here and not at the call, so a
    // rolled-back release keeps them.
    internal readonly List<Action> CommitActions = new();

    internal void SubmitIfAny()
    {
        foreach (var (coll, recompute) in pendingDerived)
        {
            if (!App.Derived.TryGetValue(coll, out var list))
                App.Derived[coll] = list = new List<Action<Tx>>();
            list.Add(recompute);
        }
        pendingDerived.Clear();
        foreach (var (source, recompute) in pendingSignalDeps)
        {
            if (!App.SignalDeps.TryGetValue(source, out var list))
                App.SignalDeps[source] = list = new List<Action<Tx>>();
            list.Add(recompute);
        }
        pendingSignalDeps.Clear();
        // The pending link-route declarations go FIRST, in declaration
        // order (docs/app-links-plan.md §4; Rust's PENDING_ROUTES
        // drained head-first by Tx::commit is the shape). THE RAW FIELD
        // IS ONLY READ HERE — the declarations take their own list and
        // the transaction's records are copied INTO it, never the other
        // way round, so the two uses tools/check-tx-liveness.py counts
        // stay the submit's Count and ToArray.
        // `records` and not `Records`: the submit is the transaction's
        // own last act, and routing it through the liveness property
        // would make the guard trip on the very call that closes it.
        var whole = new List<byte[]>(App.pendingRecords);
        App.pendingRecords.Clear();
        if (records.Count > 0)
            whole.AddRange(records.ToArray());
        if (whole.Count > 0)
            Kaya.Submit(whole.ToArray());
        foreach (var action in CommitActions) action();
    }

    internal void Rollback()
    {
        foreach (var action in RollbackActions) action();
        // The template-scope counter is app state, not tx state: an
        // aborted build is abandoned but the app continues, and a
        // stuck counter would poison every later mirror read.
        App.TplDepth = 0;
        foreach (var (id, snapshot) in journal)
            App.Model[id] = snapshot;
        foreach (var (id, (existed, old)) in signalJournal)
        {
            if (existed)
                App.SignalMirrors[id] = old!;
            else
                App.SignalMirrors.Remove(id);
        }
    }

    internal void RegisterSignalDep(ulong source, Action<Tx> recompute) =>
        pendingSignalDeps.Add((source, recompute));

    void TouchSignal(ulong id)
    {
        if (!signalJournal.ContainsKey(id))
            signalJournal[id] = App.SignalMirrors.TryGetValue(id, out var old)
                ? (true, old)
                : (false, null);
    }

    void Touch(ulong coll)
    {
        if (journal.ContainsKey(coll))
            return;
        var snapshot = new List<KayaInstance>();
        if (App.Model.TryGetValue(coll, out var instances))
            foreach (var instance in instances)
                snapshot.Add(instance.Clone());
        journal[coll] = snapshot;
    }

    void ModelSet(ulong coll, IReadOnlyList<object> path, object key, object value)
    {
        Touch(coll);
        var instance = App.InstanceOf(coll, path);
        if (instance == null)
        {
            instance = new KayaInstance(path);
            if (!App.Model.TryGetValue(coll, out var instances))
                App.Model[coll] = instances = new List<KayaInstance>();
            instances.Add(instance);
        }
        instance.Entries[key] = value;
    }

    void ModelRemove(ulong coll, IReadOnlyList<object> path, object key)
    {
        Touch(coll);
        var instance = App.InstanceOf(coll, path);
        instance?.Entries.Remove(key);
        // The core tears down the copy, taking descendant collection
        // instances with it; the model follows.
        var prefix = new List<object>(path) { key };
        PurgeChildren(coll, prefix);
    }

    void ModelMove(ulong coll, IReadOnlyList<object> path, object key, object[] before)
    {
        Touch(coll);
        var instance = App.InstanceOf(coll, path);
        // Both validated before anything mutates.
        int pos = instance == null ? -1 : instance.Entries.IndexOf(key);
        if (instance == null || pos < 0)
            throw new InvalidOperationException($"kaya: move of missing key {key}");
        if (before.Length > 0 && !instance.Entries.ContainsKey(before[0]))
            throw new InvalidOperationException($"kaya: move before missing key {before[0]}");
        var entry = instance.Entries.GetAt(pos);
        instance.Entries.RemoveAt(pos);
        int at = before.Length > 0
            ? instance.Entries.IndexOf(before[0])
            : instance.Entries.Count;
        instance.Entries.Insert(at, entry.Key, entry.Value);
    }

    List<object> KeysOf(Collection c)
    {
        var keys = new List<object>();
        var instance = App.InstanceOf(c.Id, c.Path);
        if (instance != null)
            foreach (var entry in instance.Entries)
                keys.Add(entry.Key);
        return keys;
    }

    void PurgeChildren(ulong coll, IReadOnlyList<object> prefix)
    {
        if (!App.Children.TryGetValue(coll, out var kids))
            return;
        foreach (ulong kid in kids)
        {
            Touch(kid);
            if (App.Model.TryGetValue(kid, out var instances))
                instances.RemoveAll(i => KayaApp.PathEq(i.Path, prefix, prefix.Count));
            PurgeChildren(kid, prefix);
        }
    }

    // Set by Undoable: one name per step. A flag because the marker is
    // opaque bytes by then.
    bool undoGroup;

    /// Make this transaction ONE undoable step, under `label`. Opt-in per
    /// transaction, callable anywhere in the chain (docs/undo-plan.md D2,
    /// D8). WHAT A GROUP MAY HOLD is the reactive half — signal writes and
    /// collection deltas; focus is permitted and not restored. Anything
    /// else (a const property write, creating a widget, Clear, showing a
    /// dialog) fails at apply, naming the op.
    public void Undoable(string label) => UndoableIn(0, label);

    /// Undoable against an auxiliary window's ledger: each window has
    /// its own history.
    public void UndoableIn(ulong window, string label)
    {
        if (undoGroup)
            throw new InvalidOperationException(
                "kaya: this transaction is already an undo group — one name per step");
        undoGroup = true;
        Records.Insert(0, KayaWire.TxUndoGroup(window, label));
    }

    public Signal Signal(object initial)
    {
        var s = App.NextSignal();
        Records.Add(KayaWire.TxCreateSignal(s.Id, KayaRecords.ScalarWire(initial)));
        TouchSignal(s.Id);
        App.SignalMirrors[s.Id] = initial;
        return s;
    }

    public void Write(Signal s, object value)
    {
        TouchSignal(s.Id);
        Records.Add(KayaWire.TxWriteSignal(s.Id, KayaRecords.ScalarWire(value)));
        App.SignalMirrors[s.Id] = value;
        // The dependents recompute now, batched into this transaction.
        if (App.SignalDeps.TryGetValue(s.Id, out var deps))
            foreach (var recompute in deps)
                recompute(this);
        foreach (var (source, recompute) in pendingSignalDeps)
            if (source == s.Id)
                recompute(this);
    }

    public Widget Widget(uint kind)
    {
        var w = App.NextWidget();
        Records.Add(KayaWire.TxCreateWidget(w.Id, kind));
        AutoParent(w.Id);
        return w;
    }

    // The current ambient parent (0 when the scope roots itself:
    // template bodies, or no open container).
    internal ulong CurrentParent() =>
        App.Parents.Count > 0 ? App.Parents[App.Parents.Count - 1] : 0;

    internal void AutoParent(ulong id)
    {
        ulong p = CurrentParent();
        if (p != 0)
            Records.Add(KayaWire.TxAddChild(p, id));
    }

    // This transaction's plain text writes, so a widget made rich after its
    // text seeds its mirror with that text, as the core's does.
    readonly Dictionary<ulong, string> plainTexts = new();

    public void SetText(Widget w, string text)
    {
        plainTexts[w.Id] = text;
        App.MirrorText(w.Id, text);
        Records.Add(KayaWire.TxSetText(w.Id, text));
    }

    public void BindText(Widget w, Signal s) => Records.Add(KayaWire.TxBindText(w.Id, s.Id));

    public void SetChecked(Widget w, bool isChecked) =>
        Records.Add(KayaWire.TxSetChecked(w.Id, isChecked));

    /// Set a widget's flex weight within its row/column: 0 is natural
    /// size, positive weights divide the container's leftover main-axis
    /// space in proportion.
    public void SetGrow(Widget w, double weight) =>
        Records.Add(KayaWire.TxSetGrow(w.Id, weight));

    /// Whether a widget spans its container's cross axis — a column's
    /// width, a row's height — whatever the container's align
    /// (docs/layout-knobs-plan.md §1). Unset, the kind's own default
    /// holds.
    public void SetFill(Widget w, bool on) =>
        Records.Add(KayaWire.TxSetFill(w.Id, on));

    /// THE GRID THAT FITS (docs/layout-knobs-plan.md §3): as many columns
    /// as fit this grid's width at minWidth DIP each, sharing the extra.
    /// An explicit columnsWhen still wins while its class holds.
    public void SetColumnsAuto(Widget w, double minWidth)
    {
        Records.Add(KayaWire.TxSetColumns(w.Id, 0));
        Records.Add(KayaWire.TxSetMinColumnWidth(w.Id, minWidth));
    }

    /// A ROW THAT FLOWS (docs/layout-knobs-plan.md §2): children keep
    /// their natural size and move onto the next line when the row runs
    /// out of width, leading-aligned, the row's spacing on both axes.
    /// Rows only, and no child of a wrapping row may grow.
    public void SetWrap(Widget w, bool on) =>
        Records.Add(KayaWire.TxSetWrap(w.Id, on));

    /// A container's inter-child gap (main axis, DIP; the normalized
    /// default is 8). Containers only — the root rejects it elsewhere.
    public void SetSpacing(Widget w, double gap) =>
        Records.Add(KayaWire.TxSetSpacing(w.Id, gap));

    /// A container's own padding: DIP between its bounds and its
    /// children, uniform on all four sides. Containers only, spacing's
    /// kinds exactly.
    public void SetInset(Widget w, Inset pad)
    {
        Records.Add(KayaWire.TxSetInset(w.Id, pad.Vertical));
        if (pad.Horizontal is double sides) Records.Add(KayaWire.TxSetInsetX(w.Id, sides));
    }

    /// A container's cross-axis child placement (the normalized default
    /// is Align.Start). Containers only; baseline is rows-only.
    public void SetAlign(Widget w, Align align) =>
        Records.Add(KayaWire.TxSetAlign(w.Id, (long)align));

    /// A row or column filled with a platform tint: kaya chooses the fill,
    /// the corner radius, the inset (unless SetInset set one) and the
    /// foreground of what sits inside (docs/tints-plan.md T2).
    public void SetFilled(Widget w, Tint tint) =>
        Records.Add(KayaWire.TxSetFilled(w.Id, (long)tint));

    /// A row or column's ground fading from `color`, clamped by the core for
    /// the appearance's text, into the platform's window ground
    /// (docs/styling-pass-plan.md Y2); Kaya.ImageDominant is the usual colour.
    /// A row or column filled with the app's own colour, kaya choosing the
    /// text colour on it (docs/looks-plan.md §3.2).
    public void SetFilledColor(Widget w, Color color)
    {
        Records.Add(KayaWire.TxSetFilled(w.Id, (long)KayaWire.TintColor));
        Records.Add(KayaWire.TxSetColor(w.Id, color.R, color.G, color.B, color.A));
    }

    public void SetFilledColor(Widget w, Signal s)
    {
        Records.Add(KayaWire.TxSetFilled(w.Id, (long)KayaWire.TintColor));
        Records.Add(KayaWire.TxBindColor(w.Id, s.Id));
    }

    public void SetGroundGradient(Widget w, Color color)
    {
        Records.Add(KayaWire.TxSetGround(w.Id, KayaWire.GroundGradient));
        Records.Add(KayaWire.TxSetColor(w.Id, color.R, color.G, color.B, color.A));
    }

    public void SetGroundGradient(Widget w, Signal s)
    {
        Records.Add(KayaWire.TxSetGround(w.Id, KayaWire.GroundGradient));
        Records.Add(KayaWire.TxBindColor(w.Id, s.Id));
    }

    /// A row or column covered by a picture (docs/styling-pass-plan.md Y3);
    /// text over it sits inside a container filled with Tint.Overlay.
    public void SetGroundImage(Widget w, byte[] bytes)
    {
        Records.Add(KayaWire.TxSetGround(w.Id, KayaWire.GroundImage));
        SetSource(w, bytes);
    }

    public void SetGroundImage(Widget w, Signal s)
    {
        Records.Add(KayaWire.TxSetGround(w.Id, KayaWire.GroundImage));
        BindSource(w, s);
    }

    /// An image's clip (docs/styling-pass-plan.md Y6).
    public void SetShape(Widget image, Shape shape) =>
        Records.Add(KayaWire.TxSetShape(image.Id, (long)shape));

    /// A label in a tint's standalone colour (docs/styling-pass-plan.md Y7).
    public void SetTint(Widget label, Tint tint) =>
        Records.Add(KayaWire.TxSetTint(label.Id, (long)tint));

    public void SetTint(Widget label, Signal s) =>
        Records.Add(KayaWire.TxBindTint(label.Id, s.Id));

    /// An activatable container's selected surface: the app's state,
    /// written where it wants it (docs/styling-pass-plan.md Y4).
    public void SetSelected(Widget w, bool on) =>
        Records.Add(KayaWire.TxSetSelected(w.Id, on));

    public void SetSelected(Widget w, Signal s) =>
        Records.Add(KayaWire.TxBindSelected(w.Id, s.Id));

    /// Takes a widget off the screen and out of the layout, its state kept:
    /// `When` controls existence, `hidden` controls space (DESIGN.md,
    /// Structural operators).
    public void SetHidden(Widget w, bool on) =>
        Records.Add(KayaWire.TxSetHidden(w.Id, on));

    public void SetHidden(Widget w, Signal s) =>
        Records.Add(KayaWire.TxBindHidden(w.Id, s.Id));

    /// This row or column takes a click as a whole (docs/styling-pass-plan.md
    /// Y4): a button to assistive technology, the platform's press, hover
    /// and selected surface. Declaring it and registering the handler are
    /// one act.
    public void OnActivate(Widget w, Action<Tx> handler)
    {
        Records.Add(KayaWire.TxSetActivatable(w.Id, true));
        App.OnActivate(w, handler);
    }

    /// The user picked this row or column (docs/styling-pass-plan.md Y4,
    /// AMENDED 2026-10-17); activatable in the same act. The app writes
    /// `selected` itself.
    public void OnSelect(Widget w, Action<Tx> handler)
    {
        Records.Add(KayaWire.TxSetActivatable(w.Id, true));
        App.OnSelect(w, handler);
    }

    /// A textarea one line tall at rest that grows with its text to `lines`
    /// lines, then scrolls (docs/grow-lines-plan.md).
    public void SetMaxLines(Widget w, int lines) =>
        Records.Add(KayaWire.TxSetMaxLines(w.Id, lines));

    /// A textarea that numbers its logical lines in a gutter beside the text
    /// (docs/code-surface-plan.md G1).
    public void SetLineNumbers(Widget w, bool on) =>
        Records.Add(KayaWire.TxSetLineNumbers(w.Id, on));

    /// A label, entry or textarea in the platform's own monospaced face, the
    /// family and never the size (docs/code-surface-plan.md M1).
    public void SetMonospaced(Widget w, bool on) =>
        Records.Add(KayaWire.TxSetMonospaced(w.Id, on));

    /// A label, entry or textarea in an installed family by name, the user's
    /// pick from App.OnFontFamilies; a family the platform does not have falls
    /// back to the role. Empty unsets it (docs/code-surface-plan.md M2).
    public void SetFamily(Widget w, string name) =>
        Records.Add(KayaWire.TxSetFamily(w.Id, name));

    /// A label, entry or textarea at that multiple of the size the platform
    /// gives it, 0.5 to 3 (docs/code-surface-plan.md S1).
    public void SetTextScale(Widget w, double scale) =>
        Records.Add(KayaWire.TxSetTextScale(w.Id, scale));

    /// Ask for the installed font families, answered once by
    /// App.OnFontFamilies (docs/code-surface-plan.md M3).
    public void ListFontFamilies() =>
        Records.Add(KayaWire.TxListFontFamilies());

    /// A label, entry or textarea at a face weight, the OpenType class 1 to
    /// 1000, on whatever family it resolves to; a weight the family lacks is
    /// matched and a missing bold synthesized (docs/font-picker-plan.md §2.3).
    public void SetFontWeight(Widget w, int weight) =>
        Records.Add(KayaWire.TxSetFontWeight(w.Id, weight));

    /// A label, entry or textarea slanted, synthesized where the family has
    /// no slanted face.
    public void SetFontItalic(Widget w, bool on) =>
        Records.Add(KayaWire.TxSetFontItalic(w.Id, on));

    /// A label, entry or textarea at a face width, 1 to 9 (5 normal).
    public void SetFontWidth(Widget w, int width) =>
        Records.Add(KayaWire.TxSetFontWidth(w.Id, width));

    /// Ask for one installed family's faces, answered once by
    /// App.OnFontFaces (docs/font-picker-plan.md §4.4).
    public void ListFontFaces(string family) =>
        Records.Add(KayaWire.TxListFontFaces(family));

    /// Ask the platform's font picker for a family and, with `faces`, a face,
    /// among monospaced families only with `codeOnly` (docs/font-picker-plan.md
    /// §4). Out of the file dialogs' one live slot; CANCEL IS null, onResult
    /// fires once and retires, and nothing is applied by kaya.
    public ulong ChooseFont(
        bool codeOnly = false,
        bool faces = false,
        FontChoice? initial = null,
        Action<Tx, FontChoice?>? onResult = null,
        ulong window = 0)
    {
        Alive();
        if (App.liveFileDialog != 0)
            throw new InvalidOperationException($"kaya: cannot show a font dialog while dialog {App.liveFileDialog} is live");
        ulong id = ++App.nextFileDialog;
        Records.Add(KayaWire.TxShowFontDialog(window, id, codeOnly ? 1u : 0u, faces ? 1u : 0u,
            (uint)(initial?.Weight ?? 0), initial?.Italic == true ? 1u : 0u, (uint)(initial?.Width ?? 0),
            initial?.Family ?? ""));
        if (onResult != null)
            App.fontDialogs[id] = onResult;
        App.liveFileDialog = id;
        RollbackActions.Add(() =>
        {
            App.fontDialogs.Remove(id);
            if (App.liveFileDialog == id) App.liveFileDialog = 0;
        });
        return id;
    }

    /// An image's bound in points: the picture scales down to fit, its shape
    /// kept, and never up (docs/photo-attach-plan.md §2).
    public void SetMaxWidth(Widget w, double points) =>
        Records.Add(KayaWire.TxSetMaxWidth(w.Id, points));

    public void SetMaxHeight(Widget w, double points) =>
        Records.Add(KayaWire.TxSetMaxHeight(w.Id, points));

    /// A scroll that keeps its end in view while its content grows
    /// (docs/follow-end-plan.md).
    public void SetFollowsEnd(Widget w, bool on) =>
        Records.Add(KayaWire.TxSetFollowsEnd(w.Id, on));

    /// A container's arrangement axis (the creation kind's own is the
    /// default — row horizontal, column vertical). Containers only; the
    /// widget stays addressable by its creation kind whatever this says
    /// (docs/adaptive-layout-plan.md D2).
    public void SetAxis(Widget w, Axis axis) =>
        Records.Add(KayaWire.TxSetAxis(w.Id, (long)axis));

    /// A widget's accessibility IDENTIFIER: a stable authored key that
    /// assistive tooling and UI automation address it by, and which is
    /// NEVER spoken. Universal — every kind carries one.
    public void SetA11yId(Widget w, string id) =>
        Records.Add(KayaWire.TxSetA11yId(w.Id, id));

    /// What an assistive client SPEAKS for a widget. Universal. Leave it
    /// unset to keep whatever the platform derives from the control's
    /// own content; setting it OVERRIDES that.
    public void SetA11yLabel(Widget w, string label) =>
        Records.Add(KayaWire.TxSetA11yLabel(w.Id, label));

    /// What ACTIVATING this widget does — the platforms' hint (Apple
    /// defines it as the result of performing an action; Android
    /// carries it as the click action's label). Write a VERB PHRASE.
    /// Activation kinds only; the root rejects it elsewhere.
    public void SetA11yHint(Widget w, string hint) =>
        Records.Add(KayaWire.TxSetA11yHint(w.Id, hint));

    /// The SIGNAL-SOURCED forms of the trio, spelled as BindText is: a
    /// spoken name that follows app state.
    public void SetA11yId(Widget w, Signal s) =>
        Records.Add(KayaWire.TxBindA11yId(w.Id, s.Id));

    public void SetA11yLabel(Widget w, Signal s) =>
        Records.Add(KayaWire.TxBindA11yLabel(w.Id, s.Id));

    public void SetA11yHint(Widget w, Signal s) =>
        Records.Add(KayaWire.TxBindA11yHint(w.Id, s.Id));

    /// A widget's HELP TEXT: one short sentence saying what the control
    /// is or does (docs/tooltip-plan.md T1). Universal. The platform
    /// picks the surface — a tooltip on the desktops, nothing visible on
    /// the iPhone — and hands the text to its assistive reader; an
    /// authored a11y hint wins the hint slot (T3).
    public void SetHelp(Widget w, string text) =>
        Records.Add(KayaWire.TxSetHelp(w.Id, text));

    public void SetHelp(Widget w, Signal s) =>
        Records.Add(KayaWire.TxBindHelp(w.Id, s.Id));

    /// The PROMPT a text field shows while it is empty
    /// (docs/search-plan.md S3): the platform's own placeholder, never
    /// part of the text and never emitted. Entry, textarea and search
    /// only, checked at the root.
    public void SetPlaceholder(Widget w, string text) =>
        Records.Add(KayaWire.TxSetPlaceholder(w.Id, text));

    public void SetPlaceholder(Widget w, Signal s) =>
        Records.Add(KayaWire.TxBindPlaceholder(w.Id, s.Id));

    /// What an entry or secure field holds, so the platform's password
    /// manager, one-time-code autofill and keyboard can act on it
    /// (docs/autofill-plan.md A1).
    public void SetContentType(Widget w, ContentType contentType) =>
        Records.Add(KayaWire.TxSetContentType(w.Id, (long)contentType));

    /// Whether a secure field shows its text (docs/reveal-plan.md V1).
    /// The write never echoes as a toggle.
    public void SetRevealed(Widget w, bool on) =>
        Records.Add(KayaWire.TxSetRevealed(w.Id, on));

    /// Gives a secure field its own show/hide toggle; each flip reaches
    /// KayaApp.OnToggle (docs/reveal-plan.md V1, V2).
    public void SetRevealable(Widget w) =>
        Records.Add(KayaWire.TxSetRevealable(w.Id, true));

    /// An image, video view or canvas bleeds to the window's edge
    /// (docs/safe-area-plan.md A3); live zone only (A16).
    public void SetBleed(Widget w) =>
        Records.Add(KayaWire.TxSetBleed(w.Id, true));

    /// An expander's second header line (docs/expander-plan.md K3);
    /// empty draws none.
    public void SetSummary(Widget w, string text) =>
        Records.Add(KayaWire.TxSetSummary(w.Id, text));

    public void SetSummary(Widget w, Signal s) =>
        Records.Add(KayaWire.TxBindSummary(w.Id, s.Id));

    /// Whether an expander's body shows (docs/expander-plan.md K4). The
    /// write never echoes; the user's own activation of the header reaches
    /// KayaApp.OnToggle.
    public void SetExpanded(Widget w, bool on) =>
        Records.Add(KayaWire.TxSetExpanded(w.Id, on));

    public void SetExpanded(Widget w, Signal s) =>
        Records.Add(KayaWire.TxBindExpanded(w.Id, s.Id));

    /// The DESTINATION a Role.Link label opens (docs/tasks-s2-plan.md
    /// T3): the platform's own opener takes it and nothing is emitted.
    public void SetHref(Widget w, string url) =>
        Records.Add(KayaWire.TxSetHref(w.Id, url));

    public void SetHref(Widget w, Signal s) =>
        Records.Add(KayaWire.TxBindHref(w.Id, s.Id));

    /// A widget's SEMANTIC EMPHASIS (Role): what it means, never how it
    /// looks. Destructive, Prominent and Plain are button emphasis, Heading
    /// and Caption are label hierarchy, and the root refuses a role on a kind
    /// it does not fit.
    public void SetRole(Widget w, Role role) =>
        Records.Add(KayaWire.TxSetRole(w.Id, (long)role));

    /// An icon-only button: the platform's glyph in place of the title, which
    /// stays its accessible name (docs/composer-plan.md §2).
    public void SetSymbol(Widget w, Symbol symbol) =>
        Records.Add(KayaWire.TxSetSymbol(w.Id, (long)symbol));

    /// A symbol button draws its title beside the glyph rather than in its
    /// place (docs/composer-plan.md §2).
    public void SetTitled(Widget w, bool on) =>
        Records.Add(KayaWire.TxSetTitled(w.Id, on));

    public void BindChecked(Widget w, Signal s) =>
        Records.Add(KayaWire.TxBindChecked(w.Id, s.Id));

    /// Point the widget at encoded image bytes: one registration copy
    /// into core-owned memory, so the caller's array is free to drop the
    /// moment this returns.
    public void SetSource(Widget w, byte[] source) =>
        Records.Add(KayaWire.TxSetSource(w.Id, Kaya.RegisterBlob(source)));

    public void BindSource(Widget w, Signal s) =>
        Records.Add(KayaWire.TxBindSource(w.Id, s.Id));

    public void AddChild(Widget parent, Widget child) =>
        Records.Add(KayaWire.TxAddChild(parent.Id, child.Id));

    /// Declare more children into a container built earlier, typically from
    /// a handler: everything the body declares joins it after its existing
    /// children (docs/media-player-plan.md M16 (28)).
    public void Within(Widget container, Action body) =>
        Within<object?>(container, () => { body(); return null; });

    public T Within<T>(Widget container, Func<T> body)
    {
        App.Parents.Add(container.Id);
        try { return body(); }
        finally { App.Parents.RemoveAt(App.Parents.Count - 1); }
    }

    /// Drop the widget's owned content — a one-shot command riding this
    /// transaction, so the insert and the clear beside it commit together
    /// or not at all. A clear arrives back as a text change with empty
    /// text.
    public void Clear(Widget w) =>
        Records.Add(KayaWire.TxWidgetCommand(w.Id, KayaWire.CommandClear));

    /// Give the widget keyboard focus — a one-shot command riding the
    /// transaction like Clear.
    public void Focus(Widget w) =>
        Records.Add(KayaWire.TxWidgetCommand(w.Id, KayaWire.CommandFocus));

    /// Focus a text field and open the platform's emoji picker on it
    /// (docs/emoji-picker-plan.md); a chosen emoji arrives as its text change.
    public void ShowEmojiPicker(Widget w) =>
        Records.Add(KayaWire.TxWidgetCommand(w.Id, KayaWire.CommandEmojiPicker));

    /// DECLARE the decorated ranges of a textarea, replacing whatever was
    /// declared before; an empty set is the clear (docs/ranges-plan.md §3).
    /// APP-OWNED AND NEVER TRACKED: the first edit of any kind — a
    /// keystroke, a SetText, a native undo — drops the set with nothing
    /// said, and nothing in kaya adjusts a range across an edit.
    public void HighlightRanges(Widget w, IEnumerable<TextRange> ranges)
    {
        if (ranges == null)
            throw new ArgumentNullException(
                nameof(ranges),
                "kaya: HighlightRanges takes the set to declare — an empty one is the clear");
        // The offsets ride as one flat Values list read in pairs, start
        // then end, with the count beside it (wire.rs,
        // TX_HIGHLIGHT_RANGES).
        var flat = new List<object>();
        foreach (TextRange r in ranges)
        {
            flat.Add((long)r.Start);
            flat.Add((long)r.Stop);
        }
        Records.Add(KayaWire.TxHighlightRanges(w.Id, (uint)(flat.Count / 2), flat.ToArray()));
    }

    /// Put the textarea's selection at one range (an empty range is a
    /// caret). Same offsets and same validation as HighlightRanges.
    /// REFUSED WHILE THE USER IS COMPOSING through an input method, in
    /// every backend (docs/ranges-plan.md D4): a no-op and not an
    /// exception, since composition state is on no kaya channel. Ask
    /// again after the next change notification.
    public void SelectRange(Widget w, TextRange range) =>
        Records.Add(KayaWire.TxSelectRange(w.Id, range.Start, range.Stop));

    /// Scroll the textarea so a range is inside the viewport. A pure
    /// effect: it moves no state, leaves the selection alone, and undo
    /// does not put the scroll position back. How much context lands
    /// around it is the platform's; kaya fixes containment.
    public void RevealRange(Widget w, TextRange range) =>
        Records.Add(KayaWire.TxRevealRange(w.Id, range.Start, range.Stop));

    /// Scroll the For mounted in `w` so the row keyed `key` tops the
    /// viewport, clamped at the end (docs/scroll-to-plan.md). A pure
    /// effect; a key the collection does not hold scrolls nothing.
    public void ScrollToRow(Widget w, object key) =>
        Records.Add(KayaWire.TxScrollToRow(w.Id, key));

    /// Replace a `rich` textarea's whole document: it echoes nothing
    /// and, like SetText, spends the native undo history
    /// (docs/undo-plan.md D7).
    public void SetDocument(Widget w, Document document)
    {
        App.SeedDocument(w.Id, document);
        var flat = new List<object>();
        foreach (TextRun run in document.Runs)
        {
            flat.Add((long)run.Range.Start);
            flat.Add((long)run.Range.Stop);
            flat.Add(run.Name);
            flat.Add(run.Value);
        }
        Records.Add(KayaWire.TxSetRichText(
            w.Id, (uint)document.Runs.Count, flat.ToArray(), document.Text));
    }

    /// One edit into a `rich` textarea: it echoes nothing, never resets
    /// undo, and is held rather than refused mid-composition
    /// (docs/rich-text-plan.md R5). The app's own Document takes it
    /// HERE, while the widget and the core's mirror take it when the
    /// composition ends (docs/rich-text-plan.md §7).
    public void ApplyEdit(Widget w, Edit edit)
    {
        App.AbsorbEdit(w.Id, edit.Range, edit.Inserted, edit.Marks);
        var flat = new List<object>();
        foreach (TextRun run in edit.Runs)
        {
            flat.Add((long)run.Range.Start);
            flat.Add((long)run.Range.Stop);
            flat.Add(run.Name);
            flat.Add(run.Value);
        }
        Records.Add(KayaWire.TxApplyEdit(w.Id, edit.Range.Start, edit.Range.Stop,
            (uint)edit.Runs.Count, flat.ToArray(), edit.Inserted));
    }

    /// Format the widget's CURRENT SELECTION through its own act — what
    /// a toolbar button sends; the widget answers through
    /// KayaApp.OnFormat (docs/rich-text-plan.md R1). Over a collapsed
    /// selection the attribute is armed for the next keystroke instead.
    /// `value` is the URL for link, a BlockKind's spelling for block;
    /// a flag attribute takes the bool overload.
    public void Format(Widget w, string name, string value) =>
        Records.Add(KayaWire.TxFormatText(w.Id, 0, 0, 0, 0, new object[] { name, value }));

    /// A flag attribute over the selection, on or off.
    public void Format(Widget w, string name, bool on) =>
        Format(w, name, MarkValue.Of(on));

    /// The named acts (the review page's ruling 1 — docs/rich-text-plan.md
    /// §18): each is Format with its name, over the widget's own selection;
    /// removal stays Unformat, the block kinds stay SetBlock.
    public void Bold(Widget w) => Format(w, "bold", "true");

    public void Italic(Widget w) => Format(w, "italic", "true");

    public void Underline(Widget w) => Format(w, "underline", "true");

    public void Strike(Widget w) => Format(w, "strike", "true");

    public void Code(Widget w) => Format(w, "code", "true");

    public void Link(Widget w, string url) => Format(w, "link", url);

    /// Take an attribute off the widget's current selection.
    public void Unformat(Widget w, string name) =>
        Records.Add(KayaWire.TxFormatText(w.Id, 1, 0, 0, 0, new object[] { name, "" }));

    /// One attribute over a BYTE RANGE of the document, the selection
    /// left where it is: a document write, echoed by nothing, legal on a
    /// rich label (docs/rich-text-plan.md §17). A paragraph attribute covers
    /// the range's whole paragraphs, and its absence (body, none, 0, start)
    /// removes (docs/rich-document-plan.md §11).
    public void FormatRange(Widget w, TextRange range, string name, string value)
    {
        // A silent document write moves the fold, as ApplyEdit does
        // (docs/rich-text-plan.md §17).
        TextRange at = App.RangedActBounds(w.Id, range, name);
        value = RichAttrs.Canonical(name, value);
        string? mark = RichAttrs.IsAbsence(name, value) ? null : value;
        App.AbsorbFormat(w.Id, new Format(at, name, mark));
        Records.Add(KayaWire.TxFormatText(
            w.Id, mark == null ? 1u : 0u, 1, at.Start, at.Stop,
            new object[] { name, mark ?? "" }));
    }

    /// A flag attribute over a byte range, on or off.
    public void FormatRange(Widget w, TextRange range, string name, bool on) =>
        FormatRange(w, range, name, MarkValue.Of(on));

    /// FormatRange's removal.
    public void UnformatRange(Widget w, TextRange range, string name)
    {
        TextRange at = App.RangedActBounds(w.Id, range, name);
        App.AbsorbFormat(w.Id, new Format(at, name, null));
        Records.Add(KayaWire.TxFormatText(
            w.Id, 1, 1, at.Start, at.Stop, new object[] { name, "" }));
    }

    /// Make the selection's paragraphs `kind`; BlockKind.Body clears.
    public void SetBlock(Widget w, BlockKind kind) => Format(w, "block", kind.Name());

    /// Make the selection's paragraphs list items of `kind` (a heading or a
    /// code block becomes body); ListKind.None ends the list. The core
    /// answers through KayaApp.OnFormat (docs/rich-document-plan.md §6, §11).
    public void SetList(Widget w, ListKind kind) => Format(w, "list", kind.Name());

    /// One level deeper for each of the selection's paragraphs, to 8.
    public void Indent(Widget w) => Format(w, "indent", "+1");

    /// One level shallower for each of the selection's paragraphs.
    public void Outdent(Widget w) => Format(w, "indent", "-1");

    public void SetParagraphAlign(Widget w, ParagraphAlign align) =>
        Format(w, "align", align.Name());

    /// Check or uncheck the selection's checklist items.
    public void CheckItems(Widget w, bool on)
    {
        if (on) Format(w, "checked", MarkValue.Flag);
        else Unformat(w, "checked");
    }

    /// The selection's text in `#RRGGBB` as it reads on a light page;
    /// automatic ink is Unformat of "color" (RD4).
    public void Color(Widget w, string rgb) => Format(w, "color", rgb.ToUpperInvariant());

    /// The selection highlighted in `color`; removal is Unformat of
    /// "highlight", as automatic ink is of "color" (docs/highlight-plan.md H7).
    public void Highlight(Widget w, HighlightColor color) => Format(w, "highlight", color.Name());

    /// Present the platform's own colour picker over the selection; each
    /// colour the user commits arrives as a "color" act through
    /// KayaApp.OnFormat (docs/rich-document-plan.md §5).
    public void PickTextColor(Widget w) =>
        Records.Add(KayaWire.TxWidgetCommand(w.Id, KayaWire.CommandTextColor));

    /// What an `ownUndo` textarea's app answers for Edit>Undo: true
    /// enables the item and routes its activation here
    /// (docs/rich-text-plan.md R6, §14).
    public void CanUndo(Widget w, bool can) =>
        Records.Add(KayaWire.TxSetCanUndo(w.Id, can));

    /// The same for Edit>Redo.
    public void CanRedo(Widget w, bool can) =>
        Records.Add(KayaWire.TxSetCanRedo(w.Id, can));

    // --- Construction sugar: everything lowers eagerly to the same
    // records — children first, then the container, then the AddChilds.

    /// `role:` is this button's semantic emphasis (Role.Destructive,
    /// Role.Prominent). It changes nothing about what pressing the
    /// button does.
    public Widget Button(string? text = null, Action<Tx>? onClick = null, double? grow = null,
        Role? role = null, Symbol? symbol = null, bool titled = false)
    {
        var w = Widget(KayaWire.KindButton);
        if (text != null) SetText(w, text);
        if (onClick != null) App.OnClick(w, onClick);
        if (grow is double g) SetGrow(w, g);
        if (role is Role r) SetRole(w, r);
        if (symbol is Symbol sym) SetSymbol(w, sym);
        if (titled) SetTitled(w, true);
        return w;
    }

    public Widget Entry(Action<Tx, string>? onChange = null, double? grow = null,
        ContentType? contentType = null, Action<Tx, string>? onSubmit = null)
    {
        var w = Widget(KayaWire.KindEntry);
        if (onChange != null) App.OnChange(w, onChange);
        if (onSubmit != null) App.OnSubmitted(w, onSubmit);
        if (grow is double g) SetGrow(w, g);
        if (contentType is ContentType c) SetContentType(w, c);
        return w;
    }

    /// A multi-line text editor: the entry's uncontrolled contract
    /// over the platform's real multi-line editor. `rich: true` makes it
    /// carry attribute runs — SetDocument, ApplyEdit, KayaApp.OnEdit
    /// (docs/rich-text-plan.md R1). `ownUndo: true` turns the platform's
    /// own undo stack off on this widget and routes Edit>Undo to the
    /// app's Undo item (docs/rich-text-plan.md R6, §14). `submits: true`
    /// sends on Return — KayaApp.OnSubmitted — and Shift+Return inserts
    /// the newline (docs/submit-plan.md S2).
    public Widget Textarea(Action<Tx, string>? onChange = null, double? grow = null,
        bool rich = false, bool ownUndo = false, bool submits = false,
        Action<Tx, string>? onSubmit = null)
    {
        var w = Widget(KayaWire.KindTextarea);
        if (onChange != null) App.OnChange(w, onChange);
        if (onSubmit != null) App.OnSubmitted(w, onSubmit);
        if (grow is double g) SetGrow(w, g);
        if (rich)
        {
            App.MirrorRich(w.Id, plainTexts.GetValueOrDefault(w.Id, ""));
            Records.Add(KayaWire.TxSetRich(w.Id, true));
        }
        if (ownUndo) Records.Add(KayaWire.TxSetOwnUndo(w.Id, true));
        if (submits) Records.Add(KayaWire.TxSetSubmits(w.Id, true));
        return w;
    }

    /// A search field: the entry's uncontrolled contract under the
    /// platform's search chrome, filtering on every keystroke
    /// (docs/search-plan.md). The clear affordance arrives at onChange
    /// with "".
    public Widget Search(Action<Tx, string>? onChange = null, double? grow = null,
        Action<Tx, string>? onSubmit = null)
    {
        var w = Widget(KayaWire.KindSearch);
        if (onChange != null) App.OnChange(w, onChange);
        if (onSubmit != null) App.OnSubmitted(w, onSubmit);
        if (grow is double g) SetGrow(w, g);
        return w;
    }

    /// A secure field: the entry's contract with the platform masking
    /// what is typed (docs/secure-entry-plan.md). onChange and onSubmit
    /// receive the real text; `revealed` shows it, and `revealable: true`
    /// gives the field its own show/hide toggle, whose flips reach
    /// onToggle (docs/reveal-plan.md V1, V2).
    public Widget SecureField(Action<Tx, string>? onChange = null, double? grow = null,
        ContentType? contentType = null, Action<Tx, string>? onSubmit = null,
        bool? revealed = null, bool revealable = false, Action<Tx, bool>? onToggle = null)
    {
        var w = Widget(KayaWire.KindSecureField);
        if (onChange != null) App.OnChange(w, onChange);
        if (onSubmit != null) App.OnSubmitted(w, onSubmit);
        if (onToggle != null) App.OnToggle(w, onToggle);
        if (grow is double g) SetGrow(w, g);
        if (contentType is ContentType c) SetContentType(w, c);
        if (revealed is bool on) SetRevealed(w, on);
        if (revealable) SetRevealable(w);
        return w;
    }

    /// `role:` is this label's place in the text hierarchy
    /// (Role.Heading) — the platform's heading text style AND the
    /// accessibility heading trait, which is why it is a role and not a
    /// font size. `rich: true` draws the label's attribute runs over the
    /// role's own font, read-only (docs/rich-text-plan.md R8, §15).
    public Widget Label(string? text = null, Signal? bind = null, double? grow = null,
        Role? role = null, bool rich = false, Tint? tint = null)
    {
        var w = Widget(KayaWire.KindLabel);
        if (text != null) SetText(w, text);
        if (bind is Signal s) BindText(w, s);
        if (grow is double g) SetGrow(w, g);
        if (role is Role r) SetRole(w, r);
        if (rich)
        {
            App.MirrorRich(w.Id, plainTexts.GetValueOrDefault(w.Id, ""));
            Records.Add(KayaWire.TxSetRich(w.Id, true));
        }
        if (tint is Tint t) SetTint(w, t);
        return w;
    }

    /// A label wearing the heading role, in one word (the h1 tradition):
    /// the platform's heading text style AND the accessibility heading
    /// trait, and on a grouped screen the section-header seat.
    public Widget Heading(string? text = null, Signal? bind = null, double? grow = null) =>
        Label(text, bind, grow, Role.Heading);

    /// A label wearing the caption role: the platform's footnote tier
    /// under the content it explains, and on a grouped screen the
    /// section-footer seat. The heading's counterpart.
    public Widget Caption(string? text = null, Signal? bind = null, double? grow = null) =>
        Label(text, bind, grow, Role.Caption);

    /// A progress bar: display-only, like Label and Image. value is
    /// the determinate fraction (0..=1); indeterminate: true switches
    /// to the platform's activity mode.
    public Widget Progress(double value = 0.0, bool? indeterminate = null, double? grow = null)
    {
        var w = Widget(KayaWire.KindProgress);
        Records.Add(KayaWire.TxSetValue(w.Id, value));
        if (indeterminate is { } i) Records.Add(KayaWire.TxSetIndeterminate(w.Id, i));
        if (grow is double g) SetGrow(w, g);
        return w;
    }

    /// A drawing surface. `viewbox` is the coordinate system the ops are
    /// written in AND the canvas's natural size in points, which is what
    /// keeps one op stream identical on five platforms
    /// (docs/canvas-plan.md §3.2). Declare what it draws with Draw;
    /// until then it is present and empty.
    public Widget Canvas(Viewbox viewbox, double? grow = null)
    {
        var w = Widget(KayaWire.KindCanvas);
        // The viewbox rides the DRAWING on the wire, not a prop, so a
        // canvas with no declaration yet has nothing to be inconsistent
        // about; the guest side remembers it so a redraw in a later
        // handler does not repeat it.
        App.CanvasViewboxes[w.Id] = viewbox;
        // A canvas is declared at its viewbox, empty, so its natural size is the viewbox before any drawing (docs/traps.md, a redraw canvas's natural size).
        Draw(w, _ => { });
        if (grow is double g) SetGrow(w, g);
        return w;
    }

    /// WHAT THIS CANVAS DOES WITH A TRACK THAT IS NOT ITS VIEWBOX
    /// (docs/canvas-plan.md §3.2.1) — behind Widget.Fixed, Widget.OnDraw
    /// and Widget.OnTick, which is where a guest declares it.
    internal void SizePolicy(Widget w, uint policy) =>
        Records.Add(KayaWire.TxSetSizePolicy(w.Id, policy));

    /// DECLARE the whole drawing on a canvas, replacing whatever was
    /// declared before. The lambda reads as immediate-mode drawing and
    /// records: one atomic record is submitted when it returns.
    public void Draw(Widget w, Action<Draw> body)
    {
        if (!App.CanvasViewboxes.TryGetValue(w.Id, out var viewbox))
        {
            throw new InvalidOperationException(
                "kaya: Draw on a widget that is not a canvas this app declared — a "
                + "drawing is a declaration against the canvas it draws on "
                + "(docs/canvas-plan.md §2.1)");
        }
        var d = new Draw(viewbox);
        body(d);
        Records.Add(KayaWire.TxSetDrawing(w.Id, viewbox.W, viewbox.H,
            (uint)d.Ops.Count, 0, d.Ops.ToArray()));
    }

    /// Re-declare ONE stamped copy's drawing: `n` is the canvas template
    /// node and `keys` that copy's key path, outermost first. An empty
    /// path re-declares the drawing every copy is born with, which is
    /// what Tpl.Canvas spells at declaration time
    /// (docs/canvas-plan.md §3.1).
    public void Draw(Node n, IReadOnlyList<object> keys, Viewbox viewbox,
        Action<Draw> body)
    {
        var d = new Draw(viewbox);
        body(d);
        var values = new object[keys.Count + d.Ops.Count];
        for (int i = 0; i < keys.Count; i++) values[i] = keys[i];
        for (int i = 0; i < d.Ops.Count; i++) values[keys.Count + i] = d.Ops[i];
        Records.Add(KayaWire.TxSetDrawing(n.Id, viewbox.W, viewbox.H,
            (uint)d.Ops.Count, (uint)keys.Count, values));
    }

    /// A slider over min..max at value, with its change handler
    /// co-located. `bind` takes a float Signal for the position instead
    /// of a constant; property writes never echo an occurrence, so a
    /// handler's own writes cannot loop back at it.
    public Widget Slider(double min = 0.0, double max = 1.0, double value = 0.0,
        double? step = null, double? tickSpacing = null,
        Action<Tx, double>? onChange = null, Action<Tx, double>? onCommit = null,
        double? grow = null, Signal? bind = null, Axis? axis = null)
    {
        var w = Widget(KayaWire.KindSlider);
        Records.Add(KayaWire.TxSetMin(w.Id, min));
        Records.Add(KayaWire.TxSetMax(w.Id, max));
        if (step is double st) Records.Add(KayaWire.TxSetStep(w.Id, st));
        if (tickSpacing is double ts) Records.Add(KayaWire.TxSetTickSpacing(w.Id, ts));
        if (bind is Signal s) Records.Add(KayaWire.TxBindValue(w.Id, s.Id));
        else Records.Add(KayaWire.TxSetValue(w.Id, value));
        if (axis is Axis a) SetAxis(w, a);
        if (onChange != null) App.OnValueChanged(w, onChange);
        if (onCommit != null) App.OnValueCommitted(w, onCommit);
        if (grow is double g) SetGrow(w, g);
        return w;
    }

    /// A range over min..max with its thumbs at low and high
    /// (docs/range-plan.md): moves go to onChange, each gesture's settled
    /// pair to onCommit, both values each time. `bindLow`/`bindHigh` take
    /// float Signals for the thumbs instead of constants; writes never echo.
    public Widget Range(double min = 0.0, double max = 1.0, double low = 0.0,
        double high = 1.0, double? step = null, double? tickSpacing = null,
        double? minGap = null, string? lowLabel = null, string? highLabel = null,
        Action<Tx, double, double>? onChange = null,
        Action<Tx, double, double>? onCommit = null,
        double? grow = null, Signal? bindLow = null, Signal? bindHigh = null)
    {
        var w = Widget(KayaWire.KindRange);
        Records.Add(KayaWire.TxSetMin(w.Id, min));
        Records.Add(KayaWire.TxSetMax(w.Id, max));
        if (step is double st) Records.Add(KayaWire.TxSetStep(w.Id, st));
        if (tickSpacing is double ts) Records.Add(KayaWire.TxSetTickSpacing(w.Id, ts));
        if (minGap is double gap) Records.Add(KayaWire.TxSetMinGap(w.Id, gap));
        if (lowLabel is string ll) Records.Add(KayaWire.TxSetLowLabel(w.Id, ll));
        if (highLabel is string hl) Records.Add(KayaWire.TxSetHighLabel(w.Id, hl));
        if (bindLow is Signal sl) Records.Add(KayaWire.TxBindLow(w.Id, sl.Id));
        else Records.Add(KayaWire.TxSetLow(w.Id, low));
        if (bindHigh is Signal sh) Records.Add(KayaWire.TxBindHigh(w.Id, sh.Id));
        else Records.Add(KayaWire.TxSetHigh(w.Id, high));
        if (onChange != null) App.OnRangeChanged(w, onChange);
        if (onCommit != null) App.OnRangeCommitted(w, onCommit);
        if (grow is double g) SetGrow(w, g);
        return w;
    }

    /// A media player (docs/media-plan.md §2): an object with no place in
    /// the layout, shown by a video view or, shown by none, audio. Its
    /// settings are written once here; the Set* calls rewrite them. A
    /// sidecar caption file is `captions` with its BCP 47 `captionsLanguage`.
    public Player Player(MediaSource? source = null, double? speed = null,
        double? volume = null, bool? muted = null, bool? loop = null,
        MediaSource? captions = null, string captionsLanguage = "und")
    {
        var p = App.NextPlayer();
        Records.Add(KayaWire.TxCreatePlayer(p.Id));
        if (speed is double s) SetSpeed(p, s);
        if (volume is double v) SetVolume(p, v);
        if (muted is bool m) SetMuted(p, m);
        if (loop is bool l) SetLoop(p, l);
        if (captions is MediaSource c) SetCaptions(p, c, captionsLanguage);
        if (source is MediaSource src) SetSource(p, src);
        return p;
    }

    void PlayerProp(Player p, uint prop, object value) =>
        Records.Add(KayaWire.TxSetPlayerProp(p.Id, prop, value));

    /// Load `source`, replacing what the player held; it reads loading
    /// until the platform answers.
    public void SetSource(Player p, MediaSource source) =>
        PlayerProp(p, KayaWire.PpropSource, source.Value);

    /// Unload, back to idle.
    public void ClearPlayer(Player p) => PlayerProp(p, KayaWire.PpropSource, "");

    public void SetSpeed(Player p, double rate) => PlayerProp(p, KayaWire.PpropSpeed, rate);

    /// 0..1, relative to the system volume.
    public void SetVolume(Player p, double volume) =>
        PlayerProp(p, KayaWire.PpropVolume, volume);

    public void SetMuted(Player p, bool on) => PlayerProp(p, KayaWire.PpropMuted, on);

    public void SetLoop(Player p, bool on) => PlayerProp(p, KayaWire.PpropLoop, on);

    /// A sidecar WebVTT file (an asset, a picked file or an http(s) URL),
    /// `language` its BCP 47 tag: kaya parses it and draws its cues, listed
    /// as the last caption track (docs/media-plan.md §3).
    public void SetCaptions(Player p, MediaSource source, string language)
    {
        PlayerProp(p, KayaWire.PpropCaptionsLanguage, language);
        PlayerProp(p, KayaWire.PpropCaptions, source.Value);
    }

    /// No sidecar captions.
    public void ClearCaptions(Player p) => PlayerProp(p, KayaWire.PpropCaptions, "");

    /// Play; from the start when the player had ended.
    public void Play(Player p) =>
        Records.Add(KayaWire.TxPlayerCommand(p.Id, KayaWire.PlayerCommandPlay, 0));

    public void Pause(Player p) =>
        Records.Add(KayaWire.TxPlayerCommand(p.Id, KayaWire.PlayerCommandPause, 0));

    /// To `ms` from the start; OnSeekCompleted hears where it landed.
    public void Seek(Player p, ulong ms) =>
        Records.Add(KayaWire.TxPlayerCommand(p.Id, KayaWire.PlayerCommandSeek, ms));

    public void ReleasePlayer(Player p) => Records.Add(KayaWire.TxReleasePlayer(p.Id));

    /// A capture (docs/capture-plan.md §2): at most one camera and one
    /// microphone, by ids from App.CaptureDevices, with no place in the
    /// layout. `size` and `frameRate` are wishes the platform meets with its
    /// nearest format. Preview it with Video(capture); StartCapture it once
    /// its devices are set.
    public Capture Capture(string? camera = null, string? microphone = null,
        (double Width, double Height)? size = null, double? frameRate = null, bool? muted = null)
    {
        var c = App.NextCapture();
        Records.Add(KayaWire.TxCreateCapture(c.Id));
        if (camera != null) SetCamera(c, camera);
        if (microphone != null) SetMicrophone(c, microphone);
        if (size is var (w, h)) SetCaptureSize(c, w, h);
        if (frameRate is double r) SetFrameRate(c, r);
        if (muted is bool m) SetMuted(c, m);
        return c;
    }

    void CaptureProp(Capture c, uint prop, object value) =>
        Records.Add(KayaWire.TxSetCaptureProp(c.Id, prop, value));

    /// The camera, by a device's id; null closes it and puts its indicator
    /// out.
    public void SetCamera(Capture c, string? device) =>
        CaptureProp(c, KayaWire.CpropCamera, device ?? "");

    /// The microphone, as SetCamera.
    public void SetMicrophone(Capture c, string? device) =>
        CaptureProp(c, KayaWire.CpropMicrophone, device ?? "");

    /// The picture size wished for, met by the platform's nearest format.
    public void SetCaptureSize(Capture c, double width, double height)
    {
        CaptureProp(c, KayaWire.CpropWidth, width);
        CaptureProp(c, KayaWire.CpropHeight, height);
    }

    public void SetFrameRate(Capture c, double rate) => CaptureProp(c, KayaWire.CpropFrameRate, rate);

    /// The microphone stays open and delivers silence, as a call's mute.
    public void SetMuted(Capture c, bool on) => CaptureProp(c, KayaWire.CpropMuted, on);

    /// Open the devices, asking for each kind's permission still at prompt;
    /// the answer is the capture's own state.
    public void StartCapture(Capture c) =>
        Records.Add(KayaWire.TxCaptureCommand(c.Id, KayaWire.CaptureCommandStart));

    public void StopCapture(Capture c) =>
        Records.Add(KayaWire.TxCaptureCommand(c.Id, KayaWire.CaptureCommandStop));

    /// Stop and forget a capture; its callbacks are dropped with it once
    /// this transaction commits.
    public void ReleaseCapture(Capture c)
    {
        Records.Add(KayaWire.TxReleaseCapture(c.Id));
        CommitActions.Add(() => Kaya.DropCaptureSinks(c.Id));
    }

    /// Ask for a kind's permission before any capture starts; the answer
    /// arrives through App.OnPermission.
    public void RequestPermission(CaptureKind kind) =>
        Records.Add(KayaWire.TxRequestPermission((uint)kind));

    /// List the cameras and microphones now and whenever one comes or goes
    /// (App.OnCaptureDevices); false stops.
    public void WatchCaptureDevices(bool on) =>
        Records.Add(KayaWire.TxWatchCaptureDevices(on ? 1u : 0u));

    /// A media reader on `source` (docs/media-plan.md §8 ruling 4): frames
    /// and peaks without a player.
    public Reader Reader(MediaSource source)
    {
        var reader = App.NextReader();
        Records.Add(KayaWire.TxOpenReader(reader.Id, source.Value));
        return reader;
    }

    Read Register(Read read, KayaApp.ReadHandlers handlers)
    {
        App.readHandlers[read.Id] = handlers;
        RollbackActions.Add(() => App.readHandlers.Remove(read.Id));
        return read;
    }

    /// One picture per time in `timesMs`, each heard by `onFrame` in the
    /// platform's order and the read's end by `onDone`. maxWidth x
    /// maxHeight bounds the picture, aspect kept, 0 for no bound on that
    /// axis. One read in flight per reader.
    public Read ReadFrames(Reader reader, IReadOnlyList<ulong> timesMs, uint maxWidth = 0,
        uint maxHeight = 0, FrameAccuracy accuracy = FrameAccuracy.Exact,
        Action<Tx, Frame>? onFrame = null, Action<Tx, ReadOutcome>? onDone = null)
    {
        Alive();
        var read = App.NextRead(reader);
        ulong first = App.NextImages(timesMs.Count);
        var times = new object[timesMs.Count];
        for (int i = 0; i < times.Length; i++) times[i] = (long)timesMs[i];
        Records.Add(KayaWire.TxReadFrames(reader.Id, read.Id, first, (uint)accuracy, maxWidth,
            maxHeight, times));
        return Register(read, new(OnFrame: onFrame, OnDone: onDone));
    }

    /// The first audio track's peaks, a min/max pair per channel per
    /// `samplesPerPair` frames: `onProgress` hears how far it has decoded
    /// in ms of the total, `onPeaks` the answer, `onDone` the end.
    public Read ReadPeaks(Reader reader, uint samplesPerPair,
        Action<Tx, ulong, ulong>? onProgress = null, Action<Tx, Peaks>? onPeaks = null,
        Action<Tx, ReadOutcome>? onDone = null)
    {
        Alive();
        var read = App.NextRead(reader);
        Records.Add(KayaWire.TxReadPeaks(reader.Id, read.Id, samplesPerPair));
        return Register(read, new(OnProgress: onProgress, OnPeaks: onPeaks, OnDone: onDone));
    }

    /// Stop a read: its onDone hears it cancelled, and nothing else of it
    /// is heard.
    public void CancelRead(Reader reader, Read read)
    {
        Records.Add(KayaWire.TxCancelRead(reader.Id, read.Id));
        App.Abandon(read.Id);
    }

    /// Forget a reader, cancelling its read in flight the same way. The
    /// images it answered with stay the app's.
    public void CloseReader(Reader reader)
    {
        Records.Add(KayaWire.TxCloseReader(reader.Id));
        if (App.ReadInFlight(reader) is ulong read) App.Abandon(read);
    }

    /// An image decoded by kaya from a PNG or JPEG asset or picked file:
    /// `onLoaded` hears its size, `onFailed` why it did not decode. A
    /// drawing may name it in the same transaction.
    public Image LoadImage(MediaSource source, Action<Tx, uint, uint>? onLoaded = null,
        Action<Tx, MediaFailure, string>? onFailed = null)
    {
        var image = new Image(App.NextImages(1));
        Records.Add(KayaWire.TxLoadImage(image.Id, source.Value));
        App.imageLoads[image.Id] = (onLoaded, onFailed);
        RollbackActions.Add(() => App.imageLoads.Remove(image.Id));
        return image;
    }

    public void ReleaseImage(Image image) => Records.Add(KayaWire.TxReleaseImage(image.Id));

    /// Select audio track `index`, 0-based in App.Tracks.
    public void SelectAudio(Player p, int index) =>
        Records.Add(KayaWire.TxSelectTrack(p.Id, KayaWire.TrackKindAudio, (uint)index + 1));

    /// Select a caption track, 0-based in App.Tracks, or none; a sidecar
    /// file's track is selected the same way.
    public void SelectCaptions(Player p, int? index) =>
        Records.Add(KayaWire.TxSelectTrack(p.Id, KayaWire.TrackKindCaption,
            index is int i ? (uint)i + 1 : 0));

    /// A video view showing `player` (docs/media-plan.md §3): the platform's
    /// own view with its controls off. A player is shown by one video view
    /// at a time (§7b).
    public Widget Video(Player player, Fit? fit = null,
        Action<Tx, double>? onVisibility = null, double? grow = null,
        (int Width, int Height)? aspect = null)
    {
        var w = Widget(KayaWire.KindVideo);
        Records.Add(KayaWire.TxSetPlayer(w.Id, (long)player.Id));
        if (fit is Fit f) SetFit(w, f);
        if (aspect is var (aw, ah)) SetAspect(w, aw, ah);
        if (onVisibility != null) App.OnVisibility(w, onVisibility);
        if (grow is double g) SetGrow(w, g);
        return w;
    }

    /// Show another player in a live video view, or none.
    public void ShowPlayer(Widget video, Player? player) =>
        Records.Add(KayaWire.TxSetPlayer(video.Id, (long)(player?.Id ?? 0)));

    /// A video view previewing `capture` (docs/capture-plan.md §3): the
    /// player's view one source over, mirrored for a front camera. Live
    /// zone only: a row template shows no capture.
    public Widget Video(Capture capture, Fit? fit = null,
        Action<Tx, double>? onVisibility = null, double? grow = null,
        (int Width, int Height)? aspect = null)
    {
        var w = Widget(KayaWire.KindVideo);
        Records.Add(KayaWire.TxSetCapture(w.Id, (long)capture.Id));
        if (fit is Fit f) SetFit(w, f);
        if (aspect is var (aw, ah)) SetAspect(w, aw, ah);
        if (onVisibility != null) App.OnVisibility(w, onVisibility);
        if (grow is double g) SetGrow(w, g);
        return w;
    }

    /// A voice output (docs/capture-plan.md §5): plays what its Writer()
    /// writes on the platform's voice path, where its echo canceller hears
    /// it. `onRoute` hears the route the platform opened it on.
    public Voice Voice(Action<Tx, VoiceRoute, string>? onRoute = null)
    {
        var v = App.NextVoice();
        Records.Add(KayaWire.TxCreateVoice(v.Id));
        if (onRoute != null) App.OnVoiceRoute(v, onRoute);
        return v;
    }

    /// Stop and forget a voice output; what it still holds is dropped.
    public void ReleaseVoice(Voice v) => Records.Add(KayaWire.TxReleaseVoice(v.Id));

    /// A surface (docs/capture-plan.md §5): a rectangle showing the frames
    /// Frames(surface) submits, the last one kept; half their size until laid
    /// out otherwise, 320x240 before the first. Live zone only.
    public Widget Surface(Fit? fit = null, double? grow = null, (int Width, int Height)? aspect = null)
    {
        var w = Widget(KayaWire.KindSurface);
        if (fit is Fit f) SetFit(w, f);
        if (aspect is var (aw, ah)) SetAspect(w, aw, ah);
        if (grow is double g) SetGrow(w, g);
        return w;
    }

    /// A surface's frame handle, for the thread the frames arrive on.
    public SurfaceFrames Frames(Widget surface) => new(surface.Id);

    /// Preview another capture in a live video view, or none.
    public void ShowCapture(Widget video, Capture? capture) =>
        Records.Add(KayaWire.TxSetCapture(video.Id, (long)(capture?.Id ?? 0)));

    /// How a video view or a boxed image places its picture in its box.
    public void SetFit(Widget w, Fit fit) =>
        Records.Add(KayaWire.TxSetFit(w.Id, (long)fit));

    /// The width:height ratio of a video view's box, whatever its picture's
    /// shape; SetFit places the picture in it (docs/media-plan.md §3).
    public void SetAspect(Widget video, int width, int height) =>
        Records.Add(KayaWire.TxSetAspect(video.Id, AspectWire(width, height)));

    internal static long AspectWire(int width, int height) =>
        ((long)width << 32) | (uint)height;

    /// Declare the app's one media session, replacing the last
    /// (docs/media-plan.md §5): the attached player the system's controls
    /// speak to, the metadata (artwork an asset name, or artworkBytes the
    /// picture's bytes), the actions the app
    /// answers itself through `onAction` (play, pause and seek_to left out
    /// apply to the attached player), and what the system shows while no
    /// player is attached.
    public void Session(Player? player = null, string title = "", string artist = "",
        string album = "", string artwork = "", SessionActionKind[]? handles = null,
        PlaybackState playbackState = PlaybackState.None,
        Action<Tx, SessionAction>? onAction = null, byte[]? artworkBytes = null)
    {
        if (artworkBytes != null && artwork.Length > 0)
            throw new ArgumentException("kaya: a session's artwork is an asset name or bytes, not both");
        uint mask = 0;
        foreach (var kind in handles ?? Array.Empty<SessionActionKind>())
            mask |= 1u << (int)kind;
        Records.Add(KayaWire.TxSetSession(player?.Id ?? 0, mask, (uint)playbackState,
            title, artist, album,
            artworkBytes != null ? new KayaWire.BlobHandle(Kaya.RegisterBlob(artworkBytes)) : (object)artwork));
        if (onAction != null) App.OnSession(onAction);
    }

    public void SetFormat(Widget w, NumberFormat format) =>
        Records.Add(KayaWire.TxSetFormat(w.Id, format.Wire()));

    /// A number field at value (docs/number-field-plan.md), its commit
    /// handler co-located: one call per commit (Return, focus loss, a
    /// step), never per keystroke. `bind` takes a float Signal instead of
    /// a constant; a write never echoes. `min`/`max` unset are ±2^53.
    public Widget NumberField(double value = 0.0, double? min = null,
        double? max = null, double? step = null,
        Action<Tx, double>? onCommit = null, double? grow = null,
        Signal? bind = null, NumberFormat? format = null)
    {
        var w = Widget(KayaWire.KindNumberField);
        if (format is { } f) SetFormat(w, f);
        if (min is double lo) Records.Add(KayaWire.TxSetMin(w.Id, lo));
        if (max is double hi) Records.Add(KayaWire.TxSetMax(w.Id, hi));
        if (step is double st) Records.Add(KayaWire.TxSetStep(w.Id, st));
        if (bind is Signal s) Records.Add(KayaWire.TxBindValue(w.Id, s.Id));
        else Records.Add(KayaWire.TxSetValue(w.Id, value));
        if (onCommit != null) App.OnValueCommitted(w, onCommit);
        if (grow is double g) SetGrow(w, g);
        return w;
    }

    /// A dropdown select over fixed options — each becomes a label child
    /// — at `selected`, the initial 0-based index (checked at the root
    /// against the option count). onSelect receives each USER pick's new
    /// index; programmatic writes never echo.
    public Widget Select(string[] options, int selected = 0,
        Action<Tx, int>? onSelect = null, double? grow = null)
    {
        var w = Widget(KayaWire.KindSelect);
        App.Parents.Add(w.Id);
        foreach (var option in options)
        {
            var o = Widget(KayaWire.KindLabel);
            SetText(o, option);
        }
        App.Parents.RemoveAt(App.Parents.Count - 1);
        Records.Add(KayaWire.TxSetValue(w.Id, selected));
        if (onSelect != null)
            App.OnValueChanged(w, (tx, v) => onSelect(tx, (int)v));
        if (grow is double g) SetGrow(w, g);
        return w;
    }

    public Widget Radio(string[] options, int selected = 0,
        Action<Tx, int>? onSelect = null, double? grow = null)
    {
        var w = Widget(KayaWire.KindRadio);
        App.Parents.Add(w.Id);
        foreach (var option in options)
        {
            var o = Widget(KayaWire.KindLabel);
            SetText(o, option);
        }
        App.Parents.RemoveAt(App.Parents.Count - 1);
        Records.Add(KayaWire.TxSetValue(w.Id, selected));
        if (onSelect != null)
            App.OnValueChanged(w, (tx, v) => onSelect(tx, (int)v));
        if (grow is double g) SetGrow(w, g);
        return w;
    }

    /// A segmented control — Select's contract as a strip
    /// (docs/segmented-plan.md): same option children, same 0-based
    /// index, same pick handler.
    public Widget Segmented(string[] segments, int selected = 0,
        Action<Tx, int>? onSelect = null, double? grow = null)
    {
        var w = SegmentedOf(segments, null, onSelect, grow);
        Records.Add(KayaWire.TxSetValue(w.Id, selected));
        return w;
    }

    /// Segmented whose selected index follows a signal: the app's write
    /// moves the selection and never echoes (G4).
    public Widget Segmented(string[] segments, Signal selected,
        Action<Tx, int>? onSelect = null, double? grow = null)
    {
        var w = SegmentedOf(segments, null, onSelect, grow);
        Records.Add(KayaWire.TxBindValue(w.Id, selected.Id));
        return w;
    }

    /// Segmented whose segments draw the platform's glyph for each symbol,
    /// each name kept as its accessible name and tooltip (G3).
    public Widget SegmentedSymbols((string Name, Symbol Symbol)[] segments, int selected = 0,
        Action<Tx, int>? onSelect = null, double? grow = null)
    {
        var w = SegmentedOf(Array.ConvertAll(segments, s => s.Name),
            Array.ConvertAll(segments, s => s.Symbol), onSelect, grow);
        Records.Add(KayaWire.TxSetValue(w.Id, selected));
        return w;
    }

    Widget SegmentedOf(string[] names, Symbol[]? symbols, Action<Tx, int>? onSelect,
        double? grow)
    {
        var w = Widget(KayaWire.KindSegmented);
        App.Parents.Add(w.Id);
        for (var i = 0; i < names.Length; i++)
        {
            var o = Widget(KayaWire.KindLabel);
            SetText(o, names[i]);
            if (symbols != null) SetSymbol(o, symbols[i]);
        }
        App.Parents.RemoveAt(App.Parents.Count - 1);
        if (onSelect != null)
            App.OnValueChanged(w, (tx, v) => onSelect(tx, (int)v));
        if (grow is double g) SetGrow(w, g);
        return w;
    }

    public Widget Checkbox(string? text = null, bool? isChecked = null,
        Action<Tx, bool>? onToggle = null, double? grow = null)
    {
        var w = Widget(KayaWire.KindCheckbox);
        if (text != null) SetText(w, text);
        if (isChecked is bool c) SetChecked(w, c);
        if (onToggle != null) App.OnToggle(w, onToggle);
        if (grow is double g) SetGrow(w, g);
        return w;
    }

    /// A date picker over civil dates — the compact field that opens the
    /// platform's calendar (docs/datetime-plan.md). UNCONTROLLED: the
    /// control owns its value and reports each COMMITTED pick to onDate.
    /// `bind` takes a Signal for the value instead of a constant;
    /// `min`/`max` are the inclusive range and a pick past a bound lands
    /// on the bound.
    public Widget DatePicker(DateOnly value = default, DateOnly? min = null,
        DateOnly? max = null, Action<Tx, DateOnly>? onDate = null, double? grow = null,
        Signal? bind = null)
    {
        var w = Widget(KayaWire.KindDatePicker);
        if (min is DateOnly lo) Records.Add(KayaWire.TxSetMinDate(w.Id, lo.Year, lo.Month, lo.Day));
        if (max is DateOnly hi) Records.Add(KayaWire.TxSetMaxDate(w.Id, hi.Year, hi.Month, hi.Day));
        if (bind is Signal s) Records.Add(KayaWire.TxBindDate(w.Id, s.Id));
        else Records.Add(KayaWire.TxSetDate(w.Id, value.Year, value.Month, value.Day));
        if (onDate != null) App.OnDate(w, onDate);
        if (grow is double g) SetGrow(w, g);
        return w;
    }

    /// A time picker over civil times: hours and minutes, no seconds.
    /// `step` is the minute granularity (1, 5, 10, 15 or 30) and a pick
    /// snaps to it.
    public Widget TimePicker(TimeOnly value = default, int? step = null,
        Action<Tx, TimeOnly>? onTime = null, double? grow = null, Signal? bind = null)
    {
        var w = Widget(KayaWire.KindTimePicker);
        if (step is int m) Records.Add(KayaWire.TxSetMinuteStep(w.Id, m));
        if (bind is Signal s) Records.Add(KayaWire.TxBindTime(w.Id, s.Id));
        else Records.Add(KayaWire.TxSetTime(w.Id, value.Hour, value.Minute));
        if (onTime != null) App.OnTime(w, onTime);
        if (grow is double g) SetGrow(w, g);
        return w;
    }

    /// A colour picker (docs/color-picker-plan.md): the platform's swatch,
    /// opening its colour surface. UNCONTROLLED: each settled choice goes
    /// to onColor, and an app write never echoes. `alpha` lets the user
    /// choose translucency; `bind` takes a Signal for the value.
    public Widget ColorPicker(Color value = default, bool alpha = false,
        Action<Tx, Color>? onColor = null, double? grow = null, Signal? bind = null)
    {
        var w = Widget(KayaWire.KindColorPicker);
        if (bind is Signal s) Records.Add(KayaWire.TxBindColor(w.Id, s.Id));
        else Records.Add(KayaWire.TxSetColor(w.Id, value.R, value.G, value.B, value.A));
        if (alpha) Records.Add(KayaWire.TxSetAlpha(w.Id, true));
        if (onColor != null) App.OnColor(w, onColor);
        if (grow is double g) SetGrow(w, g);
        return w;
    }

    /// An image displaying encoded bytes (PNG, JPEG, ...): the toolkit
    /// decodes natively, and decode failure renders the placeholder,
    /// never a crash. The caller's array is free to drop the moment this
    /// returns.
    ///
    /// An image the app fetches declares its box, `fit` with both bounds,
    /// and its `phase` (docs/network-images-plan.md N2, N3); a phase that
    /// follows a signal is SetPhase(image, signal).
    /// One symbol of the vocabulary drawn on its own (docs/looks-plan.md
    /// §3.1): textScale sizes it, tint colours it, and it is decorative
    /// unless SetA11yLabel names it.
    public Widget Icon(Symbol symbol, double? textScale = null, Tint? tint = null, double? grow = null)
    {
        var w = Widget(KayaWire.KindIcon);
        SetSymbol(w, symbol);
        if (textScale is double s) SetTextScale(w, s);
        if (tint is Tint t) SetTint(w, t);
        if (grow is double g) SetGrow(w, g);
        return w;
    }

    public Widget Image(byte[]? source = null, Signal? bind = null, double? grow = null,
        Fit? fit = null, double? maxWidth = null, double? maxHeight = null,
        ImagePhase? phase = null, Shape? shape = null)
    {
        var w = Widget(KayaWire.KindImage);
        if (shape is Shape clip) SetShape(w, clip);
        if (source != null) SetSource(w, source);
        if (bind is Signal s) BindSource(w, s);
        if (grow is double g) SetGrow(w, g);
        if (fit is Fit f) SetFit(w, f);
        if (maxWidth is double mw) SetMaxWidth(w, mw);
        if (maxHeight is double mh) SetMaxHeight(w, mh);
        if (phase is ImagePhase p) SetPhase(w, p);
        return w;
    }

    /// An image's phase (docs/network-images-plan.md N2): Loading keeps
    /// any source it has on screen, Failed draws the failed look whatever
    /// the source.
    public void SetPhase(Widget image, ImagePhase phase) =>
        Records.Add(KayaWire.TxSetPhase(image.Id, (long)phase));

    public void SetPhase(Widget image, Signal s) =>
        Records.Add(KayaWire.TxBindPhase(image.Id, s.Id));

    /// The PICTURE-FILE overload: the same image, showing what THE APP'S
    /// OWN BUILD PUT BESIDE IT. The picture never enters .NET, and the
    /// asset is REQUIRED so this is not ambiguous with the bytes/signal
    /// call above.
    public Widget Image(Asset source, double? grow = null)
    {
        if (source is null)
            throw new ArgumentNullException(nameof(source),
                "kaya: Image got no asset — open one with " +
                "tx.Asset(\"icons/...\"), or pass encoded bytes");
        var w = Widget(KayaWire.KindImage);
        Records.Add(KayaWire.TxSetSource(w.Id, source.Blob()));
        if (grow is double g) SetGrow(w, g);
        return w;
    }

    /// A container parents everything declared inside its body (the
    /// ambient stack). `inset:` is this container's own padding.
    public void Column(
        Action<Widget> body, double? grow = null, double? spacing = null, Align? align = null,
        Inset? inset = null, Tint? filled = null, Color? groundGradient = null,
        byte[]? groundImage = null, Action<Tx>? onActivate = null, Action<Tx>? onSelect = null) =>
        ContainerOf<object?>(KayaWire.KindColumn, c => { body(c); return null; },
            grow, spacing, align, inset, filled: filled, groundGradient: groundGradient,
            groundImage: groundImage, onActivate: onActivate, onSelect: onSelect);

    public T Column<T>(
        Func<Widget, T> body, double? grow = null, double? spacing = null, Align? align = null,
        Inset? inset = null, Tint? filled = null, Color? groundGradient = null,
        byte[]? groundImage = null, Action<Tx>? onActivate = null, Action<Tx>? onSelect = null) =>
        ContainerOf(KayaWire.KindColumn, body, grow, spacing, align, inset, filled: filled,
            groundGradient: groundGradient, groundImage: groundImage, onActivate: onActivate,
            onSelect: onSelect);

    /// `stackWhen:` stacks this row's children vertically while the
    /// window's SIZE CLASS is the named one (SizeClass.Compact, the only
    /// class today) — a core-evaluated breakpoint, reverting on leaving
    /// the class (docs/adaptive-layout-plan.md D3).
    /// `role: Role.Composer` draws the row as one text field around its field
    /// and buttons (docs/composer-plan.md §4).
    public void Row(
        Action<Widget> body, double? grow = null, double? spacing = null, Align? align = null,
        Inset? inset = null, SizeClass? stackWhen = null, Tint? filled = null,
        Role? role = null, Color? groundGradient = null, byte[]? groundImage = null,
        Action<Tx>? onActivate = null, Action<Tx>? onSelect = null) =>
        Row<object?>(c => { body(c); return null; },
            grow, spacing, align, inset, stackWhen, filled, role, groundGradient, groundImage,
            onActivate, onSelect);

    public T Row<T>(
        Func<Widget, T> body, double? grow = null, double? spacing = null, Align? align = null,
        Inset? inset = null, SizeClass? stackWhen = null, Tint? filled = null,
        Role? role = null, Color? groundGradient = null, byte[]? groundImage = null,
        Action<Tx>? onActivate = null, Action<Tx>? onSelect = null) =>
        ContainerOf(KayaWire.KindRow, c =>
        {
            if (role is Role r) SetRole(c, r);
            return body(c);
        }, grow, spacing, align, inset, stackWhen, filled, groundGradient, groundImage,
            onActivate, onSelect);

    /// LAYERS (docs/layering-plan.md): the body's first child is the base,
    /// laid out as it would be alone in this container's place; every later
    /// child is drawn over it, placed in the base's box by SetPlace at this
    /// container's inset, and takes every tap in its own box.
    public void Layers(Action<Widget> body, double? grow = null, Inset? inset = null) =>
        Layers<object?>(c => { body(c); return null; }, grow, inset);

    public T Layers<T>(Func<Widget, T> body, double? grow = null, Inset? inset = null) =>
        ContainerOf(KayaWire.KindLayers, body, grow, null, null, inset);

    /// Where an overlay sits in its layers container's box (docs/layering-plan.md LY3).
    public void SetPlace(Widget w, Place place) =>
        Records.Add(KayaWire.TxSetPlace(w.Id, (long)place));

    /// A scroll viewport over EXACTLY ONE child. Pass grow: so the
    /// enclosing track CONSTRAINS it — an unconstrained viewport hugs its
    /// content and nothing overflows. `axis:` is the direction it scrolls,
    /// vertical unless set (docs/hscroll-plan.md).
    /// `followsEnd:` keeps the end in view while the content grows, until the
    /// user scrolls away from it (docs/follow-end-plan.md).
    public void Scroll(Action<Widget> body, double? grow = null, bool followsEnd = false,
        Axis? axis = null) =>
        Scroll<object?>(c => { body(c); return null; }, grow, followsEnd, axis);

    public T Scroll<T>(Func<Widget, T> body, double? grow = null, bool followsEnd = false,
        Axis? axis = null) =>
        ContainerOf(KayaWire.KindScroll, c =>
        {
            if (axis is Axis a) SetAxis(c, a);
            if (followsEnd) SetFollowsEnd(c, true);
            return body(c);
        }, grow, null, null, null);

    /// A grid laying its children out row-major into `columns` columns —
    /// each column takes its NATURAL width, aligned across rows;
    /// `spacing` is the inter-cell gap on both axes. `columnsWhen:` is a
    /// (size class, count) pair laying it out in that many columns while
    /// the window's SIZE CLASS is the named one, reverting on leaving it
    /// (docs/adaptive-layout-plan.md D6.2).
    public void Grid(int columns, Action<Widget> body, double? spacing = null,
        double? grow = null, Inset? inset = null, (SizeClass, int)? columnsWhen = null) =>
        Grid<object?>(columns, c => { body(c); return null; }, spacing, grow, inset,
            columnsWhen);

    public T Grid<T>(int columns, Func<Widget, T> body, double? spacing = null,
        double? grow = null, Inset? inset = null, (SizeClass, int)? columnsWhen = null)
    {
        var parent = Widget(KayaWire.KindGrid);
        Records.Add(KayaWire.TxSetColumns(parent.Id, columns));
        if (columnsWhen is (SizeClass when, int count)) ColumnsWhen(parent, when, count);
        if (spacing is double gap) SetSpacing(parent, gap);
        if (grow is double g) SetGrow(parent, g);
        if (inset is Inset pad) SetInset(parent, pad);
        App.Parents.Add(parent.Id);
        try { return body(parent); }
        finally { App.Parents.RemoveAt(App.Parents.Count - 1); }
    }

    /// An EXPANDER (docs/expander-plan.md): `text` is the header the user
    /// activates, the body its children, laid out as a column and kept
    /// alive while collapsed. The user's toggle reaches onToggle with the
    /// new state; SetSummary and SetExpanded take a signal too.
    public void Expander(string text, Action<Widget> body, string? summary = null,
        bool? expanded = null, Symbol? symbol = null, Action<Tx, bool>? onToggle = null,
        double? spacing = null, double? grow = null, Align? align = null, Inset? inset = null) =>
        ExpanderOf<object?>(w => SetText(w, text), c => { body(c); return null; }, summary,
            expanded, symbol, onToggle, spacing, grow, align, inset);

    public T Expander<T>(string text, Func<Widget, T> body, string? summary = null,
        bool? expanded = null, Symbol? symbol = null, Action<Tx, bool>? onToggle = null,
        double? spacing = null, double? grow = null, Align? align = null, Inset? inset = null) =>
        ExpanderOf(w => SetText(w, text), body, summary, expanded, symbol, onToggle, spacing,
            grow, align, inset);

    public void Expander(Signal text, Action<Widget> body, string? summary = null,
        bool? expanded = null, Symbol? symbol = null, Action<Tx, bool>? onToggle = null,
        double? spacing = null, double? grow = null, Align? align = null, Inset? inset = null) =>
        ExpanderOf<object?>(w => BindText(w, text), c => { body(c); return null; }, summary,
            expanded, symbol, onToggle, spacing, grow, align, inset);

    public T Expander<T>(Signal text, Func<Widget, T> body, string? summary = null,
        bool? expanded = null, Symbol? symbol = null, Action<Tx, bool>? onToggle = null,
        double? spacing = null, double? grow = null, Align? align = null, Inset? inset = null) =>
        ExpanderOf(w => BindText(w, text), body, summary, expanded, symbol, onToggle, spacing,
            grow, align, inset);

    T ExpanderOf<T>(Action<Widget> header, Func<Widget, T> body, string? summary,
        bool? expanded, Symbol? symbol, Action<Tx, bool>? onToggle, double? spacing,
        double? grow, Align? align, Inset? inset) =>
        ContainerOf(KayaWire.KindExpander, c =>
        {
            header(c);
            if (summary != null) SetSummary(c, summary);
            if (expanded is bool on) SetExpanded(c, on);
            if (symbol is Symbol sym) SetSymbol(c, sym);
            if (onToggle != null) App.OnToggle(c, onToggle);
            return body(c);
        }, grow, spacing, align, inset);

    /// A LABELLED ROW (docs/forms-plan.md): `label` names the one control
    /// the body declares, with an optional trailing button after it. A
    /// column of nothing but these renders as the platform's form.
    public void Labeled(string label, Action<Widget> body, double? spacing = null,
        double? grow = null, Inset? inset = null) =>
        LabeledOf<object?>(() => Label(label), c => { body(c); return null; },
            spacing, grow, inset);

    public T Labeled<T>(string label, Func<Widget, T> body, double? spacing = null,
        double? grow = null, Inset? inset = null) =>
        LabeledOf(() => Label(label), body, spacing, grow, inset);

    public void Labeled(Signal label, Action<Widget> body, double? spacing = null,
        double? grow = null, Inset? inset = null) =>
        LabeledOf<object?>(() => Label(bind: label), c => { body(c); return null; },
            spacing, grow, inset);

    public T Labeled<T>(Signal label, Func<Widget, T> body, double? spacing = null,
        double? grow = null, Inset? inset = null) =>
        LabeledOf(() => Label(bind: label), body, spacing, grow, inset);

    T LabeledOf<T>(Action name, Func<Widget, T> body, double? spacing, double? grow,
        Inset? inset)
    {
        var parent = Widget(KayaWire.KindLabeled);
        if (spacing is double gap) SetSpacing(parent, gap);
        if (grow is double g) SetGrow(parent, g);
        if (inset is Inset pad) SetInset(parent, pad);
        App.Parents.Add(parent.Id);
        name();
        try { return body(parent); }
        finally { App.Parents.RemoveAt(App.Parents.Count - 1); }
    }

    /// A spacer: PURE SUGAR for an empty grown column — it consumes
    /// the leftover main-axis space between its siblings.
    public Widget Spacer()
    {
        var w = Widget(KayaWire.KindColumn);
        SetGrow(w, 1.0);
        return w;
    }

    T ContainerOf<T>(
        uint kind, Func<Widget, T> body, double? grow = null, double? spacing = null,
        Align? align = null, Inset? inset = null, SizeClass? stackWhen = null,
        Tint? filled = null, Color? groundGradient = null, byte[]? groundImage = null,
        Action<Tx>? onActivate = null, Action<Tx>? onSelect = null)
    {
        var parent = Widget(kind);
        if (grow is double g) SetGrow(parent, g);
        if (spacing is double gap) SetSpacing(parent, gap);
        if (align is Align a) SetAlign(parent, a);
        if (filled is Tint t) SetFilled(parent, t);
        if (groundGradient is Color top) SetGroundGradient(parent, top);
        if (groundImage != null) SetGroundImage(parent, groundImage);
        if (onActivate != null) OnActivate(parent, onActivate);
        if (onSelect != null) OnSelect(parent, onSelect);
        if (inset is Inset pad) SetInset(parent, pad);
        if (stackWhen is SizeClass when) StackWhen(parent, when);
        App.Parents.Add(parent.Id);
        try { return body(parent); }
        finally { App.Parents.RemoveAt(App.Parents.Count - 1); }
    }

    // One breakpoint on the primary window carrying one setter: the
    // setter list is count triples flat, widgets then props then values
    // (KayaWire.TxCreateBreakpoint). LIVE ZONE ONLY — a breakpoint's
    // setters name live widgets, and Tpl's Row hands back a Node, so the
    // template zone is refused by type.
    void StackWhen(Widget w, SizeClass when) =>
        Records.Add(KayaWire.TxCreateBreakpoint(0, (long)when, 1, new object[]
        {
            (long)w.Id, (long)KayaWire.PropAxis, (long)KayaWire.AxisVertical,
        }));

    // The same one setter, on a grid's column count: the count rides as
    // an F64, exactly as TxSetColumns writes it.
    void ColumnsWhen(Widget w, SizeClass when, int columns) =>
        Records.Add(KayaWire.TxCreateBreakpoint(0, (long)when, 1, new object[]
        {
            (long)w.Id, (long)KayaWire.PropColumns, (double)columns,
        }));

    /// A For as a child: ForEach whose body keeps no handles.
    public Widget Each(Collection c, Action<Tpl> body) => ForEach(c, body);

    public Collection Collection()
    {
        var c = App.NextCollection();
        App.RegisterCollection(c.Id);
        Records.Add(KayaWire.TxCreateCollection(c.Id, new[] { new uint[] { KayaWire.ValueStr } }));
        // A scalar collection IS its one field, so an undo puts the
        // value back as it stands.
        App.Rehydrate[c.Id] = (_, fields, _) => fields.Count > 0 ? fields[0] : null;
        return c;
    }

    /// <summary>Declare the column header bar on a For's container —
    /// the Widget ForEach returns. One title per column; the row
    /// template's root must be a Row of exactly one cell per column,
    /// refused loudly otherwise. Re-call after sorting to move the
    /// indicator (docs/tables-plan.md).</summary>
    public void Columns(Widget w, string[] titles, Sort sort)
    {
        // pathLen 0: no key path, so the values are titles alone
        // (docs/tables-plan.md, dynamic tables).
        Records.Add(KayaWire.TxSetColumnHeaders(
            w.Id, sort.Sorted, sort.Direction, (uint)titles.Length, 0,
            HeaderValues(Array.Empty<object>(), titles)));
    }

    /// <summary>Re-declare ONE stamped copy's header bar — the per-copy
    /// sort arrows: `n` is the nested For's template node and `keys` is
    /// that copy's key path, outermost first, exactly the list
    /// OnSort(Node) handed over. An empty path re-declares the bar for
    /// every copy. The core refuses a keyed re-declaration before the
    /// template bar exists (docs/tables-plan.md).</summary>
    public void Columns(Node n, IReadOnlyList<object> keys, string[] titles, Sort sort)
    {
        Records.Add(KayaWire.TxSetColumnHeaders(
            n.Id, sort.Sorted, sort.Direction, (uint)titles.Length, (uint)keys.Count,
            HeaderValues(keys, titles)));
    }

    /// The record's Values: the copy's KEYS first, then the titles
    /// (docs/tables-plan.md, dynamic tables).
    internal static object[] HeaderValues(IReadOnlyList<object> keys, string[] titles)
    {
        var values = new object[keys.Count + titles.Length];
        for (int i = 0; i < keys.Count; i++) values[i] = keys[i];
        for (int i = 0; i < titles.Length; i++) values[keys.Count + i] = titles[i];
        return values;
    }

    /// A For over `c`: the body declares the template; the For itself (a
    /// live container) is returned.
    public Widget ForEach(Collection c, Action<Tpl> body)
    {
        c.AssertRoot();
        var w = App.NextWidget();
        // The For parents into the enclosing scope, but the record
        // must land after template_end — an AddChild inside the
        // blueprint would cross zones.
        ulong parent = CurrentParent();
        Records.Add(KayaWire.TxCreateFor(w.Id, c.Id));
        App.OpenFors.Add(c.Id);
        App.Parents.Add(0);
        // try/finally: a throwing body abandons the tx but the app
        // survives, and a stuck counter would poison later reads.
        App.TplDepth++;
        try
        {
            body(new Tpl(this));
        }
        finally
        {
            App.TplDepth--;
        }
        App.Parents.RemoveAt(App.Parents.Count - 1);
        App.OpenFors.RemoveAt(App.OpenFors.Count - 1);
        Records.Add(KayaWire.TxTemplateEnd());
        if (parent != 0)
            Records.Add(KayaWire.TxAddChild(parent, w.Id));
        return w;
    }

    /// Open a For template for a generated row trace (`foreach (var row
    /// in todos.Rows())`). The enumerator's Dispose calls the close
    /// action, so foreach makes the close structural — even on break.
    public (Tpl, Action) BeginRowTrace(Collection c)
    {
        c.AssertRoot();
        var w = App.NextWidget();
        ulong parent = CurrentParent();
        Records.Add(KayaWire.TxCreateFor(w.Id, c.Id));
        App.OpenFors.Add(c.Id);
        App.Parents.Add(0);
        // The counter drops in the close action: foreach's Dispose
        // calls it structurally, even on break or a throwing body.
        App.TplDepth++;
        return (new Tpl(this), () =>
        {
            App.TplDepth--;
            App.Parents.RemoveAt(App.Parents.Count - 1);
            App.OpenFors.RemoveAt(App.OpenFors.Count - 1);
            Records.Add(KayaWire.TxTemplateEnd());
            if (parent != 0)
                Records.Add(KayaWire.TxAddChild(parent, w.Id));
        });
    }

    /// A When over a Bool signal: stamps on true, unstamps on false.
    public Widget When(Signal s, Action<Tpl> body)
    {
        var w = App.NextWidget();
        ulong parent = CurrentParent();
        Records.Add(KayaWire.TxCreateWhen(w.Id, s.Id));
        App.Parents.Add(0);
        App.TplDepth++;
        try
        {
            body(new Tpl(this));
        }
        finally
        {
            App.TplDepth--;
        }
        App.Parents.RemoveAt(App.Parents.Count - 1);
        Records.Add(KayaWire.TxTemplateEnd());
        if (parent != 0)
            Records.Add(KayaWire.TxAddChild(parent, w.Id));
        return w;
    }

    /// Insert under a key the app already has: a scalar collection's
    /// entry is one value, which is the single-field record. ROUTED
    /// THROUGH InsertRecordRaw so the minter's absorption sits on the one
    /// insert path — an explicit key that reached the core without passing
    /// the counter would let a later mint collide with it
    /// (docs/fresh-key-plan.md).
    public void Insert(Collection c, object key, object value) =>
        InsertRecordRaw(c, key, value, 0, new[] { value });

    /// Insert under a key the BINDING authors, and hand the key back
    /// (docs/fresh-key-plan.md). ONE COUNTER PER COLLECTION INSTANCE,
    /// starting at 0; the minted key is I64 and is counter+1, and an
    /// instance is a table — the live-zone collection, or one stamped copy
    /// selected by At(...). An explicit integer key at or above the counter
    /// carries it up; no decrement is expressible.
    public long InsertFresh(Collection c, object value)
    {
        long key = MintKey(c);
        Insert(c, key, value);
        return key;
    }

    /// The mint behind the three InsertFresh spellings — this one, and
    /// the typed collections' in KayaRecords/KayaSums, which insert
    /// through their own raw paths.
    internal long MintKey(Collection c) => App.MintKey(c.Id, c.Path);

    public void Update(Collection c, object key, object value)
    {
        ModelSet(c.Id, c.Path, key, value);
        Records.Add(KayaWire.TxCollectionUpdate(c.Id, c.Path, key, 0, new[] { value }));
        RecomputeDerived(c);
    }

    public void Remove(Collection c, object key)
    {
        ModelRemove(c.Id, c.Path, key);
        Records.Add(KayaWire.TxCollectionRemove(c.Id, c.Path, key));
        RecomputeDerived(c);
    }

    /// MoveBefore repositions an entry before another's. Keys, never
    /// indices. A missing key or anchor throws here, at the call site;
    /// moving an entry before itself is a no-op and nothing travels.
    public void MoveBefore(Collection c, object key, object anchor) =>
        MoveEntry(c, key, new[] { anchor });

    public void MoveToEnd(Collection c, object key) =>
        MoveEntry(c, key, System.Array.Empty<object>());

    public void MoveToFront(Collection c, object key)
    {
        var keys = KeysOf(c);
        if (keys.Count == 0)
            throw new InvalidOperationException($"kaya: move of missing key {key}");
        MoveEntry(c, key, new[] { keys[0] });
    }

    public void MoveAfter(Collection c, object key, object anchor)
    {
        var keys = KeysOf(c);
        if (!keys.Exists(k => Equals(k, key)))
            throw new InvalidOperationException($"kaya: move of missing key {key}");
        int at = keys.FindIndex(k => Equals(k, anchor));
        if (at < 0)
            throw new InvalidOperationException($"kaya: move after missing key {anchor}");
        if (Equals(key, anchor))
            return;
        if (at + 1 == keys.Count)
        {
            MoveEntry(c, key, System.Array.Empty<object>());
            return;
        }
        if (Equals(keys[at + 1], key))
            return; // already directly after the anchor
        MoveEntry(c, key, new[] { keys[at + 1] });
    }

    void MoveEntry(Collection c, object key, object[] before)
    {
        if (before.Length > 0 && Equals(before[0], key))
        {
            // Order unchanged and nothing travels — but the key must
            // exist.
            if (!KeysOf(c).Exists(k => Equals(k, key)))
                throw new InvalidOperationException($"kaya: move of missing key {key}");
            return;
        }
        ModelMove(c.Id, c.Path, key, before);
        Records.Add(KayaWire.TxCollectionMove(c.Id, c.Path, key, before));
        RecomputeDerived(c);
    }

    internal void RegisterDerived(ulong coll, Action<Tx> recompute) =>
        pendingDerived.Add((coll, recompute));

    // Every derived signal rooted at this collection, recomputed and
    // written into this transaction. Deriveds hang off root handles,
    // so nested-instance mutations cannot change their input.
    void RecomputeDerived(Collection c)
    {
        if (c.Path.Length != 0)
            return;
        if (App.Derived.TryGetValue(c.Id, out var list))
            foreach (var recompute in list)
                recompute(this);
        foreach (var (coll, recompute) in pendingDerived)
            if (coll == c.Id)
                recompute(this);
    }

    // The raw record paths KayaRecords builds on: the model keeps the
    // record object itself; only the wire fields travel.
    internal Collection CollectionWithSchema(uint[] schema)
    {
        return CollectionWithVariants(new[] { schema });
    }

    internal Collection CollectionWithVariants(uint[][] variants)
    {
        var c = App.NextCollection();
        App.RegisterCollection(c.Id);
        Records.Add(KayaWire.TxCreateCollection(c.Id, variants));
        return c;
    }

    internal void EmitVariantCase(uint variant) =>
        Records.Add(KayaWire.TxVariantCase(variant));

    internal void InsertRecordRaw(Collection c, object key, object model, uint variant, object[] fields)
    {
        // ABSORPTION, on the one path every explicit key travels: a
        // numeric key at or above the minter's counter carries it up
        // (InsertFresh's contract).
        App.AbsorbKey(c.Id, c.Path, key);
        ModelSet(c.Id, c.Path, key, model);
        Records.Add(KayaWire.TxCollectionInsert(c.Id, c.Path, key, variant, fields));
        RecomputeDerived(c);
    }

    internal void UpdateRecordRaw(Collection c, object key, object model, uint variant, object[] fields)
    {
        ModelSet(c.Id, c.Path, key, model);
        Records.Add(KayaWire.TxCollectionUpdate(c.Id, c.Path, key, variant, fields));
        RecomputeDerived(c);
    }

    internal void UpdateFieldRaw(Collection c, object key, object model, uint variant, uint field, object value)
    {
        ModelSet(c.Id, c.Path, key, model);
        Records.Add(KayaWire.TxCollectionUpdateField(c.Id, c.Path, key, field, variant, value));
        RecomputeDerived(c);
    }

    /// N7's conditional write (docs/network-images-plan.md): ONE record the
    /// core checks against the model it commits to. `model` is the entry
    /// with the changes applied when the mirror's guard held, null when it
    /// did not, so the mirror takes the same writes under the same guard.
    internal void PatchIfRaw(Collection c, object key, object? model, uint variant,
        uint guardField, object guard, uint[] fields, object[] values)
    {
        if (model != null) ModelSet(c.Id, c.Path, key, model);
        var indexes = new object[fields.Length];
        for (int i = 0; i < fields.Length; i++) indexes[i] = (long)fields[i];
        Records.Add(KayaWire.TxCollectionPatchIf(c.Id, c.Path, key, guardField, variant, guard,
            indexes, values));
        if (model != null) RecomputeDerived(c);
    }

    // The record-time mirror-read guard: a read inside a template body
    // is one snapshot baked into every stamp. The typed surfaces route
    // through Items, so this is the single choke point.
    void GuardMirrorRead()
    {
        if (App.TplDepth > 0)
            throw new InvalidOperationException(
                "kaya: model read inside a template body — the template records once and "
                + "replays; bind a signal, use the element's field, or Derive() for "
                + "computed values");
    }

    /// The model: what this guest wrote, exactly — the fold of every
    /// patch so far (this transaction's included), in insertion order.
    public List<KeyValuePair<object, object?>> Items(Collection c)
    {
        GuardMirrorRead();
        var instance = App.InstanceOf(c.Id, c.Path);
        return instance == null
            ? new List<KeyValuePair<object, object?>>()
            : new List<KeyValuePair<object, object?>>(instance.Entries);
    }

    public int Count(Collection c)
    {
        GuardMirrorRead();
        return App.InstanceOf(c.Id, c.Path)?.Entries.Count ?? 0;
    }

    /// One entry by key, straight out of the model's own ordered map —
    /// no copy and no dictionary built per call. The typed doors are
    /// RecordCollection.TryGet and SumCollection.TryGet.
    internal bool TryGetRaw(Collection c, object key, out object? value)
    {
        GuardMirrorRead();
        var instance = App.InstanceOf(c.Id, c.Path);
        if (instance == null)
        {
            value = null;
            return false;
        }
        return instance.Entries.TryGetValue(key, out value);
    }

    /// REQUEST the app's brand accent (docs/styling-plan.md D1/D2).
    /// `seed` is one packed sRGB hex (0xRRGGBB); `light:`/`dark:` are
    /// per-appearance overrides and the seed fills whichever is left
    /// unstated. A REQUEST: a platform may let its user override it. SET
    /// ONCE, BEFORE THE FIRST MOUNT — the root refuses a second write and
    /// a late one, and the core derives every contrast variant itself.
    public void BrandAccent(uint seed, uint? light = null, uint? dark = null)
    {
        // The mask says which overrides are PRESENT, so a legitimate
        // 0x000000 override is not read as absence.
        uint mask = (light is null ? 0u : 1u) | (dark is null ? 0u : 2u);
        Records.Add(KayaWire.TxSetBrandAccent(seed, mask, light ?? 0, dark ?? 0));
    }

    /// Open an asset — a file the app's own BUILD shipped beside it,
    /// named by a relative path under the asset root. Queues no record,
    /// and EACH CALL READS: no cache, no watch, no reload. A MISS THROWS,
    /// WITH THE CORE'S SENTENCE AND NOTHING ADDED, so every language
    /// raises the same bytes and one scene can freeze them.
    public Asset Asset(string name)
    {
        // The transaction's liveness, through the write chokepoint.
        _ = Records;
        ulong handle = Kaya.AssetOpen(name);
        if (handle != 0) return new Asset(handle, name);
        string sentence = Kaya.AssetMissSentence(name);
        if (sentence.Length == 0)
            // Reachable only when the two calls disagree: the open
            // answered a miss and the why-not answers that it resolves.
            sentence = $"kaya: asset(\"{name}\") did not open, and the core's own " +
                "why-not answers that it resolves — those two facts were measured " +
                "a moment apart, and this binding has nothing further to report";
        throw new InvalidOperationException(sentence);
    }

    /// Why Asset(name) would throw — the sentence it would carry, handed
    /// over without throwing. "" means the name resolves. Line 1 (name,
    /// rule, census) is the same on every platform and is the line a
    /// scene freezes; line 2 names the resolved place, which three
    /// platforms spell three ways.
    public string AssetMissSentence(string name)
    {
        _ = Records;
        return Kaya.AssetMissSentence(name);
    }

    /// REQUEST the app's brand typeface (docs/styling-plan.md Slice 2b) —
    /// THE FAMILY, NEVER THE SCALE. SET ONCE, BEFORE THE FIRST MOUNT: the
    /// accent's wall verbatim. A family a platform does not have leaves
    /// that platform's own typeface in place, silently, since every font
    /// API renders SOMETHING for a name it cannot match. `platforms` pairs
    /// travel UNRESOLVED; a registered `font` blob's own family wins.
    public void BrandTypeface(
        string family,
        (Platform Platform, string Family)[]? platforms = null,
        byte[]? font = null)
    {
        // The mask says whether the font slot means anything; the slot
        // is written EITHER WAY (an empty Str when it does not), so the
        // record's field count never varies with the payload.
        uint mask = font is null ? 0u : 1u;
        var pairs = new List<object>();
        foreach (var (platform, perPlatform) in
                 platforms ?? Array.Empty<(Platform, string)>())
        {
            // An I64 platform tag then that platform's family, read in
            // twos by the core.
            pairs.Add((long)platform);
            pairs.Add(perPlatform);
        }
        Records.Add(KayaWire.TxSetBrandTypeface(
            mask, family, pairs.ToArray(),
            // The record carries the handle, never the font itself.
            font is null ? (object)"" : new KayaWire.BlobHandle(Kaya.RegisterBlob(font))));
    }

    /// The FONT-FILE overload: the same request, with the font THE APP'S
    /// OWN BUILD PUT BESIDE IT. The bytes never enter .NET.
    ///
    /// THE ASSET IS SECOND AND REQUIRED: two overloads whose tails were
    /// both optional would make tx.BrandTypeface("Georgia") ambiguous.
    public void BrandTypeface(
        string family,
        Asset font,
        (Platform Platform, string Family)[]? platforms = null)
    {
        if (font is null)
            throw new ArgumentNullException(nameof(font),
                "kaya: BrandTypeface got no asset — open one with " +
                "tx.Asset(\"fonts/...\"), or pass a family name alone");
        var pairs = new List<object>();
        foreach (var (platform, perPlatform) in
                 platforms ?? Array.Empty<(Platform, string)>())
        {
            pairs.Add((long)platform);
            pairs.Add(perPlatform);
        }
        Records.Add(KayaWire.TxSetBrandTypeface(
            1u, family, pairs.ToArray(),
            new KayaWire.BlobHandle(font.Blob())));
    }

    /// Register a font FILE the app ships, so a `family` naming its family resolves on every platform (docs/looks-plan.md §3.7).
    public void RegisterTypeface(Asset font)
    {
        if (font is null)
            throw new ArgumentNullException(nameof(font),
                "kaya: RegisterTypeface got no asset — open one with tx.Asset(\"fonts/...\")");
        Records.Add(KayaWire.TxRegisterTypeface(new KayaWire.BlobHandle(font.Blob())));
    }

    /// DECLARE the app's identity (docs/app-identity-plan.md,
    /// docs/tasks-s3-plan.md N4). NO ARGUMENTS: the name it goes by, the
    /// picture that stands for it and the reverse-DNS id it registers
    /// under are the asset root's own identity.toml, which the BUILD
    /// already reads, and the core reads the same file. SET ONCE, BEFORE
    /// THE FIRST MOUNT.
    ///
    /// STILL AN EXPLICIT CALL, because declaring an identity is a POLICY:
    /// a declared app is a Dock app on macOS (ruling 1), so an app that
    /// wants the platform's own identity declares none at all.
    public void AppIdentity()
    {
        // THE SLOTS RIDE EMPTY and the root fills them from the asset root's own
        // identity.toml: mask 0, no name, no blob. The record's shape is fixed, so
        // the icon slot is written either way, as an empty Str.
        Records.Add(KayaWire.TxSetAppIdentity(0u, "", ""));
    }

    /// Set the window's attributes in one construct — the attribute set is
    /// EXACTLY CreateWindow's. dirty: UNSAVED WORK, state and not chrome,
    /// arming nothing (docs/dirty-plan.md D2/D4). inset: content inset in
    /// layout units, 16 by default, 0 full bleed, negative refused, a safe
    /// area separate (docs/styling-plan.md D3). panes: the CEILING on
    /// side-by-side stack entries, 1 to 3 (docs/multicolumn-plan.md).
    /// fullscreen: whether the window fills its screen; onFullscreenChanged
    /// fires when the USER changes it through the platform's own door, never
    /// for the app's own write (docs/fullscreen-plan.md).
    public void Window(
        string? title = null, double? width = null, double? height = null,
        bool? vetoClose = null, uint? panes = null, bool? dirty = null,
        bool? rememberFrame = null,
        double? inset = null, SectionsPresentation? sectionsPresentation = null,
        Appearance? appearance = null, bool? fullscreen = null,
        Action<Tx>? onCloseRequested = null, Action<Tx>? onClosed = null,
        Action<Tx, string, UndoDelta>? onUndone = null,
        Action<Tx, string, UndoDelta>? onRedone = null,
        Action<Tx, bool>? onFullscreenChanged = null,
        MenuItem[]? menus = null, ulong id = 0,
        bool? newDocument = null, Action<Tx>? onNewDocument = null,
        Action<Tx, List<ulong>>? onDocumentsCloseRequested = null,
        Action<Tx, ulong, List<ulong>>? onDocumentsDetached = null)
    {
        if (title is { } t) Records.Add(KayaWire.TxSetWindowTitle(id, t));
        if (width is { } w) Records.Add(KayaWire.TxSetWindowWidth(id, w));
        if (height is { } h) Records.Add(KayaWire.TxSetWindowHeight(id, h));
        if (vetoClose is { } v) Records.Add(KayaWire.TxSetWindowVetoClose(id, v));
        if (panes is { } pn) Records.Add(KayaWire.TxSetWindowPanes(id, pn));
        if (dirty is { } d) Records.Add(KayaWire.TxSetWindowDirty(id, d));
        // The OPT-OUT from window memory (docs/tasks-s4-plan.md P4);
        // inert on the phones.
        if (rememberFrame is { } rf)
            Records.Add(KayaWire.TxSetWindowRememberFrame(id, rf));
        if (inset is { } ins) Records.Add(KayaWire.TxSetWindowInset(id, ins));
        if (sectionsPresentation is { } sp)
            Records.Add(KayaWire.TxSetWindowSectionsPresentation(id, (long)sp));
        // The app's OWN light/dark choice, applied process-wide from the
        // default window (docs/tasks-s2b-plan.md R1-R3).
        if (appearance is { } ap)
            Records.Add(KayaWire.TxSetWindowAppearance(id, (long)ap));
        if (fullscreen is { } fs) Records.Add(KayaWire.TxSetWindowFullscreen(id, fs));
        // The "+" and the three window-level document handlers
        // (docs/doctabs-plan.md §2.3), NOT one-shot.
        if (newDocument is { } nd) Records.Add(KayaWire.TxSetWindowNewDocument(id, nd));
        if (onNewDocument is { } plus) App.newDocument[id] = plus;
        if (onDocumentsCloseRequested is { } closing) App.documentsCloseRequested[id] = closing;
        if (onDocumentsDetached is { } torn) App.documentsDetached[id] = torn;
        if (onCloseRequested is { } r) App.closeRequested[id] = r;
        if (onClosed is { } c) App.windowClosed[id] = c;
        if (onFullscreenChanged is { } fc) App.fullscreenChanged[id] = fc;
        // Each fires every time kaya routes an undo (or a redo) there,
        // with the group's label — EMPTY for a typing episode — and what
        // the core put back. THE DELTA IS THE ONLY NOTIFICATION: applying
        // an inverse is a programmatic write, so the echo doctrine
        // silences every occurrence it would cause. The mirrors are
        // already folded when the handler runs.
        if (onUndone is { } u) App.undone[id] = u;
        if (onRedone is { } re) App.redone[id] = re;
        // menus: appends top-level grouping nodes (Menu or RadioGroup)
        // to this window's command catalog, in order — append-only, at
        // any time.
        if (menus != null)
            foreach (var m in menus)
                Records.Add(KayaWire.TxMenubarAppend(id, m.Id));
    }

    /// Create an auxiliary window (capability-gated: phone hosts reject at
    /// the root). Materializes hidden; MountIn presents it.
    /// onCloseRequested fires per chrome close while vetoClose is armed —
    /// nothing has closed; answer with tx.DestroyWindow to agree. onClosed
    /// fires when the non-veto auxiliary is chrome-closed (informational;
    /// DestroyWindow reconciles) and retires with it.
    public void CreateWindow(
        ulong id, string? title = null, double? width = null, double? height = null,
        bool? vetoClose = null, uint? panes = null, bool? dirty = null,
        bool? rememberFrame = null,
        double? inset = null, SectionsPresentation? sectionsPresentation = null,
        Appearance? appearance = null, bool? fullscreen = null,
        Action<Tx>? onCloseRequested = null, Action<Tx>? onClosed = null,
        Action<Tx, string, UndoDelta>? onUndone = null,
        Action<Tx, string, UndoDelta>? onRedone = null,
        Action<Tx, bool>? onFullscreenChanged = null,
        MenuItem[]? menus = null,
        bool? newDocument = null, Action<Tx>? onNewDocument = null,
        Action<Tx, List<ulong>>? onDocumentsCloseRequested = null,
        Action<Tx, ulong, List<ulong>>? onDocumentsDetached = null,
        ulong? restore = null)
    {
        Records.Add(KayaWire.TxCreateWindow(id));
        // Takes back the session scope the window was saved under (SR9).
        if (restore is { } saved) Kaya.kaya_session_restore(1, saved, id);
        Window(title, width, height, vetoClose, panes, dirty, rememberFrame, inset,
            sectionsPresentation,
            appearance, fullscreen, onCloseRequested, onClosed, onUndone, onRedone,
            onFullscreenChanged, menus, id, newDocument, onNewDocument,
            onDocumentsCloseRequested, onDocumentsDetached);
    }

    /// Request a modal alert (the request/result grammar). The result
    /// handler rides the REQUEST and retires with its one answer — choice
    /// is AlertChoice.Action0, .Action1 or .Cancel, the last of them
    /// every platform-native dismissal. Up to two actions (the platform
    /// floor); the cancel label is required. One alert may be live per
    /// process; show the next from the handler.
    public ulong ShowAlert(
        string title = "", string message = "",
        string? action0 = null, string? action1 = null,
        string? cancel = null, Action<Tx, AlertChoice>? onResult = null,
        ulong window = 0)
    {
        Alive();
        if (App.liveAlert != 0)
            throw new InvalidOperationException($"kaya: cannot show another alert while alert {App.liveAlert} is live");
        if (action1 != null && action0 == null)
            throw new ArgumentException(
                "kaya: action1 without action0 — actions fill in order");
        if (string.IsNullOrEmpty(cancel))
            throw new ArgumentException(
                "kaya: the cancel slot always exists and needs a name — pass cancel:");
        uint actions = action0 == null ? 0u : (action1 == null ? 1u : 2u);
        ulong id = ++App.nextAlert;
        Records.Add(KayaWire.TxShowAlert(
            window, id, actions, title, message,
            action0 ?? "", action1 ?? "", cancel));
        if (onResult != null)
            App.alerts[id] = onResult;
        App.liveAlert = id;
        RollbackActions.Add(() =>
        {
            App.alerts.Remove(id);
            if (App.liveAlert == id) App.liveAlert = 0;
        });
        return id;
    }

    /// docs/toast-plan.md T1-T6, T15.
    public ulong ShowToast(
        string text, string? action = null, bool undo = false,
        ToastDuration duration = ToastDuration.Short,
        Action<Tx, ToastOutcome>? onResult = null, ulong window = 0)
    {
        Alive();
        if (undo && string.IsNullOrEmpty(action))
            throw new ArgumentException(
                "kaya: an undo toast's button needs a label — pass action:");
        uint kind = undo ? KayaWire.ToastActionUndo
            : action == null ? KayaWire.ToastActionNone : KayaWire.ToastActionApp;
        ulong toast = ++App.nextAlert;
        Records.Add(KayaWire.TxShowToast(
            window, toast, (uint)duration, kind, text, action ?? ""));
        if (onResult != null)
            App.toasts[toast] = onResult;
        RollbackActions.Add(() => App.toasts.Remove(toast));
        return toast;
    }

    /// docs/toast-plan.md T5: no answer follows.
    public void DismissToast(ulong toast)
    {
        Alive();
        Records.Add(KayaWire.TxDismissToast(toast));
    }

    /// Post a local notification with a GUEST-CHOSEN id
    /// (docs/tasks-s3-plan.md N1, N2): the alert's grammar without a
    /// window — the platform shows it outside the app. onResult fires
    /// exactly once and retires, with NotificationOutcome.Activated when
    /// the user opened it and .Refused when the platform would not post
    /// it. `at` is a UNIX time in seconds handed to the OS scheduler
    /// where one exists; 0 posts now. `reply` puts a text field on the
    /// notification with that placeholder where the platform draws one
    /// (Capabilities().NotificationReply), and what the user sends answers
    /// NotificationOutcome.Replied (docs/notification-reply-plan.md). Many
    /// may be live at once.
    public ulong ShowNotification(
        ulong notification, string title = "", string body = "",
        ulong at = 0, string reply = "", Action<Tx, NotificationOutcome>? onResult = null)
    {
        if (string.IsNullOrEmpty(title))
            throw new ArgumentException(
                "kaya: a notification needs a title — pass title:");
        if (onResult != null)
            App.notifications[notification] = onResult;
        Records.Add(KayaWire.TxShowNotification(notification, at, title, body, reply));
        return notification;
    }

    /// Withdraw a pending or delivered notification (a reminder that was
    /// cleared). No answer follows; an unknown id is ignored.
    public void CancelNotification(ulong notification)
        => Records.Add(KayaWire.TxCancelNotification(notification));

    /// Ask the platform to show `count` on the app's icon, 0 clearing it
    /// (docs/app-badge-plan.md). Never refused: Caps.Badge says whether a
    /// number will appear.
    public void SetBadge(uint count)
        => Records.Add(KayaWire.TxSetBadge(count));

    /// Ask the platform for files. THE PICK, NOT THE OPEN — the result
    /// carries handles you redeem later (DESIGN.md, File dialogs).
    /// `filters` is advisory on every platform, each entry a (label,
    /// space-separated extensions) pair. onResult fires exactly once and
    /// retires; CANCEL IS THE EMPTY LIST; one dialog is live per process.
    public ulong PickFiles(
        (string Label, string Extensions)[]? filters = null,
        Action<Tx, List<PickedFile>>? onResult = null,
        ulong window = 0,
        FileContent content = FileContent.Any)
        => Pick(true, filters, onResult, window, content);

    /// The single-file spelling. The floor always returns a LIST; this
    /// only asks the platform for one, so the handler receives zero or
    /// one file.
    public ulong PickFile(
        (string Label, string Extensions)[]? filters = null,
        Action<Tx, List<PickedFile>>? onResult = null,
        ulong window = 0,
        FileContent content = FileContent.Any)
        => Pick(false, filters, onResult, window, content);

    ulong Pick(
        bool multiple,
        (string Label, string Extensions)[]? filters,
        Action<Tx, List<PickedFile>>? onResult,
        ulong window,
        FileContent content)
    {
        Alive();
        if (App.liveFileDialog != 0)
            throw new InvalidOperationException($"kaya: cannot show another file dialog while dialog {App.liveFileDialog} is live");
        ulong id = ++App.nextFileDialog;
        Records.Add(KayaWire.TxShowFileDialog(
            window, id, multiple ? 1u : 0u, (uint)content, FilterValues(filters)));
        if (onResult != null)
            App.fileDialogs[id] = onResult;
        TrackFileDialog(id);
        return id;
    }

    /// Ask the platform WHERE TO SAVE — the picker's twin, out of the same
    /// one-live-dialog slot, so a save and a pick cannot overlap
    /// (docs/save-plan.md D2). `suggestedName` is only what the dialog
    /// OPENS with: read the name you GOT. CANCEL IS null, onResult fires
    /// once and retires, and WHAT YOU GET BACK OPENS EMPTY — a destination
    /// may not exist yet, so the handle's Open CREATES (D1).
    public ulong SaveFile(
        string suggestedName,
        (string Label, string Extensions)[]? filters = null,
        Action<Tx, PickedFile?>? onResult = null,
        ulong window = 0)
    {
        Alive();
        if (App.liveFileDialog != 0)
            throw new InvalidOperationException($"kaya: cannot show another file dialog while dialog {App.liveFileDialog} is live");
        // ONE ID SPACE AND ONE TABLE, shared with the picker: a second
        // counter would mint an id the picker had already used.
        ulong id = ++App.nextFileDialog;
        Records.Add(KayaWire.TxShowSaveDialog(
            window, id, suggestedName, FilterValues(filters)));
        if (onResult != null)
            // The narrowing lives at the REGISTRATION, so the dispatch
            // loop's one-shot removal serves both kinds unchanged.
            App.fileDialogs[id] = (tx, files) =>
                onResult(tx, files.Count == 0 ? (PickedFile?)null : files[0]);
        TrackFileDialog(id);
        return id;
    }

    void TrackFileDialog(ulong id)
    {
        App.liveFileDialog = id;
        RollbackActions.Add(() =>
        {
            App.fileDialogs.Remove(id);
            if (App.liveFileDialog == id) App.liveFileDialog = 0;
        });
    }

    /// The advisory filters' wire shape, shared by both dialog kinds:
    /// alternating Str values, a label then its space-separated
    /// extensions. One encoder because the core validates one encoding.
    static object[] FilterValues((string Label, string Extensions)[]? filters)
    {
        var values = new List<object>();
        foreach (var f in filters ?? Array.Empty<(string, string)>())
        {
            values.Add(f.Label);
            values.Add(f.Extensions);
        }
        return values.ToArray();
    }

    // --- The clipboard (DESIGN.md, Clipboard). A clip is ONE item
    // available in several types, and kaya DERIVES NOTHING between
    // representations.

    /// Begin a clip: fill in as many representations as the app wants
    /// to offer, and Send puts it on the system clipboard.
    public CopyRef Copy() => new CopyRef(this);

    /// Begin the privileged read. Asking without a gesture is expensive
    /// on every platform: iOS 16 PROMPTS when the content came from
    /// another app and blocks until the user answers, Android returns
    /// nothing unless the app has focus, and Wayland delivers no offer
    /// to an unfocused client. Never implement Paste with this — that is
    /// the Paste command, and it is free.
    public ClipReadRef ReadClipboard() => new ClipReadRef(this, ++App.nextClipboardRead);

    /// Declare what a widget takes from a paste — the closed kinds by
    /// name ("text", "html", "image", "files") plus any custom format ids.
    ///
    /// DECLARING IS HOW AN APP OVERRIDES THE DEFAULT: a widget that
    /// declares nothing gets the platform's own insertion and reports it
    /// through the ordinary change path.
    public void SetAccepts(Widget w, params string[] kinds) =>
        Records.Add(KayaWire.TxSetAccepts(w.Id, AcceptList(kinds)));

    /// Take pasted content at a live widget. COSTS NOTHING ON ANY
    /// PLATFORM, unlike ReadClipboard: a paste is a user gesture, so it is
    /// its own authorisation. Only fires for a widget that declared what
    /// it accepts.
    public void OnPaste(Widget w, Action<Tx, Representation> handler) =>
        App.widgetPastes[w.Id] = handler;

    /// A paste onto a stamped copy: the handler also receives the copy's
    /// key path, outermost first.
    public void OnPaste(Node n, Action<Tx, List<object>, Representation> handler) =>
        App.nodePastes[n.Id] = handler;

    /// DECLARE what a widget hands over when dragged: a clip in the copy
    /// chain's own shapes plus the operations it allows
    /// (docs/dnd-plan.md D1). Declare() sends it; an EMPTY chain
    /// withdraws, which is how a same-app move removes its source.
    public DragRef Draggable(Widget w) => new DragRef(this, w.Id);

    /// DECLARE that a widget receives drops, performing these operations;
    /// naming NONE withdraws it. WHAT it takes is its SetAccepts list,
    /// which must be declared first — a destination has one vocabulary,
    /// not two.
    public void SetDropTarget(Widget w, params Op[] ops)
    {
        uint mask = 0;
        foreach (var op in ops) mask |= (uint)op;
        Records.Add(KayaWire.TxSetDropTarget(w.Id, mask, 0, Array.Empty<object>()));
    }

    /// Rows of this live For drag within their own collection
    /// (docs/dnd-plan.md D8): the landing arrives at OnDrop on the For's
    /// own container and the app confirms with a move.
    public void SetReorderable(Widget container, bool enabled) =>
        Records.Add(KayaWire.TxSetReorderable(container.Id, enabled ? 1u : 0u));

    /// Take dropped content at a live widget, or a reorderable For's
    /// landings (docs/dnd-plan.md D8). Only fires for a widget that
    /// declared SetDropTarget over an accept list.
    public void OnDrop(Widget w, Action<Tx, Dropped> handler) =>
        App.widgetDrops[w.Id] = handler;

    /// A drag that began at this widget has ended: null is a cancelled or
    /// refused drag, not an error.
    public void OnDragEnded(Widget w, Action<Tx, Op?> handler) =>
        App.dragEnded[w.Id] = handler;

    /// ONE STAMPED COPY's drag declaration (docs/dnd-plan.md §4): the
    /// template node and the copy's keys, outermost first. The per-row
    /// payload an app declares after the row's insert; it overrides the
    /// template's own for that copy and follows it through a re-stamp.
    public DragRef DraggableAt(Node n, object[] keys) =>
        new DragRef(this, n.Id, keys);

    /// DraggableAt's twin: ONE stamped copy receives drops with these
    /// operations, taking what the template's SetAccepts names.
    public void SetDropTargetAt(Node n, object[] keys, params Op[] ops)
    {
        uint mask = 0;
        foreach (var op in ops) mask |= (uint)op;
        Records.Add(KayaWire.TxSetDropTarget(n.Id, mask, (uint)keys.Length, keys));
    }

    /// A drop on a stamped copy: the handler also receives the copy's key
    /// path, outermost first.
    public void OnDrop(Node n, Action<Tx, List<object>, Dropped> handler) =>
        App.nodeDrops[n.Id] = handler;

    /// A stamped copy of this node — a reorderable row is one — finished
    /// its drag; the copy's keys first.
    public void OnDragEnded(Node n, Action<Tx, List<object>, Op?> handler) =>
        App.nodeDragEnded[n.Id] = handler;

    /// Join an accept list: the closed kinds by name plus any custom ids,
    /// space separated. Ids reach every platform's registry verbatim, so
    /// they carry no spaces — which is what makes the join unambiguous.
    internal static string AcceptList(IEnumerable<string> kinds)
    {
        foreach (var kind in kinds)
            if (string.IsNullOrEmpty(kind) || kind.Contains(' '))
                throw new ArgumentException(
                    $"kaya: \"{kind}\" is not an accept-list entry — the closed "
                    + "kinds are \"text\", \"html\", \"image\" and \"files\", and a "
                    + "custom format id reaches the platform's own registry "
                    + "verbatim, so it carries no spaces");
        return string.Join(" ", kinds);
    }

    /// Close and forget an auxiliary window — also the veto grammar's
    /// confirmation and the reconciliation after a chrome close.
    public void DestroyWindow(ulong id) => Records.Add(KayaWire.TxDestroyWindow(id));

    /// Push a navigation entry onto the primary surface's stack (entry ids
    /// are guest-allocated in the shared surface namespace). Materializes
    /// covered; MountIn presents it. onPopped fires when the user's back
    /// affordance pops THIS entry natively — post-fact, one-shot, and a
    /// programmatic PopEntry does not fire it. onBackRequested fires per
    /// back request while interceptBack is armed; nothing has popped.
    public void PushEntry(
        ulong id, string? title = null, bool? interceptBack = null,
        Action<Tx>? onPopped = null, Action<Tx>? onBackRequested = null,
        ulong window = 0)
    {
        Records.Add(KayaWire.TxPushEntry(window, id));
        if (title is { } t) Records.Add(KayaWire.TxSetEntryTitle(id, t));
        if (interceptBack is { } i) Records.Add(KayaWire.TxSetEntryInterceptBack(id, i));
        if (onPopped is { } p) App.entryPopped[id] = p;
        if (onBackRequested is { } b) App.backRequested[id] = b;
    }

    /// Pop the window's top navigation entry and forget its tree —
    /// also the back-veto grammar's confirmation after
    /// OnBackRequested. Popping an empty stack is a scene error.
    public void PopEntry(ulong window = 0) => Records.Add(KayaWire.TxPopEntry(window));

    /// Request a sheet over `parent` — a window (0, the primary) or a
    /// LIVE SHEET, the chain (docs/sheet-plan.md): a modal hosting a
    /// root, presented by MountIn. Sheet ids are guest-allocated in the
    /// shared surface namespace. onDismissed fires when the user's
    /// cancel path closes THIS sheet natively — post-fact, one-shot, and
    /// a programmatic DismissSheet does not fire it. onDismissRequested
    /// fires per cancel while interceptDismiss is armed; nothing has gone.
    /// `detent:` is the height the phones open it at; the desktops ignore it.
    public void PresentSheet(
        ulong id, string? title = null, bool? interceptDismiss = null,
        Detent? detent = null, Action<Tx>? onDismissed = null,
        Action<Tx>? onDismissRequested = null, ulong parent = 0)
    {
        Records.Add(KayaWire.TxPresentSheet(parent, id));
        if (title is { } t) Records.Add(KayaWire.TxSetSheetTitle(id, t));
        if (interceptDismiss is { } i) Records.Add(KayaWire.TxSetSheetInterceptDismiss(id, i));
        if (detent is { } d) Records.Add(KayaWire.TxSetSheetDetent(id, (long)d));
        if (onDismissed is { } p) App.sheetDismissed[id] = p;
        if (onDismissRequested is { } b) App.dismissRequested[id] = b;
    }

    /// Dismiss a live sheet and forget its tree, child sheets with it —
    /// also the dismiss-veto grammar's confirmation after
    /// OnDismissRequested. An unknown sheet is a scene error.
    public void DismissSheet(ulong id) => Records.Add(KayaWire.TxDismissSheet(id));

    /// Append a section to the window's section set (ids guest-allocated
    /// in the shared surface namespace). Append-only, and every section's
    /// root is retained while covered — switching is SELECTION, not
    /// lifecycle; MountIn fills its pane. onSelected fires each time the
    /// USER switches to it, post-fact and NOT one-shot; a programmatic
    /// SelectSection does not fire it. `symbol:` is its SEMANTIC ICON,
    /// `badge:` the COUNT on the item (docs/tasks-s2-plan.md T2) — a
    /// number or a Signal holding one; zero clears.
    public void AddSection(
        ulong id, string? title = null, Symbol? symbol = null,
        double? badge = null, Signal? badgeSignal = null,
        Action<Tx>? onSelected = null, ulong window = 0)
    {
        Records.Add(KayaWire.TxAddSection(window, id));
        if (title is { } t) Records.Add(KayaWire.TxSetSectionTitle(id, t));
        if (symbol is Symbol s)
            Records.Add(KayaWire.TxSetSectionSymbol(id, (long)s));
        if (badge is double b) Records.Add(KayaWire.TxSetSectionBadge(id, b));
        if (badgeSignal is { } bs)
            Records.Add(KayaWire.TxBindSectionBadge(id, bs.Id));
        if (onSelected is { } fn) App.sectionSelected[id] = fn;
    }

    /// Select a section programmatically: configuration, never echoes
    /// onSelected (the echo doctrine).
    public void SelectSection(ulong id, ulong window = 0) =>
        Records.Add(KayaWire.TxSelectSection(window, id));

    /// Add a document to a window (docs/doctabs-plan.md §2; ids
    /// guest-allocated in the shared surface namespace); MountIn fills it,
    /// and the first a window gets is active. onSelected fires each time the
    /// USER makes it active; onCloseRequested per user close while
    /// interceptClose is armed, with nothing closed — answer with
    /// CloseDocument; onClosed when the user closed it unarmed, one-shot;
    /// onMoved(window, index) when the user drags it. A programmatic select
    /// or close fires none of them. The props are UpdateDocument's.
    public void AddDocument(
        ulong id, string? title = null, Signal? titleSignal = null,
        string? tooltip = null, bool? dirty = null, Signal? dirtySignal = null,
        bool? interceptClose = null,
        Action<Tx>? onSelected = null, Action<Tx>? onCloseRequested = null,
        Action<Tx>? onClosed = null, Action<Tx, ulong, uint>? onMoved = null,
        ulong window = 0, ulong? restore = null)
    {
        Records.Add(KayaWire.TxAddDocument(window, id));
        // Takes back the session scope the document was saved under (SR9).
        if (restore is { } saved) Kaya.kaya_session_restore(2, saved, id);
        UpdateDocument(id, title, titleSignal, tooltip, dirty, dirtySignal, interceptClose);
        if (onSelected is { } s) App.documentSelected[id] = s;
        if (onCloseRequested is { } r) App.documentCloseRequested[id] = r;
        if (onClosed is { } c) App.documentClosed[id] = c;
        if (onMoved is { } m) App.documentMoved[id] = m;
    }

    /// A document's props after its AddDocument: a constant or a Signal.
    public void UpdateDocument(
        ulong id, string? title = null, Signal? titleSignal = null,
        string? tooltip = null, bool? dirty = null, Signal? dirtySignal = null,
        bool? interceptClose = null)
    {
        if (title is { } t) Records.Add(KayaWire.TxSetDocumentTitle(id, t));
        if (titleSignal is { } ts) Records.Add(KayaWire.TxBindDocumentTitle(id, ts.Id));
        if (tooltip is { } tip) Records.Add(KayaWire.TxSetDocumentTooltip(id, tip));
        if (dirty is { } d) Records.Add(KayaWire.TxSetDocumentDirty(id, d));
        if (dirtySignal is { } ds) Records.Add(KayaWire.TxBindDocumentDirty(id, ds.Id));
        if (interceptClose is { } i) Records.Add(KayaWire.TxSetDocumentInterceptClose(id, i));
    }

    /// Make a document the active one: configuration, never echoes onSelected.
    public void SelectDocument(ulong id) => Records.Add(KayaWire.TxSelectDocument(id));

    /// Close a document and forget its tree — also the close-veto grammar's
    /// confirmation after onCloseRequested. Never echoes onClosed. A window
    /// left with no documents closes.
    public void CloseDocument(ulong id) => Records.Add(KayaWire.TxCloseDocument(id));

    /// Declare a shared region of a window at `edge` (docs/doctabs-plan.md
    /// §1.7): a surface every document shares, filled by MountIn. One per
    /// edge, after a document.
    public void AddRegion(ulong id, RegionEdge edge, ulong window = 0) =>
        Records.Add(KayaWire.TxAddRegion(window, id, (uint)edge));

    // --- Menus: the command vocabulary (DESIGN.md, Menus). Children are
    // arguments (evaluated first, unanchored), the grouping construct
    // appends them, and the window construct's menus: parameter is the bar
    // anchor. Items are live-zone only.

    MenuItem NewMenuItem(uint kind, TextSource? label)
    {
        if (App.TplDepth > 0)
            throw new InvalidOperationException(
                "kaya: menu items are live — build the context catalog in the "
                + "live zone (tx.ContextCatalog) and attach it inside the "
                + "template with Tpl.ContextMenu");
        var m = App.NextMenuItem();
        Records.Add(KayaWire.TxMenuItemCreate(m.Id, kind));
        if (label is { } l)
            MenuLabel(m, l);
        return m;
    }

    void MenuLabel(MenuItem m, TextSource label)
    {
        if (label.Bind is Signal s)
            Records.Add(KayaWire.TxBindMenuLabel(m.Id, s.Id));
        else
            Records.Add(KayaWire.TxSetMenuLabel(m.Id, label.Text!));
    }

    void MenuEnabled(MenuItem m, BoolSource enabled)
    {
        if (enabled.Bind is Signal s)
            Records.Add(KayaWire.TxBindMenuEnabled(m.Id, s.Id));
        else
            Records.Add(KayaWire.TxSetMenuEnabled(m.Id, enabled.Value));
    }

    void MenuChecked(MenuItem m, BoolSource isChecked)
    {
        if (isChecked.Bind is Signal s)
            Records.Add(KayaWire.TxBindMenuChecked(m.Id, s.Id));
        else
            Records.Add(KayaWire.TxSetMenuChecked(m.Id, isChecked.Value));
    }

    void MenuValue(MenuItem m, IndexSource value)
    {
        if (value.Bind is Signal s)
            Records.Add(KayaWire.TxBindMenuValue(m.Id, s.Id));
        else
            Records.Add(KayaWire.TxSetMenuValue(m.Id, value.Value));
    }

    // The tail every item kind shares: `symbol` rides here beside `icon`,
    // so no kind can forget one of them.
    void MenuTail(MenuItem m, BoolSource? enabled, byte[]? icon, Symbol? symbol = null)
    {
        if (enabled is { } e) MenuEnabled(m, e);
        if (icon != null) Records.Add(KayaWire.TxSetMenuIcon(m.Id, Kaya.RegisterBlob(icon)));
        if (symbol is Symbol s) MenuSymbol(m, s);
    }

    void MenuSymbol(MenuItem m, Symbol symbol) =>
        Records.Add(KayaWire.TxSetMenuSymbol(m.Id, (long)symbol));

    void MenuAppendAll(MenuItem parent, MenuItem[]? children)
    {
        if (children == null)
            return;
        foreach (var child in children)
            Records.Add(KayaWire.TxMenuItemAppend(parent.Id, child.Id));
    }

    // A NAMED VOCABULARY FOR THE CLOSED HALF of the accept list, because
    // A MISTYPED BARE STRING IS SILENT: it becomes a custom format id no
    // clipboard will ever offer, so Paste stays dead and the paste hook
    // never fires, with nothing to see anywhere.
    public const string AcceptText = "text";
    public const string AcceptHtml = "html";
    public const string AcceptImage = "image";
    public const string AcceptFiles = "files";

    /// An action — a leaf command firing exactly one menu_activated
    /// occurrence for a menu click OR its shortcut. The shortcut is
    /// canonicalized by the binding's one parser; the root judges its
    /// anchor (window catalogs only).
    public MenuItem Item(TextSource label, string? shortcut = null,
        BoolSource? enabled = null, byte[]? icon = null, Symbol? symbol = null,
        bool primary = false, MenuRole? role = null, Action<Tx>? onActivate = null,
        Swipe? swipe = null)
    {
        var m = NewMenuItem(KayaWire.MenuKindAction, label);
        if (shortcut != null) Records.Add(KayaWire.TxSetMenuShortcut(m.Id, shortcut));
        if (role is MenuRole named) Records.Add(KayaWire.TxSetMenuRole(m.Id, named.Name()));
        if (swipe is Swipe edge) Records.Add(KayaWire.TxSetMenuSwipe(m.Id, (long)edge));
        MenuTail(m, enabled, icon, symbol);
        if (primary) Records.Add(KayaWire.TxSetMenuPrimary(m.Id, true));
        if (onActivate != null) App.menuActivated[m.Id] = onActivate;
        return m;
    }

    /// The template-node flavor: an item attached to a stamped copy
    /// (tx.ContextCatalog + Tpl.ContextMenu) reports the copy's key
    /// path, outermost first. Context items take no shortcuts
    /// (root-checked).
    public MenuItem Item(TextSource label, Action<Tx, List<object>> onActivate,
        BoolSource? enabled = null, byte[]? icon = null, Symbol? symbol = null,
        Swipe? swipe = null)
    {
        var m = NewMenuItem(KayaWire.MenuKindAction, label);
        if (swipe is Swipe edge) Records.Add(KayaWire.TxSetMenuSwipe(m.Id, (long)edge));
        MenuTail(m, enabled, icon, symbol);
        App.menuActivatedNode[m.Id] = onActivate;
        return m;
    }

    /// A toggle — a stateful leaf reusing the Checkbox contract: user
    /// flips emit menu_toggled (the handler receives the new state);
    /// programmatic isChecked writes are QUIET (the echo doctrine).
    public MenuItem Toggle(TextSource label, BoolSource? isChecked = null,
        BoolSource? enabled = null, byte[]? icon = null, Symbol? symbol = null,
        string? shortcut = null, Action<Tx, bool>? onToggle = null)
    {
        var m = NewMenuItem(KayaWire.MenuKindToggle, label);
        if (isChecked is { } c) MenuChecked(m, c);
        if (shortcut != null) Records.Add(KayaWire.TxSetMenuShortcut(m.Id, shortcut));
        MenuTail(m, enabled, icon, symbol);
        if (onToggle != null) App.menuToggled[m.Id] = onToggle;
        return m;
    }

    /// The template-node flavor of Toggle: the copy's keys, then the
    /// new state.
    public MenuItem Toggle(TextSource label, Action<Tx, List<object>, bool> onToggle,
        BoolSource? isChecked = null, BoolSource? enabled = null, byte[]? icon = null,
        Symbol? symbol = null)
    {
        var m = NewMenuItem(KayaWire.MenuKindToggle, label);
        if (isChecked is { } c) MenuChecked(m, c);
        MenuTail(m, enabled, icon, symbol);
        App.menuToggledNode[m.Id] = onToggle;
        return m;
    }

    /// One labeled radio option, appended in declaration order — the
    /// order IS the index vocabulary the group's value selects over.
    public MenuItem Option(TextSource label, BoolSource? enabled = null,
        byte[]? icon = null, Symbol? symbol = null, string? shortcut = null)
    {
        var m = NewMenuItem(KayaWire.MenuKindRadioOption, label);
        if (shortcut != null) Records.Add(KayaWire.TxSetMenuShortcut(m.Id, shortcut));
        MenuTail(m, enabled, icon, symbol);
        return m;
    }

    /// Native grouping chrome: no label, no props, no handler.
    public MenuItem Separator() => NewMenuItem(KayaWire.MenuKindSeparator, null);

    /// A menu grouping node — at bar level (seat it through the window
    /// construct's menus: parameter) or nested (pass it in a parent's
    /// items:). Children arrive as arguments, already created; the
    /// menu appends them in order. Disabling a menu disables its
    /// subtree (the inherited-disabled contract).
    public MenuItem Menu(TextSource label, BoolSource? enabled = null,
        byte[]? icon = null, Symbol? symbol = null, MenuItem[]? items = null,
        bool keyboardBar = false)
    {
        var m = NewMenuItem(KayaWire.MenuKindMenu, label);
        MenuAppendAll(m, items);
        MenuTail(m, enabled, icon, symbol);
        if (keyboardBar) Records.Add(KayaWire.TxSetMenuKeyboardBar(m.Id, true));
        return m;
    }

    /// Reopen a RETAINED menu item — the append-at-any-time
    /// discipline: tx.Menu(file, label: "Document", items: new[] {
    /// publish }). Props mutate freely on every kind the prop applies
    /// to (the root judges kind and anchor rules); programmatic
    /// isChecked/value writes are configuration and stay QUIET.
    public void Menu(MenuItem item, TextSource? label = null,
        BoolSource? enabled = null, BoolSource? isChecked = null,
        IndexSource? value = null, byte[]? icon = null, Symbol? symbol = null,
        bool? primary = null, string? shortcut = null, MenuRole? role = null,
        MenuItem[]? items = null, bool? keyboardBar = null)
    {
        MenuAppendAll(item, items);
        if (label is { } l) MenuLabel(item, l);
        if (enabled is { } e) MenuEnabled(item, e);
        if (isChecked is { } c) MenuChecked(item, c);
        if (value is { } v) MenuValue(item, v);
        if (icon != null) Records.Add(KayaWire.TxSetMenuIcon(item.Id, Kaya.RegisterBlob(icon)));
        if (symbol is Symbol sym) MenuSymbol(item, sym);
        if (primary is { } p) Records.Add(KayaWire.TxSetMenuPrimary(item.Id, p));
        if (shortcut != null) Records.Add(KayaWire.TxSetMenuShortcut(item.Id, shortcut));
        if (role is MenuRole named) Records.Add(KayaWire.TxSetMenuRole(item.Id, named.Name()));
        if (keyboardBar is { } k) Records.Add(KayaWire.TxSetMenuKeyboardBar(item.Id, k));
    }

    /// A radio group — the Choice contract with the platform's checkmark
    /// idiom, admissible wherever a menu grouping node is. options: only
    /// Option children (the closed grammar, root-checked); value is the
    /// selected 0-based index (programmatic writes are quiet); onSelect
    /// receives each USER pick's new index.
    public MenuItem RadioGroup(TextSource label, MenuItem[] options,
        IndexSource? value = null, BoolSource? enabled = null, byte[]? icon = null,
        Symbol? symbol = null, Action<Tx, int>? onSelect = null)
    {
        var m = NewMenuItem(KayaWire.MenuKindRadioGroup, label);
        MenuAppendAll(m, options);
        if (value is { } v) MenuValue(m, v);
        MenuTail(m, enabled, icon, symbol);
        if (onSelect != null) App.menuSelected[m.Id] = onSelect;
        return m;
    }

    /// The template-node flavor of RadioGroup: the copy's keys, then
    /// the new index.
    public MenuItem RadioGroup(TextSource label, MenuItem[] options,
        Action<Tx, List<object>, int> onSelect, IndexSource? value = null,
        BoolSource? enabled = null, byte[]? icon = null, Symbol? symbol = null)
    {
        var m = NewMenuItem(KayaWire.MenuKindRadioGroup, label);
        MenuAppendAll(m, options);
        if (value is { } v) MenuValue(m, v);
        MenuTail(m, enabled, icon, symbol);
        App.menuSelectedNode[m.Id] = onSelect;
        return m;
    }

    /// A context menu on a LIVE widget: the same item vocabulary
    /// scoped to a NOUN, with the platform's own gesture (right-click,
    /// long-press). Calling it again appends more roots. The editable
    /// text controls (entry, textarea) reject attachment at the root;
    /// context items take no shortcuts.
    public void ContextMenu(Widget target, params MenuItem[] items)
    {
        foreach (var item in items)
            Records.Add(KayaWire.TxContextAttach(target.Id, item.Id));
    }

    /// Build a context catalog UNANCHORED — free root items for a
    /// template-node anchor (menu items are live and shared across
    /// stamped copies): Tpl.ContextMenu attaches it inside the
    /// template, and each activation carries the copy's key path.
    public ContextCatalog ContextCatalog(params MenuItem[] items) => new(items);

    /// Mount a root into a specific window; mounting presents an
    /// auxiliary.
    public void MountIn(ulong window, Widget root) =>
        Records.Add(KayaWire.TxMount(window, root.Id));

    /// The window's DOCK, the surface under every pane and above a phone's
    /// tab bar (docs/styling-pass-plan.md Y8): `dock` is a fresh surface id
    /// and `body` builds the root it shows, returning it with a value that
    /// comes back out. One per window. `player` is the player the dock
    /// shows (docs/media-player-plan.md M17).
    public T Dock<T>(ulong dock, Func<(Widget Root, T Value)> body, ulong window = 0, Player? player = null)
    {
        Records.Add(KayaWire.TxAttachDock(window, dock));
        if (player is { } shown) Records.Add(KayaWire.TxSetDockPlayer(dock, shown.Id));
        var (root, value) = body();
        MountIn(dock, root);
        return value;
    }

    public void Dock(ulong dock, Func<Widget> body, ulong window = 0, Player? player = null) =>
        Dock<object?>(dock, () => (body(), null), window, player);

    public void Mount(Widget root) => Records.Add(KayaWire.TxMount(0, root.Id));
}

/// A template body: the same declaration vocabulary with template-node
/// ids, plus element bindings.
sealed class Tpl
{
    readonly Tx tx;

    internal Tpl(Tx enclosing) => tx = enclosing;

    // INTERNAL, for KayaRecords.CollectionOf(this Tpl). Not public — a
    // guest that reached the live zone from inside a template would cross
    // zones.
    internal Tx Tx => tx;

    public Node Widget(uint kind)
    {
        var n = tx.App.NextNode();
        tx.Records.Add(KayaWire.TxCreateWidget(n.Id, kind));
        tx.AutoParent(n.Id);
        return n;
    }

    /// PRIVATE, and the visibility is the point: both zones' spellings
    /// read `.SetText(` and only the receiver's TYPE tells them apart,
    /// which no sweep over a guest can see — so the template one is not
    /// spellable and the compiler holds the line a regex could not (F3,
    /// docs/tpl-props-plan.md). KEEP IT PRIVATE.
    void SetText(Node n, string text) => tx.Records.Add(KayaWire.TxSetText(n.Id, text));

    /// Bind text to the element of the enclosing For, `level` Fors up
    /// (0 = nearest).
    public void BindTextElement(Node n, uint level = 0) =>
        tx.Records.Add(KayaWire.TxBindTextElement(n.Id, level));

    /// Bind a label's text to one field of the element; Field<string>
    /// only — the token pins the type at compile time.
    public void BindTextField(Node n, uint level, Field<string> f) =>
        tx.Records.Add(KayaWire.TxBindTextElement(n.Id, level, f.Index));

    public void BindCheckedField(Node n, uint level, Field<bool> f) =>
        tx.Records.Add(KayaWire.TxBindCheckedElement(n.Id, level, f.Index));

    /// Bind an image's source to one field of the element;
    /// Field<byte[]> only — the token pins the type at compile time.
    public void BindSourceField(Node n, uint level, Field<byte[]> f) =>
        tx.Records.Add(KayaWire.TxBindSourceElement(n.Id, level, f.Index));

    /// Bind a `rich` textarea's document to one Document field of the
    /// element. LEVEL 0 ONLY: the fold names the row by the occurrence's
    /// own last key (docs/rich-text-plan.md §19). PRIVATE, because the
    /// root refuses `document` unless `rich` was declared first — the
    /// pair is spellable only through Textarea(Field&lt;Document&gt;).
    void BindDocumentField(Node n, Field<Document> f)
    {
        if (tx.App.OpenFors.Count > 0)
            tx.App.DocumentBinds[n.Id] = (tx.App.OpenFors[^1], f.Index);
        tx.Records.Add(KayaWire.TxBindDocumentElement(n.Id, 0, f.Index));
    }

    /// Bind a slider's, progress bar's or choice widget's value to one
    /// field of the element; Field&lt;double&gt; only. A choice's 0-based
    /// index rides a `double` record field too: `value` is an F64 prop
    /// and the root compares a bound field's declared type against the
    /// prop's exactly, so a Field&lt;long&gt; is rejected at declaration
    /// however integral the index is.
    /// Binds a date picker's value to one field of the element;
    /// Field&lt;DateOnly&gt; only, which is what keeps a picker off the long
    /// field it shares a wire tag with (docs/datetime-plan.md D10).
    public void BindDateField(Node n, uint level, Field<DateOnly> f) =>
        tx.Records.Add(KayaWire.TxBindDateElement(n.Id, level, f.Index));

    /// Binds a time picker's value to one field of the element;
    /// Field&lt;TimeOnly&gt; only.
    public void BindTimeField(Node n, uint level, Field<TimeOnly> f) =>
        tx.Records.Add(KayaWire.TxBindTimeElement(n.Id, level, f.Index));

    /// Binds a colour picker's value to one field of the element;
    /// Field&lt;Color&gt; only.
    public void BindColorField(Node n, uint level, Field<Color> f) =>
        tx.Records.Add(KayaWire.TxBindColorElement(n.Id, level, f.Index));

    public void BindValueField(Node n, uint level, Field<double> f) =>
        tx.Records.Add(KayaWire.TxBindValueElement(n.Id, level, f.Index));

    /// A template node's flex weight within its enclosing row or column —
    /// kind-agnostic, as the live Tx.SetGrow is. A floor setter and not a
    /// `grow:` argument: a template constructor's arguments are its
    /// per-copy SOURCES, and grow is one value for every copy.
    public void SetGrow(Node n, double weight) =>
        tx.Records.Add(KayaWire.TxSetGrow(n.Id, weight));

    /// A stamped copy's accessibility IDENTIFIER: the stable authored key
    /// assistive tooling and UI automation address it by, and which is
    /// NEVER spoken. Universal, in both zones. A CONST OR SIGNAL GIVES
    /// EVERY COPY THE SAME KEY, and nothing catches the collision — source
    /// it from a field the row carries when automation must tell the
    /// copies apart.
    public void SetA11yId(Node n, string id) =>
        tx.Records.Add(KayaWire.TxSetA11yId(n.Id, id));

    public void SetA11yId(Node n, Signal s) =>
        tx.Records.Add(KayaWire.TxBindA11yId(n.Id, s.Id));

    public void SetA11yId(Node n, Field<string> f, uint level = 0) =>
        tx.Records.Add(KayaWire.TxBindA11yIdElement(n.Id, level, f.Index));

    /// What an assistive client SPEAKS for a stamped copy. Universal.
    /// Leave it unset to keep whatever the platform derives from the
    /// control's own content. THE FIELD ARM IS THE CASE THIS ZONE EXISTS
    /// FOR: one label per copy, so a list of images does not speak as N
    /// unlabelled images.
    public void SetA11yLabel(Node n, string label) =>
        tx.Records.Add(KayaWire.TxSetA11yLabel(n.Id, label));

    public void SetA11yLabel(Node n, Signal s) =>
        tx.Records.Add(KayaWire.TxBindA11yLabel(n.Id, s.Id));

    public void SetA11yLabel(Node n, Field<string> f, uint level = 0) =>
        tx.Records.Add(KayaWire.TxBindA11yLabelElement(n.Id, level, f.Index));

    /// What a stamped range's low thumb speaks (docs/range-plan.md §8 ruling 2).
    public void SetLowLabel(Node n, string label) =>
        tx.Records.Add(KayaWire.TxSetLowLabel(n.Id, label));

    public void SetLowLabel(Node n, Signal s) =>
        tx.Records.Add(KayaWire.TxBindLowLabel(n.Id, s.Id));

    public void SetLowLabel(Node n, Field<string> f, uint level = 0) =>
        tx.Records.Add(KayaWire.TxBindLowLabelElement(n.Id, level, f.Index));

    /// What a stamped range's high thumb speaks (docs/range-plan.md §8 ruling 2).
    public void SetHighLabel(Node n, string label) =>
        tx.Records.Add(KayaWire.TxSetHighLabel(n.Id, label));

    public void SetHighLabel(Node n, Signal s) =>
        tx.Records.Add(KayaWire.TxBindHighLabel(n.Id, s.Id));

    public void SetHighLabel(Node n, Field<string> f, uint level = 0) =>
        tx.Records.Add(KayaWire.TxBindHighLabelElement(n.Id, level, f.Index));

    /// A stamped copy's HELP TEXT (Tx.SetHelp). THE FIELD ARM IS THE
    /// CASE THIS ZONE EXISTS FOR: one sentence per copy, sourced from the
    /// row's own field.
    public void SetHelp(Node n, string text) =>
        tx.Records.Add(KayaWire.TxSetHelp(n.Id, text));

    public void SetHelp(Node n, Signal s) =>
        tx.Records.Add(KayaWire.TxBindHelp(n.Id, s.Id));

    public void SetHelp(Node n, Field<string> f, uint level = 0) =>
        tx.Records.Add(KayaWire.TxBindHelpElement(n.Id, level, f.Index));

    /// A stamped field's PROMPT while it is empty (Tx.SetPlaceholder).
    public void SetPlaceholder(Node n, string text) =>
        tx.Records.Add(KayaWire.TxSetPlaceholder(n.Id, text));

    public void SetPlaceholder(Node n, Signal s) =>
        tx.Records.Add(KayaWire.TxBindPlaceholder(n.Id, s.Id));

    public void SetPlaceholder(Node n, Field<string> f, uint level = 0) =>
        tx.Records.Add(KayaWire.TxBindPlaceholderElement(n.Id, level, f.Index));

    /// A stamped link's DESTINATION (Tx.SetHref).
    public void SetHref(Node n, string url) =>
        tx.Records.Add(KayaWire.TxSetHref(n.Id, url));

    public void SetHref(Node n, Signal s) =>
        tx.Records.Add(KayaWire.TxBindHref(n.Id, s.Id));

    public void SetHref(Node n, Field<string> f, uint level = 0) =>
        tx.Records.Add(KayaWire.TxBindHrefElement(n.Id, level, f.Index));

    /// A stamped copy's cross-axis stretch (Tx.SetFill).
    public void SetFill(Node n, bool on) =>
        tx.Records.Add(KayaWire.TxSetFill(n.Id, on));

    /// A stamped overlay's place (Tx.SetPlace).
    public void SetPlace(Node n, Place place) =>
        tx.Records.Add(KayaWire.TxSetPlace(n.Id, (long)place));

    /// A stamped textarea that SENDS on Return (docs/submit-plan.md S2).
    public void SetSubmits(Node n, bool on) =>
        tx.Records.Add(KayaWire.TxSetSubmits(n.Id, on));

    /// What every stamped copy of this field holds (Tx.SetContentType).
    public void SetContentType(Node n, ContentType contentType) =>
        tx.Records.Add(KayaWire.TxSetContentType(n.Id, (long)contentType));

    /// Whether every stamped copy of this secure field shows its text
    /// (Tx.SetRevealed): a constant, a signal, or the row's own field.
    public void SetRevealed(Node n, bool on) =>
        tx.Records.Add(KayaWire.TxSetRevealed(n.Id, on));

    public void SetRevealed(Node n, Signal s) =>
        tx.Records.Add(KayaWire.TxBindRevealed(n.Id, s.Id));

    public void SetRevealed(Node n, Field<bool> f, uint level = 0) =>
        tx.Records.Add(KayaWire.TxBindRevealedElement(n.Id, level, f.Index));

    /// Every stamped copy carries its own show/hide toggle; each flip
    /// reaches KayaApp.OnToggle(Node) with the copy's keys (Tx.SetRevealable).
    public void SetRevealable(Node n) =>
        tx.Records.Add(KayaWire.TxSetRevealable(n.Id, true));

    /// Every stamped expander's second header line (Tx.SetSummary): a
    /// constant, a signal, or the row's own field.
    public void SetSummary(Node n, string text) =>
        tx.Records.Add(KayaWire.TxSetSummary(n.Id, text));

    public void SetSummary(Node n, Signal s) =>
        tx.Records.Add(KayaWire.TxBindSummary(n.Id, s.Id));

    public void SetSummary(Node n, Field<string> f, uint level = 0) =>
        tx.Records.Add(KayaWire.TxBindSummaryElement(n.Id, level, f.Index));

    /// Every stamped button's or expander's glyph (Tx.SetSymbol).
    public void SetSymbol(Node n, Symbol symbol) =>
        tx.Records.Add(KayaWire.TxSetSymbol(n.Id, (long)symbol));

    /// Every stamped symbol button draws its title beside the glyph (Tx.SetTitled).
    public void SetTitled(Node n, bool on) =>
        tx.Records.Add(KayaWire.TxSetTitled(n.Id, on));

    /// Every stamped copy's glyph from its row's Symbol field
    /// (docs/media-player-plan.md M16 (21)).
    public void SetSymbol(Node n, Field<Symbol> f, uint level = 0) =>
        tx.Records.Add(KayaWire.TxBindSymbolElement(n.Id, level, f.Index));

    /// A stamped container's cross-axis child placement (Tx.SetAlign).
    public void SetAlign(Node n, Align align) =>
        tx.Records.Add(KayaWire.TxSetAlign(n.Id, (long)align));

    /// A stamped container filled with a platform tint (Tx.SetFilled) — a
    /// chat thread's bubbles are stamped rows.
    public void SetFilled(Node n, Tint tint) =>
        tx.Records.Add(KayaWire.TxSetFilled(n.Id, (long)tint));

    /// A stamped container's gradient ground (Tx.SetGroundGradient); a row
    /// field gives each copy its album's colour.
    /// A stamped container filled with one colour, or each copy's own from
    /// a Color field (docs/looks-plan.md §3.2).
    public void SetFilledColor(Node n, Color color)
    {
        tx.Records.Add(KayaWire.TxSetFilled(n.Id, (long)KayaWire.TintColor));
        tx.Records.Add(KayaWire.TxSetColor(n.Id, color.R, color.G, color.B, color.A));
    }

    public void SetFilledColor(Node n, Field<Color> f, uint level = 0)
    {
        tx.Records.Add(KayaWire.TxSetFilled(n.Id, (long)KayaWire.TintColor));
        BindColorField(n, level, f);
    }

    public void SetGroundGradient(Node n, Color color)
    {
        tx.Records.Add(KayaWire.TxSetGround(n.Id, KayaWire.GroundGradient));
        tx.Records.Add(KayaWire.TxSetColor(n.Id, color.R, color.G, color.B, color.A));
    }

    public void SetGroundGradient(Node n, Signal s)
    {
        tx.Records.Add(KayaWire.TxSetGround(n.Id, KayaWire.GroundGradient));
        tx.Records.Add(KayaWire.TxBindColor(n.Id, s.Id));
    }

    public void SetGroundGradient(Node n, Field<Color> f, uint level = 0)
    {
        tx.Records.Add(KayaWire.TxSetGround(n.Id, KayaWire.GroundGradient));
        BindColorField(n, level, f);
    }

    /// A stamped container's image ground (Tx.SetGroundImage).
    public void SetGroundImage(Node n, byte[] bytes)
    {
        tx.Records.Add(KayaWire.TxSetGround(n.Id, KayaWire.GroundImage));
        tx.Records.Add(KayaWire.TxSetSource(n.Id, Kaya.RegisterBlob(bytes)));
    }

    public void SetGroundImage(Node n, Signal s)
    {
        tx.Records.Add(KayaWire.TxSetGround(n.Id, KayaWire.GroundImage));
        tx.Records.Add(KayaWire.TxBindSource(n.Id, s.Id));
    }

    public void SetGroundImage(Node n, Field<byte[]> f, uint level = 0)
    {
        tx.Records.Add(KayaWire.TxSetGround(n.Id, KayaWire.GroundImage));
        BindSourceField(n, level, f);
    }

    /// A stamped image's clip (Tx.SetShape).
    public void SetShape(Node n, Shape shape) =>
        tx.Records.Add(KayaWire.TxSetShape(n.Id, (long)shape));

    /// A stamped label's tint (Tx.SetTint): one for all, a signal, or the
    /// row's own Tint field.
    public void SetTint(Node n, Tint tint) =>
        tx.Records.Add(KayaWire.TxSetTint(n.Id, (long)tint));

    /// A stamped label's most lines, the rest truncated with the platform's
    /// ellipsis (docs/media-player-plan.md M16 (2); Tx.SetMaxLines).
    public void SetMaxLines(Node n, int lines) =>
        tx.Records.Add(KayaWire.TxSetMaxLines(n.Id, lines));

    /// Every stamped copy in the platform's monospaced face (Tx.SetMonospaced).
    public void SetMonospaced(Node n, bool on) =>
        tx.Records.Add(KayaWire.TxSetMonospaced(n.Id, on));

    /// Every stamped copy in an installed family (Tx.SetFamily).
    public void SetFamily(Node n, string name) =>
        tx.Records.Add(KayaWire.TxSetFamily(n.Id, name));

    /// Every stamped copy at a face weight (Tx.SetFontWeight).
    public void SetFontWeight(Node n, int weight) =>
        tx.Records.Add(KayaWire.TxSetFontWeight(n.Id, weight));

    /// Every stamped copy slanted (Tx.SetFontItalic).
    public void SetFontItalic(Node n, bool on) =>
        tx.Records.Add(KayaWire.TxSetFontItalic(n.Id, on));

    /// Every stamped copy at a face width (Tx.SetFontWidth).
    public void SetFontWidth(Node n, int width) =>
        tx.Records.Add(KayaWire.TxSetFontWidth(n.Id, width));

    /// Every stamped copy at a multiple of the platform's size (Tx.SetTextScale).
    public void SetTextScale(Node n, double scale) =>
        tx.Records.Add(KayaWire.TxSetTextScale(n.Id, scale));

    public void SetTint(Node n, Signal s) => tx.Records.Add(KayaWire.TxBindTint(n.Id, s.Id));

    public void SetTint(Node n, Field<Tint> f, uint level = 0) =>
        tx.Records.Add(KayaWire.TxBindTintElement(n.Id, level, f.Index));

    /// A stamped container's selected surface (Tx.SetSelected).
    public void SetSelected(Node n, bool on) =>
        tx.Records.Add(KayaWire.TxSetSelected(n.Id, on));

    public void SetSelected(Node n, Signal s) => tx.Records.Add(KayaWire.TxBindSelected(n.Id, s.Id));

    public void SetSelected(Node n, Field<bool> f, uint level = 0) =>
        tx.Records.Add(KayaWire.TxBindSelectedElement(n.Id, level, f.Index));

    /// A stamped copy off the screen and out of the layout (Tx.SetHidden);
    /// bound to the row's field, each copy hides on its own.
    public void SetHidden(Node n, bool on) =>
        tx.Records.Add(KayaWire.TxSetHidden(n.Id, on));

    public void SetHidden(Node n, Signal s) => tx.Records.Add(KayaWire.TxBindHidden(n.Id, s.Id));

    public void SetHidden(Node n, Field<bool> f, uint level = 0) =>
        tx.Records.Add(KayaWire.TxBindHiddenElement(n.Id, level, f.Index));

    /// Every stamped copy of this container takes a click as a whole, the
    /// handler handed the copy's keys (Tx.OnActivate).
    public void OnActivate(Node n, Action<Tx, List<object>> handler)
    {
        tx.Records.Add(KayaWire.TxSetActivatable(n.Id, true));
        tx.App.OnActivate(n, handler);
    }

    /// The user picked a stamped copy of this container, the handler handed
    /// the copy's keys (Tx.OnSelect).
    public void OnSelect(Node n, Action<Tx, List<object>> handler)
    {
        tx.Records.Add(KayaWire.TxSetActivatable(n.Id, true));
        tx.App.OnSelect(n, handler);
    }

    /// A stamped image's bound (Tx.SetMaxWidth, Tx.SetMaxHeight).
    public void SetMaxWidth(Node n, double points) =>
        tx.Records.Add(KayaWire.TxSetMaxWidth(n.Id, points));

    public void SetMaxHeight(Node n, double points) =>
        tx.Records.Add(KayaWire.TxSetMaxHeight(n.Id, points));

    /// A stamped grid's auto columns at a floor (Tx.SetColumnsAuto).
    public void SetColumnsAuto(Node n, double minWidth)
    {
        tx.Records.Add(KayaWire.TxSetColumns(n.Id, 0));
        tx.Records.Add(KayaWire.TxSetMinColumnWidth(n.Id, minWidth));
    }

    /// A stamped row that flows onto new lines (Tx.SetWrap).
    public void SetWrap(Node n, bool on) =>
        tx.Records.Add(KayaWire.TxSetWrap(n.Id, on));

    /// What ACTIVATING a stamped copy does — write a verb phrase.
    /// ACTIVATION KINDS ONLY (button, checkbox, select, radio), and the
    /// wall is the root's, not a type here: a hint on a template label
    /// dies at SUBMIT of the transaction that wrote it, naming the kind
    /// and the prop, before a single row stamps.
    public void SetA11yHint(Node n, string hint) =>
        tx.Records.Add(KayaWire.TxSetA11yHint(n.Id, hint));

    public void SetA11yHint(Node n, Signal s) =>
        tx.Records.Add(KayaWire.TxBindA11yHint(n.Id, s.Id));

    public void SetA11yHint(Node n, Field<string> f, uint level = 0) =>
        tx.Records.Add(KayaWire.TxBindA11yHintElement(n.Id, level, f.Index));

    /// Declare what every stamped copy takes from a paste — the closed
    /// kinds by name ("text", "html", "image", "files") plus any custom
    /// format ids. Entry and textarea only, CONSTANT ONLY; the root
    /// rejects it elsewhere at submit. WITHOUT THIS THE NODE PASTE HOOK
    /// NEVER FIRES: a backend falls back to the platform's own insertion
    /// when the accept list is empty, and emits no occurrence at all.
    public void SetAccepts(Node n, params string[] kinds) =>
        tx.Records.Add(KayaWire.TxSetAccepts(n.Id, Tx.AcceptList(kinds)));

    /// Every stamped copy of n hands over this payload with its own
    /// identity, each representation a constant or the row's own field
    /// (docs/dnd-plan.md §4); a copy's OWN payload is Tx.DraggableAt after
    /// its insert, constants only, and the copy's keys reach the app
    /// through Tx.OnDragEnded(Node, ...).
    public TplDragRef Draggable(Node n) => new TplDragRef(tx, n.Id);

    /// Every stamped copy of n receives drops with these operations,
    /// taking what SetAccepts names; the landing arrives at
    /// Tx.OnDrop(Node, ...) with the copy's keys.
    public void SetDropTarget(Node n, params Op[] ops)
    {
        uint mask = 0;
        foreach (var op in ops) mask |= (uint)op;
        tx.Records.Add(KayaWire.TxSetDropTarget(n.Id, mask, 0, System.Array.Empty<object>()));
    }

    /// What a stamped copy MEANS — semantic emphasis, never appearance.
    /// CONST, like SetAccepts above. The root refuses a role on a kind it
    /// does not fit at DECLARE time, naming both, before a single row
    /// stamps, so there is no type-level wall here.
    public void SetRole(Node n, Role role) =>
        tx.Records.Add(KayaWire.TxSetRole(n.Id, (long)role));

    /// A stamped CONTAINER's own padding: DIP between its bounds and its
    /// children, uniform on all four sides — the same number the live
    /// Tx.SetInset spells. Const for SetRole's reason. Containers only,
    /// and the root says so at declare time.
    public void SetInset(Node n, Inset pad)
    {
        tx.Records.Add(KayaWire.TxSetInset(n.Id, pad.Vertical));
        if (pad.Horizontal is double sides) tx.Records.Add(KayaWire.TxSetInsetX(n.Id, sides));
    }

    // Construction sugar, template flavor: the argument's type picks the
    // addressable source (constant, signal, or element field); handlers
    // receive the stamped copy's keys first.
    public Node Label(string text)
    {
        var n = Widget(KayaWire.KindLabel);
        tx.Records.Add(KayaWire.TxSetText(n.Id, text));
        return n;
    }

    public Node Label(Signal s)
    {
        var n = Widget(KayaWire.KindLabel);
        tx.Records.Add(KayaWire.TxBindText(n.Id, s.Id));
        return n;
    }

    public Node Label(Field<string> f)
    {
        var n = Widget(KayaWire.KindLabel);
        BindTextField(n, 0, f);
        return n;
    }

    /// A stamped label wearing the heading role — the h1 tradition, in
    /// one word. Caption below is its counterpart.
    public Node Heading(string text) => WithRole(Label(text), Role.Heading);

    public Node Heading(Signal s) => WithRole(Label(s), Role.Heading);

    public Node Heading(Field<string> f) => WithRole(Label(f), Role.Heading);

    /// A stamped label wearing the caption role: the footnote tier under
    /// the content it explains.
    public Node Caption(string text) => WithRole(Label(text), Role.Caption);

    public Node Caption(Signal s) => WithRole(Label(s), Role.Caption);

    public Node Caption(Field<string> f) => WithRole(Label(f), Role.Caption);

    Node WithRole(Node n, Role role)
    {
        SetRole(n, role);
        return n;
    }

    /// A button with its caption, in the blueprint: the template twin of
    /// Tx.Button. IT TAKES NO HANDLER — a stamped copy's click names the
    /// copy, so the handler goes on the TEMPLATE NODE, app.OnClick(node,
    /// (tx, keys) => …).
    public Node Button(string text)
    {
        var n = Widget(KayaWire.KindButton);
        SetText(n, text);
        return n;
    }

    public Node Button(Signal s)
    {
        var n = Widget(KayaWire.KindButton);
        tx.Records.Add(KayaWire.TxBindText(n.Id, s.Id));
        return n;
    }

    /// A button captioned from the row's OWN field — the "Delete
    /// &lt;that row's title&gt;" shape, which only this zone can spell.
    /// The live zone has no twin: a live button has no row to read.
    public Node Button(Field<string> f)
    {
        var n = Widget(KayaWire.KindButton);
        BindTextField(n, 0, f);
        return n;
    }

    /// A symbol per stamped copy (docs/looks-plan.md §3.1); SetSymbol with a
    /// row's Symbol field gives each copy its own.
    public Node Icon(Symbol symbol)
    {
        var n = Widget(KayaWire.KindIcon);
        SetSymbol(n, symbol);
        return n;
    }

    /// An image over constant encoded bytes: every stamped copy shows
    /// the same asset.
    public Node Image(byte[] source)
    {
        var n = Widget(KayaWire.KindImage);
        tx.Records.Add(KayaWire.TxSetSource(n.Id, Kaya.RegisterBlob(source)));
        return n;
    }

    public Node Image(Signal s)
    {
        var n = Widget(KayaWire.KindImage);
        tx.Records.Add(KayaWire.TxBindSource(n.Id, s.Id));
        return n;
    }

    public Node Image(Field<byte[]> f)
    {
        var n = Widget(KayaWire.KindImage);
        BindSourceField(n, 0, f);
        return n;
    }

    /// A canvas per stamped copy (docs/canvas-plan.md §3.1). The drawing
    /// is declared with the node, so every copy is born with it;
    /// Tx.Draw(Node, keys, …) re-declares one copy's afterwards. NO SIZE
    /// POLICY HERE, AND THE COMPILER IS THE REFUSAL: Fixed, OnDraw and
    /// OnTick are Widget's, so a canvas in a row template keeps `scale`
    /// (docs/deferred.md, THE TEMPLATE ZONE IS REFUSED, LOUDLY).
    public Node Canvas(Viewbox viewbox, Action<Draw> body)
    {
        var n = Widget(KayaWire.KindCanvas);
        var d = new Draw(viewbox);
        body(d);
        tx.Records.Add(KayaWire.TxSetDrawing(n.Id, viewbox.W, viewbox.H,
            (uint)d.Ops.Count, 0, d.Ops.ToArray()));
        return n;
    }

    public Node Checkbox(Field<bool> f, Action<Tx, List<object>, bool>? onToggle = null)
    {
        var n = Widget(KayaWire.KindCheckbox);
        BindCheckedField(n, 0, f);
        if (onToggle != null) tx.App.OnToggle(n, onToggle);
        return n;
    }

    /// A date picker in the blueprint whose VALUE comes from any
    /// addressable source — a constant per copy, a signal, or the row's
    /// own DateOnly field. Picks carry the stamped copy's keys first.
    public Node DatePicker(DateOnly value, Action<Tx, List<object>, DateOnly>? onDate = null)
    {
        var n = Widget(KayaWire.KindDatePicker);
        tx.Records.Add(KayaWire.TxSetDate(n.Id, value.Year, value.Month, value.Day));
        if (onDate != null) tx.App.OnDate(n, onDate);
        return n;
    }

    public Node DatePicker(Signal value, Action<Tx, List<object>, DateOnly>? onDate = null)
    {
        var n = Widget(KayaWire.KindDatePicker);
        tx.Records.Add(KayaWire.TxBindDate(n.Id, value.Id));
        if (onDate != null) tx.App.OnDate(n, onDate);
        return n;
    }

    public Node DatePicker(Field<DateOnly> f, Action<Tx, List<object>, DateOnly>? onDate = null)
    {
        var n = Widget(KayaWire.KindDatePicker);
        BindDateField(n, 0, f);
        if (onDate != null) tx.App.OnDate(n, onDate);
        return n;
    }

    /// A colour picker in the blueprint: the date picker's three sources,
    /// the row's own Color field included. Choices carry the keys first.
    public Node ColorPicker(Color value, bool alpha = false,
        Action<Tx, List<object>, Color>? onColor = null)
    {
        var n = ColorPickerOf(alpha, onColor);
        tx.Records.Add(KayaWire.TxSetColor(n.Id, value.R, value.G, value.B, value.A));
        return n;
    }

    public Node ColorPicker(Signal value, bool alpha = false,
        Action<Tx, List<object>, Color>? onColor = null)
    {
        var n = ColorPickerOf(alpha, onColor);
        tx.Records.Add(KayaWire.TxBindColor(n.Id, value.Id));
        return n;
    }

    public Node ColorPicker(Field<Color> f, bool alpha = false,
        Action<Tx, List<object>, Color>? onColor = null)
    {
        var n = ColorPickerOf(alpha, onColor);
        BindColorField(n, 0, f);
        return n;
    }

    /// A video view per stamped copy (docs/media-plan.md §7b): the row's own
    /// player field, or one player for every copy (which the one-view rule
    /// refuses past the first). A row whose player is released, or a
    /// Player? field holding null, shows nothing. The visibility handler
    /// receives the copy's keys first.
    public Node Video(Player player, Action<Tx, List<object>, double>? onVisibility = null)
    {
        var n = VideoOf(onVisibility);
        tx.Records.Add(KayaWire.TxSetPlayer(n.Id, (long)player.Id));
        return n;
    }

    public Node Video(Field<Player> f, Action<Tx, List<object>, double>? onVisibility = null)
    {
        var n = VideoOf(onVisibility);
        tx.Records.Add(KayaWire.TxBindPlayerElement(n.Id, 0, f.Index));
        return n;
    }

    public Node Video(Field<Player?> f, Action<Tx, List<object>, double>? onVisibility = null)
    {
        var n = VideoOf(onVisibility);
        tx.Records.Add(KayaWire.TxBindPlayerElement(n.Id, 0, f.Index));
        return n;
    }

    Node VideoOf(Action<Tx, List<object>, double>? onVisibility)
    {
        var n = Widget(KayaWire.KindVideo);
        if (onVisibility != null) tx.App.OnVisibility(n, onVisibility);
        return n;
    }

    /// How every stamped copy's video view or boxed image fits its picture.
    public void SetFit(Node n, Fit fit) => tx.Records.Add(KayaWire.TxSetFit(n.Id, (long)fit));

    /// Every stamped copy's image phase: one for all, a signal, or the
    /// row's own ImagePhase field (docs/network-images-plan.md N2).
    public void SetPhase(Node n, ImagePhase phase) =>
        tx.Records.Add(KayaWire.TxSetPhase(n.Id, (long)phase));

    public void SetPhase(Node n, Signal s) => tx.Records.Add(KayaWire.TxBindPhase(n.Id, s.Id));

    public void SetPhase(Node n, Field<ImagePhase> f, uint level = 0) =>
        tx.Records.Add(KayaWire.TxBindPhaseElement(n.Id, level, f.Index));

    /// Every stamped copy's video view box ratio.
    public void SetAspect(Node n, int width, int height) =>
        tx.Records.Add(KayaWire.TxSetAspect(n.Id, Tx.AspectWire(width, height)));

    Node ColorPickerOf(bool alpha, Action<Tx, List<object>, Color>? onColor)
    {
        var n = Widget(KayaWire.KindColorPicker);
        if (alpha) tx.Records.Add(KayaWire.TxSetAlpha(n.Id, true));
        if (onColor != null) tx.App.OnColor(n, onColor);
        return n;
    }

    /// A time picker in the blueprint: the date picker's three sources,
    /// hours and minutes.
    public Node TimePicker(TimeOnly value, Action<Tx, List<object>, TimeOnly>? onTime = null)
    {
        var n = Widget(KayaWire.KindTimePicker);
        tx.Records.Add(KayaWire.TxSetTime(n.Id, value.Hour, value.Minute));
        if (onTime != null) tx.App.OnTime(n, onTime);
        return n;
    }

    public Node TimePicker(Signal value, Action<Tx, List<object>, TimeOnly>? onTime = null)
    {
        var n = Widget(KayaWire.KindTimePicker);
        tx.Records.Add(KayaWire.TxBindTime(n.Id, value.Id));
        if (onTime != null) tx.App.OnTime(n, onTime);
        return n;
    }

    public Node TimePicker(Field<TimeOnly> f, Action<Tx, List<object>, TimeOnly>? onTime = null)
    {
        var n = Widget(KayaWire.KindTimePicker);
        BindTimeField(n, 0, f);
        if (onTime != null) tx.App.OnTime(n, onTime);
        return n;
    }

    /// A single-line text field in the blueprint, one copy per stamped
    /// row. UNCONTROLLED, which is why the default overload takes no
    /// source: the copy owns its text and each edit arrives at onChange
    /// with that copy's keys, outermost first. The three below SEED the
    /// copy instead — seeding does not make it controlled, and a later
    /// write to the source replaces what the user typed, quietly.
    public Node Entry(Action<Tx, List<object>, string>? onChange = null,
        Action<Tx, List<object>, string>? onSubmit = null)
    {
        var n = Widget(KayaWire.KindEntry);
        if (onChange != null) tx.App.OnChange(n, onChange);
        if (onSubmit != null) tx.App.OnSubmitted(n, onSubmit);
        return n;
    }

    public Node Entry(string text, Action<Tx, List<object>, string>? onChange = null,
        Action<Tx, List<object>, string>? onSubmit = null)
    {
        var n = Entry(onChange, onSubmit);
        SetText(n, text);
        return n;
    }

    public Node Entry(Signal text, Action<Tx, List<object>, string>? onChange = null,
        Action<Tx, List<object>, string>? onSubmit = null)
    {
        var n = Entry(onChange, onSubmit);
        tx.Records.Add(KayaWire.TxBindText(n.Id, text.Id));
        return n;
    }

    public Node Entry(Field<string> text, Action<Tx, List<object>, string>? onChange = null,
        Action<Tx, List<object>, string>? onSubmit = null)
    {
        var n = Entry(onChange, onSubmit);
        BindTextField(n, 0, text);
        return n;
    }

    /// A multi-line editor in the blueprint: Entry's contract over the
    /// platform's real multi-line control, with the same four arms for
    /// the same reason.
    public Node Textarea(Action<Tx, List<object>, string>? onChange = null,
        Action<Tx, List<object>, string>? onSubmit = null)
    {
        var n = Widget(KayaWire.KindTextarea);
        if (onChange != null) tx.App.OnChange(n, onChange);
        if (onSubmit != null) tx.App.OnSubmitted(n, onSubmit);
        return n;
    }

    public Node Textarea(string text, Action<Tx, List<object>, string>? onChange = null,
        Action<Tx, List<object>, string>? onSubmit = null)
    {
        var n = Textarea(onChange, onSubmit);
        SetText(n, text);
        return n;
    }

    public Node Textarea(Signal text, Action<Tx, List<object>, string>? onChange = null,
        Action<Tx, List<object>, string>? onSubmit = null)
    {
        var n = Textarea(onChange, onSubmit);
        tx.Records.Add(KayaWire.TxBindText(n.Id, text.Id));
        return n;
    }

    public Node Textarea(Field<string> text, Action<Tx, List<object>, string>? onChange = null,
        Action<Tx, List<object>, string>? onSubmit = null)
    {
        var n = Textarea(onChange, onSubmit);
        BindTextField(n, 0, text);
        return n;
    }

    /// A RICH textarea per stamped copy whose document is a Document
    /// FIELD of the row (docs/rich-text-plan.md §19): `rich` first, then
    /// the bound document, which the core turns into that copy's own
    /// set_rich_text. The user's acts fold into the row's field as a live
    /// widget's fold into its mirror, so the app writes a copy's document
    /// by patching the row and reads it back off the row.
    public Node Textarea(Field<Document> document,
        Action<Tx, List<object>, string>? onChange = null,
        Action<Tx, List<object>, string>? onSubmit = null)
    {
        var n = Textarea(onChange, onSubmit);
        tx.Records.Add(KayaWire.TxSetRich(n.Id, true));
        BindDocumentField(n, document);
        return n;
    }

    /// A search field in the blueprint: Entry's contract under the
    /// platform's search chrome, with the same four arms for the same
    /// reason (docs/search-plan.md).
    public Node Search(Action<Tx, List<object>, string>? onChange = null,
        Action<Tx, List<object>, string>? onSubmit = null)
    {
        var n = Widget(KayaWire.KindSearch);
        if (onChange != null) tx.App.OnChange(n, onChange);
        if (onSubmit != null) tx.App.OnSubmitted(n, onSubmit);
        return n;
    }

    public Node Search(string text, Action<Tx, List<object>, string>? onChange = null,
        Action<Tx, List<object>, string>? onSubmit = null)
    {
        var n = Search(onChange, onSubmit);
        SetText(n, text);
        return n;
    }

    public Node Search(Signal text, Action<Tx, List<object>, string>? onChange = null,
        Action<Tx, List<object>, string>? onSubmit = null)
    {
        var n = Search(onChange, onSubmit);
        tx.Records.Add(KayaWire.TxBindText(n.Id, text.Id));
        return n;
    }

    public Node Search(Field<string> text, Action<Tx, List<object>, string>? onChange = null,
        Action<Tx, List<object>, string>? onSubmit = null)
    {
        var n = Search(onChange, onSubmit);
        BindTextField(n, 0, text);
        return n;
    }

    /// A secure field in the blueprint: Search's four arms, one kind over
    /// (docs/secure-entry-plan.md P9).
    public Node SecureField(Action<Tx, List<object>, string>? onChange = null,
        Action<Tx, List<object>, string>? onSubmit = null)
    {
        var n = Widget(KayaWire.KindSecureField);
        if (onChange != null) tx.App.OnChange(n, onChange);
        if (onSubmit != null) tx.App.OnSubmitted(n, onSubmit);
        return n;
    }

    public Node SecureField(string text, Action<Tx, List<object>, string>? onChange = null,
        Action<Tx, List<object>, string>? onSubmit = null)
    {
        var n = SecureField(onChange, onSubmit);
        SetText(n, text);
        return n;
    }

    public Node SecureField(Signal text, Action<Tx, List<object>, string>? onChange = null,
        Action<Tx, List<object>, string>? onSubmit = null)
    {
        var n = SecureField(onChange, onSubmit);
        tx.Records.Add(KayaWire.TxBindText(n.Id, text.Id));
        return n;
    }

    public Node SecureField(Field<string> text, Action<Tx, List<object>, string>? onChange = null,
        Action<Tx, List<object>, string>? onSubmit = null)
    {
        var n = SecureField(onChange, onSubmit);
        BindTextField(n, 0, text);
        return n;
    }

    /// A progress bar in the blueprint: display-only. The fraction
    /// (0..=1, domain-checked at the root) comes from any addressable
    /// source.
    public Node Progress(double value)
    {
        var n = Widget(KayaWire.KindProgress);
        tx.Records.Add(KayaWire.TxSetValue(n.Id, value));
        return n;
    }

    public Node Progress(Signal value)
    {
        var n = Widget(KayaWire.KindProgress);
        tx.Records.Add(KayaWire.TxBindValue(n.Id, value.Id));
        return n;
    }

    public Node Progress(Field<double> value)
    {
        var n = Widget(KayaWire.KindProgress);
        BindValueField(n, 0, value);
        return n;
    }

    /// A progress bar in the platform's activity mode: no fraction, so
    /// nothing to source, which is why it is its own constructor rather
    /// than a flag on the three above.
    public Node ProgressIndeterminate()
    {
        var n = Widget(KayaWire.KindProgress);
        tx.Records.Add(KayaWire.TxSetIndeterminate(n.Id, true));
        return n;
    }

    /// A slider over min..max in the blueprint, its POSITION from any
    /// addressable source and its change handler co-located.
    ///
    /// THE RANGE IS CONSTANT AND THE POSITION IS THE SOURCE: min and max
    /// describe the prototype, so every copy shares them.
    public Node Slider(double min, double max, double value,
        double? step = null, double? tickSpacing = null,
        Action<Tx, List<object>, double>? onChange = null,
        Action<Tx, List<object>, double>? onCommit = null)
    {
        var n = SliderOf(min, max, step, tickSpacing, onChange, onCommit);
        tx.Records.Add(KayaWire.TxSetValue(n.Id, value));
        return n;
    }

    public Node Slider(double min, double max, Signal value,
        double? step = null, double? tickSpacing = null,
        Action<Tx, List<object>, double>? onChange = null,
        Action<Tx, List<object>, double>? onCommit = null)
    {
        var n = SliderOf(min, max, step, tickSpacing, onChange, onCommit);
        tx.Records.Add(KayaWire.TxBindValue(n.Id, value.Id));
        return n;
    }

    public Node Slider(double min, double max, Field<double> value,
        double? step = null, double? tickSpacing = null,
        Action<Tx, List<object>, double>? onChange = null,
        Action<Tx, List<object>, double>? onCommit = null)
    {
        var n = SliderOf(min, max, step, tickSpacing, onChange, onCommit);
        BindValueField(n, 0, value);
        return n;
    }

    public void SetFormat(Node n, NumberFormat format) =>
        tx.Records.Add(KayaWire.TxSetFormat(n.Id, format.Wire()));

    /// A number field in the blueprint, its value from any addressable
    /// source and its commit handler co-located; the bounds and the step
    /// are constant across the copies.
    public Node NumberField(double value, double? min = null,
        double? max = null, double? step = null,
        Action<Tx, List<object>, double>? onCommit = null, NumberFormat? format = null)
    {
        var n = NumberFieldOf(min, max, step, onCommit, format);
        tx.Records.Add(KayaWire.TxSetValue(n.Id, value));
        return n;
    }

    public Node NumberField(Signal value, double? min = null,
        double? max = null, double? step = null,
        Action<Tx, List<object>, double>? onCommit = null, NumberFormat? format = null)
    {
        var n = NumberFieldOf(min, max, step, onCommit, format);
        tx.Records.Add(KayaWire.TxBindValue(n.Id, value.Id));
        return n;
    }

    public Node NumberField(Field<double> value, double? min = null,
        double? max = null, double? step = null,
        Action<Tx, List<object>, double>? onCommit = null, NumberFormat? format = null)
    {
        var n = NumberFieldOf(min, max, step, onCommit, format);
        BindValueField(n, 0, value);
        return n;
    }

    Node NumberFieldOf(double? min, double? max, double? step,
        Action<Tx, List<object>, double>? onCommit, NumberFormat? format)
    {
        var n = Widget(KayaWire.KindNumberField);
        if (format is { } f) SetFormat(n, f);
        if (min is double lo) tx.Records.Add(KayaWire.TxSetMin(n.Id, lo));
        if (max is double hi) tx.Records.Add(KayaWire.TxSetMax(n.Id, hi));
        if (step is double st) tx.Records.Add(KayaWire.TxSetStep(n.Id, st));
        if (onCommit != null) tx.App.OnValueCommitted(n, onCommit);
        return n;
    }

    /// A range in the blueprint (docs/range-plan.md §2), its two thumbs
    /// from any addressable source (a row's trim in and out being the
    /// point); min, max, the step and the gap are constant across copies.
    public Node Range(double min, double max, double low, double high,
        double? step = null, double? tickSpacing = null, double? minGap = null,
        string? lowLabel = null, string? highLabel = null,
        Action<Tx, List<object>, double, double>? onChange = null,
        Action<Tx, List<object>, double, double>? onCommit = null)
    {
        var n = RangeOf(min, max, step, tickSpacing, minGap, lowLabel, highLabel, onChange,
            onCommit);
        tx.Records.Add(KayaWire.TxSetLow(n.Id, low));
        tx.Records.Add(KayaWire.TxSetHigh(n.Id, high));
        return n;
    }

    public Node Range(double min, double max, Signal low, Signal high,
        double? step = null, double? tickSpacing = null, double? minGap = null,
        string? lowLabel = null, string? highLabel = null,
        Action<Tx, List<object>, double, double>? onChange = null,
        Action<Tx, List<object>, double, double>? onCommit = null)
    {
        var n = RangeOf(min, max, step, tickSpacing, minGap, lowLabel, highLabel, onChange,
            onCommit);
        tx.Records.Add(KayaWire.TxBindLow(n.Id, low.Id));
        tx.Records.Add(KayaWire.TxBindHigh(n.Id, high.Id));
        return n;
    }

    public Node Range(double min, double max, Field<double> low, Field<double> high,
        double? step = null, double? tickSpacing = null, double? minGap = null,
        string? lowLabel = null, string? highLabel = null,
        Action<Tx, List<object>, double, double>? onChange = null,
        Action<Tx, List<object>, double, double>? onCommit = null)
    {
        var n = RangeOf(min, max, step, tickSpacing, minGap, lowLabel, highLabel, onChange,
            onCommit);
        tx.Records.Add(KayaWire.TxBindLowElement(n.Id, 0, low.Index));
        tx.Records.Add(KayaWire.TxBindHighElement(n.Id, 0, high.Index));
        return n;
    }

    Node RangeOf(double min, double max, double? step, double? tickSpacing, double? minGap,
        string? lowLabel, string? highLabel,
        Action<Tx, List<object>, double, double>? onChange,
        Action<Tx, List<object>, double, double>? onCommit)
    {
        var n = Widget(KayaWire.KindRange);
        tx.Records.Add(KayaWire.TxSetMin(n.Id, min));
        tx.Records.Add(KayaWire.TxSetMax(n.Id, max));
        if (step is double st) tx.Records.Add(KayaWire.TxSetStep(n.Id, st));
        if (tickSpacing is double ts) tx.Records.Add(KayaWire.TxSetTickSpacing(n.Id, ts));
        if (minGap is double gap) tx.Records.Add(KayaWire.TxSetMinGap(n.Id, gap));
        if (lowLabel is string ll) tx.Records.Add(KayaWire.TxSetLowLabel(n.Id, ll));
        if (highLabel is string hl) tx.Records.Add(KayaWire.TxSetHighLabel(n.Id, hl));
        if (onChange != null) tx.App.OnRangeChanged(n, onChange);
        if (onCommit != null) tx.App.OnRangeCommitted(n, onCommit);
        return n;
    }

    Node SliderOf(double min, double max, double? step, double? tickSpacing,
        Action<Tx, List<object>, double>? onChange,
        Action<Tx, List<object>, double>? onCommit)
    {
        var n = Widget(KayaWire.KindSlider);
        tx.Records.Add(KayaWire.TxSetMin(n.Id, min));
        tx.Records.Add(KayaWire.TxSetMax(n.Id, max));
        if (step is double st) tx.Records.Add(KayaWire.TxSetStep(n.Id, st));
        if (tickSpacing is double ts) tx.Records.Add(KayaWire.TxSetTickSpacing(n.Id, ts));
        if (onChange != null) tx.App.OnValueChanged(n, onChange);
        if (onCommit != null) tx.App.OnValueCommitted(n, onCommit);
        return n;
    }

    /// A dropdown select in the blueprint, with the SELECTED INDEX from
    /// any addressable source: onSelect receives the stamped copy's keys,
    /// outermost first, and each USER pick's new 0-based index. THE
    /// OPTIONS ARE PER-TEMPLATE, NOT PER-ROW: the prototype is stamped
    /// verbatim, so a per-copy option LIST would be a per-copy blueprint
    /// (docs/sugar-pass-plan.md §2).
    public Node Select(string[] options, int selected,
        Action<Tx, List<object>, int>? onSelect = null) =>
        Choice(KayaWire.KindSelect, options, selected, onSelect);

    public Node Select(string[] options, Signal selected,
        Action<Tx, List<object>, int>? onSelect = null) =>
        Choice(KayaWire.KindSelect, options, selected, onSelect);

    public Node Select(string[] options, Field<double> selected,
        Action<Tx, List<object>, int>? onSelect = null) =>
        Choice(KayaWire.KindSelect, options, selected, onSelect);

    public Node Radio(string[] options, int selected,
        Action<Tx, List<object>, int>? onSelect = null) =>
        Choice(KayaWire.KindRadio, options, selected, onSelect);

    public Node Radio(string[] options, Signal selected,
        Action<Tx, List<object>, int>? onSelect = null) =>
        Choice(KayaWire.KindRadio, options, selected, onSelect);

    public Node Radio(string[] options, Field<double> selected,
        Action<Tx, List<object>, int>? onSelect = null) =>
        Choice(KayaWire.KindRadio, options, selected, onSelect);

    /// A segmented control in the blueprint — Select's contract as a strip
    /// (docs/segmented-plan.md G9).
    public Node Segmented(string[] segments, int selected,
        Action<Tx, List<object>, int>? onSelect = null) =>
        Choice(KayaWire.KindSegmented, segments, selected, onSelect);

    public Node Segmented(string[] segments, Signal selected,
        Action<Tx, List<object>, int>? onSelect = null) =>
        Choice(KayaWire.KindSegmented, segments, selected, onSelect);

    public Node Segmented(string[] segments, Field<double> selected,
        Action<Tx, List<object>, int>? onSelect = null) =>
        Choice(KayaWire.KindSegmented, segments, selected, onSelect);

    /// Segmented of symbol segments (G3).
    public Node SegmentedSymbols((string Name, Symbol Symbol)[] segments, int selected,
        Action<Tx, List<object>, int>? onSelect = null)
    {
        var n = SymbolSegments(segments, onSelect);
        tx.Records.Add(KayaWire.TxSetValue(n.Id, selected));
        return n;
    }

    public Node SegmentedSymbols((string Name, Symbol Symbol)[] segments, Signal selected,
        Action<Tx, List<object>, int>? onSelect = null)
    {
        var n = SymbolSegments(segments, onSelect);
        tx.Records.Add(KayaWire.TxBindValue(n.Id, selected.Id));
        return n;
    }

    public Node SegmentedSymbols((string Name, Symbol Symbol)[] segments,
        Field<double> selected, Action<Tx, List<object>, int>? onSelect = null)
    {
        var n = SymbolSegments(segments, onSelect);
        BindValueField(n, 0, selected);
        return n;
    }

    Node SymbolSegments((string Name, Symbol Symbol)[] segments,
        Action<Tx, List<object>, int>? onSelect)
    {
        var n = Widget(KayaWire.KindSegmented);
        tx.App.Parents.Add(n.Id);
        foreach (var (name, symbol) in segments)
        {
            var o = Widget(KayaWire.KindLabel);
            SetText(o, name);
            tx.Records.Add(KayaWire.TxSetSymbol(o.Id, (long)symbol));
        }
        tx.App.Parents.RemoveAt(tx.App.Parents.Count - 1);
        if (onSelect != null)
            tx.App.OnValueChanged(n, (t2, keys, v) => onSelect(t2, keys, (int)v));
        return n;
    }

    Node Choice(uint kind, string[] options, int selected,
        Action<Tx, List<object>, int>? onSelect)
    {
        var n = ChoiceOf(kind, options, onSelect);
        tx.Records.Add(KayaWire.TxSetValue(n.Id, selected));
        return n;
    }

    Node Choice(uint kind, string[] options, Signal selected,
        Action<Tx, List<object>, int>? onSelect)
    {
        var n = ChoiceOf(kind, options, onSelect);
        tx.Records.Add(KayaWire.TxBindValue(n.Id, selected.Id));
        return n;
    }

    Node Choice(uint kind, string[] options, Field<double> selected,
        Action<Tx, List<object>, int>? onSelect)
    {
        var n = ChoiceOf(kind, options, onSelect);
        BindValueField(n, 0, selected);
        return n;
    }

    /// The option children and the handler — everything a choice widget
    /// has before its selected index.
    Node ChoiceOf(uint kind, string[] options, Action<Tx, List<object>, int>? onSelect)
    {
        var n = Widget(kind);
        tx.App.Parents.Add(n.Id);
        foreach (var option in options)
        {
            var o = Widget(KayaWire.KindLabel);
            SetText(o, option);
        }
        tx.App.Parents.RemoveAt(tx.App.Parents.Count - 1);
        if (onSelect != null)
            tx.App.OnValueChanged(n, (t2, keys, v) => onSelect(t2, keys, (int)v));
        return n;
    }

    public Node Column(Action body) => ContainerOf(KayaWire.KindColumn, body);

    public Node Row(Action body) => ContainerOf(KayaWire.KindRow, body);

    /// A stamped layers container (Tx.Layers).
    public Node Layers(Action body) => ContainerOf(KayaWire.KindLayers, body);

    /// A vertical scroll viewport over EXACTLY ONE child, per stamped
    /// copy. SetGrow it so the enclosing track CONSTRAINS it — an
    /// unconstrained viewport hugs its content and nothing overflows.
    public Node Scroll(Action body) => ContainerOf(KayaWire.KindScroll, body);

    /// A grid laying each stamped copy's children out row-major into
    /// `columns` columns — each column takes its NATURAL width, aligned
    /// across rows. The column count describes the PROTOTYPE, so it is a
    /// constant and not a source.
    public Node Grid(int columns, Action body)
    {
        var n = ContainerOf(KayaWire.KindGrid, body);
        tx.Records.Add(KayaWire.TxSetColumns(n.Id, columns));
        return n;
    }

    /// A LABELLED ROW per stamped copy (docs/forms-plan.md): `label`
    /// names the one control the body declares, with an optional trailing
    /// button after it.
    public Node Labeled(string label, Action body) =>
        LabeledOf(() => Label(label), body);

    public Node Labeled(Signal label, Action body) =>
        LabeledOf(() => Label(label), body);

    public Node Labeled(Field<string> label, Action body) =>
        LabeledOf(() => Label(label), body);

    Node LabeledOf(Action name, Action body)
    {
        var parent = Widget(KayaWire.KindLabeled);
        tx.App.Parents.Add(parent.Id);
        name();
        body?.Invoke();
        tx.App.Parents.RemoveAt(tx.App.Parents.Count - 1);
        return parent;
    }

    /// An EXPANDER per stamped copy (docs/expander-plan.md K10): its
    /// expanded state is a Bool field of the row (or, in a When outside
    /// any For, a signal), which onToggle writes back, since a re-stamped
    /// copy reads its row. Toggles carry the copy's keys first.
    public Node Expander(string text, Field<bool> expanded, Action body,
        Action<Tx, List<object>, bool>? onToggle = null) =>
        ExpanderOf(n => tx.Records.Add(KayaWire.TxSetText(n.Id, text)),
            n => tx.Records.Add(KayaWire.TxBindExpandedElement(n.Id, 0, expanded.Index)),
            body, onToggle);

    public Node Expander(Signal text, Field<bool> expanded, Action body,
        Action<Tx, List<object>, bool>? onToggle = null) =>
        ExpanderOf(n => tx.Records.Add(KayaWire.TxBindText(n.Id, text.Id)),
            n => tx.Records.Add(KayaWire.TxBindExpandedElement(n.Id, 0, expanded.Index)),
            body, onToggle);

    public Node Expander(Field<string> text, Field<bool> expanded, Action body,
        Action<Tx, List<object>, bool>? onToggle = null) =>
        ExpanderOf(n => tx.Records.Add(KayaWire.TxBindTextElement(n.Id, 0, text.Index)),
            n => tx.Records.Add(KayaWire.TxBindExpandedElement(n.Id, 0, expanded.Index)),
            body, onToggle);

    public Node Expander(string text, Signal expanded, Action body,
        Action<Tx, List<object>, bool>? onToggle = null) =>
        ExpanderOf(n => tx.Records.Add(KayaWire.TxSetText(n.Id, text)),
            n => tx.Records.Add(KayaWire.TxBindExpanded(n.Id, expanded.Id)),
            body, onToggle);

    public Node Expander(Signal text, Signal expanded, Action body,
        Action<Tx, List<object>, bool>? onToggle = null) =>
        ExpanderOf(n => tx.Records.Add(KayaWire.TxBindText(n.Id, text.Id)),
            n => tx.Records.Add(KayaWire.TxBindExpanded(n.Id, expanded.Id)),
            body, onToggle);

    public Node Expander(Field<string> text, Signal expanded, Action body,
        Action<Tx, List<object>, bool>? onToggle = null) =>
        ExpanderOf(n => tx.Records.Add(KayaWire.TxBindTextElement(n.Id, 0, text.Index)),
            n => tx.Records.Add(KayaWire.TxBindExpanded(n.Id, expanded.Id)),
            body, onToggle);

    Node ExpanderOf(Action<Node> header, Action<Node> expanded, Action body,
        Action<Tx, List<object>, bool>? onToggle)
    {
        var n = ContainerOf(KayaWire.KindExpander, body);
        header(n);
        expanded(n);
        if (onToggle != null) tx.App.OnToggle(n, onToggle);
        return n;
    }

    /// A spacer: PURE SUGAR for an empty grown column, in every stamped
    /// copy.
    public Node Spacer()
    {
        var n = Widget(KayaWire.KindColumn);
        SetGrow(n, 1.0);
        return n;
    }

    Node ContainerOf(uint kind, Action body)
    {
        var parent = Widget(kind);
        tx.App.Parents.Add(parent.Id);
        body?.Invoke();
        tx.App.Parents.RemoveAt(tx.App.Parents.Count - 1);
        return parent;
    }

    public void AddChild(Node parent, Node child) =>
        tx.Records.Add(KayaWire.TxAddChild(parent.Id, child.Id));

    /// Attach a live-built context catalog (tx.ContextCatalog) to a
    /// template node: every stamped copy shows the same catalog, and
    /// each activation carries that copy's key path. An item takes
    /// exactly one anchor, so a second attach throws here.
    public void ContextMenu(Node n, ContextCatalog catalog)
    {
        if (catalog.Attached)
            throw new InvalidOperationException(
                "kaya: a context catalog takes exactly one anchor");
        catalog.Attached = true;
        foreach (var root in catalog.Roots)
            tx.Records.Add(KayaWire.TxContextAttachNode(n.Id, root.Id));
    }

    /// After ContextMenu: on each stamped copy, `item` reads the row's own
    /// string field (docs/media-player-plan.md M26), followed when the
    /// field changes.
    public void ContextLabel(Node n, MenuItem item, Field<string> f, uint level = 0) =>
        tx.Records.Add(KayaWire.TxContextLabelNode(n.Id, item.Id, level, f.Index));

    public Collection Collection() => tx.Collection();

    /// A nested For as a child: ForEach whose body keeps no handles.
    ///
    /// A C# lambda captures its enclosing locals BY REFERENCE, so a
    /// handle the body owes the outside is assigned to the scene's own
    /// local rather than threaded back through a result — which is why
    /// this returns the For alone.
    public Node Each(Collection c, Action<Tpl> body) => ForEach(c, body);

    /// <summary>Declare the header bar of a NESTED For — the Node Each
    /// hands back. One title per column; the nested row template's root
    /// must be a Row of exactly one cell per column, refused loudly
    /// otherwise. CALL IT AFTER THE FOR CLOSES, in the enclosing template
    /// body: the nested For folds into the open parent scope at its
    /// TemplateEnd, where this record looks (docs/tables-plan.md).</summary>
    public void Columns(Node n, string[] titles, Sort sort)
    {
        // pathLen 0 with a TEMPLATE NODE: the bar every stamp emits
        // (docs/tables-plan.md, dynamic tables).
        tx.Records.Add(KayaWire.TxSetColumnHeaders(
            n.Id, sort.Sorted, sort.Direction, (uint)titles.Length, 0,
            Tx.HeaderValues(Array.Empty<object>(), titles)));
    }

    public Node ForEach(Collection c, Action<Tpl> body)
    {
        c.AssertRoot();
        var n = tx.App.NextNode();
        ulong parent = tx.CurrentParent();
        tx.Records.Add(KayaWire.TxCreateFor(n.Id, c.Id));
        tx.App.OpenFors.Add(c.Id);
        tx.App.Parents.Add(0);
        tx.App.TplDepth++;
        try
        {
            body(new Tpl(tx));
        }
        finally
        {
            tx.App.TplDepth--;
        }
        tx.App.Parents.RemoveAt(tx.App.Parents.Count - 1);
        tx.App.OpenFors.RemoveAt(tx.App.OpenFors.Count - 1);
        tx.Records.Add(KayaWire.TxTemplateEnd());
        if (parent != 0)
            tx.Records.Add(KayaWire.TxAddChild(parent, n.Id));
        return n;
    }

    public Node When(Signal s, Action<Tpl> body)
    {
        var n = tx.App.NextNode();
        ulong parent = tx.CurrentParent();
        tx.Records.Add(KayaWire.TxCreateWhen(n.Id, s.Id));
        tx.App.Parents.Add(0);
        tx.App.TplDepth++;
        try
        {
            body(new Tpl(tx));
        }
        finally
        {
            tx.App.TplDepth--;
        }
        tx.App.Parents.RemoveAt(tx.App.Parents.Count - 1);
        tx.Records.Add(KayaWire.TxTemplateEnd());
        if (parent != 0)
            tx.Records.Add(KayaWire.TxAddChild(parent, n.Id));
        return n;
    }
}


/// The copy chain: a clip record under construction. Each method fills
/// one representation, and Send puts it on the clipboard. At most one per
/// kind is structural — a second Text() replaces the field.
sealed class CopyRef
{
    readonly Tx tx;
    string? text;
    string? html;
    byte[]? image;
    readonly List<ulong> files = new();
    readonly List<(string Id, byte[] Bytes)> custom = new();

    internal CopyRef(Tx tx) => this.tx = tx;

    public CopyRef Text(string value) { text = value; return this; }

    public CopyRef Html(string value) { html = value; return this; }

    public CopyRef Image(byte[] bytes) { image = bytes; return this; }

    /// Offer a picked file, the picker's own capability put straight on
    /// the clipboard. The bytes never move through kaya.
    public CopyRef File(PickedFile f) { files.Add(f.Handle); return this; }

    /// An app-defined format, round-tripped verbatim. The id reaches
    /// every platform's own registry unchanged — a UTI on Apple,
    /// RegisterClipboardFormat on Windows, a target atom on X11 and
    /// Wayland, a MIME type on Android — so it carries no spaces.
    public CopyRef Custom(string id, byte[] bytes)
    {
        Tx.AcceptList(new[] { id });
        custom.Add((id, bytes));
        return this;
    }

    /// Put the clip on the system clipboard. The wire order is kaya's,
    /// not this chain's — descending richness, which is preference
    /// order on every host that has one.
    public void Send()
    {
        uint present = 0;
        var values = new List<object>();
        foreach (var (id, bytes) in custom)
        {
            values.Add(id);
            values.Add(new KayaWire.BlobHandle(Kaya.RegisterBlob(bytes)));
        }
        foreach (var handle in files)
            values.Add((long)handle);
        if (image != null)
        {
            present |= KayaWire.ClipImage;
            values.Add(new KayaWire.BlobHandle(Kaya.RegisterBlob(image)));
        }
        if (html != null)
        {
            present |= KayaWire.ClipHtml;
            values.Add(html);
        }
        if (text != null)
        {
            present |= KayaWire.ClipText;
            values.Add(text);
        }
        tx.Records.Add(KayaWire.TxCopy(
            present, (uint)files.Count, (uint)custom.Count, values.ToArray()));
    }
}

/// The drag chain: the copy chain's representations plus the operations
/// the source allows; Declare() sends it. An EMPTY chain withdraws
/// (docs/dnd-plan.md D1, D2).
sealed class DragRef
{
    readonly Tx tx;
    readonly ulong widget;
    readonly object[] keys;
    string? text;
    string? html;
    byte[]? image;
    uint ops;
    readonly List<ulong> files = new();
    readonly List<(string Id, byte[] Bytes)> custom = new();

    internal DragRef(Tx tx, ulong widget, object[]? keys = null)
    {
        this.tx = tx;
        this.widget = widget;
        this.keys = keys ?? System.Array.Empty<object>();
    }

    public DragRef Text(string value)
    {
        text = value;
        return this;
    }

    public DragRef Html(string value)
    {
        html = value;
        return this;
    }

    public DragRef Image(byte[] bytes)
    {
        image = bytes;
        return this;
    }

    public DragRef File(PickedFile f)
    {
        files.Add(f.Handle);
        return this;
    }

    public DragRef Custom(string id, byte[] bytes)
    {
        Tx.AcceptList(new[] { id });
        custom.Add((id, bytes));
        return this;
    }

    /// Allow this operation (copy, move, or both across two calls).
    public DragRef Allow(Op op)
    {
        ops |= (uint)op;
        return this;
    }

    public void Declare()
    {
        uint present = 0;
        var values = new List<object>();
        foreach (var (id, bytes) in custom)
        {
            values.Add(id);
            values.Add(new KayaWire.BlobHandle(Kaya.RegisterBlob(bytes)));
        }
        foreach (var handle in files)
            values.Add((long)handle);
        if (image != null)
        {
            present |= KayaWire.ClipImage;
            values.Add(new KayaWire.BlobHandle(Kaya.RegisterBlob(image)));
        }
        if (html != null)
        {
            present |= KayaWire.ClipHtml;
            values.Add(html);
        }
        if (text != null)
        {
            present |= KayaWire.ClipText;
            values.Add(text);
        }
        bool empty = present == 0 && files.Count == 0 && custom.Count == 0;
        // KEYS FIRST, then the reps (set_column_headers' convention).
        values.InsertRange(0, keys);
        tx.Records.Add(KayaWire.TxSetDragSource(
            widget, present, (uint)files.Count, (uint)custom.Count,
            empty ? 0 : ops, (uint)keys.Length, 0, values.ToArray()));
    }
}

/// A TEMPLATE node's drag chain (docs/dnd-plan.md §4): each
/// representation is a CONSTANT or the ROW'S OWN FIELD — Text(row.Title)
/// binds the way Label(row.Title) does — resolved per stamped copy and
/// re-declared when that field changes. A file stays constant.
sealed class TplDragRef
{
    readonly Tx tx;
    readonly ulong node;
    string? text;
    uint? textField;
    string? html;
    uint? htmlField;
    byte[]? image;
    uint? imageField;
    uint ops;
    readonly List<ulong> files = new();
    readonly List<(string Id, byte[]? Bytes, uint? Field)> custom = new();

    internal TplDragRef(Tx tx, ulong node)
    {
        this.tx = tx;
        this.node = node;
    }

    public TplDragRef Text(string value)
    {
        text = value;
        return this;
    }

    public TplDragRef Text(Field<string> f)
    {
        textField = f.Index;
        return this;
    }

    public TplDragRef Html(string value)
    {
        html = value;
        return this;
    }

    public TplDragRef Html(Field<string> f)
    {
        htmlField = f.Index;
        return this;
    }

    public TplDragRef Image(byte[] bytes)
    {
        image = bytes;
        return this;
    }

    public TplDragRef Image(Field<byte[]> f)
    {
        imageField = f.Index;
        return this;
    }

    public TplDragRef File(PickedFile f)
    {
        files.Add(f.Handle);
        return this;
    }

    public TplDragRef Custom(string id, byte[] bytes)
    {
        Tx.AcceptList(new[] { id });
        custom.Add((id, bytes, null));
        return this;
    }

    public TplDragRef Custom(string id, Field<byte[]> f)
    {
        Tx.AcceptList(new[] { id });
        custom.Add((id, null, f.Index));
        return this;
    }

    /// Allow this operation (copy, move, or both across two calls).
    public TplDragRef Allow(Op op)
    {
        ops |= (uint)op;
        return this;
    }

    public void Declare()
    {
        uint present = 0;
        uint bound = 0;
        var values = new List<object>();
        // A bound slot rides as the i64 `level << 32 | field`; the slot
        // IS its index in the reps.
        bool Slot(uint? field)
        {
            if (field == null)
                return false;
            bound |= 1u << values.Count;
            values.Add((long)field.Value);
            return true;
        }
        foreach (var (id, bytes, field) in custom)
        {
            values.Add(id);
            if (!Slot(field))
                values.Add(new KayaWire.BlobHandle(Kaya.RegisterBlob(bytes!)));
        }
        foreach (var handle in files)
            values.Add((long)handle);
        if (image != null || imageField != null)
        {
            present |= KayaWire.ClipImage;
            if (!Slot(imageField))
                values.Add(new KayaWire.BlobHandle(Kaya.RegisterBlob(image!)));
        }
        if (html != null || htmlField != null)
        {
            present |= KayaWire.ClipHtml;
            if (!Slot(htmlField))
                values.Add(html!);
        }
        if (text != null || textField != null)
        {
            present |= KayaWire.ClipText;
            if (!Slot(textField))
                values.Add(text!);
        }
        bool empty = present == 0 && files.Count == 0 && custom.Count == 0;
        tx.Records.Add(KayaWire.TxSetDragSource(
            node, present, (uint)files.Count, (uint)custom.Count,
            empty ? 0 : ops, 0, bound, values.ToArray()));
    }
}

/// The read chain: which representations this read can use, and the
/// request id its one answer arrives under.
sealed class ClipReadRef
{
    readonly Tx tx;
    readonly ulong id;
    readonly List<string> accepting = new();
    Action<Tx, Representation?>? onResult;

    internal ClipReadRef(Tx tx, ulong id)
    {
        this.tx = tx;
        this.id = id;
    }

    public ClipReadRef Text() => Accept("text");
    public ClipReadRef Html() => Accept("html");
    public ClipReadRef Image() => Accept("image");
    public ClipReadRef Files() => Accept("files");

    /// Accept an app-defined format by id. Custom formats are tried
    /// FIRST, in the order named.
    public ClipReadRef Custom(string formatId) => Accept(formatId);

    internal ClipReadRef Accept(string kind)
    {
        accepting.Add(kind);
        return this;
    }

    /// Bind the one-shot handler to THIS request. The answer is null
    /// when the clipboard had nothing this read accepted — and null
    /// equally when the read was denied or the app was unfocused,
    /// because no platform says which.
    public ClipReadRef OnResult(Action<Tx, Representation?> handler)
    {
        onResult = handler;
        return this;
    }

    public ulong Send()
    {
        tx.Alive();
        byte[] record = KayaWire.TxReadClipboard(id, Tx.AcceptList(accepting));
        if (onResult != null)
            tx.App.clipboardReads[id] = onResult;
        tx.Records.Add(record);
        tx.RollbackActions.Add(() => tx.App.clipboardReads.Remove(id));
        return id;
    }
}
