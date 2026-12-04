package dev.kaya;

import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.reflect.Field;
import java.time.LocalDate;
import java.time.LocalTime;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.Optional;
import java.util.OptionalInt;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.CompletionStage;
import java.util.function.BiConsumer;
import java.util.function.Consumer;

/**
 * kaya's idiomatic surface for the JVM: id allocation, template scoping
 * and occurrence dispatch, over KayaRing and KayaWire (DESIGN.md's
 * binding conventions). The ring is read with Unsafe fenced access on
 * raw addresses, the one formulation ART does not break
 * (docs/traps.md).
 */
public final class KayaApp {
    // THE ONLY STATE HERE TOUCHED FROM ANOTHER THREAD — everything else
    // is app-thread-only by construction.
    private final Object postLock = new Object();
    private List<Consumer<Tx>> posted = new ArrayList<>();
    private List<Runnable> asyncJobs = new ArrayList<>();
    int transactionDepth;
    long liveAlert, liveFileDialog;

    /** One App per process; see the constructor. */
    private static final java.util.concurrent.atomic.AtomicBoolean BUILT =
            new java.util.concurrent.atomic.AtomicBoolean();

    /**
     * ONE APP PER PROCESS: kaya's core is a process-global singleton, so
     * two Apps mint ids from two counters into one scene and the core
     * dies on the first collision. A BACKSTOP AND NOT THE ANDROID MOUNT
     * RULE — kaya starts the app thread once per process there
     * (docs/deferred.md's mount entry) — so what this catches is an app
     * spawning a second entry itself.
     */
    public KayaApp() {
        if (BUILT.getAndSet(true)) {
            throw new IllegalStateException(
                    "kaya: a second App in this process — kaya's core is a process-global"
                            + " singleton and two Apps would both write it. One process, one"
                            + " App, built once and served with run(); on Android kaya starts"
                            + " the app thread itself and a relaunch never runs your entry"
                            + " again.");
        }
    }

    /** The closed standard-command vocabulary (DESIGN.md, Menus):
     * macOS places this one in the application menu, and every other
     * host leaves the item where the app declared it. */
    // A MISTYPED BARE STRING IS SILENT: it becomes a custom format id no
    // clipboard offers, so Paste stays dead and the paste hook never
    // fires, with nothing to see anywhere.
    public static final String ACCEPT_TEXT = "text";

    public static final String ACCEPT_HTML = "html";

    public static final String ACCEPT_IMAGE = "image";

    public static final String ACCEPT_FILES = "files";

    public static final String ROLE_SETTINGS = "settings";

    /** The three clipboard commands. They lower to the platform's own,
     * act on the FOCUSED widget, and work out their own enablement from
     * what the clipboard offers and what that widget accepts. copy()
     * and readClipboard() are the data layer, for overriding that
     * default (docs/clipboard-plan.md). */
    public static final String ROLE_CUT = "cut";

    public static final String ROLE_COPY = "copy";

    public static final String ROLE_PASTE = "paste";

    /** Undo asks the FOCUSED widget first — a text widget whose native
     * stack has something to give answers before the core's ledger does
     * — and works out its own enablement (docs/undo-plan.md D6). An app
     * that declares them writes nothing else for undo except
     * {@link Tx#undoable}. */
    public static final String ROLE_UNDO = "undo";

    public static final String ROLE_REDO = "redo";

    /**
     * A container's cross-axis child placement. Baseline is rows-only —
     * the root rejects it on columns.
     */
    public enum Align {
        START(0), CENTER(1), END(2), STRETCH(3), BASELINE(4);

        final long wire;

        Align(long wire) {
            this.wire = wire;
        }
    }

    /**
     * What a filled container's surface means (docs/tints-plan.md T1):
     * each backend draws it in the platform's own fill and foreground pair.
     */
    public enum Tint {
        ACCENT(KayaWire.TINT_ACCENT), SUCCESS(KayaWire.TINT_SUCCESS),
        WARNING(KayaWire.TINT_WARNING), CRITICAL(KayaWire.TINT_CRITICAL),
        NEUTRAL(KayaWire.TINT_NEUTRAL),
        /** A label's untinted text (docs/styling-pass-plan.md Y7). */
        NONE(KayaWire.TINT_NONE),
        /** The platform's panel over media (docs/styling-pass-plan.md Y3). */
        OVERLAY(KayaWire.TINT_OVERLAY),
        /** The overlay panel as a scrim, kaya choosing its darkness
         * (docs/layering-plan.md LY9). */
        OVERLAY_FADE(KayaWire.TINT_OVERLAY_FADE);

        final long wire;

        Tint(long wire) {
            this.wire = wire;
        }

        static Tint ofWire(long wire) {
            for (Tint t : values()) {
                if (t.wire == wire) {
                    return t;
                }
            }
            throw new IllegalArgumentException("kaya: " + wire + " is not a tint");
        }
    }

    /** An image's clip (docs/styling-pass-plan.md Y6): ROUNDED is the
     * platform's own medium corner, CIRCLE the inscribed circle, covering. */
    public enum Shape {
        RECT(KayaWire.SHAPE_RECT), ROUNDED(KayaWire.SHAPE_ROUNDED), CIRCLE(KayaWire.SHAPE_CIRCLE);

        final long wire;

        Shape(long wire) {
            this.wire = wire;
        }
    }

    /** Where an overlay of a layers container sits in its base's box
     * (docs/layering-plan.md LY3); leading and trailing follow the
     * layout's direction. */
    public enum Place {
        TOP_LEADING(KayaWire.PLACE_TOP_LEADING), TOP(KayaWire.PLACE_TOP),
        TOP_TRAILING(KayaWire.PLACE_TOP_TRAILING), LEADING(KayaWire.PLACE_LEADING),
        CENTER(KayaWire.PLACE_CENTER), TRAILING(KayaWire.PLACE_TRAILING),
        BOTTOM_LEADING(KayaWire.PLACE_BOTTOM_LEADING), BOTTOM(KayaWire.PLACE_BOTTOM),
        BOTTOM_TRAILING(KayaWire.PLACE_BOTTOM_TRAILING);

        final long wire;

        Place(long wire) {
            this.wire = wire;
        }
    }

    /**
     * A container's arrangement axis (docs/adaptive-layout-plan.md
     * D1/D2): row and column are ONE node this parameterizes, and the
     * prop is mutable. A widget stays addressable by its CREATION kind
     * whatever its axis says today.
     */
    public enum Axis {
        HORIZONTAL(KayaWire.AXIS_HORIZONTAL), VERTICAL(KayaWire.AXIS_VERTICAL);

        final long wire;

        Axis(long wire) {
            this.wire = wire;
        }
    }

    /**
     * A window's named size class (spec enum "size_class"; ruled
     * 2026-08-31): what {@link Widget#stackWhen} speaks in place of an
     * author-invented width. COMPACT is the whole surface today — the
     * platform's own class on iOS, narrower than 600 points everywhere
     * else. An app names a class, it never asks which one the window is.
     */
    public enum SizeClass {
        COMPACT(KayaWire.SIZE_CLASS_COMPACT);

        final long wire;

        SizeClass(long wire) {
            this.wire = wire;
        }
    }

    /**
     * SEMANTIC EMPHASIS (docs/styling-plan.md D4): what a widget MEANS,
     * never how it looks. Each variant fits one kind, and the ROOT
     * refuses the misfits at declare time. Not the {@code ROLE_*}
     * strings above, which are the MENU vocabulary on another wire
     * prop.
     */
    public enum Role {
        /** An action whose press destroys something — buttons. */
        DESTRUCTIVE(KayaWire.ROLE_DESTRUCTIVE),
        /** THE primary action — buttons. */
        PROMINENT(KayaWire.ROLE_PROMINENT),
        /** A text hierarchy heading — labels. The platform's heading
         * text style AND the accessibility heading trait. */
        HEADING(KayaWire.ROLE_HEADING),
        /** The footnote tier under the content it explains — labels.
         * The heading's counterpart, and the section-footer seat on a
         * grouped screen. */
        CAPTION(KayaWire.ROLE_CAPTION),
        /** An action at low emphasis — a row's accessory (Details, Open).
         * Buttons only. */
        PLAIN(KayaWire.ROLE_PLAIN),
        /** A checkbox drawn as the platform's SWITCH and reporting its
         * trait (docs/tasks-s2-plan.md T1): a setting that takes effect
         * at once. */
        SWITCH(KayaWire.ROLE_SWITCH),
        /** A label drawn as the platform's LINK, opening its href
         * through the platform's own opener (docs/tasks-s2-plan.md
         * T3). */
        LINK(KayaWire.ROLE_LINK),
        /** A row drawn as ONE text field in the platform's own style
         * around its field and buttons (docs/composer-plan.md §4). */
        COMPOSER(KayaWire.ROLE_COMPOSER),
        /** A checkbox drawn as the platform's toggle button, its glyph
         * its symbol (docs/media-player-plan.md M8). */
        TOGGLE(KayaWire.ROLE_TOGGLE);

        final long wire;

        Role(long wire) {
            this.wire = wire;
        }
    }

    /**
     * THE SEMANTIC ICON VOCABULARY (spec enum "symbol";
     * docs/styling-plan.md D6). An app names a CONCEPT and each backend
     * draws its own platform's glyph; the blob {@code icon} slot stays
     * for app-specific art. THE WIRE VALUES ARE APPEND-ONLY:
     * renumbering silently redraws every shipped app's menus.
     */
    /** One symbol segment of a segmented control: its name is its
     * accessible name and tooltip, its symbol the glyph it draws
     * (docs/segmented-plan.md G3). */
    public record Segment(String name, Symbol symbol) {}

    public enum Symbol {
        ADD(KayaWire.SYMBOL_ADD),
        REMOVE(KayaWire.SYMBOL_REMOVE),
        /** Destroying something, the wastebasket idiom — distinct from
         * {@link #REMOVE}, which takes an item out of a list. */
        DELETE(KayaWire.SYMBOL_DELETE),
        EDIT(KayaWire.SYMBOL_EDIT),
        /** Confirmation, the checkmark idiom. */
        DONE(KayaWire.SYMBOL_DONE),
        /** Dismissal, the ✕ idiom — not {@link #DELETE}. */
        CLOSE(KayaWire.SYMBOL_CLOSE),
        SEARCH(KayaWire.SYMBOL_SEARCH),
        SETTINGS(KayaWire.SYMBOL_SETTINGS),
        REFRESH(KayaWire.SYMBOL_REFRESH),
        INFO(KayaWire.SYMBOL_INFO),
        WARNING(KayaWire.SYMBOL_WARNING),
        /** The direction-relative pair: every platform mirrors these
         * under a right-to-left layout, so they mean BACKWARD and
         * FORWARD in reading order, never "left" and "right". */
        BACK(KayaWire.SYMBOL_BACK),
        FORWARD(KayaWire.SYMBOL_FORWARD),
        /** The overflow affordance (the ellipsis idiom). */
        MORE(KayaWire.SYMBOL_MORE),
        COPY(KayaWire.SYMBOL_COPY),
        PASTE(KayaWire.SYMBOL_PASTE),
        /** Favourite. */
        STAR(KayaWire.SYMBOL_STAR),
        LOCK(KayaWire.SYMBOL_LOCK),
        /** A person or account. */
        PERSON(KayaWire.SYMBOL_PERSON),
        HOME(KayaWire.SYMBOL_HOME),
        EMOJI(KayaWire.SYMBOL_EMOJI),
        SEND(KayaWire.SYMBOL_SEND),
        ATTACH(KayaWire.SYMBOL_ATTACH),
        MIC(KayaWire.SYMBOL_MIC),
        IMAGE_MISSING(KayaWire.SYMBOL_IMAGE_MISSING),
        PLAY(KayaWire.SYMBOL_PLAY),
        PAUSE(KayaWire.SYMBOL_PAUSE),
        NEXT(KayaWire.SYMBOL_NEXT),
        PREVIOUS(KayaWire.SYMBOL_PREVIOUS),
        SHUFFLE(KayaWire.SYMBOL_SHUFFLE),
        REPEAT(KayaWire.SYMBOL_REPEAT),
        REPEAT_ONE(KayaWire.SYMBOL_REPEAT_ONE),
        VOLUME(KayaWire.SYMBOL_VOLUME),
        QUEUE(KayaWire.SYMBOL_QUEUE),
        FAVORITE(KayaWire.SYMBOL_FAVORITE),
        MUTED(KayaWire.SYMBOL_MUTED),
        BOLD(KayaWire.SYMBOL_BOLD),
        ITALIC(KayaWire.SYMBOL_ITALIC),
        UNDERLINE(KayaWire.SYMBOL_UNDERLINE),
        STRIKETHROUGH(KayaWire.SYMBOL_STRIKETHROUGH),
        SAVE(KayaWire.SYMBOL_SAVE),
        PHONE(KayaWire.SYMBOL_PHONE),
        VIDEO(KayaWire.SYMBOL_VIDEO),
        MIC_OFF(KayaWire.SYMBOL_MIC_OFF),
        VIDEO_OFF(KayaWire.SYMBOL_VIDEO_OFF),
        HANG_UP(KayaWire.SYMBOL_HANG_UP),
        MARK_UNREAD(KayaWire.SYMBOL_MARK_UNREAD),
        ARCHIVE(KayaWire.SYMBOL_ARCHIVE);

        final long wire;

        Symbol(long wire) {
            this.wire = wire;
        }

        static Symbol ofWire(long wire) {
            for (Symbol s : values()) {
                if (s.wire == wire) {
                    return s;
                }
            }
            throw new IllegalArgumentException("kaya: " + wire + " is not a symbol");
        }
    }

    /**
     * WHICH PLATFORM A PER-PLATFORM BRAND VALUE IS FOR (spec enum
     * "platform"; docs/styling-plan.md Slice 2b). AN APP NAMES THESE,
     * IT NEVER ASKS WHICH ONE IT IS: there is no
     * {@code Platform.current()}, since the JVM reports {@code os.name =
     * Linux} on Android (docs/deferred.md, the per-platform accent
     * entry).
     */
    public enum Platform {
        MAC(KayaWire.PLATFORM_MAC),
        IOS(KayaWire.PLATFORM_IOS),
        LINUX(KayaWire.PLATFORM_LINUX),
        WINDOWS(KayaWire.PLATFORM_WINDOWS),
        ANDROID(KayaWire.PLATFORM_ANDROID);

        final long wire;

        Platform(long wire) {
            this.wire = wire;
        }
    }

    // The brand/identity record mask bits: the generator emits no
    // constant for them. Each says a slot in the record's tail means
    // something; an empty string rides there when it does not, so the
    // field count never varies with the payload.
    private static final int BRAND_MASK_LIGHT = 1;
    private static final int BRAND_MASK_DARK = 2;
    private static final int TYPEFACE_MASK_FONT = 1;

    // No `nodes`: template nodes draw from `widgets`, one sequence per
    // app (DESIGN.md, Binding conventions).
    private long signals, widgets, collections, menuItems;
    private final Map<Long, Consumer<Tx>> widgetHandlers = new HashMap<>();
    private final Map<Long, Consumer<Tx>> widgetActivates = new HashMap<>();
    private final Map<Long, BiConsumer<Tx, List<Object>>> nodeActivates = new HashMap<>();
    private final Map<Long, Consumer<Tx>> widgetSelects = new HashMap<>();
    private final Map<Long, BiConsumer<Tx, List<Object>>> nodeSelects = new HashMap<>();
    // Table sort requests, keyed by the For container's widget id
    // (docs/tables-plan.md): the handler receives the 0-based column.
    private final Map<Long, BiConsumer<Tx, Integer>> sortHandlers = new HashMap<>();
    // A NESTED table's sort requests, keyed by the For's TEMPLATE NODE:
    // one registration serves every stamped copy, and the occurrence's
    // key path says which copy was clicked.
    private final Map<Long, SortHandler> nodeSorts = new HashMap<>();
    // Each canvas's declared viewbox, so a redraw in a LATER transaction
    // does not have to repeat it (docs/canvas-plan.md §2.2).
    private final Map<Long, Viewbox> canvasViewboxes = new HashMap<>();
    // Each canvas's drawing-as-a-function-of-size (docs/canvas-plan.md
    // §3.2.1), keyed by canvas id. WIDENED AT REGISTRATION, an on_draw's
    // time slot ignored: a tick canvas is asked once as a plain
    // draw_requested before its first frame and would otherwise draw
    // nothing until the clock moved.
    private final Map<Long, TickHandler> canvasDraws = new HashMap<>();
    // Menu dispatch tables, keyed by MENU ITEM id — their own id space,
    // separate from every widget/node table. The node flavors receive
    // the stamped copy's key path.
    final Map<Long, Consumer<Tx>> menuActivated = new HashMap<>();
    final Map<Long, BiConsumer<Tx, List<Object>>> menuActivatedNode = new HashMap<>();
    final Map<Long, BiConsumer<Tx, Boolean>> menuToggled = new HashMap<>();
    final Map<Long, ToggleHandler> menuToggledNode = new HashMap<>();
    final Map<Long, BiConsumer<Tx, Integer>> menuSelected = new HashMap<>();
    final Map<Long, MenuSelectHandler> menuSelectedNode = new HashMap<>();
    private final Map<Long, BiConsumer<Tx, List<Object>>> nodeHandlers = new HashMap<>();
    private final Map<Long, BiConsumer<Tx, String>> widgetChanges = new HashMap<>();
    private final Map<Long, BiConsumer<Tx, String>> widgetSubmits = new HashMap<>();
    // A rich textarea's addressed edits and toolbar acts, plus the
    // mirror both fold into (docs/rich-text-plan.md R1).
    private final Map<Long, BiConsumer<Tx, Edit>> widgetEdits = new HashMap<>();
    private final Map<Long, BiConsumer<Tx, Format>> widgetFormats = new HashMap<>();
    private final Map<Long, Document> documents = new HashMap<>();
    // A stamped copy's own acts (docs/rich-text-plan.md §19): the
    // handlers, and the template node -> (collection, field) every
    // document-bound textarea registers so the act folds into its row.
    private final Map<Long, EditHandler> nodeEdits = new HashMap<>();
    private final Map<Long, FormatHandler> nodeFormats = new HashMap<>();
    private final Map<Long, BiConsumer<Tx, Selection>> widgetSelections = new HashMap<>();
    private final Map<Long, SelectionHandler> nodeSelections = new HashMap<>();
    private final Map<Long, long[]> documentBinds = new HashMap<>();
    private final Map<Long, ChangeHandler> nodeChanges = new HashMap<>();
    private final Map<Long, ChangeHandler> nodeSubmits = new HashMap<>();
    private final Map<Long, BiConsumer<Tx, Boolean>> widgetToggles = new HashMap<>();
    private final Map<Long, BiConsumer<Tx, Double>> widgetValues = new HashMap<>();
    private final Map<Long, ValueHandler> nodeValues = new HashMap<>();
    private final Map<Long, BiConsumer<Tx, Double>> widgetCommits = new HashMap<>();
    private final Map<Long, ValueHandler> nodeCommits = new HashMap<>();
    private final Map<Long, BiConsumer<Tx, LocalDate>> widgetDates = new HashMap<>();
    private final Map<Long, DateHandler> nodeDates = new HashMap<>();
    private final Map<Long, BiConsumer<Tx, Color>> widgetColors = new HashMap<>();
    private final Map<Long, ColorHandler> nodeColors = new HashMap<>();
    private final Map<Long, RangeChange> widgetRangeMoves = new HashMap<>();
    private final Map<Long, RangeHandler> nodeRangeMoves = new HashMap<>();
    private final Map<Long, RangeChange> widgetRangeCommits = new HashMap<>();
    private final Map<Long, RangeHandler> nodeRangeCommits = new HashMap<>();
    private final Map<Long, BiConsumer<Tx, LocalTime>> widgetTimes = new HashMap<>();
    private final Map<Long, TimeHandler> nodeTimes = new HashMap<>();
    // Window lifecycle: one handler each, receiving the window id.
    final java.util.Map<Long, Consumer<Tx>> closeRequested = new java.util.HashMap<>();
    final java.util.Map<Long, Consumer<Tx>> entryPopped = new java.util.HashMap<>();
    final java.util.Map<Long, Consumer<Tx>> backRequested = new java.util.HashMap<>();
    // Per-sheet, keyed by sheet surface id (docs/sheet-plan.md).
    final java.util.Map<Long, Consumer<Tx>> sheetDismissed = new java.util.HashMap<>();
    final java.util.Map<Long, Consumer<Tx>> dismissRequested = new java.util.HashMap<>();
    final java.util.Map<Long, Consumer<Tx>> sectionSelected = new java.util.HashMap<>();
    // Per document and per window (docs/doctabs-plan.md §2.3).
    final Map<Long, Consumer<Tx>> documentSelected = new HashMap<>();
    final Map<Long, Consumer<Tx>> documentCloseRequested = new HashMap<>();
    final Map<Long, Consumer<Tx>> documentClosed = new HashMap<>();
    final Map<Long, DocumentMove> documentMoved = new HashMap<>();
    final Map<Long, Consumer<Tx>> newDocument = new HashMap<>();
    final Map<Long, BiConsumer<Tx, List<Long>>> documentsCloseRequested = new HashMap<>();
    final Map<Long, DocumentsDetach> documentsDetached = new HashMap<>();
    // NOT one-shot (docs/fullscreen-plan.md).
    final java.util.Map<Long, BiConsumer<Tx, Boolean>> fullscreenChanged = new java.util.HashMap<>();
    private final java.util.Map<Long, BiConsumer<Tx, java.util.List<PickedFile>>> fileDialogs =
            new java.util.HashMap<>();
    // One-shot, keyed by the GUEST's notification id (the alert's
    // grammar; many may be live at once).
    private final java.util.Map<Long, BiConsumer<Tx, NotificationOutcome>> notifications =
            new java.util.HashMap<>();
    // NOT one-shot, and not keyed at all: the process-level handler for
    // a result whose id has none above (docs/tasks-s9-plan.md R1). A
    // relaunched process never called show().
    private NotificationActivationHandler notificationActivation;
    /** PROCESS-LEVEL like the one above: a leftover backup arrives before
     * the app could have asked for anything (RD15 B). */
    private BiConsumer<Tx, LeftoverBackup> backupLeft;
    // NOT one-shot either: a route declared by link() answers every URL
    // that matches it, for the life of the process
    // (docs/app-links-plan.md §4), and the core owns the pattern table —
    // nothing is kept here but the handler.
    private final java.util.Map<Long, LinkHandler> links = new java.util.HashMap<>();
    private long nextLinkRoute;
    // link() may be called before the first transaction, so its record
    // waits here for one (Tx.submit drains it head-first). Package
    // scope, not private: tools/checks/java-notify reads the bytes back.
    final java.util.List<byte[]> pendingRecords = new java.util.ArrayList<>();

    private final java.util.Map<Long, BiConsumer<Tx, AlertChoice>> alerts =
            new java.util.HashMap<>();
    private final java.util.Map<Long, BiConsumer<Tx, ToastOutcome>> toasts =
            new java.util.HashMap<>();
    private long nextAlert;
    // Players get their own id space (docs/media-plan.md §2); the
    // mirror each occurrence moves before any handler runs, and the
    // handlers per player.
    private long nextPlayer;
    private final Map<Long, PlayerReading> playerReadings = new HashMap<>();
    private final Map<Long, PlayerTracks> playerTracks = new HashMap<>();
    private final Map<Long, String> playerCues = new HashMap<>();
    private final Map<Long, BiConsumer<Tx, PlayerState>> playerStates = new HashMap<>();
    private final Map<Long, Consumer<Tx>> playerEnded = new HashMap<>();
    private final Map<Long, FailedHandler> playerFailed = new HashMap<>();
    private final Map<Long, BiConsumer<Tx, Long>> playerSeeks = new HashMap<>();
    private final Map<Long, BiConsumer<Tx, Long>> playerPositions = new HashMap<>();
    private final Map<Long, BiConsumer<Tx, PlayerTracks>> playerTrackHandlers = new HashMap<>();
    private final Map<Long, BiConsumer<Tx, String>> playerCueHandlers = new HashMap<>();
    private final Map<Long, BiConsumer<Tx, Double>> widgetVisibility = new HashMap<>();
    private final Map<Long, VisibilityHandler> nodeVisibility = new HashMap<>();
    private final Map<Long, BiConsumer<Tx, List<Object>>> imageNeeded = new HashMap<>();
    private final Map<Long, BiConsumer<Tx, List<Object>>> imageReleased = new HashMap<>();
    private final Map<Long, List<KayaRecords.ImageFeed>> imageFeeds = new HashMap<>();
    private BiConsumer<Tx, SessionAction> sessionHandler;
    // Captures get their own id space (docs/capture-plan.md §2); the
    // mirror each occurrence moves before any handler runs, the handlers.
    private long nextCapture;
    // Voice outputs get their own id space (docs/capture-plan.md §5).
    private long nextVoice;
    private final Map<Long, VoiceRoute> voiceRoutes = new HashMap<>();
    private final Map<Long, VoiceRouteHandler> voiceHandlers = new HashMap<>();
    private final Map<Long, CaptureReading> captureReadings = new HashMap<>();
    private final Map<CaptureKind, Permission> permissions = new java.util.EnumMap<>(CaptureKind.class);
    private List<CaptureDevice> captureDeviceList = List.of();
    private final Map<Long, BiConsumer<Tx, CaptureReading>> captureStates = new HashMap<>();
    private final Map<Long, CaptureFailedHandler> captureFailed = new HashMap<>();
    private final Map<Long, BiConsumer<Tx, Long>> captureOverruns = new HashMap<>();
    private PermissionHandler permissionHandler;
    private BiConsumer<Tx, List<CaptureDevice>> captureDevicesHandler;
    private BiConsumer<Tx, List<String>> fontFamiliesHandler;
    private FontFacesHandler fontFacesHandler;
    private final java.util.Map<Long, BiConsumer<Tx, FontChoice>> fontDialogs = new java.util.HashMap<>();
    // The capture callbacks by capture id, process-wide as the core's sinks
    // are: written on the app thread, read on kaya's capture thread.
    static final Map<Long, CaptureFrameCallback> captureFrames =
            new java.util.concurrent.ConcurrentHashMap<>();
    static final Map<Long, CaptureSamplesCallback> captureSampleSinks =
            new java.util.concurrent.ConcurrentHashMap<>();
    // The reader's three id spaces (docs/media-plan.md §8 ruling 4), each
    // reader's read in flight, the reads the app gave up on, the
    // handlers and awaited futures per read.
    private long nextReader;
    private long nextRead;
    private long nextImage;
    final Map<Long, Long> readsInFlight = new HashMap<>();
    final java.util.Set<Long> abandonedReads = new java.util.HashSet<>();
    final Map<Long, BiConsumer<Tx, Frame>> frameHandlers = new HashMap<>();
    final Map<Long, ProgressHandler> progressHandlers = new HashMap<>();
    final Map<Long, BiConsumer<Tx, Peaks>> peaksHandlers = new HashMap<>();
    final Map<Long, BiConsumer<Tx, ReadOutcome>> doneHandlers = new HashMap<>();
    final Map<Long, ReadWaiter<?>> readWaiters = new HashMap<>();
    private final Map<Long, BiConsumer<Tx, ImageLoad>> imageLoads = new HashMap<>();
    private long nextFileDialog;
    // One-shot, keyed by request id — the alert's request/result
    // grammar.
    private final java.util.Map<Long, BiConsumer<Tx, Representation>> clipboardReads =
            new java.util.HashMap<>();
    private final java.util.Map<Long, BiConsumer<Tx, Representation>> widgetPastes =
            new java.util.HashMap<>();
    private final java.util.Map<Long, PasteHandler> nodePastes = new java.util.HashMap<>();
    private final java.util.Map<Long, BiConsumer<Tx, Dropped>> widgetDrops =
            new java.util.HashMap<>();
    private final java.util.Map<Long, DropHandler> nodeDrops = new java.util.HashMap<>();
    private final java.util.Map<Long, BiConsumer<Tx, Op>> dragEnded =
            new java.util.HashMap<>();
    private final java.util.Map<Long, DragEndedHandler> nodeDragEnded =
            new java.util.HashMap<>();
    private long nextClipboardRead;
    // Undo/redo handlers, keyed by WINDOW because the ledger is. NOT
    // one-shot, unlike the alert's: a history is walked as often as the
    // user likes.
    private final java.util.Map<Long, UndoHandler> undone = new java.util.HashMap<>();
    private final java.util.Map<Long, UndoHandler> redone = new java.util.HashMap<>();
    // How to rebuild a collection entry's model value from the wire
    // fields an undo hands back. Registered where the collection is
    // declared, the only place the guest's type is known.
    final Map<Long, java.util.function.BiFunction<Integer, List<Object>, Object>> rebuild =
            new HashMap<>();
    final java.util.Map<Long, Consumer<Tx>> windowClosed = new java.util.HashMap<>();
    private final Map<Long, ToggleHandler> nodeToggles = new HashMap<>();
    // The ambient parent stack: constructors parent to the top, and 0
    // is the template-root sentinel.
    final java.util.List<Long> parents = new java.util.ArrayList<>();
    // Fors opened and not yet closed by their loop; non-zero at submit
    // is the refusal in submitIfAny.
    int openTraces;
    // >0 while a template body is being declared (a For body, a When
    // body, or an open row trace); openFors tracks Fors only. The
    // template records once and replays, so a model read inside its body
    // would bake one snapshot into every stamp — mirror reads throw
    // while this is armed; live-zone, handler and build reads stay legal.
    int tplDepth;
    // Signals recomputed from a collection after each of its
    // mutations, written into the same transaction.
    private final Map<Long, List<Consumer<Tx>>> derived = new HashMap<>();

    /** A template entry's change handler: the stamped copy's keys, then
     * the entry's new text. */
    /** One family's faces, answering {@link Tx#listFontFaces}
     * (docs/font-picker-plan.md §4.4). */
    @FunctionalInterface
    public interface FontFacesHandler {
        void accept(Tx tx, String family, List<FontFace> faces);
    }

    @FunctionalInterface
    public interface ChangeHandler {
        void accept(Tx tx, List<Object> keys, String text);
    }

    /** A stamped copy's edit handler: the copy's keys, then the edit.
     * The row's Document field already carries it (docs/rich-text-plan.md
     * §19). */
    @FunctionalInterface
    public interface EditHandler {
        void accept(Tx tx, List<Object> keys, Edit edit);
    }

    /** A stamped copy's format handler, EditHandler's twin one act
     * over. */
    @FunctionalInterface
    public interface FormatHandler {
        void accept(Tx tx, List<Object> keys, Format act);
    }

    /** A stamped copy's selection handler (docs/phone-format-plan.md §3). */
    @FunctionalInterface
    public interface SelectionHandler {
        void accept(Tx tx, List<Object> keys, Selection selection);
    }

    /** A template widget's paste handler: the stamped copy's keys, then
     * the one representation that arrived. */
    @FunctionalInterface
    public interface PasteHandler {
        void accept(Tx tx, List<Object> keys, Representation clip);
    }

    /** A template widget's drop handler: the stamped copy's keys, then
     * what the drop delivered (docs/dnd-plan.md §4). */
    @FunctionalInterface
    public interface DropHandler {
        void accept(Tx tx, List<Object> keys, Dropped drop);
    }

    /** A template widget's drag-ended handler: the stamped copy's keys,
     * then what its drag settled on — null for cancelled or refused. */
    @FunctionalInterface
    public interface DragEndedHandler {
        void accept(Tx tx, List<Object> keys, Op operation);
    }

    /** A template checkbox's toggle handler: the stamped copy's keys,
     * then the box's new state. */
    @FunctionalInterface
    public interface ToggleHandler {
        void accept(Tx tx, List<Object> keys, boolean checked);
    }

    /** A template slider's or choice widget's change handler: the
     * stamped copy's keys, then the new value — a choice widget's being
     * its 0-based option index, widened, because the wire carries every
     * Value as an F64. */
    @FunctionalInterface
    public interface ValueHandler {
        void accept(Tx tx, List<Object> keys, double value);
    }

    /** A template date picker's pick handler: the stamped copy's keys,
     * then the COMMITTED date (docs/datetime-plan.md D7). */
    @FunctionalInterface
    public interface DateHandler {
        void accept(Tx tx, List<Object> keys, LocalDate date);
    }

    /** A template colour picker's handler: the copy's keys, then the
     * settled colour (docs/color-picker-plan.md §2). */
    @FunctionalInterface
    public interface ColorHandler {
        void accept(Tx tx, List<Object> keys, Color color);
    }

    /** A live range's handler: both thumbs' values, never half a pair
     * (docs/range-plan.md §2). */
    @FunctionalInterface
    public interface RangeChange {
        void accept(Tx tx, double low, double high);
    }

    /** A document the user dragged: the window and index it landed at
     * (docs/doctabs-plan.md §2.3). */
    public interface DocumentMove {
        void accept(Tx tx, long window, int index);
    }

    /** Documents the user moved out into a new native window, which kaya
     * names (docs/doctabs-plan.md §1.2). */
    public interface DocumentsDetach {
        void accept(Tx tx, long window, List<Long> documents);
    }

    /** A template range's handler: the stamped copy's keys, then both
     * values. */
    @FunctionalInterface
    public interface RangeHandler {
        void accept(Tx tx, List<Object> keys, double low, double high);
    }

    /** A template time picker's pick handler: the copy's keys, then the
     * committed time. */
    @FunctionalInterface
    public interface TimeHandler {
        void accept(Tx tx, List<Object> keys, LocalTime time);
    }

    /** A nested table's header-click handler: the stamped copy's keys,
     * then the 0-based column. The keys ARE part of the message — they
     * name the copy whose bar {@link Tx#columnsAt} must re-declare. */
    @FunctionalInterface
    public interface SortHandler {
        void accept(Tx tx, List<Object> keys, int column);
    }

    /** A notification's answer: the user opened it, sent text from its
     * reply field, or the platform would not post it
     * (docs/notification-reply-plan.md). */
    public sealed interface NotificationOutcome {
        record Activated() implements NotificationOutcome {
            @Override
            public String toString() {
                return "activated";
            }
        }

        record Refused() implements NotificationOutcome {
            @Override
            public String toString() {
                return "refused";
            }
        }

        /** The text the user sent from the notification's reply field. */
        record Replied(String text) implements NotificationOutcome {
            @Override
            public String toString() {
                return "replied";
            }
        }

        NotificationOutcome ACTIVATED = new Activated();
        NotificationOutcome REFUSED = new Refused();

        /** The wire's number, refused naming one this build does not
         * know. A reply arrives as its own record, carrying its text. */
        static NotificationOutcome fromWire(int number) {
            NotificationOutcome known = switch (number) {
                case KayaWire.NOTIFICATION_OUTCOME_ACTIVATED -> ACTIVATED;
                case KayaWire.NOTIFICATION_OUTCOME_REFUSED -> REFUSED;
                default -> null;
            };
            if (known == null) {
                throw new IllegalStateException("kaya: outcome " + number
                        + " is not a notification outcome this build knows");
            }
            return known;
        }
    }

    /** The process-level notification handler: the notification's id,
     * then the outcome. The id IS part of the message — a relaunched
     * process has no registration to correlate it with
     * (docs/tasks-s9-plan.md R1). */
    @FunctionalInterface
    public interface NotificationActivationHandler {
        void accept(Tx tx, long notification, NotificationOutcome outcome);
    }

    /** A link route's handler: the captures the core read out of the
     * URL, by name (docs/app-links-plan.md §4). The URL itself is not
     * handed over — kaya matches once, in the core. */
    @FunctionalInterface
    public interface LinkHandler {
        void accept(Tx tx, java.util.Map<String, String> params);
    }

    /** A node-anchored radio group's pick handler: the stamped copy's
     * keys, then the new 0-based option index. */
    @FunctionalInterface
    public interface MenuSelectHandler {
        void accept(Tx tx, List<Object> keys, int index);
    }

    /** A {@code redraw} canvas's drawing, as a function of the size
     * layout assigned it (docs/canvas-plan.md §3.2.1). NO Tx: a drawing
     * is not an app edit — the binding submits the one record itself. */
    @FunctionalInterface
    public interface DrawHandler {
        void accept(Draw d, Viewbox size);
    }

    /** The same on the platform's frame clock, plus that frame's time in
     * seconds. THE TIME IS THE PLATFORM'S: a guest reading its own clock
     * re-imports exactly the jitter Choreographer's frame time and
     * CADisplayLink's targetTimestamp were built to remove
     * (docs/canvas-plan.md §15.4). */
    @FunctionalInterface
    public interface TickHandler {
        void accept(Draw d, Viewbox size, double time);
    }

    /** One signal the undo put back. */
    public record UndoSignal(long signal, Object value) {}

    /** One field's restored text: an EMPTY {@code path} means {@code id}
     * is a live widget's, and a non-empty one means it is the template
     * node of a stamped copy, at that key path. THE DELTA IS THE ONLY
     * NOTIFICATION — restoring a typing episode never echoes
     * (docs/undo-plan.md D5). */
    public record UndoText(long id, List<Object> path, String text) {}

    /** One collection entry's restored state. {@code present} false is
     * "the restored state does not have this entry at all", and then
     * {@code variant} and {@code fields} are empty. */
    public record UndoEntry(
            long collection,
            List<Object> path,
            Object key,
            boolean present,
            int variant,
            List<Object> fields) {}

    /** One collection instance's restored key order — position is the
     * one thing per-entry statements cannot carry. */
    public record UndoOrder(long collection, List<Object> path, List<Object> keys) {}

    /**
     * What an undo or a redo PUT BACK (docs/undo-plan.md D5). A
     * STATEMENT, NOT A REPLAY: every member says what a thing now IS,
     * so applying one twice is still correct.
     */
    public record UndoDelta(
            List<UndoSignal> signals,
            List<UndoText> texts,
            List<UndoEntry> entries,
            List<UndoOrder> orders) {}

    /** An undo's or a redo's handler: the group's authored label (EMPTY
     * for a typing episode) and what the core put back. */
    @FunctionalInterface
    public interface UndoHandler {
        void accept(Tx tx, String label, UndoDelta delta);
    }

    // The collection is the model — the only copy: every mutation op
    // edits it and queues the wire delta in the same call, so reads are
    // exactly the writes. childCollections records the
    // declared-inside-a-For edges the model purges along when a parent
    // entry's copy is torn down.
    private final Map<Long, List<Instance>> model = new HashMap<>();
    private final Map<Long, List<Long>> childCollections = new HashMap<>();
    private final List<Long> openFors = new ArrayList<>();

    // The minter's counters: the highest I64 key each collection
    // INSTANCE has minted or absorbed, keyed by path the way the model
    // itself is. On the app and not on the Tx, deliberately — the
    // rollback journal restores the model, never these, so a key spent
    // by an abandoned transaction stays spent (see Tx.insertFresh).
    private final Map<Long, Map<List<Object>, Long>> fresh = new HashMap<>();

    /**
     * The next fresh key for one instance: counter+1, and the counter
     * keeps it. Monotonic by construction — nothing else writes it
     * downwards (see {@link Tx#insertFresh}).
     */
    private long mintKey(long coll, List<Object> path) {
        Map<List<Object>, Long> counters = fresh.computeIfAbsent(coll, k -> new HashMap<>());
        // Copied: it is the map's key from now on.
        List<Object> at = List.copyOf(path);
        long next = counters.getOrDefault(at, 0L) + 1;
        counters.put(at, next);
        return next;
    }

    /**
     * An explicit key, shown to the minter on its way into the table.
     * A numeric key at or above the counter carries it up so the next
     * mint clears it; anything else moves nothing. INTEGER COUNTS AS
     * I64 ({@code KayaWire.encodeValue} sends both as VALUE_I64), so
     * {@code insert(tx, 7, ...)} draws on the minter's space.
     */
    private void absorbKey(long coll, List<Object> path, Object key) {
        long n;
        if (key instanceof Long) {
            n = (Long) key;
        } else if (key instanceof Integer) {
            n = (Integer) key;
        } else {
            return;
        }
        Map<List<Object>, Long> counters = fresh.computeIfAbsent(coll, k -> new HashMap<>());
        List<Object> at = List.copyOf(path);
        if (n > counters.getOrDefault(at, 0L)) {
            counters.put(at, n);
        }
    }

    /** One key/value pair of a collection instance, in insertion order. */
    /** One collection_patch_if gathering its setters (Tx#openPatchIf). */
    static final class PatchIfRecord {
        final Collection c;
        final Object key;
        final int guardField;
        final Object guard;
        final boolean holds;
        final List<Object> fields = new ArrayList<>();
        final List<Object> values = new ArrayList<>();

        PatchIfRecord(Collection c, Object key, int guardField, Object guard, boolean holds) {
            this.c = c;
            this.key = key;
            this.guardField = guardField;
            this.guard = guard;
            this.holds = holds;
        }
    }

    public static final class Entry {
        public final Object key;
        public final Object value;

        Entry(Object key, Object value) {
            this.key = key;
            this.value = value;
        }
    }

    /**
     * One instance of a collection: the table inside the stamped copy
     * selected by path (the empty path for a live-zone collection).
     */
    private static final class Instance {
        final List<Object> path;
        final List<Entry> entries = new ArrayList<>();

        Instance(List<Object> path) {
            this.path = path;
        }

        Instance copy() {
            Instance c = new Instance(path);
            c.entries.addAll(entries);
            return c;
        }
    }

    private Instance instanceOf(long coll, List<Object> path) {
        for (Instance instance : model.getOrDefault(coll, java.util.Collections.emptyList())) {
            if (instance.path.equals(path)) {
                return instance;
            }
        }
        return null;
    }

    /**
     * A collection declared inside a For's template is torn down with
     * its copies: record the edge so the model purges along it.
     */
    private void registerCollection(long id) {
        if (!openFors.isEmpty()) {
            childCollections
                    .computeIfAbsent(openFors.get(openFors.size() - 1), k -> new ArrayList<>())
                    .add(id);
        }
    }

    /** A signal carrying its value type, so writes are checked at
     * compile time. */
    public static final class Signal<V> {
        final long id;

        Signal(long id) {
            this.id = id;
        }
    }

    /** The alert's answer: one of the (at most two) actions, or the
     * always-present cancel — the wire's three choices. */
    public enum AlertChoice {
        ACTION0(KayaWire.ALERT_CHOICE_ACTION0, "action0"),
        ACTION1(KayaWire.ALERT_CHOICE_ACTION1, "action1"),
        CANCEL(KayaWire.ALERT_CHOICE_CANCEL, "cancel");

        final int wire;
        final String spelling;

        AlertChoice(int wire, String spelling) {
            this.wire = wire;
            this.spelling = spelling;
        }

        @Override
        public String toString() {
            return spelling;
        }

        /** The wire's number, refused naming one this build does not
         * know. A SWITCH over the wire's compile-time constants:
         * {@code values()} clones the backing array on every call, and
         * this runs once per alert result. */
        static AlertChoice fromWire(int number) {
            AlertChoice known = switch (number) {
                case KayaWire.ALERT_CHOICE_ACTION0 -> ACTION0;
                case KayaWire.ALERT_CHOICE_ACTION1 -> ACTION1;
                case KayaWire.ALERT_CHOICE_CANCEL -> CANCEL;
                default -> null;
            };
            if (known == null) {
                throw new IllegalStateException("kaya: alert choice " + number
                        + ", which this build does not know");
            }
            return known;
        }
    }

    /** A toast's one answer (docs/toast-plan.md T5): the user pressed its
     * action, or it went away any other way. */
    public enum ToastOutcome {
        ACTION(KayaWire.TOAST_OUTCOME_ACTION, "action"),
        CLOSED(KayaWire.TOAST_OUTCOME_CLOSED, "closed");

        final int wire;
        final String spelling;

        ToastOutcome(int wire, String spelling) {
            this.wire = wire;
            this.spelling = spelling;
        }

        @Override
        public String toString() {
            return spelling;
        }

        static ToastOutcome fromWire(int number) {
            ToastOutcome known = switch (number) {
                case KayaWire.TOAST_OUTCOME_ACTION -> ACTION;
                case KayaWire.TOAST_OUTCOME_CLOSED -> CLOSED;
                default -> null;
            };
            if (known == null) {
                throw new IllegalStateException("kaya: toast outcome " + number
                        + ", which this build does not know");
            }
            return known;
        }
    }

    /** How long a toast stays: the platform's shorter or longer time
     * (docs/toast-plan.md T6). */
    public enum ToastDuration {
        SHORT(KayaWire.TOAST_DURATION_SHORT),
        LONG(KayaWire.TOAST_DURATION_LONG);

        final int wire;

        ToastDuration(int wire) {
            this.wire = wire;
        }
    }

    enum ToastAction {
        NONE(KayaWire.TOAST_ACTION_NONE),
        APP(KayaWire.TOAST_ACTION_APP),
        UNDO(KayaWire.TOAST_ACTION_UNDO);

        final int wire;

        ToastAction(int wire) {
            this.wire = wire;
        }
    }

    /** The toast chain (docs/toast-plan.md T15): the alert's grammar, one
     * SHOW_TOAST record sent at show(). A second toast in the same window
     * replaces this one, which answers {@link ToastOutcome#CLOSED}. */
    public static class ToastRef {
        private final Tx tx;
        private final KayaApp app;
        private final long id;
        private final String text;
        private long window;
        private ToastAction action = ToastAction.NONE;
        private String actionLabel = "";
        private ToastDuration duration = ToastDuration.SHORT;
        private BiConsumer<Tx, ToastOutcome> onResult;
        private boolean sent;

        ToastRef(Tx tx, KayaApp app, long id, String text) {
            this.tx = tx;
            this.app = app;
            this.id = id;
            this.text = text;
        }

        /** Show it in this window instead of the primary. */
        public ToastRef inWindow(long window) {
            this.window = window;
            return this;
        }

        /** Offer one button, labelled by the app; its press answers
         * {@link ToastOutcome#ACTION}. */
        public ToastRef action(String label) {
            if (action == ToastAction.NONE) action = ToastAction.APP;
            actionLabel = label;
            return this;
        }

        /** Make the button the window's undo of THIS transaction's step:
         * the transaction must be undoable, and the press undoes it as
         * Edit > Undo would ({@code onUndone} hears it), then answers
         * {@link ToastOutcome#ACTION}. */
        public ToastRef undo() {
            action = ToastAction.UNDO;
            return this;
        }

        public ToastRef duration(ToastDuration duration) {
            this.duration = duration;
            return this;
        }

        /** Bind the one-shot result handler to THIS request. */
        public ToastRef onResult(BiConsumer<Tx, ToastOutcome> handler) {
            this.onResult = handler;
            return this;
        }

        public long show() {
            return send(onResult);
        }

        private long send(BiConsumer<Tx, ToastOutcome> handler) {
            tx.alive();
            if (sent) throw new IllegalStateException("kaya: this toast request was already sent");
            if (action == ToastAction.UNDO && actionLabel.isEmpty()) {
                throw new IllegalStateException(
                        "kaya: an undo toast's button needs a label — "
                                + "call action(label) before show()");
            }
            tx.emit(KayaWire.txShowToast(window, id, duration.wire, action.wire, text, actionLabel));
            sent = true;
            if (handler != null) app.toasts.put(id, handler);
            tx.rollbackActions.add(() -> app.toasts.remove(id));
            return id;
        }

        private CompletableFuture<ToastOutcome> future() {
            if (onResult != null) throw new IllegalStateException("kaya: choose a callback or a future, not both");
            return app.requestFuture(tx, resolve -> send((t, answer) -> resolve.accept(answer)));
        }
    }

    public static final class FutureToastRef extends ToastRef {
        FutureToastRef(Tx tx, KayaApp app, long id, String text) { super(tx, app, id, text); }
        @Override public FutureToastRef inWindow(long window) { super.inWindow(window); return this; }
        @Override public FutureToastRef action(String label) { super.action(label); return this; }
        @Override public FutureToastRef undo() { super.undo(); return this; }
        @Override public FutureToastRef duration(ToastDuration duration) { super.duration(duration); return this; }
        public CompletableFuture<ToastOutcome> showFuture() { return super.future(); }
    }

    /** The alert chain: accumulates the one atomic SHOW_ALERT record and
     * sends it at show(). A chain that never calls show() sends
     * nothing. */
    public static class AlertRef {
        private final Tx tx;
        private final KayaApp app;
        private final long id;
        private long window;
        private String title = "";
        private String message = "";
        private final java.util.ArrayList<String> actions = new java.util.ArrayList<>();
        private String cancel = "";
        private BiConsumer<Tx, AlertChoice> onResult;
        private boolean sent;

        AlertRef(Tx tx, KayaApp app, long id) {
            this.tx = tx;
            this.app = app;
            this.id = id;
        }

        /** Present over this window instead of the primary. */
        public AlertRef inWindow(long window) {
            this.window = window;
            return this;
        }

        public AlertRef title(String title) {
            this.title = title;
            return this;
        }

        public AlertRef message(String message) {
            this.message = message;
            return this;
        }

        /** Add an action button (at most two — the platform floor). */
        public AlertRef action(String label) {
            if (actions.size() >= 2) {
                throw new IllegalStateException(
                        "kaya: an alert carries at most 2 actions (the platform floor)");
            }
            actions.add(label);
            return this;
        }

        /** Name the always-present cancel slot. Required. */
        public AlertRef cancel(String label) {
            this.cancel = label;
            return this;
        }

        /** Bind the one-shot result handler to THIS request. */
        public AlertRef onResult(BiConsumer<Tx, AlertChoice> handler) {
            this.onResult = handler;
            return this;
        }

        public long show() {
            return send(onResult);
        }

        private long send(BiConsumer<Tx, AlertChoice> handler) {
            tx.alive();
            if (sent) throw new IllegalStateException("kaya: this alert request was already sent");
            if (app.liveAlert != 0) {
                throw new IllegalStateException("kaya: another alert is already live; wait for its result before showing the next");
            }
            if (cancel.isEmpty()) {
                throw new IllegalStateException(
                        "kaya: the cancel slot always exists and needs a name — "
                                + "call cancel(label) before show()");
            }
            String action0 = actions.size() >= 1 ? actions.get(0) : "";
            String action1 = actions.size() == 2 ? actions.get(1) : "";
            tx.emit(KayaWire.txShowAlert(
                    window, id, actions.size(), title, message,
                    action0, action1, cancel));
            sent = true;
            app.liveAlert = id;
            if (handler != null) app.alerts.put(id, handler);
            tx.rollbackActions.add(() -> {
                app.alerts.remove(id);
                if (app.liveAlert == id) app.liveAlert = 0;
            });
            return id;
        }

        private CompletableFuture<AlertChoice> future() {
            if (onResult != null) throw new IllegalStateException("kaya: choose a callback or a future, not both");
            return app.requestFuture(tx, resolve -> send((t, answer) -> resolve.accept(answer)));
        }
    }

    public static final class FutureAlertRef extends AlertRef {
        FutureAlertRef(Tx tx, KayaApp app, long id) { super(tx, app, id); }
        @Override public FutureAlertRef inWindow(long window) { super.inWindow(window); return this; }
        @Override public FutureAlertRef title(String title) { super.title(title); return this; }
        @Override public FutureAlertRef message(String message) { super.message(message); return this; }
        @Override public FutureAlertRef action(String action) { super.action(action); return this; }
        @Override public FutureAlertRef cancel(String cancel) { super.cancel(cancel); return this; }
        public CompletableFuture<AlertChoice> showFuture() { return super.future(); }
    }

    /** The notification chain (docs/tasks-s3-plan.md N1, N2): the
     * alert's chain without a window, accumulating the one atomic
     * SHOW_NOTIFICATION record and sending it at show(). The id is the
     * GUEST's; many may be live at once. */
    public static final class NotificationRef {
        private final Tx tx;
        private final KayaApp app;
        private final long id;
        private long at;
        private String title = "";
        private String body = "";
        private String reply = "";
        private BiConsumer<Tx, NotificationOutcome> onResult;

        NotificationRef(Tx tx, KayaApp app, long id) {
            this.tx = tx;
            this.app = app;
            this.id = id;
        }

        public NotificationRef title(String title) {
            this.title = title;
            return this;
        }

        public NotificationRef body(String body) {
            this.body = body;
            return this;
        }

        /** When the platform fires it: a UNIX time in seconds, handed
         * to the OS scheduler where one exists. Unset (0) posts now. */
        public NotificationRef at(long unixSeconds) {
            this.at = unixSeconds;
            return this;
        }

        /** A text field on the notification with this placeholder, where
         * the platform draws one ({@code capabilities().notificationReply()}):
         * what the user sends answers {@link NotificationOutcome.Replied}.
         * Elsewhere the notification posts without it and a click answers
         * activated (docs/notification-reply-plan.md). */
        public NotificationRef reply(String placeholder) {
            this.reply = placeholder;
            return this;
        }

        /** Bind the one-shot result handler to THIS request. */
        public NotificationRef onResult(BiConsumer<Tx, NotificationOutcome> handler) {
            this.onResult = handler;
            return this;
        }

        public long show() {
            if (title.isEmpty()) {
                throw new IllegalStateException(
                        "kaya: a notification needs a title — "
                                + "call title(text) before show()");
            }
            if (onResult != null) {
                app.notifications.put(id, onResult);
            }
            tx.emit(KayaWire.txShowNotification(id, at, title, body, reply));
            return id;
        }
    }

    /** One representation, arriving: YOU OFFER MANY AND YOU RECEIVE
     * ONE. */
    public sealed interface Representation {
        record Text(String value) implements Representation {}

        record Html(String value) implements Representation {}

        /** Encoded image bytes. WHAT COMES BACK MAY BE A RE-ENCODE —
         * the hosts convert freely between image types — so compare
         * what the image IS, never the bytes it arrived in. */
        record Image(byte[] bytes) implements Representation {}

        /** Files, plural INSIDE one representation. */
        record Files(java.util.List<PickedFile> value) implements Representation {}

        /** An app-defined format, round-tripped verbatim. */
        record Custom(String id, byte[] bytes) implements Representation {}
    }

    /** Turn the decoder's kind-and-values into the sum, or null.
     * NULL IS THE UNIVERSAL NO — a denied prompt, an unfocused reader,
     * an empty clipboard, content in no accepted representation — and
     * the guest is not told which, because the platforms do not say. */
    static Representation representation(Object payload) {
        if (!(payload instanceof KayaWire.ClipValues clip)) {
            return null;
        }
        java.util.List<Object> v = clip.values;
        return switch (clip.kind) {
            case KayaWire.CLIP_TEXT -> new Representation.Text(clipString(v, 0));
            case KayaWire.CLIP_HTML -> new Representation.Html(clipString(v, 0));
            case KayaWire.CLIP_IMAGE -> new Representation.Image(clipBytes(v, 0));
            case KayaWire.CLIP_CUSTOM ->
                    new Representation.Custom(clipString(v, 0), clipBytes(v, 1));
            case KayaWire.CLIP_FILES -> {
                // The picker's own three-per-file grouping.
                java.util.List<PickedFile> files = new java.util.ArrayList<>();
                for (int i = 0; i + 2 < v.size(); i += 3) {
                    long handle = v.get(i) instanceof Long h ? h : 0L;
                    files.add(new PickedFile(
                            handle, clipString(v, i + 1), clipString(v, i + 2)));
                }
                yield new Representation.Files(files);
            }
            default -> null;
        };
    }

    /** A drag operation (docs/dnd-plan.md D3): copy and move, nothing
     * else; null is the outcome of a cancelled or refused drag. */
    public enum Op {
        COPY(KayaWire.DRAG_OP_COPY),
        MOVE(KayaWire.DRAG_OP_MOVE);

        final int mask;

        Op(int mask) {
            this.mask = mask;
        }
    }

    /** What a drop delivered (docs/dnd-plan.md D1): the representation a
     * paste already delivers, the point in the destination's own
     * coordinates, the operation the core settled on, and — for a
     * reorder — the anchor row and the side it landed on. */
    public record Dropped(
            double x, double y, Op operation, java.util.List<Object> anchor,
            boolean before, Representation clip) {}

    /** The drag_op word, or null for a cancelled or refused drag. */
    static Op operation(int mask) {
        if (mask == KayaWire.DRAG_OP_COPY) {
            return Op.COPY;
        }
        if (mask == KayaWire.DRAG_OP_MOVE) {
            return Op.MOVE;
        }
        return null;
    }

    static Dropped dropped(KayaWire.DropValues drop) {
        return new Dropped(drop.x, drop.y, operation(drop.operation), drop.anchor,
                drop.before, representation(drop.clip));
    }

    private static String clipString(java.util.List<Object> values, int i) {
        return i < values.size() && values.get(i) instanceof String s ? s : "";
    }

    private static byte[] clipBytes(java.util.List<Object> values, int i) {
        return i < values.size() && values.get(i) instanceof byte[] b ? b : new byte[0];
    }

    /** Join an accept list: the closed kinds by name plus any custom
     * ids, space separated. Ids reach every platform's registry
     * verbatim, so they carry no spaces. */
    static String acceptList(String... kinds) {
        for (String kind : kinds) {
            if (kind == null || kind.isEmpty() || kind.contains(" ")) {
                throw new IllegalArgumentException(
                        "kaya: \"" + kind + "\" is not an accept-list entry — the "
                        + "closed kinds are \"text\", \"html\", \"image\" and "
                        + "\"files\", and a custom format id reaches the platform's "
                        + "own registry verbatim, so it carries no spaces");
            }
        }
        return String.join(" ", kinds);
    }

    /** How a picked file is redeemed (docs/save-plan.md): which half(s)
     * {@link Opened} carries. Guest-chosen, never wire-borne, so there
     * is no {@code fromWire} — the enum itself is the validation. */
    public enum FileMode {
        READ(KayaWire.FILE_MODE_READ),
        WRITE(KayaWire.FILE_MODE_WRITE),
        READ_WRITE(KayaWire.FILE_MODE_READ_WRITE);

        final int wire;

        FileMode(int wire) {
            this.wire = wire;
        }
    }

    /** What an open dialog offers (docs/photo-attach-plan.md §1): IMAGES
     * opens the photo library's own picker on the phones and filters to
     * images on the desktops. */
    /** A context action's swipe on its row (docs/swipe-actions-plan.md §1). */
    public enum Swipe {
        LEADING(KayaWire.SWIPE_LEADING),
        TRAILING(KayaWire.SWIPE_TRAILING),
        LEADING_FULL(KayaWire.SWIPE_LEADING_FULL),
        TRAILING_FULL(KayaWire.SWIPE_TRAILING_FULL);

        final long wire;

        Swipe(long wire) {
            this.wire = wire;
        }
    }

    public enum FileContent {
        ANY(KayaWire.FILE_CONTENT_ANY),
        IMAGES(KayaWire.FILE_CONTENT_IMAGES);

        final int wire;

        FileContent(int wire) {
            this.wire = wire;
        }
    }

    /** One file the picker answered with. localPath is a RE-OPENABLE
     * NAME, empty unless re-opening actually works — the three desktops
     * and neither phone (DESIGN.md, File dialogs). EMPTY IS THIS FIELD'S
     * null: a record component says its absence in-band rather than
     * through a second sentinel. */
    /** One face of a family: the OpenType weight class (1 to 1000), the
     * slope, the width class (1 to 9, 5 normal), and the platform's name for
     * it, for showing only (docs/font-picker-plan.md §2.2). */
    public record FontFace(int weight, boolean italic, int width, String name) {}

    /** A family and one of its faces: the font picker's answer. */
    public record FontChoice(String family, int weight, boolean italic, int width) {}

    public record PickedFile(long handle, String name, String localPath) {
        /** A durable reference to this file (docs/restoration-plan.md
         * SR11), redeemed at a later launch by {@link KayaApp#redeem}. */
        public String reference() throws ReferenceException {
            byte[] a = KayaRing.referenceMint(handle);
            String text = new String(a, 1, a.length - 1, java.nio.charset.StandardCharsets.UTF_8);
            if (a[0] != 0) {
                throw new ReferenceException(a[0], text);
            }
            return text;
        }

        /**
         * Redeem the handle for real streams, plus whether it seeks.
         * THE MODE DECIDES: {@link FileMode#READ} a reading half only,
         * {@link FileMode#WRITE} a writing half only (already truncated
         * by the core's open), {@link FileMode#READ_WRITE} both.
         * BLOCKS, possibly for a long time (a cloud provider may
         * download the file), so call it off the app thread. Seekable
         * rides the OPEN, not the pick: a provider may hand back a pipe.
         */
        public Opened open(FileMode mode) throws java.io.IOException {
            int[] seekable = new int[1];
            java.io.FileDescriptor fd = KayaRing.openPicked(handle, mode.wire, seekable);
            return new Opened(fd, mode, seekable[0] != 0);
        }

        /**
         * THE SAFE SAVE (docs/rich-document-plan.md §4.1): on return the
         * document holds exactly {@code bytes}; if this throws it holds its
         * old contents. BLOCKS like {@link #open} and is safe from any
         * thread. On Android only, a crash inside the save can leave a
         * backup that the next launch hands to
         * {@link KayaApp#onBackupLeft}; a rename cannot leave one, so on iOS
         * and the desktops that never fires.
         */
        public void save(byte[] bytes) throws java.io.IOException {
            KayaRing.savePicked(handle, bytes);
        }
    }

    /**
     * A backup a safe save left that this launch could not prove redundant
     * (docs/rich-document-plan.md §4.1, RD15 B), handed to
     * {@link KayaApp#onBackupLeft} before anything else. {@code backupFile}
     * is the backup, readable and never writable; {@code document} the
     * document when it still opens, else null; {@code measured} what kaya
     * read. ANDROID ONLY: a rename cannot leave a backup, so on iOS and the
     * desktops this never arrives. Unanswered, it comes back at the next
     * launch.
     */
    public record LeftoverBackup(long backup, String name, PickedFile backupFile,
                                 PickedFile document, String measured) {
        /** Write the backup back over the document through the safe save,
         * then delete it. BLOCKS; safe from any thread. */
        public void restore() throws java.io.IOException {
            KayaRing.answerBackup(backup, KayaWire.BACKUP_ANSWER_RESTORE);
        }

        /** Delete the backup and keep the document as it is. */
        public void discard() throws java.io.IOException {
            KayaRing.answerBackup(backup, KayaWire.BACKUP_ANSWER_DISCARD);
        }
    }

    /**
     * An opened picked file: the halves THE MODE PERMITS, and whether
     * it seeks. The half the mode does not permit is ABSENT and throws
     * with the mode named. Java is the one binding handing back two
     * objects rather than one duplex one: read-write is both halves over
     * ONE descriptor, sharing one file offset (docs/traps.md: Java's
     * read-write picked file is two streams over one descriptor).
     */
    public static final class Opened implements java.io.Closeable {
        private final java.io.InputStream in;
        private final java.io.OutputStream out;
        private final boolean seekable;
        private final FileMode mode;

        Opened(java.io.FileDescriptor fd, FileMode mode, boolean seekable) {
            this.mode = mode;
            this.seekable = seekable;
            switch (mode) {
                case READ -> {
                    this.in = new java.io.FileInputStream(fd);
                    this.out = null;
                }
                case WRITE -> {
                    this.in = null;
                    this.out = new java.io.FileOutputStream(fd);
                }
                case READ_WRITE -> {
                    // Both over the SAME descriptor: one file offset,
                    // and closing either closes it once (the JDK's
                    // FileDescriptor tracks its parents).
                    this.in = new java.io.FileInputStream(fd);
                    this.out = new java.io.FileOutputStream(fd);
                }
                default -> throw new AssertionError(mode);
            }
        }

        /** The reading half — absent when the mode was write-only. */
        public java.io.InputStream stream() {
            if (in == null) {
                throw new IllegalStateException(
                        "kaya: this file was opened with "
                        + "FileMode.WRITE, which has no reading half"
                        + " — open it again with FileMode.READ to read what "
                        + "you wrote, or with FileMode.READ_WRITE to do both "
                        + "through one handle");
            }
            return in;
        }

        /** The writing half — absent when the mode was read-only.
         *
         * <p>FILE_MODE_WRITE ARRIVES TRUNCATED: the core's open did it,
         * on a picked file and on a save destination alike, so the first
         * byte written is the file's first byte. FILE_MODE_READ_WRITE
         * does not truncate, and shares its offset with
         * {@link #stream()}. */
        public java.io.OutputStream sink() {
            if (out == null) {
                throw new IllegalStateException(
                        "kaya: this file was opened with "
                        + "FileMode.READ, which has no writing half"
                        + " — open it again with FileMode.WRITE (which "
                        + "truncates) or FileMode.READ_WRITE to write through "
                        + "it");
            }
            return out;
        }

        public boolean seekable() {
            return seekable;
        }

        public FileMode mode() {
            return mode;
        }

        /** Close the descriptor, whichever halves are open. Closing one
         * half closes it for both; this closes what there is, once. */
        @Override
        public void close() throws java.io.IOException {
            try {
                if (in != null) {
                    in.close();
                }
            } finally {
                if (out != null) {
                    out.close();
                }
            }
        }
    }

    /**
     * WHAT THIS HOST CAN DO — crates/kaya/src/app.rs carries the
     * canonical note. Named booleans, never the bits. CAPABILITIES
     * INFORM; WALLS REFUSE: a false here is not what makes a call
     * illegal.
     *
     * @param notifications this process can post a local notification
     *     the desktop will show (docs/tasks-s3-plan.md N3) — a RUNTIME
     *     bit the host measures
     * @param auxWindows the host can materialize a surface beside the
     *     primary one ({@code tx.createWindow}, {@code tx.mountIn}).
     *     False on Android, whose system owns surface geometry; there
     *     {@code createWindow} aborts at the root.
     */
    public record Capabilities(boolean auxWindows, boolean notifications, boolean badge,
            boolean emojiPicker, boolean notificationReply) {}

    /**
     * The core's number written again — no header on this tier to read
     * {@code KAYA_CAP_AUX_WINDOWS} out of. tools/check-sugar-surface.py
     * holds it against crates/kaya/src/scene.rs.
     */
    private static final long CAP_AUX_WINDOWS = 1;
    private static final long CAP_NOTIFICATIONS = 2;
    private static final long CAP_BADGE = 4;
    private static final long CAP_EMOJI_PICKER = 8;
    private static final long CAP_NOTIFICATION_REPLY = 16;

    /** This host's capabilities; constant for the life of the
     * process. */
    public static Capabilities capabilities() {
        long bits = KayaRing.capabilities();
        return new Capabilities(
                (bits & CAP_AUX_WINDOWS) != 0, (bits & CAP_NOTIFICATIONS) != 0,
                (bits & CAP_BADGE) != 0, (bits & CAP_EMOJI_PICKER) != 0,
                (bits & CAP_NOTIFICATION_REPLY) != 0);
    }

    /**
     * The app's OWN writable directory (docs/tasks-s4-plan.md P1):
     * Application Support/&lt;id&gt; on macOS, Documents on iOS, the files
     * directory on Android, $XDG_DATA_HOME/&lt;id&gt; on Linux,
     * %LOCALAPPDATA%\&lt;id&gt; on Windows. Created on first ask.
     *
     * <p>KAYA OWNS THE PLACE AND NOTHING ELSE: the app's document is the
     * app's, written the standard way (sqlite-jdbc is the
     * recommendation). Settings are small and typed and belong in
     * {@link #prefs()}.
     *
     * <p>THROWS where the platform has handed no directory over — an
     * error state a guest cannot plan around, so all nine bindings
     * refuse rather than answering an absent value (ruled 2026-09-09).
     */
    public static String appDataDir() {
        String dir = new String(KayaRing.appDataDir(),
                java.nio.charset.StandardCharsets.UTF_8);
        if (dir.isEmpty()) {
            throw new IllegalStateException(
                    "kaya: app_data_dir asked before the platform handed one "
                            + "over (Android before attach)");
        }
        return dir;
    }

    /**
     * The app's preferences store (docs/tasks-s4-plan.md P2/P3): a small
     * typed key-value record under the app's id, the platform's own
     * where the platform has one — UserDefaults on Apple,
     * SharedPreferences on Android, a key file on Linux and Windows.
     *
     * <p>A PULL, NOT A SIGNAL: a setting is read when the app builds and
     * written when the user changes it. Every get takes the default it
     * answers when the key is absent OR holds another type. Writes are
     * durable when they return, and the store may be used from any
     * thread.
     */
    public static final class Prefs {
        private static final Prefs THE = new Prefs();

        private Prefs() {}

        private static byte[] key(String key) {
            if (key == null || key.isEmpty()) {
                throw new IllegalArgumentException(
                        "kaya: a preference key must not be empty");
            }
            return key.getBytes(java.nio.charset.StandardCharsets.UTF_8);
        }

        /** A guest may READ any key and WRITE any key kaya has not
         * reserved (docs/tasks-s4-plan.md P4: window memory lives under
         * {@code kaya.}). */
        private static byte[] writeKey(String key) {
            byte[] raw = key(key);
            if (key.startsWith("kaya.")) {
                throw new IllegalArgumentException(
                        "kaya: preference key \"" + key + "\" is reserved "
                                + "(the kaya. prefix is kaya's own)");
            }
            return raw;
        }

        public String getString(String name, String def) {
            byte[] value = KayaRing.prefGetString(key(name));
            return value == null
                    ? def
                    : new String(value, java.nio.charset.StandardCharsets.UTF_8);
        }

        public long getI64(String name, long def) {
            long[] value = KayaRing.prefGetI64(key(name));
            return value == null ? def : value[0];
        }

        public double getF64(String name, double def) {
            double[] value = KayaRing.prefGetF64(key(name));
            return value == null ? def : value[0];
        }

        public boolean getBool(String name, boolean def) {
            boolean[] value = KayaRing.prefGetBool(key(name));
            return value == null ? def : value[0];
        }

        public void setString(String name, String value) {
            KayaRing.prefSetString(writeKey(name),
                    value.getBytes(java.nio.charset.StandardCharsets.UTF_8));
        }

        public void setI64(String name, long value) {
            KayaRing.prefSetI64(writeKey(name), value);
        }

        public void setF64(String name, double value) {
            KayaRing.prefSetF64(writeKey(name), value);
        }

        public void setBool(String name, boolean value) {
            KayaRing.prefSetBool(writeKey(name), value);
        }

        public void remove(String name) {
            KayaRing.prefRemove(writeKey(name));
        }
    }

    /** The app's preferences store — one per process. */
    public static Prefs prefs() {
        return Prefs.THE;
    }

    /**
     * The session store (docs/restoration-plan.md SR3): the preferences'
     * four types with a session's lifetime, scoped to the app, a window or
     * a document. The platform decides whether a launch continues the last
     * ({@link #restored}). Do not put secrets in it (SR7).
     */
    public static final class SessionHandle {
        private final int scope;
        private final long id;

        SessionHandle(int scope, long id) {
            this.scope = scope;
            this.id = id;
        }

        private static byte[] key(String key) {
            if (key.isEmpty()) {
                throw new IllegalArgumentException("kaya: a session key must not be empty");
            }
            return key.getBytes(java.nio.charset.StandardCharsets.UTF_8);
        }

        private static byte[] writeKey(String key) {
            byte[] raw = key(key);
            if (key.startsWith("kaya.")) {
                throw new IllegalArgumentException(
                        "kaya: session key \"" + key + "\" is reserved "
                                + "(the kaya. prefix is kaya's own)");
            }
            return raw;
        }

        private static byte[] eight(long bits) {
            return java.nio.ByteBuffer.allocate(8).order(java.nio.ByteOrder.LITTLE_ENDIAN).putLong(bits).array();
        }

        private static long bits(byte[] value) {
            return java.nio.ByteBuffer.wrap(value).order(java.nio.ByteOrder.LITTLE_ENDIAN).getLong();
        }

        public String getString(String name, String def) {
            byte[] v = KayaRing.sessionGet(scope, id, key(name), 0);
            return v == null ? def : new String(v, java.nio.charset.StandardCharsets.UTF_8);
        }

        public long getI64(String name, long def) {
            byte[] v = KayaRing.sessionGet(scope, id, key(name), 1);
            return v == null ? def : bits(v);
        }

        public double getF64(String name, double def) {
            byte[] v = KayaRing.sessionGet(scope, id, key(name), 2);
            return v == null ? def : Double.longBitsToDouble(bits(v));
        }

        public boolean getBool(String name, boolean def) {
            byte[] v = KayaRing.sessionGet(scope, id, key(name), 3);
            return v == null ? def : v[0] != 0;
        }

        public void setString(String name, String value) {
            KayaRing.sessionSet(scope, id, writeKey(name), 0, value.getBytes(java.nio.charset.StandardCharsets.UTF_8));
        }

        public void setI64(String name, long value) {
            KayaRing.sessionSet(scope, id, writeKey(name), 1, eight(value));
        }

        public void setF64(String name, double value) {
            KayaRing.sessionSet(scope, id, writeKey(name), 2, eight(Double.doubleToRawLongBits(value)));
        }

        public void setBool(String name, boolean value) {
            KayaRing.sessionSet(scope, id, writeKey(name), 3, new byte[] {(byte) (value ? 1 : 0)});
        }

        public void remove(String name) {
            KayaRing.sessionRemove(scope, id, writeKey(name));
        }
    }

    /** The session store's app scope (docs/restoration-plan.md SR3). */
    public static SessionHandle session() {
        return new SessionHandle(0, 0);
    }

    /** A window's session scope, discarded with the window (SR9). */
    public static SessionHandle windowSession(long window) {
        return new SessionHandle(1, window);
    }

    /** A document's session scope, discarded with the document (SR9). */
    public static SessionHandle documentSession(long document) {
        return new SessionHandle(2, document);
    }

    /** Which launch this is (SR6): "fresh", "resumed" or "recovered". */
    public static String restored() {
        return new String[] {"fresh", "resumed", "recovered"}[KayaRing.sessionRestored()];
    }

    /** One window as the last launch left it (SR9); activeDocument and
     * section are 0 for none. */
    public record RestoredWindow(long id, java.util.List<Long> documents, long activeDocument, long section, int depth) {}

    /** The windows the last launch left, the primary first; empty on a
     * fresh launch. */
    public static java.util.List<RestoredWindow> restoredWindows() {
        long[] flat = KayaRing.sessionWindows();
        java.util.List<RestoredWindow> out = new java.util.ArrayList<>();
        int i = 0;
        while (i + 5 <= flat.length) {
            int n = (int) flat[i + 4];
            java.util.List<Long> docs = new java.util.ArrayList<>();
            for (int j = 0; j < n; j++) {
                docs.add(flat[i + 5 + j]);
            }
            out.add(new RestoredWindow(flat[i], java.util.List.copyOf(docs), flat[i + 1], flat[i + 2], (int) flat[i + 3]));
            i += 5 + n;
        }
        return out;
    }

    /** A durable reference that did not mint or redeem (SR12): the refusal
     * is one of missing, revoked, provider_gone, foreign, cap. */
    public static final class ReferenceException extends Exception {
        private static final String[] REFUSALS = {"", "missing", "revoked", "provider_gone", "foreign", "cap"};
        private final String refusal;

        ReferenceException(int code, String message) {
            super(message);
            this.refusal = REFUSALS[code];
        }

        public String refusal() {
            return refusal;
        }
    }

    /** A redeemed reference: the file, and the token to keep. */
    public record Redeemed(PickedFile file, String token) {}

    /** An ordinary picked file for a token {@link PickedFile#reference}
     * minted, at this launch or an earlier one (SR11). */
    public static Redeemed redeem(String token) throws ReferenceException {
        byte[] a = KayaRing.referenceRedeem(token.getBytes(java.nio.charset.StandardCharsets.UTF_8));
        String text = new String(a, 9, a.length - 9, java.nio.charset.StandardCharsets.UTF_8);
        if (a[0] != 0) {
            throw new ReferenceException(a[0], text);
        }
        long handle = java.nio.ByteBuffer.wrap(a, 1, 8).order(java.nio.ByteOrder.LITTLE_ENDIAN).getLong();
        return new Redeemed(new PickedFile(handle, pickedText(handle, 0), pickedText(handle, 1)), text);
    }

    private static String pickedText(long handle, int field) {
        byte[] v = KayaRing.pickedText(handle, field);
        return v == null ? "" : new String(v, java.nio.charset.StandardCharsets.UTF_8);
    }

    /** Releases a reference from kaya's durable count (SR13). */
    public static void forget(String token) {
        KayaRing.referenceForget(token.getBytes(java.nio.charset.StandardCharsets.UTF_8));
    }

    /** What run does first, for a host that picks its scene from the
     * environment (docs/traps.md, a Python guest read the session store
     * before kaya_run). */
    public static void prepareProcess() {
        KayaRing.prepareProcess();
    }

    /** An environment variable as the process holds it now; the JVM's
     * System.getenv is a copy taken at startup. */
    public static String env(String name) {
        byte[] v = KayaRing.getenv(name.getBytes(java.nio.charset.StandardCharsets.UTF_8));
        return v == null ? null : new String(v, java.nio.charset.StandardCharsets.UTF_8);
    }

    // --- The formatter door and the catalog (docs/compliance-plan.md §1.4) --

    /** How much of a date or time to write: the numeric form, the
     * abbreviated words, the full words. */
    public enum Length {
        SHORT, MEDIUM, LONG;

        long code() {
            return ordinal();
        }
    }

    /** What a number formatter may be told; a null digit count leaves the
     * platform's default. */
    public record NumberOptions(Integer minFractionDigits, Integer maxFractionDigits, boolean grouping) {
        public static final NumberOptions DEFAULT = new NumberOptions(null, null, true);

        int min() {
            return minFractionDigits == null ? -1 : minFractionDigits;
        }

        int max() {
            return maxFractionDigits == null ? -1 : maxFractionDigits;
        }
    }

    /** Who the user is, as the platform reports it: the BCP-47 tag, the hour
     * cycle (12 or 24), the first weekday (1 Monday … 7 Sunday), the calendar
     * and the numbering system. */
    public record LocaleInfo(String tag, int hourCycle, int firstWeekday, String calendar, String numbering) {}

    /** An sRGB colour, 8 bits a channel, straight alpha: a colour
     * picker's value (docs/color-picker-plan.md §2). */
    public record Color(int r, int g, int b, int a) {
        public Color {
            if ((r | g | b | a) >>> 8 != 0) {
                throw new IllegalArgumentException("kaya: (" + r + ", " + g + ", " + b + ", " + a
                        + ") is not a colour — each channel is 0..255");
            }
        }

        public static Color rgb(int r, int g, int b) {
            return new Color(r, g, b, 0xFF);
        }

        /** {@code Color.fromHex(0x336699FF)}: the 32 bits RRGGBBAA. */
        public static Color fromHex(int rgba) {
            return new Color(rgba >>> 24, rgba >>> 16 & 0xFF, rgba >>> 8 & 0xFF, rgba & 0xFF);
        }

        /** The 32 bits RRGGBBAA, fromHex's inverse. */
        public int hex() {
            return r << 24 | g << 16 | b << 8 | a;
        }

        public boolean isOpaque() {
            return a == 0xFF;
        }

        /** The fixed spelling every scene reads: {@code 336699FF}. */
        @Override
        public String toString() {
            return String.format("%08X", hex());
        }
    }

    /** A player's state (docs/media-plan.md §2); {@code toString} is
     * the wire's word. */
    public enum PlayerState {
        IDLE(KayaWire.PLAYER_STATE_IDLE, "idle"),
        LOADING(KayaWire.PLAYER_STATE_LOADING, "loading"),
        READY(KayaWire.PLAYER_STATE_READY, "ready"),
        PLAYING(KayaWire.PLAYER_STATE_PLAYING, "playing"),
        PAUSED(KayaWire.PLAYER_STATE_PAUSED, "paused"),
        ENDED(KayaWire.PLAYER_STATE_ENDED, "ended"),
        FAILED(KayaWire.PLAYER_STATE_FAILED, "failed");

        final int wire;
        final String word;

        PlayerState(int wire, String word) {
            this.wire = wire;
            this.word = word;
        }

        @Override
        public String toString() {
            return word;
        }

        static PlayerState fromWire(long number) {
            for (PlayerState s : values()) {
                if (s.wire == number) {
                    return s;
                }
            }
            throw new IllegalStateException("kaya: player state " + number
                    + " is not one this build of the Java binding knows");
        }
    }

    /** Why a player cannot play: the closed reason vocabulary
     * (docs/media-plan.md §7a). The platform's own sentence rides beside
     * it as the failed handler's detail. */
    public enum MediaFailure {
        UNSUPPORTED_CODEC(KayaWire.MEDIA_FAILURE_UNSUPPORTED_CODEC, "unsupported_codec"),
        UNSUPPORTED_CONTAINER(KayaWire.MEDIA_FAILURE_UNSUPPORTED_CONTAINER, "unsupported_container"),
        NOT_FOUND(KayaWire.MEDIA_FAILURE_NOT_FOUND, "not_found"),
        NETWORK(KayaWire.MEDIA_FAILURE_NETWORK, "network"),
        DECODE_ERROR(KayaWire.MEDIA_FAILURE_DECODE_ERROR, "decode_error"),
        RESOURCES(KayaWire.MEDIA_FAILURE_RESOURCES, "resources"),
        TIMEOUT(KayaWire.MEDIA_FAILURE_TIMEOUT, "timeout"),
        /** A reader's read for a track its source lacks (§8 ruling 4). */
        NO_TRACK(KayaWire.MEDIA_FAILURE_NO_TRACK, "no_track");

        final int wire;
        final String word;

        MediaFailure(int wire, String word) {
            this.wire = wire;
            this.word = word;
        }

        @Override
        public String toString() {
            return word;
        }

        /** Empty for the wire's none. */
        static Optional<MediaFailure> fromWire(long number) {
            if (number == KayaWire.MEDIA_FAILURE_NONE) {
                return Optional.empty();
            }
            for (MediaFailure f : values()) {
                if (f.wire == number) {
                    return Optional.of(f);
                }
            }
            throw new IllegalStateException("kaya: media failure " + number
                    + " is not one this build of the Java binding knows");
        }
    }

    /** What the system's media controls can ask of the app's session
     * (docs/media-plan.md §5). */
    public enum SessionActionKind {
        PLAY(KayaWire.SESSION_ACTION_PLAY, "play"),
        PAUSE(KayaWire.SESSION_ACTION_PAUSE, "pause"),
        STOP(KayaWire.SESSION_ACTION_STOP, "stop"),
        SEEK_TO(KayaWire.SESSION_ACTION_SEEK_TO, "seek_to"),
        SEEK_FORWARD(KayaWire.SESSION_ACTION_SEEK_FORWARD, "seek_forward"),
        SEEK_BACKWARD(KayaWire.SESSION_ACTION_SEEK_BACKWARD, "seek_backward"),
        NEXT(KayaWire.SESSION_ACTION_NEXT, "next"),
        PREVIOUS(KayaWire.SESSION_ACTION_PREVIOUS, "previous");

        final int wire;
        final String word;

        SessionActionKind(int wire, String word) {
            this.wire = wire;
            this.word = word;
        }

        @Override
        public String toString() {
            return word;
        }

        static SessionActionKind fromWire(long number) {
            for (SessionActionKind k : values()) {
                if (k.wire == number) {
                    return k;
                }
            }
            throw new IllegalStateException("kaya: session action " + number
                    + " is not one this build of the Java binding knows");
        }
    }

    /** One action from the system's media controls; {@code atMs} is
     * where a SEEK_TO lands, 0 for the others. */
    public record SessionAction(SessionActionKind kind, long atMs) {}

    /** What the system shows for the session while no player is
     * attached. */
    public enum PlaybackState {
        NONE(KayaWire.PLAYBACK_STATE_NONE, "none"),
        PLAYING(KayaWire.PLAYBACK_STATE_PLAYING, "playing"),
        PAUSED(KayaWire.PLAYBACK_STATE_PAUSED, "paused");

        final int wire;
        final String word;

        PlaybackState(int wire, String word) {
            this.wire = wire;
            this.word = word;
        }

        @Override
        public String toString() {
            return word;
        }
    }

    static long aspectWire(int width, int height) {
        return ((long) width << 32) | (height & 0xFFFFFFFFL);
    }

    /** What a credential field holds (docs/autofill-plan.md A2): the
     * passwords on a secure field only, username, email and phone on an
     * entry only, a one-time code on either (A3), refused at the root
     * otherwise. {@link #NONE} takes the hint away. */
    public enum ContentType {
        NONE(KayaWire.CONTENT_TYPE_NONE, "none"),
        USERNAME(KayaWire.CONTENT_TYPE_USERNAME, "username"),
        PASSWORD(KayaWire.CONTENT_TYPE_PASSWORD, "password"),
        NEW_PASSWORD(KayaWire.CONTENT_TYPE_NEW_PASSWORD, "new_password"),
        ONE_TIME_CODE(KayaWire.CONTENT_TYPE_ONE_TIME_CODE, "one_time_code"),
        EMAIL(KayaWire.CONTENT_TYPE_EMAIL, "email"),
        PHONE(KayaWire.CONTENT_TYPE_PHONE, "phone");

        final int wire;
        final String word;

        ContentType(int wire, String word) {
            this.wire = wire;
            this.word = word;
        }

        @Override
        public String toString() {
            return word;
        }
    }

    /** What an image shows while its bytes are not its picture yet
     * (docs/network-images-plan.md N2). A loading or failed image declares
     * its box: maxWidth, maxHeight and fit (N3). */
    public enum ImagePhase {
        SHOWN(KayaWire.IMAGE_PHASE_SHOWN, "shown"),
        LOADING(KayaWire.IMAGE_PHASE_LOADING, "loading"),
        FAILED(KayaWire.IMAGE_PHASE_FAILED, "failed");

        final int wire;
        final String word;

        ImagePhase(int wire, String word) {
            this.wire = wire;
            this.word = word;
        }

        static ImagePhase ofWire(long wire) {
            for (ImagePhase p : values()) {
                if (p.wire == wire) {
                    return p;
                }
            }
            throw new IllegalArgumentException("kaya: " + wire + " is not an image phase");
        }

        @Override
        public String toString() {
            return word;
        }
    }

    /** How a video view fits its picture (docs/media-plan.md §3). */
    public enum Fit {
        CONTAIN(KayaWire.FIT_CONTAIN, "contain"),
        COVER(KayaWire.FIT_COVER, "cover"),
        FILL(KayaWire.FIT_FILL, "fill");

        final int wire;
        final String word;

        Fit(int wire, String word) {
            this.wire = wire;
            this.word = word;
        }

        @Override
        public String toString() {
            return word;
        }
    }

    /** Where a player reads its media from: an asset under the app's
     * asset root, an http(s) URL, or a file the user picked. Never bytes
     * (docs/media-plan.md §2). */
    public static final class MediaSource {
        private final Object value;

        private MediaSource(Object value) {
            this.value = value;
        }

        public static MediaSource asset(String name) {
            return new MediaSource(Objects.requireNonNull(name, "kaya: MediaSource.asset takes a name"));
        }

        public static MediaSource url(String url) {
            return new MediaSource(Objects.requireNonNull(url, "kaya: MediaSource.url takes a URL"));
        }

        /** The picked file itself, which the platform's player opens
         * however the platform names it: a path, a content:// URI, an iOS
         * URL. */
        public static MediaSource picked(PickedFile file) {
            return new MediaSource(file.handle());
        }

        Object value() {
            return value;
        }

        @Override
        public boolean equals(Object other) {
            return other instanceof MediaSource o && o.value.equals(value);
        }

        @Override
        public int hashCode() {
            return value.hashCode();
        }

        @Override
        public String toString() {
            return "MediaSource[" + value + "]";
        }
    }

    /** A player's readings as the core last published them, current
     * before any handler of the occurrence that moved them runs. */
    public record PlayerReading(PlayerState state, Optional<MediaFailure> failure,
            long positionMs, long durationMs, int width, int height) {
        static final PlayerReading IDLE =
                new PlayerReading(PlayerState.IDLE, Optional.empty(), 0, 0, 0, 0);
    }

    /** A player's tracks (docs/media-plan.md §3): BCP 47 tags in the
     * platform's order, a sidecar caption track last, and which of each
     * is selected, counting from 0. */
    public record PlayerTracks(List<String> audio, List<String> captions,
            OptionalInt audioSelected, OptionalInt captionSelected) {
        static final PlayerTracks EMPTY =
                new PlayerTracks(List.of(), List.of(), OptionalInt.empty(), OptionalInt.empty());
    }

    /**
     * A media player (docs/media-plan.md §2): an object the app holds,
     * with no place in the layout; a video view shows it, and shown by
     * none it is audio. Its settings chain where it is created, under the
     * Widget chain's discipline; later they are Tx verbs.
     */
    public static final class Player {
        final long id;
        final Tx tx;

        Player(long id, Tx tx) {
            this.id = id;
            this.tx = tx;
        }

        public long id() {
            return id;
        }

        private Tx building(String what) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException("kaya: " + what + " on a player outside the"
                        + " transaction that created it — use the Tx verb inside a live transaction");
            }
            return tx;
        }

        public Player source(MediaSource source) {
            building("source").playerSource(this, source);
            return this;
        }

        public Player speed(double rate) {
            building("speed").playerSpeed(this, rate);
            return this;
        }

        public Player volume(double volume) {
            building("volume").playerVolume(this, volume);
            return this;
        }

        public Player muted(boolean on) {
            building("muted").playerMuted(this, on);
            return this;
        }

        public Player looping(boolean on) {
            building("looping").playerLoop(this, on);
            return this;
        }

        public Player captions(MediaSource source, String language) {
            building("captions").playerCaptions(this, source, language);
            return this;
        }

        @Override
        public boolean equals(Object o) {
            return o instanceof Player other && other.id == id;
        }

        @Override
        public int hashCode() {
            return Long.hashCode(id);
        }

        @Override
        public String toString() {
            return "Player(" + id + ")";
        }
    }

    /** The app's one media session (docs/media-plan.md §5), declared by
     * {@link #declare}, replacing the last declaration. */
    public static final class Session {
        private final Tx tx;
        private Player player;
        private String title = "";
        private String artist = "";
        private String album = "";
        private Object artwork = "";
        private int actions;
        private PlaybackState playbackState = PlaybackState.NONE;

        Session(Tx tx) {
            this.tx = tx;
        }

        /** The player the system's controls speak to; without one, the
         * app's own handlers are all there is. */
        public Session player(Player player) {
            this.player = player;
            return this;
        }

        public Session title(String title) {
            this.title = title;
            return this;
        }

        public Session artist(String artist) {
            this.artist = artist;
            return this;
        }

        public Session album(String album) {
            this.album = album;
            return this;
        }

        /** An asset name. */
        public Session artwork(String asset) {
            this.artwork = asset;
            return this;
        }

        /** The picture's bytes (docs/media-player-plan.md M7). */
        public Session artwork(byte[] bytes) {
            this.artwork = new KayaWire.BlobHandle(KayaRing.blobRegister(bytes));
            return this;
        }

        public Session artwork(Asset asset) {
            this.artwork = new KayaWire.BlobHandle(asset.blob());
            return this;
        }

        /** The actions the app answers itself through
         * {@link KayaApp#onSession}; play, pause and seek_to it leaves
         * out apply to the attached player. */
        public Session handles(SessionActionKind... kinds) {
            for (SessionActionKind k : kinds) {
                actions |= 1 << k.wire;
            }
            return this;
        }

        /** What the system shows while no player is attached. */
        public Session playbackState(PlaybackState state) {
            this.playbackState = state;
            return this;
        }

        public void declare() {
            tx.emit(KayaWire.txSetSession(player == null ? 0 : player.id, actions,
                    playbackState.wire, title, artist, album, artwork));
        }
    }

    /** The player cannot play: the closed reason, and the platform's
     * sentence, which no two platforms word alike. */
    @FunctionalInterface
    public interface FailedHandler {
        void accept(Tx tx, MediaFailure reason, String detail);
    }

    /** A stamped video view's visibility: the copy's keys, then how much
     * of it shows, 0 to 1. */
    @FunctionalInterface
    public interface VisibilityHandler {
        void accept(Tx tx, List<Object> keys, double shown);
    }

    /** A capture's state (docs/capture-plan.md §2); {@code toString} is
     * the wire's word. */
    public enum CaptureState {
        IDLE(KayaWire.CAPTURE_STATE_IDLE, "idle"),
        STARTING(KayaWire.CAPTURE_STATE_STARTING, "starting"),
        RUNNING(KayaWire.CAPTURE_STATE_RUNNING, "running"),
        INTERRUPTED(KayaWire.CAPTURE_STATE_INTERRUPTED, "interrupted"),
        FAILED(KayaWire.CAPTURE_STATE_FAILED, "failed");

        final int wire;
        final String word;

        CaptureState(int wire, String word) {
            this.wire = wire;
            this.word = word;
        }

        @Override
        public String toString() {
            return word;
        }

        static CaptureState fromWire(long number) {
            for (CaptureState s : values()) {
                if (s.wire == number) {
                    return s;
                }
            }
            throw new IllegalStateException("kaya: capture state " + number
                    + " is not one this build of the Java binding knows");
        }
    }

    /** Why a capture cannot run: the closed reason (docs/capture-plan.md
     * §2 rule 2), the platform's sentence beside it. */
    public enum CaptureFailure {
        DENIED(KayaWire.CAPTURE_FAILURE_DENIED, "denied"),
        NOT_FOUND(KayaWire.CAPTURE_FAILURE_NOT_FOUND, "not_found"),
        IN_USE(KayaWire.CAPTURE_FAILURE_IN_USE, "in_use"),
        DISCONNECTED(KayaWire.CAPTURE_FAILURE_DISCONNECTED, "disconnected"),
        UNSUPPORTED(KayaWire.CAPTURE_FAILURE_UNSUPPORTED, "unsupported"),
        HARDWARE_ERROR(KayaWire.CAPTURE_FAILURE_HARDWARE_ERROR, "hardware_error"),
        TIMEOUT(KayaWire.CAPTURE_FAILURE_TIMEOUT, "timeout");

        final int wire;
        final String word;

        CaptureFailure(int wire, String word) {
            this.wire = wire;
            this.word = word;
        }

        @Override
        public String toString() {
            return word;
        }

        static Optional<CaptureFailure> fromWire(long number) {
            if (number == KayaWire.CAPTURE_FAILURE_NONE) {
                return Optional.empty();
            }
            for (CaptureFailure f : values()) {
                if (f.wire == number) {
                    return Optional.of(f);
                }
            }
            throw new IllegalStateException("kaya: capture failure " + number
                    + " is not one this build of the Java binding knows");
        }
    }

    /** Why a running capture paused (docs/capture-plan.md §2 rule 3): a
     * state that ends by itself, never a failure. */
    public enum CaptureInterruption {
        BACKGROUND(KayaWire.CAPTURE_INTERRUPTION_BACKGROUND, "background"),
        ANOTHER_APP(KayaWire.CAPTURE_INTERRUPTION_ANOTHER_APP, "another_app"),
        SYSTEM_PRESSURE(KayaWire.CAPTURE_INTERRUPTION_SYSTEM_PRESSURE, "system_pressure");

        final int wire;
        final String word;

        CaptureInterruption(int wire, String word) {
            this.wire = wire;
            this.word = word;
        }

        @Override
        public String toString() {
            return word;
        }

        static Optional<CaptureInterruption> fromWire(long number) {
            if (number == KayaWire.CAPTURE_INTERRUPTION_NONE) {
                return Optional.empty();
            }
            for (CaptureInterruption i : values()) {
                if (i.wire == number) {
                    return Optional.of(i);
                }
            }
            throw new IllegalStateException("kaya: capture interruption " + number
                    + " is not one this build of the Java binding knows");
        }
    }

    /** A capture device's kind. */
    public enum CaptureKind {
        CAMERA(KayaWire.CAPTURE_KIND_CAMERA, "camera"),
        MICROPHONE(KayaWire.CAPTURE_KIND_MICROPHONE, "microphone");

        final int wire;
        final String word;

        CaptureKind(int wire, String word) {
            this.wire = wire;
            this.word = word;
        }

        @Override
        public String toString() {
            return word;
        }

        static CaptureKind fromWire(long number) {
            for (CaptureKind k : values()) {
                if (k.wire == number) {
                    return k;
                }
            }
            throw new IllegalStateException("kaya: capture kind " + number
                    + " is not one this build of the Java binding knows");
        }
    }

    /** Which way a camera looks. */
    public enum CameraFacing {
        UNKNOWN(KayaWire.CAMERA_FACING_UNKNOWN, "unknown"),
        FRONT(KayaWire.CAMERA_FACING_FRONT, "front"),
        BACK(KayaWire.CAMERA_FACING_BACK, "back"),
        EXTERNAL(KayaWire.CAMERA_FACING_EXTERNAL, "external");

        final int wire;
        final String word;

        CameraFacing(int wire, String word) {
            this.wire = wire;
            this.word = word;
        }

        @Override
        public String toString() {
            return word;
        }

        static CameraFacing fromWire(long number) {
            for (CameraFacing f : values()) {
                if (f.wire == number) {
                    return f;
                }
            }
            throw new IllegalStateException("kaya: camera facing " + number
                    + " is not one this build of the Java binding knows");
        }
    }

    /** A kind's permission, the web's three (Apple's restricted is
     * denied). */
    public enum Permission {
        PROMPT(KayaWire.PERMISSION_PROMPT, "prompt"),
        GRANTED(KayaWire.PERMISSION_GRANTED, "granted"),
        DENIED(KayaWire.PERMISSION_DENIED, "denied");

        final int wire;
        final String word;

        Permission(int wire, String word) {
            this.wire = wire;
            this.word = word;
        }

        @Override
        public String toString() {
            return word;
        }

        static Permission fromWire(long number) {
            for (Permission p : values()) {
                if (p.wire == number) {
                    return p;
                }
            }
            throw new IllegalStateException("kaya: permission " + number
                    + " is not one this build of the Java binding knows");
        }
    }

    /** A capture's readings as the core last published them; the format
     * the platform chose, 0x0 at 0 with no camera running. */
    public record CaptureReading(CaptureState state, Optional<CaptureFailure> failure,
            Optional<CaptureInterruption> interruption, int width, int height, int frameRate) {
        static final CaptureReading IDLE = new CaptureReading(CaptureState.IDLE,
                Optional.empty(), Optional.empty(), 0, 0, 0);
    }

    /** A camera or a microphone as the platform lists it; {@code preferred}
     * marks the one the user chose for the system. */
    public record CaptureDevice(String id, String name, CaptureKind kind, CameraFacing facing,
            boolean preferred) {}

    /** One NV12 frame (docs/capture-plan.md §4): the Y plane {@code yStride}
     * bytes a row, the interleaved UV plane at half resolution
     * {@code uvStride} bytes a row, its time on the capture's clock and the
     * rotation that stands it upright. THE ARRAYS ARE THE APP'S OWN COPY,
     * made before the callback runs, so keeping them is safe. */
    public record CaptureFrame(int width, int height, byte[] y, byte[] uv, int yStride,
            int uvStride, long timestampNs, int rotation) {}

    /** The app's frame callback: RUNS ON KAYA'S CAPTURE THREAD, NOT THE APP
     * THREAD, and holds no transaction — post to touch the scene. The next
     * frame is dropped while it still runs. */
    @FunctionalInterface
    public interface CaptureFrameCallback {
        void accept(CaptureFrame frame);
    }

    /** The app's sample callback: RUNS ON KAYA'S CAPTURE THREAD, NOT THE APP
     * THREAD, and holds no transaction — post to touch the scene. 480
     * samples of 48 kHz mono s16 (the app's own copy) and the first one's
     * time; none is dropped, a slow callback told by onCaptureOverrun. */
    @FunctionalInterface
    public interface CaptureSamplesCallback {
        void accept(short[] samples, long timestampNs);
    }

    /** The capture cannot run: the closed reason and the platform's
     * sentence. */
    @FunctionalInterface
    public interface CaptureFailedHandler {
        void accept(Tx tx, CaptureFailure reason, String detail);
    }

    /** A kind's permission moved or was asked about. */
    @FunctionalInterface
    public interface PermissionHandler {
        void accept(Tx tx, CaptureKind kind, Permission permission);
    }

    /** Where a voice output plays (docs/capture-plan.md §5): VOICE on the
     * platform's voice path, PLAIN where no echo canceller hears it,
     * SYNTHETIC the harness's own engine, FAILED not at all, NONE until the
     * platform opens it. */
    public enum VoiceRoute {
        NONE(KayaWire.VOICE_ROUTE_NONE, "none"),
        VOICE(KayaWire.VOICE_ROUTE_VOICE, "voice"),
        PLAIN(KayaWire.VOICE_ROUTE_PLAIN, "plain"),
        SYNTHETIC(KayaWire.VOICE_ROUTE_SYNTHETIC, "synthetic"),
        FAILED(KayaWire.VOICE_ROUTE_FAILED, "failed");

        final int wire;
        final String word;

        VoiceRoute(int wire, String word) {
            this.wire = wire;
            this.word = word;
        }

        @Override
        public String toString() {
            return word;
        }

        static VoiceRoute fromWire(long number) {
            for (VoiceRoute r : values()) {
                if (r.wire == number) {
                    return r;
                }
            }
            throw new IllegalStateException("kaya: voice route " + number
                    + " is not one this build of the Java binding knows");
        }
    }

    /** A voice output (docs/capture-plan.md §5): it plays what its
     * {@link #writer()} writes on the platform's voice path, where its echo
     * canceller hears it. */
    public static final class Voice {
        final long id;

        Voice(long id) {
            this.id = id;
        }

        public long id() {
            return id;
        }

        /** The sample handle, for the thread the samples arrive on. */
        public VoiceWriter writer() {
            return new VoiceWriter(id);
        }
    }

    /** Where a voice output's samples go, from any thread. */
    public static final class VoiceWriter {
        final long id;

        VoiceWriter(long id) {
            this.id = id;
        }

        /** Queue 48 kHz mono s16 samples for the platform's voice path; past
         * 200 ms ahead of it the oldest are dropped. False once released.
         * Any thread; no transaction. */
        public boolean write(short[] samples) {
            return KayaRing.voiceWrite(id, samples, samples.length);
        }
    }

    /** Where a surface's frames go, from any thread
     * (docs/capture-plan.md §5). */
    public static final class SurfaceFrames {
        final long id;

        SurfaceFrames(long id) {
            this.id = id;
        }

        /** Show {@code frame} (NV12, as a capture hands one) once the
         * surface's display clock next ticks, replacing any frame not yet
         * shown; the planes are copied before it returns. False when the
         * surface is gone. Any thread; no transaction. */
        public boolean submit(CaptureFrame frame) {
            return KayaRing.surfaceSubmit(id, frame.width(), frame.height(), frame.y(), frame.yStride(),
                    frame.uv(), frame.uvStride(), frame.timestampNs(), frame.rotation());
        }
    }

    /** The voice output's route handler: the route and what the backend
     * measured of it. */
    @FunctionalInterface
    public interface VoiceRouteHandler {
        void accept(Tx tx, VoiceRoute route, String detail);
    }

    /** A surface's frame handle, for the thread the frames arrive on. */
    public SurfaceFrames surfaceFrames(Widget surface) {
        return new SurfaceFrames(surface.id);
    }

    /** A voice output's route as last heard: NONE until the platform opens
     * it. */
    public VoiceRoute voiceRoute(Voice v) {
        return voiceRoutes.getOrDefault(v.id, VoiceRoute.NONE);
    }

    /** The route the platform opened the voice output on. */
    public void onVoiceRoute(Voice v, VoiceRouteHandler handler) {
        voiceHandlers.put(v.id, handler);
    }

    /**
     * A capture (docs/capture-plan.md §2): at most one camera and one
     * microphone in an object the app holds, with no place in the layout;
     * a video view previews it. Its settings chain where it is created,
     * under the Widget chain's discipline; later they are Tx verbs.
     */
    public static final class Capture {
        final long id;
        final Tx tx;

        Capture(long id, Tx tx) {
            this.id = id;
            this.tx = tx;
        }

        public long id() {
            return id;
        }

        private Tx building(String what) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException("kaya: " + what + " on a capture outside the"
                        + " transaction that created it — use the Tx verb inside a live transaction");
            }
            return tx;
        }

        /** The camera, by a device's id from {@link KayaApp#captureDevices}. */
        public Capture camera(String device) {
            building("camera").captureCamera(this, device);
            return this;
        }

        public Capture microphone(String device) {
            building("microphone").captureMicrophone(this, device);
            return this;
        }

        /** The picture size wished for, met by the platform's nearest
         * format. */
        public Capture size(double width, double height) {
            building("size").captureSize(this, width, height);
            return this;
        }

        public Capture frameRate(double rate) {
            building("frameRate").captureFrameRate(this, rate);
            return this;
        }

        public Capture muted(boolean on) {
            building("muted").captureMuted(this, on);
            return this;
        }

        @Override
        public boolean equals(Object o) {
            return o instanceof Capture other && other.id == id;
        }

        @Override
        public int hashCode() {
            return Long.hashCode(id);
        }

        @Override
        public String toString() {
            return "Capture(" + id + ")";
        }
    }

    /** A media reader: frames and peaks without a player
     * (docs/media-plan.md §8 ruling 4), an id in its own space. */
    public record Reader(long id) {}

    /** One read on a reader, an id in its own space. */
    public record Read(long id) {}

    /** A core-held premultiplied RGBA8 image, the app's until it releases
     * it; {@link Draw#image} draws it. */
    public record Image(long id) {}

    /** Which picture answers a time: the keyframe at or before it, or the
     * frame shown at it. */
    public enum FrameAccuracy {
        KEYFRAME(KayaWire.FRAME_ACCURACY_KEYFRAME),
        EXACT(KayaWire.FRAME_ACCURACY_EXACT);

        final int wire;

        FrameAccuracy(int wire) {
            this.wire = wire;
        }
    }

    /** One requested time answered: which of the times it is, the time
     * asked, the time of the picture the platform returned, and its image. */
    public record Frame(int index, long requestedMs, long actualMs, Image image, int width, int height) {}

    /** One pair's minimum and maximum on one channel. */
    public record Pair(short min, short max) {}

    /** A peaks read's answer: a min/max pair per channel per
     * {@code samplesPerPair} frames, pair-major. */
    public record Peaks(int sampleRate, int samplesPerPair, int channels, short[] data) {
        /** How many pairs per channel. */
        public int count() {
            return channels == 0 ? 0 : data.length / (2 * channels);
        }

        public Pair pair(int i, int channel) {
            int at = (i * channels + channel) * 2;
            return new Pair(data[at], data[at + 1]);
        }
    }

    /** A read's end: completed, cancelled, or failed with the player's
     * reason and the platform's sentence. */
    public sealed interface ReadOutcome
            permits ReadOutcome.Completed, ReadOutcome.Cancelled, ReadOutcome.Failed {
        record Completed() implements ReadOutcome {}

        record Cancelled() implements ReadOutcome {}

        record Failed(MediaFailure reason, String detail) implements ReadOutcome {}

        ReadOutcome COMPLETED = new Completed();
        ReadOutcome CANCELLED = new Cancelled();
    }

    /** Why an awaited read gave no answer: its outcome, cancelled (the
     * read was cancelled or its reader closed under it) or failed. */
    public static final class ReadException extends RuntimeException {
        private final ReadOutcome outcome;

        ReadException(ReadOutcome outcome) {
            super("kaya: the read ended " + outcome);
            this.outcome = outcome;
        }

        public ReadOutcome outcome() {
            return outcome;
        }
    }

    /** A load_image's answer: the size, or the reason and the decoder's
     * sentence. */
    public sealed interface ImageLoad permits ImageLoad.Loaded, ImageLoad.Failed {
        record Loaded(int width, int height) implements ImageLoad {}

        record Failed(MediaFailure reason, String detail) implements ImageLoad {}
    }

    /** An image's premultiplied RGBA8 bytes and size. */
    public record Pixels(int width, int height, byte[] bytes) {}

    /** A peaks read's progress: milliseconds decoded of the total. */
    @FunctionalInterface
    public interface ProgressHandler {
        void accept(Tx tx, long doneMs, long totalMs);
    }

    /** Whether this platform plays {@code mime} with {@code codecs} (an
     * RFC 6381 list, "" for none): true exactly when loading such media
     * would not fail as unsupported_codec or unsupported_container
     * (docs/media-plan.md §8 ruling 1). Any thread, no transaction. */
    public static boolean canPlay(String mime, String codecs) {
        return KayaRing.canPlay(mime.getBytes(java.nio.charset.StandardCharsets.UTF_8),
                codecs.getBytes(java.nio.charset.StandardCharsets.UTF_8));
    }

    /** The dominant colour of a PNG or JPEG, the one quantizer every
     * binding reaches (docs/styling-pass-plan.md Y2), or empty for bytes
     * that do not decode: a gradient ground's usual colour. */
    public static java.util.Optional<Color> imageDominant(byte[] bytes) {
        int rgb = KayaRing.imageDominant(bytes);
        return rgb < 0 ? java.util.Optional.empty()
                : java.util.Optional.of(Color.rgb(rgb >>> 16 & 0xFF, rgb >>> 8 & 0xFF, rgb & 0xFF));
    }

    /** One of a picture's main colours and the fraction of the picture it
     * stands for (docs/media-player-plan.md M15). */
    public record PaletteColor(Color color, double share) {}

    /** The main colours of a PNG or JPEG, at most {@code n} (and at most
     * 16), largest share first: the one quantizer every binding reaches, or
     * empty for bytes that do not decode. */
    public static java.util.Optional<List<PaletteColor>> imagePalette(byte[] bytes, int n) {
        double[] flat = KayaRing.imagePalette(bytes, Math.max(0, Math.min(n, 16)));
        if (flat == null) return java.util.Optional.empty();
        List<PaletteColor> found = new ArrayList<>(flat.length / 2);
        for (int i = 0; i + 1 < flat.length; i += 2) {
            int rgb = (int) flat[i];
            found.add(new PaletteColor(Color.rgb(rgb >>> 16 & 0xFF, rgb >>> 8 & 0xFF, rgb & 0xFF), flat[i + 1]));
        }
        return java.util.Optional.of(List.copyOf(found));
    }

    /** Which way the layout runs, decided by the locale's script. */
    public enum Direction {
        LTR, RTL
    }

    private static long packDate(LocalDate d) {
        return d.getYear() * 10_000L + d.getMonthValue() * 100L + d.getDayOfMonth();
    }

    private static long packTime(LocalTime t) {
        return t.getHour() * 100L + t.getMinute();
    }

    /** A NULL answer is the core's fault for the input, already reported
     * with its sentence; a formatter never legitimately writes nothing. */
    private static String answer(byte[] bytes, String call) {
        if (bytes == null) {
            throw new IllegalArgumentException("kaya: " + call + " refused its input (the fault names it)");
        }
        return new String(bytes, java.nio.charset.StandardCharsets.UTF_8);
    }

    public record TimecodeRate(long numerator, long denominator, boolean drop) {}

    public sealed interface NumberFormat {
        enum Number implements NumberFormat { INSTANCE }
        record Timecode(TimecodeRate rate) implements NumberFormat {}
        NumberFormat NUMBER = Number.INSTANCE;
        static NumberFormat timecode(TimecodeRate rate) { return new Timecode(rate); }
    }

    private static String numberFormatWire(NumberFormat format) {
        return switch (format) {
            case NumberFormat.Number ignored -> "number";
            case NumberFormat.Timecode(var rate) -> "timecode:" + rate.numerator() + "/" + rate.denominator()
                    + ":" + (rate.drop() ? "df" : "ndf");
        };
    }

    /**
     * The formatter door: dates, times, numbers, percentages and money
     * written the way the user's platform writes them, by the platform's
     * own formatter. Pure functions, any thread, no transaction.
     */
    public static final class Fmt {
        private static final Fmt THE = new Fmt();

        private Fmt() {}

        public String date(LocalDate d, Length length) {
            return answer(KayaRing.fmtDate(packDate(d), length.code()), "fmt.date");
        }

        /** The date with its weekday and no year ({@code Mon, Sep 7} in en-US). */
        public String dateWeekday(LocalDate d) {
            return answer(KayaRing.fmtDateWeekday(packDate(d)), "fmt.dateWeekday");
        }

        public String time(LocalTime t, Length length) {
            return answer(KayaRing.fmtTime(packTime(t), length.code()), "fmt.time");
        }

        public String dateTime(LocalDate d, LocalTime t, Length length) {
            return answer(KayaRing.fmtDateTime(packDate(d), packTime(t), length.code()), "fmt.dateTime");
        }

        public String timecode(long frames, TimecodeRate rate) {
            return answer(KayaRing.fmtTimecode(frames, rate.numerator(), rate.denominator(), rate.drop()), "fmt.timecode");
        }

        public String duration(long ms) {
            return answer(KayaRing.fmtDuration(ms), "fmt.duration");
        }

        public java.util.OptionalLong parseTimecode(String text, TimecodeRate rate) {
            Objects.requireNonNull(text, "kaya: fmt.parseTimecode needs text");
            timecode(0, rate);
            long frames = KayaRing.fmtParseTimecode(text, rate.numerator(), rate.denominator(), rate.drop());
            return frames < 0 ? java.util.OptionalLong.empty() : java.util.OptionalLong.of(frames);
        }

        public String number(double value) {
            return number(value, NumberOptions.DEFAULT);
        }

        public String number(double value, NumberOptions o) {
            return answer(KayaRing.fmtNumber(value, o.min(), o.max(), o.grouping()), "fmt.number");
        }

        public String percent(double value) {
            return percent(value, NumberOptions.DEFAULT);
        }

        public String percent(double value, NumberOptions o) {
            return answer(KayaRing.fmtPercent(value, o.min(), o.max(), o.grouping()), "fmt.percent");
        }

        /** An amount in the ISO 4217 currency {@code code}. */
        public String currency(double value, String code) {
            return answer(KayaRing.fmtCurrency(value, code.getBytes(java.nio.charset.StandardCharsets.UTF_8)),
                    "fmt.currency");
        }

        /** The process locale and its settings, asked of the platform each time. */
        public LocaleInfo locale() {
            String[] parts = answer(KayaRing.locale(), "fmt.locale").split(" ");
            return new LocaleInfo(parts[0], Integer.parseInt(parts[1]), Integer.parseInt(parts[2]), parts[3],
                    parts[4]);
        }

        public Direction direction() {
            return KayaRing.direction() == 1 ? Direction.RTL : Direction.LTR;
        }

        /** The text scale the platform reported, 1.0 until one does. */
        public double textScale() {
            return KayaRing.textScale();
        }
    }

    /** The formatter door — one per process. */
    public static Fmt fmt() {
        return Fmt.THE;
    }

    /** Load the app's catalog, {@code l10n/<app>.<locale>.ftl} under the
     * asset root with the fallback chain (docs/compliance-plan.md §2.4).
     * Once, at startup, before the first {@link #tr}. */
    public static void catalog(String app) {
        KayaRing.catalog(app.getBytes(java.nio.charset.StandardCharsets.UTF_8));
    }

    /** The message {@code key} with no arguments. */
    public static String tr(String key) {
        return tr(key, Map.of());
    }

    /**
     * The message {@code key} with {@code args} filled from the loaded
     * catalog: an argument is an Integer/Long, a Double/Float, a String, a
     * LocalDate or a LocalTime, the dates and times formatted through the
     * door. A missing message or argument is the core's panic naming the
     * key and the locale.
     */
    public static String tr(String key, Map<String, ?> args) {
        java.io.ByteArrayOutputStream packed = new java.io.ByteArrayOutputStream();
        java.io.DataOutputStream out = new java.io.DataOutputStream(packed);
        try {
            for (Map.Entry<String, ?> e : args.entrySet()) {
                byte[] name = e.getKey().getBytes(java.nio.charset.StandardCharsets.UTF_8);
                out.writeInt(name.length);
                out.write(name);
                Object v = e.getValue();
                int tag;
                long i = 0;
                double f = 0.0;
                byte[] s = new byte[0];
                if (v instanceof Integer || v instanceof Long || v instanceof Short || v instanceof Byte) {
                    tag = 0;
                    i = ((Number) v).longValue();
                } else if (v instanceof Double || v instanceof Float) {
                    tag = 1;
                    f = ((Number) v).doubleValue();
                } else if (v instanceof String str) {
                    tag = 2;
                    s = str.getBytes(java.nio.charset.StandardCharsets.UTF_8);
                } else if (v instanceof LocalDate d) {
                    tag = 3;
                    i = packDate(d);
                } else if (v instanceof LocalTime tm) {
                    tag = 4;
                    i = packTime(tm);
                } else {
                    throw new IllegalArgumentException("kaya: tr argument \"" + e.getKey()
                            + "\" is a " + (v == null ? "null" : v.getClass().getName())
                            + "; the arguments are integers, doubles, strings, LocalDate and LocalTime");
                }
                out.writeInt(tag);
                out.writeLong(i);
                out.writeDouble(f);
                out.writeInt(s.length);
                out.write(s);
            }
            out.flush();
        } catch (java.io.IOException impossible) {
            throw new IllegalStateException(impossible);
        }
        return answer(KayaRing.tr(key.getBytes(java.nio.charset.StandardCharsets.UTF_8), packed.toByteArray(),
                args.size()), "tr(\"" + key + "\")");
    }

    /**
     * The notification_result decision, in a method of its own because
     * the ring loop's switch has no seam a test can reach (the ring is
     * raw memory) — Go's `notificationResult` for the same reason, and
     * tools/checks/java-notify/NotifyOrderCheck.java drives the three
     * cases through here. THE ORDER IS THE SEMANTICS
     * (docs/tasks-s9-plan.md R1) and tools/check-sugar-surface.py reads
     * it out of this body: the one-shot handler bound at show() first,
     * retiring with the result; else the process-level one, which does
     * not; else the drop is announced.
     */
    void fullscreenChangedTo(long window, boolean on) {
        BiConsumer<Tx, Boolean> handler = fullscreenChanged.get(window);
        if (handler != null) {
            dispatch(tx -> handler.accept(tx, on));
        }
    }

    void notificationResult(long id, int outcome) {
        notificationAnswer(id, NotificationOutcome.fromWire(outcome));
    }

    /** A reply's text (docs/notification-reply-plan.md), the same decision. */
    void notificationReplied(long id, String text) {
        notificationAnswer(id, new NotificationOutcome.Replied(text));
    }

    void notificationAnswer(long id, NotificationOutcome result) {
        BiConsumer<Tx, NotificationOutcome> handler = notifications.remove(id);
        if (handler != null) {
            dispatch(tx -> handler.accept(tx, result));
        } else if (notificationActivation != null) {
            NotificationActivationHandler act = notificationActivation;
            dispatch(tx -> act.accept(tx, id, result));
        } else {
            System.err.println(
                    "kaya: notification " + id + " outcome "
                            + result + " reached no handler — none was "
                            + "bound at the show and no process-level handler "
                            + "is registered "
                            + "(KayaApp.onNotificationActivation)");
        }
    }

    /**
     * OPEN AN ASSET — a file this app's BUILD put where the running
     * program can find it (docs/assets-plan.md): {@code name} is a
     * relative path under the asset root, spelled with {@code /}. No
     * guest reads an asset environment variable (tools/check-assets.py).
     * A MISS THROWS {@link IllegalStateException} with the core's own
     * sentence; each call reads, and there is no cache.
     */
    public static Asset asset(String name) {
        byte[] wire = name.getBytes(java.nio.charset.StandardCharsets.UTF_8);
        Asset.sweep();
        long handle = KayaRing.assetOpen(wire);
        if (handle == 0) {
            throw new IllegalStateException(new String(
                    KayaRing.assetMissSentence(wire),
                    java.nio.charset.StandardCharsets.UTF_8));
        }
        return new Asset(handle);
    }

    /**
     * Why {@link #asset(String)} would throw, without throwing;
     * {@code ""} means the name resolves. Line 1 (name, rule, census) is
     * identical on every platform and is the line a scene freezes; line
     * 2 names the resolved place. One author: {@code asset_why_not} in
     * crates/kaya/src/assets.rs.
     */
    public static String assetMissSentence(String name) {
        byte[] wire = name.getBytes(java.nio.charset.StandardCharsets.UTF_8);
        return new String(
                KayaRing.assetMissSentence(wire),
                java.nio.charset.StandardCharsets.UTF_8);
    }

    /**
     * An open asset: the bytes kaya read, held by the core until this
     * is released. Release is explicit ({@link #close()}); a guest that
     * forgets leaks nothing, since an unreachable Asset's handle goes at
     * the next open or close. A PHANTOM REFERENCE AND NOT A CLEANER,
     * which arrived on Android at API 33 while this file compiles at
     * minSdk 26 (android/kaya/build.gradle.kts); it holds the HANDLE
     * NUMBER, never the Asset.
     */
    public static final class Asset implements AutoCloseable {
        private static final java.lang.ref.ReferenceQueue<Asset> DEAD =
                new java.lang.ref.ReferenceQueue<>();

        /** The live phantoms, kept reachable: a PhantomReference nobody
         * holds is collected itself, and then it never enqueues. */
        private static final java.util.Set<Tomb> TRACKED =
                java.util.Collections.synchronizedSet(new java.util.HashSet<>());

        private static final class Tomb extends java.lang.ref.PhantomReference<Asset> {
            private final long handle;

            Tomb(Asset asset, long handle) {
                super(asset, DEAD);
                this.handle = handle;
            }
        }

        /** Release every asset the collector has already reclaimed.
         * Called at each open and each close. */
        static void sweep() {
            java.lang.ref.Reference<? extends Asset> dead;
            while ((dead = DEAD.poll()) != null) {
                Tomb tomb = (Tomb) dead;
                TRACKED.remove(tomb);
                KayaRing.assetRelease(tomb.handle);
            }
        }

        private final long handle;
        private final Tomb tomb;
        private boolean open = true;

        Asset(long handle) {
            this.handle = handle;
            this.tomb = new Tomb(this, handle);
            TRACKED.add(this.tomb);
        }

        /**
         * THE BYTES REDEMPTION: this asset's bytes, copied out of core
         * memory, a fresh array each call.
         */
        public byte[] bytes() {
            alive();
            return KayaRing.assetBytes(handle);
        }

        /**
         * The same bytes as a stream, for the java.io consumers that
         * want one. IN-MEMORY AND NOT A FILE: a
         * {@link java.io.ByteArrayInputStream} over {@link #bytes()},
         * with no descriptor anywhere.
         */
        public java.io.ByteArrayInputStream stream() {
            return new java.io.ByteArrayInputStream(bytes());
        }

        /**
         * THE BLOB REDEMPTION, for the consumers inside this binding:
         * register these bytes into the pending table and answer with
         * the handle the record carries. The bytes never enter the JVM's
         * heap. Package-private on purpose.
         */
        long blob() {
            alive();
            return KayaRing.assetBlob(handle);
        }

        /**
         * Let the core drop these bytes. Idempotent, and the sweep that
         * runs here retires anything the collector reclaimed since the
         * last open.
         */
        @Override
        public void close() {
            if (open) {
                open = false;
                KayaRing.assetRelease(handle);
            }
            sweep();
        }

        private void alive() {
            if (!open) {
                throw new IllegalStateException(
                        "kaya: this asset is closed — an asset's bytes live in "
                        + "the core until close(), and a use after that has "
                        + "nothing to read; open it again with KayaApp.asset");
            }
        }
    }

    /** Accumulates the one atomic SHOW_FILE_DIALOG record; nothing is
     * sent until show (a request has a send moment). */
    public static class FileDialogRef {
        private final Tx tx;
        private final KayaApp app;
        private final long id;
        private final boolean multiple;
        private long window;
        private FileContent content = FileContent.ANY;
        private final java.util.List<Object> filters = new java.util.ArrayList<>();
        private BiConsumer<Tx, java.util.List<PickedFile>> onResult;
        private boolean sent;

        FileDialogRef(Tx tx, KayaApp app, long id, boolean multiple) {
            this.tx = tx;
            this.app = app;
            this.id = id;
            this.multiple = multiple;
        }

        /** Target an auxiliary window (0 = primary). */
        public FileDialogRef in(long window) {
            this.window = window;
            return this;
        }

        /** One advisory (label, space-separated extensions) pair.
         * ADVISORY on every platform: a default view rather than a
         * guarantee, so the guest still validates what it got. */
        public FileDialogRef filter(String label, String extensions) {
            filters.add(label);
            filters.add(extensions);
            return this;
        }

        /** What the dialog offers (docs/photo-attach-plan.md §1). */
        public FileDialogRef content(FileContent content) {
            this.content = content;
            return this;
        }

        /** Bind the one-shot result handler to THIS request. */
        public FileDialogRef onResult(BiConsumer<Tx, java.util.List<PickedFile>> handler) {
            this.onResult = handler;
            return this;
        }

        public long show() {
            return send(onResult);
        }

        private long send(BiConsumer<Tx, java.util.List<PickedFile>> handler) {
            tx.alive();
            if (sent) throw new IllegalStateException("kaya: this file request was already sent");
            app.requireFileSlot();
            tx.emit(KayaWire.txShowFileDialog(
                    window, id, multiple ? 1 : 0, content.wire, filters.toArray()));
            sent = true;
            app.registerFileDialog(tx, id, handler);
            return id;
        }

        private CompletableFuture<java.util.List<PickedFile>> future() {
            if (onResult != null) throw new IllegalStateException("kaya: choose a callback or a future, not both");
            return app.requestFuture(tx, resolve -> send((t, answer) -> resolve.accept(answer)));
        }
    }

    public static final class FutureFileDialogRef extends FileDialogRef {
        FutureFileDialogRef(Tx tx, KayaApp app, long id, boolean multiple) { super(tx, app, id, multiple); }
        @Override public FutureFileDialogRef in(long window) { super.in(window); return this; }
        @Override public FutureFileDialogRef filter(String label, String extensions) {
            super.filter(label, extensions); return this;
        }
        @Override public FutureFileDialogRef content(FileContent content) {
            super.content(content); return this;
        }
        public CompletableFuture<java.util.List<PickedFile>> showFuture() { return super.future(); }
    }

    /** Accumulates the one atomic SHOW_SAVE_DIALOG record; nothing is
     * sent until show, the picker chain's shape exactly.
     *
     * <p>ONE ID SPACE AND ONE TABLE with the picker: the answer comes
     * back as a file_dialog_result and one dialog of either kind is live
     * per process. The narrowing to at-most-one file happens HERE rather
     * than in every app. */
    public static class SaveDialogRef {
        private final Tx tx;
        private final KayaApp app;
        private final long id;
        private final String suggestedName;
        private long window;
        private final java.util.List<Object> filters = new java.util.ArrayList<>();
        private BiConsumer<Tx, PickedFile> onResult;
        private boolean sent;

        SaveDialogRef(Tx tx, KayaApp app, long id, String suggestedName) {
            this.tx = tx;
            this.app = app;
            this.id = id;
            this.suggestedName = suggestedName;
        }

        /** Target an auxiliary window (0 = primary). */
        public SaveDialogRef in(long window) {
            this.window = window;
            return this;
        }

        /** One advisory (label, space-separated extensions) pair — the
         * picker's rule verbatim: a default view, never a guarantee. */
        public SaveDialogRef filter(String label, String extensions) {
            filters.add(label);
            filters.add(extensions);
            return this;
        }

        /** Bind the one-shot result handler to THIS request. CANCEL IS
         * null — the empty answer the picker spells as an empty list,
         * narrowed to the one destination this request can have. */
        public SaveDialogRef onResult(BiConsumer<Tx, PickedFile> handler) {
            this.onResult = handler;
            return this;
        }

        public long show() {
            return send(onResult);
        }

        private long send(BiConsumer<Tx, PickedFile> handler) {
            tx.alive();
            if (sent) throw new IllegalStateException("kaya: this save request was already sent");
            app.requireFileSlot();
            tx.emit(KayaWire.txShowSaveDialog(
                    window, id, suggestedName, filters.toArray()));
            sent = true;
            app.registerFileDialog(tx, id, handler == null ? null : (t, files) ->
                    handler.accept(t, files.isEmpty() ? null : files.get(0)));
            return id;
        }

        private CompletableFuture<PickedFile> future() {
            if (onResult != null) throw new IllegalStateException("kaya: choose a callback or a future, not both");
            return app.requestFuture(tx, resolve -> send((t, answer) -> resolve.accept(answer)));
        }
    }

    /** Accumulates the one SHOW_FONT_DIALOG record (docs/font-picker-plan.md
     * §4.2); nothing is sent until show. Out of the file dialogs' one live
     * slot; CANCEL IS null and nothing is applied by kaya. */
    public static class FontDialogRef {
        private final Tx tx;
        private final KayaApp app;
        private final long id;
        private long window;
        private boolean codeOnly;
        private boolean faces;
        private FontChoice initial;
        private BiConsumer<Tx, FontChoice> onResult;
        private boolean sent;

        FontDialogRef(Tx tx, KayaApp app, long id) {
            this.tx = tx;
            this.app = app;
            this.id = id;
        }

        /** Target an auxiliary window (0 = primary). */
        public FontDialogRef in(long window) {
            this.window = window;
            return this;
        }

        /** List monospaced families only. */
        public FontDialogRef codeOnly(boolean on) {
            this.codeOnly = on;
            return this;
        }

        /** Ask for a face as well as a family. */
        public FontDialogRef faces(boolean on) {
            this.faces = on;
            return this;
        }

        /** The family and face the picker opens on. */
        public FontDialogRef initial(FontChoice choice) {
            this.initial = choice;
            return this;
        }

        /** Bind the one-shot result handler; CANCEL IS null. */
        public FontDialogRef onResult(BiConsumer<Tx, FontChoice> handler) {
            this.onResult = handler;
            return this;
        }

        public long show() {
            return send(onResult);
        }

        private long send(BiConsumer<Tx, FontChoice> handler) {
            tx.alive();
            if (sent) throw new IllegalStateException("kaya: this font request was already sent");
            app.requireFileSlot();
            tx.emit(KayaWire.txShowFontDialog(window, id, codeOnly ? 1 : 0, faces ? 1 : 0,
                    initial == null ? 0 : initial.weight(), initial != null && initial.italic() ? 1 : 0,
                    initial == null ? 0 : initial.width(), initial == null ? "" : initial.family()));
            sent = true;
            app.liveFileDialog = id;
            if (handler != null) app.fontDialogs.put(id, handler);
            tx.rollbackActions.add(() -> {
                app.fontDialogs.remove(id);
                if (app.liveFileDialog == id) app.liveFileDialog = 0;
            });
            return id;
        }

        private CompletableFuture<FontChoice> future() {
            if (onResult != null) throw new IllegalStateException("kaya: choose a callback or a future, not both");
            return app.requestFuture(tx, resolve -> send((t, answer) -> resolve.accept(answer)));
        }
    }

    public static final class FutureFontDialogRef extends FontDialogRef {
        FutureFontDialogRef(Tx tx, KayaApp app, long id) { super(tx, app, id); }
        @Override public FutureFontDialogRef in(long window) { super.in(window); return this; }
        @Override public FutureFontDialogRef codeOnly(boolean on) { super.codeOnly(on); return this; }
        @Override public FutureFontDialogRef faces(boolean on) { super.faces(on); return this; }
        @Override public FutureFontDialogRef initial(FontChoice choice) { super.initial(choice); return this; }
        public CompletableFuture<FontChoice> showFuture() { return super.future(); }
    }

    public static final class FutureSaveDialogRef extends SaveDialogRef {
        FutureSaveDialogRef(Tx tx, KayaApp app, long id, String name) { super(tx, app, id, name); }
        @Override public FutureSaveDialogRef in(long window) { super.in(window); return this; }
        @Override public FutureSaveDialogRef filter(String label, String extensions) {
            super.filter(label, extensions); return this;
        }
        public CompletableFuture<PickedFile> showFuture() { return super.future(); }
    }

    /** The copy chain: a clip record under construction. Each method
     * fills one representation, and send() puts it on the clipboard.
     *
     * <p>A RECORD AND NOT A LIST: at most one per kind is structural,
     * since a second text() replaces the field. */
    public static final class CopyRef {
        private final Tx tx;
        private String text;
        private String html;
        private byte[] image;
        private final java.util.List<Long> files = new java.util.ArrayList<>();
        private final java.util.List<Object[]> custom = new java.util.ArrayList<>();

        CopyRef(Tx tx) {
            this.tx = tx;
        }

        public CopyRef text(String value) {
            this.text = value;
            return this;
        }

        public CopyRef html(String value) {
            this.html = value;
            return this;
        }

        /** Encoded image bytes — the same currency the image property
         * takes. */
        public CopyRef image(byte[] bytes) {
            this.image = bytes;
            return this;
        }

        /** Offer a picked file: the bytes never move through kaya. */
        public CopyRef file(PickedFile f) {
            files.add(f.handle());
            return this;
        }

        /** An app-defined format, round-tripped verbatim. The id reaches
         * every platform's own registry unchanged — a UTI on Apple,
         * RegisterClipboardFormat on Windows, a target atom on X11 and
         * Wayland, a MIME type on Android — so it carries no spaces. */
        public CopyRef custom(String id, byte[] bytes) {
            acceptList(id);
            custom.add(new Object[] {id, bytes});
            return this;
        }

        /** Put the clip on the system clipboard. The wire order is
         * kaya's, not this chain's — descending richness, which is
         * preference order on every host that has one. */
        public void send() {
            int present = 0;
            java.util.List<Object> values = new java.util.ArrayList<>();
            for (Object[] pair : custom) {
                values.add(pair[0]);
                values.add(new KayaWire.BlobHandle(
                        KayaRing.blobRegister((byte[]) pair[1])));
            }
            for (long handle : files) {
                values.add(handle);
            }
            if (image != null) {
                present |= KayaWire.CLIP_IMAGE;
                values.add(new KayaWire.BlobHandle(KayaRing.blobRegister(image)));
            }
            if (html != null) {
                present |= KayaWire.CLIP_HTML;
                values.add(html);
            }
            if (text != null) {
                present |= KayaWire.CLIP_TEXT;
                values.add(text);
            }
            tx.emit(KayaWire.txCopy(
                    present, files.size(), custom.size(), values.toArray()));
        }
    }

    /** A TEMPLATE node's drag chain (docs/dnd-plan.md §4): each
     * representation is a CONSTANT or the ROW'S OWN FIELD — text(row.title)
     * binds the way label(row.title) does — resolved per stamped copy and
     * re-declared when that field changes. A file stays constant. */
    public static final class TplDragRef {
        private final Tx tx;
        private final long node;
        private String text;
        private Integer textField;
        private String html;
        private Integer htmlField;
        private byte[] image;
        private Integer imageField;
        private int ops;
        private final java.util.List<Long> files = new java.util.ArrayList<>();
        private final java.util.List<Object[]> custom = new java.util.ArrayList<>();

        TplDragRef(Tx tx, long node) {
            this.tx = tx;
            this.node = node;
        }

        public TplDragRef text(String value) {
            this.text = value;
            return this;
        }

        public TplDragRef text(KayaRecords.Field<String> f) {
            this.textField = f.index;
            return this;
        }

        public TplDragRef html(String value) {
            this.html = value;
            return this;
        }

        public TplDragRef html(KayaRecords.Field<String> f) {
            this.htmlField = f.index;
            return this;
        }

        public TplDragRef image(byte[] bytes) {
            this.image = bytes;
            return this;
        }

        public TplDragRef image(KayaRecords.Field<byte[]> f) {
            this.imageField = f.index;
            return this;
        }

        public TplDragRef file(PickedFile f) {
            files.add(f.handle());
            return this;
        }

        public TplDragRef custom(String id, byte[] bytes) {
            acceptList(id);
            custom.add(new Object[] {id, bytes, null});
            return this;
        }

        public TplDragRef custom(String id, KayaRecords.Field<byte[]> f) {
            acceptList(id);
            custom.add(new Object[] {id, null, f.index});
            return this;
        }

        /** Allow this operation (copy, move, or both across two calls). */
        public TplDragRef allow(Op op) {
            ops |= op.mask;
            return this;
        }

        public void declare() {
            int present = 0;
            int[] bound = {0};
            java.util.List<Object> values = new java.util.ArrayList<>();
            // A bound slot rides as the i64 `level << 32 | field`; the
            // slot IS its index in the reps.
            java.util.function.Predicate<Integer> slot = field -> {
                if (field == null) {
                    return false;
                }
                bound[0] |= 1 << values.size();
                values.add((long) field);
                return true;
            };
            for (Object[] rep : custom) {
                values.add(rep[0]);
                if (!slot.test((Integer) rep[2])) {
                    values.add(new KayaWire.BlobHandle(
                            KayaRing.blobRegister((byte[]) rep[1])));
                }
            }
            for (long handle : files) {
                values.add(handle);
            }
            if (image != null || imageField != null) {
                present |= KayaWire.CLIP_IMAGE;
                if (!slot.test(imageField)) {
                    values.add(new KayaWire.BlobHandle(KayaRing.blobRegister(image)));
                }
            }
            if (html != null || htmlField != null) {
                present |= KayaWire.CLIP_HTML;
                if (!slot.test(htmlField)) {
                    values.add(html);
                }
            }
            if (text != null || textField != null) {
                present |= KayaWire.CLIP_TEXT;
                if (!slot.test(textField)) {
                    values.add(text);
                }
            }
            boolean empty = present == 0 && files.isEmpty() && custom.isEmpty();
            tx.emit(KayaWire.txSetDragSource(node, present, files.size(),
                    custom.size(), empty ? 0 : ops, 0, bound[0], values.toArray()));
        }
    }

    /** The drag chain: the copy chain's representations plus the
     * operations the source allows; declare() sends it. An EMPTY chain
     * withdraws, which is how a same-app move removes its source
     * (docs/dnd-plan.md D1, D2). */
    public static final class DragRef {
        private final Tx tx;
        private final long widget;
        private final Object[] keys;
        private String text;
        private String html;
        private byte[] image;
        private int ops;
        private final java.util.List<Long> files = new java.util.ArrayList<>();
        private final java.util.List<Object[]> custom = new java.util.ArrayList<>();

        DragRef(Tx tx, long widget) {
            this(tx, widget, new Object[] {});
        }

        DragRef(Tx tx, long widget, Object[] keys) {
            this.tx = tx;
            this.widget = widget;
            this.keys = keys;
        }

        public DragRef text(String value) {
            this.text = value;
            return this;
        }

        public DragRef html(String value) {
            this.html = value;
            return this;
        }

        public DragRef image(byte[] bytes) {
            this.image = bytes;
            return this;
        }

        public DragRef file(PickedFile f) {
            files.add(f.handle());
            return this;
        }

        public DragRef custom(String id, byte[] bytes) {
            acceptList(id);
            custom.add(new Object[] {id, bytes});
            return this;
        }

        /** Allow this operation (copy, move, or both across two calls). */
        public DragRef allow(Op op) {
            ops |= op.mask;
            return this;
        }

        public void declare() {
            int present = 0;
            java.util.List<Object> values = new java.util.ArrayList<>();
            for (Object[] pair : custom) {
                values.add(pair[0]);
                values.add(new KayaWire.BlobHandle(
                        KayaRing.blobRegister((byte[]) pair[1])));
            }
            for (long handle : files) {
                values.add(handle);
            }
            if (image != null) {
                present |= KayaWire.CLIP_IMAGE;
                values.add(new KayaWire.BlobHandle(KayaRing.blobRegister(image)));
            }
            if (html != null) {
                present |= KayaWire.CLIP_HTML;
                values.add(html);
            }
            if (text != null) {
                present |= KayaWire.CLIP_TEXT;
                values.add(text);
            }
            boolean empty = present == 0 && files.isEmpty() && custom.isEmpty();
            // KEYS FIRST, then the reps (set_column_headers' convention).
            values.addAll(0, java.util.Arrays.asList(keys));
            tx.emit(KayaWire.txSetDragSource(widget, present, files.size(),
                    custom.size(), empty ? 0 : ops, keys.length, 0, values.toArray()));
        }
    }

    /** The read chain: which representations this read can use, and the
     * request id its one answer arrives under. */
    public static class ClipReadRef {
        private final Tx tx;
        private final KayaApp app;
        private final long id;
        private final java.util.List<String> accepting = new java.util.ArrayList<>();
        private BiConsumer<Tx, Representation> onResult;
        private boolean sent;

        ClipReadRef(Tx tx, KayaApp app, long id) {
            this.tx = tx;
            this.app = app;
            this.id = id;
        }

        public ClipReadRef text() {
            return accept("text");
        }

        public ClipReadRef html() {
            return accept("html");
        }

        public ClipReadRef image() {
            return accept("image");
        }

        public ClipReadRef files() {
            return accept("files");
        }

        /** Accept an app-defined format by id. Custom formats are tried
         * FIRST, in the order named. */
        public ClipReadRef custom(String formatId) {
            return accept(formatId);
        }

        private ClipReadRef accept(String kind) {
            accepting.add(kind);
            return this;
        }

        /** Bind the one-shot handler to THIS request. The answer is
         * null when the clipboard had nothing this read accepted — and
         * null equally when the read was denied or the app was
         * unfocused, because no platform says which. */
        public ClipReadRef onResult(BiConsumer<Tx, Representation> handler) {
            this.onResult = handler;
            return this;
        }

        public long send() {
            return send(onResult);
        }

        private long send(BiConsumer<Tx, Representation> handler) {
            tx.alive();
            if (sent) throw new IllegalStateException("kaya: this clipboard request was already sent");
            tx.emit(KayaWire.txReadClipboard(
                    id, acceptList(accepting.toArray(new String[0]))));
            sent = true;
            if (handler != null) app.clipboardReads.put(id, handler);
            tx.rollbackActions.add(() -> app.clipboardReads.remove(id));
            return id;
        }

        private CompletableFuture<Representation> future() {
            if (onResult != null) throw new IllegalStateException("kaya: choose a callback or a future, not both");
            return app.requestFuture(tx, resolve -> send((t, answer) -> resolve.accept(answer)));
        }
    }

    public static final class FutureClipReadRef extends ClipReadRef {
        FutureClipReadRef(Tx tx, KayaApp app, long id) { super(tx, app, id); }
        @Override public FutureClipReadRef text() { super.text(); return this; }
        @Override public FutureClipReadRef html() { super.html(); return this; }
        @Override public FutureClipReadRef image() { super.image(); return this; }
        @Override public FutureClipReadRef files() { super.files(); return this; }
        @Override public FutureClipReadRef custom(String kind) { super.custom(kind); return this; }
        public CompletableFuture<Representation> sendFuture() { return super.future(); }
    }

    /** A window's advisory sections presentation — guest-chosen, never
     * wire-borne, so there is no {@code fromWire}. */
    /** The height the phones open a sheet at (docs/sheet-plan.md §1.4);
     * the desktops have nothing to say and ignore it. */
    public enum Detent {
        MEDIUM(KayaWire.DETENT_MEDIUM),
        LARGE(KayaWire.DETENT_LARGE);

        final long wire;

        Detent(long wire) {
            this.wire = wire;
        }
    }

    public enum SectionsPresentation {
        AUTO(KayaWire.SECTIONS_PRESENTATION_AUTO),
        BAR(KayaWire.SECTIONS_PRESENTATION_BAR),
        SIDEBAR(KayaWire.SECTIONS_PRESENTATION_SIDEBAR);

        final int wire;

        SectionsPresentation(int wire) {
            this.wire = wire;
        }
    }

    /** Where a window's shared region sits beside its documents
     * (docs/doctabs-plan.md §1.7). */
    public enum RegionEdge {
        LEADING(KayaWire.REGION_EDGE_LEADING),
        TRAILING(KayaWire.REGION_EDGE_TRAILING),
        BOTTOM(KayaWire.REGION_EDGE_BOTTOM);

        final int wire;

        RegionEdge(int wire) {
            this.wire = wire;
        }
    }

    /** Chains document props, the construction-sugar tier:
     * tx.addDocument(10).title("a").onSelected(tx -> …). */
    public static final class DocumentRef {
        private final Tx tx;
        private final KayaApp app;
        private final long id;

        DocumentRef(Tx tx, KayaApp app, long id) {
            this.tx = tx;
            this.app = app;
            this.id = id;
        }

        /** Takes back the session scope the document was saved under (SR9). */
        public DocumentRef restore(long saved) {
            KayaRing.sessionRestore(2, saved, id);
            return this;
        }

        /** The document's title: its tab's, and the window's while active. */
        public DocumentRef title(String title) {
            tx.emit(KayaWire.txSetDocumentTitle(id, title));
            return this;
        }

        public DocumentRef title(Signal<String> s) {
            tx.emit(KayaWire.txBindDocumentTitle(id, s.id));
            return this;
        }

        /** The tab's tooltip, typically the document's full path. */
        public DocumentRef tooltip(String text) {
            tx.emit(KayaWire.txSetDocumentTooltip(id, text));
            return this;
        }

        /** The document holds unsaved work; its tab shows the mark. */
        public DocumentRef dirty(boolean on) {
            tx.emit(KayaWire.txSetDocumentDirty(id, on));
            return this;
        }

        public DocumentRef dirty(Signal<Boolean> s) {
            tx.emit(KayaWire.txBindDocumentDirty(id, s.id));
            return this;
        }

        /** Arms the close veto: a user close asks onCloseRequested and
         * nothing closes until the app calls closeDocument. */
        public DocumentRef interceptClose(boolean on) {
            tx.emit(KayaWire.txSetDocumentInterceptClose(id, on));
            return this;
        }

        /** Makes this document the active one, as selectDocument does. */
        public DocumentRef select() {
            tx.selectDocument(id);
            return this;
        }

        /** Fires each time the USER makes THIS document active; NOT
         * one-shot, and selectDocument never fires it. */
        public DocumentRef onSelected(Consumer<Tx> handler) {
            app.documentSelected.put(id, handler);
            return this;
        }

        /** Fires per user close while interceptClose is armed, and NOTHING
         * HAS CLOSED — answer with closeDocument to agree. */
        public DocumentRef onCloseRequested(Consumer<Tx> handler) {
            app.documentCloseRequested.put(id, handler);
            return this;
        }

        /** Fires when the user closed THIS document unarmed, and retires
         * with it; closeDocument never fires it. */
        public DocumentRef onClosed(Consumer<Tx> handler) {
            app.documentClosed.put(id, handler);
            return this;
        }

        /** Fires when the user drags THIS document to another place or
         * window. */
        public DocumentRef onMoved(DocumentMove handler) {
            app.documentMoved.put(id, handler);
            return this;
        }

        /** The document's surface id, for mountIn. */
        public long id() {
            return id;
        }
    }

    static List<Long> surfaceIds(List<?> tail, int from) {
        List<Long> ids = new ArrayList<>();
        for (int i = from; i < tail.size(); i++) {
            if (tail.get(i) instanceof Long id) {
                ids.add(id);
            }
        }
        return ids;
    }

    public static final class WindowRef {
        private final Tx tx;
        private final KayaApp app;
        private final long id;
        private Player dockPlayer;

        WindowRef(Tx tx, KayaApp app, long id) {
            this.tx = tx;
            this.app = app;
            this.id = id;
        }

        /** Takes back the session scope the window was saved under (SR9). */
        public WindowRef restore(long saved) {
            KayaRing.sessionRestore(1, saved, id);
            return this;
        }

        /** Binds the close-veto handler to THIS window (per-window —
         * handlers scope to the thing that creates them): fires per
         * chrome close while vetoClose is armed; nothing has closed —
         * answer with tx.destroyWindow to agree. */
        public WindowRef onCloseRequested(Consumer<Tx> handler) {
            app.closeRequested.put(id, handler);
            return this;
        }

        /** THIS window's DOCK, the surface under every pane and above a
         * phone's tab bar (docs/styling-pass-plan.md Y8): {@code dock} is
         * a fresh surface id and {@code body} builds the root it shows,
         * whose value comes back out. One per window. */
        public <R> R dock(long dock, java.util.function.Supplier<Built<R>> body) {
            attachDock(dock);
            Built<R> root = body.get();
            tx.mountIn(dock, root.id());
            return root.value();
        }

        /** The dock whose root is a column holding {@code body}'s widgets. */
        public void dock(long dock, java.util.function.Consumer<Widget> body) {
            attachDock(dock);
            tx.mountIn(dock, tx.column(body));
        }

        /** The player the {@code dock} declared after it shows
         * (docs/media-player-plan.md M17). */
        public WindowRef dockPlayer(Player player) {
            this.dockPlayer = java.util.Objects.requireNonNull(player, "dockPlayer");
            return this;
        }

        private void attachDock(long dock) {
            tx.emit(KayaWire.txAttachDock(id, dock));
            if (dockPlayer != null) tx.emit(KayaWire.txSetDockPlayer(dock, dockPlayer.id));
        }

        /** Binds the closed handler to THIS window: fires when the
         * non-veto auxiliary is chrome-closed (informational;
         * destroyWindow reconciles), retiring with it. */
        public WindowRef onClosed(Consumer<Tx> handler) {
            app.windowClosed.put(id, handler);
            return this;
        }

        /**
         * Binds the undone handler to THIS window: fires each time kaya
         * routes an undo here, with the group's authored label (EMPTY
         * for a typing episode) and what the core put back. NOT
         * ONE-SHOT. THE DELTA IS THE ONLY NOTIFICATION — applying an
         * inverse is a programmatic write, which the echo doctrine
         * silences.
         */
        public WindowRef onUndone(UndoHandler handler) {
            app.undone.put(id, handler);
            return this;
        }

        /**
         * The {@link #onUndone} twin. A FRONTIER typing episode redoes
         * on the platform's own stack and reports itself as an ordinary
         * edit, so it does not arrive here.
         */
        public WindowRef onRedone(UndoHandler handler) {
            app.redone.put(id, handler);
            return this;
        }

        /** The surface's title (title bar / switcher / task label). */
        public WindowRef title(String title) {
            tx.emit(KayaWire.txSetWindowTitle(id, title));
            return this;
        }

        /** The ADVISORY content-size request in DIP. */
        public WindowRef size(double width, double height) {
            tx.emit(KayaWire.txSetWindowWidth(id, width));
            tx.emit(KayaWire.txSetWindowHeight(id, height));
            return this;
        }

        /** Arms the veto class for the chrome close. */
        public WindowRef vetoClose(boolean on) {
            tx.emit(KayaWire.txSetWindowVetoClose(id, on));
            return this;
        }

        /**
         * Say this surface holds UNSAVED WORK: the backend shows its
         * platform's own affordance (docs/dirty-plan.md D2/D4). STATE,
         * NOT CHROME — the title you declared is left alone — and it
         * ARMS NOTHING: "unsaved changes, close anyway?" is
         * {@link #vetoClose} plus a dialog, yours to compose.
         */
        public WindowRef dirty(boolean on) {
            tx.emit(KayaWire.txSetWindowDirty(id, on));
            return this;
        }

        /**
         * The OPT-OUT from window memory (docs/tasks-s4-plan.md P4): a
         * desktop window reopens at the frame the previous process left
         * unless this is false. Inert on the phones.
         */
        public WindowRef rememberFrame(boolean on) {
            tx.emit(KayaWire.txSetWindowRememberFrame(id, on));
            return this;
        }

        /** Whether the window fills its screen (docs/fullscreen-plan.md); a
         * toggle writes {@code !on} from the state the app already holds. */
        public WindowRef fullscreen(boolean on) {
            tx.emit(KayaWire.txSetWindowFullscreen(id, on));
            return this;
        }

        /** Binds a handler to THIS window that fires with the new state each
         * time the USER changes it through the platform's own door; the
         * app's own write never echoes (docs/fullscreen-plan.md). NOT
         * one-shot. */
        public WindowRef onFullscreenChanged(BiConsumer<Tx, Boolean> handler) {
            app.fullscreenChanged.put(id, handler);
            return this;
        }

        /**
         * The window CONTENT INSET, in layout units — LAYOUT, not
         * appearance (docs/styling-plan.md D3). 16 unless you say
         * otherwise; 0 is full bleed. A platform's SAFE AREA is a
         * separate fact and is not removed by it. Negative is refused at
         * the root.
         */
        public WindowRef inset(double units) {
            tx.emit(KayaWire.txSetWindowInset(id, units));
            return this;
        }

        /**
         * The CEILING on how many of this window's stack entries present
         * side by side: 1 is the serial stack, 2 and 3 are columns on a
         * window wide enough, the shallowest shed first as it narrows
         * (docs/multicolumn-plan.md). The stack's order is the priority
         * order; the root refuses 0 and anything above 3.
         */
        public WindowRef panes(int ceiling) {
            tx.emit(KayaWire.txSetWindowPanes(id, ceiling));
            return this;
        }

        /** The window's ADVISORY sections hint — the width/height
         * precedent; phones ignore it by physics. */
        public WindowRef sectionsPresentation(SectionsPresentation hint) {
            tx.emit(KayaWire.txSetWindowSectionsPresentation(id, hint.wire));
            return this;
        }

        /** The app's OWN light/dark choice, applied process-wide from
         * the default window (KayaWire.APPEARANCE_SYSTEM/LIGHT/DARK,
         * docs/tasks-s2b-plan.md R1-R3). SYSTEM defers to the harness
         * knob and then the OS; LIGHT and DARK win over both. */
        public WindowRef appearance(long mode) {
            tx.emit(KayaWire.txSetWindowAppearance(id, mode));
            return this;
        }

        /** Draws the platform's "+" beside this window's documents
         * (docs/doctabs-plan.md §2); onNewDocument hears each press. */
        public WindowRef newDocument(boolean on) {
            tx.emit(KayaWire.txSetWindowNewDocument(id, on));
            return this;
        }

        /** Binds the "+" handler to THIS window. NOT one-shot. */
        public WindowRef onNewDocument(Consumer<Tx> handler) {
            app.newDocument.put(id, handler);
            return this;
        }

        /** Fires when the user closes THIS native window while a document
         * it shows arms interceptClose, with the documents it shows, and
         * NOTHING HAS CLOSED. NOT one-shot. */
        public WindowRef onDocumentsCloseRequested(BiConsumer<Tx, List<Long>> handler) {
            app.documentsCloseRequested.put(id, handler);
            return this;
        }

        /** Fires when the user moves documents out of THIS window into a
         * new native window, which kaya names; the app declares its chrome
         * and regions as it did this one's. NOT one-shot. */
        public WindowRef onDocumentsDetached(DocumentsDetach handler) {
            app.documentsDetached.put(id, handler);
            return this;
        }

        /** The window id, for mountIn. */
        public long id() {
            return id;
        }

        /**
         * A top-level menu in this window's command catalog (DESIGN.md,
         * Menus): tx.window(0).menu("File") returns the retained
         * grouping handle, whose creators append the children —
         * file.item("Save").shortcut("primary+s").onActivate(fn).
         */
        public MenuItem menu(String label) {
            MenuItem m = tx.newMenuItem(KayaWire.MENU_KIND_MENU, label, false);
            tx.emit(KayaWire.txMenubarAppend(id, m.id));
            return m;
        }

        /**
         * A BAR-LEVEL radio group. Declare only option() children and
         * chain value() AFTER them (the selected 0-based index;
         * programmatic writes are quiet).
         */
        public MenuItem radioGroup(String label) {
            MenuItem m = tx.newMenuItem(KayaWire.MENU_KIND_RADIO_GROUP, label, false);
            tx.emit(KayaWire.txMenubarAppend(id, m.id));
            return m;
        }
    }

    /**
     * A live menu item. The id alone is the item's durable name; the
     * chain methods ride the transaction that minted the value and die
     * with it, and tx.menu(item) reopens a retained handle in a later
     * transaction (append-at-any-time; nothing is removed in v1).
     */
    public static final class MenuItem {
        final long id;
        final Tx tx;
        final KayaApp app;
        // A context-anchored chain: a shortcut needs a window catalog
        // as its native dispatch home, so shortcut() throws here at
        // record time — the root remains the floor beneath.
        final boolean ctx;

        MenuItem(long id, Tx tx, KayaApp app, boolean ctx) {
            this.id = id;
            this.tx = tx;
            this.app = app;
            this.ctx = ctx;
        }

        Tx chain() {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                        "kaya: menu chain outside its transaction — reopen the"
                                + " retained handle with tx.menu inside a live transaction");
            }
            return tx;
        }

        MenuItem child(int kind, String label) {
            MenuItem c = chain().newMenuItem(kind, label, ctx);
            tx.emit(KayaWire.txMenuItemAppend(id, c.id));
            return c;
        }

        /** Appends an action — a leaf command firing exactly one
         * menu_activated occurrence for a click OR its shortcut. */
        public MenuItem item(String label) {
            return child(KayaWire.MENU_KIND_ACTION, label);
        }

        /** Appends a stateful leaf reusing the Checkbox contract: user
         * flips emit menu_toggled (chain onToggle); programmatic
         * checked writes are quiet. */
        public MenuItem toggle(String label) {
            return child(KayaWire.MENU_KIND_TOGGLE, label);
        }

        /** Appends a NESTED menu — grouping, never navigation. One
         * nested grouping level is the cap (root-checked). */
        public MenuItem menu(String label) {
            return child(KayaWire.MENU_KIND_MENU, label);
        }

        /** Appends a NESTED radio group — the Choice contract inline,
         * with the platform's checkmark idiom. Only option children. */
        public MenuItem radioGroup(String label) {
            return child(KayaWire.MENU_KIND_RADIO_GROUP, label);
        }

        /** Appends one labeled option (radio groups only — root
         * checked), in declaration order: the order IS the index
         * vocabulary the group's value selects over. */
        public MenuItem option(String label) {
            return child(KayaWire.MENU_KIND_RADIO_OPTION, label);
        }

        /** Appends native grouping chrome: no label, no props, no
         * handle kept. */
        public void separator() {
            child(KayaWire.MENU_KIND_SEPARATOR, null);
        }

        /** Renames the item to constant text. Label writes never emit
         * anything. */
        public MenuItem label(String text) {
            chain().emit(KayaWire.txSetMenuLabel(id, text));
            return this;
        }

        public MenuItem label(Signal<String> s) {
            chain().emit(KayaWire.txBindMenuLabel(id, s.id));
            return this;
        }

        /** Whether the item is enabled (default true). Enablement
         * writes never emit anything; disabling a grouping node
         * disables its subtree (the inherited-disabled contract). */
        public MenuItem enabled(boolean on) {
            chain().emit(KayaWire.txSetMenuEnabled(id, on));
            return this;
        }

        public MenuItem enabled(Signal<Boolean> s) {
            chain().emit(KayaWire.txBindMenuEnabled(id, s.id));
            return this;
        }

        /** A toggle's state (toggle items only — root-checked): the
         * Checkbox contract. The programmatic write is configuration —
         * QUIET, no menu_toggled echo (the echo doctrine). */
        public MenuItem checked(boolean on) {
            chain().emit(KayaWire.txSetMenuChecked(id, on));
            return this;
        }

        /** Binds a toggle's state to a Bool signal, both ways. */
        public MenuItem checked(Signal<Boolean> s) {
            chain().emit(KayaWire.txBindMenuChecked(id, s.id));
            return this;
        }

        /** A radio group's selected option index (radio groups only —
         * root-checked): the Choice contract. QUIET, like checked. */
        public MenuItem value(int index) {
            chain().emit(KayaWire.txSetMenuValue(id, index));
            return this;
        }

        /** Binds a radio group's selected index to a float signal,
         * both ways. */
        public MenuItem value(Signal<Double> s) {
            chain().emit(KayaWire.txBindMenuValue(id, s.id));
            return this;
        }

        /** The item's icon (the blob channel): used by phone
         * promotion, ignored where native menu dress has no icons.
         * Const-only. */
        public MenuItem icon(byte[] data) {
            chain().emit(KayaWire.txSetMenuIcon(id, KayaRing.blobRegister(data)));
            return this;
        }

        /** The item's SEMANTIC ICON ({@link Symbol}): the closed concept
         * vocabulary each backend maps to its own platform's symbol set.
         * Beside {@link #icon(byte[])}, not instead of it — app-specific
         * art still rides the blob. Const-only. */
        public MenuItem symbol(Symbol symbol) {
            chain().emit(KayaWire.txSetMenuSymbol(id, symbol.wire));
            return this;
        }

        /** Make this context action a swipe on its row: at most one item per
         * edge takes the full swipe. Where a platform has no row swipe the
         * action stays in the context menu, which it always is
         * (docs/swipe-actions-plan.md R1-R3). Context actions only. */
        public MenuItem swipe(Swipe swipe) {
            chain().emit(KayaWire.txSetMenuSwipe(id, swipe.wire));
            return this;
        }

        /** Puts this top-level window menu's items on the bar above a
         * software keyboard while a textarea is edited; inert where there
         * is no software keyboard (docs/phone-format-plan.md §2). Top-level
         * window menus only (root-checked). Const-only. */
        public MenuItem keyboardBar(boolean on) {
            chain().emit(KayaWire.txSetMenuKeyboardBar(id, on));
            return this;
        }

        /** The phone-bar promotion hint (actions only — root-checked).
         * Flipping it recomputes the promoted set deterministically;
         * INERT on desktops — not a toolbar grammar. Const-only. */
        public MenuItem primary(boolean on) {
            chain().emit(KayaWire.txSetMenuPrimary(id, on));
            return this;
        }

        /** Declares this action a standard command (actions only —
         * root-checked). PLACEMENT is each host's business. One item per
         * role, and a role never invents a chord — spell shortcut() too
         * if the app wants one. Const-only. */
        public MenuItem role(String name) {
            if (ctx) {
                throw new IllegalStateException(
                        "kaya: a context item takes no role — a role names a"
                                + " standard command in the window catalog");
            }
            chain().emit(KayaWire.txSetMenuRole(id, name));
            return this;
        }

        /** The shortcut of any LEAF command — an action, a toggle, or
         * one option of a group (window-anchored only). Canonicalized by
         * KayaWire.canonicalizeShortcut; it fires the SAME occurrence a
         * click does. Const-only. */
        public MenuItem shortcut(String spelling) {
            if (ctx) {
                throw new IllegalStateException(
                        "kaya: a context item takes no shortcut — a shortcut needs"
                                + " a window catalog as its native dispatch home");
            }
            chain().emit(KayaWire.txSetMenuShortcut(id, spelling));
            return this;
        }

        /** Binds this action's handler; a click and its shortcut are ONE
         * occurrence, so it covers both. */
        public MenuItem onActivate(Consumer<Tx> fn) {
            chain();
            app.menuActivated.put(id, fn);
            return this;
        }

        /** The template-node flavor: an item attached to a stamped copy
         * reports the copy's key path, outermost first. */
        public MenuItem onActivateNode(BiConsumer<Tx, List<Object>> fn) {
            chain();
            app.menuActivatedNode.put(id, fn);
            return this;
        }

        /** Binds a toggle's handler: each USER flip's new state.
         * Programmatic checked writes are quiet, so a handler's own
         * writes cannot loop back at it. */
        public MenuItem onToggle(BiConsumer<Tx, Boolean> fn) {
            chain();
            app.menuToggled.put(id, fn);
            return this;
        }

        /** The template-node flavor: the copy's keys, then the state. */
        public MenuItem onToggleNode(ToggleHandler fn) {
            chain();
            app.menuToggledNode.put(id, fn);
            return this;
        }

        /** Binds a radio group's handler (registered on the GROUP):
         * each USER pick's new 0-based option index. Programmatic
         * value writes are quiet. */
        public MenuItem onSelect(BiConsumer<Tx, Integer> fn) {
            chain();
            app.menuSelected.put(id, fn);
            return this;
        }

        /** The template-node flavor: the copy's keys, then the index. */
        public MenuItem onSelectNode(MenuSelectHandler fn) {
            chain();
            app.menuSelectedNode.put(id, fn);
            return this;
        }
    }

    /**
     * A live widget's context anchor (tx.contextMenu): the same item
     * vocabulary as the bar, scoped to a NOUN — each creator attaches
     * another root. No shortcuts here (record-time checked; the
     * editable text controls reject attachment at the root).
     */
    public static final class ContextRef {
        private final Tx tx;
        private final long widget;

        ContextRef(Tx tx, long widget) {
            this.tx = tx;
            this.widget = widget;
        }

        MenuItem root(int kind, String label) {
            MenuItem m = tx.newMenuItem(kind, label, true);
            tx.emit(KayaWire.txContextAttach(widget, m.id));
            return m;
        }

        /** Attaches an action root; chain onActivate beside it. */
        public MenuItem item(String label) {
            return root(KayaWire.MENU_KIND_ACTION, label);
        }

        /** Attaches a toggle root; chain onToggle beside it. */
        public MenuItem toggle(String label) {
            return root(KayaWire.MENU_KIND_TOGGLE, label);
        }

        /** Attaches a grouping root (one nested grouping level — the
         * context depth cap is root-checked). */
        public MenuItem menu(String label) {
            return root(KayaWire.MENU_KIND_MENU, label);
        }

        /** Attaches a radio-group root; declare only option children. */
        public MenuItem radioGroup(String label) {
            return root(KayaWire.MENU_KIND_RADIO_GROUP, label);
        }

        public void separator() {
            root(KayaWire.MENU_KIND_SEPARATOR, null);
        }
    }

    /**
     * A context catalog built UNANCHORED (tx.contextCatalog) for a
     * template node: menu items are live and shared across stamped
     * copies, so the catalog is built in the live zone and
     * Tpl.contextMenu attaches it inside the template. An item takes
     * exactly one anchor — a second attach throws.
     */
    public static final class ContextCatalog {
        private final Tx tx;
        final List<Long> roots = new ArrayList<>();
        boolean attached;

        ContextCatalog(Tx tx) {
            this.tx = tx;
        }

        MenuItem root(int kind, String label) {
            MenuItem m = tx.newMenuItem(kind, label, true);
            roots.add(m.id);
            return m;
        }

        /** Collects an action root; chain onActivateNode beside it. */
        public MenuItem item(String label) {
            return root(KayaWire.MENU_KIND_ACTION, label);
        }

        /** Collects a toggle root; chain onToggleNode beside it. */
        public MenuItem toggle(String label) {
            return root(KayaWire.MENU_KIND_TOGGLE, label);
        }

        public MenuItem menu(String label) {
            return root(KayaWire.MENU_KIND_MENU, label);
        }

        /** Collects a radio-group root; chain onSelectNode. */
        public MenuItem radioGroup(String label) {
            return root(KayaWire.MENU_KIND_RADIO_GROUP, label);
        }

        public void separator() {
            root(KayaWire.MENU_KIND_SEPARATOR, null);
        }
    }

    /** Chains navigation-entry props, the construction-sugar tier:
     * tx.pushEntry(7).title("detail").interceptBack(true). */
    public static final class EntryRef {
        private final Tx tx;
        private final KayaApp app;
        private final long id;

        EntryRef(Tx tx, KayaApp app, long id) {
            this.tx = tx;
            this.app = app;
            this.id = id;
        }

        /** The entry's title — the back affordance's label source. */
        public EntryRef title(String title) {
            tx.emit(KayaWire.txSetEntryTitle(id, title));
            return this;
        }

        /** Arms the close-veto class transplanted to POP: back emits
         * back_requested and nothing pops until popEntry agrees. */
        public EntryRef interceptBack(boolean on) {
            tx.emit(KayaWire.txSetEntryInterceptBack(id, on));
            return this;
        }

        /** Binds the popped handler to THIS entry (per-entry, the
         * request-bound alert precedent — no id inspection anywhere):
         * fires when the user's back affordance pops it natively
         * (post-fact; a programmatic popEntry does not fire it — its
         * caller already knows), retiring with the one pop. */
        public EntryRef onPopped(Consumer<Tx> handler) {
            app.entryPopped.put(id, handler);
            return this;
        }

        /** Binds the back-veto handler to THIS entry: fires per back
         * request while interceptBack is armed — nothing has popped;
         * answer with tx.popEntry to agree. */
        public EntryRef onBackRequested(Consumer<Tx> handler) {
            app.backRequested.put(id, handler);
            return this;
        }

        /** The entry's surface id, for mountIn. */
        public long id() {
            return id;
        }
    }

    /** Chains sheet props, the construction-sugar tier
     * (docs/sheet-plan.md): tx.presentSheet(11).title("new task"). */
    public static final class SheetRef {
        private final Tx tx;
        private final KayaApp app;
        private final long id;

        SheetRef(Tx tx, KayaApp app, long id) {
            this.tx = tx;
            this.app = app;
            this.id = id;
        }

        /** The sheet's accessible name, drawn where the platform draws
         * a header. */
        public SheetRef title(String title) {
            tx.emit(KayaWire.txSetSheetTitle(id, title));
            return this;
        }

        /** Arms the dismiss veto: the cancel path emits
         * dismiss_requested and nothing goes until dismissSheet agrees. */
        public SheetRef interceptDismiss(boolean on) {
            tx.emit(KayaWire.txSetSheetInterceptDismiss(id, on));
            return this;
        }

        /** The height the phones open it at; the desktops ignore it. */
        public SheetRef detent(Detent detent) {
            tx.emit(KayaWire.txSetSheetDetent(id, detent.wire));
            return this;
        }

        /** Binds the dismissed handler to THIS sheet: fires when the
         * user's cancel path closes it natively (post-fact; a
         * programmatic dismissSheet does not fire it), retiring with the
         * one dismissal. */
        public SheetRef onDismissed(Consumer<Tx> handler) {
            app.sheetDismissed.put(id, handler);
            return this;
        }

        /** Binds the dismiss-veto handler to THIS sheet: fires per cancel
         * while interceptDismiss is armed — nothing has gone; answer
         * with tx.dismissSheet to agree. */
        public SheetRef onDismissRequested(Consumer<Tx> handler) {
            app.dismissRequested.put(id, handler);
            return this;
        }

        /** The sheet's surface id, for mountIn. */
        public long id() {
            return id;
        }
    }

    /** Chains section props, the construction-sugar tier:
     * tx.addSection(7).title("Feed").onSelected(tx -> …). */
    public static final class SectionRef {
        private final Tx tx;
        private final KayaApp app;
        private final long id;

        SectionRef(Tx tx, KayaApp app, long id) {
            this.tx = tx;
            this.app = app;
            this.id = id;
        }

        /** The switcher item's label — the tab title everywhere. */
        public SectionRef title(String title) {
            tx.emit(KayaWire.txSetSectionTitle(id, title));
            return this;
        }

        /** The switcher item's SEMANTIC ICON ({@link Symbol}): a
         * concept each backend draws in its own symbol set. */
        public SectionRef symbol(Symbol symbol) {
            tx.emit(KayaWire.txSetSectionSymbol(id, symbol.wire));
            return this;
        }

        /** The COUNT on the switcher item (docs/tasks-s2-plan.md T2):
         * the platforms draw it where they draw a badge, GTK as a pill
         * on the row. Zero clears. */
        public SectionRef badge(double count) {
            tx.emit(KayaWire.txSetSectionBadge(id, count));
            return this;
        }

        /** The count from a signal, so a changing total moves the badge
         * without a rebuild. */
        public SectionRef badge(Signal<Double> s) {
            tx.emit(KayaWire.txBindSectionBadge(id, s.id));
            return this;
        }

        /** Binds the selected handler to THIS section (per-section):
         * fires each time the USER switches to it through the
         * platform's switcher — post-fact and NOT one-shot. A
         * programmatic selectSection does not fire it (the echo
         * doctrine). */
        public SectionRef onSelected(Consumer<Tx> handler) {
            app.sectionSelected.put(id, handler);
            return this;
        }

        /** The section's surface id, for mountIn. */
        public long id() {
            return id;
        }
    }

    /**
     * The header bar's sort indicator (docs/tables-plan.md): which
     * column shows it, in which direction — the GUEST's declaration,
     * re-sent with the new state after it handles a sort request. The
     * platform never sorts; a header click only asks.
     */
    public static final class Sort {
        final int sorted;
        final int direction;

        private Sort(int sorted, int direction) {
            this.sorted = sorted;
            this.direction = direction;
        }

        /** The no-indicator bar. */
        public static Sort none() {
            return new Sort(0xFFFFFFFF, 0);
        }

        /** Ascending on {@code column} (0-based, declared order). */
        public static Sort asc(int column) {
            return new Sort(column, 0);
        }

        /** Descending on {@code column}. */
        public static Sort desc(int column) {
            return new Sort(column, 1);
        }
    }

    /**
     * A canvas's coordinate system AND its natural size in
     * device-independent points (docs/canvas-plan.md §3.2). The op stream
     * is written in these units on every platform and in every language,
     * so a scene can freeze it.
     */
    public static final class Viewbox {
        final double w;
        final double h;

        public Viewbox(double w, double h) {
            this.w = w;
            this.h = h;
        }

        /** Readable because a {@code redraw} handler draws in FRACTIONS
         * of the box it was handed (docs/canvas-plan.md §3.2.1). */
        public double w() {
            return w;
        }

        public double h() {
            return h;
        }
    }

    /**
     * The paint ROLE an op names. Never RGB: the roles resolve in the
     * core per appearance (docs/canvas-plan.md §3.4).
     */
    public enum Paint {
        /** The line. */
        SERIES(KayaWire.PAINT_SERIES),
        /** The area under it. */
        SERIES_FILL(KayaWire.PAINT_SERIES_FILL),
        /** Gridlines. */
        GRID(KayaWire.PAINT_GRID),
        /** Axis lines and tick labels. */
        AXIS(KayaWire.PAINT_AXIS),
        /** The plot background. */
        GROUND(KayaWire.PAINT_GROUND),
        /** A series in the day's direction and the area under it (docs/looks-plan.md §3.3). */
        UP(KayaWire.PAINT_UP),
        DOWN(KayaWire.PAINT_DOWN),
        UP_FILL(KayaWire.PAINT_UP_FILL),
        DOWN_FILL(KayaWire.PAINT_DOWN_FILL);

        final long wire;

        Paint(int wire) {
            this.wire = wire;
        }
    }

    /** Which way a fill resolves its own crossings. */
    public enum FillRule {
        NONZERO(KayaWire.FILL_RULE_NONZERO),
        EVEN_ODD(KayaWire.FILL_RULE_EVEN_ODD);

        final long wire;

        FillRule(int wire) {
            this.wire = wire;
        }
    }

    /** SVG's text-anchor: which end of the run sits at the anchor point. */
    public enum TextAlign {
        START(KayaWire.TEXT_ALIGN_START),
        MIDDLE(KayaWire.TEXT_ALIGN_MIDDLE),
        END(KayaWire.TEXT_ALIGN_END);

        final long wire;

        TextAlign(int wire) {
            this.wire = wire;
        }
    }

    /**
     * SVG's dominant-baseline: which horizontal line of the run sits at
     * the anchor point.
     */
    public enum TextBaseline {
        ALPHABETIC(KayaWire.TEXT_BASELINE_ALPHABETIC),
        MIDDLE(KayaWire.TEXT_BASELINE_MIDDLE),
        TOP(KayaWire.TEXT_BASELINE_TOP),
        BOTTOM(KayaWire.TEXT_BASELINE_BOTTOM);

        final long wire;

        TextBaseline(int wire) {
            this.wire = wire;
        }
    }

    /**
     * The drawing scope's recorder. The calls read as immediate-mode
     * drawing; they are recorded, and ONE record is submitted when the
     * scope closes — the For template trace's fiction with a drawing
     * scope instead of a loop (docs/canvas-plan.md §2.1).
     */
    public static final class Draw {
        final List<Object> ops = new ArrayList<>();
        private final Viewbox viewbox;

        Draw(Viewbox viewbox) {
            this.viewbox = viewbox;
        }

        /**
         * The box this drawing is written in, so a chart can compute its
         * own extents without the app carrying the numbers twice.
         */
        public Viewbox viewbox() {
            return viewbox;
        }

        private Draw op(long code, Object... operands) {
            ops.add(code);
            for (Object operand : operands) {
                ops.add(operand);
            }
            return this;
        }

        /** Start a subpath at (x, y). */
        public Draw moveTo(double x, double y) {
            return op(KayaWire.DRAW_OP_MOVE_TO, x, y);
        }

        /** Extend the current subpath to (x, y). */
        public Draw lineTo(double x, double y) {
            return op(KayaWire.DRAW_OP_LINE_TO, x, y);
        }

        /** Close the current subpath. */
        public Draw close() {
            return op(KayaWire.DRAW_OP_CLOSE);
        }

        /**
         * moveTo the first point and lineTo the rest — the chart's own
         * shape, spelled once.
         */
        public Draw polyline(double[][] points) {
            for (int i = 0; i < points.length; i++) {
                if (i == 0) {
                    moveTo(points[i][0], points[i][1]);
                } else {
                    lineTo(points[i][0], points[i][1]);
                }
            }
            return this;
        }

        /**
         * Stroke the built path and clear it. {@code width} is in
         * device-independent points and does NOT carry the viewbox
         * stretch, so a 1pt gridline is 1pt at every canvas size
         * (docs/canvas-plan.md §3.2).
         */
        public Draw stroke(Paint paint, double width) {
            return op(KayaWire.DRAW_OP_STROKE, paint.wire, width);
        }

        /** Fill the built path and clear it. */
        public Draw fill(Paint paint, FillRule rule) {
            return op(KayaWire.DRAW_OP_FILL, paint.wire, rule.wire);
        }

        /**
         * Select the face for subsequent text ops. {@code asset} is an
         * ordinary asset name; {@code ""} is kaya's own embedded default
         * face, which is why a canvas can always draw text (§4.2).
         * {@code size} is in device-independent points.
         */
        public Draw font(String asset, double size, long weight) {
            return op(KayaWire.DRAW_OP_FONT, asset, size, weight);
        }

        /**
         * Draw ONE LINE with its anchor at (x, y). A line break in
         * {@code s} is refused by the core (docs/canvas-plan.md §3.3).
         */
        public Draw text(double x, double y, String s, Paint paint,
                TextAlign align, TextBaseline baseline) {
            return op(KayaWire.DRAW_OP_TEXT, x, y, paint.wire, align.wire,
                baseline.wire, s);
        }

        /** Draw a core-held image (a reader's frame or a loaded image)
         * into the box at (x, y), {@code w} by {@code h}, in the viewbox. */
        public Draw image(Image image, double x, double y, double w, double h) {
            return op(KayaWire.DRAW_OP_IMAGE, image.id(), x, y, w, h);
        }
    }

    /**
     * A just-built container: the handle and what its body answered
     * (DESIGN.md, Binding conventions — the chain family's ref). Java
     * needs no into_parts: nothing is consumed, so {@code id()} and
     * {@code value()} both read the same ref.
     */
    public static final class Built<R> {
        private final Widget widget;
        private final R out;

        Built(Widget widget, R out) {
            this.widget = widget;
            this.out = out;
        }

        /** The container itself — chain construction props on it. */
        public Widget id() {
            return widget;
        }

        /** What the body answered. */
        public R value() {
            return out;
        }
    }

    public static final class Widget {
        final long id;
        final Tx tx;

        Widget(long id, Tx tx) {
            this.id = id;
            this.tx = tx;
        }

        /**
         * Weight this widget within its row/column at construction.
         * EVERY CHAIN METHOD BELOW SHARES THE DISCIPLINE: it appends to
         * the transaction that minted the widget, so it belongs in the
         * build body and fails loudly on a Widget that outlived it. Use
         * the Tx.set* verb for a dynamic change.
         */
        public Widget grow(double weight) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: grow on a widget outside its build transaction"
                    + " — use Tx.setGrow inside a live transaction");
            }
            tx.setGrow(this, weight);
            return this;
        }

        /**
         * Span this widget across its container's cross axis at
         * construction, or opt it out (docs/layout-knobs-plan.md §1).
         * Same discipline as {@link #grow}.
         */
        public Widget fill(boolean on) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: fill on a widget outside its build transaction"
                    + " — use Tx.setFill inside a live transaction");
            }
            tx.setFill(this, on);
            return this;
        }

        /**
         * THE GRID THAT FITS (docs/layout-knobs-plan.md §3): give this
         * grid as many columns as fit its width at {@code minWidth} DIP
         * each, sharing the extra. An explicit {@link #columnsWhen}
         * still wins while its class holds. Same discipline as
         * {@link #grow}.
         */
        public Widget columnsAuto(double minWidth) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: columnsAuto on a widget outside its build transaction"
                    + " — use Tx.setColumnsAuto inside a live transaction");
            }
            tx.setColumnsAuto(this, minWidth);
            return this;
        }

        /**
         * A ROW THAT FLOWS (docs/layout-knobs-plan.md §2): this row's
         * children keep their natural size and move onto the next line
         * when it runs out of width, leading-aligned, the row's spacing
         * on both axes. No child of a wrapping row may grow. Same
         * discipline as {@link #grow}.
         */
        public Widget wrap(boolean on) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: wrap on a widget outside its build transaction"
                    + " — use Tx.setWrap inside a live transaction");
            }
            tx.setWrap(this, on);
            return this;
        }

        /**
         * Stack this container's children vertically while the window's
         * SIZE CLASS is {@code when}, reverting on leaving it — one
         * core-evaluated breakpoint (docs/adaptive-layout-plan.md D3).
         * LIVE ZONE ONLY: a breakpoint's setters name live widgets, and
         * the template zone has no spelling for it.
         */
        public Widget stackWhen(SizeClass when) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: stackWhen on a widget outside its build transaction"
                    + " — a breakpoint is declared where the container is built");
            }
            tx.stackWhen(id, when);
            return this;
        }

        /**
         * Lay this grid out in {@code columns} columns while the
         * window's SIZE CLASS is {@code when}, restoring the authored
         * count on leaving it (docs/adaptive-layout-plan.md D6.2). LIVE
         * ZONE ONLY, like {@link #stackWhen}.
         */
        public Widget columnsWhen(SizeClass when, int columns) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: columnsWhen on a widget outside its build transaction"
                    + " — a breakpoint is declared where the grid is built");
            }
            tx.columnsWhen(id, when, columns);
            return this;
        }

        /** This container's inter-child gap at construction:
         * tx.column(() -> {...}).spacing(12). */
        public Widget spacing(double gap) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: spacing on a widget outside its build transaction"
                    + " — use Tx.setSpacing inside a live transaction");
            }
            tx.setSpacing(this, gap);
            return this;
        }

        /** This container's own padding at construction:
         * tx.row(() -> {...}).inset(8) — the window inset one level
         * down, so a full-bleed window can still hold an inset row. */
        public Widget inset(double pad) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: inset on a widget outside its build transaction"
                    + " — use Tx.setInset inside a live transaction");
            }
            tx.setInset(this, pad);
            return this;
        }

        /** The inset pair: the top and bottom, then the leading and
         * trailing sides, CSS padding's two-value form
         * (docs/styling-plan.md D3). */
        public Widget inset(double vertical, double horizontal) {
            inset(vertical);
            tx.emit(KayaWire.txSetInsetX(id, horizontal));
            return this;
        }

        /** This container's cross-axis child placement at construction:
         * tx.row(() -> {...}).align(Align.BASELINE). */
        public Widget align(Align align) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: align on a widget outside its build transaction"
                    + " — use Tx.setAlign inside a live transaction");
            }
            tx.setAlign(this, align);
            return this;
        }

        /** This textarea is one line tall at rest and grows with its text to
         * {@code lines} lines, then scrolls (docs/grow-lines-plan.md). */
        public Widget maxLines(int lines) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: maxLines on a widget outside its build transaction"
                    + " — use Tx.setMaxLines inside a live transaction");
            }
            tx.setMaxLines(this, lines);
            return this;
        }

        private void inBuild(String what) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: " + what + " on a widget outside its build transaction"
                    + " — use the Tx setter inside a live transaction");
            }
        }

        /** This textarea numbers its lines in a gutter (Tx.setLineNumbers). */
        public Widget lineNumbers(boolean on) {
            inBuild("lineNumbers");
            tx.setLineNumbers(this, on);
            return this;
        }

        /** This text kind in the platform's monospaced face (Tx.setMonospaced). */
        public Widget monospaced(boolean on) {
            inBuild("monospaced");
            tx.setMonospaced(this, on);
            return this;
        }

        /** This text kind in an installed family (Tx.setFamily). */
        public Widget family(String name) {
            inBuild("family");
            tx.setFamily(this, name);
            return this;
        }

        /** This text kind at a multiple of the platform's size (Tx.setTextScale). */
        public Widget textScale(double scale) {
            inBuild("textScale");
            tx.setTextScale(this, scale);
            return this;
        }

        /** This text kind at a face weight (Tx.setFontWeight). */
        public Widget fontWeight(int weight) {
            inBuild("fontWeight");
            tx.setFontWeight(this, weight);
            return this;
        }

        /** This text kind slanted (Tx.setFontItalic). */
        public Widget fontItalic(boolean on) {
            inBuild("fontItalic");
            tx.setFontItalic(this, on);
            return this;
        }

        /** This text kind at a face width (Tx.setFontWidth). */
        public Widget fontWidth(int width) {
            inBuild("fontWidth");
            tx.setFontWidth(this, width);
            return this;
        }

        /** This scroll keeps its end in view while its content grows, until
         * the user scrolls away (docs/follow-end-plan.md):
         * tx.scroll(s -> {...}).followsEnd(). */
        public Widget followsEnd() {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: followsEnd on a widget outside its build transaction"
                    + " — use Tx.setFollowsEnd inside a live transaction");
            }
            tx.setFollowsEnd(this, true);
            return this;
        }

        /** This container's arrangement axis, or the direction this scroll
         * scrolls (vertical unless set; docs/hscroll-plan.md):
         * tx.scroll(s -> {...}).axis(Axis.HORIZONTAL). */
        public Widget axis(Axis axis) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: axis on a widget outside its build transaction"
                    + " — use Tx.setAxis inside a live transaction");
            }
            tx.setAxis(this, axis);
            return this;
        }

        /** This image's bound in points at construction: the picture scales
         * down to fit, its shape kept, never up (docs/photo-attach-plan.md §2). */
        public Widget maxWidth(double points) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: maxWidth on a widget outside its build transaction"
                    + " — use Tx.setMaxWidth inside a live transaction");
            }
            tx.setMaxWidth(this, points);
            return this;
        }

        public Widget maxHeight(double points) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: maxHeight on a widget outside its build transaction"
                    + " — use Tx.setMaxHeight inside a live transaction");
            }
            tx.setMaxHeight(this, points);
            return this;
        }

        /** This container filled with a platform tint at construction:
         * tx.row(() -> {...}).filled(Tint.ACCENT). */
        public Widget filled(Tint tint) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: filled on a widget outside its build transaction"
                    + " — use Tx.setFilled inside a live transaction");
            }
            tx.setFilled(this, tint);
            return this;
        }

        /**
         * This widget's SEMANTIC EMPHASIS at construction:
         * tx.button("Delete").role(Role.DESTRUCTIVE). What the widget
         * MEANS, never how it looks; the root refuses a role on a kind
         * it does not fit, at declare time.
         */
        public Widget role(Role role) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: role on a widget outside its build transaction"
                    + " — use Tx.setRole inside a live transaction");
            }
            tx.setRole(this, role);
            return this;
        }

        /** This button draws the platform's glyph for {@code symbol} in
         * place of its title, which stays its accessible name
         * (docs/composer-plan.md §2). */
        public Widget titled() {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: titled on a widget outside its build transaction"
                    + " — use Tx.setTitled inside a live transaction");
            }
            tx.setTitled(this, true);
            return this;
        }

        /** This button draws the platform's glyph for {@code symbol}; with
         * {@link #titled} beside its title (docs/composer-plan.md §2). */
        public Widget symbol(Symbol symbol) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: symbol on a widget outside its build transaction"
                    + " — use Tx.setSymbol inside a live transaction");
            }
            tx.setSymbol(this, symbol);
            return this;
        }

        /** This widget's accessibility identifier at construction:
         * tx.entry().a11yId("name"). */
        public Widget a11yId(String id) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: a11yId on a widget outside its build transaction"
                    + " — use Tx.setA11yId inside a live transaction");
            }
            tx.setA11yId(this, id);
            return this;
        }

        private Tx building(String what) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: " + what + " on a widget outside its build transaction"
                    + " — use Tx.set" + Character.toUpperCase(what.charAt(0)) + what.substring(1)
                    + " inside a live transaction");
            }
            return tx;
        }

        /** This container filled with the app's own colour, kaya choosing the
         * text colour on it (Tx#setFilledColor; docs/looks-plan.md §3.2), chained. */
        public Widget filledColor(Color color) {
            building("filledColor").setFilledColor(this, color);
            return this;
        }

        public Widget filledColor(Signal<Color> s) {
            building("filledColor").setFilledColor(this, s);
            return this;
        }

        /** This container's gradient ground (Tx#setGroundGradient), chained. */
        public Widget groundGradient(Color color) {
            building("groundGradient").setGroundGradient(this, color);
            return this;
        }

        public Widget groundGradient(Signal<Color> s) {
            building("groundGradient").setGroundGradient(this, s);
            return this;
        }

        /** This container's image ground (Tx#setGroundImage), chained. */
        public Widget groundImage(byte[] bytes) {
            building("groundImage").setGroundImage(this, bytes);
            return this;
        }

        public Widget groundImage(Signal<byte[]> s) {
            building("groundImage").setGroundImage(this, s);
            return this;
        }

        /** This image's clip (Tx#setShape), chained. */
        public Widget shape(Shape shape) {
            building("shape").setShape(this, shape);
            return this;
        }

        /** This overlay's place in its layers container's box (Tx#setPlace), chained. */
        public Widget place(Place place) {
            building("place").setPlace(this, place);
            return this;
        }

        /** This label's standalone tint (Tx#setTint), chained. */
        public Widget tint(Tint tint) {
            building("tint").setTint(this, tint);
            return this;
        }

        public Widget tint(Signal<Tint> s) {
            building("tint").setTint(this, s);
            return this;
        }

        /** This activatable container's selected surface (Tx#setSelected), chained. */
        public Widget selected(boolean on) {
            building("selected").setSelected(this, on);
            return this;
        }

        public Widget selected(Signal<Boolean> s) {
            building("selected").setSelected(this, s);
            return this;
        }

        /** This widget off the screen and out of the layout (Tx#setHidden), chained. */
        public Widget hidden(boolean on) {
            building("hidden").setHidden(this, on);
            return this;
        }

        public Widget hidden(Signal<Boolean> s) {
            building("hidden").setHidden(this, s);
            return this;
        }

        /** This row or column takes a click as a whole (Tx#onActivate), chained. */
        public Widget onActivate(Consumer<Tx> handler) {
            building("onActivate").onActivate(this, handler);
            return this;
        }

        /** The user picked this row or column (Tx#onSelect), chained. */
        public Widget onSelect(Consumer<Tx> handler) {
            building("onSelect").onSelect(this, handler);
            return this;
        }

        /** This widget carries attribute runs: Tx.setDocument,
         * Tx.applyEdit, KayaApp.onEdit (docs/rich-text-plan.md R1) — a
         * textarea edits them, a LABEL draws them read-only over the
         * role's own font (docs/rich-text-plan.md R8, §15). Same
         * discipline as {@link #grow}. */
        public Widget rich() {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: rich on a widget outside its build transaction"
                    + " — declare it where the textarea is made");
            }
            tx.mirrorRich(id);
            tx.emit(KayaWire.txSetRich(id, true));
            return this;
        }

        /** This textarea SUBMITS on Return, Shift+Return inserts the
         * newline, and the phone keyboard's key says Send
         * (docs/submit-plan.md S2). Same discipline as {@link #rich}. */
        public Widget submits() {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: submits on a widget outside its build transaction"
                    + " — declare it where the textarea is made");
            }
            tx.emit(KayaWire.txSetSubmits(id, true));
            return this;
        }

        /** The app owns this textarea's history: the platform's own undo
         * stack is off on it and Edit>Undo reaches the app's Undo item
         * (docs/rich-text-plan.md R6, §14). Same discipline as
         * {@link #rich}. */
        public Widget ownUndo() {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: ownUndo on a widget outside its build transaction"
                    + " — declare it where the textarea is made");
            }
            tx.emit(KayaWire.txSetOwnUndo(id, true));
            return this;
        }

        /** This widget's accessibility hint at construction. */
        public Widget a11yHint(String hint) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: a11yHint on a widget outside its build transaction"
                    + " — use Tx.setA11yHint inside a live transaction");
            }
            tx.setA11yHint(this, hint);
            return this;
        }

        /** Declare what this widget takes from a paste — the closed
         * kinds by name ("text", "html", "image", "files") plus any
         * custom format ids. ONE DECLARATION, THREE JOBS: Paste's
         * enablement while this widget is focused, the filter on what
         * reaches the paste hook, and on Android the native registration
         * itself. A widget that declares nothing keeps the platform's
         * own insertion, reported through the ordinary change path. */
        public Widget accepts(String... kinds) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: accepts on a widget outside its build transaction"
                    + " — use Tx.setAccepts inside a live transaction");
            }
            tx.setAccepts(this, kinds);
            return this;
        }

        public Widget a11yLabel(String label) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: a11yLabel on a widget outside its build transaction"
                    + " — use Tx.setA11yLabel inside a live transaction");
            }
            tx.setA11yLabel(this, label);
            return this;
        }

        /** The signal-sourced chained forms (Tx.setA11yId and friends). */
        public Widget a11yId(Signal<String> s) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: a11yId on a widget outside its build transaction"
                    + " — use Tx.setA11yId inside a live transaction");
            }
            tx.setA11yId(this, s);
            return this;
        }

        public Widget a11yLabel(Signal<String> s) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: a11yLabel on a widget outside its build transaction"
                    + " — use Tx.setA11yLabel inside a live transaction");
            }
            tx.setA11yLabel(this, s);
            return this;
        }

        public Widget help(String text) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: help on a widget outside its build transaction"
                    + " — use Tx.setHelp inside a live transaction");
            }
            tx.setHelp(this, text);
            return this;
        }

        public Widget help(Signal<String> s) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: help on a widget outside its build transaction"
                    + " — use Tx.setHelp inside a live transaction");
            }
            tx.setHelp(this, s);
            return this;
        }

        public Widget placeholder(String text) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: placeholder on a widget outside its build transaction"
                    + " — use Tx.setPlaceholder inside a live transaction");
            }
            tx.setPlaceholder(this, text);
            return this;
        }

        public Widget placeholder(Signal<String> s) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: placeholder on a widget outside its build transaction"
                    + " — use Tx.setPlaceholder inside a live transaction");
            }
            tx.setPlaceholder(this, s);
            return this;
        }

        /** What this field holds ({@link Tx#setContentType}). */
        public Widget contentType(ContentType content) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: contentType on a widget outside its build transaction"
                    + " — use Tx.setContentType inside a live transaction");
            }
            tx.setContentType(this, content);
            return this;
        }

        /** Whether this secure field shows its text ({@link Tx#setRevealed}). */
        public Widget revealed(boolean on) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: revealed on a widget outside its build transaction"
                    + " — use Tx.setRevealed inside a live transaction");
            }
            tx.setRevealed(this, on);
            return this;
        }

        /** This expander's second header line ({@link Tx#setSummary}). */
        public Widget summary(String text) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: summary on a widget outside its build transaction"
                    + " — use Tx.setSummary inside a live transaction");
            }
            tx.setSummary(this, text);
            return this;
        }

        /** Whether this expander's body shows ({@link Tx#setExpanded}). */
        public Widget expanded(boolean on) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: expanded on a widget outside its build transaction"
                    + " — use Tx.setExpanded inside a live transaction");
            }
            tx.setExpanded(this, on);
            return this;
        }

        /** This secure field carries its own show/hide toggle
         * ({@link Tx#setRevealable}). */
        public Widget revealable() {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: revealable on a widget outside its build transaction"
                    + " — use Tx.setRevealable inside a live transaction");
            }
            tx.setRevealable(this);
            return this;
        }

        /** The DESTINATION this {@link Role#LINK} label opens
         * (docs/tasks-s2-plan.md T3): the platform's own opener takes it
         * and nothing is emitted. */
        public Widget href(String url) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: href on a widget outside its build transaction"
                    + " — use Tx.setHref inside a live transaction");
            }
            tx.setHref(this, url);
            return this;
        }

        public Widget href(Signal<String> s) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: href on a widget outside its build transaction"
                    + " — use Tx.setHref inside a live transaction");
            }
            tx.setHref(this, s);
            return this;
        }

        public Widget a11yHint(Signal<String> s) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: a11yHint on a widget outside its build transaction"
                    + " — use Tx.setA11yHint inside a live transaction");
            }
            tx.setA11yHint(this, s);
            return this;
        }

        /**
         * THIS CANVAS REFUSES COERCION: it draws at its viewbox and is
         * placed in whatever track layout gives it (docs/canvas-plan.md
         * §3.2.1, ruling 2). No promise of raster-once. The other two
         * policies are HANDLERS ({@link #onDraw}, {@link #onTick}); a
         * canvas that declares nothing is {@code scale}.
         */
        public Widget fixed() {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: fixed on a widget outside its build transaction"
                    + " — a canvas's size policy is declared where the canvas is built");
            }
            tx.sizePolicy(id, KayaWire.SIZE_POLICY_FIXED);
            return this;
        }

        /**
         * This image, video view or canvas extends past the window's inset
         * and the safe area to the window's edge on each side it touches,
         * never under the keyboard (docs/safe-area-plan.md A3). Live zone
         * only: {@link Node} has no bleed (A16).
         */
        public Widget bleed() {
            if (tx == null || tx.closed) {
                throw new IllegalStateException("kaya: bleed on a widget outside its build transaction");
            }
            tx.setBleed(this);
            return this;
        }

        public Widget format(NumberFormat format) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException("kaya: format on a widget outside its build transaction");
            }
            tx.emit(KayaWire.txSetFormat(id, numberFormatWire(format)));
            return this;
        }

        /**
         * The granularity this slider's thumb rests on: min + k * step
         * (docs/slider-plan.md S1). It divides the range evenly; 0 is
         * continuous, the default.
         */
        public Widget step(double step) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: step on a widget outside its build transaction"
                    + " — a slider's step is declared where the slider is built");
            }
            tx.emit(KayaWire.txSetStep(id, step));
            return this;
        }

        /**
         * A number field's lower bound (docs/number-field-plan.md §2);
         * never set, -2^53.
         */
        public Widget min(double min) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: min on a widget outside its build transaction"
                    + " — a number field's bounds are declared where the field is built");
            }
            tx.emit(KayaWire.txSetMin(id, min));
            return this;
        }

        /** An image's phase (docs/network-images-plan.md N2). */
        public Widget phase(ImagePhase phase) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: phase on a widget outside its build transaction"
                    + " — write a signal bound with phase(signal) instead");
            }
            tx.setPhase(this, phase);
            return this;
        }

        /** An image's phase, read from a signal. */
        public Widget phase(Signal<ImagePhase> s) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: phase on a widget outside its build transaction"
                    + " — an image's phase signal is bound where the image is built");
            }
            tx.setPhase(this, s);
            return this;
        }

        /** How a video view fits its picture (docs/media-plan.md §3). */
        public Widget fit(Fit fit) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: fit on a widget outside its build transaction"
                    + " — a video view's fit is declared where the view is built");
            }
            tx.emit(KayaWire.txSetFit(id, fit.wire));
            return this;
        }

        /** The width:height ratio of a video view's box, whatever its
         * picture's shape; {@link #fit} places the picture in it
         * (docs/media-plan.md §3). */
        public Widget aspect(int width, int height) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: aspect on a widget outside its build transaction"
                    + " — a video view's aspect is declared where the view is built");
            }
            tx.emit(KayaWire.txSetAspect(id, aspectWire(width, height)));
            return this;
        }

        /** Let a colour picker's user choose translucency (off by
         * default: docs/color-picker-plan.md §3 rule 3). */
        public Widget alpha(boolean on) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: alpha on a widget outside its build transaction"
                    + " — a colour picker's alpha is declared where the picker is built");
            }
            tx.emit(KayaWire.txSetAlpha(id, on));
            return this;
        }

        /** The least distance between a range's thumbs, in value units
         * (docs/range-plan.md §2); a multiple of the step when one is
         * declared. */
        public Widget minGap(double gap) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: minGap on a widget outside its build transaction"
                    + " — a range's gap is declared where the range is built");
            }
            tx.emit(KayaWire.txSetMinGap(id, gap));
            return this;
        }

        /** What a range's low thumb speaks (docs/range-plan.md §8 ruling
         * 2); unset, the range's a11yLabel. */
        public Widget lowLabel(String label) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: lowLabel on a widget outside its build transaction"
                    + " — a range's thumb labels are declared where the range is built");
            }
            tx.emit(KayaWire.txSetLowLabel(id, label));
            return this;
        }

        public Widget highLabel(String label) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: highLabel on a widget outside its build transaction"
                    + " — a range's thumb labels are declared where the range is built");
            }
            tx.emit(KayaWire.txSetHighLabel(id, label));
            return this;
        }

        /** A number field's upper bound; never set, 2^53. */
        public Widget max(double max) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: max on a widget outside its build transaction"
                    + " — a number field's bounds are declared where the field is built");
            }
            tx.emit(KayaWire.txSetMax(id, max));
            return this;
        }

        /**
         * The distance between this slider's drawn ticks, in value units
         * (docs/slider-plan.md S5): it divides the range evenly and is a
         * multiple of the step when one is declared; 0 draws none.
         */
        public Widget tickSpacing(double spacing) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: tickSpacing on a widget outside its build transaction"
                    + " — a slider's ticks are declared where the slider is built");
            }
            tx.emit(KayaWire.txSetTickSpacing(id, spacing));
            return this;
        }

        /**
         * THIS CANVAS'S DRAWING IS A FUNCTION OF ITS SIZE: the core
         * hands it the size layout assigned and takes back what
         * {@code f} draws for it, which becomes its viewbox
         * (docs/canvas-plan.md §3.2.1). THE BINDING OPENS THE
         * TRANSACTION, not the guest (tools/check-ambient-tx.py).
         * LATEST-WINS: a size never caught up with is dropped.
         */
        public Widget onDraw(DrawHandler f) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: onDraw on a widget outside its build transaction"
                    + " — a canvas's drawing handler is declared where the canvas is built");
            }
            tx.registerDraw(id, KayaWire.SIZE_POLICY_REDRAW, (d, size, time) -> f.accept(d, size));
            return this;
        }

        /**
         * The same, on the platform's FRAME CLOCK: {@code f} is handed
         * the assigned size and the frame's time in seconds
         * (docs/canvas-plan.md §15.4). The plain draw_requested that
         * precedes the first frame arrives with time 0.
         */
        public Widget onTick(TickHandler f) {
            if (tx == null || tx.closed) {
                throw new IllegalStateException(
                    "kaya: onTick on a widget outside its build transaction"
                    + " — a canvas's drawing handler is declared where the canvas is built");
            }
            tx.registerDraw(id, KayaWire.SIZE_POLICY_TICK, f);
            return this;
        }
    }

    /**
     * A half-open range of a text widget's content, in KAYA'S UNIT:
     * UTF-8 byte offsets. A TYPE RATHER THAN TWO INTS: Java counts
     * UTF-16 code units while the wire counts UTF-8 bytes, and for ASCII
     * the two agree, so an unconverted index ships and goes wrong at the
     * first non-ASCII character (docs/ranges-units.md).
     */
    public static final class TextRange {
        /** Start offset, in UTF-8 bytes, inclusive. */
        public final long start;

        /** End offset, in UTF-8 bytes, exclusive. */
        public final long stop;

        private TextRange(long start, long stop) {
            this.start = start;
            this.stop = stop;
        }

        @Override
        public boolean equals(Object o) {
            return o instanceof TextRange r && r.start == start && r.stop == stop;
        }

        @Override
        public int hashCode() {
            return Long.hashCode(start * 31 + stop);
        }

        /**
         * A range from offsets that are ALREADY UTF-8 byte offsets into
         * the widget's text. The endpoints are checked against each
         * other here and against the text in the core, the only place
         * that holds it: a malformed offset reaching a backend is not a
         * wrong colour — on macOS an out-of-range text attribute aborts
         * the process.
         */
        public static TextRange ofBytes(long start, long stop) {
            if (start < 0) {
                throw new IllegalArgumentException(
                        "kaya: text range start " + start + " is negative");
            }
            if (start > stop) {
                throw new IllegalArgumentException(
                        "kaya: text range start " + start + " is after stop " + stop);
            }
            return new TextRange(start, stop);
        }

        /**
         * A range from JAVA'S OWN INDICES — UTF-16 code-unit offsets
         * into {@code text} — converted once against that text:
         *
         * <pre>{@code
         * int at = doc.indexOf(needle);
         * tx.selectRange(editor, TextRange.in(doc, at, at + needle.length()));
         * }</pre>
         *
         * <p>{@code text} MUST BE THE WIDGET'S CURRENT TEXT: a byte
         * offset only means anything against the string it was measured
         * on, and kaya has no widget read.
         */
        public static TextRange in(String text, int startIndex, int stopIndex) {
            if (startIndex > stopIndex) {
                throw new IllegalArgumentException(
                        "kaya: text range start index " + startIndex
                        + " is after stop index " + stopIndex);
            }
            return new TextRange(byteOffset(text, startIndex), byteOffset(text, stopIndex));
        }

        /**
         * Java's index into kaya's: the UTF-8 byte offset of the
         * character at UTF-16 index {@code index}. REFUSES AN INDEX THAT
         * SPLITS A SURROGATE PAIR, the one way a Java app hands out a
         * silently wrong offset — {@code substring} keeps the lone
         * surrogate and UTF-8 encodes it as {@code ?}, raising nothing
         * (docs/ranges-units.md §4).
         */
        public static long byteOffset(String text, int index) {
            if (index < 0 || index > text.length()) {
                throw new IndexOutOfBoundsException(
                        "kaya: index " + index + " is outside the text (" + text.length()
                        + " UTF-16 code units)");
            }
            if (index > 0 && index < text.length()
                    && Character.isHighSurrogate(text.charAt(index - 1))
                    && Character.isLowSurrogate(text.charAt(index))) {
                throw new IllegalArgumentException(
                        "kaya: index " + index + " splits the surrogate pair for U+"
                        + Integer.toHexString(text.codePointAt(index - 1)).toUpperCase()
                        + " — it is inside a character, not between two");
            }
            return text.substring(0, index).getBytes(java.nio.charset.StandardCharsets.UTF_8).length;
        }

        /**
         * Kaya's index into Java's: the UTF-16 index of the character
         * at UTF-8 byte offset {@code offset} of {@code text}, so an app
         * holding kaya's offsets can slice its own String with them. The
         * inverse of {@link #byteOffset}. An offset inside a character
         * is refused, in the words the core uses.
         */
        public static int charIndex(String text, long offset) {
            long at = 0;
            int i = 0;
            while (i < text.length()) {
                if (at == offset) {
                    return i;
                }
                int cp = text.codePointAt(i);
                at += cp < 0x80 ? 1 : cp < 0x800 ? 2 : cp < 0x10000 ? 3 : 4;
                if (at > offset) {
                    throw new IllegalArgumentException(
                            "kaya: byte offset " + offset + " is not a character boundary; it is"
                            + " inside U+" + Integer.toHexString(cp).toUpperCase());
                }
                i += Character.charCount(cp);
            }
            if (at == offset) {
                return i;
            }
            throw new IndexOutOfBoundsException(
                    "kaya: byte offset " + offset + " is past the end of the text (" + at
                    + " bytes)");
        }

        /** {@code start:stop} in kaya's unit — the spelling the scene
         * scripts assert in, so a debug print and a failure message read
         * alike. */
        @Override
        public String toString() {
            return start + ":" + stop;
        }
    }

    /** One paragraph kind; drawn, never stored
     * (docs/rich-text-plan.md R3). It rides as the {@code block}
     * attribute's value. */
    public enum Block {
        BODY("body"),
        HEADING1("heading1"),
        HEADING2("heading2"),
        HEADING3("heading3"),
        QUOTE("quote"),
        CODE_BLOCK("code_block");

        final String kind;

        Block(String kind) {
            this.kind = kind;
        }
    }

    /** A list item's kind, the {@code list} attribute's value
     * (docs/rich-document-plan.md RD2); NONE is its absence, as BODY is a
     * block's. */
    public enum ListKind {
        NONE("none"),
        BULLET("bullet"),
        NUMBERED("numbered"),
        CHECK("check");

        final String kind;

        ListKind(String kind) {
            this.kind = kind;
        }
    }

    /** A highlighter's colour, the {@code highlight} attribute's value
     * (docs/highlight-plan.md H1); NONE is its absence. */
    public enum HighlightColor {
        NONE("none"),
        YELLOW("yellow"),
        ORANGE("orange"),
        PINK("pink"),
        PURPLE("purple"),
        BLUE("blue"),
        GREEN("green");

        final String kind;

        HighlightColor(String kind) {
            this.kind = kind;
        }
    }

    /** A paragraph's alignment, the {@code align} attribute's value; START
     * is its absence. Not {@link Align}, which places a container's
     * children. */
    public enum ParagraphAlign {
        START("start"),
        CENTER("center"),
        END("end"),
        JUSTIFY("justify");

        final String kind;

        ParagraphAlign(String kind) {
            this.kind = kind;
        }
    }

    /** The attributes that cover whole paragraphs (RD1, RD17;
     * crates/kaya/src/richdoc.rs is_paragraph_attr). */
    static boolean paragraphAttr(String name) {
        if (kayaParagraphAttr(name)) {
            return true;
        }
        if (!name.startsWith("para:")) {
            return false;
        }
        String key = name.substring("para:".length());
        return !key.isEmpty() && !key.equals("spans") && !kayaParagraphAttr(key);
    }

    private static boolean kayaParagraphAttr(String name) {
        return switch (name) {
            case "block", "list", "indent", "checked", "start", "align" -> true;
            default -> false;
        };
    }

    /** A value's one spelling (crates/kaya/src/richdoc.rs,
     * canonical_value): a colour in upper case. */
    static String canonicalValue(String name, String value) {
        return name.equals("color") ? value.toUpperCase(java.util.Locale.ROOT) : value;
    }

    /** Whether {@code value} spells the attribute's absence. */
    static boolean absentValue(String name, String value) {
        return switch (name) {
            case "block" -> value.equals("body");
            case "list" -> value.equals("none");
            case "indent" -> value.equals("0");
            case "align" -> value.equals("start");
            default -> false;
        };
    }

    /** A {@code .kdoc} file read (docs/rich-document-plan.md §4): the
     * document, and why it may only be read when it carries a name this
     * kaya cannot keep through an edit (RD8); empty when editable. */
    public record Kdoc(Document document, Optional<String> readOnly) {
    }

    /** What provoked an edit the widget reports
     * (docs/rich-text-plan.md §2; the review page's ruling 3). */
    public enum EditSource {
        USER(KayaWire.EDIT_SOURCE_USER, "user"),
        IME_COMMIT(KayaWire.EDIT_SOURCE_IME_COMMIT, "ime_commit"),
        PASTE(KayaWire.EDIT_SOURCE_PASTE, "paste"),
        NATIVE_UNDO(KayaWire.EDIT_SOURCE_NATIVE_UNDO, "native_undo"),
        DROP(KayaWire.EDIT_SOURCE_DROP, "drop");

        final int wire;
        final String spelling;

        EditSource(int wire, String spelling) {
            this.wire = wire;
            this.spelling = spelling;
        }

        /** The wire's own name; {@link Enum#name} is Java's, "USER". */
        @Override
        public String toString() {
            return spelling;
        }

        /** The wire's number, refused naming one this build does not
         * know. */
        static EditSource fromWire(int number) {
            for (EditSource source : values()) {
                if (source.wire == number) {
                    return source;
                }
            }
            throw new IllegalStateException("kaya: text_edited carries edit source "
                    + number + ", which this build does not know");
        }
    }

    /** One attribute over one span, in TextRange's unit (UTF-8 bytes):
     * {@code value} is "true" for the flags, a URL for a link, a
     * {@link Block}'s own spelling for a block. */
    /** The wire's own spelling of a flag attribute; the boolean
     * spellings coerce to it at the boundary and {@code isFlag} reads it
     * back. */
    public static final String FLAG_VALUE = "true";

    /** The one place a boolean flag meets the wire's own string. */
    static String flagWire(boolean on) {
        return on ? FLAG_VALUE : "false";
    }

    public record TextRun(TextRange range, String name, String value) {
        /** A flag attribute, on: bold, italic, underline, strike, code. */
        public boolean isFlag() {
            return FLAG_VALUE.equals(value);
        }
    }

    /** A toolbar act over a range; a null {@code value} is the attribute
     * taken off. */
    public record Format(TextRange range, String name, String value) {
        /** A flag attribute, on. */
        public boolean isFlag() {
            return FLAG_VALUE.equals(value);
        }
    }

    /** Where a {@code rich} textarea's selection is and the attributes
     * that hold over ALL of it, in name order (docs/phone-format-plan.md
     * §3). */
    public record Selection(TextRange range, List<TextRun> attrs) {
        /** Whether {@code name} holds over the whole selection (at a
         * caret: whether the next typed character takes it). */
        public boolean has(String name) {
            for (TextRun a : attrs) {
                if (a.name().equals(name)) {
                    return true;
                }
            }
            return false;
        }

        /** The paragraph kind every touched paragraph shares; BODY for
         * body text and for paragraphs of different kinds. */
        public Block block() {
            for (TextRun a : attrs) {
                if (a.name().equals("block")) {
                    for (Block kind : Block.values()) {
                        if (kind.kind.equals(a.value())) {
                            return kind;
                        }
                    }
                }
            }
            return Block.BODY;
        }

        /** The list kind every touched paragraph shares; NONE otherwise. */
        public ListKind list() {
            for (TextRun a : attrs) {
                if (a.name().equals("list")) {
                    for (ListKind kind : ListKind.values()) {
                        if (kind.kind.equals(a.value())) {
                            return kind;
                        }
                    }
                }
            }
            return ListKind.NONE;
        }

        /** The alignment every touched paragraph shares; START otherwise. */
        public ParagraphAlign paragraphAlign() {
            for (TextRun a : attrs) {
                if (a.name().equals("align")) {
                    for (ParagraphAlign align : ParagraphAlign.values()) {
                        if (align.kind.equals(a.value())) {
                            return align;
                        }
                    }
                }
            }
            return ParagraphAlign.START;
        }

        /** The colour holding over the whole selection, {@code #RRGGBB}. */
        public Optional<String> color() {
            for (TextRun a : attrs) {
                if (a.name().equals("color")) {
                    return Optional.of(a.value());
                }
            }
            return Optional.empty();
        }

        /** The highlight holding over the whole selection; NONE otherwise. */
        public HighlightColor highlight() {
            for (TextRun a : attrs) {
                if (a.name().equals("highlight")) {
                    for (HighlightColor color : HighlightColor.values()) {
                        if (color.kind.equals(a.value())) {
                            return color;
                        }
                    }
                }
            }
            return HighlightColor.NONE;
        }
    }

    /**
     * A {@code rich} textarea's text and runs, kept current by the
     * binding from every edit it delivers (docs/rich-text-plan.md R1).
     * Read the app's copy with {@link KayaApp#document}.
     */
    public static final class Document {
        String content;
        final List<TextRun> marks = new ArrayList<>();
        final String extra;

        public Document(String text) {
            this(text, List.of(), "");
        }

        Document(String text, List<TextRun> runs) {
            this(text, runs, "");
        }

        Document(String text, List<TextRun> runs, String extra) {
            this.content = text;
            this.marks.addAll(runs);
            this.extra = extra;
        }

        public String text() {
            return content;
        }

        public List<TextRun> runs() {
            return java.util.Collections.unmodifiableList(marks);
        }

        /** A {@code .kdoc}'s top-level members this kaya does not know, as
         * one JSON object's text; "" when none (docs/rich-document-plan.md
         * RD17). */
        public String extra() {
            return extra;
        }

        /** Value equality: the same text, the same runs in order and the
         * same extra (Rust's ==). */
        @Override
        public boolean equals(Object o) {
            return o instanceof Document d && content.equals(d.content) && marks.equals(d.marks)
                    && extra.equals(d.extra);
        }

        @Override
        public int hashCode() {
            return (content.hashCode() * 31 + marks.hashCode()) * 31 + extra.hashCode();
        }

        /** Paint one attribute over one range. Every chain method below
         * is this one with a name and a value filled in. */
        public Document mark(TextRange range, String name, String value) {
            marks.add(new TextRun(range, name, value));
            return this;
        }

        /** A FLAG attribute, on or off — the boolean spelling, coerced
         * to the wire's own string at the boundary. */
        public Document mark(TextRange range, String name, boolean on) {
            return mark(range, name, flagWire(on));
        }

        public Document bold(TextRange range) {
            return mark(range, "bold", "true");
        }

        public Document italic(TextRange range) {
            return mark(range, "italic", "true");
        }

        public Document underline(TextRange range) {
            return mark(range, "underline", "true");
        }

        public Document strike(TextRange range) {
            return mark(range, "strike", "true");
        }

        public Document code(TextRange range) {
            return mark(range, "code", "true");
        }

        public Document link(TextRange range, String url) {
            return mark(range, "link", url);
        }

        /** A range's paragraphs; it covers whole paragraphs or the core
         * refuses it, naming the byte. */
        public Document block(TextRange range, Block kind) {
            return mark(range, "block", kind.kind);
        }

        /** A list item over whole paragraphs (docs/rich-document-plan.md
         * RD2). */
        public Document list(TextRange range, ListKind kind) {
            return mark(range, "list", kind.kind);
        }

        /** An indent level, 1 to 8, over whole paragraphs (RD3). */
        public Document indent(TextRange range, int level) {
            return mark(range, "indent", Integer.toString(level));
        }

        /** A checklist item checked, over whole paragraphs. */
        public Document checked(TextRange range) {
            return mark(range, "checked", "true");
        }

        /** A numbered list's first number, on its first item. */
        public Document start(TextRange range, long first) {
            return mark(range, "start", Long.toString(first));
        }

        public Document align(TextRange range, ParagraphAlign align) {
            return mark(range, "align", align.kind);
        }

        /** A text colour, {@code #RRGGBB} as it reads on a light page
         * (RD4, RD5). */
        public Document color(TextRange range, String rgb) {
            return mark(range, "color", rgb.toUpperCase(java.util.Locale.ROOT));
        }

        /** A highlighter's ground behind the range (docs/highlight-plan.md
         * H7). */
        public Document highlight(TextRange range, HighlightColor color) {
            return mark(range, "highlight", color.kind);
        }

        /** A {@code .kdoc} file's bytes read (docs/rich-document-plan.md
         * §4); throws IllegalArgumentException carrying the core's one
         * sentence when they are not one, or name a newer major version. */
        public static Kdoc fromKdoc(byte[] bytes) {
            List<Object> values = kdocValues(KayaRing.kdocRead(bytes));
            if (!"".equals(values.get(0))) {
                throw new IllegalArgumentException((String) values.get(0));
            }
            List<TextRun> runs = new ArrayList<>();
            for (int i = 4; i + 3 < values.size(); i += 4) {
                runs.add(new TextRun(
                        decodedSpan("kdoc run", (Long) values.get(i), (Long) values.get(i + 1)),
                        (String) values.get(i + 2), (String) values.get(i + 3)));
            }
            String why = (String) values.get(1);
            return new Kdoc(new Document((String) values.get(3), runs, (String) values.get(2)),
                    why.isEmpty() ? Optional.empty() : Optional.of(why));
        }

        /** The document as a {@code .kdoc} file, the same bytes in nine
         * bindings (RD13); throws IllegalStateException naming the run when
         * it breaks a wall {@link Tx#setDocument} holds. */
        public byte[] toKdoc() {
            List<Object> values = kdocValues(KayaRing.kdocWrite(documentBlob(this)));
            if (!"".equals(values.get(0))) {
                throw new IllegalStateException("kaya: toKdoc: " + values.get(0));
            }
            return ((String) values.get(1)).getBytes(java.nio.charset.StandardCharsets.UTF_8);
        }

        private static List<Object> kdocValues(byte[] bytes) {
            java.nio.ByteBuffer b = java.nio.ByteBuffer.wrap(bytes)
                    .order(java.nio.ByteOrder.LITTLE_ENDIAN);
            int count = b.getInt(0);
            List<Object> values = new ArrayList<>(count);
            int[] cursor = {8};
            for (int i = 0; i < count; i++) {
                values.add(KayaWire.parseValue(bytes, b, cursor));
            }
            return values;
        }

        /** The attribute covering one UTF-8 byte offset, or null. */
        public String attrAt(long byteOffset, String name) {
            for (TextRun run : marks) {
                if (run.name().equals(name) && run.range().start <= byteOffset
                        && byteOffset < run.range().stop) {
                    return run.value();
                }
            }
            return null;
        }

        /**
         * The core's normal form (crates/kaya/src/scene.rs,
         * RichDoc::normalize), so the mirror and the core's spell the
         * same string: one entry per (range, attribute), disjoint per
         * attribute, a later run winning, adjacent-and-equal merged,
         * ordered by start then name.
         */
        static List<TextRun> normalize(List<TextRun> runs) {
            List<String> names = new ArrayList<>();
            for (TextRun run : runs) {
                if (!names.contains(run.name())) {
                    names.add(run.name());
                }
            }
            java.util.Collections.sort(names);
            List<TextRun> one = new ArrayList<>();
            for (String name : names) {
                List<TextRun> painted = new ArrayList<>();
                for (TextRun run : runs) {
                    if (!run.name().equals(name) || run.range().start >= run.range().stop) {
                        continue;
                    }
                    List<TextRun> kept = new ArrayList<>();
                    for (TextRun old : painted) {
                        if (old.range().stop <= run.range().start || old.range().start >= run.range().stop) {
                            kept.add(old);
                            continue;
                        }
                        if (old.range().start < run.range().start) {
                            kept.add(new TextRun(TextRange.ofBytes(old.range().start, run.range().start), old.name(),
                                    old.value()));
                        }
                        if (old.range().stop > run.range().stop) {
                            kept.add(new TextRun(TextRange.ofBytes(run.range().stop, old.range().stop), old.name(),
                                    old.value()));
                        }
                    }
                    kept.add(run);
                    painted = kept;
                }
                // List.sort is stable, so equal starts keep the paint order.
                painted.sort(java.util.Comparator.comparingLong(r -> r.range().start));
                for (TextRun run : painted) {
                    TextRun last = one.isEmpty() ? null : one.get(one.size() - 1);
                    if (last != null && last.name().equals(name) && last.range().stop == run.range().start
                            && last.value().equals(run.value())) {
                        one.set(one.size() - 1,
                                new TextRun(TextRange.ofBytes(last.range().start, run.range().stop), name, last.value()));
                        continue;
                    }
                    one.add(run);
                }
            }
            one.sort(java.util.Comparator
                    .comparingLong((TextRun r) -> r.range().start)
                    .thenComparing(TextRun::name));
            return one;
        }
    }

    /**
     * Replace {@code start..stop} with {@code inserted}, whose runs carry
     * offsets RELATIVE to the inserted text.
     */
    public static final class Edit {
        final TextRange range;
        final String inserted;
        final List<TextRun> marks = new ArrayList<>();
        final EditSource source;

        Edit(TextRange range, String inserted, List<TextRun> runs) {
            this(range, inserted, runs, null);
        }

        Edit(TextRange range, String inserted, List<TextRun> runs,
                EditSource source) {
            this.range = range;
            this.inserted = inserted;
            this.source = source;
            if (runs != null) {
                this.marks.addAll(runs);
            }
        }

        /** Put text at one offset; {@code at} is a caret, so a range with
         * a width is refused naming both ends ({@link #replace} is the
         * verb for that). */
        public static Edit insert(TextRange at, String text) {
            if (at.start != at.stop) {
                throw new IllegalArgumentException(
                        "kaya: Edit.insert takes a caret and got " + at.start + ".." + at.stop
                        + " — Edit.replace swaps a range for text");
            }
            return new Edit(at, text, null);
        }

        public static Edit delete(TextRange range) {
            return new Edit(range, "", null);
        }

        public static Edit replace(TextRange range, String text) {
            return new Edit(range, text, null);
        }

        /** One attribute over the INSERTED text's own offsets. */
        public Edit mark(TextRange range, String name, String value) {
            marks.add(new TextRun(range, name, value));
            return this;
        }

        /** A flag attribute over the inserted text, on or off. */
        public Edit mark(TextRange range, String name, boolean on) {
            return mark(range, name, flagWire(on));
        }

        public TextRange range() {
            return range;
        }

        public String inserted() {
            return inserted;
        }

        public List<TextRun> runs() {
            return java.util.Collections.unmodifiableList(marks);
        }

        /** What provoked it; null on an edit the app builds, and ignored
         * by {@code applyEdit} (nothing on the wire carries it down). */
        public EditSource source() {
            return source;
        }
    }

    /**
     * A template node: a blueprint entry, stamped per collection entry.
     * Never on screen by itself; clicks on its copies arrive with the
     * copy's key path.
     */
    public static final class Node {
        final long id;

        Node(long id) {
            this.id = id;
        }
    }

    /**
     * A collection instance handle: the collection plus the key path
     * selecting one stamped copy's table. Tx.collection() returns the
     * root (empty-path, live-zone) handle; at() steps into a copy, one
     * key per enclosing For.
     */
    public static final class Collection {
        final long id;
        final List<Object> path;

        Collection(long id, List<Object> path) {
            this.id = id;
            this.path = path;
        }

        /**
         * The instance of this collection inside the copy keyed by
         * {@code key} of the next enclosing For; chain for deeper
         * nesting.
         */
        public Collection at(Object key) {
            List<Object> deeper = new ArrayList<>(path);
            deeper.add(key);
            return new Collection(id, deeper);
        }

        // A For binds the collection itself, so handing it an at(...)
        // handle is a bug.
        void assertRoot() {
            if (!path.isEmpty()) {
                throw new IllegalArgumentException(
                        "kaya: rows binds the collection itself, not an instance"
                                + " — drop the at(...)");
            }
        }
    }

    /**
     * The for-STATEMENT façade over the template zone: everything
     * {@link Tpl} constructs, on the surface a {@code for (var row : …)}
     * body holds. Subclasses add the row's TOKENS and nothing else — ONE
     * FORWARDING LIST, so no surface can hand-list a subset of the zone
     * (tools/tpl-surfaces.py holds the two level).
     */
    public abstract static class RowSurface {
        private final Tpl t;

        // Protected, not package-private: the generated row surfaces
        // extend this from the GUEST's package.
        protected RowSurface(Tpl t) {
            this.t = t;
        }

        /** The blueprint this row records into. A method and not a
         * protected field: a record component named {@code tpl} would
         * SHADOW a field, while a field and a method of one name
         * coexist. */
        protected final Tpl tpl() {
            return t;
        }

        public Node label(String text) {
            return t.label(text);
        }

        public Node label(Signal<String> s) {
            return t.label(s);
        }

        public Node label(KayaRecords.Field<String> f) {
            return t.label(f);
        }

        public Node heading(String text) {
            return t.heading(text);
        }

        public Node heading(Signal<String> s) {
            return t.heading(s);
        }

        public Node heading(KayaRecords.Field<String> f) {
            return t.heading(f);
        }

        public Node caption(String text) {
            return t.caption(text);
        }

        public Node caption(Signal<String> s) {
            return t.caption(s);
        }

        public Node caption(KayaRecords.Field<String> f) {
            return t.caption(f);
        }

        public Node button(String text) {
            return t.button(text);
        }

        public Node button(Signal<String> s) {
            return t.button(s);
        }

        public Node button(KayaRecords.Field<String> f) {
            return t.button(f);
        }

        public Node checkbox(boolean checked) {
            return t.checkbox(checked);
        }

        public Node checkbox(Signal<Boolean> s) {
            return t.checkbox(s);
        }

        public Node checkbox(KayaRecords.Field<Boolean> f) {
            return t.checkbox(f);
        }

        public Node datePicker(LocalDate date) {
            return t.datePicker(date);
        }

        public Node datePicker(Signal<LocalDate> s) {
            return t.datePicker(s);
        }

        public Node datePicker(KayaRecords.Field<LocalDate> f) {
            return t.datePicker(f);
        }

        public Node colorPicker(Color color) {
            return t.colorPicker(color);
        }

        public Node colorPicker(Signal<Color> s) {
            return t.colorPicker(s);
        }

        public Node colorPicker(KayaRecords.Field<Color> f) {
            return t.colorPicker(f);
        }

        public Node video(Player player) {
            return t.video(player);
        }

        public Node video(KayaRecords.Field<Player> f) {
            return t.video(f);
        }

        public Node range(double min, double max, double low, double high) {
            return t.range(min, max, low, high);
        }

        public Node range(double min, double max, Signal<Double> low, Signal<Double> high) {
            return t.range(min, max, low, high);
        }

        public Node range(double min, double max, KayaRecords.Field<Double> low,
                KayaRecords.Field<Double> high) {
            return t.range(min, max, low, high);
        }

        public Node timePicker(LocalTime time) {
            return t.timePicker(time);
        }

        public Node timePicker(Signal<LocalTime> s) {
            return t.timePicker(s);
        }

        public Node timePicker(KayaRecords.Field<LocalTime> f) {
            return t.timePicker(f);
        }

        public Node image(byte[] source) {
            return t.image(source);
        }

        public Node icon(Symbol symbol) {
            return t.icon(symbol);
        }

        public Node image(Signal<byte[]> s) {
            return t.image(s);
        }

        public Node image(KayaRecords.Field<byte[]> f) {
            return t.image(f);
        }

        public Node canvas(Viewbox viewbox, Consumer<Draw> body) {
            return t.canvas(viewbox, body);
        }

        public Node entry() {
            return t.entry();
        }

        public Node entry(String text) {
            return t.entry(text);
        }

        public Node entry(Signal<String> s) {
            return t.entry(s);
        }

        public Node entry(KayaRecords.Field<String> f) {
            return t.entry(f);
        }

        public Node textarea() {
            return t.textarea();
        }

        public Node textarea(String text) {
            return t.textarea(text);
        }

        public Node textarea(Signal<String> s) {
            return t.textarea(s);
        }

        public Node textarea(KayaRecords.Field<String> f) {
            return t.textarea(f);
        }

        public Node textareaRich(KayaRecords.Field<Document> f) {
            return t.textareaRich(f);
        }

        public Node search() {
            return t.search();
        }

        public Node search(String text) {
            return t.search(text);
        }

        public Node search(Signal<String> s) {
            return t.search(s);
        }

        public Node search(KayaRecords.Field<String> f) {
            return t.search(f);
        }

        public Node secureField() {
            return t.secureField();
        }

        public Node secureField(String text) {
            return t.secureField(text);
        }

        public Node secureField(Signal<String> s) {
            return t.secureField(s);
        }

        public Node secureField(KayaRecords.Field<String> f) {
            return t.secureField(f);
        }

        public Node row(Runnable body) {
            return t.row(body);
        }

        public Node layers(Runnable body) {
            return t.layers(body);
        }

        public Node column(Runnable body) {
            return t.column(body);
        }

        public Node scroll(Runnable body) {
            return t.scroll(body);
        }

        public Node grid(int columns, Runnable body) {
            return t.grid(columns, body);
        }

        public Node expander(String text, KayaRecords.Field<Boolean> expanded, Runnable body) {
            return t.expander(text, expanded, body);
        }

        public Node expander(Signal<String> text, KayaRecords.Field<Boolean> expanded,
                Runnable body) {
            return t.expander(text, expanded, body);
        }

        public Node expander(KayaRecords.Field<String> text, KayaRecords.Field<Boolean> expanded,
                Runnable body) {
            return t.expander(text, expanded, body);
        }

        public Node expander(String text, Signal<Boolean> expanded, Runnable body) {
            return t.expander(text, expanded, body);
        }

        public Node expander(Signal<String> text, Signal<Boolean> expanded, Runnable body) {
            return t.expander(text, expanded, body);
        }

        public Node expander(KayaRecords.Field<String> text, Signal<Boolean> expanded,
                Runnable body) {
            return t.expander(text, expanded, body);
        }

        public Node labeled(String label, Runnable body) {
            return t.labeled(label, body);
        }

        public Node labeled(Signal<String> label, Runnable body) {
            return t.labeled(label, body);
        }

        public Node labeled(KayaRecords.Field<String> label, Runnable body) {
            return t.labeled(label, body);
        }

        public Node spacer() {
            return t.spacer();
        }

        public Node progress(double value) {
            return t.progress(value);
        }

        public Node progress(Signal<Double> s) {
            return t.progress(s);
        }

        public Node progress(KayaRecords.Field<Double> f) {
            return t.progress(f);
        }

        public Node progressIndeterminate() {
            return t.progressIndeterminate();
        }

        public Node slider(double min, double max, double value) {
            return t.slider(min, max, value);
        }

        public Node slider(double min, double max, Signal<Double> value) {
            return t.slider(min, max, value);
        }

        public Node slider(double min, double max, KayaRecords.Field<Double> value) {
            return t.slider(min, max, value);
        }

        public Node numberField(double value) {
            return t.numberField(value);
        }

        public Node numberField(Signal<Double> value) {
            return t.numberField(value);
        }

        public Node numberField(KayaRecords.Field<Double> value) {
            return t.numberField(value);
        }

        public Node select(String[] options, int selected) {
            return t.select(options, selected);
        }

        public Node select(String[] options, Signal<Double> selected) {
            return t.select(options, selected);
        }

        public Node select(String[] options, KayaRecords.Field<Double> selected) {
            return t.select(options, selected);
        }

        public Node radio(String[] options, int selected) {
            return t.radio(options, selected);
        }

        public Node radio(String[] options, Signal<Double> selected) {
            return t.radio(options, selected);
        }

        public Node radio(String[] options, KayaRecords.Field<Double> selected) {
            return t.radio(options, selected);
        }

        public Node segmented(String[] segments, int selected) {
            return t.segmented(segments, selected);
        }

        public Node segmented(String[] segments, Signal<Double> selected) {
            return t.segmented(segments, selected);
        }

        public Node segmented(String[] segments, KayaRecords.Field<Double> selected) {
            return t.segmented(segments, selected);
        }

        public Node segmentedSymbols(Segment[] segments, int selected) {
            return t.segmentedSymbols(segments, selected);
        }

        public Node segmentedSymbols(Segment[] segments, Signal<Double> selected) {
            return t.segmentedSymbols(segments, selected);
        }

        public Node segmentedSymbols(Segment[] segments,
                KayaRecords.Field<Double> selected) {
            return t.segmentedSymbols(segments, selected);
        }

        // THE LEVEL-TAKING BINDS. The constructors above bind at level
        // 0 — this row's own element — so these are the only way to read
        // an OUTER row's field from a nested template.

        /** Bind this row's copy of that node's text to the element of an
         * enclosing For, {@code level} Fors up (0 = nearest)
         * ({@link Tpl#bindTextElement}). */
        public void bindTextElement(Node n, int level) {
            t.bindTextElement(n, level);
        }

        /** …and to one FIELD of that element, the String token pinning
         * the pairing at compile time ({@link Tpl#bindTextField}). */
        public void bindTextField(Node n, int level, KayaRecords.Field<String> f) {
            t.bindTextField(n, level, f);
        }

        /** An outer row's Boolean field as this copy's checked state
         * ({@link Tpl#bindCheckedField}). */
        public void bindDateField(Node n, int level, KayaRecords.Field<LocalDate> f) {
            t.bindDateField(n, level, f);
        }

        public void bindColorField(Node n, int level, KayaRecords.Field<Color> f) {
            t.bindColorField(n, level, f);
        }

        public void bindTimeField(Node n, int level, KayaRecords.Field<LocalTime> f) {
            t.bindTimeField(n, level, f);
        }

        public void bindCheckedField(Node n, int level, KayaRecords.Field<Boolean> f) {
            t.bindCheckedField(n, level, f);
        }

        /** An outer row's byte[] field as this copy's image source
         * ({@link Tpl#bindSourceField}). */
        public void bindSourceField(Node n, int level, KayaRecords.Field<byte[]> f) {
            t.bindSourceField(n, level, f);
        }

        /** An outer row's Double field as this copy's slider position,
         * progress fraction or selected index — a Double token and only
         * ever a Double one ({@link Tpl#bindValueField} states why). */
        public void bindValueField(Node n, int level, KayaRecords.Field<Double> f) {
            t.bindValueField(n, level, f);
        }

        /** One of this row's nodes' flex weight — a Node carries no
         * transaction, so a setter after construction is the spelling
         * rather than a chain ({@link Tpl#setGrow}). */
        public void setGrow(Node n, double weight) {
            t.setGrow(n, weight);
        }

        /** Whether this row's copy of that node spans its container's
         * cross axis ({@link Tpl#setFill}). */
        public void setFill(Node n, boolean on) {
            t.setFill(n, on);
        }

        /** This row's copy of an overlay, placed ({@link Tpl#setPlace}). */
        public void setPlace(Node n, Place place) {
            t.setPlace(n, place);
        }

        /** This row's copy of that container's cross-axis child placement
         * ({@link Tpl#setAlign}). */
        public void setAlign(Node n, Align align) {
            t.setAlign(n, align);
        }

        /** This row's copy of that container's fill ({@link Tpl#setFilled}). */
        public void setFilled(Node n, Tint tint) {
            t.setFilled(n, tint);
        }

        public void setFilledColor(Node n, Color color) {
            t.setFilledColor(n, color);
        }

        public void setFilledColor(Node n, KayaRecords.Field<Color> f) {
            t.setFilledColor(n, f);
        }

        /** This row's copy of that container's gradient ground (Tpl.setGroundGradient). */
        public void setGroundGradient(Node n, Color color) {
            t.setGroundGradient(n, color);
        }

        public void setGroundGradient(Node n, Signal<Color> s) {
            t.setGroundGradient(n, s);
        }

        public void setGroundGradient(Node n, KayaRecords.Field<Color> f) {
            t.setGroundGradient(n, f);
        }

        /** This row's copy of that container's image ground (Tpl.setGroundImage). */
        public void setGroundImage(Node n, byte[] bytes) {
            t.setGroundImage(n, bytes);
        }

        public void setGroundImage(Node n, Signal<byte[]> s) {
            t.setGroundImage(n, s);
        }

        public void setGroundImage(Node n, KayaRecords.Field<byte[]> f) {
            t.setGroundImage(n, f);
        }

        /** This row's copy of that image's clip (Tpl.setShape). */
        public void setShape(Node n, Shape shape) {
            t.setShape(n, shape);
        }

        /** This row's copy of that label's tint (Tpl.setTint). */
        public void setTint(Node n, Tint tint) {
            t.setTint(n, tint);
        }

        /** This row's copy of that label's most lines (Tpl.setMaxLines). */
        public void setMaxLines(Node n, int lines) {
            t.setMaxLines(n, lines);
        }

        /** This row's copy in the monospaced face (Tpl.setMonospaced). */
        public void setMonospaced(Node n, boolean on) {
            t.setMonospaced(n, on);
        }

        /** This row's copy in an installed family (Tpl.setFamily). */
        public void setFamily(Node n, String name) {
            t.setFamily(n, name);
        }

        /** This row's copy at a multiple of the platform's size (Tpl.setTextScale). */
        public void setTextScale(Node n, double scale) {
            t.setTextScale(n, scale);
        }

        /** This row's copy at a face weight (Tpl.setFontWeight). */
        public void setFontWeight(Node n, int weight) {
            t.setFontWeight(n, weight);
        }

        /** This row's copy slanted (Tpl.setFontItalic). */
        public void setFontItalic(Node n, boolean on) {
            t.setFontItalic(n, on);
        }

        /** This row's copy at a face width (Tpl.setFontWidth). */
        public void setFontWidth(Node n, int width) {
            t.setFontWidth(n, width);
        }

        public void setTint(Node n, Signal<Tint> s) {
            t.setTint(n, s);
        }

        public void setTint(Node n, KayaRecords.Field<Tint> f) {
            t.setTint(n, f);
        }

        /** This row's copy of that container's selected surface (Tpl.setSelected). */
        public void setSelected(Node n, boolean on) {
            t.setSelected(n, on);
        }

        public void setSelected(Node n, Signal<Boolean> s) {
            t.setSelected(n, s);
        }

        public void setSelected(Node n, KayaRecords.Field<Boolean> f) {
            t.setSelected(n, f);
        }

        /** This row's copy off the screen and out of the layout (Tpl.setHidden). */
        public void setHidden(Node n, boolean on) {
            t.setHidden(n, on);
        }

        public void setHidden(Node n, Signal<Boolean> s) {
            t.setHidden(n, s);
        }

        public void setHidden(Node n, KayaRecords.Field<Boolean> f) {
            t.setHidden(n, f);
        }

        /** This row's copy of that container takes a click (Tpl.onActivate). */
        public void onActivate(Node n, BiConsumer<Tx, List<Object>> handler) {
            t.onActivate(n, handler);
        }

        /** The user picked this row's copy of that container (Tpl.onSelect). */
        public void onSelect(Node n, BiConsumer<Tx, List<Object>> handler) {
            t.onSelect(n, handler);
        }

        /** This row's copy of that image's bound ({@link Tpl#setMaxWidth}). */
        public void setMaxWidth(Node n, double points) {
            t.setMaxWidth(n, points);
        }

        public void setMaxHeight(Node n, double points) {
            t.setMaxHeight(n, points);
        }

        /** This row's copy of that grid's auto columns at a floor
         * ({@link Tpl#setColumnsAuto}). */
        public void setColumnsAuto(Node n, double minWidth) {
            t.setColumnsAuto(n, minWidth);
        }

        /** Whether this row's copy of that row flows onto new lines
         * ({@link Tpl#setWrap}). */
        public void setWrap(Node n, boolean on) {
            t.setWrap(n, on);
        }

        /** Whether this row's copy of that textarea submits on Return
         * ({@link Tpl#setSubmits}). */
        public void setSubmits(Node n, boolean on) {
            t.setSubmits(n, on);
        }

        public void setFormat(Node n, NumberFormat format) {
            t.setFormat(n, format);
        }

        /** This row's copy of that slider's granularity (Tpl.setStep). */
        public void setStep(Node n, double step) {
            t.setStep(n, step);
        }

        /** This row's copy of that slider's tick spacing
         * (Tpl.setTickSpacing). */
        public void setTickSpacing(Node n, double spacing) {
            t.setTickSpacing(n, spacing);
        }

        /** This row's copy of that number field's bounds (Tpl.setMin). */
        public void setMin(Node n, double min) {
            t.setMin(n, min);
        }

        /** This row's copy of that colour picker's alpha (Tpl.setAlpha). */
        public void setAlpha(Node n, boolean on) {
            t.setAlpha(n, on);
        }

        /** This row's copy of that video view's fit (Tpl.setFit). */
        public void setFit(Node n, Fit fit) {
            t.setFit(n, fit);
        }

        /** This row's copy of that image's phase (Tpl.setPhase). */
        public void setPhase(Node n, ImagePhase phase) {
            t.setPhase(n, phase);
        }

        public void setPhase(Node n, Signal<ImagePhase> s) {
            t.setPhase(n, s);
        }

        public void setPhase(Node n, KayaRecords.Field<ImagePhase> f) {
            t.setPhase(n, f);
        }

        /** This row's copy of that field's content type
         * (Tpl.setContentType). */
        public void setContentType(Node n, ContentType content) {
            t.setContentType(n, content);
        }

        /** This row's copy of that expander's second header line
         * (Tpl.setSummary). */
        public void setSummary(Node n, String text) {
            t.setSummary(n, text);
        }

        public void setSummary(Node n, Signal<String> s) {
            t.setSummary(n, s);
        }

        public void setSummary(Node n, KayaRecords.Field<String> f) {
            t.setSummary(n, f);
        }

        /** This row's copy of that button's or expander's glyph
         * (Tpl.setSymbol). */
        public void setTitled(Node n, boolean on) {
            t.setTitled(n, on);
        }

        public void setSymbol(Node n, Symbol symbol) {
            t.setSymbol(n, symbol);
        }

        public void setSymbol(Node n, KayaRecords.Field<Symbol> f) {
            t.setSymbol(n, f);
        }

        /** This row's copy of that secure field's reveal (Tpl.setRevealed). */
        public void setRevealed(Node n, boolean on) {
            t.setRevealed(n, on);
        }

        public void setRevealed(Node n, Signal<Boolean> s) {
            t.setRevealed(n, s);
        }

        public void setRevealed(Node n, KayaRecords.Field<Boolean> f) {
            t.setRevealed(n, f);
        }

        /** This row's copy of that secure field's own toggle (Tpl.setRevealable). */
        public void setRevealable(Node n) {
            t.setRevealable(n);
        }

        /** This row's copy of that video view's box ratio (Tpl.setAspect). */
        public void setAspect(Node n, int width, int height) {
            t.setAspect(n, width, height);
        }

        /** This row's copy of that range's gap (Tpl.setMinGap). */
        public void setMinGap(Node n, double gap) {
            t.setMinGap(n, gap);
        }

        public void setLowLabel(Node n, String label) {
            t.setLowLabel(n, label);
        }

        public void setLowLabel(Node n, Signal<String> s) {
            t.setLowLabel(n, s);
        }

        public void setLowLabel(Node n, KayaRecords.Field<String> f) {
            t.setLowLabel(n, f);
        }

        public void setHighLabel(Node n, String label) {
            t.setHighLabel(n, label);
        }

        public void setHighLabel(Node n, Signal<String> s) {
            t.setHighLabel(n, s);
        }

        public void setHighLabel(Node n, KayaRecords.Field<String> f) {
            t.setHighLabel(n, f);
        }

        public void setMax(Node n, double max) {
            t.setMax(n, max);
        }

        /** What this row's copy of that node MEANS — semantic emphasis,
         * a constant describing the prototype ({@link Tpl#setRole}). */
        public void setRole(Node n, Role role) {
            t.setRole(n, role);
        }

        /** How far this row's copy of that container holds its children
         * off its own edge ({@link Tpl#setInset}) — a constant, and
         * container kinds only. */
        public void setInset(Node n, double pad) {
            t.setInset(n, pad);
        }

        /** The inset pair ({@link Tpl#setInset(Node, double, double)}). */
        public void setInset(Node n, double vertical, double horizontal) {
            t.setInset(n, vertical, horizontal);
        }

        /** One of this row's nodes' accessibility identifier
         * ({@link Tpl#setA11yId(Node, String)}). */
        public void setA11yId(Node n, String id) {
            t.setA11yId(n, id);
        }

        public void setA11yId(Node n, Signal<String> s) {
            t.setA11yId(n, s);
        }

        public void setA11yId(Node n, KayaRecords.Field<String> f) {
            t.setA11yId(n, f);
        }

        public void bindA11yIdField(Node n, int level, KayaRecords.Field<String> f) {
            t.bindA11yIdField(n, level, f);
        }

        /** What an assistive client speaks for this row's copy of that
         * node ({@link Tpl#setA11yLabel(Node, KayaRecords.Field)} is the
         * overload this surface exists for: the row's own field). */
        public void setA11yLabel(Node n, String label) {
            t.setA11yLabel(n, label);
        }

        public void setA11yLabel(Node n, Signal<String> s) {
            t.setA11yLabel(n, s);
        }

        public void setA11yLabel(Node n, KayaRecords.Field<String> f) {
            t.setA11yLabel(n, f);
        }

        public void bindA11yLabelField(Node n, int level, KayaRecords.Field<String> f) {
            t.bindA11yLabelField(n, level, f);
        }

        /** This row's copy of that node's HELP TEXT
         * ({@link Tpl#setHelp(Node, KayaRecords.Field)} is the overload
         * this surface exists for: the row's own field). */
        public void setHelp(Node n, String text) {
            t.setHelp(n, text);
        }

        public void setHelp(Node n, Signal<String> s) {
            t.setHelp(n, s);
        }

        public void setHelp(Node n, KayaRecords.Field<String> f) {
            t.setHelp(n, f);
        }

        public void bindHelpField(Node n, int level, KayaRecords.Field<String> f) {
            t.bindHelpField(n, level, f);
        }

        /** This row's copy of that field's PROMPT while it is empty
         * ({@link Tpl#setPlaceholder(Node, String)}). */
        public void setPlaceholder(Node n, String text) {
            t.setPlaceholder(n, text);
        }

        public void setPlaceholder(Node n, Signal<String> s) {
            t.setPlaceholder(n, s);
        }

        public void setPlaceholder(Node n, KayaRecords.Field<String> f) {
            t.setPlaceholder(n, f);
        }

        public void bindPlaceholderField(Node n, int level, KayaRecords.Field<String> f) {
            t.bindPlaceholderField(n, level, f);
        }

        /** This row's copy of that link's DESTINATION
         * ({@link Tpl#setHref(Node, String)}). */
        public void setHref(Node n, String url) {
            t.setHref(n, url);
        }

        public void setHref(Node n, Signal<String> s) {
            t.setHref(n, s);
        }

        public void setHref(Node n, KayaRecords.Field<String> f) {
            t.setHref(n, f);
        }

        public void bindHrefField(Node n, int level, KayaRecords.Field<String> f) {
            t.bindHrefField(n, level, f);
        }

        /** What activating this row's copy of that node does —
         * activation kinds only ({@link Tpl#setA11yHint(Node, String)}). */
        public void setA11yHint(Node n, String hint) {
            t.setA11yHint(n, hint);
        }

        public void setA11yHint(Node n, Signal<String> s) {
            t.setA11yHint(n, s);
        }

        public void setA11yHint(Node n, KayaRecords.Field<String> f) {
            t.setA11yHint(n, f);
        }

        public void bindA11yHintField(Node n, int level, KayaRecords.Field<String> f) {
            t.bindA11yHintField(n, level, f);
        }

        /** What this row's copy of that node takes from a paste, and the
         * half {@link KayaApp#onPaste(Node, PasteHandler)} needs to fire
         * at all ({@link Tpl#setAccepts}). */
        public void setAccepts(Node n, String... kinds) {
            t.setAccepts(n, kinds);
        }

        public TplDragRef draggable(Node n) {
            return t.draggable(n);
        }

        public void setDropTarget(Node n, Op... ops) {
            t.setDropTarget(n, ops);
        }

        /** A collection declared inside this row's template — the
         * nested-instance shape. */
        public Collection collection() {
            return t.collection();
        }

        /**
         * A For inside this row's template, over a collection this row
         * declared ({@link Tpl#rows}). The rows value carries the
         * template node a nested table's header bar and sort handler
         * name.
         */
        public Rows<Node, Row> rows(Collection c) {
            return t.rows(c);
        }

        /** The column header bar on a For declared inside this row —
         * every copy of that nested table gets it ({@link Tpl#columns}). */
        public void columns(Node n, String[] titles, Sort sort) {
            t.columns(n, titles, sort);
        }

        /**
         * A When inside this row's template: the subtree stamps when
         * the signal is true and unstamps when it goes false
         * ({@link Tpl#when(Signal, Consumer)}). FORWARDED BECAUSE THE
         * WRONG ONE IS IN REACH: the {@code tx.when} a guest reaches for
         * instead mints a LIVE widget id where this zone needs a
         * template node id, with nothing to say so.
         */
        public Node when(Signal<Boolean> s, Consumer<Tpl> body) {
            return t.when(s, body);
        }

        /** A When whose body returns the handles it declared: a Java
         * lambda cannot assign a captured local, and a When has no
         * statement form to hand one back. */
        public <R> Stamped<Node, R> when(Signal s, java.util.function.Function<Tpl, R> body) {
            return t.when(s, body);
        }

        /** Attach a live-built context catalog to one of this row's
         * template nodes; each activation carries the stamped copy's
         * key path. */
        public void contextMenu(Node n, ContextCatalog catalog) {
            t.contextMenu(n, catalog);
        }

        /** After contextMenu: on each stamped copy, {@code item} reads this
         * row's own string field (docs/media-player-plan.md M26). */
        public void contextLabel(Node n, MenuItem item, KayaRecords.Field<String> field) {
            t.contextLabel(n, item, field);
        }
    }

    /**
     * The scalar-collection row surface a rows() trace yields: the
     * template vocabulary plus the element's own token — a scalar
     * collection has exactly one field, the element itself, and
     * value() is that token (the record twin mints one token per
     * record component).
     */
    public static final class Row extends RowSurface {
        Row(Tpl t) {
            super(t);
        }

        /** The element's token: what a stamped copy's bindings read. */
        public KayaRecords.Field<String> value() {
            return KayaRecords.fieldAt(0);
        }
    }

    /**
     * A For, as a value: its container in the enclosing zone and the
     * one-shot Iterable a {@code for} statement traces the template
     * with. {@code H} is the zone's handle type — a live {@link Widget}
     * at the top, a template {@link Node} inside a template. THE FOR IS
     * MINTED HERE, not when the loop starts, which is what a nested
     * table's header bar and sort handler have to name. The loop body
     * runs ONCE, and a rows value never looped leaves its scope open so
     * the transaction refuses to submit.
     */
    public static final class Rows<H, R> implements Iterable<R> {
        /** The For's container in the enclosing zone. */
        public final H handle;

        private final Tx tx;
        private final long id;
        private final Tpl tpl;
        private final java.util.function.Function<Tpl, R> makeRow;
        private final BiConsumer<String[], Sort> declare;
        private String[] titles;
        private Sort sort;
        private boolean traced;
        private boolean closed;

        Rows(Tx tx, long id, H handle, Tpl tpl,
                java.util.function.Function<Tpl, R> makeRow,
                BiConsumer<String[], Sort> declare) {
            this.tx = tx;
            this.id = id;
            this.handle = handle;
            this.tpl = tpl;
            this.makeRow = makeRow;
            this.declare = declare;
        }

        /**
         * This For's column header bar. One title per column; the row
         * template's root must be a Row of exactly one cell per column.
         * EMITTED AFTER template_end wherever it is called from: the
         * header op finds its For in the OPEN PARENT SCOPE, which the
         * nested For only folds into at its own TemplateEnd
         * (docs/tables-plan.md). Move one stamped copy's indicator from
         * the sort handler with {@link Tx#columnsAt}.
         */
        public void columns(String[] titles, Sort sort) {
            if (closed) {
                declare.accept(titles, sort);
                return;
            }
            this.titles = titles;
            this.sort = sort;
        }

        @Override
        public java.util.Iterator<R> iterator() {
            if (traced) {
                throw new IllegalStateException(
                        "kaya: this rows value already traced its template — a For"
                                + " records its blueprint once");
            }
            traced = true;
            return new java.util.Iterator<R>() {
                int step;

                @Override
                public boolean hasNext() {
                    if (step == 0) {
                        return true;
                    }
                    // The guaranteed post-body call: the template ends
                    // when the loop asks for a row it will not get.
                    if (step == 1) {
                        step = 2;
                        close();
                    }
                    return false;
                }

                @Override
                public R next() {
                    if (step != 0) {
                        throw new java.util.NoSuchElementException();
                    }
                    step = 1;
                    return makeRow.apply(tpl);
                }
            };
        }

        private void close() {
            tx.endFor(id);
            closed = true;
            if (titles != null) {
                declare.accept(titles, sort);
            }
        }
    }

    /**
     * A stamped When: its handle in the enclosing zone plus whatever
     * the body chose to return — the way handles declared inside the
     * template reach the handlers, since Java lambdas cannot assign
     * captured locals.
     */
    public static final class Stamped<H, R> {
        public final H handle;
        public final R out;

        Stamped(H handle, R out) {
            this.handle = handle;
            this.out = out;
        }
    }

    /**
     * One transaction: everything queued inside build (or a handler)
     * applies atomically when it returns.
     */
    public final class Tx {
        /**
         * Set when the enclosing build finishes with this transaction,
         * committed or rolled back: a construction chain
         * (Widget.grow) on a widget that outlived its build must die
         * loudly, not append into an orphaned record list.
         */
        boolean closed;
        final List<Runnable> rollbackActions = new ArrayList<>();

        private final List<byte[]> records = new ArrayList<>();

        // This transaction's plain text writes, so a widget made rich after
        // its text seeds its mirror with that text, as the core's does.
        private final Map<Long, String> plainTexts = new HashMap<>();

        /**
         * THE ONE CHOKEPOINT: the only place that appends to a
         * transaction, so the liveness check cannot be forgotten at a
         * new callsite. A write through a Tx that outlived its build
         * vanishes with no error (tools/check-tx-liveness.py).
         */
        private void emit(byte[] record) {
            alive();
            flushPatchIf();
            records.add(record);
        }

        /** A patchIf chain still gathering its setters
         * (docs/network-images-plan.md N7): sent as ONE record before the
         * transaction's next record, or when its build ends. */
        private PatchIfRecord pendingIf;

        PatchIfRecord openPatchIf(Collection c, Object key, int guardField, Object guard,
                boolean holds) {
            alive();
            flushPatchIf();
            pendingIf = new PatchIfRecord(c, key, guardField, guard, holds);
            return pendingIf;
        }

        void patchIfSet(PatchIfRecord p, int field, Object wire, Object model) {
            if (pendingIf != p) {
                throw new IllegalStateException(
                        "kaya: a patchIf chain is one statement — its record was already sent "
                                + "when the transaction's next record was; chain every set on "
                                + "the patchIf call");
            }
            alive();
            p.fields.add((long) field);
            p.values.add(wire);
            if (p.holds) {
                modelSet(p.c.id, p.c.path, p.key, model);
            }
        }

        void flushPatchIf() {
            PatchIfRecord p = pendingIf;
            if (p == null) {
                return;
            }
            pendingIf = null;
            emit(KayaWire.txCollectionPatchIf(p.c.id, p.c.path.toArray(), p.key, p.guardField,
                    0, p.guard, p.fields.toArray(), p.values.toArray()));
            if (p.holds) {
                recomputeDerived(p.c);
            }
        }

        /**
         * The head-of-batch undo marker, or null. Held apart from
         * {@code records} rather than inserted at index 0, because
         * {@link #emit} must stay the one and only append (a second
         * append would skip the liveness check — see
         * tools/check-tx-liveness.py). Prepended by {@link #submitIfAny}.
         */
        private byte[] undoGroup;

        /**
         * Make this transaction ONE undoable step, under {@code label}
         * (docs/undo-plan.md D2, D8). Callable anywhere in the chain; the
         * marker still rides at the head of the batch. WHAT A GROUP MAY
         * HOLD is the reactive half — signal writes and collection
         * deltas, plus focus, which is permitted and not restored.
         * Anything else fails at apply, naming the op.
         */
        public void undoable(String label) {
            undoableIn(0, label);
        }

        /**
         * {@link #undoable} against an auxiliary window's ledger: each
         * window has its own history.
         */
        public void undoableIn(long window, String label) {
            alive();
            if (undoGroup != null) {
                throw new IllegalStateException(
                        "kaya: this transaction is already an undo group — one name per step");
            }
            undoGroup = KayaWire.txUndoGroup(window, label);
        }

        /**
         * A Tx is valid ONLY inside the build or handler that made it,
         * on the app thread. To mutate from anywhere else, post.
         */
        void alive() {
            if (closed) {
                throw new IllegalStateException(
                        "kaya: transaction is over — a Tx is only usable inside the build or "
                                + "handler that created it; to mutate from a background thread "
                                + "use App.post");
            }
            requireAppThread();
        }

        // How to undo this transaction's model edits: a snapshot per
        // touched collection, taken on first touch.
        private final Map<Long, List<Instance>> journal = new HashMap<>();

        // Deriveds registered in this transaction: promoted to the app
        // registry on submit, abandoned with a rolled-back Tx (their
        // signals were never created).
        private final List<Map.Entry<Long, Consumer<Tx>>> pendingDerived = new ArrayList<>();

        void registerDerived(long coll, Consumer<Tx> recompute) {
            pendingDerived.add(Map.entry(coll, recompute));
        }

        /** How an undo's wire fields become this collection's model
         * value; see {@link KayaApp#absorbUndo}. Registered at
         * declaration, unconditionally — collection ids are never
         * reused, so a rolled-back build leaves a decoder nothing can
         * name. */
        void registerRebuild(
                long coll, java.util.function.BiFunction<Integer, List<Object>, Object> decoder) {
            rebuild.put(coll, decoder);
        }

        /** Every derived signal rooted at this collection, recomputed
         * and written into this transaction. Deriveds hang off root
         * handles, so nested-instance mutations cannot change their
         * input. */
        private void recomputeDerived(Collection c) {
            if (!c.path.isEmpty()) {
                return;
            }
            for (Consumer<Tx> recompute : derived.getOrDefault(c.id, java.util.Collections.emptyList())) {
                recompute.accept(this);
            }
            for (Map.Entry<Long, Consumer<Tx>> entry : pendingDerived) {
                if (entry.getKey() == c.id) {
                    entry.getValue().accept(this);
                }
            }
        }

        void submitIfAny() {
            if (openTraces != 0) {
                openTraces = 0;
                // The open For also left the template-scope counter and
                // the binding stack armed; stuck state would poison
                // later reads and later Fors.
                tplDepth = 0;
                openFors.clear();
                throw new IllegalStateException(
                        "kaya: a For never closed its template — a rows value that"
                                + " was never looped, or a loop left early"
                                + " (break/return). Every rows(...) runs its one pass.");
            }
            for (Map.Entry<Long, Consumer<Tx>> entry : pendingDerived) {
                derived.computeIfAbsent(entry.getKey(), k -> new ArrayList<>()).add(entry.getValue());
            }
            pendingDerived.clear();
            // The pending link-route declarations go FIRST, in
            // declaration order (docs/app-links-plan.md §4; Rust's
            // PENDING_ROUTES drained head-first by Tx::commit is the
            // shape). Ahead of the undo marker too: the marker leads the
            // BATCH, which is assembled below.
            if (!pendingRecords.isEmpty()) {
                records.addAll(0, pendingRecords);
                pendingRecords.clear();
            }
            if (undoGroup != null) {
                // THE MARKER LEADS THE BATCH. A transaction is a bare
                // list with no header, so per-transaction metadata has
                // nowhere else to live and head-of-batch is the one
                // position that cannot be ambiguous — the core refuses
                // it anywhere else.
                byte[][] batch = new byte[records.size() + 1][];
                batch[0] = undoGroup;
                for (int i = 0; i < records.size(); i++) {
                    batch[i + 1] = records.get(i);
                }
                KayaRing.submit(KayaWire.tx(batch));
                return;
            }
            if (!records.isEmpty()) {
                KayaRing.submit(KayaWire.tx(records.toArray(new byte[0][])));
            }
        }

        void rollback() {
            for (int i = rollbackActions.size() - 1; i >= 0; i--) rollbackActions.get(i).run();
            openTraces = 0;
            // App state, not tx state: an aborted build is abandoned
            // but the app continues, and a stuck counter would poison
            // every later mirror read.
            tplDepth = 0;
            parents.clear();
            openFors.clear();
            model.putAll(journal);
        }

        private void touch(long coll) {
            if (journal.containsKey(coll)) {
                return;
            }
            List<Instance> snapshot = new ArrayList<>();
            for (Instance instance : model.getOrDefault(coll, java.util.Collections.emptyList())) {
                snapshot.add(instance.copy());
            }
            journal.put(coll, snapshot);
        }

        private void modelSet(long coll, List<Object> path, Object key, Object value) {
            touch(coll);
            Instance instance = instanceOf(coll, path);
            if (instance == null) {
                instance = new Instance(path);
                model.computeIfAbsent(coll, k -> new ArrayList<>()).add(instance);
            }
            for (int i = 0; i < instance.entries.size(); i++) {
                if (java.util.Objects.equals(instance.entries.get(i).key, key)) {
                    instance.entries.set(i, new Entry(key, value));
                    return;
                }
            }
            instance.entries.add(new Entry(key, value));
        }

        private void modelRemove(long coll, List<Object> path, Object key) {
            touch(coll);
            Instance instance = instanceOf(coll, path);
            if (instance != null) {
                instance.entries.removeIf(e -> java.util.Objects.equals(e.key, key));
            }
            // The core tears down the copy, taking descendant collection
            // instances with it; the model follows.
            List<Object> prefix = new ArrayList<>(path);
            prefix.add(key);
            purgeChildren(coll, prefix);
        }

        private void modelMove(long coll, List<Object> path, Object key, Object[] before) {
            touch(coll);
            Instance instance = instanceOf(coll, path);
            // The same checks the scene makes, made where the guest
            // can see the stack: a missing key or anchor is a guest
            // bug, never a fallback. Both validated before anything
            // mutates.
            int pos = -1;
            if (instance != null) {
                for (int i = 0; i < instance.entries.size(); i++) {
                    if (java.util.Objects.equals(instance.entries.get(i).key, key)) {
                        pos = i;
                        break;
                    }
                }
            }
            if (pos < 0) {
                throw new IllegalStateException("kaya: move of missing key " + key);
            }
            if (before.length > 0) {
                boolean found = false;
                for (Entry entry : instance.entries) {
                    if (java.util.Objects.equals(entry.key, before[0])) {
                        found = true;
                        break;
                    }
                }
                if (!found) {
                    throw new IllegalStateException("kaya: move before missing key " + before[0]);
                }
            }
            Entry entry = instance.entries.remove(pos);
            int at = instance.entries.size();
            if (before.length > 0) {
                for (int i = 0; i < instance.entries.size(); i++) {
                    if (java.util.Objects.equals(instance.entries.get(i).key, before[0])) {
                        at = i;
                        break;
                    }
                }
            }
            instance.entries.add(at, entry);
        }

        private List<Object> keysOf(Collection c) {
            List<Object> keys = new ArrayList<>();
            Instance instance = instanceOf(c.id, c.path);
            if (instance != null) {
                for (Entry entry : instance.entries) {
                    keys.add(entry.key);
                }
            }
            return keys;
        }

        private void purgeChildren(long coll, List<Object> prefix) {
            for (long kid : childCollections.getOrDefault(coll, java.util.Collections.emptyList())) {
                touch(kid);
                List<Instance> instances = model.get(kid);
                if (instances != null) {
                    instances.removeIf(i -> i.path.size() >= prefix.size()
                            && i.path.subList(0, prefix.size()).equals(prefix));
                }
                purgeChildren(kid, prefix);
            }
        }

        public <V> Signal<V> signal(V initial) {
            Signal<V> s = new Signal<>(++signals);
            emit(KayaWire.txCreateSignal(s.id, KayaRecords.scalarWire(initial)));
            return s;
        }

        public <V> void write(Signal<V> s, V value) {
            emit(KayaWire.txWriteSignal(s.id, KayaRecords.scalarWire(value)));
        }

        public Widget widget(int kind) {
            Widget w = new Widget(++widgets, this);
            emit(KayaWire.txCreateWidget(w.id, kind));
            autoParent(w.id);
            return w;
        }

        // The current ambient parent (0 when the scope roots itself:
        // template bodies, or no open container).
        long currentParent() {
            return parents.isEmpty() ? 0 : parents.get(parents.size() - 1);
        }

        void autoParent(long id) {
            long p = currentParent();
            if (p != 0) {
                emit(KayaWire.txAddChild(p, id));
            }
        }

        /**
         * A widget's text: a label's caption, a button's title, and —
         * on the uncontrolled text widgets — the "open a document into
         * the editor" write. ONE WRITE, NOT A BINDING: the field hands
         * the text back to the user, who owns it from that moment, and
         * answers with its ordinary change occurrence. A write that
         * CHANGES the text drops whatever the app declared over it (see
         * {@link #highlightRanges}) and spends the field's native undo
         * history.
         */
        public void setText(Widget w, String text) {
            emit(KayaWire.txSetText(w.id, text));
            plainTexts.put(w.id, text);
            mirrorText(w.id, text);
        }

        void mirrorRich(long widget) {
            documents.putIfAbsent(widget, new Document(plainTexts.getOrDefault(widget, "")));
        }

        public void setChecked(Widget w, boolean checked) {
            emit(KayaWire.txSetChecked(w.id, checked));
        }

        /**
         * Set a widget's flex weight within its row/column: 0 is
         * natural size, positive weights divide the container's leftover
         * main-axis space in proportion (Prop::Grow in the core).
         */
        public void setGrow(Widget w, double weight) {
            emit(KayaWire.txSetGrow(w.id, weight));
        }

        /** How a video view fits its picture (docs/media-plan.md §3). */
        public void setFit(Widget video, Fit fit) {
            emit(KayaWire.txSetFit(video.id, fit.wire));
        }

        /** An image's phase (docs/network-images-plan.md N2). */
        public void setPhase(Widget image, ImagePhase phase) {
            emit(KayaWire.txSetPhase(image.id, phase.wire));
        }

        public void setPhase(Widget image, Signal<ImagePhase> s) {
            emit(KayaWire.txBindPhase(image.id, s.id));
        }

        /** The width:height ratio of a video view's box, whatever its
         * picture's shape; {@link #setFit} places the picture in it. */
        public void setAspect(Widget video, int width, int height) {
            emit(KayaWire.txSetAspect(video.id, aspectWire(width, height)));
        }

        /**
         * Whether a widget spans its container's cross axis — a column's
         * width, a row's height — whatever the container's align
         * (docs/layout-knobs-plan.md §1). Unset, the kind's own default
         * holds.
         */
        public void setFill(Widget w, boolean on) {
            emit(KayaWire.txSetFill(w.id, on));
        }

        /** Where an overlay sits in its layers container's box (docs/layering-plan.md LY3). */
        public void setPlace(Widget w, Place place) {
            emit(KayaWire.txSetPlace(w.id, place.wire));
        }

        /**
         * THE GRID THAT FITS (docs/layout-knobs-plan.md §3): as many
         * columns as fit this grid's width at {@code minWidth} DIP each,
         * sharing the extra. An explicit columnsWhen still wins while
         * its class holds.
         */
        public void setColumnsAuto(Widget w, double minWidth) {
            emit(KayaWire.txSetColumns(w.id, 0));
            emit(KayaWire.txSetMinColumnWidth(w.id, minWidth));
        }

        /**
         * A ROW THAT FLOWS (docs/layout-knobs-plan.md §2): children keep
         * their natural size and move onto the next line when the row
         * runs out of width, leading-aligned, the row's spacing on both
         * axes. Rows only, and no child of a wrapping row may grow.
         */
        public void setWrap(Widget w, boolean on) {
            emit(KayaWire.txSetWrap(w.id, on));
        }

        /**
         * A container's inter-child gap (main axis, DIP; the
         * normalized default is 8). Containers only — the scene
         * rejects it anywhere else.
         */
        public void setSpacing(Widget w, double gap) {
            emit(KayaWire.txSetSpacing(w.id, gap));
        }

        /**
         * A container's own padding: DIP between its bounds and its
         * children, uniform on all four sides — the window inset one
         * level down (docs/styling-plan.md D3). Containers only.
         */
        public void setInset(Widget w, double pad) {
            emit(KayaWire.txSetInset(w.id, pad));
        }

        /** The inset pair: the top and bottom, then the leading and
         * trailing sides, CSS padding's two-value form
         * (docs/styling-plan.md D3). */
        public void setInset(Widget w, double vertical, double horizontal) {
            emit(KayaWire.txSetInset(w.id, vertical));
            emit(KayaWire.txSetInsetX(w.id, horizontal));
        }

        /**
         * A container's cross-axis child placement. Containers only;
         * baseline is rows-only — the scene rejects misuse at the
         * root.
         */
        public void setAlign(Widget w, Align align) {
            emit(KayaWire.txSetAlign(w.id, align.wire));
        }

        /**
         * A row or column filled with a platform tint: kaya chooses the
         * fill, the corner radius, the inset (unless setInset set one)
         * and the foreground of what sits inside (docs/tints-plan.md T2).
         */
        public void setFilled(Widget w, Tint tint) {
            emit(KayaWire.txSetFilled(w.id, tint.wire));
        }

        /** A row or column's ground fading from {@code color}, clamped by
         * the core for the appearance's text, into the platform's window
         * ground (docs/styling-pass-plan.md Y2); {@link KayaApp#imageDominant}
         * is the usual colour. */
        /** A row or column filled with the app's own colour, kaya choosing
         * the text colour on it (docs/looks-plan.md §3.2). */
        public void setFilledColor(Widget w, Color color) {
            emit(KayaWire.txSetFilled(w.id, KayaWire.TINT_COLOR));
            emit(KayaWire.txSetColor(w.id, color.r(), color.g(), color.b(), color.a()));
        }

        public void setFilledColor(Widget w, Signal<Color> s) {
            emit(KayaWire.txSetFilled(w.id, KayaWire.TINT_COLOR));
            emit(KayaWire.txBindColor(w.id, s.id));
        }

        public void setGroundGradient(Widget w, Color color) {
            emit(KayaWire.txSetGround(w.id, KayaWire.GROUND_GRADIENT));
            emit(KayaWire.txSetColor(w.id, color.r(), color.g(), color.b(), color.a()));
        }

        public void setGroundGradient(Widget w, Signal<Color> s) {
            emit(KayaWire.txSetGround(w.id, KayaWire.GROUND_GRADIENT));
            emit(KayaWire.txBindColor(w.id, s.id));
        }

        /** A row or column covered by a picture (docs/styling-pass-plan.md
         * Y3); text over it sits inside a container filled with
         * {@link Tint#OVERLAY}. */
        public void setGroundImage(Widget w, byte[] bytes) {
            emit(KayaWire.txSetGround(w.id, KayaWire.GROUND_IMAGE));
            setSource(w, bytes);
        }

        public void setGroundImage(Widget w, Signal<byte[]> s) {
            emit(KayaWire.txSetGround(w.id, KayaWire.GROUND_IMAGE));
            bindSource(w, s);
        }

        /** An image's clip (docs/styling-pass-plan.md Y6). */
        public void setShape(Widget image, Shape shape) {
            emit(KayaWire.txSetShape(image.id, shape.wire));
        }

        /** A label in a tint's standalone colour (docs/styling-pass-plan.md Y7). */
        public void setTint(Widget label, Tint tint) {
            emit(KayaWire.txSetTint(label.id, tint.wire));
        }

        public void setTint(Widget label, Signal<Tint> s) {
            emit(KayaWire.txBindTint(label.id, s.id));
        }

        /** An activatable container's selected surface: the app's state,
         * written where it wants it (docs/styling-pass-plan.md Y4). */
        public void setSelected(Widget w, boolean on) {
            emit(KayaWire.txSetSelected(w.id, on));
        }

        public void setSelected(Widget w, Signal<Boolean> s) {
            emit(KayaWire.txBindSelected(w.id, s.id));
        }

        /** A widget off the screen and out of the layout, its state kept:
         * `when` controls existence, `hidden` controls space (DESIGN.md,
         * Structural operators). */
        public void setHidden(Widget w, boolean on) {
            emit(KayaWire.txSetHidden(w.id, on));
        }

        public void setHidden(Widget w, Signal<Boolean> s) {
            emit(KayaWire.txBindHidden(w.id, s.id));
        }

        /** This row or column takes a click as a whole
         * (docs/styling-pass-plan.md Y4): a button to assistive technology,
         * the platform's press, hover and selected surface. Declaring it
         * and registering the handler are one act. */
        public void onActivate(Widget w, Consumer<Tx> handler) {
            emit(KayaWire.txSetActivatable(w.id, true));
            widgetActivates.put(w.id, handler);
        }

        /** The user picked this row or column (docs/styling-pass-plan.md Y4,
         * AMENDED 2026-10-17); activatable in the same act. The app writes
         * {@code selected} itself. */
        public void onSelect(Widget w, Consumer<Tx> handler) {
            emit(KayaWire.txSetActivatable(w.id, true));
            widgetSelects.put(w.id, handler);
        }

        /** An image's bound in points (docs/photo-attach-plan.md §2). */
        public void setMaxWidth(Widget w, double points) {
            emit(KayaWire.txSetMaxWidth(w.id, points));
        }

        public void setMaxHeight(Widget w, double points) {
            emit(KayaWire.txSetMaxHeight(w.id, points));
        }

        /** A textarea that grows with its text to {@code lines} lines
         * (docs/grow-lines-plan.md). */
        public void setMaxLines(Widget w, int lines) {
            emit(KayaWire.txSetMaxLines(w.id, lines));
        }

        /** A textarea that numbers its logical lines in a gutter beside the
         * text (docs/code-surface-plan.md G1). */
        public void setLineNumbers(Widget w, boolean on) {
            emit(KayaWire.txSetLineNumbers(w.id, on));
        }

        /** A label, entry or textarea in the platform's own monospaced face,
         * the family and never the size (docs/code-surface-plan.md M1). */
        public void setMonospaced(Widget w, boolean on) {
            emit(KayaWire.txSetMonospaced(w.id, on));
        }

        /** A label, entry or textarea in an installed family by name, the
         * user's pick from {@link KayaApp#onFontFamilies}; a family the
         * platform does not have falls back to the role. Empty unsets it
         * (docs/code-surface-plan.md M2). */
        public void setFamily(Widget w, String name) {
            emit(KayaWire.txSetFamily(w.id, name));
        }

        /** A label, entry or textarea at that multiple of the size the
         * platform gives it, 0.5 to 3 (docs/code-surface-plan.md S1). */
        public void setTextScale(Widget w, double scale) {
            emit(KayaWire.txSetTextScale(w.id, scale));
        }

        /** Ask for the installed font families, answered once by
         * {@link KayaApp#onFontFamilies} (docs/code-surface-plan.md M3). */
        public void listFontFamilies() {
            emit(KayaWire.txListFontFamilies());
        }

        /** A label, entry or textarea at a face weight, the OpenType class 1
         * to 1000; a weight the family lacks is matched and a missing bold
         * synthesized (docs/font-picker-plan.md §2.3). */
        public void setFontWeight(Widget w, int weight) {
            emit(KayaWire.txSetFontWeight(w.id, weight));
        }

        /** A label, entry or textarea slanted, synthesized where the family
         * has no slanted face. */
        public void setFontItalic(Widget w, boolean on) {
            emit(KayaWire.txSetFontItalic(w.id, on));
        }

        /** A label, entry or textarea at a face width, 1 to 9 (5 normal). */
        public void setFontWidth(Widget w, int width) {
            emit(KayaWire.txSetFontWidth(w.id, width));
        }

        /** Ask for one installed family's faces, answered once by
         * {@link KayaApp#onFontFaces} (docs/font-picker-plan.md §4.4). */
        public void listFontFaces(String family) {
            emit(KayaWire.txListFontFaces(family));
        }

        /** A scroll that keeps its end in view while its content grows
         * (docs/follow-end-plan.md). */
        public void setFollowsEnd(Widget w, boolean on) {
            emit(KayaWire.txSetFollowsEnd(w.id, on));
        }

        /**
         * A container's arrangement axis (the creation kind's own is
         * the default — row horizontal, column vertical). Containers
         * only, and the widget stays addressable by its CREATION kind
         * (docs/adaptive-layout-plan.md D2).
         */
        public void setAxis(Widget w, Axis axis) {
            emit(KayaWire.txSetAxis(w.id, axis.wire));
        }

        /**
         * The one-prop breakpoint {@link Widget#stackWhen} declares, on
         * the primary window: setters are count triples flat — widgets,
         * then props, then values, thirds by position. PRIVATE, like
         * {@link #sizePolicy}: a guest never names the prop number.
         */
        private void stackWhen(long widget, SizeClass when) {
            emit(KayaWire.txCreateBreakpoint(0, when.wire, 1, new Object[] {
                widget, (long) KayaWire.PROP_AXIS, (long) KayaWire.AXIS_VERTICAL }));
        }

        /**
         * The same one setter on a grid's column count, which rides as a
         * Double exactly as {@link KayaWire#txSetColumns} writes it.
         */
        private void columnsWhen(long widget, SizeClass when, int columns) {
            emit(KayaWire.txCreateBreakpoint(0, when.wire, 1, new Object[] {
                widget, (long) KayaWire.PROP_COLUMNS, (double) columns }));
        }

        /**
         * A widget's semantic emphasis (docs/styling-plan.md D4): what
         * it MEANS, which the platform spells in its own chrome. Each
         * variant fits one kind — the root refuses the misfits, naming
         * both sides.
         */
        public void setRole(Widget w, Role role) {
            emit(KayaWire.txSetRole(w.id, role.wire));
        }

        /** An icon-only button (docs/composer-plan.md §2). */
        public void setSymbol(Widget w, Symbol symbol) {
            emit(KayaWire.txSetSymbol(w.id, symbol.wire));
        }

        /** A symbol button draws its title beside the glyph rather than in
         * its place (docs/composer-plan.md §2). */
        public void setTitled(Widget w, boolean on) {
            emit(KayaWire.txSetTitled(w.id, on));
        }

        /**
         * A widget's accessibility IDENTIFIER: a stable authored key
         * that assistive tooling and UI automation address it by, and
         * which is NEVER spoken. Universal — every kind carries one.
         */
        public void setA11yId(Widget w, String id) {
            emit(KayaWire.txSetA11yId(w.id, id));
        }

        /**
         * What an assistive client SPEAKS for a widget. Universal, and
         * separate from the identifier. Leave it unset to keep what the
         * platform derives from the control's own content; setting it
         * OVERRIDES that.
         */
        public void setA11yLabel(Widget w, String label) {
            emit(KayaWire.txSetA11yLabel(w.id, label));
        }

        /**
         * What ACTIVATING this widget does — the platforms' hint (Apple
         * defines it as the result of performing an action; Android
         * carries it as the click action's label). Write a VERB PHRASE.
         * Activation kinds only; the root rejects it elsewhere.
         */
        public void setA11yHint(Widget w, String hint) {
            emit(KayaWire.txSetA11yHint(w.id, hint));
        }

        /**
         * The SIGNAL-SOURCED forms of the trio: a spoken name that
         * follows app state, spelled as bindText is (docs/deferred.md,
         * the live-zone a11y entry).
         */
        public void setA11yId(Widget w, Signal<String> s) {
            emit(KayaWire.txBindA11yId(w.id, s.id));
        }

        public void setA11yLabel(Widget w, Signal<String> s) {
            emit(KayaWire.txBindA11yLabel(w.id, s.id));
        }

        public void setA11yHint(Widget w, Signal<String> s) {
            emit(KayaWire.txBindA11yHint(w.id, s.id));
        }

        /**
         * A widget's HELP TEXT: one short sentence saying what the
         * control is or does (docs/tooltip-plan.md T1). Universal. The
         * platform picks the surface — a tooltip on the desktops, nothing
         * visible on the iPhone — and hands the text to its assistive
         * reader; an authored hint wins the hint slot (T3).
         */
        public void setHelp(Widget w, String text) {
            emit(KayaWire.txSetHelp(w.id, text));
        }

        public void setHelp(Widget w, Signal<String> s) {
            emit(KayaWire.txBindHelp(w.id, s.id));
        }

        /**
         * The PROMPT a text field shows while it is empty
         * (docs/search-plan.md S3): the platform's own placeholder,
         * never part of the text and never emitted. Entry, textarea and
         * search only, checked at the root.
         */
        public void setPlaceholder(Widget w, String text) {
            emit(KayaWire.txSetPlaceholder(w.id, text));
        }

        public void setPlaceholder(Widget w, Signal<String> s) {
            emit(KayaWire.txBindPlaceholder(w.id, s.id));
        }

        /**
         * What an entry or secure field holds, so the platform's password
         * manager, one-time-code autofill and keyboard can act on it
         * (docs/autofill-plan.md A1).
         */
        public void setContentType(Widget w, ContentType content) {
            emit(KayaWire.txSetContentType(w.id, Objects.requireNonNull(content,
                    "kaya: setContentType takes a ContentType; NONE takes the hint away").wire));
        }

        /** Whether a secure field shows its text (docs/reveal-plan.md V1);
         * the write never echoes as a toggle. */
        public void setRevealed(Widget w, boolean on) {
            emit(KayaWire.txSetRevealed(w.id, on));
        }

        /** An expander's second header line (docs/expander-plan.md K3);
         * empty draws none. */
        public void setSummary(Widget w, String text) {
            emit(KayaWire.txSetSummary(w.id, text));
        }

        public void setSummary(Widget w, Signal<String> s) {
            emit(KayaWire.txBindSummary(w.id, s.id));
        }

        /** Whether an expander's body shows (docs/expander-plan.md K4); the
         * write never echoes, and the user's own activation of the header
         * reaches {@link KayaApp#onToggle(Widget, BiConsumer)}. */
        public void setExpanded(Widget w, boolean on) {
            emit(KayaWire.txSetExpanded(w.id, on));
        }

        public void setExpanded(Widget w, Signal<Boolean> s) {
            emit(KayaWire.txBindExpanded(w.id, s.id));
        }

        /** Gives a secure field its own show/hide toggle; each flip reaches
         * {@link KayaApp#onToggle(Widget, BiConsumer)} (docs/reveal-plan.md V2). */
        public void setRevealable(Widget w) {
            emit(KayaWire.txSetRevealable(w.id, true));
        }

        /** An image, video view or canvas bleeds to the window's edge
         * (docs/safe-area-plan.md A3); live zone only (A16). */
        public void setBleed(Widget w) {
            emit(KayaWire.txSetBleed(w.id, true));
        }

        /**
         * The DESTINATION a {@link Role#LINK} label opens
         * (docs/tasks-s2-plan.md T3): the platform's own opener takes
         * it and nothing is emitted.
         */
        public void setHref(Widget w, String url) {
            emit(KayaWire.txSetHref(w.id, url));
        }

        public void setHref(Widget w, Signal<String> s) {
            emit(KayaWire.txBindHref(w.id, s.id));
        }

        public void bindChecked(Widget w, Signal<Boolean> s) {
            emit(KayaWire.txBindChecked(w.id, s.id));
        }

        public void bindText(Widget w, Signal<String> s) {
            emit(KayaWire.txBindText(w.id, s.id));
        }

        /**
         * Point an image at encoded bytes (PNG, JPEG, ...): registers
         * them with the core now — one copy into core memory; the u64
         * handle is consumed by this transaction's submit, so the
         * caller's array is free to change the moment this returns.
         * Handles are single-submit: setting again re-registers.
         */
        public void setSource(Widget w, byte[] source) {
            emit(KayaWire.txSetSource(w.id, KayaRing.blobRegister(source)));
        }

        public void bindSource(Widget w, Signal<byte[]> s) {
            emit(KayaWire.txBindSource(w.id, s.id));
        }

        // Construction sugar: a container takes its body, hands it
        // the container's own handle, and parents everything declared
        // inside it (the ambient stack). The body that ANSWERS
        // something comes back as a Built<R> carrying both — the chain
        // family's shape (DESIGN.md, Binding conventions).
        // Statement position is the point: a for-each over a generated
        // row trace stands between siblings. Handler registration
        // stays explicit (app.onClick), the Java idiom.
        public Widget column(java.util.function.Consumer<Widget> body) {
            return containerOf(KayaWire.KIND_COLUMN, body);
        }

        public <R> Built<R> column(java.util.function.Function<Widget, R> body) {
            return containerOf(KayaWire.KIND_COLUMN, body);
        }

        public Widget row(java.util.function.Consumer<Widget> body) {
            return containerOf(KayaWire.KIND_ROW, body);
        }

        public <R> Built<R> row(java.util.function.Function<Widget, R> body) {
            return containerOf(KayaWire.KIND_ROW, body);
        }

        /**
         * LAYERS (docs/layering-plan.md): the body's first child is the
         * base, laid out as it would be alone in this container's place;
         * every later child is drawn over it, placed in the base's box by
         * {@link #setPlace} at this container's inset, and takes every tap
         * in its own box.
         */
        public Widget layers(java.util.function.Consumer<Widget> body) {
            return containerOf(KayaWire.KIND_LAYERS, body);
        }

        public <R> Built<R> layers(java.util.function.Function<Widget, R> body) {
            return containerOf(KayaWire.KIND_LAYERS, body);
        }

        /** A scroll viewport over EXACTLY ONE child (declare it in the
         * body; the scene rejects a second), vertical unless chained
         * .axis(Axis.HORIZONTAL). Chain .grow(1)
         * so the enclosing track CONSTRAINS it — an unconstrained
         * viewport hugs its content and nothing overflows. */
        public Widget scroll(java.util.function.Consumer<Widget> body) {
            return containerOf(KayaWire.KIND_SCROLL, body);
        }

        public <R> Built<R> scroll(java.util.function.Function<Widget, R> body) {
            return containerOf(KayaWire.KIND_SCROLL, body);
        }

        /** A grid laying its children out row-major into columns
         * columns — each column takes its NATURAL width, aligned
         * across rows (the thing nested rows cannot express). */
        public Widget grid(int columns, java.util.function.Consumer<Widget> body) {
            return gridOf(columns, w -> {
                body.accept(w);
                return null;
            }).id();
        }

        public <R> Built<R> grid(int columns, java.util.function.Function<Widget, R> body) {
            return gridOf(columns, body);
        }

        private <R> Built<R> gridOf(int columns, java.util.function.Function<Widget, R> body) {
            Widget parent = widget(KayaWire.KIND_GRID);
            emit(KayaWire.txSetColumns(parent.id, columns));
            parents.add(parent.id);
            try {
                return new Built<>(parent, body.apply(parent));
            } finally {
                parents.remove(parents.size() - 1);
            }
        }

        /** A LABELLED ROW (docs/forms-plan.md): the label names the one
         * control the body declares, with an optional trailing button
         * after it. A column of nothing but these renders as the
         * platform's form. */
        public Widget labeled(String label, java.util.function.Consumer<Widget> body) {
            return labeledOf(() -> label(label), body);
        }

        public <R> Built<R> labeled(String label, java.util.function.Function<Widget, R> body) {
            return labeledOf(() -> label(label), body);
        }

        public Widget labeled(Signal<String> label, java.util.function.Consumer<Widget> body) {
            return labeledOf(() -> label(label), body);
        }

        public <R> Built<R> labeled(
                Signal<String> label, java.util.function.Function<Widget, R> body) {
            return labeledOf(() -> label(label), body);
        }

        private Widget labeledOf(Runnable name, java.util.function.Consumer<Widget> body) {
            return labeledOf(name, w -> {
                body.accept(w);
                return null;
            }).id();
        }

        private <R> Built<R> labeledOf(
                Runnable name, java.util.function.Function<Widget, R> body) {
            Widget parent = widget(KayaWire.KIND_LABELED);
            parents.add(parent.id);
            name.run();
            try {
                return new Built<>(parent, body.apply(parent));
            } finally {
                parents.remove(parents.size() - 1);
            }
        }

        /** An EXPANDER (docs/expander-plan.md): the header the user
         * activates, the body its children, laid out as a column and kept
         * alive while collapsed. Chain summary, symbol and expanded; the
         * user's toggle reaches {@link KayaApp#onToggle(Widget, BiConsumer)}. */
        public Widget expander(String text, java.util.function.Consumer<Widget> body) {
            return expanderOf(w -> setText(w, text), body);
        }

        public <R> Built<R> expander(String text, java.util.function.Function<Widget, R> body) {
            return expanderOf(w -> setText(w, text), body);
        }

        public Widget expander(Signal<String> text, java.util.function.Consumer<Widget> body) {
            return expanderOf(w -> emit(KayaWire.txBindText(w.id, text.id)), body);
        }

        public <R> Built<R> expander(
                Signal<String> text, java.util.function.Function<Widget, R> body) {
            return expanderOf(w -> emit(KayaWire.txBindText(w.id, text.id)), body);
        }

        private Widget expanderOf(
                Consumer<Widget> header, java.util.function.Consumer<Widget> body) {
            return expanderOf(header, w -> {
                body.accept(w);
                return null;
            }).id();
        }

        private <R> Built<R> expanderOf(
                Consumer<Widget> header, java.util.function.Function<Widget, R> body) {
            Built<R> built = containerOf(KayaWire.KIND_EXPANDER, body);
            header.accept(built.id());
            return built;
        }

        /** A spacer: PURE SUGAR for an empty grown column — it
         * consumes the leftover main-axis space between its
         * siblings. */
        public Widget spacer() {
            Widget w = widget(KayaWire.KIND_COLUMN);
            emit(KayaWire.txSetGrow(w.id, 1.0));
            return w;
        }

        private Widget containerOf(int kind, java.util.function.Consumer<Widget> body) {
            return containerOf(kind, (java.util.function.Function<Widget, Void>) w -> {
                body.accept(w);
                return null;
            }).id();
        }

        private <R> Built<R> containerOf(
                int kind, java.util.function.Function<Widget, R> body) {
            Widget parent = widget(kind);
            parents.add(parent.id);
            try {
                return new Built<>(parent, body.apply(parent));
            } finally {
                parents.remove(parents.size() - 1);
            }
        }

        public Widget button(String text) {
            Widget w = widget(KayaWire.KIND_BUTTON);
            setText(w, text);
            return w;
        }

        /** A button with its caption and click handler — the Swing
         * JButton(Action) shape. */
        public Widget button(String text, Consumer<Tx> onClick) {
            Widget w = button(text);
            KayaApp.this.onClick(w, onClick);
            return w;
        }

        /** A labeled checkbox with its toggle handler co-located
         * (null for none). */
        public Widget checkbox(String text, BiConsumer<Tx, Boolean> onToggle) {
            Widget w = widget(KayaWire.KIND_CHECKBOX);
            setText(w, text);
            if (onToggle != null) {
                KayaApp.this.onToggle(w, onToggle);
            }
            return w;
        }

        /** A progress bar: display-only, like label and image.
         * value is the determinate fraction (0..=1);
         * progressIndeterminate is the activity-mode arm. */
        public Widget progress(double value) {
            Widget w = widget(KayaWire.KIND_PROGRESS);
            emit(KayaWire.txSetValue(w.id, value));
            return w;
        }

        public Widget progressIndeterminate() {
            Widget w = widget(KayaWire.KIND_PROGRESS);
            emit(KayaWire.txSetIndeterminate(w.id, true));
            return w;
        }

        /**
         * A drawing surface. {@code viewbox} is the coordinate system
         * the ops are written in AND the canvas's natural size in points
         * (docs/canvas-plan.md §3.2). Declare what it draws with
         * {@link #draw}; until then it is present and empty.
         */
        public Widget canvas(Viewbox viewbox) {
            Widget w = widget(KayaWire.KIND_CANVAS);
            // Remembered so a redraw in a later handler need not repeat
            // it: the viewbox rides the DRAWING on the wire, not a prop.
            canvasViewboxes.put(w.id, viewbox);
            // A canvas is declared at its viewbox, empty, so its natural size is the viewbox before any drawing (docs/traps.md, a redraw canvas's natural size).
            draw(w, d -> { });
            return w;
        }

        /**
         * WHAT THIS CANVAS DOES WITH A TRACK THAT IS NOT ITS VIEWBOX
         * (docs/canvas-plan.md §3.2.1). PRIVATE: a guest never writes the
         * policy NUMBER, it declares {@link Widget#fixed} or a handler on
         * the canvas itself.
         */
        private void sizePolicy(long canvas, int policy) {
            emit(KayaWire.txSetSizePolicy(canvas, policy));
        }

        /**
         * The registration half of {@link Widget#onDraw} and
         * {@link Widget#onTick}. THE POLICY RECORD GOES FIRST: {@link
         * #emit} is where a closed or off-thread transaction throws, and
         * a handler registered before it is one the core never asks for.
         */
        private void registerDraw(long canvas, int policy, TickHandler f) {
            sizePolicy(canvas, policy);
            canvasDraws.put(canvas, f);
        }

        /**
         * DECLARE the whole drawing on a canvas, replacing whatever was
         * declared before. The lambda reads as immediate-mode drawing and
         * records: one atomic record is submitted when it returns.
         */
        public void draw(Widget w, Consumer<Draw> body) {
            Viewbox viewbox = canvasViewboxes.get(w.id);
            if (viewbox == null) {
                throw new IllegalArgumentException(
                        "kaya: draw on a widget that is not a canvas this app declared "
                        + "— a drawing is a declaration against the canvas it draws on "
                        + "(docs/canvas-plan.md §2.1)");
            }
            Draw d = new Draw(viewbox);
            body.accept(d);
            emit(KayaWire.txSetDrawing(w.id, viewbox.w, viewbox.h, d.ops.size(), 0,
                d.ops.toArray()));
        }

        /**
         * Re-declare ONE stamped copy's drawing: {@code node} is the
         * canvas template node and {@code keys} that copy's path,
         * outermost first. Empty keys re-declare the drawing every copy
         * is born with, which is what {@code Tpl.canvas} spells at
         * declaration time (docs/canvas-plan.md §3.1).
         */
        public void drawAt(Node node, List<Object> keys, Viewbox viewbox,
                Consumer<Draw> body) {
            Draw d = new Draw(viewbox);
            body.accept(d);
            // KEYS FIRST, then the op stream (KayaWire.txSetDrawing).
            Object[] values = new Object[keys.size() + d.ops.size()];
            for (int i = 0; i < keys.size(); i++) {
                values[i] = keys.get(i);
            }
            for (int i = 0; i < d.ops.size(); i++) {
                values[keys.size() + i] = d.ops.get(i);
            }
            emit(KayaWire.txSetDrawing(node.id, viewbox.w, viewbox.h, d.ops.size(),
                keys.size(), values));
        }

        /** A slider whose position binds a float signal: property
         * writes never echo an occurrence, so a handler's own writes
         * cannot loop back at it. */
        public Widget slider(double min, double max, Signal<Double> value,
                BiConsumer<Tx, Double> onChange) {
            Widget w = widget(KayaWire.KIND_SLIDER);
            emit(KayaWire.txSetMin(w.id, min));
            emit(KayaWire.txSetMax(w.id, max));
            emit(KayaWire.txBindValue(w.id, value.id));
            if (onChange != null) {
                KayaApp.this.onValueChanged(w, onChange);
            }
            return w;
        }

        /** A slider over min..max at value, with its change handler
         * co-located (null for none). */
        public Widget slider(double min, double max, double value,
                BiConsumer<Tx, Double> onChange) {
            Widget w = widget(KayaWire.KIND_SLIDER);
            emit(KayaWire.txSetMin(w.id, min));
            emit(KayaWire.txSetMax(w.id, max));
            emit(KayaWire.txSetValue(w.id, value));
            if (onChange != null) {
                KayaApp.this.onValueChanged(w, onChange);
            }
            return w;
        }

        public void setFormat(Widget widget, NumberFormat format) {
            emit(KayaWire.txSetFormat(widget.id, numberFormatWire(format)));
        }

        /** A number field at value (docs/number-field-plan.md), its commit
         * handler co-located (null for none): one call per commit
         * (Return, focus loss, a step), never per keystroke. */
        public Widget numberField(double value, BiConsumer<Tx, Double> onCommit) {
            Widget w = widget(KayaWire.KIND_NUMBER_FIELD);
            emit(KayaWire.txSetValue(w.id, value));
            if (onCommit != null) {
                KayaApp.this.onValueCommitted(w, onCommit);
            }
            return w;
        }

        /** A number field whose value binds a float signal; a write
         * never echoes. */
        public Widget numberField(Signal<Double> value, BiConsumer<Tx, Double> onCommit) {
            Widget w = widget(KayaWire.KIND_NUMBER_FIELD);
            emit(KayaWire.txBindValue(w.id, value.id));
            if (onCommit != null) {
                KayaApp.this.onValueCommitted(w, onCommit);
            }
            return w;
        }

        /** A date picker holding date, with its pick handler co-located
         * (null for none): the compact field that opens the platform's
         * calendar (docs/datetime-plan.md). min and max are the inclusive
         * range (null for none) and a pick past a bound lands on the
         * bound. */
        public Widget datePicker(LocalDate date, LocalDate min, LocalDate max,
                BiConsumer<Tx, LocalDate> onDate) {
            Widget w = widget(KayaWire.KIND_DATE_PICKER);
            dateBounds(w.id, min, max);
            emit(KayaWire.txSetDate(w.id, date.getYear(), date.getMonthValue(),
                    date.getDayOfMonth()));
            if (onDate != null) {
                KayaApp.this.onDate(w, onDate);
            }
            return w;
        }

        /** A date picker whose value binds a signal — the programmatic
         * write path. Property writes never echo. */
        public Widget datePicker(Signal<LocalDate> date, LocalDate min, LocalDate max,
                BiConsumer<Tx, LocalDate> onDate) {
            Widget w = widget(KayaWire.KIND_DATE_PICKER);
            dateBounds(w.id, min, max);
            emit(KayaWire.txBindDate(w.id, date.id));
            if (onDate != null) {
                KayaApp.this.onDate(w, onDate);
            }
            return w;
        }

        /** A colour picker holding color (docs/color-picker-plan.md), its
         * handler co-located (null for none): the platform's swatch,
         * opening its colour surface; each settled choice arrives once. */
        public Widget colorPicker(Color color, BiConsumer<Tx, Color> onColor) {
            Widget w = widget(KayaWire.KIND_COLOR_PICKER);
            emit(KayaWire.txSetColor(w.id, color.r(), color.g(), color.b(), color.a()));
            if (onColor != null) {
                KayaApp.this.onColor(w, onColor);
            }
            return w;
        }

        /** A colour picker whose value binds a signal; a write never
         * echoes. */
        public Widget colorPicker(Signal<Color> color, BiConsumer<Tx, Color> onColor) {
            Widget w = widget(KayaWire.KIND_COLOR_PICKER);
            emit(KayaWire.txBindColor(w.id, color.id));
            if (onColor != null) {
                KayaApp.this.onColor(w, onColor);
            }
            return w;
        }

        /** A media reader on {@code source} (docs/media-plan.md §8 ruling
         * 4): frames and peaks without a player. */
        public Reader reader(MediaSource source) {
            Reader reader = new Reader(++nextReader);
            emit(KayaWire.txOpenReader(reader.id(), source.value()));
            return reader;
        }

        private Read beginRead(Reader reader) {
            long read = ++nextRead;
            readsInFlight.put(reader.id(), read);
            rollbackActions.add(() -> {
                readsInFlight.remove(reader.id(), read);
                frameHandlers.remove(read);
                progressHandlers.remove(read);
                peaksHandlers.remove(read);
                doneHandlers.remove(read);
                readWaiters.remove(read);
            });
            return new Read(read);
        }

        /** One picture per time in {@code timesMs}, each heard through
         * {@link KayaApp#onFrame} and the read's end through
         * {@link KayaApp#onReadDone}. A bound of 0 is no bound on that
         * axis; the aspect is kept. One read in flight per reader. */
        public Read readFrames(Reader reader, long[] timesMs, int maxWidth, int maxHeight,
                FrameAccuracy accuracy) {
            Read read = beginRead(reader);
            long first = nextImage + 1;
            nextImage += timesMs.length;
            Object[] times = new Object[timesMs.length];
            for (int i = 0; i < timesMs.length; i++) {
                times[i] = timesMs[i];
            }
            emit(KayaWire.txReadFrames(reader.id(), read.id(), first, accuracy.wire,
                    maxWidth, maxHeight, times));
            return read;
        }

        /** The first audio track's peaks, a min/max pair per channel per
         * {@code samplesPerPair} frames: progress, then the peaks, then
         * the end. */
        public Read readPeaks(Reader reader, int samplesPerPair) {
            Read read = beginRead(reader);
            emit(KayaWire.txReadPeaks(reader.id(), read.id(), samplesPerPair));
            return read;
        }

        private void abandon(long reader, long read) {
            boolean added = abandonedReads.add(read);
            boolean wasInFlight = readsInFlight.remove(reader, read);
            rollbackActions.add(() -> {
                if (added) abandonedReads.remove(read);
                if (wasInFlight) readsInFlight.put(reader, read);
            });
        }

        /** Stop a read: it ends cancelled, and nothing else of it is
         * heard. */
        public void cancelRead(Reader reader, Read read) {
            alive();
            abandon(reader.id(), read.id());
            emit(KayaWire.txCancelRead(reader.id(), read.id()));
        }

        /** Forget a reader, cancelling its read in flight: that read is
         * heard only by its end. The images it answered with stay the
         * app's. */
        public void closeReader(Reader reader) {
            alive();
            Long read = readsInFlight.get(reader.id());
            if (read != null) {
                abandon(reader.id(), read);
            }
            emit(KayaWire.txCloseReader(reader.id()));
        }

        /** An image decoded by kaya from an asset or a picked file, heard
         * through {@link KayaApp#onImageLoaded}; a drawing may name it in
         * the same transaction. */
        public Image loadImage(MediaSource source) {
            Image image = new Image(++nextImage);
            emit(KayaWire.txLoadImage(image.id(), source.value()));
            return image;
        }

        public void releaseImage(Image image) {
            emit(KayaWire.txReleaseImage(image.id()));
        }

        /** The pictures at {@code timesMs} as one awaited read, in index
         * order, completed on the app thread outside any transaction.
         * Cancelling THIS future cancels the read and releases the images
         * it carried; a read cancelled under it or failed completes it
         * with a {@link ReadException}, its images released. */
        public CompletableFuture<List<Frame>> framesFuture(Reader reader, long[] timesMs,
                int maxWidth, int maxHeight, FrameAccuracy accuracy) {
            Read read = readFrames(reader, timesMs, maxWidth, maxHeight, accuracy);
            return awaitRead(reader, read, w -> {
                List<Frame> frames = new ArrayList<>(w.frames);
                frames.sort(java.util.Comparator.comparingInt(Frame::index));
                return List.copyOf(frames);
            });
        }

        /** The reader's peaks as one awaited read. */
        public CompletableFuture<Peaks> peaksFuture(Reader reader, int samplesPerPair) {
            Read read = readPeaks(reader, samplesPerPair);
            return awaitRead(reader, read, w -> w.peaks != null ? w.peaks
                    : new Peaks(0, samplesPerPair, 0, new short[0]));
        }

        private <T> CompletableFuture<T> awaitRead(Reader reader, Read read,
                java.util.function.Function<ReadWaiter<T>, T> answer) {
            if (tplDepth != 0) {
                throw new IllegalStateException("kaya: async reads cannot be requested inside a template body");
            }
            CompletableFuture<T> future = new CompletableFuture<>();
            ReadWaiter<T> waiter = new ReadWaiter<>(reader.id(), future, answer);
            readWaiters.put(read.id(), waiter);
            future.whenComplete((value, failure) -> {
                if (future.isCancelled()) {
                    queueAsync(() -> build((Consumer<Tx>) t -> t.abandonAwaited(reader.id(), read.id())));
                }
            });
            rollbackActions.add(() -> queueAsync(() -> future.completeExceptionally(
                    new IllegalStateException("kaya: read request transaction aborted"))));
            return future;
        }

        /** An awaiting future was cancelled: its read is cancelled and the
         * images it carried go back. */
        void abandonAwaited(long reader, long read) {
            ReadWaiter<?> waiter = readWaiters.remove(read);
            if (waiter == null) {
                return;
            }
            for (Frame f : waiter.frames) {
                releaseImage(f.image());
            }
            abandon(reader, read);
            emit(KayaWire.txCancelRead(reader, read));
        }

        /** A media player (docs/media-plan.md §2): an object with no
         * place in the layout; show it with {@link #video}. Shown by
         * none it is audio. */
        public Player player() {
            Player p = new Player(++nextPlayer, this);
            emit(KayaWire.txCreatePlayer(p.id));
            return p;
        }

        private void playerProp(Player p, int prop, Object value) {
            emit(KayaWire.txSetPlayerProp(p.id, prop, value));
        }

        /** Load {@code source}, replacing what the player held; it reads
         * loading until the platform answers. */
        public void playerSource(Player p, MediaSource source) {
            playerProp(p, KayaWire.PPROP_SOURCE, source.value());
        }

        /** Unload, back to idle. */
        public void clearPlayer(Player p) {
            playerProp(p, KayaWire.PPROP_SOURCE, "");
        }

        public void playerSpeed(Player p, double rate) {
            playerProp(p, KayaWire.PPROP_SPEED, rate);
        }

        /** 0..1, relative to the system volume. */
        public void playerVolume(Player p, double volume) {
            playerProp(p, KayaWire.PPROP_VOLUME, volume);
        }

        public void playerMuted(Player p, boolean on) {
            playerProp(p, KayaWire.PPROP_MUTED, on);
        }

        public void playerLoop(Player p, boolean on) {
            playerProp(p, KayaWire.PPROP_LOOP, on);
        }

        /** Play; from the start when the player had ended. */
        public void play(Player p) {
            emit(KayaWire.txPlayerCommand(p.id, KayaWire.PLAYER_COMMAND_PLAY, 0));
        }

        public void pause(Player p) {
            emit(KayaWire.txPlayerCommand(p.id, KayaWire.PLAYER_COMMAND_PAUSE, 0));
        }

        /** To {@code ms} from the start; onSeekCompleted hears where it
         * landed. */
        public void seek(Player p, long ms) {
            emit(KayaWire.txPlayerCommand(p.id, KayaWire.PLAYER_COMMAND_SEEK, ms));
        }

        public void releasePlayer(Player p) {
            emit(KayaWire.txReleasePlayer(p.id));
        }

        /** A sidecar WebVTT file for the player (an asset, an http(s) URL
         * or a picked file), {@code language} its BCP 47 tag: kaya parses
         * it and draws its cues, listed as the last caption track
         * (docs/media-plan.md §3). */
        public void playerCaptions(Player p, MediaSource source, String language) {
            playerProp(p, KayaWire.PPROP_CAPTIONS_LANGUAGE, language);
            playerProp(p, KayaWire.PPROP_CAPTIONS, source.value());
        }

        /** No sidecar captions. */
        public void clearCaptions(Player p) {
            playerProp(p, KayaWire.PPROP_CAPTIONS, "");
        }

        /** Select audio track {@code index} (0-based in
         * {@link KayaApp#tracks}). */
        public void selectAudio(Player p, int index) {
            emit(KayaWire.txSelectTrack(p.id, KayaWire.TRACK_KIND_AUDIO, index + 1));
        }

        /** Select caption track {@code index} (0-based in
         * {@link KayaApp#tracks}); a sidecar file's track is selected the
         * same way. */
        public void selectCaptions(Player p, int index) {
            emit(KayaWire.txSelectTrack(p.id, KayaWire.TRACK_KIND_CAPTION, index + 1));
        }

        /** No caption track. */
        public void captionsOff(Player p) {
            emit(KayaWire.txSelectTrack(p.id, KayaWire.TRACK_KIND_CAPTION, 0));
        }

        /** A video view showing {@code player} (docs/media-plan.md §3):
         * the platform's own view with its controls off. A player is
         * shown by one video view at a time (§7b). */
        public Widget video(Player player) {
            Widget w = widget(KayaWire.KIND_VIDEO);
            emit(KayaWire.txSetPlayer(w.id, player.id));
            return w;
        }

        /** Show another player in a live video view, or none (null). */
        public void showPlayer(Widget video, Player player) {
            emit(KayaWire.txSetPlayer(video.id, player == null ? 0 : player.id));
        }

        /** A capture (docs/capture-plan.md §2): at most one camera and one
         * microphone, with no place in the layout. Preview it with
         * {@link #video(Capture)}; {@link #startCapture} it once its
         * devices are set. */
        public Capture capture() {
            Capture c = new Capture(++nextCapture, this);
            emit(KayaWire.txCreateCapture(c.id));
            return c;
        }

        private void captureProp(Capture c, int prop, Object value) {
            emit(KayaWire.txSetCaptureProp(c.id, prop, value));
        }

        /** The camera, by a device's id; null closes it and puts its
         * indicator out. */
        public void captureCamera(Capture c, String device) {
            captureProp(c, KayaWire.CPROP_CAMERA, device == null ? "" : device);
        }

        /** The microphone, as {@link #captureCamera}. */
        public void captureMicrophone(Capture c, String device) {
            captureProp(c, KayaWire.CPROP_MICROPHONE, device == null ? "" : device);
        }

        /** The picture size wished for, met by the platform's nearest
         * format. */
        public void captureSize(Capture c, double width, double height) {
            captureProp(c, KayaWire.CPROP_WIDTH, width);
            captureProp(c, KayaWire.CPROP_HEIGHT, height);
        }

        public void captureFrameRate(Capture c, double rate) {
            captureProp(c, KayaWire.CPROP_FRAME_RATE, rate);
        }

        /** The microphone stays open and delivers silence, as a call's
         * mute. */
        public void captureMuted(Capture c, boolean on) {
            captureProp(c, KayaWire.CPROP_MUTED, on);
        }

        /** Open the devices, asking for each kind's permission still at
         * prompt; the answer is the capture's own state. */
        public void startCapture(Capture c) {
            emit(KayaWire.txCaptureCommand(c.id, KayaWire.CAPTURE_COMMAND_START));
        }

        public void stopCapture(Capture c) {
            emit(KayaWire.txCaptureCommand(c.id, KayaWire.CAPTURE_COMMAND_STOP));
        }

        /** Stop and forget a capture; its frame and sample callbacks are
         * dropped with it (put back if this transaction rolls back). */
        public void releaseCapture(Capture c) {
            emit(KayaWire.txReleaseCapture(c.id));
            CaptureFrameCallback frames = captureFrames.remove(c.id);
            CaptureSamplesCallback samples = captureSampleSinks.remove(c.id);
            rollbackActions.add(() -> {
                if (frames != null) {
                    captureFrames.put(c.id, frames);
                }
                if (samples != null) {
                    captureSampleSinks.put(c.id, samples);
                }
            });
        }

        /** Ask for a kind's permission before any capture starts; the
         * answer arrives through {@link KayaApp#onPermission}. */
        public void requestPermission(CaptureKind kind) {
            emit(KayaWire.txRequestPermission(kind.wire));
        }

        /** List the cameras and microphones now and whenever one comes or
         * goes ({@link KayaApp#onCaptureDevices}); false stops. */
        public void watchCaptureDevices(boolean on) {
            emit(KayaWire.txWatchCaptureDevices(on ? 1 : 0));
        }

        /** A video view previewing {@code capture} (docs/capture-plan.md
         * §3): the player's view one source over, mirrored for a front
         * camera. Live zone only; a view shows a player or a capture. */
        public Widget video(Capture capture) {
            Widget w = widget(KayaWire.KIND_VIDEO);
            emit(KayaWire.txSetCapture(w.id, capture.id));
            return w;
        }

        /** A voice output (docs/capture-plan.md §5): it plays what its
         * writer writes on the platform's voice path. */
        public Voice voice() {
            Voice v = new Voice(++nextVoice);
            emit(KayaWire.txCreateVoice(v.id));
            return v;
        }

        /** Stop and forget a voice output; what it still holds is dropped. */
        public void releaseVoice(Voice v) {
            emit(KayaWire.txReleaseVoice(v.id));
        }

        /** A surface (docs/capture-plan.md §5): a rectangle showing the
         * frames {@link KayaApp#surfaceFrames} submits, the last one kept;
         * half their size until laid out otherwise, 320x240 before the
         * first. Live zone only. */
        public Widget surface() {
            return widget(KayaWire.KIND_SURFACE);
        }

        /** Preview another capture in a live video view, or none (null). */
        public void showCapture(Widget video, Capture capture) {
            emit(KayaWire.txSetCapture(video.id, capture == null ? 0 : capture.id));
        }

        /** Declare the app's one media session, replacing the last
         * (docs/media-plan.md §5); {@code .declare()} sends it. */
        public Session session() {
            alive();
            return new Session(this);
        }

        /** A range over min..max with its thumbs at low and high
         * (docs/range-plan.md), its move handler co-located (null for
         * none); each gesture's settled pair arrives through
         * app.onRangeCommitted. */
        public Widget range(double min, double max, double low, double high,
                RangeChange onChange) {
            Widget w = widget(KayaWire.KIND_RANGE);
            emit(KayaWire.txSetMin(w.id, min));
            emit(KayaWire.txSetMax(w.id, max));
            emit(KayaWire.txSetLow(w.id, low));
            emit(KayaWire.txSetHigh(w.id, high));
            if (onChange != null) {
                KayaApp.this.onRangeChanged(w, onChange);
            }
            return w;
        }

        /** A range whose thumbs bind two float signals; a write never
         * echoes. */
        public Widget range(double min, double max, Signal<Double> low, Signal<Double> high,
                RangeChange onChange) {
            Widget w = widget(KayaWire.KIND_RANGE);
            emit(KayaWire.txSetMin(w.id, min));
            emit(KayaWire.txSetMax(w.id, max));
            emit(KayaWire.txBindLow(w.id, low.id));
            emit(KayaWire.txBindHigh(w.id, high.id));
            if (onChange != null) {
                KayaApp.this.onRangeChanged(w, onChange);
            }
            return w;
        }

        private void dateBounds(long id, LocalDate min, LocalDate max) {
            if (min != null) {
                emit(KayaWire.txSetMinDate(id, min.getYear(), min.getMonthValue(),
                        min.getDayOfMonth()));
            }
            if (max != null) {
                emit(KayaWire.txSetMaxDate(id, max.getYear(), max.getMonthValue(),
                        max.getDayOfMonth()));
            }
        }

        /** A time picker holding time: hours and minutes, no seconds.
         * minuteStep is the granularity (1, 5, 10, 15 or 30; 0 for the
         * platform's own) and a pick snaps to it. */
        public Widget timePicker(LocalTime time, int minuteStep,
                BiConsumer<Tx, LocalTime> onTime) {
            Widget w = widget(KayaWire.KIND_TIME_PICKER);
            if (minuteStep != 0) {
                emit(KayaWire.txSetMinuteStep(w.id, minuteStep));
            }
            emit(KayaWire.txSetTime(w.id, time.getHour(), time.getMinute()));
            if (onTime != null) {
                KayaApp.this.onTime(w, onTime);
            }
            return w;
        }

        /** A time picker whose value binds a signal. */
        public Widget timePicker(Signal<LocalTime> time, int minuteStep,
                BiConsumer<Tx, LocalTime> onTime) {
            Widget w = widget(KayaWire.KIND_TIME_PICKER);
            if (minuteStep != 0) {
                emit(KayaWire.txSetMinuteStep(w.id, minuteStep));
            }
            emit(KayaWire.txBindTime(w.id, time.id));
            if (onTime != null) {
                KayaApp.this.onTime(w, onTime);
            }
            return w;
        }

        /** A dropdown select over fixed options — each option becomes a
         * label child (labels only, scene-checked) — at selected, the
         * initial 0-based index (domain-checked at the root), with its
         * pick handler co-located (null for none). onSelect receives
         * each USER pick's index; programmatic writes never echo. */
        public Widget select(String[] options, int selected,
                BiConsumer<Tx, Integer> onSelect) {
            Widget w = widget(KayaWire.KIND_SELECT);
            parents.add(w.id);
            for (String option : options) {
                Widget o = widget(KayaWire.KIND_LABEL);
                setText(o, option);
            }
            parents.remove(parents.size() - 1);
            emit(KayaWire.txSetValue(w.id, selected));
            if (onSelect != null) {
                KayaApp.this.onValueChanged(w,
                        (tx, v) -> onSelect.accept(tx, (int) (double) v));
            }
            return w;
        }

        /** A radio group over fixed options — select's contract in its
         * inline presentation. */
        public Widget radio(String[] options, int selected,
                BiConsumer<Tx, Integer> onSelect) {
            Widget w = widget(KayaWire.KIND_RADIO);
            parents.add(w.id);
            for (String option : options) {
                Widget o = widget(KayaWire.KIND_LABEL);
                setText(o, option);
            }
            parents.remove(parents.size() - 1);
            emit(KayaWire.txSetValue(w.id, selected));
            if (onSelect != null) {
                KayaApp.this.onValueChanged(w,
                        (tx, v) -> onSelect.accept(tx, (int) (double) v));
            }
            return w;
        }

        /** A segmented control — select's contract as a strip
         * (docs/segmented-plan.md): same option children, same 0-based
         * index, same pick handler. */
        public Widget segmented(String[] segments, int selected,
                BiConsumer<Tx, Integer> onSelect) {
            Widget w = segmentedOf(segments, null, onSelect);
            emit(KayaWire.txSetValue(w.id, selected));
            return w;
        }

        /** A segmented control whose selected index follows a signal: the
         * app's write moves the selection and never echoes (G4). */
        public Widget segmented(String[] segments, Signal<Double> selected,
                BiConsumer<Tx, Integer> onSelect) {
            Widget w = segmentedOf(segments, null, onSelect);
            emit(KayaWire.txBindValue(w.id, selected.id));
            return w;
        }

        /** A segmented control whose segments draw the platform's glyph
         * for each symbol, each name kept as its accessible name (G3). */
        public Widget segmentedSymbols(Segment[] segments, int selected,
                BiConsumer<Tx, Integer> onSelect) {
            String[] names = new String[segments.length];
            Symbol[] symbols = new Symbol[segments.length];
            for (int i = 0; i < segments.length; i++) {
                names[i] = segments[i].name();
                symbols[i] = segments[i].symbol();
            }
            Widget w = segmentedOf(names, symbols, onSelect);
            emit(KayaWire.txSetValue(w.id, selected));
            return w;
        }

        private Widget segmentedOf(String[] names, Symbol[] symbols,
                BiConsumer<Tx, Integer> onSelect) {
            Widget w = widget(KayaWire.KIND_SEGMENTED);
            parents.add(w.id);
            for (int i = 0; i < names.length; i++) {
                Widget o = widget(KayaWire.KIND_LABEL);
                setText(o, names[i]);
                if (symbols != null) {
                    setSymbol(o, symbols[i]);
                }
            }
            parents.remove(parents.size() - 1);
            if (onSelect != null) {
                KayaApp.this.onValueChanged(w,
                        (tx, v) -> onSelect.accept(tx, (int) (double) v));
            }
            return w;
        }

        /** A label with constant text; the signal-bound flavor is the
         * overload below. */
        public Widget label(String text) {
            Widget w = widget(KayaWire.KIND_LABEL);
            setText(w, text);
            return w;
        }

        public Widget label(Signal<String> s) {
            Widget w = widget(KayaWire.KIND_LABEL);
            bindText(w, s);
            return w;
        }

        /** A label wearing the heading role, in one word (the h1
         * tradition): the platform's heading text style AND the
         * accessibility heading trait, and on a grouped screen the
         * section-header seat. */
        public Widget heading(String text) {
            return label(text).role(Role.HEADING);
        }

        public Widget heading(Signal<String> s) {
            return label(s).role(Role.HEADING);
        }

        /** A label wearing the caption role: the platform's footnote
         * tier under the content it explains, and on a grouped screen
         * the section-footer seat. */
        public Widget caption(String text) {
            return label(text).role(Role.CAPTION);
        }

        public Widget caption(Signal<String> s) {
            return label(s).role(Role.CAPTION);
        }

        /** A text field; register its handler with app.onChange. */
        public Widget entry() {
            return widget(KayaWire.KIND_ENTRY);
        }

        /** A multi-line text editor: the entry's uncontrolled
         * contract over the platform's real multi-line editor;
         * register its handler with app.onChange. */
        public Widget textarea() {
            return widget(KayaWire.KIND_TEXTAREA);
        }

        public Widget entry(BiConsumer<Tx, String> onChange) {
            Widget w = entry();
            KayaApp.this.onChange(w, onChange);
            return w;
        }

        /** A search field: the entry's uncontrolled contract under the
         * platform's search chrome, filtering on every keystroke
         * (docs/search-plan.md); the clear affordance arrives as a
         * change with "". Register its handler with app.onChange. */
        public Widget search() {
            return widget(KayaWire.KIND_SEARCH);
        }

        public Widget search(BiConsumer<Tx, String> onChange) {
            Widget w = search();
            KayaApp.this.onChange(w, onChange);
            return w;
        }

        /** A secure field: the entry's contract with the platform masking
         * what is typed (docs/secure-entry-plan.md). Its handlers receive
         * the real text. */
        public Widget secureField() {
            return widget(KayaWire.KIND_SECURE_FIELD);
        }

        public Widget secureField(BiConsumer<Tx, String> onChange) {
            Widget w = secureField();
            KayaApp.this.onChange(w, onChange);
            return w;
        }

        /**
         * An image displaying encoded bytes (PNG, JPEG, ...): the
         * toolkit decodes natively, and decode failure renders the
         * placeholder, never a crash. Registration semantics per
         * setSource.
         */
        public Widget image(byte[] source) {
            Widget w = widget(KayaWire.KIND_IMAGE);
            setSource(w, source);
            return w;
        }

        /** One symbol of the vocabulary drawn on its own (docs/looks-plan.md
         * §3.1): textScale sizes it, tint colours it, and it is decorative
         * unless a11yLabel names it. */
        public Widget icon(Symbol symbol) {
            Widget w = widget(KayaWire.KIND_ICON);
            setSymbol(w, symbol);
            return w;
        }

        public Widget image(Signal<byte[]> s) {
            Widget w = widget(KayaWire.KIND_IMAGE);
            bindSource(w, s);
            return w;
        }

        /**
         * The ASSET form of the source slot: the same image, showing
         * the picture named rather than read. THE BYTES NEVER ENTER THE
         * JVM'S HEAP — the core hands its own buffer to the blob
         * table.
         */
        public Widget image(Asset source) {
            if (source == null) {
                throw new IllegalArgumentException(
                        "kaya: image got no asset — open one with "
                        + "KayaApp.asset(\"icons/...\"), or pass encoded bytes");
            }
            Widget w = widget(KayaWire.KIND_IMAGE);
            emit(KayaWire.txSetSource(w.id, source.blob()));
            return w;
        }

        public void addChild(Widget parent, Widget child) {
            emit(KayaWire.txAddChild(parent.id, child.id));
        }

        /**
         * Declare more children into a container built earlier, typically
         * from a handler: everything the body declares joins it after its
         * existing children (docs/media-player-plan.md M16 (28)).
         */
        public void within(Widget container, Runnable body) {
            parents.add(container.id);
            try {
                body.run();
            } finally {
                parents.remove(parents.size() - 1);
            }
        }

        /**
         * Drop the widget's owned content — a one-shot command riding
         * this transaction, so the insert and the clear beside it commit
         * together or not at all. A clear arrives back as a text change
         * with empty text.
         */
        public void clear(Widget w) {
            emit(KayaWire.txWidgetCommand(w.id, KayaWire.COMMAND_CLEAR));
        }

        /** Give the widget keyboard focus — a one-shot command riding
         * the transaction like clear. */
        public void focus(Widget w) {
            emit(KayaWire.txWidgetCommand(w.id, KayaWire.COMMAND_FOCUS));
        }

        /** Focus a text field and open the platform's emoji picker on it
         * (docs/emoji-picker-plan.md); a chosen emoji arrives as its text
         * change. */
        public void showEmojiPicker(Widget w) {
            emit(KayaWire.txWidgetCommand(w.id, KayaWire.COMMAND_EMOJI_PICKER));
        }

        /**
         * DECLARE the decorated ranges of a textarea, replacing
         * whatever was declared before; an empty list is the clear
         * (docs/ranges-plan.md §3). APP-OWNED AND NEVER TRACKED: the
         * first edit of any kind drops the whole set with nothing said,
         * and nothing in kaya adjusts a range across an edit (D2).
         * TEXTAREA ONLY this milestone; an entry refuses, naming itself
         * (docs/deferred.md).
         */
        public void highlightRanges(Widget w, List<TextRange> ranges) {
            Object[] flat = new Object[ranges.size() * 2];
            for (int i = 0; i < ranges.size(); i++) {
                flat[i * 2] = ranges.get(i).start;
                flat[i * 2 + 1] = ranges.get(i).stop;
            }
            emit(KayaWire.txHighlightRanges(w.id, ranges.size(), flat));
        }

        /**
         * Put the textarea's selection at one range; an empty range
         * ({@code start == stop}) is a caret. Same offsets and the same
         * validation as {@link #highlightRanges}. REFUSED WHILE THE USER
         * IS COMPOSING through an input method, in every backend, since
         * honouring it commits the composition mid-word
         * (docs/ranges-plan.md D4); the refusal is a NO-OP AND NOT AN
         * EXCEPTION, so ask again after the next change occurrence.
         */
        public void selectRange(Widget w, TextRange range) {
            emit(KayaWire.txSelectRange(w.id, range.start, range.stop));
        }

        /**
         * Scroll the textarea so a range is inside the viewport. A pure
         * effect: it moves no state, leaves the selection alone, and undo
         * does not put the scroll position back. kaya fixes containment
         * and nothing else.
         */
        public void revealRange(Widget w, TextRange range) {
            emit(KayaWire.txRevealRange(w.id, range.start, range.stop));
        }

        /**
         * Scroll the For mounted in {@code w} — the container a
         * {@code rows.handle} names — so the row keyed {@code key} tops
         * the viewport, clamped at the end (docs/scroll-to-plan.md). A
         * pure effect; a key the collection does not hold scrolls
         * nothing.
         */
        public void scrollToRow(Widget w, Object key) {
            emit(KayaWire.txScrollToRow(w.id, key));
        }

        /**
         * Replace a {@code rich} textarea's whole document: it echoes
         * nothing and, like {@link #setText}, spends the native undo
         * history (docs/undo-plan.md D7).
         */
        public void setDocument(Widget w, Document document) {
            seedDocument(w.id, document);
            emit(KayaWire.txSetRichText(w.id, document.marks.size(),
                    flatRuns(document.marks), document.content));
        }

        /**
         * One edit into a {@code rich} textarea: it echoes nothing, never
         * resets undo, and is held rather than refused mid-composition
         * (docs/rich-text-plan.md R5). The app's own Document takes it
         * HERE, while the widget and the core's mirror take it when the
         * composition ends (docs/rich-text-plan.md §7).
         */
        public void applyEdit(Widget w, Edit edit) {
            absorbEdit(w.id, edit.range.start, edit.range.stop, edit.inserted, edit.marks);
            emit(KayaWire.txApplyEdit(w.id, edit.range.start, edit.range.stop, edit.marks.size(),
                    flatRuns(edit.marks), edit.inserted));
        }

        /**
         * Format the widget's CURRENT SELECTION through its own act —
         * what a toolbar button sends; the widget answers through
         * {@link KayaApp#onFormat} (docs/rich-text-plan.md R1). Over a
         * collapsed selection the attribute is armed for the next
         * keystroke instead. {@code value} is "true" for a flag, the URL
         * for link.
         */
        public void format(Widget w, String name, String value) {
            emit(KayaWire.txFormatText(w.id, 0, 0, 0, 0, new Object[] { name, value }));
        }

        /** A flag attribute over the selection, on or off. */
        public void format(Widget w, String name, boolean on) {
            format(w, name, flagWire(on));
        }

        /**
         * The named acts (the review page's ruling 1 —
         * docs/rich-text-plan.md §18): each is {@link #format} with its
         * name, over the widget's own selection; removal stays
         * {@link #unformat}, the block kinds stay {@link #setBlock}.
         */
        public void bold(Widget w) {
            format(w, "bold", "true");
        }

        public void italic(Widget w) {
            format(w, "italic", "true");
        }

        public void underline(Widget w) {
            format(w, "underline", "true");
        }

        public void strike(Widget w) {
            format(w, "strike", "true");
        }

        public void code(Widget w) {
            format(w, "code", "true");
        }

        public void link(Widget w, String url) {
            format(w, "link", url);
        }

        /** Take an attribute off the widget's current selection. */
        public void unformat(Widget w, String name) {
            emit(KayaWire.txFormatText(w.id, 1, 0, 0, 0, new Object[] { name, "" }));
        }

        /**
         * One attribute over a BYTE RANGE of the document, the selection
         * left where it is: a document write, echoed by nothing, legal on
         * a rich label (docs/rich-text-plan.md §17). A paragraph attribute
         * covers the range's whole paragraphs, and its absence (body, none,
         * 0, start) removes (docs/rich-document-plan.md §11).
         */
        /** A flag attribute over a byte range, on or off. */
        public void formatRange(Widget w, TextRange range, String name, boolean on) {
            formatRange(w, range, name, flagWire(on));
        }

        public void formatRange(Widget w, TextRange range, String name, String value) {
            // A silent document write moves the fold, as applyEdit does
            // (docs/rich-text-plan.md §17).
            TextRange at = rangedActBounds(w.id, range, name);
            String canonical = canonicalValue(name, value);
            String mark = absentValue(name, canonical) ? null : canonical;
            absorbFormat(w.id, new Format(at, name, mark));
            emit(KayaWire.txFormatText(w.id, mark == null ? 1 : 0, 1, at.start, at.stop,
                    new Object[] { name, mark == null ? "" : mark }));
        }

        /** {@link #formatRange}'s removal. */
        public void unformatRange(Widget w, TextRange range, String name) {
            TextRange at = rangedActBounds(w.id, range, name);
            absorbFormat(w.id, new Format(TextRange.ofBytes(at.start, at.stop), name, null));
            emit(KayaWire.txFormatText(w.id, 1, 1, at.start, at.stop,
                    new Object[] { name, "" }));
        }

        /** Make the selection's paragraphs {@code kind};
         * {@link Block#BODY} clears. */
        public void setBlock(Widget w, Block kind) {
            format(w, "block", kind.kind);
        }

        /** Make the selection's paragraphs list items of {@code kind} (a
         * heading or a code block becomes body); {@link ListKind#NONE}
         * ends the list. The core answers through the app's format handler
         * (docs/rich-document-plan.md §6, §11). */
        public void setList(Widget w, ListKind kind) {
            format(w, "list", kind.kind);
        }

        /** One level deeper for each of the selection's paragraphs, to 8. */
        public void indent(Widget w) {
            format(w, "indent", "+1");
        }

        /** One level shallower for each of the selection's paragraphs. */
        public void outdent(Widget w) {
            format(w, "indent", "-1");
        }

        public void setParagraphAlign(Widget w, ParagraphAlign align) {
            format(w, "align", align.kind);
        }

        /** Check or uncheck the selection's checklist items. */
        public void checkItems(Widget w, boolean on) {
            if (on) {
                format(w, "checked", "true");
            } else {
                unformat(w, "checked");
            }
        }

        /** The selection's text in {@code #RRGGBB} as it reads on a light
         * page; automatic ink is {@link #unformat} of "color" (RD4). */
        public void color(Widget w, String rgb) {
            format(w, "color", rgb.toUpperCase(java.util.Locale.ROOT));
        }

        /** The selection highlighted in {@code color}; removal is
         * {@code unformat(w, "highlight")}, as automatic ink is of
         * {@code color} (docs/highlight-plan.md H7). */
        public void highlight(Widget w, HighlightColor color) {
            format(w, "highlight", color.kind);
        }

        /** Present the platform's own colour picker over the selection;
         * each colour the user commits arrives as a "color" act through
         * the app's format handler (docs/rich-document-plan.md §5). */
        public void pickTextColor(Widget w) {
            emit(KayaWire.txWidgetCommand(w.id, KayaWire.COMMAND_TEXT_COLOR));
        }

        /** What an {@code ownUndo} textarea's app answers for Edit>Undo:
         * true enables the item and routes its activation to the app
         * (docs/rich-text-plan.md R6, §14). */
        public void canUndo(Widget w, boolean can) {
            emit(KayaWire.txSetCanUndo(w.id, can));
        }

        /** The same for Edit>Redo. */
        public void canRedo(Widget w, boolean can) {
            emit(KayaWire.txSetCanRedo(w.id, can));
        }

        private Object[] flatRuns(List<TextRun> runs) {
            Object[] flat = new Object[runs.size() * 4];
            for (int i = 0; i < runs.size(); i++) {
                TextRun run = runs.get(i);
                flat[i * 4] = run.range().start;
                flat[i * 4 + 1] = run.range().stop;
                flat[i * 4 + 2] = run.name();
                flat[i * 4 + 3] = run.value();
            }
            return flat;
        }

        public Collection collection() {
            Collection c = new Collection(++collections, java.util.Collections.emptyList());
            registerCollection(c.id);
            emit(KayaWire.txCreateCollection(c.id, new int[][] { { KayaWire.VALUE_STR } }));
            return c;
        }

        /**
         * Re-declare the column header bar on a live For's container —
         * what the sort handler calls, in the later transaction where no
         * rows value exists; the declaration itself is
         * {@link Rows#columns} (docs/tables-plan.md).
         */
        public void columns(Widget w, String[] titles, Sort sort) {
            Object[] values = new Object[titles.length];
            System.arraycopy(titles, 0, values, 0, titles.length);
            // pathLen 0: no key path, so the values are titles alone.
            emit(KayaWire.txSetColumnHeaders(
                w.id, sort.sorted, sort.direction, titles.length, 0, values));
        }

        /**
         * Re-declare ONE stamped copy's header bar — the per-copy sort
         * indicator. {@code node} is the nested For's template node and
         * {@code keys} that copy's path, outermost first. Empty keys
         * re-declare the template-wide bar, for every copy at once.
         */
        public void columnsAt(Node node, List<Object> keys, String[] titles, Sort sort) {
            // KEYS FIRST, then the titles (KayaWire.txSetColumnHeaders).
            Object[] values = new Object[keys.size() + titles.length];
            for (int i = 0; i < keys.size(); i++) {
                values[i] = keys.get(i);
            }
            System.arraycopy(titles, 0, values, keys.size(), titles.length);
            emit(KayaWire.txSetColumnHeaders(node.id, sort.sorted, sort.direction,
                titles.length, keys.size(), values));
        }

        /**
         * The For over {@code c} as a loop: {@code for (var row :
         * tx.rows(items))} traces the template — the body runs once over
         * the scalar row surface, and {@code rows.handle} is the live
         * container the header bar and sort handler name. The record
         * twin is the generated {@code <Type>Kaya.rows}.
         */
        public Rows<Widget, Row> rows(Collection c) {
            return rows(c, Row::new);
        }

        <R> Rows<Widget, R> rows(
                Collection c, java.util.function.Function<Tpl, R> makeRow) {
            long id = openFor(c);
            Widget w = new Widget(id, this);
            return new Rows<>(this, id, w, new Tpl(this), makeRow,
                    (titles, sort) -> columns(w, titles, sort));
        }

        /** Open a For and hand back its container id for the zone to
         * wrap. The For rides the zone it opens in: a live widget at the
         * top, a template node inside an enclosing template, and one
         * counter either way. */
        long openFor(Collection c) {
            c.assertRoot();
            long id = ++widgets;
            emit(KayaWire.txCreateFor(id, c.id));
            openFors.add(c.id);
            parents.add(0L);
            openTraces++;
            // Both counters drop in endFor; a loop left early leaves them
            // armed, and submitIfAny refuses and resets.
            tplDepth++;
            return id;
        }

        /** Close the For {@code id} opened above: the blueprint ends, and
         * only then does the container become a child of the scope the
         * For was opened in — an addChild inside the blueprint would
         * cross zones. */
        void endFor(long id) {
            tplDepth--;
            parents.remove(parents.size() - 1);
            openFors.remove(openFors.size() - 1);
            emit(KayaWire.txTemplateEnd());
            openTraces--;
            // Popping this template's own 0 restores the enclosing
            // scope's top: the parent the For was opened in.
            long parent = currentParent();
            if (parent != 0) {
                emit(KayaWire.txAddChild(parent, id));
            }
        }

        /** A When over a Bool signal: stamps on true, unstamps on false. */
        public Widget when(Signal<Boolean> s, Consumer<Tpl> body) {
            return when(s, t -> {
                body.accept(t);
                return null;
            }).handle;
        }

        public <R> Stamped<Widget, R> when(Signal s, java.util.function.Function<Tpl, R> body) {
            Widget w = new Widget(++widgets, this);
            long parent = currentParent();
            emit(KayaWire.txCreateWhen(w.id, s.id));
            parents.add(0L);
            tplDepth++;
            R out;
            try {
                out = body.apply(new Tpl(this));
            } finally {
                tplDepth--;
            }
            parents.remove(parents.size() - 1);
            emit(KayaWire.txTemplateEnd());
            if (parent != 0) {
                emit(KayaWire.txAddChild(parent, w.id));
            }
            return new Stamped<>(w, out);
        }

        /**
         * The untyped insert: one value, one wire field. Delegates to
         * the record path so the binding has exactly ONE insert — which
         * is what lets absorption sit on a single line and cover every
         * explicit key, typed or not (see {@link #insertFresh}).
         */
        public void insert(Collection c, Object key, Object value) {
            insertRecordRaw(c, key, value, 0, new Object[] { value });
        }

        /**
         * Insert a value under a key the binding authors, and hand the
         * key back; anything that already HAS a name passes it to
         * {@link #insert} (docs/fresh-key-plan.md). ONE COUNTER PER
         * COLLECTION INSTANCE, starting at 0. MIXING IS SAFE BY
         * ABSORPTION: an explicit I64 key at or above the counter
         * carries it up. NO DECREMENT IS EXPRESSIBLE — {@link #rollback}
         * restores the model but not the counters.
         */
        public long insertFresh(Collection c, Object value) {
            long key = mintKeyFor(c);
            insert(c, key, value);
            return key;
        }

        /** The minted key for one instance, for the typed surfaces'
         * own insertFresh: they encode their record themselves and go
         * on to insertRecordRaw, so they need the mint alone. */
        long mintKeyFor(Collection c) {
            alive();
            return mintKey(c.id, c.path);
        }

        public void update(Collection c, Object key, Object value) {
            modelSet(c.id, c.path, key, value);
            emit(KayaWire.txCollectionUpdate(c.id, c.path.toArray(), key, 0, new Object[] { value }));
            recomputeDerived(c);
        }

        // The raw record paths KayaRecords builds on: the model keeps
        // the record object itself; only the wire fields travel.
        Collection collectionWithSchema(int[] schema) {
            return collectionWithVariants(new int[][] { schema });
        }

        Collection collectionWithVariants(int[][] variants) {
            Collection c = new Collection(++collections, java.util.Collections.emptyList());
            registerCollection(c.id);
            emit(KayaWire.txCreateCollection(c.id, variants));
            return c;
        }

        void emitVariantCase(int variant) {
            emit(KayaWire.txVariantCase(variant));
        }

        void insertRecordRaw(Collection c, Object key, Object model, int variant, Object[] fields) {
            // ABSORPTION, on the one path every explicit key travels: a
            // numeric key at or above the minter's counter carries it up
            // (insertFresh's contract).
            absorbKey(c.id, c.path, key);
            modelSet(c.id, c.path, key, model);
            emit(KayaWire.txCollectionInsert(c.id, c.path.toArray(), key, variant, fields));
            recomputeDerived(c);
        }

        void updateRecordRaw(Collection c, Object key, Object model, int variant, Object[] fields) {
            modelSet(c.id, c.path, key, model);
            emit(KayaWire.txCollectionUpdate(c.id, c.path.toArray(), key, variant, fields));
            recomputeDerived(c);
        }

        void updateFieldRaw(Collection c, Object key, Object model, int variant, int field, Object value) {
            modelSet(c.id, c.path, key, model);
            emit(KayaWire.txCollectionUpdateField(c.id, c.path.toArray(), key, field, variant, value));
            recomputeDerived(c);
        }

        /**
         * Repositions an entry before another's. Keys, never indices. A
         * missing key or anchor throws here, at the call site; moving an
         * entry before itself is a no-op and nothing travels.
         */
        public void moveBefore(Collection c, Object key, Object anchor) {
            moveEntry(c, key, new Object[] { anchor });
        }

        public void moveToEnd(Collection c, Object key) {
            moveEntry(c, key, new Object[0]);
        }

        /**
         * Repositions an entry at the front: sugar for moveBefore the
         * current first key, lowering to the same wire op.
         */
        public void moveToFront(Collection c, Object key) {
            List<Object> keys = keysOf(c);
            if (keys.isEmpty()) {
                throw new IllegalStateException("kaya: move of missing key " + key);
            }
            moveEntry(c, key, new Object[] { keys.get(0) });
        }

        /**
         * Repositions an entry directly after another's: sugar for
         * moveBefore the anchor's successor (moveToEnd when the anchor
         * is last), lowering to the same wire op.
         */
        public void moveAfter(Collection c, Object key, Object anchor) {
            List<Object> keys = keysOf(c);
            if (!keys.contains(key)) {
                throw new IllegalStateException("kaya: move of missing key " + key);
            }
            int at = keys.indexOf(anchor);
            if (at < 0) {
                throw new IllegalStateException("kaya: move after missing key " + anchor);
            }
            if (java.util.Objects.equals(key, anchor)) {
                return;
            }
            if (at + 1 == keys.size()) {
                moveEntry(c, key, new Object[0]);
                return;
            }
            if (java.util.Objects.equals(keys.get(at + 1), key)) {
                return; // already directly after the anchor
            }
            moveEntry(c, key, new Object[] { keys.get(at + 1) });
        }

        private void moveEntry(Collection c, Object key, Object[] before) {
            if (before.length > 0 && java.util.Objects.equals(before[0], key)) {
                // Moving before itself: order unchanged and nothing
                // travels — but the key must exist, the check the
                // scene would make.
                if (!keysOf(c).contains(key)) {
                    throw new IllegalStateException("kaya: move of missing key " + key);
                }
                return;
            }
            modelMove(c.id, c.path, key, before);
            emit(KayaWire.txCollectionMove(c.id, c.path.toArray(), key, before));
            recomputeDerived(c);
        }

        public void remove(Collection c, Object key) {
            modelRemove(c.id, c.path, key);
            emit(KayaWire.txCollectionRemove(c.id, c.path.toArray(), key));
            recomputeDerived(c);
        }

        // The record-time mirror-read guard: the template records once
        // and replays, so a read inside a template body is one snapshot
        // baked into every stamp — silently dead data. The typed
        // surfaces (KayaRecords, KayaSums) route through items, so this
        // is the single choke point.
        private void guardMirrorRead() {
            if (tplDepth > 0) {
                throw new IllegalStateException(
                        "kaya: model read inside a template body — the template records once"
                                + " and replays; bind a signal, use the element's field, or"
                                + " derive() for computed values");
            }
        }

        /**
         * The model: what this guest wrote, exactly — the fold of every
         * patch so far (this transaction's included), in insertion
         * order.
         */
        public List<Entry> items(Collection c) {
            guardMirrorRead();
            Instance instance = instanceOf(c.id, c.path);
            return instance == null
                    ? java.util.Collections.emptyList()
                    : new ArrayList<>(instance.entries);
        }

        public int count(Collection c) {
            guardMirrorRead();
            Instance instance = instanceOf(c.id, c.path);
            return instance == null ? 0 : instance.entries.size();
        }

        /**
         * Mount into the default window; per-window targets arrive with
         * the window vocabulary.
         */
        public void mount(Widget root) {
            emit(KayaWire.txMount(0, root.id));
        }

        /**
         * Request a modal alert (the request/result grammar). The
         * result handler rides the REQUEST and retires with its one
         * answer — {@link AlertChoice#ACTION0}, {@link AlertChoice#ACTION1}
         * or {@link AlertChoice#CANCEL}, every platform-native dismissal.
         * Up to two actions (the platform floor); the cancel label is
         * required. One alert may be live per process.
         */
        public FutureAlertRef showAlert() {
            return new FutureAlertRef(this, KayaApp.this, ++nextAlert);
        }

        /**
         * Show a toast in the primary window (docs/toast-plan.md): a short
         * message that goes by itself, at most one action. A chain that
         * ends in show, like showAlert; the result handler retires with
         * its one answer.
         */
        public FutureToastRef showToast(String text) {
            return new FutureToastRef(this, KayaApp.this, ++nextAlert, text);
        }

        /** Withdraw a shown toast. It answers nothing: the app caused it. */
        public void dismissToast(long toast) {
            emit(KayaWire.txDismissToast(toast));
            toasts.remove(toast);
        }

        /**
         * Post a local notification with a GUEST-CHOSEN id
         * (docs/tasks-s3-plan.md N1, N2): the alert's grammar without a
         * window, a chain that ends in show. The result handler rides
         * the REQUEST and retires with its one answer — activated when
         * the user opened it, refused when the platform would not post
         * it. Many may be live at once.
         */
        public NotificationRef showNotification(long notification) {
            return new NotificationRef(this, KayaApp.this, notification);
        }

        /**
         * Withdraw a pending or delivered notification (a reminder that
         * was cleared). No answer follows; an unknown id is ignored.
         */
        public void cancelNotification(long notification) {
            emit(KayaWire.txCancelNotification(notification));
        }

        /**
         * Ask the platform to show {@code count} on the app's icon, 0
         * clearing it (docs/app-badge-plan.md). Never refused:
         * {@link Capabilities#badge()} says whether a number will appear.
         */
        public void setBadge(int count) {
            emit(KayaWire.txSetBadge(count));
        }

        /**
         * Ask the platform for files. THE PICK, NOT THE OPEN — the
         * result carries handles you redeem later (DESIGN.md, File
         * dialogs). A chain that ends in show, like showAlert. CANCEL IS
         * THE EMPTY LIST. One dialog may be live per process; show the
         * next from the handler.
         */
        public FutureFileDialogRef pickFiles() {
            return new FutureFileDialogRef(this, KayaApp.this, ++nextFileDialog, true);
        }

        /** The single-file spelling: the floor always returns a LIST,
         * this only asks the platform for one. */
        public FutureFileDialogRef pickFile() {
            return new FutureFileDialogRef(this, KayaApp.this, ++nextFileDialog, false);
        }

        /**
         * Ask the platform WHERE TO SAVE — the picker's twin, out of
         * the same one-live-dialog slot (docs/save-plan.md D2). CANCEL
         * IS null. The suggested name is advisory: READ THE NAME YOU
         * GOT, and on the phones read the file through the handle. WHAT
         * YOU GET BACK OPENS EMPTY — the handle's open CREATES (D1).
         */
        public FutureSaveDialogRef saveFile(String suggestedName) {
            return new FutureSaveDialogRef(
                    this, KayaApp.this, ++nextFileDialog, suggestedName);
        }

        /** Ask the platform's font picker for a family and, with faces, a
         * face (docs/font-picker-plan.md §4). Out of the file dialogs' one
         * live slot; CANCEL IS null. */
        public FutureFontDialogRef chooseFont() {
            return new FutureFontDialogRef(this, KayaApp.this, ++nextFileDialog);
        }

        // --- The clipboard (DESIGN.md, Clipboard) ------------------

        /** Begin a clip: fill in as many representations as the app
         * wants to offer, and send() puts it on the system clipboard. */
        public CopyRef copy() {
            return new CopyRef(this);
        }

        /** Begin the privileged read. Asking without a gesture is
         * expensive everywhere: iOS 16 PROMPTS and blocks on the answer,
         * Android returns nothing unless the app has focus, and Wayland
         * delivers no offer to an unfocused client. NEVER IMPLEMENT
         * PASTE WITH THIS — that is the Paste command, and it is
         * free. */
        public FutureClipReadRef readClipboard() {
            return new FutureClipReadRef(this, KayaApp.this, ++nextClipboardRead);
        }

        /** Declare what a widget takes from a paste. */
        public void setAccepts(Widget w, String... kinds) {
            emit(KayaWire.txSetAccepts(w.id, acceptList(kinds)));
        }

        /** DECLARE what a widget hands over when dragged: a clip in the
         * copy chain's own shapes plus the operations it allows
         * (docs/dnd-plan.md D1). declare() sends it; an EMPTY chain
         * withdraws. */
        public DragRef draggable(Widget w) {
            return new DragRef(this, w.id);
        }

        /** DECLARE that a widget receives drops, performing these
         * operations; naming NONE withdraws it. WHAT it takes is its
         * setAccepts list, which must be declared first — a destination
         * has one vocabulary, not two. */
        public void setDropTarget(Widget w, Op... ops) {
            int mask = 0;
            for (Op op : ops) {
                mask |= op.mask;
            }
            emit(KayaWire.txSetDropTarget(w.id, mask, 0, new Object[] {}));
        }

        /** ONE STAMPED COPY's drag declaration (docs/dnd-plan.md §4):
         * the template node and the copy's keys, outermost first. The
         * per-row payload an app declares after the row's insert; it
         * overrides the template's own for that copy and follows it
         * through a re-stamp. */
        public DragRef draggableAt(Node n, Object... keys) {
            return new DragRef(this, n.id, keys);
        }

        /** draggableAt's twin: ONE stamped copy receives drops with these
         * operations, taking what the template's setAccepts names. */
        public void setDropTargetAt(Node n, Object[] keys, Op... ops) {
            int mask = 0;
            for (Op op : ops) {
                mask |= op.mask;
            }
            emit(KayaWire.txSetDropTarget(n.id, mask, keys.length, keys));
        }

        /** Rows of this live For drag within their own collection
         * (docs/dnd-plan.md D8): the landing arrives at onDrop on the
         * For's own container and the app confirms with a move. */
        public void setReorderable(Widget container, boolean enabled) {
            emit(KayaWire.txSetReorderable(container.id, enabled ? 1 : 0));
        }

        /**
         * REQUEST the app's brand accent (docs/styling-plan.md D1/D2):
         * one packed sRGB hex ({@code 0xRRGGBB}) is the whole call, and
         * the core derives fill, on-fill, standalone and the
         * hover/pressed ramp per appearance. A REQUEST, NOT A COMMAND —
         * a platform may let its user override it (macOS does). SET
         * ONCE, BEFORE THE FIRST MOUNT: the root refuses a second write
         * and a late one.
         */
        public void brandAccent(int seed) {
            brandAccent(seed, null, null);
        }

        /**
         * The per-appearance form: either of {@code light} and
         * {@code dark} may be {@code null}, and {@code seed} fills what
         * they leave unstated. Overrides are clamped like anything else.
         * Boxed {@code Integer} because unstated is a real state and
         * Java cannot say it in argument position otherwise.
         */
        public void brandAccent(int seed, Integer light, Integer dark) {
            // The mask says which overrides ride along; the wire carries
            // 0 for an unstated one (spec.rs's set_brand_accent — bit 0
            // light, bit 1 dark).
            int mask = (light != null ? BRAND_MASK_LIGHT : 0)
                    | (dark != null ? BRAND_MASK_DARK : 0);
            emit(KayaWire.txSetBrandAccent(
                    seed, mask, light != null ? light : 0, dark != null ? dark : 0));
        }

        /**
         * REQUEST the app's brand typeface (docs/styling-plan.md D6,
         * Slice 2b): one family name is the whole call. THE FAMILY,
         * NEVER THE SCALE. A FAMILY A PLATFORM DOES NOT HAVE leaves that
         * platform's own typeface in place — each lowering gates on the
         * family being installed, because every font API renders
         * SOMETHING for a name it cannot match. SET ONCE, BEFORE THE
         * FIRST MOUNT.
         */
        public void brandTypeface(String family) {
            // The cast disambiguates the two reference overloads.
            brandTypeface(family, null, (byte[]) null);
        }

        /**
         * The per-platform form, plus the font-BYTES form: {@code font}
         * ships a font file the backend registers with its platform's
         * app-font API, taking that family over any name above. Either
         * may be {@code null}. THE PAIRS TRAVEL UNRESOLVED — a family
         * name is a lookup only the platform can do — and THE WIRE ORDER
         * IS THE ENUM'S, so a {@code HashMap} and an {@code EnumMap} of
         * the same rows emit the same record.
         */
        public void brandTypeface(String family, Map<Platform, String> platforms, byte[] font) {
            java.util.List<Object> pairs = new java.util.ArrayList<>();
            if (platforms != null) {
                for (Platform platform : Platform.values()) {
                    if (!platforms.containsKey(platform)) {
                        continue;
                    }
                    String row = platforms.get(platform);
                    // A Long and a String, in that order: read in twos by
                    // the root.
                    pairs.add(platform.wire);
                    pairs.add(row == null ? "" : row);
                }
            }
            // ONE COPY INTO CORE MEMORY, the handle consumed by this
            // transaction's submit.
            emit(KayaWire.txSetBrandTypeface(
                    font != null ? TYPEFACE_MASK_FONT : 0,
                    family == null ? "" : family,
                    pairs.toArray(),
                    font != null
                            ? new KayaWire.BlobHandle(KayaRing.blobRegister(font))
                            : ""));
        }

        /**
         * The ASSET form of the font slot: the same call, with the font
         * named rather than read. THE BYTES NEVER ENTER THE JVM'S HEAP.
         * Everything else is
         * {@link #brandTypeface(String, Map, byte[])}'s, verbatim.
         */
        /** Register a font FILE the app ships, so a `family` naming its family resolves on every platform (docs/looks-plan.md §3.7). */
        public void registerTypeface(Asset font) {
            if (font == null) {
                throw new IllegalArgumentException(
                        "kaya: registerTypeface got no asset — open one with tx.asset(\"fonts/...\")");
            }
            emit(KayaWire.txRegisterTypeface(new KayaWire.BlobHandle(font.blob())));
        }

        public void brandTypeface(String family, Map<Platform, String> platforms, Asset font) {
            java.util.List<Object> pairs = new java.util.ArrayList<>();
            if (platforms != null) {
                for (Platform platform : Platform.values()) {
                    if (!platforms.containsKey(platform)) {
                        continue;
                    }
                    String row = platforms.get(platform);
                    pairs.add(platform.wire);
                    pairs.add(row == null ? "" : row);
                }
            }
            emit(KayaWire.txSetBrandTypeface(
                    font != null ? TYPEFACE_MASK_FONT : 0,
                    family == null ? "" : family,
                    pairs.toArray(),
                    font != null
                            ? new KayaWire.BlobHandle(font.blob())
                            : ""));
        }

        /**
         * DECLARE the app's identity (docs/app-identity-plan.md,
         * docs/tasks-s3-plan.md N4). NO ARGUMENTS: the name it goes by,
         * the picture that stands for it and the reverse-DNS id it
         * registers under are the asset root's own identity.toml, which
         * the BUILD already reads, and the core reads the same file. SET
         * ONCE, BEFORE THE FIRST MOUNT.
         *
         * <p>STILL AN EXPLICIT CALL, because declaring an identity is a
         * POLICY: a declared app is a Dock app on macOS (ruling 1), so an
         * app that wants the platform's own identity declares none at all.
         */
        public void appIdentity() {
            // THE SLOTS RIDE EMPTY and the root fills them from the asset root's own
            // identity.toml: mask 0, no name, no blob. The record's shape is fixed, so
            // the icon slot is written either way, as an empty Str.
            emit(KayaWire.txSetAppIdentity(0, "", ""));
        }

        /**
         * Create an auxiliary window (capability-gated: phone hosts
         * reject at the root); materializes hidden, mountIn presents.
         */
        public WindowRef createWindow(long id) {
            emit(KayaWire.txCreateWindow(id));
            return new WindowRef(this, KayaApp.this, id);
        }

        /** The prop chain for an existing window (0 = the primary). */
        public WindowRef window(long id) {
            return new WindowRef(this, KayaApp.this, id);
        }

        /**
         * Close and forget an auxiliary window — also the veto
         * grammar's confirmation and the reconciliation after a
         * chrome close.
         */
        public void destroyWindow(long id) {
            emit(KayaWire.txDestroyWindow(id));
        }

        /** Mount a root into a specific window; mounting presents. */
        public void mountIn(long window, Widget root) {
            emit(KayaWire.txMount(window, root.id));
        }

        /**
         * Push a navigation entry onto the primary surface's stack
         * (entry ids are guest-allocated in the shared surface
         * namespace, the createWindow discipline); materializes
         * covered, mountIn presents it. Chains are the JVM spelling:
         * tx.pushEntry(7).title("detail").interceptBack(true).
         */
        public EntryRef pushEntry(long id) {
            emit(KayaWire.txPushEntry(0, id));
            return new EntryRef(this, KayaApp.this, id);
        }

        /** Push onto another window's stack (the System Settings
         * shape: a stack inside a desktop auxiliary). */
        public EntryRef pushEntryIn(long window, long id) {
            emit(KayaWire.txPushEntry(window, id));
            return new EntryRef(this, KayaApp.this, id);
        }

        /**
         * Pop the primary stack's top entry and forget its tree —
         * also the back-veto grammar's confirmation after
         * onBackRequested. Popping an empty stack is a scene error.
         */
        public void popEntry() {
            emit(KayaWire.txPopEntry(0));
        }

        public void popEntryIn(long window) {
            emit(KayaWire.txPopEntry(window));
        }

        /**
         * Request a sheet over the primary window (docs/sheet-plan.md):
         * a modal hosting a root, presented by mountIn. Sheet ids are
         * guest-allocated in the shared surface namespace:
         * tx.presentSheet(11).title("new task").interceptDismiss(true).
         */
        public SheetRef presentSheet(long id) {
            emit(KayaWire.txPresentSheet(0, id));
            return new SheetRef(this, KayaApp.this, id);
        }

        /** Request a sheet over another window or over a LIVE SHEET (the
         * chain: one child per parent). */
        public SheetRef presentSheetOver(long parent, long id) {
            emit(KayaWire.txPresentSheet(parent, id));
            return new SheetRef(this, KayaApp.this, id);
        }

        /**
         * Dismiss a live sheet and forget its tree, child sheets with
         * it — also the dismiss-veto grammar's confirmation after
         * onDismissRequested. An unknown sheet is a scene error.
         */
        public void dismissSheet(long id) {
            emit(KayaWire.txDismissSheet(id));
        }

        /**
         * Append a section to the primary window's section set
         * (section ids are guest-allocated in the shared surface
         * namespace). The set is APPEND-ONLY — no destruction grammar —
         * and every section's root is retained while covered: switching
         * is SELECTION, not lifecycle. mountIn fills its pane.
         */
        public SectionRef addSection(long id) {
            emit(KayaWire.txAddSection(0, id));
            return new SectionRef(this, KayaApp.this, id);
        }

        public SectionRef addSectionIn(long window, long id) {
            emit(KayaWire.txAddSection(window, id));
            return new SectionRef(this, KayaApp.this, id);
        }

        /** Select a section programmatically: configuration, never
         * echoes onSelected (the echo doctrine). */
        public void selectSection(long id) {
            emit(KayaWire.txSelectSection(0, id));
        }

        public void selectSectionIn(long window, long id) {
            emit(KayaWire.txSelectSection(window, id));
        }

        /** Add a document to the primary window (docs/doctabs-plan.md §2);
         * mountIn fills it, and the first a window gets is active. */
        public DocumentRef addDocument(long id) {
            return addDocumentIn(0, id);
        }

        public DocumentRef addDocumentIn(long window, long id) {
            emit(KayaWire.txAddDocument(window, id));
            return new DocumentRef(this, KayaApp.this, id);
        }

        /** The prop chain of a document already added. */
        public DocumentRef document(long id) {
            return new DocumentRef(this, KayaApp.this, id);
        }

        /** Make a document the active one: configuration, never echoes
         * onSelected. */
        public void selectDocument(long id) {
            emit(KayaWire.txSelectDocument(id));
        }

        /** Close a document and forget its tree — also the close-veto
         * grammar's confirmation after onCloseRequested. Never echoes
         * onClosed. A window left with no documents closes. */
        public void closeDocument(long id) {
            emit(KayaWire.txCloseDocument(id));
        }

        /** A shared region of the primary window at edge
         * (docs/doctabs-plan.md §1.7), a surface every document shares;
         * mountIn fills it. One per edge, after a document. */
        public long addRegion(long id, RegionEdge edge) {
            return addRegionIn(0, id, edge);
        }

        public long addRegionIn(long window, long id, RegionEdge edge) {
            emit(KayaWire.txAddRegion(window, id, edge.wire));
            return id;
        }

        // --- Menus: the command vocabulary (DESIGN.md, Menus) --------

        /** Create one item in the menu-item id space. Menu records are
         * LIVE-ZONE ONLY: build the catalog outside (tx.contextCatalog)
         * and attach it inside the template with Tpl.contextMenu. */
        MenuItem newMenuItem(int kind, String label, boolean ctx) {
            if (tplDepth > 0) {
                throw new IllegalStateException(
                        "kaya: menu items are live — build the context catalog in the"
                                + " live zone (tx.contextCatalog) and attach it inside the"
                                + " template with Tpl.contextMenu");
            }
            MenuItem m = new MenuItem(++menuItems, this, KayaApp.this, ctx);
            emit(KayaWire.txMenuItemCreate(m.id, kind));
            if (label != null) {
                emit(KayaWire.txSetMenuLabel(m.id, label));
            }
            return m;
        }

        /**
         * Reopen a RETAINED menu item — the append-at-any-time
         * discipline. Props mutate freely on every kind the prop applies
         * to; the root judges a misapplied prop exactly as at
         * construction.
         */
        public MenuItem menu(MenuItem item) {
            return new MenuItem(item.id, this, KayaApp.this, false);
        }

        /**
         * A context menu on a LIVE widget, with the platform's own
         * gesture. Calling it again appends more roots. The editable
         * text controls (entry, textarea) reject attachment at the root;
         * context items take no shortcuts.
         */
        public ContextRef contextMenu(Widget target) {
            return new ContextRef(this, target.id);
        }

        /**
         * Build a context catalog UNANCHORED — free root items for a
         * template-node anchor (menu items are live and shared across
         * stamped copies): Tpl.contextMenu attaches it inside the
         * template, and each activation carries the copy's key path.
         */
        public ContextCatalog contextCatalog() {
            return new ContextCatalog(this);
        }

        /**
         * Set the primary surface's title (the title bar on the
         * desktops, the switcher label on iOS, the task label on
         * Android).
         */
        public void windowTitle(String title) {
            emit(KayaWire.txSetWindowTitle(0, title));
        }

    }

    /**
     * A template body: the same declaration vocabulary with
     * template-node ids, plus element bindings.
     */
    public final class Tpl {
        private final Tx tx;

        Tpl(Tx tx) {
            this.tx = tx;
        }

        // PACKAGE-PRIVATE, for KayaRecords.collectionOf(Tpl, Class).
        // Not public: a guest that reached the live zone from inside a
        // template would cross zones.
        Tx tx() {
            return tx;
        }

        public Node widget(int kind) {
            Node n = new Node(++widgets);
            tx.emit(KayaWire.txCreateWidget(n.id, kind));
            tx.autoParent(n.id);
            return n;
        }

        // KEEP IT PRIVATE: both zones spell this `.setText(`, and the
        // sweep that keeps example guests off the explicit tier reads
        // lines rather than types, so only the compiler can hold the
        // rule here.
        private void setText(Node n, String text) {
            tx.emit(KayaWire.txSetText(n.id, text));
        }

        /**
         * Bind text to the element of the enclosing For, {@code level}
         * Fors up (0 = nearest).
         */
        public void bindTextElement(Node n, int level) {
            tx.emit(KayaWire.txBindTextElement(n.id, level, 0));
        }

        /** Bind a label's text to one field of the element; a String
         * field token only — the type pins it at compile time. */
        public void bindTextField(Node n, int level, KayaRecords.Field<String> f) {
            tx.emit(KayaWire.txBindTextElement(n.id, level, f.index));
        }

        public void bindCheckedField(Node n, int level, KayaRecords.Field<Boolean> f) {
            tx.emit(KayaWire.txBindCheckedElement(n.id, level, f.index));
        }

        /** Bind an image's source to one field of the element; a
         * byte[] field token only — the type pins it at compile time. */
        public void bindSourceField(Node n, int level, KayaRecords.Field<byte[]> f) {
            tx.emit(KayaWire.txBindSourceElement(n.id, level, f.index));
        }

        /**
         * Bind a slider's position, a progress bar's fraction or a
         * choice widget's selected index to one field of the element. A
         * {@code Double} token and only ever a Double one: Value is F64
         * in the spec and the root refuses an I64 field by name, so a
         * row holding an option INDEX declares that component
         * {@code double}.
         */
        public void bindValueField(Node n, int level, KayaRecords.Field<Double> f) {
            tx.emit(KayaWire.txBindValueElement(n.id, level, f.index));
        }

        /**
         * A template node's flex weight within its row/column, and the
         * half {@link #scroll} needs: a viewport nothing constrains hugs
         * its content and never overflows. A Node carries no
         * transaction, so the setter after construction is the spelling
         * here, as for every prop below.
         */
        public void setGrow(Node n, double weight) {
            tx.emit(KayaWire.txSetGrow(n.id, weight));
        }

        /** A stamped copy's cross-axis stretch, the blueprint twin of
         * {@link Tx#setFill(Widget, boolean)}. */
        public void setFill(Node n, boolean on) {
            tx.emit(KayaWire.txSetFill(n.id, on));
        }

        /** A stamped overlay's place, the blueprint twin of {@link Tx#setPlace}. */
        public void setPlace(Node n, Place place) {
            tx.emit(KayaWire.txSetPlace(n.id, place.wire));
        }

        /** A stamped container's cross-axis child placement, the blueprint
         * twin of {@link Tx#setAlign(Widget, Align)}. */
        public void setAlign(Node n, Align align) {
            tx.emit(KayaWire.txSetAlign(n.id, align.wire));
        }

        /** A stamped container filled with a platform tint, the blueprint
         * twin of {@link Tx#setFilled(Widget, Tint)} — a chat thread's
         * bubbles are stamped rows. */
        public void setFilled(Node n, Tint tint) {
            tx.emit(KayaWire.txSetFilled(n.id, tint.wire));
        }

        /** A stamped container's gradient ground, the blueprint twin of
         * {@link Tx#setGroundGradient}; a row field gives each copy its
         * album's colour. */
        /** A stamped container filled with one colour, or each copy's own
         * from a Color field (docs/looks-plan.md §3.2). */
        public void setFilledColor(Node n, Color color) {
            tx.emit(KayaWire.txSetFilled(n.id, KayaWire.TINT_COLOR));
            tx.emit(KayaWire.txSetColor(n.id, color.r(), color.g(), color.b(), color.a()));
        }

        public void setFilledColor(Node n, KayaRecords.Field<Color> f) {
            tx.emit(KayaWire.txSetFilled(n.id, KayaWire.TINT_COLOR));
            bindColorField(n, 0, f);
        }

        public void setGroundGradient(Node n, Color color) {
            tx.emit(KayaWire.txSetGround(n.id, KayaWire.GROUND_GRADIENT));
            tx.emit(KayaWire.txSetColor(n.id, color.r(), color.g(), color.b(), color.a()));
        }

        public void setGroundGradient(Node n, Signal<Color> s) {
            tx.emit(KayaWire.txSetGround(n.id, KayaWire.GROUND_GRADIENT));
            tx.emit(KayaWire.txBindColor(n.id, s.id));
        }

        public void setGroundGradient(Node n, KayaRecords.Field<Color> f) {
            tx.emit(KayaWire.txSetGround(n.id, KayaWire.GROUND_GRADIENT));
            bindColorField(n, 0, f);
        }

        /** A stamped container's image ground ({@link Tx#setGroundImage}). */
        public void setGroundImage(Node n, byte[] bytes) {
            tx.emit(KayaWire.txSetGround(n.id, KayaWire.GROUND_IMAGE));
            tx.emit(KayaWire.txSetSource(n.id, KayaRing.blobRegister(bytes)));
        }

        public void setGroundImage(Node n, Signal<byte[]> s) {
            tx.emit(KayaWire.txSetGround(n.id, KayaWire.GROUND_IMAGE));
            tx.emit(KayaWire.txBindSource(n.id, s.id));
        }

        public void setGroundImage(Node n, KayaRecords.Field<byte[]> f) {
            tx.emit(KayaWire.txSetGround(n.id, KayaWire.GROUND_IMAGE));
            tx.emit(KayaWire.txBindSourceElement(n.id, 0, f.index()));
        }

        /** A stamped image's clip ({@link Tx#setShape}). */
        public void setShape(Node n, Shape shape) {
            tx.emit(KayaWire.txSetShape(n.id, shape.wire));
        }

        /** A stamped label's tint ({@link Tx#setTint}): one for all, a
         * signal, or the row's own Tint field. */
        public void setTint(Node n, Tint tint) {
            tx.emit(KayaWire.txSetTint(n.id, tint.wire));
        }

        /** A stamped label's most lines, the rest truncated with the
         * platform's ellipsis (docs/media-player-plan.md M16 (2)). */
        public void setMaxLines(Node n, int lines) {
            tx.emit(KayaWire.txSetMaxLines(n.id, lines));
        }

        /** Every stamped copy in the platform's monospaced face (Tx.setMonospaced). */
        public void setMonospaced(Node n, boolean on) {
            tx.emit(KayaWire.txSetMonospaced(n.id, on));
        }

        /** Every stamped copy in an installed family (Tx.setFamily). */
        public void setFamily(Node n, String name) {
            tx.emit(KayaWire.txSetFamily(n.id, name));
        }

        /** Every stamped copy at a multiple of the platform's size (Tx.setTextScale). */
        public void setTextScale(Node n, double scale) {
            tx.emit(KayaWire.txSetTextScale(n.id, scale));
        }

        /** Every stamped copy at a face weight (Tx.setFontWeight). */
        public void setFontWeight(Node n, int weight) {
            tx.emit(KayaWire.txSetFontWeight(n.id, weight));
        }

        /** Every stamped copy slanted (Tx.setFontItalic). */
        public void setFontItalic(Node n, boolean on) {
            tx.emit(KayaWire.txSetFontItalic(n.id, on));
        }

        /** Every stamped copy at a face width (Tx.setFontWidth). */
        public void setFontWidth(Node n, int width) {
            tx.emit(KayaWire.txSetFontWidth(n.id, width));
        }

        public void setTint(Node n, Signal<Tint> s) {
            tx.emit(KayaWire.txBindTint(n.id, s.id));
        }

        public void setTint(Node n, KayaRecords.Field<Tint> f) {
            tx.emit(KayaWire.txBindTintElement(n.id, 0, f.index()));
        }

        /** A stamped container's selected surface ({@link Tx#setSelected}). */
        public void setSelected(Node n, boolean on) {
            tx.emit(KayaWire.txSetSelected(n.id, on));
        }

        public void setSelected(Node n, Signal<Boolean> s) {
            tx.emit(KayaWire.txBindSelected(n.id, s.id));
        }

        public void setSelected(Node n, KayaRecords.Field<Boolean> f) {
            tx.emit(KayaWire.txBindSelectedElement(n.id, 0, f.index()));
        }

        /** A stamped copy off the screen and out of the layout ({@link Tx#setHidden});
         * bound to the row's field, each copy hides on its own. */
        public void setHidden(Node n, boolean on) {
            tx.emit(KayaWire.txSetHidden(n.id, on));
        }

        public void setHidden(Node n, Signal<Boolean> s) {
            tx.emit(KayaWire.txBindHidden(n.id, s.id));
        }

        public void setHidden(Node n, KayaRecords.Field<Boolean> f) {
            tx.emit(KayaWire.txBindHiddenElement(n.id, 0, f.index()));
        }

        /** Every stamped copy of this container takes a click as a whole,
         * the handler handed the copy's keys ({@link Tx#onActivate}). */
        public void onActivate(Node n, BiConsumer<Tx, List<Object>> handler) {
            tx.emit(KayaWire.txSetActivatable(n.id, true));
            nodeActivates.put(n.id, handler);
        }

        /** The user picked a stamped copy of this container, the handler
         * handed the copy's keys ({@link Tx#onSelect}). */
        public void onSelect(Node n, BiConsumer<Tx, List<Object>> handler) {
            tx.emit(KayaWire.txSetActivatable(n.id, true));
            nodeSelects.put(n.id, handler);
        }

        /** A stamped image's bound, the blueprint twin of
         * {@link Tx#setMaxWidth(Widget, double)}. */
        public void setMaxWidth(Node n, double points) {
            tx.emit(KayaWire.txSetMaxWidth(n.id, points));
        }

        public void setMaxHeight(Node n, double points) {
            tx.emit(KayaWire.txSetMaxHeight(n.id, points));
        }

        /** A stamped grid's auto columns at a floor, the blueprint twin
         * of {@link Tx#setColumnsAuto(Widget, double)}. */
        public void setColumnsAuto(Node n, double minWidth) {
            tx.emit(KayaWire.txSetColumns(n.id, 0));
            tx.emit(KayaWire.txSetMinColumnWidth(n.id, minWidth));
        }

        /** A stamped row that flows onto new lines, the blueprint twin
         * of {@link Tx#setWrap(Widget, boolean)}. */
        public void setWrap(Node n, boolean on) {
            tx.emit(KayaWire.txSetWrap(n.id, on));
        }

        /** A stamped textarea that submits on Return
         * (docs/submit-plan.md S2), the blueprint twin of
         * {@link Widget#submits()}. */
        public void setSubmits(Node n, boolean on) {
            tx.emit(KayaWire.txSetSubmits(n.id, on));
        }

        public void setFormat(Node n, NumberFormat format) {
            tx.emit(KayaWire.txSetFormat(n.id, numberFormatWire(format)));
        }

        /** A stamped slider's granularity (docs/slider-plan.md S1):
         * constant across the copies, like the range. */
        public void setStep(Node n, double step) {
            tx.emit(KayaWire.txSetStep(n.id, step));
        }

        /** A stamped slider's tick spacing (docs/slider-plan.md S5),
         * constant for setStep's reason. */
        public void setTickSpacing(Node n, double spacing) {
            tx.emit(KayaWire.txSetTickSpacing(n.id, spacing));
        }

        /** A stamped number field's bounds (docs/number-field-plan.md §2),
         * constant across the copies. */
        public void setMin(Node n, double min) {
            tx.emit(KayaWire.txSetMin(n.id, min));
        }

        public void setMax(Node n, double max) {
            tx.emit(KayaWire.txSetMax(n.id, max));
        }

        /** A stamped colour picker's alpha, constant across the copies. */
        public void setAlpha(Node n, boolean on) {
            tx.emit(KayaWire.txSetAlpha(n.id, on));
        }

        /** How every stamped copy's video view fits its picture. */
        public void setFit(Node n, Fit fit) {
            tx.emit(KayaWire.txSetFit(n.id, fit.wire));
        }

        /** Every stamped copy's image phase, the blueprint twin of
         * {@link Tx#setPhase}. */
        public void setPhase(Node n, ImagePhase phase) {
            tx.emit(KayaWire.txSetPhase(n.id, phase.wire));
        }

        public void setPhase(Node n, Signal<ImagePhase> s) {
            tx.emit(KayaWire.txBindPhase(n.id, s.id));
        }

        /** The row's own field: each copy's phase by its row. */
        public void setPhase(Node n, KayaRecords.Field<ImagePhase> f) {
            tx.emit(KayaWire.txBindPhaseElement(n.id, 0, f.index));
        }

        /** What every stamped copy of this field holds, the blueprint
         * twin of {@link Tx#setContentType}. */
        public void setContentType(Node n, ContentType content) {
            tx.emit(KayaWire.txSetContentType(n.id, Objects.requireNonNull(content,
                    "kaya: setContentType takes a ContentType; NONE takes the hint away").wire));
        }

        /** Whether every stamped copy of this secure field shows its text,
         * the blueprint twin of {@link Tx#setRevealed}. */
        public void setRevealed(Node n, boolean on) {
            tx.emit(KayaWire.txSetRevealed(n.id, on));
        }

        public void setRevealed(Node n, Signal<Boolean> s) {
            tx.emit(KayaWire.txBindRevealed(n.id, s.id));
        }

        /** The row's own field: each copy shows its text by its row. */
        public void setRevealed(Node n, KayaRecords.Field<Boolean> f) {
            tx.emit(KayaWire.txBindRevealedElement(n.id, 0, f.index));
        }

        /** Every stamped expander's second header line, the blueprint
         * twin of {@link Tx#setSummary}. */
        public void setSummary(Node n, String text) {
            tx.emit(KayaWire.txSetSummary(n.id, text));
        }

        public void setSummary(Node n, Signal<String> s) {
            tx.emit(KayaWire.txBindSummary(n.id, s.id));
        }

        public void setSummary(Node n, KayaRecords.Field<String> f) {
            tx.emit(KayaWire.txBindSummaryElement(n.id, 0, f.index));
        }

        /** Every stamped button's or expander's glyph, the blueprint twin
         * of {@link Tx#setSymbol}. */
        public void setSymbol(Node n, Symbol symbol) {
            tx.emit(KayaWire.txSetSymbol(n.id, symbol.wire));
        }

        /** Every stamped symbol button draws its title beside the glyph. */
        public void setTitled(Node n, boolean on) {
            tx.emit(KayaWire.txSetTitled(n.id, on));
        }

        /** Every stamped copy's glyph from its row's Symbol field
         * (docs/media-player-plan.md M16 (21)). */
        public void setSymbol(Node n, KayaRecords.Field<Symbol> f) {
            tx.emit(KayaWire.txBindSymbolElement(n.id, 0, f.index()));
        }

        /** Every stamped copy carries its own show/hide toggle; each flip
         * reaches {@link KayaApp#onToggle(Node, ToggleHandler)} with the
         * copy's keys. */
        public void setRevealable(Node n) {
            tx.emit(KayaWire.txSetRevealable(n.id, true));
        }

        /** Every stamped copy's video view box ratio. */
        public void setAspect(Node n, int width, int height) {
            tx.emit(KayaWire.txSetAspect(n.id, aspectWire(width, height)));
        }

        /** A stamped range's least gap (docs/range-plan.md §2), constant
         * across the copies. */
        public void setMinGap(Node n, double gap) {
            tx.emit(KayaWire.txSetMinGap(n.id, gap));
        }

        /** What a stamped range's thumbs speak (docs/range-plan.md §8
         * ruling 2). */
        public void setLowLabel(Node n, String label) {
            tx.emit(KayaWire.txSetLowLabel(n.id, label));
        }

        public void setLowLabel(Node n, Signal<String> s) {
            tx.emit(KayaWire.txBindLowLabel(n.id, s.id));
        }

        public void setLowLabel(Node n, KayaRecords.Field<String> f) {
            tx.emit(KayaWire.txBindLowLabelElement(n.id, 0, f.index));
        }

        public void setHighLabel(Node n, String label) {
            tx.emit(KayaWire.txSetHighLabel(n.id, label));
        }

        public void setHighLabel(Node n, Signal<String> s) {
            tx.emit(KayaWire.txBindHighLabel(n.id, s.id));
        }

        public void setHighLabel(Node n, KayaRecords.Field<String> f) {
            tx.emit(KayaWire.txBindHighLabelElement(n.id, 0, f.index));
        }

        /**
         * What a stamped copy MEANS — semantic emphasis, never
         * appearance. A CONSTANT, not a source, for
         * {@link #setAccepts}'s reason; the root refuses a role on a
         * kind it does not fit at DECLARE time.
         */
        public void setRole(Node n, Role role) {
            tx.emit(KayaWire.txSetRole(n.id, role.wire));
        }

        /**
         * A stamped CONTAINER's own padding, in DIP — the window inset
         * one level down. Const for {@link #setRole}'s reason, and
         * container kinds only, which the root says at declare time.
         */
        public void setInset(Node n, double pad) {
            tx.emit(KayaWire.txSetInset(n.id, pad));
        }

        /** The inset pair: the top and bottom, then the leading and
         * trailing sides (docs/styling-plan.md D3). */
        public void setInset(Node n, double vertical, double horizontal) {
            tx.emit(KayaWire.txSetInset(n.id, vertical));
            tx.emit(KayaWire.txSetInsetX(n.id, horizontal));
        }

        // THE ACCESSIBILITY PROPS, one setter per source. A CONSTANT ID
        // ON EVERY COPY IS LEGAL and nothing catches the collision:
        // reach for the row's own field when something outside kaya must
        // tell the copies apart.

        /** A template node's accessibility identifier, one constant for
         * every stamped copy — the blueprint twin of
         * {@link Tx#setA11yId(Widget, String)}. */
        public void setA11yId(Node n, String id) {
            tx.emit(KayaWire.txSetA11yId(n.id, id));
        }

        public void setA11yId(Node n, Signal<String> s) {
            tx.emit(KayaWire.txBindA11yId(n.id, s.id));
        }

        /** An identifier from the row's own field — a per-copy key for
         * whatever addresses these rows from outside. */
        public void setA11yId(Node n, KayaRecords.Field<String> f) {
            bindA11yIdField(n, 0, f);
        }

        /** Bind a node's identifier to one field of the element,
         * {@code level} Fors up (0 = nearest) — the only way to read an
         * OUTER row's field from a nested template. */
        public void bindA11yIdField(Node n, int level, KayaRecords.Field<String> f) {
            tx.emit(KayaWire.txBindA11yIdElement(n.id, level, f.index));
        }

        /** What an assistive client SPEAKS for every stamped copy — the
         * blueprint twin of {@link Tx#setA11yLabel(Widget, String)}. */
        public void setA11yLabel(Node n, String label) {
            tx.emit(KayaWire.txSetA11yLabel(n.id, label));
        }

        public void setA11yLabel(Node n, Signal<String> s) {
            tx.emit(KayaWire.txBindA11yLabel(n.id, s.id));
        }

        /** The row's own field as the spoken name: each copy announces
         * itself. */
        public void setA11yLabel(Node n, KayaRecords.Field<String> f) {
            bindA11yLabelField(n, 0, f);
        }

        public void bindA11yLabelField(Node n, int level, KayaRecords.Field<String> f) {
            tx.emit(KayaWire.txBindA11yLabelElement(n.id, level, f.index));
        }

        /** A stamped copy's HELP TEXT, the blueprint twin of
         * {@link Tx#setHelp(Widget, String)}; the field arm is the case
         * the zone exists for. */
        public void setHelp(Node n, String text) {
            tx.emit(KayaWire.txSetHelp(n.id, text));
        }

        public void setHelp(Node n, Signal<String> s) {
            tx.emit(KayaWire.txBindHelp(n.id, s.id));
        }

        public void setHelp(Node n, KayaRecords.Field<String> f) {
            bindHelpField(n, 0, f);
        }

        public void bindHelpField(Node n, int level, KayaRecords.Field<String> f) {
            tx.emit(KayaWire.txBindHelpElement(n.id, level, f.index));
        }

        /** A stamped field's PROMPT while it is empty, the blueprint
         * twin of {@link Tx#setPlaceholder(Widget, String)}. */
        public void setPlaceholder(Node n, String text) {
            tx.emit(KayaWire.txSetPlaceholder(n.id, text));
        }

        public void setPlaceholder(Node n, Signal<String> s) {
            tx.emit(KayaWire.txBindPlaceholder(n.id, s.id));
        }

        public void setPlaceholder(Node n, KayaRecords.Field<String> f) {
            bindPlaceholderField(n, 0, f);
        }

        public void bindPlaceholderField(Node n, int level, KayaRecords.Field<String> f) {
            tx.emit(KayaWire.txBindPlaceholderElement(n.id, level, f.index));
        }

        /** A stamped link's DESTINATION, the blueprint twin of
         * {@link Tx#setHref(Widget, String)}. */
        public void setHref(Node n, String url) {
            tx.emit(KayaWire.txSetHref(n.id, url));
        }

        public void setHref(Node n, Signal<String> s) {
            tx.emit(KayaWire.txBindHref(n.id, s.id));
        }

        public void setHref(Node n, KayaRecords.Field<String> f) {
            bindHrefField(n, 0, f);
        }

        public void bindHrefField(Node n, int level, KayaRecords.Field<String> f) {
            tx.emit(KayaWire.txBindHrefElement(n.id, level, f.index));
        }

        /**
         * What ACTIVATING a stamped copy does — a verb phrase, the
         * blueprint twin of {@link Tx#setA11yHint(Widget, String)}. THE
         * ONE A11Y PROP THAT IS NOT UNIVERSAL: the root admits it on the
         * activation kinds alone (button, checkbox, select, radio), and
         * a hint elsewhere fails the BUILD.
         */
        public void setA11yHint(Node n, String hint) {
            tx.emit(KayaWire.txSetA11yHint(n.id, hint));
        }

        public void setA11yHint(Node n, Signal<String> s) {
            tx.emit(KayaWire.txBindA11yHint(n.id, s.id));
        }

        public void setA11yHint(Node n, KayaRecords.Field<String> f) {
            bindA11yHintField(n, 0, f);
        }

        public void bindA11yHintField(Node n, int level, KayaRecords.Field<String> f) {
            tx.emit(KayaWire.txBindA11yHintElement(n.id, level, f.index));
        }

        /**
         * Declare what every stamped copy takes from a paste — the
         * closed kinds by name ({@link KayaApp#ACCEPT_TEXT} and friends)
         * plus any custom format ids. WITHOUT THIS
         * {@link KayaApp#onPaste(Node, PasteHandler)} NEVER FIRES: every
         * backend gates the paste occurrence on the focused widget's
         * accept list. A CONSTANT, NOT A SOURCE, unlike the a11y props
         * above: what a control can take is a fact about the PROTOTYPE.
         */
        public void setAccepts(Node n, String... kinds) {
            tx.emit(KayaWire.txSetAccepts(n.id, acceptList(kinds)));
        }

        /** Every stamped copy of n hands over this payload with its own
         * identity, each representation a constant or the row's own field
         * (docs/dnd-plan.md §4); a copy's OWN payload is
         * {@link Tx#draggableAt}, constants only, and the copy's keys reach
         * the app through {@link KayaApp#onDragEnded(Node, DragEndedHandler)}. */
        public TplDragRef draggable(Node n) {
            return new TplDragRef(tx, n.id);
        }

        /** Every stamped copy of n receives drops with these operations,
         * taking what setAccepts names; the landing arrives at
         * {@link KayaApp#onDrop(Node, DropHandler)} with the copy's keys. */
        public void setDropTarget(Node n, Op... ops) {
            int mask = 0;
            for (Op op : ops) {
                mask |= op.mask;
            }
            tx.emit(KayaWire.txSetDropTarget(n.id, mask, 0, new Object[] {}));
        }

        // The template flavor of the sugar: bindings take field
        // tokens, containers take their body.
        public Node row(Runnable body) {
            return containerOf(KayaWire.KIND_ROW, body);
        }

        public Node layers(Runnable body) {
            return containerOf(KayaWire.KIND_LAYERS, body);
        }

        public Node column(Runnable body) {
            return containerOf(KayaWire.KIND_COLUMN, body);
        }

        /** A vertical scroll viewport over EXACTLY ONE child, per
         * stamped copy (declare it in the body; the scene rejects a
         * second). Weight it with {@link #setGrow} for the reason
         * {@link Tx#scroll} states — a Node has no chain to put the
         * .grow(1) on. */
        public Node scroll(Runnable body) {
            return containerOf(KayaWire.KIND_SCROLL, body);
        }

        /**
         * A grid laying each copy's children out row-major into
         * {@code columns} columns — the template twin of
         * {@link Tx#grid(int, Runnable)}. The count describes the
         * PROTOTYPE, so it is a constant. ALIGNMENT IS PER COPY: a grid
         * in a template does not line its columns up ACROSS copies.
         */
        public Node grid(int columns, Runnable body) {
            Node parent = widget(KayaWire.KIND_GRID);
            tx.emit(KayaWire.txSetColumns(parent.id, columns));
            parents.add(parent.id);
            if (body != null) {
                body.run();
            }
            parents.remove(parents.size() - 1);
            return parent;
        }

        /** A LABELLED ROW per stamped copy (docs/forms-plan.md): the
         * label names the one control the body declares, with an
         * optional trailing button after it. */
        public Node labeled(String label, Runnable body) {
            return labeledOf(() -> label(label), body);
        }

        public Node labeled(Signal<String> label, Runnable body) {
            return labeledOf(() -> label(label), body);
        }

        public Node labeled(KayaRecords.Field<String> label, Runnable body) {
            return labeledOf(() -> label(label), body);
        }

        private Node labeledOf(Runnable name, Runnable body) {
            Node parent = widget(KayaWire.KIND_LABELED);
            parents.add(parent.id);
            name.run();
            if (body != null) {
                body.run();
            }
            parents.remove(parents.size() - 1);
            return parent;
        }

        /** An EXPANDER per stamped copy (docs/expander-plan.md K10): its
         * expanded state is a Bool field of the row (or, in a When outside
         * any For, a signal), which the toggle handler writes back, since
         * a re-stamped copy reads its row. Toggles reach
         * {@link KayaApp#onToggle(Node, ToggleHandler)} with the keys. */
        public Node expander(String text, KayaRecords.Field<Boolean> expanded, Runnable body) {
            return expanderOf(n -> setText(n, text),
                    n -> tx.emit(KayaWire.txBindExpandedElement(n.id, 0, expanded.index)), body);
        }

        public Node expander(Signal<String> text, KayaRecords.Field<Boolean> expanded,
                Runnable body) {
            return expanderOf(n -> tx.emit(KayaWire.txBindText(n.id, text.id)),
                    n -> tx.emit(KayaWire.txBindExpandedElement(n.id, 0, expanded.index)), body);
        }

        public Node expander(KayaRecords.Field<String> text, KayaRecords.Field<Boolean> expanded,
                Runnable body) {
            return expanderOf(n -> bindTextField(n, 0, text),
                    n -> tx.emit(KayaWire.txBindExpandedElement(n.id, 0, expanded.index)), body);
        }

        public Node expander(String text, Signal<Boolean> expanded, Runnable body) {
            return expanderOf(n -> setText(n, text),
                    n -> tx.emit(KayaWire.txBindExpanded(n.id, expanded.id)), body);
        }

        public Node expander(Signal<String> text, Signal<Boolean> expanded, Runnable body) {
            return expanderOf(n -> tx.emit(KayaWire.txBindText(n.id, text.id)),
                    n -> tx.emit(KayaWire.txBindExpanded(n.id, expanded.id)), body);
        }

        public Node expander(KayaRecords.Field<String> text, Signal<Boolean> expanded,
                Runnable body) {
            return expanderOf(n -> bindTextField(n, 0, text),
                    n -> tx.emit(KayaWire.txBindExpanded(n.id, expanded.id)), body);
        }

        private Node expanderOf(Consumer<Node> header, Consumer<Node> expanded, Runnable body) {
            Node n = containerOf(KayaWire.KIND_EXPANDER, body);
            header.accept(n);
            expanded.accept(n);
            return n;
        }

        /** A spacer: the live zone's PURE SUGAR for an empty grown
         * column, one copy per stamp, eating the leftover main-axis
         * space between that copy's siblings. */
        public Node spacer() {
            Node n = widget(KayaWire.KIND_COLUMN);
            tx.emit(KayaWire.txSetGrow(n.id, 1.0));
            return n;
        }

        private Node containerOf(int kind, Runnable body) {
            Node parent = widget(kind);
            parents.add(parent.id);
            if (body != null) {
                body.run();
            }
            parents.remove(parents.size() - 1);
            return parent;
        }

        // One name per widget; the argument's type picks the
        // addressable source (constant, signal, or element field).
        // Arguments describing the PROTOTYPE instead — a slider's range,
        // a grid's column count, a choice widget's options — stay plain
        // constants, because every copy has them.
        public Node label(String text) {
            Node n = widget(KayaWire.KIND_LABEL);
            setText(n, text);
            return n;
        }

        public Node label(Signal<String> s) {
            Node n = widget(KayaWire.KIND_LABEL);
            tx.emit(KayaWire.txBindText(n.id, s.id));
            return n;
        }

        public Node label(KayaRecords.Field<String> f) {
            Node n = widget(KayaWire.KIND_LABEL);
            bindTextField(n, 0, f);
            return n;
        }

        /** A label wearing the heading role — the h1 tradition,
         * stamped. */
        public Node heading(String text) {
            Node n = label(text);
            setRole(n, Role.HEADING);
            return n;
        }

        public Node heading(Signal<String> s) {
            Node n = label(s);
            setRole(n, Role.HEADING);
            return n;
        }

        public Node heading(KayaRecords.Field<String> f) {
            Node n = label(f);
            setRole(n, Role.HEADING);
            return n;
        }

        /** A label wearing the caption role — the footnote under the
         * content it explains, stamped. */
        public Node caption(String text) {
            Node n = label(text);
            setRole(n, Role.CAPTION);
            return n;
        }

        public Node caption(Signal<String> s) {
            Node n = label(s);
            setRole(n, Role.CAPTION);
            return n;
        }

        public Node caption(KayaRecords.Field<String> f) {
            Node n = label(f);
            setRole(n, Role.CAPTION);
            return n;
        }

        /**
         * A button with its caption, in the blueprint. Its handler is
         * registered against the template node
         * ({@code app.onClick(node, (tx, keys) -> …)}) because a stamped
         * copy's click names the copy, which is why there is no
         * caption-plus-handler overload here.
         */
        public Node button(String text) {
            Node n = widget(KayaWire.KIND_BUTTON);
            setText(n, text);
            return n;
        }

        public Node button(Signal<String> s) {
            Node n = widget(KayaWire.KIND_BUTTON);
            tx.emit(KayaWire.txBindText(n.id, s.id));
            return n;
        }

        /** A button captioned from the row's own field — the "delete
         * <that row's title>" shape, which only this zone can spell. */
        public Node button(KayaRecords.Field<String> f) {
            Node n = widget(KayaWire.KIND_BUTTON);
            bindTextField(n, 0, f);
            return n;
        }

        /** A constant image in the blueprint: the bytes register once,
         * at record time, and every stamp shows them. */
        public Node image(byte[] source) {
            Node n = widget(KayaWire.KIND_IMAGE);
            tx.emit(KayaWire.txSetSource(n.id, KayaRing.blobRegister(source)));
            return n;
        }

        /** A symbol per stamped copy (docs/looks-plan.md §3.1); setSymbol with
         * a row's Symbol field gives each copy its own. */
        public Node icon(Symbol symbol) {
            Node n = widget(KayaWire.KIND_ICON);
            setSymbol(n, symbol);
            return n;
        }

        public Node image(Signal<byte[]> s) {
            Node n = widget(KayaWire.KIND_IMAGE);
            tx.emit(KayaWire.txBindSource(n.id, s.id));
            return n;
        }

        public Node image(KayaRecords.Field<byte[]> f) {
            Node n = widget(KayaWire.KIND_IMAGE);
            bindSourceField(n, 0, f);
            return n;
        }

        /**
         * A canvas per stamped copy (docs/canvas-plan.md §3.1). The
         * drawing is declared with the node, so every copy is born with
         * it; {@link Tx#drawAt} re-declares one copy's afterwards. NO
         * SIZE POLICY IN THIS ZONE, and the COMPILER is the refusal:
         * {@link Node} carries no {@code fixed}, {@code onDraw} or
         * {@code onTick} (docs/deferred.md's template-zone size policy
         * entry).
         */
        public Node canvas(Viewbox viewbox, Consumer<Draw> body) {
            Node n = widget(KayaWire.KIND_CANVAS);
            Draw d = new Draw(viewbox);
            body.accept(d);
            tx.emit(KayaWire.txSetDrawing(n.id, viewbox.w, viewbox.h, d.ops.size(), 0,
                d.ops.toArray()));
            return n;
        }

        /**
         * Attach a live-built context catalog (tx.contextCatalog) to a
         * template node: every stamped copy shows the same catalog, and
         * each activation carries that copy's key path. An item takes
         * exactly one anchor, so a second attach throws here.
         */
        public void contextMenu(Node n, ContextCatalog catalog) {
            if (catalog.attached) {
                throw new IllegalStateException(
                        "kaya: a context catalog takes exactly one anchor");
            }
            catalog.attached = true;
            for (long root : catalog.roots) {
                tx.emit(KayaWire.txContextAttachNode(n.id, root));
            }
        }

        /**
         * After contextMenu: on each stamped copy, {@code item} reads the
         * row's own string field (docs/media-player-plan.md M26), followed
         * when the field changes.
         */
        public void contextLabel(Node n, MenuItem item, KayaRecords.Field<String> field) {
            tx.emit(KayaWire.txContextLabelNode(n.id, item.id, 0, field.index));
        }

        /** Register a toggle handler on a template node — the bridge
         * the typed record sugar routes through. */
        public void onToggleNode(Node n, ToggleHandler handler) {
            KayaApp.this.onToggle(n, handler);
        }

        /** Register a pick handler on a template date picker — the
         * bridge the typed record sugar routes through. */
        public void onDateNode(Node n, DateHandler handler) {
            KayaApp.this.onDate(n, handler);
        }

        /** Register a colour handler on a template colour picker. */
        public void onColorNode(Node n, ColorHandler handler) {
            KayaApp.this.onColor(n, handler);
        }

        /** Register a pick handler on a template time picker. */
        public void onTimeNode(Node n, TimeHandler handler) {
            KayaApp.this.onTime(n, handler);
        }

        /** A date picker in the blueprint at a constant date; register
         * its handler with app.onDate, which hands it the stamped copy's
         * keys. */
        public Node datePicker(LocalDate date) {
            Node n = widget(KayaWire.KIND_DATE_PICKER);
            tx.emit(KayaWire.txSetDate(n.id, date.getYear(), date.getMonthValue(),
                    date.getDayOfMonth()));
            return n;
        }

        public Node datePicker(Signal<LocalDate> s) {
            Node n = widget(KayaWire.KIND_DATE_PICKER);
            tx.emit(KayaWire.txBindDate(n.id, s.id));
            return n;
        }

        /** A date picker bound to one field of the element — each copy
         * showing its own row's date (docs/datetime-plan.md D10). */
        public Node datePicker(KayaRecords.Field<LocalDate> f) {
            Node n = widget(KayaWire.KIND_DATE_PICKER);
            bindDateField(n, 0, f);
            return n;
        }

        /** A colour picker in the blueprint: the date picker's three
         * sources (docs/color-picker-plan.md §2). */
        public Node colorPicker(Color color) {
            Node n = widget(KayaWire.KIND_COLOR_PICKER);
            tx.emit(KayaWire.txSetColor(n.id, color.r(), color.g(), color.b(), color.a()));
            return n;
        }

        public Node colorPicker(Signal<Color> s) {
            Node n = widget(KayaWire.KIND_COLOR_PICKER);
            tx.emit(KayaWire.txBindColor(n.id, s.id));
            return n;
        }

        public Node colorPicker(KayaRecords.Field<Color> f) {
            Node n = widget(KayaWire.KIND_COLOR_PICKER);
            bindColorField(n, 0, f);
            return n;
        }

        /** A video view per stamped copy, showing one player
         * (docs/media-plan.md §7b); a row's own player field is the usual
         * source. */
        public Node video(Player player) {
            Node n = widget(KayaWire.KIND_VIDEO);
            tx.emit(KayaWire.txSetPlayer(n.id, player == null ? 0 : player.id));
            return n;
        }

        /** Each copy shows its row's player field; a row whose player is
         * released, or null, shows nothing. */
        public Node video(KayaRecords.Field<Player> f) {
            Node n = widget(KayaWire.KIND_VIDEO);
            tx.emit(KayaWire.txBindPlayerElement(n.id, 0, f.index()));
            return n;
        }

        /** A stamped range, the slider's three sources for each thumb, a
         * row's own fields being the point (a clip's trim in and out;
         * docs/range-plan.md §2). Register its handlers with
         * app.onRangeChanged / app.onRangeCommitted, keys first. */
        public Node range(double min, double max, double low, double high) {
            Node n = rangeOver(min, max);
            tx.emit(KayaWire.txSetLow(n.id, low));
            tx.emit(KayaWire.txSetHigh(n.id, high));
            return n;
        }

        public Node range(double min, double max, Signal<Double> low, Signal<Double> high) {
            Node n = rangeOver(min, max);
            tx.emit(KayaWire.txBindLow(n.id, low.id));
            tx.emit(KayaWire.txBindHigh(n.id, high.id));
            return n;
        }

        public Node range(double min, double max, KayaRecords.Field<Double> low,
                KayaRecords.Field<Double> high) {
            Node n = rangeOver(min, max);
            tx.emit(KayaWire.txBindLowElement(n.id, 0, low.index));
            tx.emit(KayaWire.txBindHighElement(n.id, 0, high.index));
            return n;
        }

        private Node rangeOver(double min, double max) {
            Node n = widget(KayaWire.KIND_RANGE);
            tx.emit(KayaWire.txSetMin(n.id, min));
            tx.emit(KayaWire.txSetMax(n.id, max));
            return n;
        }

        /** A time picker in the blueprint: the date picker's three
         * sources, hours and minutes. */
        public Node timePicker(LocalTime time) {
            Node n = widget(KayaWire.KIND_TIME_PICKER);
            tx.emit(KayaWire.txSetTime(n.id, time.getHour(), time.getMinute()));
            return n;
        }

        public Node timePicker(Signal<LocalTime> s) {
            Node n = widget(KayaWire.KIND_TIME_PICKER);
            tx.emit(KayaWire.txBindTime(n.id, s.id));
            return n;
        }

        public Node timePicker(KayaRecords.Field<LocalTime> f) {
            Node n = widget(KayaWire.KIND_TIME_PICKER);
            bindTimeField(n, 0, f);
            return n;
        }

        /** A checkbox in the blueprint; register its handler with
         * app.onToggle, which hands it the stamped copy's keys. */
        public Node checkbox(boolean checked) {
            Node n = widget(KayaWire.KIND_CHECKBOX);
            tx.emit(KayaWire.txSetChecked(n.id, checked));
            return n;
        }

        public Node checkbox(Signal<Boolean> s) {
            Node n = widget(KayaWire.KIND_CHECKBOX);
            tx.emit(KayaWire.txBindChecked(n.id, s.id));
            return n;
        }

        /** Binds a date picker's value to one field of the element;
         * Field&lt;LocalDate&gt; only, which keeps a picker off the long
         * field it shares a wire tag with. */
        public void bindDateField(Node n, int level, KayaRecords.Field<LocalDate> f) {
            tx.emit(KayaWire.txBindDateElement(n.id, level, f.index()));
        }

        /** Binds a colour picker's value to one field of the element. */
        public void bindColorField(Node n, int level, KayaRecords.Field<Color> f) {
            tx.emit(KayaWire.txBindColorElement(n.id, level, f.index()));
        }

        /** Binds a time picker's value to one field of the element. */
        public void bindTimeField(Node n, int level, KayaRecords.Field<LocalTime> f) {
            tx.emit(KayaWire.txBindTimeElement(n.id, level, f.index()));
        }

        /** A checkbox bound to one field of the element — each copy
         * showing its own row's state. */
        public Node checkbox(KayaRecords.Field<Boolean> f) {
            Node n = widget(KayaWire.KIND_CHECKBOX);
            bindCheckedField(n, 0, f);
            return n;
        }

        /**
         * A single-line text field per stamped copy, EMPTY — which is
         * why this takes nothing. The field is uncontrolled: each copy
         * owns its own text, and edits arrive as a change on this node
         * carrying the copy's keys. The overloads below SEED a copy
         * instead.
         */
        public Node entry() {
            return widget(KayaWire.KIND_ENTRY);
        }

        /**
         * An entry whose INITIAL text is one constant, the same in
         * every stamped copy. ONE WRITE PER COPY, NOT A BINDING (the
         * rule {@link Tx#setText(Widget, String)} states): nothing
         * pushes into it again.
         */
        public Node entry(String text) {
            Node n = widget(KayaWire.KIND_ENTRY);
            setText(n, text);
            return n;
        }

        public Node entry(Signal<String> s) {
            Node n = widget(KayaWire.KIND_ENTRY);
            tx.emit(KayaWire.txBindText(n.id, s.id));
            return n;
        }

        /**
         * An entry seeded from the row's own field. MIND THE FOLD: this
         * binding stays live, so a later {@code update_field} on that
         * component re-pushes the text into the copy, and a handler
         * folding each keystroke back into the field it seeded from
         * rewrites the field the user is typing in. Fold elsewhere, or
         * seed with {@link #entry()}.
         */
        public Node entry(KayaRecords.Field<String> f) {
            Node n = widget(KayaWire.KIND_ENTRY);
            bindTextField(n, 0, f);
            return n;
        }

        /** A multi-line editor per stamped copy: the entry's
         * uncontrolled contract over the platform's real multi-line
         * control, empty and owned by the copy. */
        public Node textarea() {
            return widget(KayaWire.KIND_TEXTAREA);
        }

        /** A textarea seeded with one constant — {@link #entry(String)}'s
         * one-write rule, one kind over. */
        public Node textarea(String text) {
            Node n = widget(KayaWire.KIND_TEXTAREA);
            setText(n, text);
            return n;
        }

        public Node textarea(Signal<String> s) {
            Node n = widget(KayaWire.KIND_TEXTAREA);
            tx.emit(KayaWire.txBindText(n.id, s.id));
            return n;
        }

        /** A textarea seeded from the row's own field, with
         * {@link #entry(KayaRecords.Field)}'s fold warning in full. */
        public Node textarea(KayaRecords.Field<String> f) {
            Node n = widget(KayaWire.KIND_TEXTAREA);
            bindTextField(n, 0, f);
            return n;
        }

        /** A RICH textarea per stamped copy whose document is a Document
         * FIELD of the row (docs/rich-text-plan.md §19): {@code rich}
         * first, then the bound document, which the core turns into that
         * copy's own set_rich_text. The user's acts fold into the row's
         * field as a live widget's fold into its mirror, so the app
         * writes a copy's document by patching the row and reads it back
         * off the row. A NAME OF ITS OWN because erasure makes
         * {@code textarea(Field&lt;Document&gt;)} the same method as
         * {@link #textarea(KayaRecords.Field)}. */
        public Node textareaRich(KayaRecords.Field<Document> f) {
            Node n = widget(KayaWire.KIND_TEXTAREA);
            tx.emit(KayaWire.txSetRich(n.id, true));
            // LEVEL 0 ONLY: the fold names the row by the occurrence's
            // own last key.
            if (!openFors.isEmpty()) {
                documentBinds.put(n.id,
                        new long[] {openFors.get(openFors.size() - 1), f.index});
            }
            tx.emit(KayaWire.txBindDocumentElement(n.id, 0, f.index));
            return n;
        }

        /** A search field per stamped copy: {@link #entry()}'s
         * uncontrolled contract under the platform's search chrome
         * (docs/search-plan.md), with the same three seeding overloads
         * for the same reason. */
        public Node search() {
            return widget(KayaWire.KIND_SEARCH);
        }

        public Node search(String text) {
            Node n = widget(KayaWire.KIND_SEARCH);
            setText(n, text);
            return n;
        }

        public Node search(Signal<String> s) {
            Node n = widget(KayaWire.KIND_SEARCH);
            tx.emit(KayaWire.txBindText(n.id, s.id));
            return n;
        }

        public Node search(KayaRecords.Field<String> f) {
            Node n = widget(KayaWire.KIND_SEARCH);
            bindTextField(n, 0, f);
            return n;
        }

        /** A secure field per stamped copy, with search's three seeding
         * overloads (docs/secure-entry-plan.md P9). */
        public Node secureField() {
            return widget(KayaWire.KIND_SECURE_FIELD);
        }

        public Node secureField(String text) {
            Node n = widget(KayaWire.KIND_SECURE_FIELD);
            setText(n, text);
            return n;
        }

        public Node secureField(Signal<String> s) {
            Node n = widget(KayaWire.KIND_SECURE_FIELD);
            tx.emit(KayaWire.txBindText(n.id, s.id));
            return n;
        }

        public Node secureField(KayaRecords.Field<String> f) {
            Node n = widget(KayaWire.KIND_SECURE_FIELD);
            bindTextField(n, 0, f);
            return n;
        }

        /** A progress bar in the blueprint at a constant fraction
         * (0..=1, domain-checked at the root): display-only, like label
         * and image, so nothing here reports. */
        public Node progress(double value) {
            Node n = widget(KayaWire.KIND_PROGRESS);
            tx.emit(KayaWire.txSetValue(n.id, value));
            return n;
        }

        public Node progress(Signal<Double> s) {
            Node n = widget(KayaWire.KIND_PROGRESS);
            tx.emit(KayaWire.txBindValue(n.id, s.id));
            return n;
        }

        /** A progress bar showing the row's OWN fraction — the per-row
         * case this zone exists for. */
        public Node progress(KayaRecords.Field<Double> f) {
            Node n = widget(KayaWire.KIND_PROGRESS);
            bindValueField(n, 0, f);
            return n;
        }

        /** A progress bar in the platform's activity mode: no fraction,
         * so nothing to source. */
        public Node progressIndeterminate() {
            Node n = widget(KayaWire.KIND_PROGRESS);
            tx.emit(KayaWire.txSetIndeterminate(n.id, true));
            return n;
        }

        /**
         * A slider over {@code min..max} at a constant position: the
         * range describes the prototype and is the same in every stamped
         * copy; the position is the part a source can vary. Its handler
         * is registered against the template node, for
         * {@link #button(String)}'s reason.
         */
        public Node slider(double min, double max, double value) {
            Node n = sliderOver(min, max);
            tx.emit(KayaWire.txSetValue(n.id, value));
            return n;
        }

        public Node slider(double min, double max, Signal<Double> value) {
            Node n = sliderOver(min, max);
            tx.emit(KayaWire.txBindValue(n.id, value.id));
            return n;
        }

        /** A slider sitting where the row's own field says. */
        public Node slider(double min, double max, KayaRecords.Field<Double> value) {
            Node n = sliderOver(min, max);
            bindValueField(n, 0, value);
            return n;
        }

        // The slider's shared head: the range every copy has, before
        // the overload applies whatever source carries the position.
        private Node sliderOver(double min, double max) {
            Node n = widget(KayaWire.KIND_SLIDER);
            tx.emit(KayaWire.txSetMin(n.id, min));
            tx.emit(KayaWire.txSetMax(n.id, max));
            return n;
        }

        /** A number field per stamped copy (docs/number-field-plan.md);
         * commits register against the node. */
        public Node numberField(double value) {
            Node n = widget(KayaWire.KIND_NUMBER_FIELD);
            tx.emit(KayaWire.txSetValue(n.id, value));
            return n;
        }

        public Node numberField(Signal<Double> value) {
            Node n = widget(KayaWire.KIND_NUMBER_FIELD);
            tx.emit(KayaWire.txBindValue(n.id, value.id));
            return n;
        }

        /** A number field holding the row's own field. */
        public Node numberField(KayaRecords.Field<Double> value) {
            Node n = widget(KayaWire.KIND_NUMBER_FIELD);
            bindValueField(n, 0, value);
            return n;
        }

        /**
         * A dropdown select over fixed options — each option becomes a
         * label child — at {@code selected}, the initial 0-based index.
         * THE OPTIONS ARE THE PROTOTYPE'S: every copy offers the same
         * list and only the choice varies. Its pick handler is
         * registered against the template node and receives each USER
         * pick's new index, as a {@code double}; programmatic writes
         * never echo.
         */
        public Node select(String[] options, int selected) {
            Node n = choice(KayaWire.KIND_SELECT, options);
            tx.emit(KayaWire.txSetValue(n.id, selected));
            return n;
        }

        public Node select(String[] options, Signal<Double> selected) {
            Node n = choice(KayaWire.KIND_SELECT, options);
            tx.emit(KayaWire.txBindValue(n.id, selected.id));
            return n;
        }

        /** A select remembering each row's OWN pick; the field is a
         * Double component, per {@link #bindValueField}. */
        public Node select(String[] options, KayaRecords.Field<Double> selected) {
            Node n = choice(KayaWire.KIND_SELECT, options);
            bindValueField(n, 0, selected);
            return n;
        }

        /** A radio group over fixed options — {@link #select(String[],
         * int)}'s contract in its inline presentation. */
        public Node radio(String[] options, int selected) {
            Node n = choice(KayaWire.KIND_RADIO, options);
            tx.emit(KayaWire.txSetValue(n.id, selected));
            return n;
        }

        public Node radio(String[] options, Signal<Double> selected) {
            Node n = choice(KayaWire.KIND_RADIO, options);
            tx.emit(KayaWire.txBindValue(n.id, selected.id));
            return n;
        }

        public Node radio(String[] options, KayaRecords.Field<Double> selected) {
            Node n = choice(KayaWire.KIND_RADIO, options);
            bindValueField(n, 0, selected);
            return n;
        }

        /** A segmented control — {@link #select(String[], int)}'s
         * contract as a strip (docs/segmented-plan.md G9). */
        public Node segmented(String[] segments, int selected) {
            Node n = choice(KayaWire.KIND_SEGMENTED, segments);
            tx.emit(KayaWire.txSetValue(n.id, selected));
            return n;
        }

        public Node segmented(String[] segments, Signal<Double> selected) {
            Node n = choice(KayaWire.KIND_SEGMENTED, segments);
            tx.emit(KayaWire.txBindValue(n.id, selected.id));
            return n;
        }

        public Node segmented(String[] segments, KayaRecords.Field<Double> selected) {
            Node n = choice(KayaWire.KIND_SEGMENTED, segments);
            bindValueField(n, 0, selected);
            return n;
        }

        /** A segmented control of symbol segments (G3). */
        public Node segmentedSymbols(Segment[] segments, int selected) {
            Node n = symbolSegments(segments);
            tx.emit(KayaWire.txSetValue(n.id, selected));
            return n;
        }

        public Node segmentedSymbols(Segment[] segments, Signal<Double> selected) {
            Node n = symbolSegments(segments);
            tx.emit(KayaWire.txBindValue(n.id, selected.id));
            return n;
        }

        public Node segmentedSymbols(Segment[] segments,
                KayaRecords.Field<Double> selected) {
            Node n = symbolSegments(segments);
            bindValueField(n, 0, selected);
            return n;
        }

        private Node symbolSegments(Segment[] segments) {
            Node n = widget(KayaWire.KIND_SEGMENTED);
            parents.add(n.id);
            for (Segment segment : segments) {
                Node o = widget(KayaWire.KIND_LABEL);
                setText(o, segment.name());
                tx.emit(KayaWire.txSetSymbol(o.id, segment.symbol().wire));
            }
            parents.remove(parents.size() - 1);
            return n;
        }

        // The choice kinds' shared head: the option labels. The index is
        // left to the caller's overload so each source keeps its own
        // type all the way to the wire.
        private Node choice(int kind, String[] options) {
            Node n = widget(kind);
            parents.add(n.id);
            for (String option : options) {
                Node o = widget(KayaWire.KIND_LABEL);
                setText(o, option);
            }
            parents.remove(parents.size() - 1);
            return n;
        }

        public void addChild(Node parent, Node child) {
            tx.emit(KayaWire.txAddChild(parent.id, child.id));
        }

        public Collection collection() {
            return tx.collection();
        }

        /**
         * Re-declare the column header bar on a NESTED For — the Node a
         * nested {@link #rows} handed back. One title per column. The
         * declaration is the TEMPLATE's, so every stamped copy gets this
         * bar; move one copy's indicator with {@link Tx#columnsAt}
         * (docs/tables-plan.md).
         */
        public void columns(Node n, String[] titles, Sort sort) {
            Object[] values = new Object[titles.length];
            System.arraycopy(titles, 0, values, 0, titles.length);
            // pathLen 0 against a TEMPLATE NODE is the bar for EVERY
            // copy, not the flat case (docs/tables-plan.md).
            tx.emit(KayaWire.txSetColumnHeaders(
                n.id, sort.sorted, sort.direction, titles.length, 0, values));
        }

        /** A For nested inside this template: {@code rows.handle} is the
         * template node, one stamped container per copy. */
        public Rows<Node, Row> rows(Collection c) {
            return rows(c, Row::new);
        }

        <R> Rows<Node, R> rows(
                Collection c, java.util.function.Function<Tpl, R> makeRow) {
            long id = tx.openFor(c);
            Node n = new Node(id);
            return new Rows<>(tx, id, n, new Tpl(tx), makeRow,
                    (titles, sort) -> columns(n, titles, sort));
        }

        public Node when(Signal<Boolean> s, Consumer<Tpl> body) {
            return when(s, t -> {
                body.accept(t);
                return null;
            }).handle;
        }

        public <R> Stamped<Node, R> when(Signal s, java.util.function.Function<Tpl, R> body) {
            Node n = new Node(++widgets);
            long parent = tx.currentParent();
            tx.emit(KayaWire.txCreateWhen(n.id, s.id));
            parents.add(0L);
            tplDepth++;
            R out;
            try {
                out = body.apply(new Tpl(tx));
            } finally {
                tplDepth--;
            }
            parents.remove(parents.size() - 1);
            tx.emit(KayaWire.txTemplateEnd());
            if (parent != 0) {
                tx.emit(KayaWire.txAddChild(parent, n.id));
            }
            return new Stamped<>(n, out);
        }
    }

    /**
     * Run {@code build} with a fresh transaction and submit it
     * atomically. A handler that throws abandons its records, and the
     * model abandons the same writes before the exception continues.
     */
    public void build(Consumer<Tx> build) {
        build(tx -> {
            build.accept(tx);
            return null;
        });
    }

    /**
     * build whose body returns the handles it declared — the way a
     * scene's signals, collections, and buttons reach the handlers
     * without static fields.
     */
    public <R> R build(java.util.function.Function<Tx, R> build) {
        requireAppThread();
        Tx tx = new Tx();
        transactionDepth++;
        R out;
        try {
            out = build.apply(tx);
            tx.flushPatchIf();
        } catch (RuntimeException | Error e) {
            tx.rollback();
            throw e;
        } finally {
            // Marks the transaction over on either exit path, so late
            // construction chains (Widget.grow) die loudly.
            tx.closed = true;
            transactionDepth--;
        }
        tx.submitIfAny();
        return out;
    }

    /** Take pasted content at a live widget.
     *
     * <p>COSTS NOTHING ON ANY PLATFORM, unlike readClipboard: a paste
     * is a user gesture, so it is its own authorisation — iOS raises no
     * prompt and the focus rules are satisfied by construction. Only
     * fires for a widget that declared what it accepts. */
    public void onPaste(Widget w, BiConsumer<Tx, Representation> handler) {
        widgetPastes.put(w.id, handler);
    }

    /** Take dropped content at a live widget, or a reorderable For's
     * landings (docs/dnd-plan.md D8). Only fires for a widget that
     * declared setDropTarget over an accept list. */
    public void onDrop(Widget w, BiConsumer<Tx, Dropped> handler) {
        widgetDrops.put(w.id, handler);
    }

    /** A drag that began at this widget has ended: a null operation is a
     * cancelled or refused drag, not an error. */
    public void onDragEnded(Widget w, BiConsumer<Tx, Op> handler) {
        dragEnded.put(w.id, handler);
    }

    /** A paste onto a stamped copy: the handler also receives the copy's
     * key path, outermost first. */
    public void onPaste(Node n, PasteHandler handler) {
        nodePastes.put(n.id, handler);
    }

    /** A drop on a stamped copy: the handler also receives the copy's key
     * path, outermost first (docs/dnd-plan.md §4). */
    public void onDrop(Node n, DropHandler handler) {
        nodeDrops.put(n.id, handler);
    }

    /** A stamped copy of this node — a reorderable row is one — finished
     * its drag; the copy's keys first. */
    public void onDragEnded(Node n, DragEndedHandler handler) {
        nodeDragEnded.put(n.id, handler);
    }

    /**
     * Fold an undo's payload into the collection model; it is
     * core-authoritative, so nothing here re-derives anything. NO
     * DERIVED RECOMPUTE HERE, DELIBERATELY: a derived signal's write
     * rode the SAME transaction as its mutation, so the core has already
     * restored it, and a recompute here would write a value the ledger
     * never banked.
     */
    private void absorbUndo(UndoDelta delta) {
        for (UndoEntry entry : delta.entries()) {
            List<Instance> instances =
                    model.computeIfAbsent(entry.collection(), k -> new ArrayList<>());
            Instance instance = null;
            for (Instance candidate : instances) {
                if (candidate.path.equals(entry.path())) {
                    instance = candidate;
                    break;
                }
            }
            if (instance == null) {
                instance = new Instance(entry.path());
                instances.add(instance);
            }
            if (!entry.present()) {
                instance.entries.removeIf(e -> java.util.Objects.equals(e.key, entry.key()));
                continue;
            }
            // THE WIRE HANDS BACK WIRE FIELDS AND THE MODEL HOLDS THE
            // GUEST'S OWN OBJECT, so the entry is rebuilt through the
            // decoder the collection registered when it was declared.
            Object value = rebuildEntry(entry.collection(), entry.variant(), entry.fields());
            boolean replaced = false;
            for (int i = 0; i < instance.entries.size(); i++) {
                if (java.util.Objects.equals(instance.entries.get(i).key, entry.key())) {
                    instance.entries.set(i, new Entry(entry.key(), value));
                    replaced = true;
                    break;
                }
            }
            if (!replaced) {
                instance.entries.add(new Entry(entry.key(), value));
            }
        }
        for (UndoOrder order : delta.orders()) {
            Instance instance = instanceOf(order.collection(), order.path());
            if (instance == null) {
                continue;
            }
            // Position by the payload's list, keeping anything it does
            // not name at the end.
            List<Entry> sorted = new ArrayList<>(instance.entries.size());
            for (Object key : order.keys()) {
                for (int i = 0; i < instance.entries.size(); i++) {
                    if (java.util.Objects.equals(instance.entries.get(i).key, key)) {
                        sorted.add(instance.entries.remove(i));
                        break;
                    }
                }
            }
            sorted.addAll(instance.entries);
            instance.entries.clear();
            instance.entries.addAll(sorted);
        }
    }

    /**
     * The decoder's shape, typed: the generated parser owns the LAYOUT
     * (counts in the head, one flat Values tail cut into four runs);
     * this owns what the app sees.
     */
    static UndoDelta undoDelta(KayaWire.UndoValues values) {
        List<UndoSignal> signals = new ArrayList<>(values.signals.size() / 2);
        for (int i = 0; i + 1 < values.signals.size(); i += 2) {
            signals.add(new UndoSignal((Long) values.signals.get(i), values.signals.get(i + 1)));
        }
        List<UndoText> texts = new ArrayList<>(values.texts.size());
        for (KayaWire.UndoTextValues text : values.texts) {
            texts.add(new UndoText(text.id, text.path, text.text));
        }
        List<UndoEntry> entries = new ArrayList<>(values.entries.size());
        for (KayaWire.UndoEntryValues entry : values.entries) {
            entries.add(new UndoEntry(entry.collection, entry.path, entry.key,
                    entry.present, entry.variant, entry.fields));
        }
        List<UndoOrder> orders = new ArrayList<>(values.orders.size());
        for (KayaWire.UndoOrderValues order : values.orders) {
            orders.add(new UndoOrder(order.collection, order.path, order.keys));
        }
        return new UndoDelta(signals, texts, entries, orders);
    }

    private Object rebuildEntry(long collection, int variant, List<Object> fields) {
        java.util.function.BiFunction<Integer, List<Object>, Object> decoder =
                rebuild.get(collection);
        if (decoder != null) {
            return decoder.apply(variant, fields);
        }
        // A collection declared through the plain handle holds one
        // wire-typed value per entry, and that value IS the model's.
        return fields.isEmpty() ? null : fields.get(0);
    }

    /**
     * Register the table's header-click handler at its For — the
     * handler receives the 0-based column of a sort REQUEST: nothing
     * has changed on screen; reorder the collection by key and
     * re-declare the header with columns (docs/tables-plan.md).
     */
    public void onSort(Widget w, BiConsumer<Tx, Integer> handler) {
        sortHandlers.put(w.id, handler);
    }

    /**
     * Register a NESTED table's header-click handler at its For's
     * template node — one registration for every stamped copy. The
     * handler also receives that copy's keys, outermost first, which is
     * what {@link Tx#columnsAt} needs to move THIS copy's indicator and
     * leave its siblings alone (docs/tables-plan.md).
     */
    public void onSort(Node n, SortHandler handler) {
        nodeSorts.put(n.id, handler);
    }

    public void onClick(Widget w, Consumer<Tx> handler) {
        widgetHandlers.put(w.id, handler);
    }

    /**
     * Register the PROCESS-LEVEL notification handler
     * (docs/tasks-s9-plan.md R1): it receives every result whose id has
     * no one-shot handler bound at show() — which is the whole of a
     * process the platform RELAUNCHED for a tap, since it never called
     * show(). It does not retire, and a one-shot handler for the same id
     * still wins.
     */
    public void onNotificationActivation(NotificationActivationHandler handler) {
        notificationActivation = handler;
    }

    /**
     * Register the PROCESS-LEVEL leftover-backup handler
     * (docs/rich-document-plan.md RD15 B): it receives each backup a safe
     * save left that this launch could not prove redundant, and answers
     * {@code restore()} or {@code discard()} (both block, so off the app
     * thread), or nothing, which keeps it for the next launch. Register it
     * before the first build. ANDROID ONLY: a rename cannot leave a backup,
     * so on iOS and the desktops it never fires.
     */
    public void onBackupLeft(BiConsumer<Tx, LeftoverBackup> handler) {
        backupLeft = handler;
    }

    /** The backup_left arm: the handler, or the announced drop. */
    void backupLeftArrived(long id, List<?> tail) {
        long file = tail.get(0) instanceof Long l ? l : 0;
        long document = tail.get(1) instanceof Long l ? l : 0;
        String name = tail.get(2) instanceof String s ? s : "";
        String measured = tail.get(3) instanceof String s ? s : "";
        LeftoverBackup left = new LeftoverBackup(id, name, new PickedFile(file, name, null),
                document == 0 ? null : new PickedFile(document, name, null), measured);
        BiConsumer<Tx, LeftoverBackup> handler = backupLeft;
        if (handler != null) {
            dispatch(tx -> handler.accept(tx, left));
        } else {
            System.err.println("kaya: a save of " + name + " did not finish and left a backup, "
                    + "and no handler is registered (KayaApp.onBackupLeft); it stays for the "
                    + "next launch");
        }
    }

    /**
     * Declare a link ROUTE and the handler that answers it
     * (docs/app-links-plan.md §4): {@code link("task/{key}", f)} matches
     * {@code <scheme>://task/t1} and calls f with {@code {"key": "t1"}}.
     * Segments split on {@code /}, {@code {name}} captures one segment, a
     * literal segment matches itself; the query's pairs join the params
     * and a capture wins a name clash.
     *
     * <p>PROCESS-LEVEL, onNotificationActivation's shape: it does not
     * retire and it needs no transaction — declared before the first one
     * the record waits and rides the head of it, declared inside a
     * handler it rides that handler's. A URL that arrives before the app
     * thread exists is delivered first, and one no route matched is
     * announced by the core and reaches nothing here.
     *
     * <p>NOTHING HERE READS THE PATTERN. The core is the one parser and
     * the one author of every refusal — an empty pattern, an empty
     * segment, a malformed one, a duplicate — and it faults at apply
     * with the whole sentence, where every other declaration refusal in
     * kaya lands (tools/check-sugar-surface.py refuses a reason spelled
     * here).
     */
    public void link(String pattern, LinkHandler handler) {
        long route = ++nextLinkRoute;
        links.put(route, handler);
        pendingRecords.add(KayaWire.txDeclareLinkRoute(route, pattern));
    }

    /**
     * The link_opened payload's captured pairs, as the map a link
     * handler receives.
     */
    /** The URL as delivered, for the drop sentence alone. */
    private static String linkUrlOf(Object payload) {
        if (payload instanceof java.util.List<?> flat && !flat.isEmpty()) {
            return (String) flat.get(0);
        }
        return "";
    }

    /** The payload is ONE FLAT RUN of Str values: the url, then the
     * params in name/value pairs (KayaWire's arm). */
    private static java.util.Map<String, String> linkParamsOf(Object payload) {
        java.util.Map<String, String> captured = new java.util.LinkedHashMap<>();
        if (payload instanceof java.util.List<?> flat) {
            for (int i = 1; i + 1 < flat.size(); i += 2) {
                captured.put((String) flat.get(i), (String) flat.get(i + 1));
            }
        }
        return captured;
    }

    /**
     * The link_opened decision, in a method of its own because the ring
     * loop's switch has no seam a runnable proof can reach (the ring is
     * raw memory) — notificationResult for the same reason, and
     * tools/checks/java-notify's NotifyOrderCheck drives it.
     */
    void linkOpened(long route, String url, java.util.Map<String, String> params) {
        LinkHandler handler = links.get(route);
        if (handler != null) {
            dispatch(tx -> handler.accept(tx, params));
        } else if (route != 0) {
            // TWO DROPS WITH DISJOINT CAUSES: route 0 is a URL NO
            // ROUTE TOOK, which the core announced naming every declared
            // pattern, so it is silent here; a route that matched and
            // reached no handler is this binding's to announce.
            System.err.println(
                    "kaya: link " + url + " matched route " + route
                            + " and reached no handler — none is registered"
                            + " for it (KayaApp.link)");
        }
    }

    /**
     * Register a click handler for a template node; it also receives
     * the stamped copy's keys, outermost first.
     */
    public void onClick(Node n, BiConsumer<Tx, List<Object>> handler) {
        nodeHandlers.put(n.id, handler);
    }

    /**
     * Register a change handler for a live entry: the widget owns its
     * text and reports each edit here. There is no read-back.
     */
    public void onChange(Widget w, BiConsumer<Tx, String> handler) {
        widgetChanges.put(w.id, handler);
    }

    /**
     * Register a submit handler for a live text field: the field's text
     * at the submit gesture — Return in an entry or a search field, the
     * send gesture on a {@code submits} textarea (docs/submit-plan.md S1).
     */
    public void onSubmitted(Widget w, BiConsumer<Tx, String> handler) {
        widgetSubmits.put(w.id, handler);
    }

    /**
     * Register a handler for one addressed user edit of a {@code rich}
     * textarea; {@link #onChange} still fires beside it
     * (docs/rich-text-plan.md R1).
     */
    public void onEdit(Widget w, BiConsumer<Tx, Edit> handler) {
        widgetEdits.put(w.id, handler);
    }

    /**
     * Register a handler for the user formatting a range. A format over
     * a COLLAPSED caret is pending state and arrives as the next edit's
     * runs, never here.
     */
    public void onFormat(Widget w, BiConsumer<Tx, Format> handler) {
        widgetFormats.put(w.id, handler);
    }

    /**
     * One addressed user edit of a STAMPED copy's rich textarea: the
     * handler receives that copy's keys, outermost first. The row's
     * Document field already carries the edit when it fires, so the app
     * reads the row and never the widget (docs/rich-text-plan.md §19).
     */
    public void onEdit(Node n, EditHandler handler) {
        nodeEdits.put(n.id, handler);
    }

    /** The same for a stamped copy's toolbar act. */
    public void onFormat(Node n, FormatHandler handler) {
        nodeFormats.put(n.id, handler);
    }

    /** Register a handler for where a rich textarea's selection is and
     * what holds over it, sent whenever either changes
     * (docs/phone-format-plan.md §3). */
    public void onSelection(Widget w, BiConsumer<Tx, Selection> handler) {
        widgetSelections.put(w.id, handler);
    }

    /** The same for a stamped copy, with its keys, outermost first. */
    public void onSelection(Node n, SelectionHandler handler) {
        nodeSelections.put(n.id, handler);
    }

    /**
     * This app's copy of a rich textarea's content, folded from every
     * edit and format the core delivered; empty until the first of them
     * or the first Tx.setDocument.
     */
    public Document document(Widget w) {
        Document doc = documents.get(w.id);
        return doc == null ? new Document("") : new Document(doc.content, doc.marks, doc.extra);
    }

    /** A plain write on a rich widget is a whole document with no runs, as
     * the core folds it (docs/traps.md, the binding's document after
     * set_text). */
    private void mirrorText(long widget, String text) {
        Document doc = documents.get(widget);
        if (doc != null && !doc.content.equals(text)) {
            documents.put(widget, new Document(text));
        }
    }

    private void seedDocument(long widget, Document document) {
        documents.put(widget, new Document(document.content, document.marks, document.extra));
    }

    /**
     * A Document's BYTES as a record field holds them
     * (docs/rich-text-plan.md §19, crates/kaya/src/wire.rs
     * {@code document_blob}): one counted value list laid out as
     * crates/kaya/src/spec.rs' DOCUMENT_FIELD — the extra, the text, then
     * four values per run. Hand-packed because KayaWire's value encoder
     * is the generated file's own; the bytes are pinned against the wire
     * rules in tools/checks/java-abort/dev/kaya/IdSpaceCheck.java.
     */
    /**
     * {@code documentBlob}'s inverse, for a row an undo restored: the
     * delta carries a Document field as a blob and the decoder redeems it
     * to these bytes (crates/kaya/src/wire.rs, {@code read_document_blob}).
     */
    static Document documentOfBlob(Object value) {
        if (!(value instanceof byte[] bytes)) {
            throw new IllegalArgumentException("kaya: a restored Document field carries bytes, not "
                    + (value == null ? "null" : value.getClass().getName()));
        }
        java.nio.ByteBuffer b = java.nio.ByteBuffer.wrap(bytes)
                .order(java.nio.ByteOrder.LITTLE_ENDIAN);
        int count = bytes.length < 8 ? 0 : b.getInt(0);
        List<Object> values = new ArrayList<>(count);
        int[] cursor = {8};
        for (int i = 0; i < count; i++) {
            values.add(KayaWire.parseValue(bytes, b, cursor));
        }
        if (values.size() < 2 || !(values.get(0) instanceof String extra)
                || !(values.get(1) instanceof String text)) {
            throw new IllegalArgumentException(
                    "kaya: a document blob starts with its extra and its text (spec.rs DOCUMENT_FIELD); this one holds "
                            + values.size() + " value(s)");
        }
        List<TextRun> runs = new ArrayList<>();
        for (int i = 2; i + 3 < values.size(); i += 4) {
            runs.add(new TextRun(
                    decodedSpan("document blob run", (Long) values.get(i),
                            (Long) values.get(i + 1)),
                    (String) values.get(i + 2), (String) values.get(i + 3)));
        }
        return new Document(text, runs, extra);
    }

    static byte[] documentBlob(Document document) {
        List<Object> values = new ArrayList<>(List.of(document.extra, document.content));
        for (TextRun run : document.marks) {
            values.add(run.range().start);
            values.add(run.range().stop);
            values.add(run.name());
            values.add(run.value());
        }
        java.io.ByteArrayOutputStream out = new java.io.ByteArrayOutputStream();
        putInt(out, values.size());
        putInt(out, 0);
        for (Object v : values) {
            if (v instanceof String text) {
                byte[] utf8 = text.getBytes(java.nio.charset.StandardCharsets.UTF_8);
                putInt(out, KayaWire.VALUE_STR);
                putInt(out, utf8.length);
                out.write(utf8, 0, utf8.length);
            } else {
                putInt(out, KayaWire.VALUE_I64);
                putInt(out, 8);
                putLong(out, (Long) v);
            }
            while (out.size() % 8 != 0) {
                out.write(0);
            }
        }
        return out.toByteArray();
    }

    private static void putInt(java.io.ByteArrayOutputStream out, int v) {
        for (int shift = 0; shift < 32; shift += 8) {
            out.write((v >>> shift) & 0xFF);
        }
    }

    private static void putLong(java.io.ByteArrayOutputStream out, long v) {
        for (int shift = 0; shift < 64; shift += 8) {
            out.write((int) ((v >>> shift) & 0xFF));
        }
    }

    /** One delivered edit, folded into the live widget's mirror. */
    private void absorbEdit(long widget, long start, long stop, String inserted,
            List<TextRun> runs) {
        foldEdit(documents.computeIfAbsent(widget, id -> new Document("")),
                start, stop, inserted, runs);
    }

    /** The core's own fold rule over ANY document — a live widget's
     * mirror or a stamped copy's ROW FIELD (crates/kaya/src/app.rs,
     * AppCtx::fold_edit; docs/rich-text-plan.md §19). THE SPLICE IS IN
     * UTF-8 BYTES, which a Java String is not: the offsets are the
     * core's (docs/ranges-units.md), so the text is cut as bytes and
     * decoded back. */
    static void foldEdit(Document doc, long start, long stop, String inserted,
            List<TextRun> runs) {
        byte[] was = doc.content.getBytes(java.nio.charset.StandardCharsets.UTF_8);
        byte[] put = inserted.getBytes(java.nio.charset.StandardCharsets.UTF_8);
        if (start < 0 || start > stop || stop > was.length
                || !boundary(was, start) || !boundary(was, stop)) {
            // A mirror out of step with the core would splice a character
            // in half.
            doc.content = inserted;
            doc.marks.clear();
            doc.marks.addAll(runs);
            return;
        }
        long shift = put.length - (stop - start);
        List<TextRun> next = new ArrayList<>();
        for (TextRun run : doc.marks) {
            if (run.range().start < start) {
                next.add(new TextRun(
                        TextRange.ofBytes(run.range().start,
                                Math.min(run.range().stop, start)),
                        run.name(), run.value()));
            }
            if (run.range().stop > stop) {
                next.add(new TextRun(
                        TextRange.ofBytes(Math.max(run.range().start, stop) + shift,
                                run.range().stop + shift),
                        run.name(), run.value()));
            }
        }
        for (TextRun run : runs) {
            next.add(new TextRun(TextRange.ofBytes(run.range().start + start, run.range().stop + start), run.name(),
                    run.value()));
        }
        byte[] merged = new byte[was.length - (int) (stop - start) + put.length];
        System.arraycopy(was, 0, merged, 0, (int) start);
        System.arraycopy(put, 0, merged, (int) start, put.length);
        System.arraycopy(was, (int) stop, merged, (int) start + put.length,
                was.length - (int) stop);
        doc.content = new String(merged, java.nio.charset.StandardCharsets.UTF_8);
        doc.marks.clear();
        doc.marks.addAll(Document.normalize(next));
    }

    /** A UTF-8 offset is a character boundary unless it lands on a
     * continuation byte. */
    private static boolean boundary(byte[] utf8, long at) {
        return at == utf8.length || (utf8[(int) at] & 0xC0) != 0x80;
    }

    /** A ranged act's range in the fold's text: a paragraph attribute
     * covers the whole paragraphs it touches, as the core snaps it
     * (docs/rich-text-plan.md §17, docs/rich-document-plan.md §11). */
    private TextRange rangedActBounds(long widget, TextRange range, String name) {
        if (!paragraphAttr(name)) {
            return range;
        }
        Document doc = documents.get(widget);
        byte[] utf8 = (doc == null ? "" : doc.content)
                .getBytes(java.nio.charset.StandardCharsets.UTF_8);
        long start = Math.min(range.start, utf8.length);
        long stop = Math.min(range.stop, utf8.length);
        long paraStart = 0;
        for (long at = start - 1; at >= 0; at--) {
            if (utf8[(int) at] == '\n') {
                paraStart = at + 1;
                break;
            }
        }
        long paraEnd = utf8.length;
        for (long at = stop; at < utf8.length; at++) {
            if (utf8[(int) at] == '\n') {
                paraEnd = at;
                break;
            }
        }
        return TextRange.ofBytes(paraStart, paraEnd);
    }

    /** One delivered format, folded into the live widget's mirror. */
    private void absorbFormat(long widget, Format act) {
        if (act.range().start >= act.range().stop) {
            return;
        }
        foldFormat(documents.computeIfAbsent(widget, id -> new Document("")), act);
    }

    /** foldEdit's twin one act over: put the attribute over the range or
     * take it off, clipping THIS attribute's runs
     * (AppCtx::fold_format). */
    static void foldFormat(Document doc, Format act) {
        if (act.range().start >= act.range().stop) {
            return;
        }
        List<TextRun> next = new ArrayList<>();
        for (TextRun run : doc.marks) {
            if (!run.name().equals(act.name()) || run.range().stop <= act.range().start
                    || run.range().start >= act.range().stop) {
                next.add(run);
                continue;
            }
            if (run.range().start < act.range().start) {
                next.add(new TextRun(TextRange.ofBytes(run.range().start, act.range().start), run.name(), run.value()));
            }
            if (run.range().stop > act.range().stop) {
                next.add(new TextRun(TextRange.ofBytes(act.range().stop, run.range().stop), run.name(), run.value()));
            }
        }
        if (act.value() != null) {
            next.add(new TextRun(TextRange.ofBytes(act.range().start, act.range().stop), act.name(), act.value()));
        }
        doc.marks.clear();
        doc.marks.addAll(Document.normalize(next));
    }

    /**
     * A stamped copy's edit or format act reaches its ROW's Document
     * field (docs/rich-text-plan.md §19, crates/kaya/src/app.rs
     * {@code fold_row_document}): the node is bound to
     * (collection, field) by the document-bound template textarea, and
     * the occurrence's keys name the row. A row that is gone has no
     * field to fold into, and that is not a fault.
     */
    void foldRowDocument(long node, List<Object> keys, Consumer<Document> fold) {
        long[] bind = documentBinds.get(node);
        if (bind == null || keys.isEmpty()) {
            return;
        }
        Instance instance = instanceOf(bind[0], keys.subList(0, keys.size() - 1));
        if (instance == null) {
            return;
        }
        Object key = keys.get(keys.size() - 1);
        for (int at = 0; at < instance.entries.size(); at++) {
            Entry entry = instance.entries.get(at);
            if (!java.util.Objects.equals(entry.key, key) || entry.value == null) {
                continue;
            }
            KayaRecords.Info info = KayaRecords.Info.of(entry.value.getClass());
            if (!(info.fieldOfWire(entry.value, (int) bind[1]) instanceof Document held)) {
                return;
            }
            Document doc = new Document(held.content, held.marks);
            fold.accept(doc);
            instance.entries.set(at,
                    new Entry(key, info.withField(entry.value, (int) bind[1], doc)));
            return;
        }
    }

    /**
     * text_edited's decoded values (KayaWire.parseOccurrence) cut into
     * the app-facing record; a tail that does not say what the record
     * declares is the core disagreeing with this binding, so it refuses
     * naming what it read.
     */
    private static Edit editOf(Object payload) {
        List<?> tail = payload instanceof List<?> l ? l : null;
        if (tail == null || tail.size() < 4 || (tail.size() - 4) % 4 != 0) {
            throw new IllegalStateException("kaya: a text_edited carries "
                    + (tail == null ? "nothing" : tail.size())
                    + " values, want 4 plus four per run");
        }
        List<TextRun> runs = new ArrayList<>();
        for (int at = 4; at < tail.size(); at += 4) {
            runs.add(runOf(tail, at));
        }
        return new Edit(decodedSpan("text_edited", (Long) tail.get(1), (Long) tail.get(2)),
                (String) tail.get(3), runs, EditSource.fromWire((Integer) tail.get(0)));
    }

    private static Format formatOf(Object payload) {
        List<?> tail = payload instanceof List<?> l ? l : null;
        if (tail == null || tail.size() != 5) {
            throw new IllegalStateException("kaya: a text_formatted carries "
                    + (tail == null ? "nothing" : tail.size()) + " values, want 5");
        }
        boolean removed = tail.get(0) instanceof Integer r && r != 0;
        return new Format(
                decodedSpan("text_formatted", (Long) tail.get(1), (Long) tail.get(2)),
                (String) tail.get(3), removed ? null : (String) tail.get(4));
    }

    private static Selection selectionOf(Object payload) {
        List<?> tail = payload instanceof List<?> l ? l : List.of();
        if (tail.size() < 2 || tail.size() % 2 != 0) {
            throw new IllegalStateException("kaya: a text_selected carries " + tail.size()
                    + " values, want 2 plus two per attribute");
        }
        if (!(tail.get(0) instanceof Long start) || !(tail.get(1) instanceof Long stop)) {
            throw new IllegalStateException("kaya: a text_selected's offsets are a "
                    + describe(tail.get(0)) + " and a " + describe(tail.get(1))
                    + ", want two I64");
        }
        TextRange range = decodedSpan("text_selected", start, stop);
        List<TextRun> attrs = new ArrayList<>();
        for (int at = 2; at < tail.size(); at += 2) {
            attrs.add(new TextRun(range, (String) tail.get(at), (String) tail.get(at + 1)));
        }
        return new Selection(range, List.copyOf(attrs));
    }

    private static TextRun runOf(List<?> tail, int at) {
        if (!(tail.get(at) instanceof Long start) || !(tail.get(at + 1) instanceof Long stop)) {
            throw new IllegalStateException("kaya: a run's offsets are a "
                    + describe(tail.get(at)) + " and a " + describe(tail.get(at + 1))
                    + ", want two I64");
        }
        return new TextRun(decodedSpan("run", start, stop), (String) tail.get(at + 2),
                (String) tail.get(at + 3));
    }

    /** A span the CORE sent, refused BY NAME if its ends are out of
     * order — no scene reaches it, since the core always sends ordered
     * spans, and a reversed one means the mirror and the core
     * disagree. */
    static TextRange decodedSpan(String what, long start, long stop) {
        if (start > stop) {
            throw new IllegalStateException(
                    "kaya: a " + what + " carries " + start + ".." + stop
                            + ", a reversed span");
        }
        // The range's OWN refusal cannot name the record, and the record
        // is what a reader of this fault needs.
        return new TextRange(start, stop);
    }

    private static String describe(Object v) {
        return v == null ? "null" : v.getClass().getSimpleName();
    }

    /**
     * Register a change handler for a template entry; it also receives
     * the stamped copy's keys, outermost first.
     */
    public void onChange(Node n, ChangeHandler handler) {
        nodeChanges.put(n.id, handler);
    }

    /**
     * Register a submit handler for a template text field; it also
     * receives the stamped copy's keys, outermost first
     * (docs/submit-plan.md S7).
     */
    public void onSubmitted(Node n, ChangeHandler handler) {
        nodeSubmits.put(n.id, handler);
    }

    /**
     * Register a toggle handler for a live checkbox or a revealable
     * secure field (docs/reveal-plan.md V2): the widget owns its bit and
     * reports each flip here.
     */
    public void onToggle(Widget w, BiConsumer<Tx, Boolean> handler) {
        widgetToggles.put(w.id, handler);
    }

    /** Register a change handler for a live slider: the bar owns its
     * position and reports each move with the new value — the entry's
     * uncontrolled contract, with a double. */
    public void onValueChanged(Widget w, BiConsumer<Tx, Double> handler) {
        widgetValues.put(w.id, handler);
    }

    /**
     * Register a toggle handler for a template checkbox or revealable
     * secure field; it also receives the stamped copy's keys, outermost
     * first.
     */
    public void onToggle(Node n, ToggleHandler handler) {
        nodeToggles.put(n.id, handler);
    }

    /**
     * Register a change handler for a template slider, select or radio
     * group; it also receives the stamped copy's keys, outermost first.
     */
    public void onValueChanged(Node n, ValueHandler handler) {
        nodeValues.put(n.id, handler);
    }

    /**
     * Register a handler for the value a live slider's gesture SETTLED
     * ON — once per release or key move, after that gesture's
     * onValueChanged moves (docs/slider-plan.md S2).
     */
    public void onValueCommitted(Widget w, BiConsumer<Tx, Double> handler) {
        widgetCommits.put(w.id, handler);
    }

    /**
     * Register a settled-value handler for a template slider; it also
     * receives the stamped copy's keys, outermost first.
     */
    public void onValueCommitted(Node n, ValueHandler handler) {
        nodeCommits.put(n.id, handler);
    }

    /**
     * Register a pick handler for a live date picker: the control owns
     * its value and reports each COMMITTED pick here; a programmatic
     * write never echoes (docs/datetime-plan.md D7).
     */
    public void onDate(Widget w, BiConsumer<Tx, LocalDate> handler) {
        widgetDates.put(w.id, handler);
    }

    /** Register a pick handler for a template date picker; it also
     * receives the stamped copy's keys, outermost first. */
    public void onDate(Node n, DateHandler handler) {
        nodeDates.put(n.id, handler);
    }

    /** Register a colour picker's handler: each SETTLED choice, never a
     * drag's intermediate; an app write never echoes
     * (docs/color-picker-plan.md §3). */
    public void onColor(Widget w, BiConsumer<Tx, Color> handler) {
        widgetColors.put(w.id, handler);
    }

    /** A template colour picker's handler, keys first. */
    public void onColor(Node n, ColorHandler handler) {
        nodeColors.put(n.id, handler);
    }

    /** A player's readings: its state, where it is, how long it is and
     * its picture's size, as of the last occurrence this loop took. */
    public PlayerReading player(Player p) {
        return playerReadings.getOrDefault(p.id, PlayerReading.IDLE);
    }

    /** A player's tracks (docs/media-plan.md §3). */
    public PlayerTracks tracks(Player p) {
        return playerTracks.getOrDefault(p.id, PlayerTracks.EMPTY);
    }

    /** The caption cue current on the player's clock, "" for none. */
    public String cue(Player p) {
        return playerCues.getOrDefault(p.id, "");
    }

    /** Every state the player moves to, ended and failed included. */
    public void onPlayerState(Player p, BiConsumer<Tx, PlayerState> handler) {
        playerStates.put(p.id, handler);
    }

    /** The player reached its end (never, while it loops). */
    public void onEnded(Player p, Consumer<Tx> handler) {
        playerEnded.put(p.id, handler);
    }

    /** The player cannot play (docs/media-plan.md §7a). */
    public void onFailed(Player p, FailedHandler handler) {
        playerFailed.put(p.id, handler);
    }

    /** Where a seek the app asked for landed, in ms. */
    public void onSeekCompleted(Player p, BiConsumer<Tx, Long> handler) {
        playerSeeks.put(p.id, handler);
    }

    /** The playhead, every KAYA_MEDIA_POSITION_TICK_MS while playing. */
    public void onPosition(Player p, BiConsumer<Tx, Long> handler) {
        playerPositions.put(p.id, handler);
    }

    /** The player's track listing or a selection moved. */
    public void onTracks(Player p, BiConsumer<Tx, PlayerTracks> handler) {
        playerTrackHandlers.put(p.id, handler);
    }

    /** The current caption cue changed ("" between cues), whoever draws
     * it. */
    public void onCue(Player p, BiConsumer<Tx, String> handler) {
        playerCueHandlers.put(p.id, handler);
    }

    /** How much of a live video view shows, 0 to 1, as it enters,
     * leaves, moves by a tenth and shows whole (docs/media-plan.md §7b). */
    public void onVisibility(Widget video, BiConsumer<Tx, Double> handler) {
        widgetVisibility.put(video.id, handler);
    }

    /** A stamped video view's visibility, the copy's keys first. */
    public void onVisibility(Node video, VisibilityHandler handler) {
        nodeVisibility.put(video.id, handler);
    }

    /** A stamped copy of this image was realized loading with no source:
     * once per row until {@link #onReleased} runs for it
     * (docs/network-images-plan.md N8). The copy's keys, outermost first. */
    public void onNeeded(Node image, BiConsumer<Tx, List<Object>> handler) {
        imageNeeded.put(image.id, handler);
    }

    /** The last realized copy of a row this image was needed for was torn
     * down while still loading. */
    public void onReleased(Node image, BiConsumer<Tx, List<Object>> handler) {
        imageReleased.put(image.id, handler);
    }

    void imageFeed(Node image, KayaRecords.ImageFeed feed) {
        imageFeeds.computeIfAbsent(image.id, k -> new ArrayList<>()).add(feed);
    }

    private boolean imageOccurrence(KayaWire.Occ occ) {
        boolean needed = occ.kind == KayaWire.OCC_KIND_IMAGE_NEEDED;
        if (!needed && occ.kind != KayaWire.OCC_KIND_IMAGE_RELEASED) {
            return false;
        }
        List<KayaRecords.ImageFeed> feeds = imageFeeds.getOrDefault(occ.id, List.of());
        BiConsumer<Tx, List<Object>> handler =
                (needed ? imageNeeded : imageReleased).get(occ.id);
        if (feeds.isEmpty() && handler == null) {
            return true;
        }
        dispatch(tx -> {
            for (KayaRecords.ImageFeed feed : feeds) {
                if (needed) {
                    feed.needed(tx, occ.keys);
                } else {
                    feed.released(occ.keys);
                }
            }
            if (handler != null) {
                handler.accept(tx, occ.keys);
            }
        });
        return true;
    }

    /** The actions the declared session handles, from the system's media
     * controls (docs/media-plan.md §5). */
    public void onSession(BiConsumer<Tx, SessionAction> handler) {
        sessionHandler = handler;
    }

    /** A capture's readings as of the last occurrence this loop took. */
    public CaptureReading capture(Capture c) {
        return captureReadings.getOrDefault(c.id, CaptureReading.IDLE);
    }

    /** A kind's permission as last heard: prompt until the platform says. */
    public Permission permission(CaptureKind kind) {
        return permissions.getOrDefault(kind, Permission.PROMPT);
    }

    /** The cameras and microphones as last listed (watch them with
     * {@link Tx#watchCaptureDevices}). */
    public List<CaptureDevice> captureDevices() {
        return captureDeviceList;
    }

    /** Every state the capture moves to, failed included. */
    public void onCaptureState(Capture c, BiConsumer<Tx, CaptureReading> handler) {
        captureStates.put(c.id, handler);
    }

    /** The capture cannot run (docs/capture-plan.md §2 rule 2). */
    public void onCaptureFailed(Capture c, CaptureFailedHandler handler) {
        captureFailed.put(c.id, handler);
    }

    /** The sample callback fell this many ms behind the microphone. */
    public void onCaptureOverrun(Capture c, BiConsumer<Tx, Long> handler) {
        captureOverruns.put(c.id, handler);
    }

    /** A kind's permission moved or was asked about. */
    public void onPermission(PermissionHandler handler) {
        permissionHandler = handler;
    }

    /** The device list, as watching starts and whenever it changes. */
    public void onCaptureDevices(BiConsumer<Tx, List<CaptureDevice>> handler) {
        captureDevicesHandler = handler;
    }

    /** The installed font families, answering {@link Tx#listFontFamilies}:
     * unique, in code-point order, the names {@link Tx#setFamily} takes
     * (docs/code-surface-plan.md M3). */
    public void onFontFamilies(BiConsumer<Tx, List<String>> handler) {
        fontFamiliesHandler = handler;
    }

    /** One family's faces, answering {@link Tx#listFontFaces}: the family
     * asked for and its faces, sorted by weight, then upright first, then
     * width; none when the family is not installed (docs/font-picker-plan.md §4.4). */
    public void onFontFaces(FontFacesHandler handler) {
        fontFacesHandler = handler;
    }

    /**
     * Run {@code f} for each frame of {@code c} (docs/capture-plan.md §4).
     * IT RUNS ON KAYA'S CAPTURE THREAD, NOT THE APP THREAD, and holds no
     * transaction: to touch the scene, {@link #post}. The frame is the
     * app's own copy. The next frame is dropped while {@code f} still
     * runs; null drops the callback, as releasing the capture does.
     */
    public void onCaptureFrame(Capture c, CaptureFrameCallback f) {
        requireAppThread();
        if (f == null) {
            captureFrames.remove(c.id);
            KayaRing.captureOnFrame(c.id, false);
            return;
        }
        captureFrames.put(c.id, f);
        KayaRing.captureOnFrame(c.id, true);
    }

    /**
     * Run {@code f} for every 10 ms of {@code c}'s microphone: 480 samples
     * of 48 kHz mono s16, the app's own copy, and the first one's time. IT
     * RUNS ON KAYA'S CAPTURE THREAD, NOT THE APP THREAD, and holds no
     * transaction: to touch the scene, {@link #post}. None is dropped; a
     * callback slower than the microphone is told through
     * {@link #onCaptureOverrun}.
     */
    public void onCaptureSamples(Capture c, CaptureSamplesCallback f) {
        requireAppThread();
        if (f == null) {
            captureSampleSinks.remove(c.id);
            KayaRing.captureOnSamples(c.id, false);
            return;
        }
        captureSampleSinks.put(c.id, f);
        KayaRing.captureOnSamples(c.id, true);
    }

    /** Called by jvm.rs on kaya's capture thread with the core's borrowed
     * planes; the app's callback gets its own copy. */
    static void captureFrame(long capture, int width, int height, java.nio.ByteBuffer y,
            java.nio.ByteBuffer uv, int yStride, int uvStride, long timestampNs, int rotation) {
        CaptureFrameCallback f = captureFrames.get(capture);
        if (f == null) {
            return;
        }
        byte[] yCopy = new byte[y.remaining()];
        y.get(yCopy);
        byte[] uvCopy = new byte[uv.remaining()];
        uv.get(uvCopy);
        try {
            f.accept(new CaptureFrame(width, height, yCopy, uvCopy, yStride, uvStride,
                    timestampNs, rotation));
        } catch (RuntimeException e) {
            System.err.println("kaya: capture " + capture + "'s frame callback threw: " + e);
        }
    }

    /** Called by jvm.rs on kaya's capture thread with the core's borrowed
     * chunk; the app's callback gets its own copy. */
    static void captureSamples(long capture, java.nio.ByteBuffer chunk, long timestampNs) {
        CaptureSamplesCallback f = captureSampleSinks.get(capture);
        if (f == null) {
            return;
        }
        short[] copy = new short[chunk.remaining() / 2];
        chunk.order(java.nio.ByteOrder.nativeOrder()).asShortBuffer().get(copy);
        try {
            f.accept(copy, timestampNs);
        } catch (RuntimeException e) {
            System.err.println("kaya: capture " + capture + "'s sample callback threw: " + e);
        }
    }

    /** One capture occurrence: the mirror moves first, then the handlers,
     * each in its own transaction. False for any other record. */
    boolean captureOccurrence(KayaWire.Occ occ) {
        switch (occ.kind) {
            case KayaWire.OCC_KIND_CAPTURE_CHANGED -> {
                long capture = occ.id;
                List<?> tail = (List<?>) occ.payload;
                CaptureState state = CaptureState.fromWire(flatLong(tail, 0));
                Optional<CaptureFailure> failure = CaptureFailure.fromWire(flatLong(tail, 1));
                CaptureReading reading = new CaptureReading(state, failure,
                        CaptureInterruption.fromWire(flatLong(tail, 2)), (int) flatLong(tail, 3),
                        (int) flatLong(tail, 4), (int) flatLong(tail, 5));
                String detail = tail.get(6) instanceof String s ? s : "";
                captureReadings.put(capture, reading);
                BiConsumer<Tx, CaptureReading> onState = captureStates.get(capture);
                if (onState != null) {
                    dispatch(tx -> onState.accept(tx, reading));
                }
                CaptureFailedHandler onFail = captureFailed.get(capture);
                if (state == CaptureState.FAILED && failure.isPresent() && onFail != null) {
                    dispatch(tx -> onFail.accept(tx, failure.get(), detail));
                }
            }
            case KayaWire.OCC_KIND_VOICE_CHANGED -> {
                List<?> tail = (List<?>) occ.payload;
                VoiceRoute route = VoiceRoute.fromWire(flatLong(tail, 0));
                String detail = tail.get(1) instanceof String s ? s : "";
                voiceRoutes.put(occ.id, route);
                VoiceRouteHandler handler = voiceHandlers.get(occ.id);
                if (handler != null) {
                    dispatch(tx -> handler.accept(tx, route, detail));
                }
            }
            case KayaWire.OCC_KIND_CAPTURE_PERMISSION -> {
                List<?> tail = (List<?>) occ.payload;
                CaptureKind kind = CaptureKind.fromWire(flatLong(tail, 0));
                Permission permission = Permission.fromWire(flatLong(tail, 1));
                permissions.put(kind, permission);
                PermissionHandler handler = permissionHandler;
                if (handler != null) {
                    dispatch(tx -> handler.accept(tx, kind, permission));
                }
            }
            case KayaWire.OCC_KIND_CAPTURE_DEVICES -> {
                List<?> tail = (List<?>) occ.payload;
                List<CaptureDevice> devices = new ArrayList<>();
                for (int at = 1; at + 5 <= tail.size(); at += 5) {
                    devices.add(new CaptureDevice((String) tail.get(at), (String) tail.get(at + 1),
                            CaptureKind.fromWire(flatLong(tail, at + 2)),
                            CameraFacing.fromWire(flatLong(tail, at + 3)),
                            (Boolean) tail.get(at + 4)));
                }
                captureDeviceList = List.copyOf(devices);
                BiConsumer<Tx, List<CaptureDevice>> handler = captureDevicesHandler;
                if (handler != null) {
                    List<CaptureDevice> heard = captureDeviceList;
                    dispatch(tx -> handler.accept(tx, heard));
                }
            }
            case KayaWire.OCC_KIND_FONT_FACES -> {
                List<?> tail = (List<?>) occ.payload;
                String family = (String) tail.get(0);
                List<FontFace> faces = new ArrayList<>();
                for (int at = 2; at + 3 < tail.size(); at += 4) {
                    faces.add(new FontFace(((Long) tail.get(at)).intValue(), (Boolean) tail.get(at + 1),
                            ((Long) tail.get(at + 2)).intValue(), (String) tail.get(at + 3)));
                }
                FontFacesHandler handler = fontFacesHandler;
                if (handler != null) {
                    List<FontFace> heard = List.copyOf(faces);
                    dispatch(tx -> handler.accept(tx, family, heard));
                }
            }
            case KayaWire.OCC_KIND_FONT_DIALOG_RESULT -> {
                // One-shot; CANCEL IS AN EMPTY FAMILY, delivered as null.
                List<?> tail = (List<?>) occ.payload;
                String family = (String) tail.get(3);
                FontChoice choice = family.isEmpty() ? null : new FontChoice(family,
                        ((Long) tail.get(0)).intValue(), ((Long) tail.get(1)) != 0, ((Long) tail.get(2)).intValue());
                if (liveFileDialog == occ.id) liveFileDialog = 0;
                BiConsumer<Tx, FontChoice> handler = fontDialogs.remove(occ.id);
                if (handler != null) dispatch(tx -> handler.accept(tx, choice));
            }
            case KayaWire.OCC_KIND_FONT_FAMILIES -> {
                List<?> tail = (List<?>) occ.payload;
                List<String> families = new ArrayList<>();
                for (int at = 1; at < tail.size(); at++) {
                    families.add((String) tail.get(at));
                }
                BiConsumer<Tx, List<String>> handler = fontFamiliesHandler;
                if (handler != null) {
                    List<String> heard = List.copyOf(families);
                    dispatch(tx -> handler.accept(tx, heard));
                }
            }
            case KayaWire.OCC_KIND_CAPTURE_OVERRUN -> {
                long capture = (Long) occ.payload;
                long behindMs = occ.id;
                BiConsumer<Tx, Long> handler = captureOverruns.get(capture);
                if (handler != null) {
                    dispatch(tx -> handler.accept(tx, behindMs));
                }
            }
            default -> {
                return false;
            }
        }
        return true;
    }

    private static boolean mediaOccurrence(short kind) {
        return kind == KayaWire.OCC_KIND_PLAYER_CHANGED
                || kind == KayaWire.OCC_KIND_PLAYER_POSITION
                || kind == KayaWire.OCC_KIND_SEEK_COMPLETED
                || kind == KayaWire.OCC_KIND_PLAYER_TRACKS
                || kind == KayaWire.OCC_KIND_CAPTION_CUE
                || kind == KayaWire.OCC_KIND_VIDEO_VISIBILITY
                || kind == KayaWire.OCC_KIND_SESSION_ACTION;
    }

    private static long flatLong(List<?> tail, int at) {
        return (Long) tail.get(at);
    }

    /** A player_tracks tail's counted list at {@code at[0]}, advancing it. */
    private static List<String> flatTags(List<?> tail, int[] at) {
        int n = (int) flatLong(tail, at[0]);
        List<String> tags = new ArrayList<>(n);
        for (int i = 0; i < n; i++) {
            tags.add((String) tail.get(at[0] + 1 + i));
        }
        at[0] += 1 + n;
        return List.copyOf(tags);
    }

    private static OptionalInt selection(long wire) {
        return wire == 0 ? OptionalInt.empty() : OptionalInt.of((int) wire - 1);
    }

    /** One media occurrence: the mirror moves first, then the handlers,
     * each in its own transaction. The flat records' tails are
     * tools/kaya-bindgen's flat class (player_changed, player_tracks,
     * session_action); position and seek_completed are the surface-pair
     * class, the position keying and the player riding. */
    /** kaya_player_sources, a field so MediaCheck can stand in for it. */
    static java.util.function.LongToIntFunction playerSources = KayaRing::playerSources;

    private final Map<Long, Integer> heardSources = new HashMap<>();

    /** An occurrence of a source the app has replaced (docs/media-plan.md
     * §2 rule 7). */
    private boolean stalePlayer(KayaWire.Occ occ) {
        switch (occ.kind) {
            case KayaWire.OCC_KIND_PLAYER_CHANGED -> {
                int source = (int) flatLong((List<?>) occ.payload, 5);
                if (source < playerSources.applyAsInt(occ.id)) {
                    return true;
                }
                heardSources.put(occ.id, source);
                return false;
            }
            case KayaWire.OCC_KIND_PLAYER_POSITION, KayaWire.OCC_KIND_SEEK_COMPLETED -> {
                long player = (Long) occ.payload;
                return heardSources.getOrDefault(player, 0) < playerSources.applyAsInt(player);
            }
            case KayaWire.OCC_KIND_PLAYER_TRACKS, KayaWire.OCC_KIND_CAPTION_CUE -> {
                return heardSources.getOrDefault(occ.id, 0) < playerSources.applyAsInt(occ.id);
            }
            default -> {
                return false;
            }
        }
    }

    void mediaOccurrence(KayaWire.Occ occ) {
        if (stalePlayer(occ)) {
            return;
        }
        switch (occ.kind) {
            case KayaWire.OCC_KIND_PLAYER_CHANGED -> {
                long player = occ.id;
                List<?> tail = (List<?>) occ.payload;
                PlayerState state = PlayerState.fromWire(flatLong(tail, 0));
                Optional<MediaFailure> failure = MediaFailure.fromWire(flatLong(tail, 1));
                String detail = tail.get(6) instanceof String s ? s : "";
                PlayerReading was = playerReadings.getOrDefault(player, PlayerReading.IDLE);
                long position = state == PlayerState.LOADING || state == PlayerState.IDLE
                        ? 0 : was.positionMs();
                playerReadings.put(player, new PlayerReading(state, failure, position,
                        flatLong(tail, 2), (int) flatLong(tail, 3), (int) flatLong(tail, 4)));
                BiConsumer<Tx, PlayerState> onState = playerStates.get(player);
                if (onState != null) {
                    dispatch(tx -> onState.accept(tx, state));
                }
                Consumer<Tx> onEnd = playerEnded.get(player);
                if (state == PlayerState.ENDED && onEnd != null) {
                    dispatch(onEnd);
                }
                FailedHandler onFail = playerFailed.get(player);
                if (state == PlayerState.FAILED && failure.isPresent() && onFail != null) {
                    dispatch(tx -> onFail.accept(tx, failure.get(), detail));
                }
            }
            case KayaWire.OCC_KIND_PLAYER_POSITION, KayaWire.OCC_KIND_SEEK_COMPLETED -> {
                long player = (Long) occ.payload;
                long position = occ.id;
                PlayerReading was = playerReadings.getOrDefault(player, PlayerReading.IDLE);
                playerReadings.put(player, new PlayerReading(was.state(), was.failure(), position,
                        was.durationMs(), was.width(), was.height()));
                BiConsumer<Tx, Long> handler = (occ.kind == KayaWire.OCC_KIND_PLAYER_POSITION
                        ? playerPositions : playerSeeks).get(player);
                if (handler != null) {
                    dispatch(tx -> handler.accept(tx, position));
                }
            }
            case KayaWire.OCC_KIND_PLAYER_TRACKS -> {
                long player = occ.id;
                List<?> tail = (List<?>) occ.payload;
                int[] at = {2};
                List<String> audio = flatTags(tail, at);
                List<String> captions = flatTags(tail, at);
                PlayerTracks tracks = new PlayerTracks(audio, captions,
                        selection(flatLong(tail, 0)), selection(flatLong(tail, 1)));
                playerTracks.put(player, tracks);
                BiConsumer<Tx, PlayerTracks> handler = playerTrackHandlers.get(player);
                if (handler != null) {
                    dispatch(tx -> handler.accept(tx, tracks));
                }
            }
            case KayaWire.OCC_KIND_CAPTION_CUE -> {
                long player = occ.id;
                String text = occ.payload instanceof String s ? s : "";
                playerCues.put(player, text);
                BiConsumer<Tx, String> handler = playerCueHandlers.get(player);
                if (handler != null) {
                    dispatch(tx -> handler.accept(tx, text));
                }
            }
            case KayaWire.OCC_KIND_VIDEO_VISIBILITY -> {
                double shown = (Double) occ.payload;
                if (occ.keys.isEmpty()) {
                    BiConsumer<Tx, Double> handler = widgetVisibility.get(occ.id);
                    if (handler != null) {
                        dispatch(tx -> handler.accept(tx, shown));
                    }
                } else {
                    VisibilityHandler handler = nodeVisibility.get(occ.id);
                    if (handler != null) {
                        dispatch(tx -> handler.accept(tx, occ.keys, shown));
                    }
                }
            }
            case KayaWire.OCC_KIND_SESSION_ACTION -> {
                List<?> tail = (List<?>) occ.payload;
                SessionAction action = new SessionAction(
                        SessionActionKind.fromWire(flatLong(tail, 0)), flatLong(tail, 1));
                BiConsumer<Tx, SessionAction> handler = sessionHandler;
                if (handler != null) {
                    dispatch(tx -> handler.accept(tx, action));
                }
            }
            default -> throw new IllegalStateException("kaya: occurrence " + occ.kind
                    + " is not a media occurrence");
        }
    }

    /** An awaited read's answers so far and its future. */
    static final class ReadWaiter<T> {
        final long reader;
        final CompletableFuture<T> future;
        final java.util.function.Function<ReadWaiter<T>, T> answer;
        final List<Frame> frames = new ArrayList<>();
        Peaks peaks;

        ReadWaiter(long reader, CompletableFuture<T> future,
                java.util.function.Function<ReadWaiter<T>, T> answer) {
            this.reader = reader;
            this.future = future;
            this.answer = answer;
        }

        /** Completed on the app thread outside any transaction; a future
         * cancelled meanwhile gives its images back. */
        void finish(KayaApp app, ReadOutcome outcome) {
            app.queueAsync(() -> {
                app.requireAsyncBoundary();
                boolean took = outcome instanceof ReadOutcome.Completed
                        ? future.complete(answer.apply(this))
                        : future.completeExceptionally(new ReadException(outcome));
                if (!took || !(outcome instanceof ReadOutcome.Completed)) {
                    app.releaseLater(frames);
                }
            });
        }
    }

    /** Images the app never heard, released by the next commit. */
    void releaseLater(List<Frame> frames) {
        for (Frame f : frames) {
            pendingRecords.add(KayaWire.txReleaseImage(f.image().id()));
        }
    }

    /** Each time of a readFrames as it is answered, in the platform's
     * order. Its registrations retire with the read's end. */
    public void onFrame(Read read, BiConsumer<Tx, Frame> handler) {
        frameHandlers.put(read.id(), handler);
    }

    /** A peaks read's progress: milliseconds decoded of the total. */
    public void onReadProgress(Read read, ProgressHandler handler) {
        progressHandlers.put(read.id(), handler);
    }

    /** A peaks read's answer, just before its end. */
    public void onPeaks(Read read, BiConsumer<Tx, Peaks> handler) {
        peaksHandlers.put(read.id(), handler);
    }

    /** The read's end: completed, cancelled or failed. */
    public void onReadDone(Read read, BiConsumer<Tx, ReadOutcome> handler) {
        doneHandlers.put(read.id(), handler);
    }

    /** A loadImage's answer; the registration retires with it. */
    public void onImageLoaded(Image image, BiConsumer<Tx, ImageLoad> handler) {
        imageLoads.put(image.id(), handler);
    }

    /** An image's premultiplied RGBA8 bytes and size; empty for an image
     * holding none. */
    public static Optional<Pixels> imagePixels(Image image) {
        int[] size = new int[2];
        byte[] bytes = KayaRing.imagePixels(image.id(), size);
        return bytes == null ? Optional.empty() : Optional.of(new Pixels(size[0], size[1], bytes));
    }

    /** The occurrence half of the reader: a read the app gave up on is
     * heard only by its end, the images its unheard frames carried
     * released by the next commit; an awaited read's answers go to its
     * future. False for a record that is not the reader's. */
    boolean readerOccurrence(KayaWire.Occ occ) {
        if (occ.kind == KayaWire.OCC_KIND_IMAGE_LOADED) {
            List<?> tail = (List<?>) occ.payload;
            Optional<MediaFailure> failure = MediaFailure.fromWire(flatLong(tail, 2));
            ImageLoad answer = failure.isPresent()
                    ? new ImageLoad.Failed(failure.get(), tail.get(3) instanceof String s ? s : "")
                    : new ImageLoad.Loaded((int) flatLong(tail, 0), (int) flatLong(tail, 1));
            BiConsumer<Tx, ImageLoad> handler = imageLoads.remove(occ.id);
            if (handler != null) {
                dispatch(tx -> handler.accept(tx, answer));
            }
            return true;
        }
        if (occ.kind != KayaWire.OCC_KIND_READER_FRAME && occ.kind != KayaWire.OCC_KIND_READER_PROGRESS
                && occ.kind != KayaWire.OCC_KIND_READER_PEAKS && occ.kind != KayaWire.OCC_KIND_READER_DONE) {
            return false;
        }
        List<?> tail = (List<?>) occ.payload;
        long reader = occ.id;
        long read = flatLong(tail, 0);
        boolean done = occ.kind == KayaWire.OCC_KIND_READER_DONE;
        if (done) {
            readsInFlight.remove(reader, read);
        }
        if (abandonedReads.contains(read)) {
            if (occ.kind == KayaWire.OCC_KIND_READER_FRAME) {
                pendingRecords.add(KayaWire.txReleaseImage(flatLong(tail, 1)));
            }
            if (!done) {
                return true;
            }
            abandonedReads.remove(read);
        }
        ReadWaiter<?> waiter = readWaiters.get(read);
        switch (occ.kind) {
            case KayaWire.OCC_KIND_READER_FRAME -> {
                Frame frame = new Frame((int) flatLong(tail, 2), flatLong(tail, 5), flatLong(tail, 6),
                        new Image(flatLong(tail, 1)), (int) flatLong(tail, 3), (int) flatLong(tail, 4));
                BiConsumer<Tx, Frame> handler = frameHandlers.get(read);
                if (waiter != null) {
                    waiter.frames.add(frame);
                } else if (handler != null) {
                    dispatch(tx -> handler.accept(tx, frame));
                }
            }
            case KayaWire.OCC_KIND_READER_PROGRESS -> {
                ProgressHandler handler = progressHandlers.get(read);
                if (waiter == null && handler != null) {
                    long doneMs = flatLong(tail, 1);
                    long totalMs = flatLong(tail, 2);
                    dispatch(tx -> handler.accept(tx, doneMs, totalMs));
                }
            }
            case KayaWire.OCC_KIND_READER_PEAKS -> {
                int channels = (int) flatLong(tail, 3);
                int length = (int) flatLong(tail, 4);
                short[] data = KayaRing.readerPeaks(reader, read);
                if (data == null) {
                    data = new short[0];
                }
                if (data.length != length * channels * 2) {
                    throw new IllegalStateException("kaya: read " + read + "'s peaks hold "
                            + data.length + " values where its record names " + length * channels * 2);
                }
                Peaks peaks = new Peaks((int) flatLong(tail, 1), (int) flatLong(tail, 2), channels, data);
                BiConsumer<Tx, Peaks> handler = peaksHandlers.get(read);
                if (waiter != null) {
                    waiter.peaks = peaks;
                } else if (handler != null) {
                    dispatch(tx -> handler.accept(tx, peaks));
                }
            }
            default -> {
                long code = flatLong(tail, 1);
                ReadOutcome outcome;
                if (code == KayaWire.READ_OUTCOME_COMPLETED) {
                    outcome = ReadOutcome.COMPLETED;
                } else if (code == KayaWire.READ_OUTCOME_CANCELLED) {
                    outcome = ReadOutcome.CANCELLED;
                } else {
                    outcome = new ReadOutcome.Failed(
                            MediaFailure.fromWire(flatLong(tail, 2)).orElse(MediaFailure.DECODE_ERROR),
                            tail.get(3) instanceof String s ? s : "");
                }
                frameHandlers.remove(read);
                progressHandlers.remove(read);
                peaksHandlers.remove(read);
                BiConsumer<Tx, ReadOutcome> handler = doneHandlers.remove(read);
                if (waiter != null) {
                    readWaiters.remove(read);
                    waiter.finish(this, outcome);
                } else if (handler != null) {
                    dispatch(tx -> handler.accept(tx, outcome));
                }
            }
        }
        return true;
    }

    /** Register a live range's move handler: every movement of either
     * thumb, both values (docs/range-plan.md §2). */
    public void onRangeChanged(Widget w, RangeChange handler) {
        widgetRangeMoves.put(w.id, handler);
    }

    /** A template range's move handler, keys first. */
    public void onRangeChanged(Node n, RangeHandler handler) {
        nodeRangeMoves.put(n.id, handler);
    }

    /** Register the pair a live range's gesture SETTLED ON, once per
     * gesture (docs/range-plan.md §3 rule 3). */
    public void onRangeCommitted(Widget w, RangeChange handler) {
        widgetRangeCommits.put(w.id, handler);
    }

    /** A template range's settled pair, keys first. */
    public void onRangeCommitted(Node n, RangeHandler handler) {
        nodeRangeCommits.put(n.id, handler);
    }

    /** Register a pick handler for a live time picker. */
    public void onTime(Widget w, BiConsumer<Tx, LocalTime> handler) {
        widgetTimes.put(w.id, handler);
    }

    /** Register a pick handler for a template time picker, keys first. */
    public void onTime(Node n, TimeHandler handler) {
        nodeTimes.put(n.id, handler);
    }

    // Unsafe absolute loads plus explicit fences, bound once as
    // MethodHandles and invoked through invokeExact. Raw addresses
    // rather than direct ByteBuffers because of the ART VarHandle
    // truncation (docs/traps.md).
    private static final MethodHandle GET_INT;
    private static final MethodHandle GET_BYTE;
    private static final MethodHandle PUT_INT;
    private static final MethodHandle LOAD_FENCE;
    private static final MethodHandle STORE_FENCE;

    static {
        try {
            Class<?> unsafeClass = Class.forName("sun.misc.Unsafe");
            Field theUnsafe = unsafeClass.getDeclaredField("theUnsafe");
            theUnsafe.setAccessible(true);
            Object unsafe = theUnsafe.get(null);
            MethodHandles.Lookup lookup = MethodHandles.lookup();
            GET_INT = lookup.unreflect(unsafeClass.getMethod("getInt", long.class)).bindTo(unsafe);
            GET_BYTE =
                    lookup.unreflect(unsafeClass.getMethod("getByte", long.class)).bindTo(unsafe);
            PUT_INT = lookup
                    .unreflect(unsafeClass.getMethod("putInt", long.class, int.class))
                    .bindTo(unsafe);
            LOAD_FENCE = lookup.unreflect(unsafeClass.getMethod("loadFence")).bindTo(unsafe);
            STORE_FENCE = lookup.unreflect(unsafeClass.getMethod("storeFence")).bindTo(unsafe);
        } catch (ReflectiveOperationException e) {
            throw new ExceptionInInitializerError(e);
        }
    }

    /**
     * Consume the ring and dispatch until shutdown. Call on the app
     * thread after the scene is built and handlers are registered (on
     * Android, after KayaRing.attach set the core up).
     */
    public void dispatchLoop() {
        // From here on this thread IS the app thread, and every
        // transaction gate compares against it.
        claimAppThread();
        // The stale-artifact guard: this binding was generated from one
        // spec revision; the loaded library must speak the same one.
        if (KayaRing.specHash() != KayaWire.SPEC_HASH) {
            throw new IllegalStateException(String.format(
                    "kaya: library speaks spec %#x, this binding was generated from %#x"
                            + " — rebuild the library or regenerate bindings",
                    KayaRing.specHash(), KayaWire.SPEC_HASH));
        }
        try {
            loop();
        } catch (Throwable t) {
            // invokeExact declares Throwable; nothing here throws in practice.
            throw new RuntimeException(t);
        }
    }

    /**
     * The app thread, claimed by {@link #dispatchLoop} and read at every
     * transaction gate. Null until then, which is what lets the guest's
     * opening build run on the main thread before run().
     */
    static volatile Thread appThread;

    /** Called by {@link #dispatchLoop} on the way in: from here on that
     * thread IS the app thread. */
    static void claimAppThread() {
        appThread = Thread.currentThread();
    }

    /**
     * The other half of the rule {@code Tx.alive} states: OPEN is not
     * enough, a transaction also belongs to the app thread. {@code
     * closed} cannot see a thread spawned inside a handler, nor a
     * background build opening a transaction of its own — both race the
     * app thread's model. tools/check-tx-liveness.py holds it.
     */
    static void requireAppThread() {
        Thread owner = appThread;
        if (owner == null) {
            return;
        }
        Thread here = Thread.currentThread();
        if (here != owner) {
            throw new IllegalStateException(String.format(
                    "kaya: a transaction belongs to the app thread — this is thread %s, "
                            + "the app thread is %s. To mutate from a background thread use "
                            + "App.post, which runs your function as a transaction over there.",
                    here.getName(), owner.getName()));
        }
    }

    /**
     * Run {@code body} as a transaction on the app thread, soon. THE ONE
     * method safe to call from another thread:
     *
     * <pre>{@code
     * new Thread(() -> {
     *     String data = Files.readString(path);   // blocks this thread
     *     app.post(tx -> tx.write(content, data));   // back on the app thread
     * }).start();
     * }</pre>
     *
     * <p>The {@code Tx} is made where it is used and never crosses a
     * thread; ids are values and are meant to be captured. A posted body
     * runs in its OWN transaction, so posting from inside a handler
     * queues for after and never nests.
     */
    public void post(Consumer<Tx> body) {
        synchronized (postLock) {
            posted.add(body);
        }
        // The app thread may be parked in waitOccurrences. Posted work is
        // not an occurrence and never enters the ring, so this is the
        // only way it hears about it.
        KayaRing.wake();
    }

    /**
     * Run everything posted, each as its own transaction, in order. The
     * batch is taken and the monitor released BEFORE any of it runs, so
     * a body that posts again lands in the NEXT batch: holding the
     * monitor across the calls would let a self-posting body starve the
     * occurrence loop.
     */
    private void drainPosted() {
        List<Consumer<Tx>> batch;
        synchronized (postLock) {
            if (posted.isEmpty()) {
                return;
            }
            batch = posted;
            posted = new ArrayList<>();
        }
        for (Consumer<Tx> body : batch) {
            dispatch(body);
        }
    }

    // docs/async-dialogs-plan.md section 2.3; tools/check-abort.py
    public void observe(CompletionStage<?> finalStage) {
        requireAppThread();
        if (tplDepth != 0) throw new IllegalStateException("kaya: async work cannot be observed inside a template body");
        java.util.Objects.requireNonNull(finalStage, "kaya: observe needs a final stage");
        finalStage.whenComplete((value, error) -> {
            if (error != null) queueAsync(() -> reportAsync(error));
        });
    }

    void requireAsyncBoundary() {
        requireAppThread();
        if (transactionDepth != 0 || tplDepth != 0) {
            throw new IllegalStateException("kaya: async work cannot run inside a transaction or template body");
        }
    }

    private static void reportAsync(Throwable failure) {
        while (failure instanceof java.util.concurrent.CompletionException && failure.getCause() != null) {
            failure = failure.getCause();
        }
        if (failure instanceof Error fatal) throw fatal;
        failure.printStackTrace(System.err);
        System.err.println("kaya: async handler failed; no transaction was rolled back by this reporter; completed transactions remain committed");
    }

    private void queueAsync(Runnable job) {
        synchronized (postLock) {
            asyncJobs.add(job);
        }
        KayaRing.wake();
    }

    void drainAsync() {
        requireAsyncBoundary();
        List<Runnable> batch;
        synchronized (postLock) {
            batch = asyncJobs;
            asyncJobs = new ArrayList<>();
        }
        for (Runnable job : batch) {
            requireAsyncBoundary();
            try {
                job.run();
            } catch (RuntimeException failure) {
                reportAsync(failure);
            }
        }
    }

    private <T> CompletableFuture<T> requestFuture(Tx tx, Consumer<Consumer<T>> send) {
        tx.alive();
        if (tplDepth != 0) throw new IllegalStateException("kaya: async dialogs cannot be requested inside a template body");
        CompletableFuture<T> answer = new CompletableFuture<>();
        send.accept(value -> queueAsync(() -> {
            requireAsyncBoundary();
            answer.complete(value);
        }));
        tx.rollbackActions.add(() -> queueAsync(() -> answer.completeExceptionally(
                new IllegalStateException("kaya: dialog request transaction aborted"))));
        return answer;
    }

    private void requireFileSlot() {
        if (liveFileDialog != 0) {
            throw new IllegalStateException("kaya: another file dialog is already live; wait for its result before showing the next");
        }
    }

    private void registerFileDialog(Tx tx, long id, BiConsumer<Tx, List<PickedFile>> handler) {
        liveFileDialog = id;
        if (handler != null) fileDialogs.put(id, handler);
        tx.rollbackActions.add(() -> {
            fileDialogs.remove(id);
            if (liveFileDialog == id) liveFileDialog = 0;
        });
    }

    void alertResult(long id, AlertChoice choice) {
        if (liveAlert == id) liveAlert = 0;
        BiConsumer<Tx, AlertChoice> handler = alerts.remove(id);
        if (handler != null) dispatch(tx -> handler.accept(tx, choice));
    }

    void toastResult(long id, ToastOutcome outcome) {
        BiConsumer<Tx, ToastOutcome> handler = toasts.remove(id);
        if (handler != null) dispatch(tx -> handler.accept(tx, outcome));
    }

    void fileDialogResult(long id, List<PickedFile> files) {
        if (liveFileDialog == id) liveFileDialog = 0;
        BiConsumer<Tx, List<PickedFile>> handler = fileDialogs.remove(id);
        if (handler != null) dispatch(tx -> handler.accept(tx, files));
    }

    void clipboardResult(long id, Representation clip) {
        BiConsumer<Tx, Representation> handler = clipboardReads.remove(id);
        if (handler != null) dispatch(tx -> handler.accept(tx, clip));
    }

    /**
     * One handler dispatch: an exception crosses the build boundary
     * (which rolled the model back and dropped the records), is logged,
     * and the loop moves to the next occurrence. VM-fatal errors still
     * die.
     */
    private void dispatch(Consumer<Tx> handler) {
        try {
            build(handler);
        } catch (RuntimeException e) {
            System.err.println("kaya: handler threw (transaction rolled back): " + e);
        }
    }

    private void loop() throws Throwable {
        long data = KayaRing.dataAddress();
        long headAddr = KayaRing.headAddress();
        long tailAddr = KayaRing.tailAddress();
        int mask = KayaRing.capacity() - 1;

        int h = (int) GET_INT.invokeExact(headAddr);
        while (true) {
            // Posted work first, then the ring, then park. Draining at
            // the TOP is what makes a wake sufficient: whatever brought
            // this thread back, it looks here before anywhere else.
            drainPosted();
            drainAsync();
            int t = (int) GET_INT.invokeExact(tailAddr);
            LOAD_FENCE.invokeExact(); // acquire: record reads stay below the tail load
            if (h == t) {
                if (!KayaRing.waitOccurrences()) {
                    return; // shutdown
                }
                continue;
            }
            long at = data + (h & mask);
            int size = (int) GET_INT.invokeExact(at);
            byte[] rec = new byte[size];
            for (int i = 0; i < size; i++) {
                rec[i] = (byte) GET_BYTE.invokeExact(at + i);
            }
            h += size;
            STORE_FENCE.invokeExact(); // release: reads complete before the hand-back
            PUT_INT.invokeExact(headAddr, h);

            KayaWire.Occ occ = KayaWire.parseOccurrence(rec);
            if (occ == null) {
                continue;
            }
            if (readerOccurrence(occ)) {
                continue;
            }
            if (captureOccurrence(occ)) {
                continue;
            }
            if (imageOccurrence(occ)) {
                continue;
            }
            if (mediaOccurrence(occ.kind)) {
                mediaOccurrence(occ);
            } else             if (occ.kind == KayaWire.OCC_KIND_SORT_REQUESTED && occ.keys.isEmpty()) {
                BiConsumer<Tx, Integer> handler = sortHandlers.get(occ.id);
                if (handler != null) {
                    int column = occ.payload instanceof Integer i ? i : 0;
                    dispatch(tx -> {
                        handler.accept(tx, column);
                    });
                }
            } else if (occ.kind == KayaWire.OCC_KIND_SORT_REQUESTED) {
                SortHandler handler = nodeSorts.get(occ.id);
                if (handler != null) {
                    int column = occ.payload instanceof Integer i ? i : 0;
                    dispatch(tx -> {
                        handler.accept(tx, occ.keys, column);
                    });
                }
            } else if (occ.kind == KayaWire.OCC_KIND_ACTIVATED && occ.keys.isEmpty()) {
                Consumer<Tx> handler = widgetActivates.get(occ.id);
                if (handler != null) {
                    dispatch(handler);
                }
            } else if (occ.kind == KayaWire.OCC_KIND_ACTIVATED) {
                BiConsumer<Tx, List<Object>> handler = nodeActivates.get(occ.id);
                if (handler != null) {
                    dispatch(tx -> {
                        handler.accept(tx, occ.keys);
                    });
                }
            } else if (occ.kind == KayaWire.OCC_KIND_SELECTION_CHANGED && occ.keys.isEmpty()) {
                Consumer<Tx> handler = widgetSelects.get(occ.id);
                if (handler != null) {
                    dispatch(handler);
                }
            } else if (occ.kind == KayaWire.OCC_KIND_SELECTION_CHANGED) {
                BiConsumer<Tx, List<Object>> handler = nodeSelects.get(occ.id);
                if (handler != null) {
                    dispatch(tx -> {
                        handler.accept(tx, occ.keys);
                    });
                }
            } else if (occ.kind == KayaWire.OCC_KIND_BUTTON_CLICKED && occ.keys.isEmpty()) {
                Consumer<Tx> handler = widgetHandlers.get(occ.id);
                if (handler != null) {
                    dispatch(handler);
                }
            } else if (occ.kind == KayaWire.OCC_KIND_BUTTON_CLICKED) {
                BiConsumer<Tx, List<Object>> handler = nodeHandlers.get(occ.id);
                if (handler != null) {
                    dispatch(tx -> {
                        handler.accept(tx, occ.keys);
                    });
                }
            } else if (occ.kind == KayaWire.OCC_KIND_TEXT_CHANGED && occ.keys.isEmpty()) {
                BiConsumer<Tx, String> handler = widgetChanges.get(occ.id);
                if (handler != null) {
                    dispatch(tx -> {
                        handler.accept(tx, (String) occ.payload);
                    });
                }
            } else if (occ.kind == KayaWire.OCC_KIND_TEXT_CHANGED) {
                ChangeHandler handler = nodeChanges.get(occ.id);
                if (handler != null) {
                    dispatch(tx -> {
                        handler.accept(tx, occ.keys, (String) occ.payload);
                    });
                }
            } else if (occ.kind == KayaWire.OCC_KIND_SUBMITTED && occ.keys.isEmpty()) {
                BiConsumer<Tx, String> handler = widgetSubmits.get(occ.id);
                if (handler != null) {
                    dispatch(tx -> {
                        handler.accept(tx, (String) occ.payload);
                    });
                }
            } else if (occ.kind == KayaWire.OCC_KIND_SUBMITTED) {
                ChangeHandler handler = nodeSubmits.get(occ.id);
                if (handler != null) {
                    dispatch(tx -> {
                        handler.accept(tx, occ.keys, (String) occ.payload);
                    });
                }
            // THE MIRROR FOLLOWS FIRST, and unconditionally — before the
            // handler lookup, so a rich textarea nobody registered for
            // still keeps its document in step
            // (docs/rich-text-plan.md R1).
            } else if (occ.kind == KayaWire.OCC_KIND_TEXT_EDITED && occ.keys.isEmpty()) {
                Edit edit = editOf(occ.payload);
                absorbEdit(occ.id, edit.range.start, edit.range.stop, edit.inserted, edit.marks);
                BiConsumer<Tx, Edit> handler = widgetEdits.get(occ.id);
                if (handler != null) {
                    dispatch(tx -> {
                        handler.accept(tx, edit);
                    });
                }
            // A STAMPED COPY FOLDS INTO ITS ROW, never into a mirror the
            // app cannot address (docs/rich-text-plan.md §19).
            } else if (occ.kind == KayaWire.OCC_KIND_TEXT_EDITED) {
                Edit edit = editOf(occ.payload);
                foldRowDocument(occ.id, occ.keys,
                        doc -> foldEdit(doc, edit.range.start, edit.range.stop, edit.inserted, edit.marks));
                EditHandler handler = nodeEdits.get(occ.id);
                if (handler != null) {
                    dispatch(tx -> {
                        handler.accept(tx, occ.keys, edit);
                    });
                }
            } else if (occ.kind == KayaWire.OCC_KIND_TEXT_FORMATTED && occ.keys.isEmpty()) {
                Format act = formatOf(occ.payload);
                absorbFormat(occ.id, act);
                BiConsumer<Tx, Format> handler = widgetFormats.get(occ.id);
                if (handler != null) {
                    dispatch(tx -> {
                        handler.accept(tx, act);
                    });
                }
            } else if (occ.kind == KayaWire.OCC_KIND_TEXT_FORMATTED) {
                Format act = formatOf(occ.payload);
                foldRowDocument(occ.id, occ.keys, doc -> foldFormat(doc, act));
                FormatHandler handler = nodeFormats.get(occ.id);
                if (handler != null) {
                    dispatch(tx -> {
                        handler.accept(tx, occ.keys, act);
                    });
                }
            } else if (occ.kind == KayaWire.OCC_KIND_TEXT_SELECTED && occ.keys.isEmpty()) {
                Selection selection = selectionOf(occ.payload);
                BiConsumer<Tx, Selection> handler = widgetSelections.get(occ.id);
                if (handler != null) {
                    dispatch(tx -> {
                        handler.accept(tx, selection);
                    });
                }
            } else if (occ.kind == KayaWire.OCC_KIND_TEXT_SELECTED) {
                Selection selection = selectionOf(occ.payload);
                SelectionHandler handler = nodeSelections.get(occ.id);
                if (handler != null) {
                    dispatch(tx -> {
                        handler.accept(tx, occ.keys, selection);
                    });
                }
            } else if (occ.kind == KayaWire.OCC_KIND_TOGGLED && occ.keys.isEmpty()) {
                BiConsumer<Tx, Boolean> handler = widgetToggles.get(occ.id);
                if (handler != null) {
                    dispatch(tx -> {
                        handler.accept(tx, (Boolean) occ.payload);
                    });
                }
            } else if (occ.kind == KayaWire.OCC_KIND_TOGGLED) {
                ToggleHandler handler = nodeToggles.get(occ.id);
                if (handler != null) {
                    dispatch(tx -> {
                        handler.accept(tx, occ.keys, (Boolean) occ.payload);
                    });
                }
            } else if (occ.kind == KayaWire.OCC_KIND_VALUE_CHANGED && occ.keys.isEmpty()) {
                BiConsumer<Tx, Double> handler = widgetValues.get(occ.id);
                if (handler != null) {
                    dispatch(tx -> {
                        handler.accept(tx, (Double) occ.payload);
                    });
                }
            } else if (occ.kind == KayaWire.OCC_KIND_VALUE_CHANGED) {
                ValueHandler handler = nodeValues.get(occ.id);
                if (handler != null) {
                    dispatch(tx -> {
                        handler.accept(tx, occ.keys, (Double) occ.payload);
                    });
                }
            } else if (occ.kind == KayaWire.OCC_KIND_VALUE_COMMITTED && occ.keys.isEmpty()) {
                BiConsumer<Tx, Double> handler = widgetCommits.get(occ.id);
                if (handler != null) {
                    dispatch(tx -> {
                        handler.accept(tx, (Double) occ.payload);
                    });
                }
            } else if (occ.kind == KayaWire.OCC_KIND_VALUE_COMMITTED) {
                ValueHandler handler = nodeCommits.get(occ.id);
                if (handler != null) {
                    dispatch(tx -> {
                        handler.accept(tx, occ.keys, (Double) occ.payload);
                    });
                }
            } else if (occ.kind == KayaWire.OCC_KIND_DATE_CHANGED && occ.keys.isEmpty()) {
                BiConsumer<Tx, LocalDate> handler = widgetDates.get(occ.id);
                if (handler != null) {
                    dispatch(tx -> {
                        handler.accept(tx, KayaRecords.dateOf(occ.payload));
                    });
                }
            } else if (occ.kind == KayaWire.OCC_KIND_DATE_CHANGED) {
                DateHandler handler = nodeDates.get(occ.id);
                if (handler != null) {
                    dispatch(tx -> {
                        handler.accept(tx, occ.keys, KayaRecords.dateOf(occ.payload));
                    });
                }
            } else if (occ.kind == KayaWire.OCC_KIND_COLOR_CHANGED && occ.keys.isEmpty()) {
                BiConsumer<Tx, Color> handler = widgetColors.get(occ.id);
                if (handler != null) {
                    dispatch(tx -> {
                        handler.accept(tx, KayaRecords.colorOf(occ.payload));
                    });
                }
            } else if (occ.kind == KayaWire.OCC_KIND_COLOR_CHANGED) {
                ColorHandler handler = nodeColors.get(occ.id);
                if (handler != null) {
                    dispatch(tx -> {
                        handler.accept(tx, occ.keys, KayaRecords.colorOf(occ.payload));
                    });
                }
            } else if (occ.kind == KayaWire.OCC_KIND_RANGE_CHANGED
                    || occ.kind == KayaWire.OCC_KIND_RANGE_COMMITTED) {
                boolean moved = occ.kind == KayaWire.OCC_KIND_RANGE_CHANGED;
                List<?> pair = (List<?>) occ.payload;
                double low = (Double) pair.get(0);
                double high = (Double) pair.get(1);
                if (occ.keys.isEmpty()) {
                    RangeChange handler = (moved ? widgetRangeMoves : widgetRangeCommits).get(occ.id);
                    if (handler != null) {
                        dispatch(tx -> {
                            handler.accept(tx, low, high);
                        });
                    }
                } else {
                    RangeHandler handler = (moved ? nodeRangeMoves : nodeRangeCommits).get(occ.id);
                    if (handler != null) {
                        dispatch(tx -> {
                            handler.accept(tx, occ.keys, low, high);
                        });
                    }
                }
            } else if (occ.kind == KayaWire.OCC_KIND_TIME_CHANGED && occ.keys.isEmpty()) {
                BiConsumer<Tx, LocalTime> handler = widgetTimes.get(occ.id);
                if (handler != null) {
                    dispatch(tx -> {
                        handler.accept(tx, KayaRecords.timeOf(occ.payload));
                    });
                }
            } else if (occ.kind == KayaWire.OCC_KIND_TIME_CHANGED) {
                TimeHandler handler = nodeTimes.get(occ.id);
                if (handler != null) {
                    dispatch(tx -> {
                        handler.accept(tx, occ.keys, KayaRecords.timeOf(occ.payload));
                    });
                }
            } else if (occ.kind == KayaWire.OCC_KIND_CLOSE_REQUESTED) {
                Consumer<Tx> handler = closeRequested.get(occ.id);
                if (handler != null) {
                    dispatch(handler);
                }
            } else if (occ.kind == KayaWire.OCC_KIND_WINDOW_CLOSED) {
                // One-shot: the window is gone; both registrations
                // retire with it.
                closeRequested.remove(occ.id);
                Consumer<Tx> handler = windowClosed.remove(occ.id);
                if (handler != null) {
                    dispatch(handler);
                }
            } else if (occ.kind == KayaWire.OCC_KIND_FULLSCREEN_CHANGED) {
                fullscreenChangedTo(occ.id, Boolean.TRUE.equals(occ.payload));
            } else if (occ.kind == KayaWire.OCC_KIND_DOCUMENT_SELECTED
                    || occ.kind == KayaWire.OCC_KIND_DOCUMENT_CLOSE_REQUESTED
                    || occ.kind == KayaWire.OCC_KIND_NEW_DOCUMENT_REQUESTED) {
                // NOT one-shot (docs/doctabs-plan.md §2.3); id is the
                // document, or the window for the "+".
                Map<Long, Consumer<Tx>> table = occ.kind == KayaWire.OCC_KIND_DOCUMENT_SELECTED
                        ? documentSelected
                        : occ.kind == KayaWire.OCC_KIND_DOCUMENT_CLOSE_REQUESTED
                                ? documentCloseRequested
                                : newDocument;
                Consumer<Tx> handler = table.get(occ.id);
                if (handler != null) {
                    dispatch(handler);
                }
            } else if (occ.kind == KayaWire.OCC_KIND_DOCUMENT_CLOSED) {
                // One-shot: the document is gone; its registrations retire.
                documentSelected.remove(occ.id);
                documentCloseRequested.remove(occ.id);
                documentMoved.remove(occ.id);
                Consumer<Tx> handler = documentClosed.remove(occ.id);
                if (handler != null) {
                    dispatch(handler);
                }
            } else if (occ.kind == KayaWire.OCC_KIND_DOCUMENT_MOVED) {
                DocumentMove handler = documentMoved.get(occ.id);
                if (handler != null && occ.payload instanceof List<?> tail && tail.size() == 2) {
                    long window = (Long) tail.get(0);
                    int index = (int) (long) (Long) tail.get(1);
                    dispatch(tx -> handler.accept(tx, window, index));
                }
            } else if (occ.kind == KayaWire.OCC_KIND_DOCUMENTS_CLOSE_REQUESTED) {
                BiConsumer<Tx, List<Long>> handler = documentsCloseRequested.get(occ.id);
                if (handler != null && occ.payload instanceof List<?> tail) {
                    List<Long> documents = surfaceIds(tail, 1);
                    dispatch(tx -> handler.accept(tx, documents));
                }
            } else if (occ.kind == KayaWire.OCC_KIND_DOCUMENTS_DETACHED) {
                DocumentsDetach handler = documentsDetached.get(occ.id);
                if (handler != null && occ.payload instanceof List<?> tail && tail.size() >= 2) {
                    long window = (Long) tail.get(0);
                    List<Long> documents = surfaceIds(tail, 2);
                    dispatch(tx -> handler.accept(tx, window, documents));
                }
            } else if (occ.kind == KayaWire.OCC_KIND_SECTION_SELECTED) {
                // NOT one-shot: sections never die, and the user can
                // return any number of times (id is the section; the
                // window rides as the payload). A programmatic
                // selectSection never lands here (the echo doctrine).
                Consumer<Tx> handler = sectionSelected.get(occ.id);
                if (handler != null) {
                    dispatch(handler);
                }
            } else if (occ.kind == KayaWire.OCC_KIND_ENTRY_POPPED) {
                // One-shot: the entry is gone; both registrations
                // retire with it.
                backRequested.remove(occ.id);
                Consumer<Tx> handler = entryPopped.remove(occ.id);
                if (handler != null) {
                    dispatch(handler);
                }
            } else if (occ.kind == KayaWire.OCC_KIND_BACK_REQUESTED) {
                Consumer<Tx> handler = backRequested.get(occ.id);
                if (handler != null) {
                    dispatch(handler);
                }
            } else if (occ.kind == KayaWire.OCC_KIND_SHEET_DISMISSED) {
                // One-shot: the sheet is gone; both registrations
                // retire with it.
                dismissRequested.remove(occ.id);
                Consumer<Tx> handler = sheetDismissed.remove(occ.id);
                if (handler != null) {
                    dispatch(handler);
                }
            } else if (occ.kind == KayaWire.OCC_KIND_DISMISS_REQUESTED) {
                Consumer<Tx> handler = dismissRequested.get(occ.id);
                if (handler != null) {
                    dispatch(handler);
                }
            } else if (occ.kind == KayaWire.OCC_KIND_ALERT_RESULT) {
                alertResult(occ.id, AlertChoice.fromWire((Integer) occ.payload));
            } else if (occ.kind == KayaWire.OCC_KIND_TOAST_RESULT) {
                toastResult(occ.id, ToastOutcome.fromWire((Integer) occ.payload));
            } else if (occ.kind == KayaWire.OCC_KIND_LINK_OPENED) {
                // occ.id is the ROUTE the core matched
                // (docs/app-links-plan.md §4), and NOT one-shot.
                linkOpened(occ.id, linkUrlOf(occ.payload), linkParamsOf(occ.payload));
            } else if (occ.kind == KayaWire.OCC_KIND_NOTIFICATION_RESULT) {
                notificationResult(occ.id, (Integer) occ.payload);
            } else if (occ.kind == KayaWire.OCC_KIND_NOTIFICATION_REPLIED) {
                notificationReplied(occ.id, (String) occ.payload);
            } else if (occ.kind == KayaWire.OCC_KIND_BACKUP_LEFT) {
                backupLeftArrived(occ.id, (List<?>) occ.payload);
            } else if (occ.kind == KayaWire.OCC_KIND_FILE_DIALOG_RESULT) {
                @SuppressWarnings("unchecked")
                List<PickedFile> files = (List<PickedFile>) occ.payload;
                fileDialogResult(occ.id, files);
            } else if (occ.kind == KayaWire.OCC_KIND_CLIPBOARD_RESULT) {
                clipboardResult(occ.id, representation(occ.payload));
            } else if (occ.kind == KayaWire.OCC_KIND_PASTED && occ.keys.isEmpty()) {
                // A paste rides a click tag verbatim, so it arrives on
                // the ordinary widget/node split. Never empty: a paste
                // that delivered nothing is not an occurrence.
                BiConsumer<Tx, Representation> handler = widgetPastes.get(occ.id);
                Representation clip = representation(occ.payload);
                if (handler != null && clip != null) {
                    dispatch(tx -> handler.accept(tx, clip));
                }
            } else if (occ.kind == KayaWire.OCC_KIND_PASTED) {
                PasteHandler handler = nodePastes.get(occ.id);
                Representation clip = representation(occ.payload);
                if (handler != null && clip != null) {
                    dispatch(tx -> handler.accept(tx, occ.keys, clip));
                }
            } else if (occ.kind == KayaWire.OCC_KIND_DROPPED && occ.keys.isEmpty()) {
                // A drop rides the same tag with four more words
                // (docs/dnd-plan.md D1), so it arrives on the ordinary
                // widget/node split — a stamped copy's landing and a
                // reorderable row's own drag_ended carry the copy's keys.
                BiConsumer<Tx, Dropped> handler = widgetDrops.get(occ.id);
                if (handler != null && occ.payload instanceof KayaWire.DropValues drop) {
                    Dropped answer = dropped(drop);
                    dispatch(tx -> handler.accept(tx, answer));
                }
            } else if (occ.kind == KayaWire.OCC_KIND_DROPPED) {
                DropHandler handler = nodeDrops.get(occ.id);
                if (handler != null && occ.payload instanceof KayaWire.DropValues drop) {
                    Dropped answer = dropped(drop);
                    dispatch(tx -> handler.accept(tx, occ.keys, answer));
                }
            } else if (occ.kind == KayaWire.OCC_KIND_DRAG_ENDED && occ.keys.isEmpty()) {
                BiConsumer<Tx, Op> handler = dragEnded.get(occ.id);
                if (handler != null) {
                    Op answer = operation(
                            occ.payload instanceof Integer m ? m : 0);
                    dispatch(tx -> handler.accept(tx, answer));
                }
            } else if (occ.kind == KayaWire.OCC_KIND_DRAG_ENDED) {
                DragEndedHandler handler = nodeDragEnded.get(occ.id);
                if (handler != null) {
                    Op answer = operation(
                            occ.payload instanceof Integer m ? m : 0);
                    dispatch(tx -> handler.accept(tx, occ.keys, answer));
                }
            } else if (occ.kind == KayaWire.OCC_KIND_UNDONE
                    || occ.kind == KayaWire.OCC_KIND_REDONE) {
                // kaya routed an undo: the id is the WINDOW whose ledger
                // moved. NOT one-shot — a history is walked as often as
                // the user likes.
                UndoDelta delta = undoDelta((KayaWire.UndoValues) occ.payload);
                // The model follows FIRST, and UNCONDITIONALLY: an app
                // that registered no handler would otherwise read a
                // stale count from the next one it does run.
                absorbUndo(delta);
                UndoHandler handler =
                        (occ.kind == KayaWire.OCC_KIND_UNDONE ? undone : redone).get(occ.id);
                if (handler != null) {
                    dispatch(tx -> handler.accept(tx, ((KayaWire.UndoValues) occ.payload).label,
                            delta));
                }
            } else if (occ.kind == KayaWire.OCC_KIND_MENU_ACTIVATED && occ.keys.isEmpty()) {
                // Menu occurrences key the menu-item tables — their own
                // id space. Node-anchored context items carry the
                // stamped copy's keys; toggles carry the new state,
                // radio groups the new 0-based index.
                Consumer<Tx> handler = menuActivated.get(occ.id);
                if (handler != null) {
                    dispatch(handler);
                }
            } else if (occ.kind == KayaWire.OCC_KIND_MENU_ACTIVATED) {
                BiConsumer<Tx, List<Object>> handler = menuActivatedNode.get(occ.id);
                if (handler != null) {
                    dispatch(tx -> {
                        handler.accept(tx, occ.keys);
                    });
                }
            } else if (occ.kind == KayaWire.OCC_KIND_MENU_TOGGLED && occ.keys.isEmpty()) {
                BiConsumer<Tx, Boolean> handler = menuToggled.get(occ.id);
                if (handler != null) {
                    dispatch(tx -> {
                        handler.accept(tx, (Boolean) occ.payload);
                    });
                }
            } else if (occ.kind == KayaWire.OCC_KIND_MENU_TOGGLED) {
                ToggleHandler handler = menuToggledNode.get(occ.id);
                if (handler != null) {
                    dispatch(tx -> {
                        handler.accept(tx, occ.keys, (Boolean) occ.payload);
                    });
                }
            } else if (occ.kind == KayaWire.OCC_KIND_MENU_VALUE_CHANGED && occ.keys.isEmpty()) {
                BiConsumer<Tx, Integer> handler = menuSelected.get(occ.id);
                if (handler != null) {
                    dispatch(tx -> {
                        handler.accept(tx, (int) (double) (Double) occ.payload);
                    });
                }
            } else if (occ.kind == KayaWire.OCC_KIND_MENU_VALUE_CHANGED) {
                MenuSelectHandler handler = menuSelectedNode.get(occ.id);
                if (handler != null) {
                    dispatch(tx -> {
                        handler.accept(tx, occ.keys, (int) (double) (Double) occ.payload);
                    });
                }
            } else if ((occ.kind == KayaWire.OCC_KIND_DRAW_REQUESTED
                    || occ.kind == KayaWire.OCC_KIND_TICK) && occ.keys.isEmpty()) {
                // THE CANVAS'S TWO ASKS ARE ANSWERED HERE AND NEVER
                // HANDED TO THE GUEST (docs/canvas-plan.md §3.2.1): it
                // registered a drawing-as-a-function-of-size, so this
                // draws it at the size that arrived and submits the one
                // record. Keyed asks are the template zone's, which
                // registers nothing (docs/deferred.md's template-zone
                // size policy entry).
                TickHandler handler = canvasDraws.get(occ.id);
                if (handler != null) {
                    // The ask's bare tail: width, height, and a tick's
                    // frame time in seconds.
                    List<?> ask = (List<?>) occ.payload;
                    Viewbox box = new Viewbox((Double) ask.get(0), (Double) ask.get(1));
                    double time = occ.kind == KayaWire.OCC_KIND_TICK ? (Double) ask.get(2) : 0.0;
                    dispatch(tx -> {
                        // The assigned size is this canvas's viewbox from
                        // here on, so a later plain draw uses it too.
                        canvasViewboxes.put(occ.id, box);
                        tx.draw(new Widget(occ.id, tx), d -> handler.accept(d, box, time));
                    });
                }
            }
        }
    }
}
