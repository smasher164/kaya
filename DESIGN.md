# kaya design notes

Status (2026-07-23): the architecture is settled and implemented — eight
guest-language bindings over the C floor, one backend per platform
(SwiftUI on macOS and iOS, Compose on Android, GTK4 on Linux, WinUI 3 on
Windows; ratified 2026-07-20), and a shared scene suite validated
concurrently across the five-platform matrix. This document records
decisions as they were made, so some passages describe backends that were
later deleted (AppKit, UIKit, Android Views); their lessons stand, and the
current roster is stated where it was ratified (the "One backend per
platform" bullet in the threading section) and below.

kaya is a cross-platform GUI library that wraps each platform's native
widgets behind a single API. This document records the architectural
decisions, the reasoning behind them, and the alternatives that were
rejected. Where a decision looks unusual, the rejected-alternatives section
explains what it was tested against.

## Premise and constraints

1. Native widgets, not custom drawing. kaya creates and manages real
   platform widgets (SwiftUI views, WinUI controls, `GtkWidget`, Compose
   nodes). Flutter, egui, and Slint make the opposite bet and draw every
   pixel themselves.
2. Multi-language bindings are a primary requirement. The stable API is a
   C ABI, and bindings (Python, JS, Go, JVM, and so on) must be thin and
   mechanical. This constraint drives more of the architecture than any
   other.
3. "Native" means the platform supports the toolkit, not that the toolkit
   ships in the OS with a C ABI. WPF and WinUI count as native on Windows,
   and reaching a toolkit through a managed runtime bridge (JNI on Android,
   hostfxr for .NET) is acceptable. Backend selection is a question of
   engineering economics rather than purity.
4. Each platform flows like itself. Cross-platform pixel identity is a
   non-goal: identical kaya code may lay out differently on each platform,
   and that is intended behavior. See the layout section.

## Platform backends

The current roster is one backend per platform (ratified 2026-07-20): the
SwiftUI interpreter on macOS and iOS (one Swift file serves both), Compose
on Android, GTK4 on Linux, WinUI 3 on Windows. The native AppKit, UIKit,
and Android Views backends were built and validated first and then
deleted.

**Lowering tiers.** A widget admission does not require that every
backend's declarative layer already ships the control; it requires that
every backend has an honest lowering. Four tiers, cheapest first, and an
admission names its tier per platform rather than counting how many
toolkits ship the control:

1. **Wrap.** The declarative layer ships it. The default.
2. **Drop down.** The platform's older object model ships it and the
   interpreter reaches it through sanctioned interop
   (NSViewRepresentable / UIViewRepresentable / AndroidView),
   intersection-first, each drop-down recorded with its conformance
   scene. The NSButton bridge is the standing example, and it is
   load-bearing indefinitely rather than transitional.
3. **Construct.** Neither layer ships it and the backend builds it from
   primitives. Already in force, not a concession: `grow` lowered
   natively on WinUI (`Grid` star sizing) and Compose
   (`Modifier.weight`) and was CONSTRUCTED on GTK4 (a custom
   `GtkLayoutManager`) and SwiftUI (a custom `Layout`).
4. **Cannot say it.** The platform has no such idiom, and the carve-out
   is stated uniformly — the menus section's precedent.

Tier 2 is not uniform across the roster, and the asymmetry decides
admissions. SwiftUI and Compose have first-class per-widget interop.
GTK4 is its own object model, so it never needs the drop. **WinUI 3 has
no tier 2**: XAML has no `HwndHost` equivalent (WPF has one; UWP and
WinUI never did, because HWNDs and the composition tree are separate
airspaces), so a Win32 common control cannot be parked in the visual
tree per widget. Win32 stays an alternative for a whole window, never a
per-control fallback — read the common-controls note below with that
limit in mind. On Windows, tier 2 collapses into tier 3.

Tier 3 carries a recorded scar: the KayaStretchCell custom-`Layout`
attempt was retreated, because a custom `Layout` does not forward
alignment guides and the guide-forwarding overloads SIGTRAPed the
gallery leg. The ledger's discipline stands — a constructed failing
scene before the next attempt.

The table below keeps each platform's bring-up record, including the
deleted backends, because the lessons in it still pay.

| Platform | Backend | Notes |
|----------|---------|-------|
| macOS    | SwiftUI interpreter (shared with iOS, see the iOS row). AppKit was the original first backend — fastest iteration loop for development — and is deleted; the interpreter's NSButton bridge is the standing per-widget drop-down. | First platform brought up. |
| iOS      | SwiftUI (the one Apple backend). UIKit was a first-class backend from milestone 0 through the roster ratification (2026-07-20) and is deleted. | SwiftUI exposes no object model — views are compile-time generic value types — so unlike Android's JNI route a SwiftUI backend is an interpreter written in Swift mapping kaya's scene onto SwiftUI declarations. The alignment is unusually good: kaya signal maps to an @Observable property, `When` to `if`, `For` to `ForEach`, templates to view builders, and SwiftUI's source-of-truth model is exactly kaya's core-owned signals, so the shim is closer to transliteration than translation (SwiftUI's own diff is what native apps pay anyway). The payoff is the SwiftUI-only surface: WidgetKit, the current design language, each year's newest controls. The friction is at the imperative edges — `focus()` via @FocusState, `scrollTo()` via ScrollViewReader, ref handles in a value-typed world, UIViewRepresentable escapes for the IME contract — each mappable, each bespoke. The SwiftUI backend (tools/swiftui) is a milestone-0 leg validated alongside everything else: the scene as SwiftUI speaking the protocol over the presentation-side C API — kaya_emit_* for occurrences out of action closures, and a blocking kaya_next_commands pump (the mirror of kaya_next_occurrence; no polling, no callbacks) hopping to the main actor to write @Observable state, with SwiftUI's invalidation as the render path. It passes the self-test in the iOS Simulator and natively on macOS from the same Swift file — one presentation layer serves both Apple platforms. Critically, the validated composition is the product scenario: the unchanged milestone-0 examples drive it via runtime backend selection — all four guest languages on macOS, and on iOS the Rust example's own main is the bundle executable with the SwiftUI dylib loaded from inside the bundle (the rust-swiftui leg). No app logic is written in Swift anywhere; app developers shipping on Apple platforms do not write Swift. This also establishes the guest-language-backend contract in miniature: the presentation-side C API is the same protocol with the roles swapped, exclusive with kaya_run per process. The imperative edges (focus, scrollTo, ref handles) get measured as real widgets arrive, per feature, breadth-first like every other backend. A backend written in Swift is fine — the Android backend will carry Kotlin/Java shim components regardless; backends may be thick, bindings must stay thin. The general pattern stands: every platform has a language-locked declarative layer (SwiftUI, Compose) over an object-model layer (UIKit, Android Views); kaya v1 validates both layers on Apple platforms (UIKit/AppKit and SwiftUI), and the object-model layer elsewhere. The milestone-0 skeleton passes in the simulator, validated from Rust and from Swift over the C ABI (swiftc imports kaya.h directly via -import-objc-header — zero re-declarations; Swift's C interop is free, so the function floor is already optimal and the direct-ring tier buys nothing there). iOS specifics: UIApplicationMain never returns, the delegate reaches its channel ends through a slot, the self-test exits the process (legitimate: on iOS kaya is the process), sendActionsForControlEvents drives the real action path, and simulator builds are unsigned — tools/ios/run-sim.py boots, installs, launches with SIMCTL_CHILD_ env, and screenshots via simctl. It shares most of the AppKit bridge layer and has the same protocols where it matters: `UITextInput` for IME, UIKit accessibility, Core Animation compositing, and pull-based `UITableView` virtualization. The platform-specific wrinkle is the suspension lifecycle ("save state now"), which falls into the occurrence-plus-deadline class. Building and deploying to a device from a Linux host is feasible with xtool-style SwiftPM cross-compilation; the Simulator still requires macOS. |
| Windows  | WinUI 3 via `windows-rs`/COM, with no bridge language needed. The bet is validated: the milestone-0 skeleton (window, button, label, ring round trip) runs on Windows 11 ARM from pure Rust. Bindings are generated by windows-bindgen from the App SDK winmd (tools/winui-bindgen); a plain `Application` with no subclass suffices, with the scene built from a deferred dispatcher callback; `DispatcherQueue::TryEnqueue` is the doorbell; the bootstrap DLL is loaded dynamically (`MddBootstrapInitialize2`). All milestone-0 validations pass in the VM with clean exit codes: Rust exe, Python over the function floor, and two direct-ring consumers — Go (llvm-mingw cgo against the msvc-ABI dll) and C# (P/Invoke for the calls, `Volatile.Read`/`Write` on the ring), which together validate the exposed ring layout from both an unmanaged-FFI and a managed runtime. Shutdown lessons, learned the hard way: exit goes through `Application::Exit`; after `Start` returns, XAML COM references must be leaked rather than dropped (Rust TLS destructors run during process exit on Windows and releasing into the dead apartment is an access violation); `MddBootstrapShutdown` must be called while the process is healthy or `Microsoft.UI.Xaml.dll` crashes during `DLL_PROCESS_DETACH` in hosted processes; and `kaya_run` returns the exit code rather than exiting, because a library must not tear down its host process — hosts join their app thread before exiting (a daemon thread re-entering CPython during finalization crashes). WinUI requires an interactive desktop session, so SSH-driven runs go through a `schtasks /it` task, which matters for CI later. Win32 common controls remain the fallback but are no longer expected to be needed. WPF is possible later through hostfxr and a C# shim. |
| Linux    | GTK4 via gtk4-rs. Linux has no OS-native toolkit; GTK is the conventional stand-in. The milestone-0 skeleton runs the same architecture: `glib::idle_add` (g_idle_add) is the doorbell, the clicked signal feeds the occurrence sink, and the self-test drives the real signal path via `emit_clicked`. GTK teardown is orderly (none of WinUI's exit ceremony); the process exit code flows through `run_core` like the other backends. The backend contains no display-protocol-specific code; GTK4's GDK backends provide both X11 and Wayland, and validation exercises both — seven language suites (seven of the eight bindings, plus C itself over the function floor, plus OCaml and Haskell on the direct ring) run under Xvfb (X11) and under headless Weston (Wayland) in a Debian container (tools/validate-linux.py), unattended, since Linux has no interactive-session constraint. |
| Android  | Jetpack Compose (the SwiftUI sibling and the one Android backend). The platform-views-over-JNI backend (jni-rs) was validated alongside it from milestone 0 and is deleted; the JNI hosting shape below is unchanged. | Hosting is fully inverted — stricter than iOS, which at least requires a native executable: Zygote forks the process, ActivityThread owns main, and code enters at Activity.onCreate. So the milestone-0 packaging is a cdylib, not a bin: `kaya::android_main!(app)` exports the one JNI entry (`dev.kaya.Kaya.attach` — every Android app is the attach shape, and the shell spells it out), a minimal Kotlin Activity loads the library and calls `Kaya.attach(this, filesDir.absolutePath)` on the UI thread, and the native side builds the scene, spawns the app thread, and returns the thread to the Looper. AND onCreate CAN RUN AGAIN IN THE SAME PROCESS — any configuration change the activity does not declare relaunches it (rotation, night mode, locale, font scale, density), and a back-out-and-reopen recreates it whatever the manifest declares. So KAYA OWNS THE APP THREAD ON EVERY TIER: the Rust guest's is spawned by `android::attach`, the Go guest's by `Java_dev_kaya_KayaGo_attach`, the JVM guest's by `KayaRing.startGuest`, each once per process behind a latch taken on the first onCreate, and no shell spawns its own. A later onCreate RE-ATTACHES the presentation only: the activity slot is swapped, the window-scoped work is re-applied, and a fresh composition re-projects the process-global scene model. Recreation is invisible to guests — no binding surface, no lifecycle callback; the only observables are the size and appearance changes that caused it, which already arrive as the uniform events every platform delivers (ruled 2026-08-27, docs/deferred.md's mount entry). The same app logic file serves the bin platforms and this leg (guests/rust/rusthost.rs repackages the desktop guests: a `mod` per scene plus a match on KAYA_SELFTEST, since one APK hosts every scene). The deleted Views backend drove android.widget through JNI; its Kotlin half was three small classes (the entry declaration plus click-listener and Runnable shims) whose natives were registered with RegisterNatives rather than resolved by name — a discipline that survives in Compose's KayaPresent shims, so the guest library's only name-based export is still the entry. Its doorbell was a posted no-data Runnable through runOnUiThread; kaya's env-based switches keep one spelling because the Activity maps KAYA_* intent extras to environment variables (`am start --es KAYA_SELFTEST <scene>` is this platform's `KAYA_SELFTEST=<scene> ./app`, and the script rides beside it as `--es KAYA_SELFTEST_SCRIPT`). Lessons that cost a debugging session each: never hold a lock across a JNI call that can dispatch back into native code (performClick reaches the click handler synchronously on the same thread — the handler uses its own clone of the occurrence sink, the same shape as a GTK signal closure); and exit through `_exit`, because libc exit runs atexit handlers that destroy HWUI's mutexes while its render threads still run. The Compose backend mirrors the SwiftUI one move for move — kaya signal to snapshot state (`mutableStateOf`, recomposition renders), occurrences out of onClick, commands through a blocking kaya_next_commands pump hopping to the UI thread — over the same presentation-side C API, reached through registered JNI natives (KayaPresent) since Kotlin cannot call C directly; it is the one Android backend, driving the unchanged Rust example as the guest, exactly like the SwiftUI leg on Apple. The JVM is the platform's direct-ring validation, and it surfaced two ART bugs the hard way: ART's byte-buffer-view VarHandle path truncates a direct buffer's native address to 32 bits in the interpreter (var_handle.cc casts the address through uint32_t), so the canonical VarHandle-over-NewDirectByteBuffer idiom faults on any real heap address; and ART's Unsafe (Object, long) volatile accessors are heap-field-only — a null base goes through a 32-bit MemberOffset and faults — so the OpenJDK null-base absolute-address idiom does not exist either. The formulation that works, and the one the Java guest ships: Unsafe absolute plain loads/stores plus explicit loadFence/storeFence (documented in libcore as the C11 atomic_thread_fence equivalents), bound once as MethodHandles (Unsafe is absent from the SDK stubs) and invoked through invokeExact so the per-record path stays free of boxing and reflection. When ART fixes the VarHandle truncation, the fence formulation can be swapped for acquire/release views (API 33+); the fence formulation itself only needs MethodHandles, API 26+. Either way the tier is the same as desktop Go and C#: direct reads on the data path, functions only for waiting and for commands. Validation runs headless in the emulator (tools/android/run-emulator.py): SDK, NDK, emulator, JDK, and Gradle all come from nix (androidenv, license accepted declaratively), one suite per guest tier — the Rust guest and the JVM guest (Java over the ring), both presenting through Compose since the roster ratification — with verdicts read from logcat (stdout goes nowhere in an app process; android_logger + log-panics route Rust output there). The visual record is the recording pipeline under `KAYA_RECORD=1`, which samples a still at every step: the old per-leg screencap raced app exit and photographed the launcher's wallpaper 48 times out of 52. Python and Go guests are deferred to the packaging milestone: interpreted and compiled guests on Android need binding bootstrap (briefcase, gomobile), which is its own subject. |

Raw Win32 common controls have no layout system at all (`WM_SIZE` and
manual pixel placement). That is an additional argument for WinUI, because
the layout strategy below assumes each backend has a real native layout
engine.

## Core object model

- The core owns a retained tree of widget records. Each record owns its
  native handle (`GtkWidget *`, a WinUI element; on the interpreter
  backends the native node lives interpreter-side and the record is its
  authority).
- Widgets are identified by slotmap-style generational ids (slot index plus
  generation), never by pointers. Generations exist to catch the ABA
  problem: a stale id whose slot was reused must be detectably dead rather
  than wrongly alive. They are not a leak-prevention mechanism; leaks are
  prevented by removal bookkeeping. Ids cross FFI easily, and foreign
  languages will hold stale handles, so with generational ids a stale
  handle is a catchable error instead of use-after-free undefined behavior
  in someone's runtime. Multi-language bindings are the strongest argument
  for generational ids. (As shipped, the generation half never became
  necessary: ids are guest-allocated monotone u64 counters, never
  reused, so ABA cannot arise and a stale id is simply absent from the
  registry — the same catchable-error property by a cheaper route. The
  generational scheme returns only if id reuse ever does.)
- Removing a widget must release its native handle and cascade to
  descendants, and this has to be reconciled with the fact that native
  toolkits destroy the children of a destroyed parent on their own. This
  bookkeeping, not the choice of arena, is where leak and double-free bugs
  live.
- All native-widget manipulation happens on the platform main thread, which
  the core owns. In Rust this is enforced at compile time with `!Send`
  handle types internally.

## API layers

The only true boundary is the ring protocol, and everything crossing it is
data. The C ABI is not the interface; it is how foreign languages reach the
rings. The published, stable contracts are the protocol itself and the
command vocabularies. Versioning follows Wayland's model of per-vocabulary
version negotiation: each vocabulary (widget set, layout, transforms, IME
contract, and so on) advertises a version, bindings bind at the minimum
they support, opcodes are additive-only and never repurposed, and an
unknown opcode fails at submission with an error record rather than a
silent no-op. (Negotiation is the at-release plan; pre-release, churn
is free and the shipped mechanism is simpler: everything regenerates
in lockstep from spec.rs, `kaya_spec_hash` asserts the lockstep at
attach, pin tables freeze the wire constants, opcodes are already
additive-only, and the one capability that exists — aux windows —
rides a `kaya_capabilities` bit, the seed of the eventual handshake.)

The boundary is two-tier, on io_uring's model. Functions are the portable
floor: any language calls them and never thinks about memory ordering.
Languages that can read shared memory safely (Go, JVM, C#, OCaml, Haskell) may instead consume the
occurrence ring directly: a setup call hands out the layout once (data
pointer, capacity, head and tail pointers, the io_sqring_offsets pattern),
the data path is lock-free loads and stores in the guest language, and a
blocking function covers only the empty-ring case, like io_uring_enter.
This tier exists because per-call FFI cost is not uniform: a C call is
nanoseconds from Python's perspective, but cgo is expensive enough that Go
libraries for io_uring reimplement the ring protocol rather than wrap
liburing. The ring control layout (head, tail, capacity, record header) is
therefore frozen ABI, small and io_uring-precedented; record vocabularies
stay versioned as before. Commands travel through functions in both tiers,
since a transaction commits as one call and the boundary cost never
multiplies per record.

Design principle: the public surface is the performance ceiling. No binding
should ever need to bypass the public API to build something faster. The
API is allowed to be verbose or awkward, because language bindings can
paper over ergonomics; they must never have to paper over performance. It
follows that the surface must be mechanism (a substrate frameworks compile
onto) rather than policy (a framework worldview that bindings would route
around).

### Internal widget core (not exposed over C)

The retained tree of generational-id widget records and its imperative
mutation layer are internal Rust. Writing to a bound signal is a property
set whose target was declared up front, so signals subsume public property
sets, and `When`, `For`, and instantiate subsume public structural edits.
A public retained C API would therefore be a second, redundant way to do
everything. Keeping it internal also means the mutation-sequencing
invariants (preserving focus across reorders, detaching before reattaching)
stay private code paths driven only by our own operators, and the surface
that has to be hardened shrinks from "any command sequence any binding
might emit" to "what our operators emit". The in-process Rust crate may
build typed layers against crate-internal APIs. Platform-specific escape
hatches ("hand me the raw `NSView`") are a native extension mechanism on
the main thread, outside the protocol. Exposing a retained C API later
would be a compatible addition, while retracting one is impossible, so it
starts closed.

### The reactive surface (the public API)

Signals, bindings, structural operators, templates, and one-shot commands
(`focus()`, `clear()`, instantiate and dispose of root
instances), all as protocol records.

**Signal graph.** Signals live in the core. The guest pays one ring record
per write; propagation runs at Rust speed on the fast side. This is what
fixes the cost structure for dynamic languages: there is no guest-side
dependency bookkeeping at all.

**Property bindings** connect a signal to a widget property.

**Structural operators.** `When` mounts and unmounts a template instance
from a boolean signal; `For` drives a container's children from a keyed
collection signal. `When` controls existence (instances are created and
destroyed, state included), while the `hidden` property controls space.
The name is `When` rather than `Show` or `If` for two reasons: "Show"
collides conceptually with `hidden` (Vue ships both `v-if` and `v-show`,
and which to use is a perennial question), and lowercase `if` cannot be
written in snake_case bindings, which breaks the rule that tutorials should
translate line for line between languages. `When` is the prop name Solid
uses and is idiomatic in every casing convention.

`For` contains the irreducible kernel of diffing: keyed reconciliation
scoped to collections, written once in the core, which is also where the
mutation-sequencing knowledge lives. Solid's operator set is evidence that
this pair is sufficient. Fine-grained reactivity never eliminated diffing;
it confined diffing to the one place where structure follows data.

Collections come in two flavors. Inline: the full keyed list is the signal
value, and `For` instantiates every child. Virtual: the signal value is a
manifest (total count plus key schema, which is also what answers
accessibility aggregate queries), and row data lives in the row window.
The native virtualized widget pulls row N; the core stamps the row template
and binds its slots to row-scoped signals backed by the window's data for
that key; the demand slot determines which rows are materialized. Platform
cell recycling maps to rebinding an existing template instance to a
different row's signals, an identity switch with no re-instantiation.

**Windows are a scene layer, not a widget kind.** A window has no parent
layout (the OS and the user position it), its lifecycle differs in kind
(close is a request — an occurrence with a fail-safe default, per the
decision vocabulary), and three of the four backends refuse the
identification at the type level (NSWindow is not an NSView, WinUI's
Window is not a UIElement, and on mobile the surface is the OS's to give,
as the Android attach shape demonstrates). GTK and Qt unified window and
widget and it fits only them; Flutter assumed one implicit surface and
spent years retrofitting desktop multi-window; SwiftUI's scene layer
(WindowGroup above View) is the modern answer and the one kaya adopts:
windows get their own id space and their own small vocabulary —
create_window, mount targets, SetTitle/Present/Close commands,
CloseRequested occurrences — designed in full when multi-window
arrives (it also carries dialogs and modality). Until then the core
provides one implicit window, reachable as mount target 0: a default,
never an assumption. Window-scoped properties (title, size) never become
widget properties in the interim.

`When` is implemented as the degenerate `For` over a collection of zero or
one items. The operator set is a complete basis: a conditional and a map
over structure. Additions expected later under the escalation policy:
`Portal` (a subtree rendered as a platform overlay or popup, which menus
and tooltips will probably force during the first backend) and `Switch` as
sugar over chained `When`s.

**Templates are inert and authored by functions.** The sole authoring model
is a component function: it takes slot proxies as parameters, returns a
node description, and runs once, at record time, not per state change.
This is Solid's model. `When` and `For` take these functions; a reusable
component is a function bound to a name; a standalone "template object"
exists only as the internal recorded artifact and the serialized form. The
slot schema is the function signature: parameter names and types, validated
at record time. A declared schema also lets the row window store rows in a
fixed layout in the arena rather than in generic maps. Nodes may carry a
ref marker, in which case instantiation reports a per-instance handle for
one-shot commands. There are no widget mirror reads: widget-owned state
(an entry's text) reaches the app as occurrences it folds into its own
model, so the model stays the single source and nothing eventual sits on
a read path.

There is one trap: closures invite the Flutter intuition that the function
re-runs on every state change. As a guardrail, the recorder flags any
model read (a collection iterated, a draft consulted) inside a recording
scope with an error telling the author to bind a signal or take a slot as
a parameter.

The encoding at the C ABI is a builder API (`begin_node`, `set_prop`,
`bind_slot`, `end_node`). Templates are small and built rarely, so the
encoding optimizes for binding simplicity. The builder records into the
canonical serialized form, and submitting a prebuilt buffer is equally
legal; that is the path server-driven UI and tooling use. (As shipped,
the prebuilt-buffer path became the only path: every binding's
generated layer 1 writes the canonical records directly and the
builder functions were never needed — the C floor guests spell the
records out by hand, which is the floor's documentation role.) Node properties
are constants or slot references. Templates nest, so `When`/`For` branches
can be anonymous fragments.

**Bound properties are constants or signal references, nothing else.**
Display values such as strings and colors are derived app-side in the guest
language, for two reasons. The app is already awake when it mutates its own
state, so deriving there adds no round trip. And localization and
pluralization have to live in the guest's i18n tooling regardless. All
state at rest is core-owned signals; the guest is the transition function;
bare guest values exist only in flight between being computed and being
written.

A reserved escalation path exists for the one real customer: bindings whose
source is fast-side state (a label showing a slider's live percentage,
parallax, a character counter against an uncontrolled field). It is a
closed, non-composable set of binding transforms: `linear` (a·x+b),
`select`, and `format`, admitted individually when a real artifact
demonstrates the need. They are flat descriptors with no nesting, so there
is no grammar and nothing that can grow into a language, which was the fate
of XSLT, JSP EL, and Angular expressions. v1 ships none of them; identity
bindings only. Server-driven UI and visual tooling are the one future force
that would legitimately reopen core-side expressions, since there the "app"
is a network away or absent, and every industrial server-driven UI system
has grown an expression system. Per-vocabulary versioning makes that an
additive, consumer-scoped decision for later.

**Core-to-core bindings.** Signals sourced from core state (scroll offset
driving a transform, hover driving a highlight) propagate entirely on the
fast side and keep updating at full rate during an app stall.

### Guest frameworks

Guest frameworks compile onto the reactive surface rather than around it.
A Svelte-style compiler binds a signal per dynamic property at build time
and emits signal writes; a Solid-style runtime does the same at runtime;
Xilem-style typed Rust views (`build`/`rebuild`, `FnMut(&mut State)`
handlers) sit on crate-internal APIs. None of them needs its own
reconciler. Whole-tree diffing (React-style UI as a function of state) can
be built as an optional library on top of templates and signals, but it is
not the core's declarative primitive.

Python's sugar is JAX-style tracing: `for t in todos:` traces to `For` via
`__iter__`, and comparisons overload into binding-maintained derived
signals. `if` on a signal raises an error pointing to `kaya.when`, because
Python cannot overload statement branching; this is the same wall that gave
JAX `lax.cond` and pandas its "truth value is ambiguous" error.

Per-language sugar is thin and idiomatic per binding. Hiding the core API's
verbosity is the binding's job.

## Binding conventions

**Window attributes ride the window construct.** Every binding has
one construct for a window's attributes — a prop chain (`tx.window(0)
.title(...)`), a named-argument call (`tx.Window(title: ...)`), a
labeled function, a config list, or a scope, per the language's idiom
— and the PRIMARY window's construct accepts exactly the
created-window construct's attribute set (title, width/height,
veto_close, panes, sections_presentation, dirty, inset, the
close handlers, and the history handlers on_undone/on_redone — the
undo ledger is per-window, so its observers are window attributes like
any other).
The one
asymmetry left is semantic: the primary has no creation or
destruction moment, because the process owns it. No window attribute
lives as a loose function outside the construct — there are no
shortcuts (`window_title` retired 2026-07-22; ratified — and
re-violated once: the undo fan-out shipped app-global
`OnUndone(window, fn)` in Go/Java/Haskell by transcribing Rust's
Messages shape, caught 2026-08-04 and respelled; check-sugar-surface
now sweeps window handlers so the third arrival of this pattern goes
red instead of shipping). Rust's `Messages::on_*(WindowId, ...)`
remains the sanctioned Rust form, and the C floor registers nothing
by design — it matches on the occurrence record's head. A
props-only primary construct is legal and mounts nothing — the
sections shape, where the switcher IS the window content. Window-owned
child declarations follow the same ownership: sections and the command
catalog begin from that window construct, never from app-global state
or API.

**The sugar tier speaks each language's current idiom** (audited
2026-08-24, all eight, maintainer-ratified; the ninth joined 2026-09-01
on the same rule): a For's template trace is
a LOOP where the language loops — Rust's `for row in rows(tx)`,
Python's `for item in coll.columns(...)`, JS's `for (const row of
coll)` (the iterator protocol, so a `break` reaches the tracer through
`return()` and the transaction exit refuses the half-authored
blueprint by name), Go's range-over-func
(`for row := range rows.All()`, go >= 1.23), Java's enhanced-for over
a one-shot Iterable (which also freed locals from effectively-final
capture) — and a CLOSURE where the platform's own DSL is one (Swift's
trailing closures beside SwiftUI's ForEach, C#'s lambdas, OCaml's
combinators, Haskell's do-blocks). One name spans both zones wherever
the language can dispatch it (C#/Java/Swift overloads, Rust/Haskell
types, Go/OCaml paired names). A handler registers where the
binding's own click does: at the declaration in the keyword / labelled
/ chained family (Python, OCaml, Go, Rust), on the app in the registry
family (C#, Java, Swift, Haskell) — the handle names the creator either
way. The body runs ONCE to trace the template in every spelling; the
loop is the fiction that reads as the intent.

**The wire stops at the binding boundary** (ruled 2026-09-16, after
the idiom survey). A guest never names a wire constructor or constant:
the sugar types the value — a typed signal and a typed key, an enum for
every closed vocabulary (alert choice, file mode, notification outcome,
sections presentation, appearance, role, symbol), a boolean where the
wire carries the string "true", a range where it carries two offsets —
and the encoding is the binding's business alone. The survey measured
the breach before the rule: 51 of 54 Haskell and 50 of 52 OCaml guests
spelled `VStr`/`Str "…"`, and the C#, Java and Python dialog scenes
compared the wire's integers by their KayaWire names.
`tools/check-sugar-surface.py`'s wire-tag clause holds it in all nine,
the C floor out of its walk by design (the floor IS the wire) and a
check or bench that packs the wire on purpose exempt by name.

**The Haskell surface is Text, keyed by a literal, with one exception
stated** (the redo of 2026-09-17, after the idiom pass's first Haskell arm
shipped 193 ascriptions): every attribute that takes a string has a
monomorphic constructor and a `Bound` twin for a signal (`A11yId "x"`,
`A11yIdBound sig`) so a literal infers under OverloadedStrings; `Signal v`
is phantom-typed with monomorphic creators; every key slot takes `Key`, a
type a string or integer literal already is (`IsString`, `Num`), so
`insertRecord notes "a" note` and `remove coll 3` carry no ascription and
the wire constructor stops inside Kaya.Core. The exception:
`notificationResult`, the ring's own decision function, keeps the wire's
outcome word because the checks drive it with wire constants and
check-sugar-surface reads that exact signature; nothing a guest calls does.

**A body receives its container and returns its value** (ruled
2026-09-17, after the review of the idiom pass). A live-zone constructor
that takes a body — a window, a scope, a pushed entry, a section, a column,
a row, a grid, a scroll, a `when` — returns what its body returns, and the
body receives its container's handle as a parameter; the template zone is
out, since a For's body is traced once and a stamped copy hands out no
live handle. The spelling follows the family: where props are arguments
before the body (JS, Swift, C#) the constructor returns the body's value
directly; where props are chained after the body (Rust, Java) the ref
carries the value — `.value()`, `.id()`, `.into_parts()`, the `MenuRef`
shape. Python's `with` block, Go's captured variables, and the child LIST
that OCaml's and Haskell's containers take (children are built as values
before the container takes them) never had the problem and change nothing;
OCaml's one body-discarding constructor, the live `when_`, answers the pair
of its body's value and its child position.
Before the ruling one design decision — the constructor returned its own
handle and discarded the body's — had six spellings of the same smuggle in
the guests: JS `let x!: T`, Swift implicitly unwrapped optionals, Java
holder classes, C# `notes!`, Rust `Option` plus `expect`, OCaml `ref None`.

**A stamped handler receives its row** (ruled 2026-09-17). A handler
registered on a template node is about ONE stamped copy, and in the two
bindings whose language can INTERCEPT ASSIGNMENT — JavaScript through a
Proxy, Python through `__setattr__` — it receives that copy as a ROW
HANDLE rather than as the copy's keys: `todo.done = checked` IS
`todos.patch(key, done=checked)`, byte for byte; fields read the model's
copy rather than a snapshot; `key`, `path`, `exists`, `remove()`,
`update()`, `patch()` and the four moves sit beside them; and a scalar
collection's row carries `value`, whose assignment is the update. A
MISSPELLED FIELD IS REFUSED BY NAME, with the record's own fields in the
sentence — which is why the interception and not a per-field accessor,
since an accessor would grow a plain attribute, patch nothing, and leave
every scene green. The handle narrows a sum (`row instanceof Todo`,
`isinstance(row, Todo)`), and one that has left its collection reads
nothing, says `exists` false and matches no variant. Its owner is the
innermost For open at the handler's REGISTRATION, or the For a context
catalog was attached inside. THE CARVE-OUT, stated where the rule is:
the other seven receive the copy's keys and spell the patch by name,
because Rust, Go, C#, Java, Swift, OCaml and Haskell have no hook to
make a field assignment travel — a handle handing out plain fields there
would be a silent no-op, which is worse than a key.
`tools/check-sugar-surface.py`'s row-handle clause holds the two that do,
at the one line where the write leaves through the collection's own
`patch`.

**The Python binding is typed** (2026-09-17, the R3 ruling's Python
third). Every public name in `kaya` carries a hint, the package ships
`py.typed`, and tools/py-typecheck.py runs pyright over the binding and
every guest — the checker a Python guest never otherwise met, since
`kaya.button("Add", on_clik=...)` used to be found by a lane, minutes in.
The element inside `for todo in todos:` is typed as the RECORD, the way
an ORM types its proxies: `todo.done` is a `bool` to the checker while
the runtime object stays the tracer, so a misspelled field is refused by
name and no guest writes an ascription — the noise census over the
guests is zero casts, zero ignores, zero ascriptions, held there by the
rule that a guest which cannot type-check has a wrong hint in the
binding, never a missing cast. The props that take a bound field take
the field's value type beside a Signal, a FieldRef or an element
(`TextSource`, `FlagSource`, `NumberSource`), which costs one honesty
stated here: a LIVE `kaya.label(bind="x")` type-checks and raises at run
time, since the same word is the template zone's row-bound value. Two
limits the language sets: a sum collection's element is `Any`, because
`Note | Todo` in a value position is a `types.UnionType` that carries no
member types; and the binding checks at `standard`, since strict asks
for `Any` on the very parameters its isinstance walls exist to refuse.
What the checker cannot see is exempted by file, rule and COUNT in the
gate, never by a rule turned off.

**The Java tier compiles at level 21** (2026-09-17, the R3 ruling's Java
third, after the maintainer asked for Android's feasibility first). Every
javac in the repo states `--release 21` and tools/check-pins.py refuses
one that does not, since a bare javac compiles at whatever the JDK on
PATH defaults to — the Go pin's fiction with nothing to read back. The
four lanes that run Java each pin their JDK by version (the flake, a
Temurin tarball by sha256 in the linux image, a version-keyed install on
the Windows VM, the ten gradle modules), and the five android/ modules
compile against API 36 because pattern matching for switch needs
`java.lang.runtime.SwitchBootstraps` on the compile classpath, which
android-35's jar lacks; D8 desugars the switch, so the APKs still run on
the API-35 image. What the level buys is the compiler doing the
language's own checking: a sum's variants are a sealed hierarchy
eliminated by an exhaustive `switch` with record patterns, so a variant
added and not handled fails at the elimination site, and the chain that
had no final else is gone. Two measured limits: an ENUM switch with
`case null` throws on ART where a TYPE switch with one is fine, so a
nullable enum keeps its if-chain (docs/traps.md); and virtual threads
are not taken — ART has none at any compileSdk, and a guest is one source
for four lanes.

**The Swift binding is a package target in Swift 6 language mode**
(2026-09-18, the R3 ruling's Swift third, taken after the mode was
measured first). `Package.swift` at the root builds bindings/swift as the
`Kaya` module with the C API behind a system-library target (`internal
import CKaya`), so a `public` signature that names a C type is refused by
the compiler and the wire boundary stops being a convention; 371 of the
binding's 1,998 declarations are public, each because a guest calls it or
the sugar census names it as surface, and the one public wire name is
`KayaValue`. Strict concurrency is TRUE there with four `nonisolated(unsafe)`
waivers, each in the ledger tools/check-pins.py holds. THE SWIFT 6 GUEST
ENTRY IS `KayaApp.run { app in ... }`: construction, guest state and handlers
belong to KayaAppActor on the app thread. Its SerialExecutor queues Swift
jobs and wakes the same blocking occurrence loop that drains posted work.
The old instance `app.run()` is unavailable in Swift 6 and names this entry
in its diagnostic; it remains for Swift 5 clients. A top-level-code variable
cannot be assigned a custom global actor, so keeping those variables outside
the entry is not a migration (docs/traps.md). The queue owner alone has an
audited `@unchecked Sendable` conformance, with all queue state under its lock.
The interpreter remains in Swift 5, its migration separate; an executor in
the guest module does not resolve its 418 measured diagnostics. Async-dialog
APIs follow the separately approved explicit-transaction ruling below. See
docs/measurements/swift-executor-2026-09-18.md for proof and validation status.

**Async dialogs use explicit transaction scopes** (ruled 2026-09-19,
docs/async-dialogs-plan.md R1, completed 2026-09-21). Swift, C#, Java
and Rust continuations resume on the app thread with no transaction open.
Build/build/apply is the atomic scope: return commits, a throw through its
synchronous body rolls back, and a later failure cannot undo a completed scope.
The async reporter reports the failure without claiming it rolled back a
transaction. Java completes futures in raw app-thread jobs outside result
dispatch, since completing inside a transaction runs thenAccept inside it too.
JS retains its ruled implicit continuation transaction and its documented
limit: writes before a continuation throws stand. Synchronous callback abort
semantics remain unchanged in all nine. Python, Haskell, OCaml and Go retain the
approved callback-only runtime carve-out (Go ruled 2026-09-21: no `await`, and a
channel form would resume off the app thread and come back through Post, the
callback in disguise; docs/async-dialogs-plan.md §3). OCaml and Haskell layer the
continuation monad over that callback as spelling (`'a ask` with `let*`, and `Ask`
with `runAsk`/`build`; ruled 2026-09-21, same section). All nine verdicts and the shared
failure sentence live in the plan and its C# feasibility measurement.
The ownership rule was clarified 2026-09-20: Kaya reports errors escaping async
work handed to it, not arbitrary tasks or future chains created by the guest.
Swift's app.task owns that async throwing body on KayaAppActor, with no ambient
transaction. A raw Swift Task stores its error for its caller to observe;
the serial executor's thread affinity does not make it an error reporter.
Java's app.observe(finalStage) owns reporting for the stage handed to it, not
the dialog future's later branches. It queues a remaining failure onto the app
thread without a transaction; guest recovery belongs before observe. Unlike
app.post, it neither schedules guest work nor supplies a transaction.

Rust's transaction API is scope-only (approved 2026-09-20): apply owns the Tx
and lends it to a synchronous callback; begin is private. Its borrow cannot
escape into the suspended outer task, while owned results can. This does not
ban manually polling a nested future inside that callback. The occurrence loop
refuses entry while a transaction is open, before running posted work or reading
an occurrence. The compiler probes and reentry tests are recorded in
docs/measurements/async-dialogs-rust-2026-09-20.md. Its scoped task owner borrows
AppCtx and drives local futures through tasks.next or tasks.next_occurrence.
The compiler prevents that owner from outliving or moving the borrowed context;
AppCtx remains Send outside the scope. Tasks resume without a transaction, on
the thread driving the scope. A task returning Result<(), E> reports its error,
and an escaping panic is caught per task; sibling tasks survive. Shutdown drops
suspended tasks and their reply registrations. Dropping a future does not cancel
the native dialog or release its live slot before the result. Callback requests
and future requests share those slots. JS checks overlap before constructing a
promise and journals its dialog registrations alongside synchronous rollback.

**One id space for widgets and template nodes.** Every binding mints
live widget ids and template node ids from ONE monotone counter per app
— signals, collections, alerts/dialogs and menu items keep their own —
so no number ever names both a widget and a node; the teeth are
scene.rs's two "already exists" walls (`kaya: widget id … already
exists`, `kaya: template node id … already exists`), which a binding's
own allocator can then never trip. The C floor has no allocator and
hand-authors both runs, where those walls do NOT bite — scene.rs keeps
`widgets` and `template_nodes` as separate maps — so `tools/check-c-ids.py`
is its teeth instead.

**An empty accessible name is refused, not applied** (ruled 2026-08-27).
`a11y_label("")` dies at the root in every binding — an accessible name
that says nothing is not a declaration, and leaving the prop off is how
a guest asks the platform to derive the name from the control's own
content. CLEARING a label already set is a different act with no
spelling today; if it is ever wanted it gets its own explicit one rather
than riding on the empty string (docs/deferred.md a11y-empty-label,
where the four backends' four answers to `""` are recorded).

**The C floor's transaction buffer is caller-sized, and the packers refuse
past it** (ruled 2026-08-26). `KayaTx` is `{uint8_t *buf; size_t len; size_t
cap;}` — a Go slice header, third field included — and the caller owns,
sizes and frees the storage, per the ABI's universal `(ptr, len)` contract.
There is no owning or growing constructor: a caller who wants a bigger
record allocates a bigger buffer. What the cap buys is that overflow is a
LOUD REFUSAL rather than undefined behaviour. Every `kaya_wire_*` packer
checks the remaining space before it writes and writes nothing at all when
the value does not fit; past cap, `len` goes on counting what the whole
transaction WOULD take, exactly as `snprintf`'s return does, and
`kaya_wire_end` says so once, on stderr, for the first record that did not
fit. That is what makes grow-and-retry the caller's to do:

```c
size_t cap = 4096;
uint8_t *buf = malloc(cap);
KayaTx tx = {buf, 0, cap};
build(&tx);
if (!kaya_tx_ok(&tx)) {          /* tx.len is what it would have taken */
    cap = tx.len;
    buf = realloc(buf, cap);
    KayaTx grown = {buf, 0, cap};
    build(&grown);
    tx = grown;
}
kaya_submit(tx.buf, tx.len);
free(buf);
```

`kaya_submit` is unchanged and read-only: submit only a transaction
`kaya_tx_ok()` accepts. The seven sugar bindings encode into a growable
buffer of their own language's making (Python joins bytes, Go appends to a
slice, Java's `Enc` doubles, Swift a `Data`, and so on), so the semantics is
uniform — a record too big for the buffer is an error and never a silent
truncation — while only C makes the caller do the growing, which is the C
tier being the deliberately explicit floor. `tools/check-c-bounds.py` holds
it, against the pre-cap header itself.

**Line separators.** Guest-visible text uses LF (`\n`) as its line
separator on every platform — occurrence payloads, harness reads, and
scene output strings are compared byte-for-byte across all languages,
so a backend's private convention must never escape. WinUI's TextBox
stores every break as a bare CR (its Rich Edit heritage); GTK's views
store pasted CR/CRLF verbatim; SwiftUI and Compose own their model
text outright. Each backend therefore normalizes at its natural
boundary: WinUI and GTK wherever widget text escapes toward the guest,
SwiftUI and Compose wherever text is written into the model. The
steps grammar's `\r` escape exists to prove this — the textarea scene
drives CR-bearing text through the user path and asserts LF comes
back, on every platform.

**String comparison.** String observations compare Unicode scalar
sequences — implemented as code-unit equality in each comparator's
native encoding, with both operands of any one comparison always in
the same encoding. The wire is well-formed UTF-8, so every
implementation computes the same predicate. No normalization, no
canonical equivalence, no locale collation, anywhere: Swift is the
one language whose default `==` adds canonical equivalence, so its
interpreter compares `utf8` views (kayaBytesEqual). Ill-formed
platform text (a lone surrogate in a UTF-16 language) cannot reach a
comparison — the FFI boundary repairs it before it exists to kaya.

**Stated platform divergences.** Uniform semantics is the invariant, so
the places where a platform genuinely cannot draw what the others draw
are recorded here, once, rather than re-discovered per binding or left
in a backend comment nobody reads. NONE of them changes what a program
means or what it emits: the prop applies everywhere, reads back
everywhere, and diverges only in what the host puts on screen. Each
names the date it was ratified and the brief that argued it, because a
divergence with no provenance reads as a bug the next person tries to
fix.

- **The dirty marker draws no chrome on the phones (ratified
  2026-08-06; docs/dirty-plan.md D4).** `dirty` applies on all five
  backends and `expect_dirty` reads it back on all five, but iOS and
  Compose lower it to nothing, because a phone window has no chrome to
  carry it — where macOS has `isDocumentEdited` and the close button's
  dot, WinUI the leading `*` in the rendered caption, and GTK a bullet
  beside the header bar's title, a phone has no title bar at all. The
  platforms' own unsaved-work affordance there is a FLOW, the dismiss
  or back confirmation, which kaya already spells with `veto_close`
  and the navigation vocabulary. Synthesizing a marker the platform
  never shows is the rejected alternative: it fails the carve-out test
  in reverse, expressing what no native app expresses.
- **A phone's last document closes to the window's own root (ratified
  2026-10-28; docs/doctabs-plan.md Q2).** A desktop window left with no
  documents closes, and the process ends when no window holds any; a phone
  cannot close its one window, so it shows the window's own mounted root,
  the empty state. `document_closed` is reported the same everywhere; only
  what remains on screen differs, and neither phone has a move into a new
  window, since neither has windows.
- **~~A Linux sidebar's section rows are text-only (ratified
  2026-08-17)~~ — lifted 2026-09-07, when its premise fell.** Accepted by the
  maintainer the same day, from the S2 review page. The
  carve-out rested on `GtkStackSidebar` owning its rows (it binds only the
  page title and ignores `icon-name`) and on kaya not building rows inside
  a component that owns them. The section badge (docs/tasks-s2-plan.md T2)
  needed a row kaya could draw on, and grafting onto the component's rows
  broke them (docs/traps.md), so GTK's sidebar is kaya's own `GtkListBox`
  now: each row draws the section's symbol, title and count like every
  other backend, bound both ways to the stack. The bar presentation is
  still `GtkStackSwitcher`, which draws icon OR title, never both.
- **An app that declares an identity is a Dock app on macOS (ratified
  2026-08-18; docs/app-identity-plan.md ruling 2).** `set_app_identity`
  applies everywhere and every platform shows the mark, but macOS is the
  one platform where SHOWING it changes what kind of process the app
  is. kaya's test runs pick the `accessory` activation policy on
  purpose — no Dock tile, no menu bar, no taking the keyboard from
  whoever is using the machine, which is what lets five lanes run at
  once — and an accessory app has no Dock tile to put an icon in. That
  is measured rather than reasoned: the setter succeeded, the icon read
  back at 512x512, and the Dock did not change by one pixel. So the
  policy follows the DECLARATION: an app that declares an identity is
  `regular`, an app that declares none keeps the accessory default, and
  every lane leg but the identity scene's is unaffected. The identity
  scene's macOS legs accept a Dock tile for the seconds they run.
  THE POLICY IS RAISED LATE AND THAT IS ENOUGH (measured 2026-08-18):
  the identity arrives while the app is building its first screen, long
  after `applicationWillFinishLaunching` has set `accessory`, and the
  tile still goes up. Raising it does NOT take the front — nothing
  calls `NSApplication.activate` — so eight identity legs put eight
  tiles in the Dock and steal nobody's keyboard, which is what lets the
  scene run beside everything else. The tile is UNMASKED on macOS, a
  hard-edged square beside rounded system icons, and MASKED on iOS,
  rounded by SpringBoard: one declaration, each platform's own
  convention, and the square is the declared blob owning its own shape
  rather than a defect.
- **The identity NAME reaches less on macOS than elsewhere (ratified
  2026-08-18; docs/app-identity-plan.md I9).** The declared name feeds
  the menu-bar title on macOS and the caption of any window that
  declared no title of its own, and nothing further: no route measured
  moves the Cmd-Tab label or the Dock tile's spoken title, so a
  declared identity can leave the menu bar reading "Aurora Notes" while
  Cmd-Tab still reads the launcher binary's name. Filling a blank
  caption is not overriding one — a window with a title of its own
  keeps it, on every backend, which is why the identity scene's two
  `expect_title` lines are the same two lines everywhere. The richer
  route — injecting `CFBundleName` into the synthesized info
  dictionary, which does move both — has to run before the first touch of
  `NSApplication.shared`, which is before kaya's wire is open, so an
  identity arriving in the build closure is already too late for it.
  That is what a `.app` bundle is for, and it is packaging's to fix,
  not the runtime record's. Elsewhere the name is whole: it is the
  window caption, the taskbar tooltip and the alt-tab label on Windows
  (one string, which kaya already owns through its single caption
  writer), the `app_id` a Linux desktop matches a `.desktop` file by,
  and `android:label` / `CFBundleDisplayName` in the two phones'
  packages.
- **On Linux the identity has two surfaces, and only one of them
  carries a version note (ratified 2026-08-18;
  docs/app-identity-plan.md ruling 5).** A RUNNING app's mark reaches
  an X11 window's `_NET_WM_ICON` today and nothing on Wayland until
  GTK 4.20 plus `xdg-toplevel-icon-v1`; an INSTALLED app's mark comes
  from a `.desktop` file plus the hicolor install, on both protocols,
  and that is the primary route with no version condition attached.
  This is a version note, not a carve-out: the code is ONE path — the
  lowering hands decoded textures to `gdk_toplevel_set_icon_list`, and
  GTK 4.20 lowers that same list into `xdg_toplevel_icon_v1.add_buffer`
  — so what is missing is a protocol on one lane image, not a
  behaviour. The gap is held open by a leg rather than by a stub
  (docs/deferred.md), and it goes red when the platform moves.
- **On Android the mark and the name are the INSTALLED PACKAGE's
  (ratified 2026-08-18; docs/app-identity-plan.md I6, ruling 3).**
  `android:icon` and `android:label`, compiled from the declared asset
  by the APK build — and a running kaya app has no route to either. The
  one runtime route to a picture, `ActivityManager.TaskDescription`, is
  refused: its bytes path is deprecated at API 28, its non-deprecated
  replacement takes a drawable resource id stock Launcher3 ignores, and
  it would give Android a FEATURE the other four platforms have not
  rather than a different spelling of a shared one. The identity
  scene's `expect_app_icon` reads the packaged icon back through the
  system's PackageManager, and requires the wire declaration to have
  arrived and to match it — so the read cannot pass on the packaging
  alone, which is in the APK whether any guest declared anything or
  not.
- **On iOS the identity is the BUNDLE's, and the name has no window
  reader at all (ratified 2026-08-18; docs/app-identity-plan.md I8).**
  iOS has no runtime call that takes picture bytes — the whole SDK
  surface is `supportsAlternateIcons`, `setAlternateIconName` and
  `alternateIconName`, typed BOOL and NSString — so both halves are
  packaging: the icon copied into the bundle and `CFBundleDisplayName`.
  That is a fact about the platform rather than a schedule; nothing is
  waiting to be built. And iOS has no auxiliary windows, so the
  window-caption reader the other platforms use for the NAME does not
  exist there: the phone's reader of the name is its package's own
  label. The shared scene is not touched for it — the one step that
  reads a caption off an auxiliary window is DROPPED by the runner,
  which prints what it declined (invariant 6).

A cross-language style guide is a versioned deliverable due before v1. The
rules that keep bindings mutually recognizable have to be written down
somewhere; Wayland ships protocol conventions for the same reason. Settled
rules so far:

- **Only the user's act emits; a property write is configuration.**
  Interactive widgets are uncontrolled: the widget owns its state and
  reports each USER change as an occurrence. A programmatic property
  write (a const set at build, a signal write fanning out later)
  moves the control but never echoes an occurrence, on every backend
  — without that rule, a handler that writes back a different value
  than it received ping-pongs through the native change event
  forever, and only on the platforms whose toolkits raise the event
  for programmatic writes (GTK, WinUI — both carry an apply-side
  quiet guard for exactly this). COMMANDS are the deliberate
  exception: a command acts like the user (clear empties the field
  through the entry's own text_changed("") path — the entry scene's
  second-add round depends on that echo), so it emits on every
  platform. The harness stage's direct writes are the user path by
  definition. The gallery scene's quarter button is the standing
  negative test: a programmatic write with the assertion that the
  fold did NOT run (ratified 2026-07-22).

- **A slider says where the thumb IS and, once, where it SETTLED.**
  `value_changed` carries every movement of a gesture; `value_committed`
  carries the value once when the gesture ends — the thumb released, or a
  key moved it — and only when it differs from the last committed one, so
  a scrub previews live and the model and the undo stack take one write
  (docs/slider-plan.md S2). The thumb rests on `min + k * step` when a
  `step` is declared (0 is continuous) and ticks are drawn every
  `tick_spacing` value units (0 is none), two independent numbers because
  which values exist and which positions are drawn are independent facts;
  each divides the range evenly and the spacing is a multiple of the step,
  checked at the root on the complete declaration (S1, S5). Where a
  platform cannot quantize a drag the arm snaps in its commit path; where
  it draws no ticks kaya draws them in the platform's own look.

- Construction-prop spellings, ratified per language family after a
  survey of each ecosystem's dominant GUI idiom (2026-07-20; grow and
  spacing are the first two props riding them):
  **chains** where the ecosystem builds by fluent methods — Rust
  (`tx.row(|tx| ...).grow(2.0).spacing(12.0)`, an ephemeral proxy
  reborrowing the transaction: where Go and Java police a chain
  outside its build with a runtime panic, Rust's borrow checker
  rejects it at compile time, and `.id()` ends the chain when a
  handle must outlive it), Go (`tx.Column(...).Spacing(12)`), Java
  (`tx.column(() -> {...}).spacing(12.0)`);
  **named/labeled arguments** where the language has them — Swift
  (`row(grow: 2, spacing: 12)`), Python (`row(grow=2, spacing=12)`),
  C# (`Row(..., spacing: 12)`), OCaml
  (`row ~grow:2.0 ~spacing:12.0 [ ... ] ()`, the lablgtk idiom — every
  constructor takes `?grow`, containers add `?spacing`, and the
  trailing `()` is the realization marker: apply it to create the
  widget where you stand, omit it and the partial application is a
  pure `unit -> widget` thunk, the child form containers take in
  lists. The taste the scenes settled into: a creator with any
  argument applied sits bare in a child list —
  `button ~text:"Add" ~on_click:on_add` — because applying a labeled
  argument commits the optionals and leaves exactly `unit -> widget`,
  so the thunking is invisible in the common case; a creator with NO
  argument applied is expectation-dependent — OCaml discards leading
  optionals only where the expected type is already known, so a bare
  `spacer` typechecks inline in a container's list literal but the
  same list factored into a `let` fails ("the first argument is
  labeled ?grow, but an unlabeled argument was expected") — so the
  scenes spell it `spacer ~grow:1.0`: apply an argument or eta-wrap,
  the expectation-independent forms (see docs/traps.md); and a
  widget realized early because handlers need its
  handle (`let field = entry ~on_change:h ()`, then `clear field` /
  `focus field` in the add handler) re-enters a child list through
  `w`, the inert-thunk wrapper (`let w wid () = wid`) — the container
  merely attaches it. For/When ride the same convention: `each c
  body` is the child form for a body that keeps no handles — the
  common case once handlers co-located at their constructors — while
  `for_each c body ()` forces in place when the body's result
  carries handles out (a per-copy collection, a template button),
  the live For slotting back in via `w`; and a template body
  realizes its root for effect even when nothing keeps the handle
  (`let _ = column [ ... ] () in`). The Tpl submodule repeats the
  whole convention over `unit -> node` thunks with its own `w`.
  Scenes run direct-style over an ambient transaction, no binding
  operators — the let*/decl reader is deleted, and the eager-children
  first cut was rejected because OCaml evaluates list literals
  right-to-left: thunked lists only allocate closures, and the
  container realizes them itself, left to right, `List.iter`'s
  SPECIFIED order — so document order is structural, never
  evaluation-order trivia; see docs/traps.md);
  **attr lists over a closed GADT** in Haskell
  (`row [Grow 2, Spacing 12] [ ... ]`, `labelBound probe [Grow 1]` —
  one name for both arities via lucid's Term idiom:
  equality-constrained result-directed instances, MPTC +
  FlexibleInstances + GADTs + DataKinds. `Attr (c :: WClass)` indexes
  props by widget class, so container-only props on a leaf are type
  errors before they are scene errors anywhere; the closed GADT means
  the attr vocabulary IS kaya's (no forged config actions), and
  applyAttr's total match makes a prop without its interpreter arm a
  compile failure — the type-level twin of the capi completeness
  tripwire). Dynamic setters (`set_grow`,
  `SetSpacing`, ...) remain the uniform second path in all nine.
  **JavaScript** (the ninth binding, 2026-09-01; docs/js-plan.md §4)
  takes OPTIONS OBJECTS with the body last — `column({ spacing: 12 },
  () => { ... })`, `button("Add", { onClick })` — the dominant idiom of
  its ecosystem, over a transaction that is AMBIENT exactly as Python's
  is: one constructor set serves both zones and the zone decides the
  handle. Its one structural difference is threading, ruled and
  recorded in docs/deferred.md's ninth-binding entry: the app's JS runs
  in a `worker_thread` that IS the kaya-app thread while the process
  main thread is surrendered to the platform loop at import, and a
  native pump hands occurrences over one at a time so a wedged handler
  stalls the app thread the way every other binding's does.
  The spelling varies by idiom; the observable semantics never do.
  THE IMPLICIT TRANSACTION IS ITS ONE
  SEMANTICS EXTENSION (ruled 2026-09-01): on the single app thread a
  mutation with no transaction open opens one and the microtask commits
  it when the continuation ends, so an `await` inside a handler is a
  transaction boundary rather than a refusal; the uniform rule it keeps
  is that every write belongs to exactly one transaction, atomic per
  handler or per continuation, and the residue (a continuation's writes
  before a throw stand) is stated in docs/js-plan.md §4. Dialogs answer
  promises when no handler is given and kaya.fmt`...` is a derived
  string over any signals — spellings, not semantics, each measured
  against what Node 24 runs with no build step (decorators do not); the
  row handle its stamped handlers receive is NO LONGER JS's alone, and
  is stated above under "A stamped handler receives its row". It is a DESKTOP binding by ruling
  (2026-09-03): iOS lets no third-party app JIT JavaScript, and kaya
  carries a language to a platform only where it runs natively in a
  straightforward way — docs/js-plan.md §5 records the ruling and the
  research behind it.
- A canonical method vocabulary for derived signals: `eq`, `ne`, `lt`,
  `fmt`, and so on, method-shaped in every language (`count.eq(0)`,
  `count.Eq(0)`). Documentation leads with the methods so that tutorials
  translate line for line. Operator overloading (Python's `count == 0`) is
  optional per-language sugar, and its sharp edges get documented:
  hijacking `__eq__` breaks naive hashing and identity comparison, the
  familiar SQLAlchemy and pandas trade-off. Python, C#, and Swift wear
  the operator clothes today (signals keep identity hashing; in C#,
  reference checks use `is null`, which bypasses user operators); Java
  and Go have no operator overloading, and Haskell's `(==)` pins its
  return type to Bool — its idiomatic form would be dotted operators,
  the esqueleto precedent, when a scene wants them. Statement
  iteration (`for t in todos:` tracing to a For) needs
  statement-shaped construction: Python has it via with-block
  containers, Swift via result-builder containers (whose children
  collect through an ambient frame precisely so a for-in row trace can
  plant its For between siblings), and Haskell's do-notation is past
  the wall by construction. Go, C#, and Java joined via container
  auto-parenting: containers take their body as a closure (func() /
  Action / Runnable) and parent everything declared inside it through
  an ambient stack (0 the template-root sentinel, so template bodies
  still root themselves and a cross-zone add_child stays structurally
  impossible; a For/When parents into the enclosing scope with its
  add_child deferred past template_end; parents are created before
  their bodies run). Creation order is observable (kind#N harness
  names) and derivable, never per-language trivia: statement-shaped
  construction is parent-first (Python, Swift, Go, C#, Java, and Rust
  — whose containers are the egui shape, `tx.column(|tx| { … })`, the
  &mut reborrow standing in for the ambient statics the GC languages
  need), OCaml is parent-first too (its child lists hold PARTIALLY
  APPLIED creators — every creator ends in `()`, and omitting that
  unit leaves a pure `unit -> widget` thunk the container realizes
  left to right after creating itself; eager child lists were
  rejected because OCaml evaluates list literals right-to-left, see
  docs/traps.md), and expression trees are children-first (Haskell —
  arguments evaluate before the call). The shared .steps scripts may
  therefore target containers only through the blessed column#0 (the
  For container the root-is-a-row convention keeps unique) —
  tools/check-steps.py gates it. That put their iteration mechanisms in reach: Go's
  range-over-func (post-break control makes the close structural —
  the strongest form), C#'s duck-typed foreach (no IEnumerable, so
  LINQ never appears on a collection at record time; the enumerator's
  Dispose closes on break), and Java's one-shot Iterable (break
  caught at submit). Rust's `for mut row in todos.rows(&mut tx)` is
  the strongest of all: the single-yield iterator moves the &mut Tx
  into the row, whose Drop closes the template — RAII, so the close is
  break- AND panic-safe, and while the row lives the transaction is
  statically unreachable except through it (the template-zone
  discipline enforced by the borrow checker; a unit test pins the
  break case). The varargs and slice container forms are gone — one
  construction style per language. Rust's comparison operators stay
  method-shaped when needed: PartialEq pins `==` to bool, the same
  wall as Haskell's Eq. Rust's handler model is the Msg tier — the
  occurrence-side twin of the sum eliminators: the guest declares its
  event vocabulary as an enum, registers each widget's mapping beside
  the widget (an enum tuple constructor is already the mapper:
  `msgs.on_change(field, Msg::Draft)`), and folds one exhaustive
  match. The registry converts runtime identity into the enum's tag —
  match dispatches on tags, and identifier patterns bind rather than
  compare, so guard-free dispatch requires reifying "which widget"
  into variants; the same reasoning that rejected sequential case
  calls for templates rejects per-widget closure registration here.
  Two compiler checks fall out that no other binding has: match
  totality (every declared event handled) and dead_code (a variant no
  widget produces is "never constructed"). The raw occurrence loop
  stays the documented floor (the entry and milestone2 scenes), and
  the Xilem-style co-located-closure tier is expressible on top of
  Messages by instantiating M as a boxed command — the reverse
  construction does not exist, which is why Messages is the
  primitive. SCOPE, ratified 2026-08-05 (option B): what entry and
  milestone2 document is the EVENT-RECEIVING mechanism only — Rust's
  `loop { match ctx.next() }`, and in the other languages whatever
  event tier each guest already spells. Widget construction and
  collection idioms in those scenes follow the same sugar rule as
  every other example (the C guests remain the one whole-file
  explicit tier). The half-and-half state this replaced — python
  sugar-built, four siblings floor-built, nobody having decided —
  is pinned against by check-sugar-surface's scene-tier clause. Derived signals are maintained
  by the binding, recomputed at write time and batched into the same
  transaction; the core never knows about them. A derived signal's source
  can also be a collection — `todos.derive(|items| ...)` — recomputed
  after every mutation of the live-zone instance from the binding's own
  model copy (never a core read): the items-left label updates itself,
  and no handler carries a "remember to also write the status" line.
  The compute is pure presentation, entries in, one value out; deriveds
  hang off root handles, since a stamped copy's instance has no
  live-zone signal to feed.
- Values in handlers, signals in templates. Collection mirrors read a
  binding-maintained snapshot of what the guest wrote, which is correct
  in transition code and a frozen-branch bug in template position;
  statically typed bindings enforce the template half at compile time,
  since `When` takes a `Signal[bool]` and not a `bool`, and dynamic
  bindings check at record time. Signals expose no read at all —
  collections are the model, signals are the render pipe, and reading
  back a written signal invites round-tripping app state through the
  UI. Widget-owned state never grows a
  read: an entry's text arrives as change occurrences the app folds
  into its own model (the uncontrolled widget stays the authority;
  the app keeps its draft), so nothing eventual ever sits on a read
  path and the model stays the single source.
- Handlers receive their transaction, explicitly as in Go
  (`func(tx *Tx)`) or ambiently as in Python. The surface varies per
  language; the semantics are fixed by the protocol's rule that a handler
  is a transaction.
- Components are functions taking slot proxies and returning node
  descriptions, run once to record. Reuse is function reuse.
- Pick one property-configuration style per language (functional options
  or config structs; Go UI DSLs have gone both ways) and do not mix them
  within a binding.
- One constructor name per widget; the argument's type picks the source.
  A property binds to an *addressable source* — the protocol's closed
  union of constant, signal, and (in template position) element field.
  That union is a protocol fact, not binding sugar, so the binding
  surfaces it as one name rather than a name per source:
  `label("hi")`, `label(count_text)`, `label(Todo::title())` are the
  same constructor, and a name like `label_field` would wrongly imply
  field binding is a different operation instead of a different address.
  Each language reaches for its own mechanism — trait-bounded
  conversions in Rust (`impl Into<TplSource<K>>`), overloads in C#,
  Java, and Swift, a union type-set constraint on a generic method in
  Go, a type class per prop type in Haskell, labelled optional
  arguments in OCaml — and the mechanism stays compile-checked: a bool
  source on a text prop is a type error everywhere, matching the
  scene's own validation. The union does not grow a guest-variable arm;
  by the no-reads doctrine a plain guest value is a constant at record
  time, and anything live must be a signal or a field.
- A patch is recorded writes, never a diff. The multi-field mutation
  surface (`todos.patch(tx, key).done(true).title("x")`) lowers each
  setter call to one update_field — the guest's calls are already the
  exact list of changed fields, so no binding ever clones the current
  record and compares (a diff pays a copy plus per-field comparisons —
  Mirror walks in Swift, deep string clones in Rust — to infer what the
  call sites stated). Where the binding owns code generation the
  setters are per-field and named (the derive's builder in Rust, the
  ppx's optional labelled arguments in OCaml — Python's kwargs patch
  with static types); elsewhere a set-chain over the selector vocabulary
  (`.Set(x => x.Done, true)`, `.set(\.done, checked)`,
  `patch todos key [set (field @"done" @Todo) checked]`). Selector
  resolution is cached per field — reflection walks, key-path probes,
  and lambda probes run once per declaration site, never per event —
  and update_field remains the explicit single-write floor.
- Reordering is a mutation, not widget surgery: every binding surfaces
  collection_move as four verbs on the collection handle —
  `move_before(key, anchor)` and `move_to_end(key)` mirror the wire
  op's two forms, and `move_to_front(key)` / `move_after(key, anchor)`
  are sugar the binding lowers to the same op through its own model
  (the current first key; the anchor's successor, or the end when the
  anchor is last). The DOM shipped `insertBefore`-only and every layer
  above it grew `after()` — the binding tier is where that belongs,
  because the model answers the successor query without a protocol or
  backend surface change. The model's copy reorders in the same call,
  so `items()` reads the new order back and first/last queries stay
  honest across moves. Semantics are the scene's, enforced at the call
  site (the earliest check in the system): a missing key or anchor
  fails loudly — never a fallback — and an order-preserving move
  (before itself, after itself, already in place) is a no-op that
  ships nothing. Handlers ask the model which key is first or last —
  they never count widgets — and the wire delta stays keys-only.
- One-shot commands are the third arm of the ownership rule, and the
  rule decides the mechanism everywhere: app-owned state travels as
  props and deltas (retained, replayable); widget-owned state comes
  back as occurrences the app folds; and the app's momentary crossings
  into state it does not own — clear an entry, focus a widget, later
  scrollTo — are commands: one `widget_command` record riding the
  ordinary transaction, so the insert and the clear beside it commit
  atomically or not at all. A command is fire-and-forget wire data —
  no state at rest, nothing recorded, nothing replayed on instance
  rebuild — and the widget stays authoritative, answering through its
  normal occurrence path (a clear arrives back as text_changed with
  empty text, through the same delegate a keystroke uses; backends
  whose programmatic mutation is silent re-fire the change path
  explicitly). The vocabulary is one enum row per verb, closed under
  the same admission policy as the binding transforms: each verb
  admitted by a real artifact (clear and focus by the entry form;
  scrollTo waits for a long list — the TEXT half of that instinct
  shipped separately as `reveal_range`, kind 40, 2026-08-07, which
  scrolls a textarea range into view; the list half stays deferred on
  its own trigger), never speculatively — and never a
  general call-a-method escape hatch, which is the door to the
  imperative API this design exists to avoid. Addressing splits the
  failure modes: a live-zone target can only vanish by the guest's own
  hand, so a command on a missing or wrong-kinded live widget fails
  loudly at the call site like any misuse; instance-addressed commands
  (when scrollTo brings key-path targets) get the silent no-op
  instead, because a stamped copy legitimately vanishes under rebuild
  and racing a teardown is not a bug (the Elm precedent: focus on a
  vanished node is a defined outcome, not an error). Bindings surface
  commands on the live widget handle or transaction (`entry.clear()`,
  `tx.focus(field)`), live zone only — a template node has no command
  surface, structurally, since a blueprint has nothing to clear.
- The record-time mirror-read guard: inside a template scope (a For
  body, a When body, a row trace) every binding-mediated model read —
  items, count, get, iteration — fails loudly, in every binding. The
  template records once and replays; a read would bake today's value
  into the blueprint as silently dead data, the Flutter-intuition trap
  (Solid, this model's source, ships a lint for the identical seam).
  Writes in a template were always loud (the scene rejects them at
  declaration); reads never reach the scene, so the binding is the
  only place — and the earliest — to catch them. The static-wall
  languages get the guard from their types: Rust's `for_each` holds
  the transaction exclusively for the body's extent (a template read
  is a borrow error, pinned by compile_fail doc-tests), and Haskell's
  reads are Build-typed where template bodies are Tpl-typed with no
  lift between them (pinned by a must-not-compile fixture). The
  closure languages — where the body can lexically capture the outer
  transaction and no type can stop it — carry a runtime template-depth
  counter, armed by For, When, and the trace alike (the For-only
  openFors stack is not the guard's state: When pushes nothing there),
  and reset on transaction abort so a surviving app never inherits a
  poisoned zone. `derive` remains the sanctioned read — it reads in
  order to register recomputation, and is the fix the guard's error
  names, along with binding a signal or taking the element's field.
  The honest residue: only binding-mediated reads are catchable — a
  plain host variable in a template is an indistinguishable constant
  in every language and framework, and stays governed by the
  convention (values in handlers, signals in templates). Python's
  `window()` block additionally arms the guard for its whole extent:
  that construct is declaration-only sugar whose contract is
  recording; bindings without the construct have nothing to diverge
  from.
- One abort semantics in every binding, idiom deciding only the
  spelling: a handler abort at the transaction boundary restores the
  binding's model and signal mirrors from a journal (or by purity,
  where the transaction is pure state), ships nothing — commands and
  derived-signal registrations dying with the record buffer — and
  propagates; the binding-owned dispatch loop then catches, logs, and
  goes on to the next occurrence, so one buggy handler never takes the
  app down. What a language cannot catch (Swift's traps, VM-fatal
  errors, an unrecovered Go runtime abort) stays process-fatal
  everywhere, uniformly. Rust is the one structural exception: its
  binding owns no dispatch loop (the occurrence match is guest
  surface), so the tx boundary's Drop-rollback is where its uniformity
  lives and loop survival is the guest's own choice. Every binding
  carries the same negative test — abort mid-handler: mirror restored,
  nothing shipped, next dispatch works (tools/check-abort.py). A capture
  callback on kaya's capture thread (docs/capture-plan.md §4) keeps the
  same rule where the language can catch: caught, logged naming the
  capture, and the capture keeps running (built in all nine 2026-10-03,
  awaiting the maintainer's ruling in docs/deferred.md's capture BUILD
  entry).
- A guest asks KAYA where the platform keeps things — `kaya.Env` and
  its siblings, in every binding — and never the language runtime's
  own environment snapshot. An embedded runtime carries a DEAD COPY:
  Go fills `runtime.envs` from the envp handed to the process entry,
  and a `-buildmode=c-shared` library the host loads never gets one, so
  on Android `os.Getenv` is empty forever while C's `getenv(3)` reads
  the live table (measured 2026-08-07 in a real app process). The
  failure is silent rather than loud — an empty `KAYA_SELFTEST` is not
  an unknown scene name, it is the default arm — which is why
  tools/check-go-env.py holds the rule as static text for the one
  language whose hosting shape reaches it today.

## Layout

Decision: ride the platform's native layout engines. Nearly every shipped
cross-platform-native framework (React Native with Yoga, Xamarin.Forms,
MAUI, wxWidgets, SWT) did its own layout math and absolutely positioned
native views. That record reflects a goal kaya does not have:
pixel-consistent layout across platforms. Given that each platform should
flow like itself, mapping a deliberately small layout vocabulary onto the
native engines is the coherent choice.

- Vocabulary: horizontal/vertical stack (spacing, alignment, grow
  weights), grid, and spacer. These map to `NSStackView`/`NSGridView`,
  XAML `StackPanel`/`Grid`, `GtkBox`/`GtkGrid`, and
  `LinearLayout`/`GridLayout`.
- An escape hatch exists for per-platform layout attributes that don't
  generalize.

Normalize semantics but not metrics: API constructs must mean the same
thing everywhere, while the numbers the platforms produce (control sizes,
spacing, wrap points, baselines) stay platform-flavored. Two backends
render the same tree differently and both look right — that is the
system working, the way one document takes different stylesheets.

A corollary for implementers, learned the hard way while landing `grow`:
**take over a native container's layout only where the toolkit cannot
express the semantics, and only in the containers that ask for it.** The
first cut installed a custom layout on *every* GtkBox and *every* SwiftUI
stack, which routed scenes that never used a weight through kaya's
arithmetic and discarded whatever those toolkits do idiomatically —
pixel-consistency by the back door, the very goal this section rejects.
Both are now lazy: GtkBox keeps GTK's layout until a child in that box
actually grows, and VStack/HStack stay VStack/HStack until one of their
children does.

LAYERS (docs/layering-plan.md, BUILT 2026-11-16): the one container whose
children share a box. The first child is the BASE, laid out as it would be
alone in the container's place (the container's `grow`, `fill` and
`max_width` act through it), and the box is the frame the base drew (a video
or surface base's picture, not its track); every later child is an OVERLAY
placed in that box by `place` (nine positions, leading and trailing
mirrored, `center` from the core when unset) at the container's `inset`,
offered at most the box less the inset and clipped to it, `fill` spanning
it. Declaration order is z-order; an overlay takes every pointer event in its
own box; assistive technology reads the base, then the overlays as declared,
pinned on every platform. Text over a picture base sits in a `filled`
container (Y3 reaches overlays). Layers is for a picture that sizes the box;
an image ground (Y3) is a backdrop the content sizes, so its panels are flat
`overlay` fills and the root refuses `overlay_fade` inside it: a fade over a
picture is spelled as layers (LY9). `bleed` is the base's alone and no child of
layers takes `grow`. SwiftUI lowers it to the base's `.overlay` over a ZStack
of placed overlays, Compose to a wrap-content Box with matchParentSize hosts,
GTK to a GtkOverlay, WinUI to a one-cell Grid with a host sized to the base.
A growing video or surface base follows the growing-box rule of
docs/media-plan.md §3 through its container, the room it does not use left
after it; the four flex arms ask the container for its base's box.

The known normalization worklist:

- `hidden` means collapsed (occupies no space) everywhere. GTK collapses,
  AppKit reserves space, XAML distinguishes Collapsed from Hidden. BUILT
  2026-10-27 as prop 68, a Bool on any kind from a constant, a signal or a
  row's field: a hidden widget is not drawn, is gone from the accessibility
  tree, keeps its state, and in a row or column takes no extent and no gap
  (it joins the M16 (3) vacancy every backend already had, so a box holding
  only hidden or vacant children is vacant itself). SwiftUI and Compose leave it out of the
  container's laid-out children and render nothing for it; GTK unshows the
  widget; WinUI collapses the element and gives it no track. rowmenu.steps
  reads both zones with `expect_gap` on every lane in every language.
  INSIDE A COLLECTION since 2026-10-31 (docs/hidden-plan.md): a row whose
  root is hidden keeps its place and its copy, the row window counts shown
  rows only, and tables, grids and the row reads skip hidden copies; a
  filter is the app's predicate written into a row field.
- A row centres its children on the cross axis; a column starts them.
  The core emits the row's `align = center` at creation, live and
  template alike, unless the app sets an `align` of its own, so every
  backend sees an explicit prop and none keeps a default that could
  drift (docs/tasks-plan.md R5 — Compose drew a list row's title flush
  against its top edge beside a taller checkbox, which nobody had
  chosen). THE ROW'S DEFAULT FOLLOWS ITS AXIS (the maintainer, R4 of
  2026-12-03): a row turned vertical, by `axis` or by `stack_when`
  stacking it, starts its children, and turned back it centres them; the
  core re-emits the align with every axis write on a row whose app set
  none, live, bound, breakpoint and template (a template row's constant
  axis) alike. Nobody stacking a row wants its panels centred at their
  natural width. A column's axis moves no align.
- A labelled row names its control, and a column of them is a form
  (docs/forms-plan.md). `labeled` is a container of a label, one
  control and at most a trailing button; the pairing is a semantic fact
  the backends lower to their native labelled control (LabeledContent
  in a Form, Adwaita's action row, WinUI's label-and-control grid,
  Material's list item) and assistive technology gets the label-for
  relation, observed as the control's accessible name. A column whose
  children are all labelled rows is derived into the platform's form
  surface, the way a For with headers is a table; the side-by-side
  against stacked decision is the platform control's, never kaya's
  arithmetic.
- A text field fills its column's width. An entry, a textarea or a search field is an
  input region, not content, so in a vertical container it spans the
  cross axis the way a scroll does; in a row it keeps its intrinsic
  width unless it grows (docs/tasks-plan.md R10 — the task manager's
  notes field hugged a 240 minimum on four backends and an arbitrary
  480 cap on the fifth, the maintainer's review of 2026-09-05). On
  Android the date and time pickers and the select are text fields, so
  the rule covers them there; the compact pickers elsewhere hug.
- A search field is a text field under the platform's search chrome
  (docs/search-plan.md, ruled 2026-09-06). `search` is a KIND, not a role:
  it takes the entry's whole contract — Prop::Text uncontrolled,
  text_changed on every user edit and on the clear command, the clear and
  focus commands, the same harness verbs — and adds what a role cannot
  carry: the platform's glyph and clear affordance, the search trait
  where the platform has one (the Mac's AXSearchField subrole, iOS's
  searchField trait, GTK's SEARCH_BOX role; UIA and Compose have none, so
  the shared a11y verdict stays `field`), the phones' Search key with
  capitalization off, and `placeholder`, a prop legal on entry, textarea
  and search alike: the platform's own prompt while the text is empty,
  never the text, never emitted. Clearing is ONE act everywhere — the
  affordance, or Escape on a desktop, empties the text, keeps the focus
  and reaches the app as text_changed("") — and no backend debounces:
  every keystroke reports, GTK's 150 ms search delay set to zero. Return
  publishes nothing (the chat app's milestone pays for a `submitted`
  occurrence, docs/deferred.md). The field sits where the app puts it,
  never in the chrome (every HIG puts a list filter above its list, and
  docs/chrome-plan.md refused free-form toolbar widgets); on the Apple
  platforms and Compose that is the platform's text field wearing the
  platform's search parts, since `.searchable` and Material's SearchBar
  are chrome-owned constructs no app can place. The filter is the app's,
  as sorting is.
- `fill` is the child's own word on that cross axis
  (docs/layout-knobs-plan.md §1): true spans the container's cross axis
  whatever its `align`, false hugs, and unset leaves the kind's default —
  the scroll, the text field in a column, the crossing container, the
  stamped-row host and the derived form span; everything else hugs. The
  defaults above are this prop's defaults, and `fill = false` is the
  opt-out each of them lacked. Every backend reads it at its one
  cross-placement site ahead of every default; `expect_hugs` is the
  opt-out's observation, `expect_breadth` the opt-in's. A hugging column
  that holds a crossing row is as wide as its widest child, and the row
  spans that, on every backend (R4 of 2026-12-03; SwiftUI's `fixedSize`
  twin of Compose's IntrinsicSize.Max, align.steps' column@hug).
- A grid with `columns` 0 fits as many columns as its width allows at
  `min_column_width`, each an equal share (docs/layout-knobs-plan.md §3):
  the count is the width's, so the grid spans its parent's cross axis the
  way a scroll does, and every backend derives the count from the width it
  was given rather than from a size class. An explicit count, or a
  `columns_when` while its class holds, still wins. The observation is
  `expect_grid_columns` after a resize, the adaptive scene's pattern.
  A grid with an explicit count takes its columns' natural widths unless a
  cell says `fill`: then every column is an equal share of the grid's width
  and the grid spans its parent, on every backend (the task manager's
  tiles; `expect_same_width` across two cells is the observation).
- A row with `wrap` flows: children keep their natural size and move onto
  the next line when the row runs out of width, leading-aligned, the
  row's spacing on both axes (docs/layout-knobs-plan.md §2). No child of a
  wrapping row grows — a weight has no track on a line that breaks — and
  the root refuses one by name. The observation is `expect_lines`: the
  runs of children whose cross-axis boxes overlap.
- A stamped row spans its host column, as a live nested row does. A
  For's copies obey the nested-container rule above; three widget
  backends applied it to live children only, and a spacer inside a
  stamped row reached the window's edge on the mac and the content's
  edge everywhere else (docs/tasks-plan.md R7).
- The mounted root fills its window. Nothing does this "by
  construction" except AppKit (the root IS the contentView) — every
  other backend needed the normalization stated explicitly, and two of
  them shipped hugging before a recording caught it: GTK (a child obeys
  its own align and sat in a corner), then UIKit (pinned top+leading to
  dodge distribution=.fill's balloon; the fix pins all four safe-area
  edges and hands the balloon to per-container trailing fillers, since
  UIStackView has no gravity distribution), then Compose (a Column
  wraps its width even when weights fill its height; the root takes
  fillMaxSize). A hugging root leaves no free space anywhere in the
  tree, so every grow weight silently divides nothing — and the share
  verb cannot see it, because shares are percentages of the children's
  sum, which is total-invariant. `expect_root_fills` in the grow scene
  is the gate; the class does not get a fourth instance.
- `grow` along a scroll's own axis is REFUSED at the root (ruled
  2026-09-02). A scroll proposes unbounded extent, so a weight on a
  child of any vertical container under it has nothing to divide and
  read as silent zero for a month; Flutter and Compose refuse the same
  shape. The barrier reads the GUEST-AUTHORED axis (a stacked row's
  growers belong to the fold rule), walks each scroll's live subtree
  and each For's blueprint once, and names the widget, its parent, the
  scroll and the remedy. The rule follows the scroll's own `axis`
  (docs/hscroll-plan.md): under a vertical scroll a row's `grow` stays
  legal, bounded by the width (the portfolio's detail column), and under
  a horizontal one a column's does, bounded by the height.
- Spacing normalized to one default and one prop. Settled: 8 units
  between adjacent children on the main axis unless the container's
  `spacing` prop (F64, DIP, finite non-negative — nonsense dies at the
  root like grow's) says otherwise; no leading or trailing gap either
  way. GTK and WinUI carry native per-container spacing (Box spacing,
  Grid Row/ColumnSpacing); SwiftUI and Compose thread the node's value
  into their stacks and flex layouts. `expect_fills` gates the prop
  (children + gaps must span the content box); shares are gap-blind by
  design.
- A normalized root inset. Settled: every backend applies the same
  inset INSIDE the mounted root — AppKit stack edge insets, GTK CSS
  padding on the `.kaya-root` class, UIKit layout margins, WinUI
  `Grid.Padding`, Android `setPadding` (density-scaled: it takes
  pixels), SwiftUI `.padding` wrapping the offer reader, Compose
  `.padding` before the offer reader. 16 units is the DEFAULT, not the
  number: it was hard-coded in every backend until the text editor
  needed 0 and could not say so, and became the `inset` window prop
  2026-08-12 (spec.rs WINDOW_PROPS, docs/styling-plan.md D3). It is
  kaya's own padding, so 0 is honored unconditionally; a platform's
  safe area was never part of it. Inside is load-bearing:
  padding sits within the root's own extent, so the root still fills
  its offered area and `expect_root_fills` stays strict — a margin
  outside the root would shrink it and turn the inset into a
  root-fills waiver. The desktop window default is likewise one
  number, 540×330 — SwiftUI's existing default, adopted by AppKit,
  GTK, and WinUI in the same slice, sized so the grow scene's
  smallest track stays ~63pt, clear of GTK's 34pt control minimum.
- A container's own inset, the root inset one level down. Settled
  2026-08-12 (`5e650a0`, WIDGET_PROPS `inset` (17), F64 in DIP, uniform
  on all four sides): space between a container's bounds and its
  children, carried by exactly the kinds `spacing` is — a leaf has no
  children to hold away from its edge. It is LAYOUT, not appearance, so
  it joins grow/spacing/align rather than the brand tier. The first
  full-bleed app is what forced it: the editor's window `inset` of 0 put
  the buffer on the window edge as designed and took the status row and
  the find bar with it, and no prop could give those chrome rows their
  margin back.
- Alignment normalized to one container-level enum prop (ratified
  2026-07-20). `align` sets where children sit on the container's
  CROSS axis: `start` (the default — today's leading/top), `center`,
  `end`, `stretch` (child breadth = content breadth), and `baseline`
  (rows only: first text baselines coincide; children without a text
  baseline align by their bottom edge, the CSS replaced-element rule;
  a column baseline is rejected at the root, the spacing-on-a-label
  class). Deliberately the intersection vocabulary — container-level
  like SwiftUI's `VStack(alignment:)` and Flutter's
  `crossAxisAlignment`; a per-child `align_self` override and
  main-axis distribution (`justify`) are deferred until something
  knocks. The control-in-track ruling that makes align compose: a
  child's BOX fills its main-axis grow track (flex-item semantics,
  CSS/Flutter; GTK and WinUI already do this natively — the
  interpreters' cells are normalized to match), and `align` then
  governs the cross axis of that box uniformly. First enum-valued
  prop: `align` rides the wire as I64 with spec-enum constants
  (`ALIGN_START`..`ALIGN_BASELINE`) generated into every wire file;
  bindings expose each language's native enum through the ratified
  prop spellings. Gate: `expect_aligned <container> "<mode>"` — the
  Stage classifies child cross-placement from geometry (starts,
  centers, ends, or breadths coincide, ±2) and baseline mode asserts
  the text children's baselines agree via each toolkit's real query
  (WinUI TextBlock.BaselineOffset walks, Compose alignment lines,
  SwiftUI baseline dimensions) — except GTK, where per-child
  allocated baselines are not comparable across widget kinds, so the
  observation is PARTICIPATION (baselines allocated only under
  baseline mode; agreement is GTK's own, the root_fills precedent of
  per-platform notions). The scene asserts stretch, center and
  baseline — the modes whose separability it constructs (a tall
  no-baseline image whose bottom sits on the baseline; a grown,
  stretched nested column beside a hugging label); start rides every
  other scene's geometry, and end keeps a live classification arm
  with the recordings as its visual record until a scene earns it.
  A SCROLL SPANS ITS PARENT'S CROSS AXIS in every align mode (ruled
  2026-09-02 for start and stretch; widened 2026-09-05 when rows took
  a centre default — docs/tasks-plan.md R5 — since a rule keyed on
  "start" had been reading the ABSENCE of a choice, and a centred
  hugging viewport is a strip nobody asked for): a viewport is a
  region, not content, and every platform's own scrolling surface
  fills its container. Under `start` every backend had hugged the
  scroll's content — 79pt in a 375pt window on iOS, 84px in 530 on
  GTK — which the iOS driver's real pans found and no scene could,
  since scroll_end drives the toolkit's scroll API and never touches
  the width. Gate: `expect_breadth <target>`, the
  cross-axis twin of expect_fills' widget half — the target's
  recorded breadth against its container's content box, ±2, a nested
  container being a target too since 2026-09-05 (a hugging list hides
  behind rows that fill it; docs/tasks-plan.md R7) — on the
  scroll scene, plus the iOS driver's pan at the window's middle.
  Stretch earned its scene 2026-08-22, the day the portfolio
  dashboard's first photograph caught the mode inexpressible on the
  two interpreter backends while every model observable stayed green,
  and the ruling that came with it closed three gaps at once: a
  nested container ADOPTS the box its parent hands it (the root's
  window, a stretch cell, a cross-oriented grow track — GTK and WinUI
  impose this by allocation, and the SwiftUI KayaFlex and Compose
  cell-content arms now say it explicitly, since a proposal-
  negotiating child and a minimum-free Box both let the content hug
  inside a correctly sized cell); expect_aligned answers spanning
  geometry as "stretch" FIRST, because a child at (0, inner)
  satisfies the start/center/end predicates too and a true stretch
  could never classify by elimination (GTK alone keeps baseline
  before stretch — its BASELINE_FILL children also span, and the
  allocated baseline is the one discriminator stretch cannot fake);
  and expect_fills on a container checks the container's OWN box
  against the track its weight earned before asking about its
  children, which is the assertion the photograph had been
  substituting for. The SECOND SLICE, ratified the same day when the
  maintainer refused to ledger the residue as accepted divergence,
  unified the whole of it: A GROWER RENDERS AT ITS TRACK, LEAF OR
  CONTAINER; A NESTED CONTAINER MAXIMIZES ITS OWN MAIN AXIS; ALIGN
  PLACES CHILDREN AND NEVER SIZES THEM. The field is unanimous on the
  leaf half (CSS used main size, GTK Fill, XAML Stretch, Flutter's
  tight Expanded, Compose weight fill) and five-of-seven on the
  container half (only SwiftUI and Compose hug, and both auto-expand
  around greedy children — no framework anywhere lets internal growers
  divide a hug). expect_fills holds all of it: the widget form for
  leaves, the container form's own-track and breadth clauses for
  containers, and grow.steps asserts every case.
- A dressed control floor (ratified 2026-07-21). Every control the
  vocabulary ships renders as a credible native control on every
  backend with zero styling calls — there is no styling API to call.
  Dress is backend normalization, exactly like spacing and the root
  inset: fixes live in the backends, the protocol does not move.
  Per-platform chrome differences are the Zen Garden point (one scene,
  five native skins), so "dressed" is judged per platform: a control
  is dressed when a native user would read it as a real control, not
  as unstyled text or invisible chrome. The two failures the survey
  found: iOS's automatic button style (borderless blue text — the
  bordered style supplies the chrome) and, deeper, macOS buttons
  truncating their own captions under non-Apple hosts — see "The
  button that measured borderless" in Case analyses; the fix is an
  honest AppKit bridge, not styling. Dress must not change layout
  semantics: the same geometry gates (fills, shares, aligned,
  root-fills) re-prove after any dress change, and the recordings
  stay the judge of the chrome itself. An ARBITRARY per-widget styling
  API stays out of scope for v1; the binding style guide documents
  flavor, it does not program it. (Narrowed 2026-08-12 by the section
  below: brand identity — accent, typeface, symbols — and the semantic
  `role` tier were admitted, and neither is a per-widget appearance
  knob. See "Brand identity and the styling ceiling".)
- A defined overflow policy. Platforms variously clip silently, refuse to
  shrink windows, or break constraints by priority.
- Grow distribution normalized to explicit weights. Settled when `grow`
  landed: weight 0 is natural size, and the positive-weight children
  divide the *leftover* main-axis space in proportion to their weights,
  their own natural sizes not entering the division — the contract CSS
  states as `flex-basis: 0`, and the one Compose `Modifier.weight`, XAML
  star sizing, and Android `layout_weight` (at a 0 main-axis size)
  already implement. Those three get it for free — on WinUI a
  `Grid` whose tracks are `Auto` for the natural-size children and
  `Star(w)` for the growers *is* the contract, which is why the
  row/column containers are Grids and not StackPanels (a StackPanel has
  no per-child weight at all). The other FOUR toolkits have no weight
  concept whatsoever and must construct it: AppKit and UIKit express the
  ratios as pairwise Auto Layout constraints between growers, GTK4 needs
  a custom `GtkLayoutManager`, and SwiftUI a custom `Layout`. Each of
  those four offers a near-miss that looks like the answer and is not —
  content-hugging priority on the Apple stacks and `layoutPriority` on
  SwiftUI are *ordinal* (who stretches first, not by how much), while
  GTK's `hexpand` and SwiftUI's `.frame(maxWidth: .infinity)` are
  *boolean* (split the remainder equally). Reaching for any of them
  yields a 1:3 that renders differently on every platform. (SwiftUI's
  Slider is additionally the lone control with no natural main-axis
  size at all — unconstrained it swallows whatever a stack offers — so
  the interpreter stands in 200pt as its weight-0 natural width and
  lifts the cap for growers, whose extent is the track KayaFlex
  assigned.)
- Height-for-width (wrapping labels in stacks) gets dedicated conformance
  tests from day one; it is the most notorious cross-engine divergence.
- One logical coordinate unit, with defined fractional-scale rounding.
- Leading/trailing rather than left/right in the API; platform RTL
  mirroring does the rest.
- macOS alignment rects (frame versus visual bounds) are handled in the
  backend.

Process: a conformance gallery app with canonical scenes per layout
scenario, run on every backend and compared side by side. Divergences get
sorted into "semantics: normalize in the backend" or "metrics: document as
platform flavor". The gallery doubles as the permanent regression suite.

## Presentation contexts

Ratified 2026-07-21, resolving open question #4. A scene root is pure
content — widgets, ids, props, events, the whole existing grammar —
and it is deliberately ignorant of what hosts it. The host is one of a
small taxonomy of PRESENTATION CONTEXTS. This is the position view
controllers occupy natively (a UIViewController does not know whether
it is pushed, presented, or a window's root; likewise a fragment or
composable on Android, an NSViewController on macOS): content that
containers host. One grammar inside a context — the tree never forks
by host — and per-context lifecycle grammar outside:

- **Windows** are PARALLEL: top-level surfaces that coexist, with the
  user switching between them. Their lifecycle verb is CLOSE, and it
  is app-vetoable (the CloseRequested request/confirm class settled in
  Case analyses; winit, Tauri, and Electron converged on the shape).
- **Modal presentations** are TRANSIENT: parent-bound, blocking their
  parent, producing a result. Their lifecycle verb is DISMISS, and the
  cancel path is one uniform semantic slot with per-platform spelling:
  Esc on the desktops, the back gesture on Android, Cancel/swipe on
  iOS.
- **Navigation entries** are SERIAL: a stack of roots inside one
  surface, exactly one visible. Their lifecycle verb is POP, and on
  the mobile platforms it is user-sovereign (Android's predictive back
  exists precisely to stop apps stalling it).

The three grammars are never mixed. A window is not a push; a dialog
is not a window; back never touches windows. Android's own history is
the strongest witness: classic Android conflated surface with
navigation frame (multi-screen apps were multi-activity apps riding
the task back stack), and the platform spent a decade migrating to the
single-activity architecture — one surface, a NavController stack of
destinations inside it. The ecosystem un-conflated the concepts; the
vocabulary starts un-conflated.

### Windows (phase 4 — landed)

What "window" means diverges at the root: on the desktops the app
COMMANDS surfaces (NSWindow, AppWindow, GtkWindow — create, title,
size, close), while on mobile the app at most REQUESTS them (the
user-facing unit on iOS is the UIWindowScene, which an app can ask to
activate but never size or place; Android's analog is the Activity,
with multi-window entirely system-managed). Even among desktops the
command model has a hole: a Wayland client cannot position its own
windows — the compositor owns placement. SwiftUI's scene architecture
is the prior art for bridging this: WindowGroup is a DECLARATION of
what may exist, and each platform materializes it (N windows on
macOS, scenes on iPadOS, exactly one on iPhone). kaya adopts the
declaration/request principle:

- **The primary surface exists everywhere and already does** — it is
  what `kaya::run` mounts today; milestone 1 reserved mount target 0
  for it. Phase 4 makes it explicit and gives it props. `title` is
  uniform, with materialization documented as platform flavor: the
  title bar on the desktops, UIScene.title on iOS (the app switcher
  and Stage Manager show it), the Activity task label on Android.
  On Android the title is drawn on the screen only in the top bar, and
  a window wears that bar only when it has a menu catalog, a covered
  navigation entry or documents: a stated platform convention (ruled
  2026-12-03), so a titled window with none of the three shows its title
  in Recents alone, and every demo app declares a catalog
  (tools/lib/demo_catalog.py, run by tools/check-steps.py; the music app
  and the portfolio wait on a ruling, docs/deferred.md).
  Initial size is an ADVISORY REQUEST on every platform — not a
  mobile carve-out but the truth everywhere, since a tiling window
  manager on Linux overrides it too; defining it as a request keeps
  one semantics instead of "guaranteed on desktop, ignored on
  mobile". **Position is not in the vocabulary.** Wayland alone
  kills it, and mobile buries it; a verb that two platforms must
  silently drop is not a verb.
- **Auxiliary windows are a capability, not a universal.** Desktop
  hosts have them; phone hosts do not, and reinterpreting "create
  window" as a navigation push would silently produce a different
  application (parallel surfaces became serial screens — the
  uniform-semantics fork the invariants forbid). The host advertises
  `aux_windows` in the handshake (the spec-hash pump's table has the
  slot), and creating an auxiliary window on a non-capable host is a
  deterministic scene error — the column-baseline precedent: the
  carve-out itself stated uniformly, failing loudly at the root.
- **Close** inherits the settled veto class unchanged: the core
  defaults to staying open, emits CloseRequested, and the app later
  issues close() if it agrees. The handlers bind to the WINDOW at its
  declaration (2026-07-22, completing the handlers-scope-to-their-
  creator rule after alerts and navigation): on_close_requested and
  on_closed ride create_window per language idiom — Rust registers
  per-id on Messages — and no app-global window handler exists;
  window_closed's registration is one-shot and retires with its
  window, taking the close registration with it.
- **Back never touches windows.** At the primary surface's root the
  back gesture belongs to the system (leave the app); kaya offers no
  interception in v1. An app that wants back to mean something must
  have given the vocabulary something poppable — a dialog now, a
  navigation entry someday.

### Modal presentations — alerts (landed) and root-hosting modals (later)

The modal tier splits in two, because the platforms' own dialogs do:

- **Alerts** (LANDED) are pure vocabulary objects — title, message, buttons in;
  a result event out; NO scene root inside. This is deliberate
  dressed-floor discipline: UIAlertController, NSAlert, ContentDialog,
  AdwMessageDialog, and Compose's AlertDialog are canonically
  title+message+buttons, and modeling alerts this way means every
  platform presents its real dialog rather than a styled window.
  Whether a dialog IS a window is platform-inconsistent trivia
  (NSAlert and GTK dialogs are windows; ContentDialog is an in-window
  XAML overlay; UIAlertController is a presented view controller) —
  which is precisely why the vocabulary models the uniform semantics
  (modal, parent-bound, result-bearing) and not the windowhood.

  The landed shape. One atomic SHOW_ALERT request, window-scoped
  (0 = the primary; NSAlert presents as that window's sheet,
  ContentDialog on its XamlRoot, gtk::AlertDialog transient for it,
  the phones over their one surface — alerts are the first context
  every host has natively, so there is no capability gate). It
  carries title, message, 0..=2 action labels — the platform floor:
  ContentDialog's three slots are two actions plus close, and the
  strictest platform sets the floor — plus a REQUIRED cancel label:
  the cancel slot always exists because every platform has a native
  dismissal (Esc, back, outside tap, the cancel button itself) and
  ALL of them resolve to it; no binding invents a default label (no
  hidden English in the floor). The one answer is ALERT_RESULT
  {alert, choice}: an action index, or the deliberately-not-an-index
  cancel sentinel (u32::MAX; -1 in the JVM's int spelling). The
  result handler binds to the REQUEST, never to the app — the
  widget-handler precedent (a click handler attaches at its button):
  closure languages take on_result at the show call, Rust registers
  per-id (msgs.on_alert on the id show() returns), the registration
  retires with its one answer, and ids are binding-allocated like
  widget ids — so guests carry no correlation plumbing, and the
  ledgered multi-alert relaxation needs no API change. The confirm
  scene makes the association VISIBLE: two different dialogs from
  two buttons (delete, two actions; eject, one — which also keeps
  the single-action wire arm live), each bound to its own handler,
  so the eject statuses can only come from the eject registration —
  no switch, no id inspection, in any language. One
  alert may be live per process — ContentDialog throws on a second
  per root — and a second show while one lives is a loud guest
  error; the id retires when the result fires, and the liveness slot
  lives in capi's process singleton because show is applied
  scene-side while the result arrives presentation-side (the one
  state both ends share). The request/result grammar has no
  programmatic dismiss in v1; that, per-window alert concurrency,
  and >2 actions are ledgered relaxations, each waiting on a real
  need.
- **Root-hosting modals** (sheets, content dialogs) — a presentation
  context hosting an arbitrary scene root — come later, reusing the
  same mount-target machinery windows introduce.

### File dialogs — ratified 2026-07-27

The third presentation context, and the first that returns something
other than a choice. The grammar is the alert's, unchanged: one atomic
request naming a guest-chosen id, one live per process, a handler that
rides the request, and an id that retires with the result. What differs
is the payload — and the payload is where every cross-platform framework
before us made a decision kaya should not copy.

**kaya hands over a CAPABILITY. It never moves the bytes.** The dialog
resolves to an already-open file descriptor, and the guest reads and
writes it with its own language's file API — `mmap`, `O_DIRECT`,
`sendfile`, a buffered reader, whatever it likes. The core is nowhere in
the data path.

WHY THIS INVERTS WHAT EVERYONE ELSE DOES. The frameworks that ship on
both desktop and mobile all return a stream the framework itself
services: Avalonia's `IStorageFile.OpenReadAsync`, MAUI's
`FileResult.OpenReadAsync`, Fyne's `URIReadCloser`, Gio's
`io.ReadCloser`, FileKit's `PlatformFile`; Qt taught `QFile` itself to
open `content://` URIs. Every one of them also ships a demoted
path accessor — `TryGetLocalPath`, `URI.Path()`, `FullPath` —
documented as the last resort. (Flutter appears to be the exception and
is not: on Android its picker COPIES the file into the app cache so it
can hand back a path.) Avalonia is the sharpest precedent, because it
MIGRATED: version 10 returned paths, version 11 replaced them with the
storage provider, citing cross-platform consistency and sandboxing.

That consensus is correct FOR THEM and wrong for kaya, and the reason is
polyglot. Those frameworks are written in the language their apps are
written in, so "the framework reads the file" costs them one Stream
implementation. kaya would have to invent a file vocabulary in the C ABI
— read, write, seek, length, close, and an error taxonomy — and then
spell it eight times, once per binding, each a place semantics could
drift. Capability-passing instead REUSES eight mature file APIs that
already exist and are already idiomatic. For a single-language framework
core-mediated I/O is the cheap option; for a polyglot one it is the
expensive option. It is also the only choice consistent with wrapping
native things rather than reimplementing them, which this document
argues everywhere else.

WHAT MAKES IT POSSIBLE, measured rather than assumed:

- **Android** has no path in the universe — SAF resolves to a
  `content://` URI — but `ContentResolver.openFileDescriptor(uri, "r")`
  yields a `ParcelFileDescriptor` whose `detachFd()` returns the native
  fd AND detaches ownership. MEASURED ON THE EMULATOR, 2026-07-31 (API
  35), because the source design turns on it: the URI redeemed THREE
  times — twice on the picking thread, once on a worker — each time a
  fresh descriptor carrying the whole file, regular and seekable; `rw`
  and `w` both succeed where the intent carried
  `FLAG_GRANT_WRITE_URI_PERMISSION`. One divergence found and closed:
  a bare `w` does NOT truncate (O_WRONLY without O_TRUNC), so the
  write-truncating mode is asked for as `wt` or the same `FileMode`
  would mean two things on two platforms.
- **iOS** hands back a security-scoped URL. Permissions resolve at
  `open()` and the descriptor stays valid afterwards, so the core starts
  the scope, opens, and stops IMMEDIATELY. That is not a workaround: the
  scope is a kernel-tracked capability with a concurrency limit that
  leaks if held, so releasing it at once is the correct handling.
  MEASURED ON DEVICE, 2026-07-27 (iPhone 17 Pro, iOS 26.5.2, a 1 MB PDF
  picked from outside the app container), because the SIMULATOR CANNOT
  SEE THIS — it does not enforce the app sandbox at all, so every result
  there is vacuous (docs/traps.md). On hardware, with the guard that
  makes the rest meaningful:
    1. opening the picked path with NO scope is DENIED (EPERM) —
       enforcement confirmed, so nothing below passes for free;
    2. start, open, stop, then read: the fd reads fine — IT SURVIVES;
    3. mmap after the stop succeeds — RANDOM ACCESS IS REAL, which is
       the whole point of handing over a descriptor rather than bytes;
    4. re-opening BY PATH after the stop is DENIED (EPERM) — the path is
       not a durable capability, only the fd is;
    5. the URL object can re-acquire its scope and open again;
    6. `NSURLIsWritableKey` answers TRUE with nothing opened —
       writability is knowable before committing to a mode;
    7. `open(O_RDWR)` succeeds and a write lands, and the write
       descriptor OUTLIVES the scope exactly as the read one does. THE
       OPEN PICKER GRANTS WRITE. The published material says otherwise,
       repeatedly and confidently, which is why this is measured: the
       probe performs a NO-OP write (read a byte, seek back, put the
       same byte) so the capability is proven without editing the file.
- **macOS, Windows, GTK** give a path, which is a descriptor plus more
  freedom (reopen with different flags, `O_TRUNC` for save).

So on every host the core can hand over an opened capability with no
KERNEL-tracked obligation left behind — nothing to release later, no
scope held, no descriptor pinned.

WHAT THE DIALOG CAN SELECT, and how many capabilities that implies.

The request names ARITY and FILTERS; the result is ALWAYS A LIST. All
four backends do multi-select, each spelling the choice differently:
SwiftUI and AppKit take a FLAG (`allowsMultipleSelection`), GTK and
WinUI take a different METHOD (`FileDialog::open_multiple`,
`PickMultipleFilesAsync`), Android takes a different CONTRACT
(`OpenMultipleDocuments`). That is the ordinary shape — one field on the
wire, four spellings under it. Verified 2026-07-27 against the artifacts
this repo actually depends on rather than against documentation:
apple-sdk-14.4's SwiftUI `.swiftinterface`, androidx.activity 1.9.3,
gtk4 0.11.4, windows 0.62.2. The floor returns a one-element list for a
single pick; the sugar returns what the caller asked for — `open_file`
yields one optional file, `open_files` yields a list, the same record
underneath. Cancel is the EMPTY LIST, faithfully, because no platform
can confirm a zero-file selection. Filters ride the request as advisory
`(label, extensions)` pairs: every platform treats them as a default
view rather than a guarantee, so the guest still validates what it got.

THE DESCRIPTOR IS OPENED ON FIRST USE, NOT AT THE PICK. This reverses
the obvious reading of the capability rule above — "hand over an open
fd" seemed to mean opening at the moment of the pick — and multi-select
is where that reading breaks:

- a GUI-launched macOS app inherits launchd's soft limit of **256**
  descriptors. MEASURED 2026-07-27 by launching a bundle through `open`
  and having it read its own `RLIMIT_NOFILE`, because a dev-shell
  `ulimit -n` says 1048576 and is not what a shipped app sees. Apple's
  security scopes carry a separate ceiling of their own.
- so an eager pick of a photo-library-sized selection exhausts the app's
  descriptors BEFORE THE GUEST SEES THE FIRST FILE, and the failure
  surfaces in whatever unrelated code opens next.

The survey agrees, and the shape of its agreement is the useful part.
Every framework that DESIGNED for N returns a reference: Avalonia's
`IReadOnlyList<IStorageFile>`, MAUI's `IEnumerable<FileResult>`,
FileKit's `List<PlatformFile>`, SwiftUI's `[URL]`, Qt's `QStringList`.
The one eager multi-select found is Gio's `ChooseFiles`, which returns
`[]io.ReadCloser` ALREADY OPEN — and it is eager because its singular
`ChooseFile` was, not because anyone chose it for the plural; it also
documents a one-picker-at-a-time constraint the others do not need.
Fyne, the other eager one, never grew multi-select at all. Eagerness is
a shape that does not survive the plural.

WHAT THE MAINSTREAM RETURNS IS NOT A PATH, which is what makes deferred
opening consistent with the rule above rather than a retreat from it.
`IStorageFile`, `FileResult` and `PlatformFile` are framework-HELD
handles: the framework keeps whatever the platform needs alive and opens
on demand. Handing the guest a NAME and hoping it still resolves is what
measurement 4 forbids. Handing it a token KAYA CAN STILL REDEEM is a
different thing, and every platform supports it — the iOS URL
re-acquires its scope (measurement 5), Android URIs are persistable,
desktop paths reopen.

THE PICK RETURNS NAMED HANDLES; THE OPEN RETURNS THE CAPABILITY. Each
picked record carries a handle, a display name, and `local_path`.
Opening a handle takes a MODE and yields the descriptor and `seekable`
together.

THE MODE IS ON THE OPEN, NOT THE PICK, and it is what keeps re-opening
rare rather than routine. A descriptor's access mode is fixed by the
`open()` that created it and cannot be raised afterwards: `F_SETFL`
accepts the request, ignores it, and the write still fails EBADF
(measured). So an editor that will save says read-write ONCE and saves
through the same descriptor; nothing re-opens. What genuinely needs a
second open is narrower than it first appears, and worth naming so the
mechanism is not mistaken for a constant tax: RELOADING after another
program replaced the file (an atomic save renames a new inode over the
old one, so the held descriptor keeps showing stale bytes however you
seek), and a BROWSE-THEN-EDIT flow, which cannot open read-write
optimistically because that fails outright on a read-only location.
Three modes cover every platform: read, write-truncating, read-write.
Android takes them as the mode string of
`openFileDescriptor(uri, mode)`, WinUI as `FileAccessMode`, iOS and the
desktops as ordinary open flags.

THE OPENED HANDLE IS ONE `i64` WITH TWO SPELLINGS: a descriptor on
POSIX, a `HANDLE` on Windows. The semantics — you are holding an open
file the OS knows about — is uniform, and only the platform's name for
it differs, which is the carve-out shape the binding conventions allow.
This was once written down as deferred, to be bridged with
`_open_osfhandle`; that would have been a trap, because the fd it mints
is valid only inside the CRT that minted it, and Python, Go and the JVM
each bring their own. It would have worked for the Rust and C guests
and quietly broken the rest.

WRITABILITY IS DISCOVERABLE BUT NOT REQUESTABLE, on all four, and that
is what FORCES the deferred open rather than merely permitting it. NO
open picker anywhere in the roster takes an access mode. Verified
2026-07-27 by decompiling and reading, not by reputation: androidx's
`OpenDocument` contract builds a bare `ACTION_OPEN_DOCUMENT` intent and
sets NO URI-permission flags at all, and the platform offers no way to
ask that dialog for a writable document; WinUI's `FileOpenPicker`
exposes exactly `CommitButtonText`, `SettingsIdentifier`,
`SuggestedStartLocation` and `ViewMode`, and no access mode; the Apple
and GTK pickers likewise just pick. Every one of them can however be
ASKED, cheaply and without opening — `FLAG_SUPPORTS_WRITE` (2) in
`DocumentsContract.Document.COLUMN_FLAGS`, `NSURLIsWritableKey`,
`access::can-write`. The Apple half of that is measured, not inferred:
measurements 6 and 7 above answer the question with nothing opened AND
then prove the write really lands.

What follows is that an EAGER open would have had to GUESS a mode,
because the mode it should want is not knowable at pick time and not
requestable at any time. The deferred open is not the lesser evil here;
it is the only shape that does not guess. The price, stated plainly, is
that the open is fallible in ways the pick is not.

WHAT DOES NOT FOLLOW is a `writable` field, and the reason is a rule
worth stating on its own because it will come up again:

**kaya surfaces the platform's answer; it does not stand between the
guest and the error.** Opening a read-only document for writing FAILS,
in the guest's ordinary error idiom, and that is the correct outcome —
not something to pre-empt with a check kaya invents or a type split
kaya enforces. These are POSIX-shaped descriptors handed to people who
already know how to program against files. A GUI framework that tried
to make bad file code impossible would succeed only at making good file
code unidiomatic.

So the editor's flow needs no field: ask for read-write, and on failure
open for reading and show the badge. One call, the one it was making
anyway, and no window in which a separately-queried answer can go
stale. A pre-open `writable` would be a second route to the same fact
and a racier one. It waits for an artifact that genuinely cannot try —
listing two hundred picked files with per-file badges and opening none
of them — which the text editor is not.

The rule has a limit that keeps it from becoming an excuse. Surfacing
the platform's failure is right; MANUFACTURING A FALSE AFFORDANCE is
not. That is exactly why `local_path` is empty where re-opening does not
work: a path that EPERMs is not the platform's error being surfaced, it
is kaya handing over something that looks usable and is not.

`local_path` IS A RE-OPENABLE NAME, NOT A PATH — and the distinction is
measured, not fussy. iOS has a perfectly good-looking POSIX path for the
picked file, and re-opening it after the scope is released fails with
EPERM (measurement 4 above). A guest handed that string would branch on
"is there a path", succeed on every desktop, and fail on one platform at
runtime — the field added AS the escape hatch would become the sharpest
edge in the vocabulary. So the rule is not "the path where the platform
has one": it is EMPTY UNLESS RE-OPENING THAT NAME ACTUALLY WORKS, which
today means the three desktops, and neither phone.

`seekable` EXISTS BECAUSE THE TYPE IS NOT THE CAPABILITY. An Android
provider may hand back any of three shapes, and they are not
interchangeable: `ParcelFileDescriptor.open` on a locally cached copy
(an ordinary seekable file), `createPipe`/`createSocketPair` for a
streaming provider (a stream — no seek, no `mmap`, and `getStatSize()`
returning -1 is the platform's own tell), or
`openProxyFileDescriptor`, whose callback is offset-addressed
(`onRead(long offset, ...)`, `onGetSize()`) and which is therefore
SEEKABLE even though the bytes arrive from the provider on demand. A
guest that assumed one shape would meet the others as a runtime error
on one platform, which is the failure mode this project exists to
prevent.

So a remote file is not automatically a stream, and this is the answer
to whether ordinary file APIs mean anything against a cloud URI: they
always do, and `seekable` is which subset applies. What it does NOT
promise is SPEED — an `mmap` over a proxy descriptor pages in over the
network. That is an NFS mount by another name, it is the platform's
business rather than kaya's, and programmers already have habits for
it.

And it rides the OPEN rather than the pick because that is the only
place the answer exists. Nothing short of opening an Android fd reveals
whether it seeks, so a pick that reported `seekable` would have to open
every selected file just to fill the field in — reintroducing the
descriptor storm the previous point exists to avoid. Deferring it is not
a compromise: the sugar wants the answer exactly when it must choose a
type, which is at the open, not before.

AND IT SURVIVES THE RULE THAT KILLED `writable`, which is worth saying
because the two look alike. Writability is settled by the open the guest
was making anyway, so reporting it separately duplicates a call and adds
a staleness window. Seekability is not: the guest already HOLDS the
descriptor and must choose between `mmap` and streaming, and the only
way to try is a seek that fails, on a platform where a failed seek is
ambiguous. So this is the platform's volunteered answer arriving where
trying is awkward, not kaya inserting itself between the guest and an
error it was going to get anyway.

TWO TIERS, and this is where the divergence is absorbed. The FLOOR — the
wire records and the C guests — carries those fields verbatim. The
SUGAR tier gives each language its own idiom, and uses `seekable` to
decide WHAT IT RETURNS rather than exposing it as a flag: Go hands back
a value satisfying `io/fs.File` that implements `io.Seeker` only when
the platform said so, and the caller's comma-ok assertion is then
correct BY CONSTRUCTION rather than by luck. Most of the roster already
has the predicate as a first-class idiom — Python's `seekable()`, C#'s
`CanSeek`, Haskell's `hIsSeekable` — so surfacing it their way is not an
invention. One readable stream everywhere, random access where the
platform really has it, and no app code shaped by which host it is on.

THE SELECTION IS KAYA'S OWN STRUCTURE, NOT AN ADOPTED ONE — iterate it,
open an entry, that is the whole surface. The tempting alternative was
to hand each language its native filesystem abstraction, and the survey
says why that fails: four of the five frameworks studied INVENTED a type
(`IStorageFile`, `FileResult`, `PlatformFile`, `URIReadCloser`) because
.NET and Kotlin have nothing to adopt. Across kaya's eight, exactly one
language has a real, well-known filesystem abstraction (Go's `io/fs`);
C#'s `IFileProvider` is outside the BCL, Python's `Traversable` is
stdlib but obscure, Java's `FileSystemProvider` is a thirty-method SPI
plus a URI scheme, and Swift, Rust, OCaml and Haskell have none at all.
Adopting where possible would make the API different in kind in one
language and invented in the other seven.

`io/fs` also cannot express the primary operation, which settles it
rather than merely arguing it: `FS.Open(name)` takes NO mode, because
`io/fs` is read-only by construction and has no write side. An
abstraction that cannot say "open this for writing" cannot be the
interface to a dialog whose point is choosing what to open and how. Go's
selection may still SATISFY `fs.FS` as a secondary interface — that is
free, and it buys real interop with `fs.WalkDir`, `http.FS` and
`template.ParseFS`, all of which want exactly the read-only view. One
language gets a bonus; none gets a different design.

WHAT THIS DISSOLVES, worth recording because they looked like the hard
questions: FFI overhead per byte (there are no bytes crossing), sync
versus async I/O (the guest's own runtime owns it, and kaya's app thread
may block freely — see the threading model), and slurp versus chunked
reads (the guest chooses, per read). All three were artifacts of assuming
the core would move the data.

MEASUREMENT 5 IS WHAT THE HANDLE RESTS ON. A held URL re-acquires its
scope and opens again, so the handle is redeemable for the process
lifetime, which is what lets the pick defer the open at all. Android's
half of the same claim is measured too (the Android bullet above), and
it is what decided the shape of that platform's source: it holds the
URI and opens through the ContentResolver on every redemption, rather
than opening once at the pick and handing the descriptor over. The
second shape is simpler and needs no JNI, and it gives up exactly the
property this paragraph rests on — an already-open descriptor cannot be
opened again, which would have made Android the one platform where a
second `open` fails.

SAVE-BACK NEEDS NO SPECIAL MACHINERY, which measurement 7 is what
settles. The document the user opened can be opened `O_RDWR` through
the ordinary handle, the write lands, and the descriptor outlives the
scope like any other. So saving is the same call as opening with a
different mode — not a second grammar, not a pinned writable fd held
from the moment of the pick, and not the re-acquisition dance the
design was prepared to pay for. What remains genuinely different about
SAVE is creating a document that does not exist yet, which is why it
came second.

SAVE LANDED 2026-08-10 (`show_save_dialog`,
docs/save-plan.md, tools/scenes/save.steps): the picker's
request/result grammar unchanged, one destination or none because no
platform's save dialog names two, `suggested_name` that every platform
takes and none guarantees, and the result's handle opening with CREATE
— so a name the dialog invented yields an empty file on every host.
Android and iOS hand back a document that already exists; macOS, GTK
and Windows hand back a name for a file nobody has made, and the core
absorbs that rather than the guest or a fourth file mode.

Still deferred, each with a stated reason rather than for lack of time:
directory selection waits for an artifact that needs it;
BOOKMARK/PERSISTENCE machinery (reopening a picked file across app
restarts) waits for the recent-files artifact, ledgered 2026-08-17 with
its three platform spellings; and
EXPLICIT handle release waits for a caller who needs it, because an
unreleased handle holds a URL and a string rather than anything the
kernel counts — the resource that made eager opening untenable is
exactly the one a handle does not consume.

**THE SAFE SAVE (docs/rich-document-plan.md §4.1, RD14 A to RD16 A; built
2026-11-14).** A picked file also takes `save(bytes)`: the whole new
contents, blocking and safe from any thread like `open`, after which the
document holds exactly those bytes, or, if it failed, its old ones. One
call on every platform, a save-dialog destination included, because a
phone's picked file has no path a guest could rename over. On the desktops
kaya writes a temporary file beside the document, fsyncs it and renames it
over the name (`MoveFileExW` with `MOVEFILE_WRITE_THROUGH` on Windows). On
iOS it holds the security scope, coordinates the write `.forReplacing`,
writes into the item replacement directory for the URL, fsyncs and calls
`replaceItemAt`. Android has no rename, so it takes a persistable grant,
backs the document up into the app's own storage with a record of both
lengths and SHA-256s, overwrites through `wt`, reads the document back and
compares both, and deletes the backup, writing the old bytes back inside
the call when the overwrite or the check fails. Only there can a crash
leave a backup, and the next launch classifies it before the app's first
build: holding the old or the new bytes, it is deleted without a word;
holding neither, or no longer opening, it becomes one `backup_left`
occurrence to a process-level handler, which answers restore or discard.
kaya cannot tell a torn write from another app's edit, so it overwrites
nothing on its own. The floor is `kaya_save_picked` and
`kaya_answer_backup`; crates/kaya/src/safesave.rs holds the steps and
tools/check-safe-save.py their order.

### Navigation (ratified 2026-07-21)

A stack of scene roots inside one surface, exactly one visible; the
lifecycle verb is POP. The two questions that kept this out of phase
4 are answered:

- **The stack lives in the protocol, core-owned.** Back-sovereignty
  forces it: predictive back on Android means the SYSTEM drives the
  pop, including rendering the covered screen mid-gesture, and a
  guest-owned stack would put a guest round-trip in front of that
  animation — the stall predictive back exists to eliminate. The core
  owns per-window entry stacks; each backend hands its native
  navigator real state (SwiftUI `NavigationStack(path:)`, the Compose
  back dispatcher, a GTK/WinUI content stack) and reports the pop as
  an occurrence after the fact. Bindings mirror the stack the way
  they mirror mounted windows; guests carry no stack of their own.
- **Entries are retained until popped.** A pushed-under root stays
  alive — its widget ids remain valid, the guest can keep mutating a
  covered root (a list screen updating behind its detail screen is
  the canonical case), and predictive back has something real to
  peek at. Pop destroys the popped entry's tree exactly as
  destroy_window forgets its mounted tree: ids are never reused, so
  stale targets fail loudly. Covered = retained, popped = gone — one
  rule, both directions, no platform divergence.

The vocabulary. Entries share the surface-id namespace with windows —
one binding-side allocator, and `mount {window, root}` keeps its
shape; the target's domain grows from "windows" to "surfaces"
(generalize the TARGET of mount, not the tree):

- `push_entry {window, entry}`: push a new entry onto `window`'s
  stack (entry ids are guest-allocated in the shared surface
  namespace, below the internal bit — the create_window discipline).
  Materializes covered/incoming; mounting a root into it presents it
  — the create-hidden/mount-presents grammar windows already have.
- `pop_entry {window}`: programmatic pop of the top entry. Popping an
  empty stack is a loud scene error.
- `entry_popped {entry}`: the user's back affordance popped an entry
  natively — informational and post-fact, the window_closed
  precedent; the core's stack has already reconciled by the time it
  fires. A programmatic pop_entry does not echo here: its caller
  already knows (the destroy_window discipline — bindings fold their
  mirror at the call site).
- **Entry props are their own typed table** (`ENTRY_PROPS`: `title`,
  `intercept_back`), with a set_entry_prop duo mirroring
  set_window_prop — deliberately NOT the window-prop table plus
  runtime applicability checks. The tables are spec facts and the
  emitters' typed setters are the point: a wrong-surface prop dies at
  compile time in every binding rather than at the scene. `title`
  feeds the back affordance (the iOS back-button label, the desktop
  headers).
- **Back interception is the close-veto class transplanted.**
  `intercept_back` (Bool, default off), per entry: off = the platform
  pops natively with its full predictive animation; on = the back
  affordance emits `back_requested {entry}` and nothing pops until
  the app answers with pop_entry. This is Android's own model —
  OnBackPressedCallback is declared-ahead enablement, not
  veto-at-gesture-time — so an armed interception taking over the
  gesture is the platform's semantics, not a kaya carve-out; iOS
  spells armed as disarming the swipe recognizer, the desktops route
  the back button's click to the occurrence. POP stays user-sovereign
  except where the app explicitly armed the same opt-in class windows
  use for close.
- **Navigation handlers bind to the ENTRY, never to the app** — the
  request-bound alert precedent, ratified for entries 2026-07-22: the
  push site knows what popping ITS screen means, so the popped and
  back-requested handlers ride the push (chain methods, named
  arguments, or config-list attrs per language; Rust registers per-id
  on Messages, its alert spelling) and no guest ever inspects an
  entry id. entry_popped's registration is one-shot — an entry pops
  at most once (ids never reused) — and retires with the pop, taking
  the entry's back registration with it; back_requested's fires per
  request while armed. Registrations on programmatically-popped
  entries go inert harmlessly, the widget-handler discipline (click
  handlers on destroyed widgets are the precedent). App-global
  navigation handlers do not exist — and as of 2026-07-22 neither do
  app-global WINDOW handlers (see Close above): every lifecycle
  callback in the vocabulary now binds to the entity that creates it.
- **No capability gate** — the deliberate contrast with aux_windows:
  every host materializes a serial stack natively (Android's
  predictive back, iOS swipe-back, and on the desktops the
  header/toolbar back button — the System Settings /
  AdwNavigationView / NavigationView pattern), so there is nothing to
  advertise and nothing to reject.
- **Window-scoped from day one; no nesting.** push_entry carries
  `window`, so a stack inside a desktop auxiliary window costs
  nothing extra (the System Settings shape); phones only have surface
  0 anyway. One stack per window; entries cannot host stacks in v1.
- **Multi-pop is binding sugar, and the batch is the animation.**
  pop_to_root()/pop(n) lower to N pop_entry records in ONE
  transaction — the bindings know the depth from their mirror, and
  the transaction is already the protocol's atomic unit. The
  materialization obligation, stated here so it is not rediscovered
  as a bug: backends animate the NET stack change per applied batch,
  never per op. The platforms' own pop-to-root APIs
  (popToRootViewController, path.removeLast(k), popBackStack) exist
  precisely so a multi-pop plays one transition; per-op animation
  would be the observable divergence.

Harness: expect_entries, a `back` action verb driving the real
affordance per platform, and entry-targeted expect_title — all four
layers in both interpreters from the start, per the
interpreter-backend doctrine.

### Adaptive panes — ratified 2026-07-26 as list-detail, extended to a ceiling of three 2026-08-19 (docs/multicolumn-plan.md, all five questions ruled)

The size-class axis is in place, and this is its second lowering. The
surface that makes the axis pay is panes: a regular window showing two
or three of its stack's surfaces side by side where a compact one shows
one at a time.

**It is a PRESENTATION of the entry stack, not a new container.** A
window declares a pane CEILING; pane 0 is the window's base root, pane
*j* holds entry *j-1*, and the LAST pane always holds the TOP of the
stack — anything between the prefix and the top is retained and
covered, exactly as navigation already does. When fewer panes fit than
the ceiling asks, the visible panes are the LAST of them: the
shallowest sheds first, because the stack order IS the priority.
`push_entry`, `pop_entry`, `entry_popped` and `intercept_back` are
unchanged, and the compact collapse costs no new machinery because the
compact case IS the existing behavior.

The alternative — a `split` widget kind holding two children — was
rejected on the grammar rule this document already states: the three
lifecycle grammars are never mixed. A layout container that collapses
on compact must either PUSH its detail, which is a widget performing
navigation, or swap in place and grow its own back affordance,
duplicating push/pop/intercept_back one layer down. Both spend new
vocabulary to re-describe a stack kaya already owns.

The platforms agree at two panes, and three of the four say so in their
names. libadwaita's is `AdwNavigationSplitView` — one object that shows
sidebar and content side by side when wide and stacks them when narrow.
Apple unifies `NavigationSplitView` with `NavigationStack` and lets the
size class choose. Compose's `ListDetailPaneScaffold` carries a
navigator. Only WinUI's `TwoPaneView` is framed as pure layout, and its
NavigationView display modes are the size-class-driven sibling. This is
the 4/4 native intersection the admission policy asks for — and worth
distinguishing from the DRAGGABLE splitter it is easily confused with,
which is 2/4 and does not qualify.

THE THIRD PANE IS ADMITTED with Windows stated as the weak leg
(docs/multicolumn-plan.md Q2): Apple's three-column form, Compose's
`extraPane`, and GNOME's sanctioned nesting are native; WinUI composes
two nested `TwoPaneView`s whose `PanePriority` bits chain into the
declared order. On macOS — the one platform with no compact mode to
defer to — kaya's own minimum-width arithmetic decides how many columns
fit (Q3: the maintainer finds the native crush undesirable; the
minimums are the model's alone and are declared to NOBODY, because a
declared minimum becomes the window's floor and collapse can then
never fire).

The vocabulary:

- **`panes`** (integer, 1-3, default 1) at WINDOW prop slot 6,
  REPLACING the Bool it began as (Q5; churn is free): 1 is serial
  navigation, 2 the ratified list-detail, 3 sidebar/content/detail. A
  window, not an entry, because the stack is per-window. AN INTEGER IS
  A CAP and a cap is safe: `panes 2` on a wide display is honored, and
  a ceiling can only reduce, never force a pane onto a window too
  small for it. How many of the declared panes FIT is the platform's
  re-decision at every width; kaya spells no threshold in any unit.
- **A pane slot with no content still exists.** An empty stack on a
  regular window shows the leading pane and the platform's own empty
  trailing state; a ceiling of three with one entry shows root, the
  entry, and an empty slot. Building only occupied slots would swap
  containers on every push, losing state, animation and focus.
- **The back affordance is uniform by a computable rule**: visible
  exactly when popping the top would REVEAL a covered surface into a
  visible slot. Fully spread, the top covers nothing and the affordance
  is absent; collapsed, each pop reveals the surface beneath — the
  phone rule, which is where it came from.

The gate, and the reason `resize_window` belongs to this milestone
rather than preceding it: a verb that drives a transition no code
specializes gates nothing.

- **`resize_window`** drives the window's REAL resize — the path a user
  drag takes, not a model write — so the size class actually changes.
  Capability-rejected on phone hosts, the `create_window` precedent: a
  phone window has no size to command.
- **`expect_split`** reads THE ARM THAT ACTUALLY RENDERED, never the
  size class. Deriving it would make the assertion agree with the
  lowering by construction and it could never catch the defect — the
  lesson `expect_menu_presentation` paid for. Its bare form asserts the
  ASYMMETRIC invariant a shared scene can carry: a regular window must
  not be showing one pane while its stack holds two. The other
  direction is legitimate — what counts as wide enough is the
  platform's call, and a compact window is never asked to show two.
- **`expect_panes`** is its three-pane successor and names POSITIONS,
  not a count (`regular/0,1,2`; docs/multicolumn-plan.md D4): the
  defect it gates is a lowering showing the WRONG panes, and a count
  cannot see it. Every backend reads its wrapper's real arrangement —
  the NSSplitView's columns by width and hiddenness, the scaffold's own
  `ThreePaneScaffoldValue`, the nested views' four booleans or two
  Modes — never the declaration. Its bare form carries expect_split's
  invariant unchanged, and it is the only spelling legal inside
  400..1400, where the platforms' three-pane floors legitimately
  disagree (Material 1200dp, GNOME 860sp, WinUI's nest higher still) —
  the middle rung is deliberately unsampleable by a shared scene, and
  each lane's own gate holds its ladder.

Two further rulings, ratified 2026-07-27 with the wrapper adoption:

- **Each platform decides where one pane becomes two, and kaya does not
  draw that line.** The app declares `panes`; the presentation is
  the platform's answer — which is the same reason there is no prop for
  WHICH way it presents. The four thresholds legitimately differ
  (GNOME collapses below 400sp, Material's standard directive wants
  840dp, TwoPaneView ships its own default between them), so a shared
  scene may only assert a presentation at a width they all agree on;
  `tools/check-steps.py` enforces that band. The separate 600 that
  decides compact-vs-regular FOR MENUS is a different question and is
  not affected.
- **Back on a two-pane window pops only what covers something.** Back
  reveals what the top entry covers. In the split arm the FIRST entry
  covers nothing, so popping it would blank the detail pane; a second
  entry covers the first in that same pane, so it shows its back and
  pops (the maintainer, 2026-10-20, docs/media-player-plan.md M16 (9):
  the media player's album over Home). The three-pane arm keeps the
  earlier rule, no back while spread. This is the platforms' own rule —
  Compose's `canNavigateBack` reports false with both panes visible,
  and neither libadwaita nor NavigationSplitView draws a back button in
  an uncollapsed content pane. It must be REAL behavior rather than the
  harness verb declining out of politeness: the affordance is ABSENT
  from the screen, and the verb refuses to drive an affordance that is
  not there. Both halves are load-bearing — a backend that hid the
  affordance while its verb popped anyway shipped twice before this was
  written down, once on Compose and once on GTK.
- **The wrapper owns layout and gesture; kaya's core owns the stack.**
  Never mirror a wrapper's navigation history into kaya's entry stack.
  Tell the wrapper the ONE fact it needs — is a detail open — and let
  it report intent back. Anything more and the guest's pop and the
  widget's pop become two different truths. This is why
  `androidx.compose.material3.adaptive:adaptive-navigation` is
  deliberately not a dependency: its navigator owns a destination
  history. `ListDetailPaneScaffold` takes a caller-supplied scaffold
  value, which is what makes it usable without one.

### Sections (tabs) — ratified 2026-07-22

Tabs are a presentation context, not a widget: a fixed-ish,
app-declared set of PEER roots inside one surface, user-switched, all
retained — and the first grammar with no destruction semantics at
all. Switching is SELECTION, not lifecycle.

The ratified shape:

- **Sections are surfaces.** `add_section(window, section)` declares a
  section into a window; section ids share the guest-allocated
  surface namespace with windows and navigation entries, and `mount`
  targets them like any surface. The set is append-only (the
  select-options precedent): nothing removes a section, because this
  grammar has no destruction verbs by design. Every section's root is
  retained while covered — a signal write to a hidden section is
  observable on switch-back.
- **Selection follows the echo doctrine.** The user's switch emits
  `section_selected(section)`; a programmatic `select_section` is
  configuration and never echoes. Bindings register the handler
  per-section at declaration (`on_selected` riding `add_section`) —
  handlers scope to their creator.
- **SECTION_PROPS** (the ENTRY_PROPS pattern): `title` (Str),
  `icon` (Blob, the blob channel — a tab bar without icons is not the
  platform's real thing), and `symbol` (the semantic icon name, added
  2026-08-16 BESIDE the Blob rather than instead of it — see "Icons
  want names, not bytes"). The one presentation that draws no symbol is
  GTK's sidebar, stated under "Stated platform divergences" in Binding
  conventions.
- **Presentation is a WINDOW prop**, `sections_presentation`
  (enum: `auto | bar | sidebar`), declared beside the sections it
  presents — scoped to the hosting window (the GROUP is the unit; no
  platform mixes per-section presentations), never app-global, and
  ADVISORY per the width/height precedent: honored where the platform
  has the idiom, resolved to the nearest thing otherwise, ignored on
  the phones where physics decides (bottom bar regardless).
  ABOVE FIVE SECTIONS A PHONE FALLS BACK TO ITS OWN OVERFLOW IDIOM
  (ratified 2026-09-05, off the task manager's seven-section captures):
  iOS's More tab, which UIKit already supplies, and Android's navigation
  drawer, which Material prescribes past five destinations and kaya
  does not yet lower — the drawer arm is on the ledger with its
  trigger, since the app that found the gap took five sections instead.
  A root list of lists, the Things and Reminders shape, is the better
  iPhone answer and a presentation of its own; ledgered, not ruled.
  `auto` resolves to each platform's dominant sections idiom:
  the bottom tab bar on iOS (TabView) and Android (M3 NavigationBar),
  toolbar tabs on macOS (TabView), NavigationView left on Windows,
  the header-bar switcher on GTK (GtkStackSwitcher over GtkStack).
  `bar` resolves to the horizontal spelling (macOS toolbar tabs,
  NavigationView top mode, header switcher); `sidebar` to
  NavigationSplitView / NavigationView left / GtkStackSidebar.
- **Navigation stacks become per-surface.** Sections are surfaces and
  push_entry targets a surface, so pushing INTO a section falls out
  of the same generalization mount made; each section carries its own
  stack, and the back affordance routes to the ACTIVE section's
  stack. Back never switches sections — at stack-empty it does the
  platform default. On Windows that affordance is NavigationView's own
  back button alone at the pane's top left, the pane toggle hidden
  while the pane is expanded and shown only in the collapsed modes
  (the Windows 11 Settings shape; stock NavigationView stacks the two,
  which the maintainer refused 2026-09-05), and a sectioned window
  seats its initial focus in the section's content, not on the pane.
- **Observations**: `expect_sections N` (count from the real
  control), `expect_section "title"` (the ACTIVE section's title from
  the platform's own selection state), `select_section` driven
  through the real switcher, and a retention assertion (write to a
  covered section, switch, observe). THE STACK VERBS FOLLOW THE ACTIVE
  SURFACE (2026-09-05, tools/scenes/tasks.steps, the first scene to push
  inside a section): the implicit `expect_entries` and `back` read and
  drive the selected section's stack when the window has sections —
  the stack the platform's own back routes to — and `window#N` names a
  surface, window or section, explicitly. A window-level push in a
  sectioned window is presented nowhere on macOS (the sidebar body has
  no window stack), so an app pushes onto the section the row came
  from (`push_entry_in`). No capability gate — every platform has a
  sections idiom.

Deliberately excluded, reaffirmed: DOCUMENT tabs (browser/editor
user-created, closable, reorderable tabs) are not sections. Their verb
is CLOSE, their count is dynamic and they drag between windows, so they
are their own grammar, below.

### Documents (document tabs) — ruled 2026-10-28 (docs/doctabs-plan.md)

A window may hold DOCUMENTS: an ordered set of surfaces, one ACTIVE, each
closable through a veto the app may arm, reordered by the user, and moved
by the user into a native window of its own where windows exist. The
presentation is each platform's own (AppKit's window tabs on the Mac,
AdwTabView and AdwTabBar on GNOME, WinUI's TabView, a list of open
documents on the phones) and the app never says which.

- **Documents are surfaces.** `add_document(window, document)` appends one
  in the shared surface namespace and `mount` fills it; the first added is
  active, `select_document` makes another active and never echoes, and
  `close_document` forgets the tree, as `pop_entry` does. DOCUMENT_PROPS
  are `title`, `tooltip`, `dirty` and `intercept_close`; the window's
  `new_document` draws the platform's "+".
- **A torn-out tab is a new kaya window** (Q1, ruled 2026-10-28 as option
  C). The platform makes the native window (AppKit after the fact, GNOME's
  `create-window` and WinUI's tear-out during the drag); the core names it
  with the highest free id below the safe-integer bound (an id every
  binding can hold), the documents move into it keeping
  their ids, and `documents_detached(source, window, documents)` tells the
  app, which declares that window's chrome and regions with the code it
  used for the first and binds its handlers there. A drag into another
  existing window reports `document_moved(document, window, index)`. So a
  window with documents is one native window with one strip, and its
  active document is its selected tab.
- **Close has two forms** (docs/doctabs-plan.md §1.5): a document's own
  close (its tab, Close Tab, a phone row) emits `document_close_requested`
  when armed; a native window's close emits ONE `documents_close_requested`
  listing what it shows when any of them is armed, so the app asks one
  dialog at a time. A window left with no documents closes (Q2); the
  process ends when no window holds documents, which is how an app agrees
  to quit by closing its last document.
- **Shared regions** (§1.7, the maintainer's revision of Q3): a window with
  documents may declare a region at an edge (`leading`, `trailing`,
  `bottom`) that every document shares, filled like any surface, one
  instance per window. On the Mac kaya MOVES the one view into the
  selected tab window, restoring focus and the caret a turn later
  (measured); elsewhere it sits beside the tab view. On a phone a `bottom`
  region sits under the document and a `leading` or `trailing` one shows
  in the documents list above its rows.
- **Walls**: a window has sections or documents, not both, and no stack
  or panes with documents (Q8); `dirty` is the documents', never the
  window's.
- **Observations**: `expect_documents`, `expect_document`,
  `expect_document_dirty`, and the drives `select_document`,
  `close_document`, `new_document`, `move_to_new_window`,
  `close_native_window`, all off the platform's tabs or list.

### Protocol shape

`mount(root)` today is the degenerate case — mount into the one
implicit primary window, target 0. Phase 4 generalizes the TARGET of
mount, not the tree: the spec grows presentation-context objects and
their lifecycle events, additively. The widget vocabulary, the eight
bindings' scene construction, and the geometry gates do not move.

## Menus and the command vocabulary (ratified 2026-07-23)

Navigation answers WHERE AM I: serial stacks whose chrome follows the
active place. Sections answer WHICH PEER AREA: retained roots selected
through platform tab/section chrome. Menus answer WHAT CAN I DO RIGHT
NOW: VERBS, never places. Activating a leaf command fires exactly one
occurrence and closes the menu. An item never hosts content, owns a
stack, or participates in layout; a submenu only groups verbs. A
context menu is the same command vocabulary scoped to a NOUN — what
can I do to this thing — with a different anchor, not a second kind of
menu.

One item vocabulary has two anchors:

- **The window anchor** is that window's command catalog. It rides the
  window construct under the window-attribute unification rule; it is
  not a widget in the scene root. Each desktop exposes the full
  catalog through native menu chrome. Phones adapt the same catalog
  into their existing top chrome, so there is no menu capability and
  no unsupported-host branch.
- **The widget/node anchor** attaches a context catalog to a live
  widget or a stamped template node. The platform supplies its own
  gesture — right-click on desktops, long-press on phones — and
  stamped node activations carry the copy's key path, because those
  keys identify the noun. Context items have no shortcuts: a shortcut
  requires a window catalog as its native dispatch home. Entry and
  TextArea, the editable text controls, reject context attachment in
  v1; their native edit menus remain backend dress.

A node-anchored catalog is ONE item tree shared by every stamped copy,
built in the live zone before the template, so its labels are the
items' own. A label that must say something about the row — Like on one
song, Unlike on the next — is a property of the ATTACHMENT, declared in
the template beside it: `context_label(node, item, field)` names a
string field of the row's record, the core resolves it per copy (the
drag payload's bound fields' rule, docs/dnd-plan.md §4) and sends the
copy `context_label_node(widget, item, label)` after its attach and
whenever the field changes, and each backend draws that copy's menu
with its own label (docs/media-player-plan.md M26, ruled 2026-10-26).

The window lowering is deliberately platform-shaped:

| Host | Native lowering |
|------|-----------------|
| macOS | The key Kaya window's catalog occupies the process-global menu bar; changing key Kaya windows changes the presented catalog and shortcut target. The SwiftUI interpreter materializes Kaya-owned native `NSMenu` items through its AppKit bridge: the pinned SDK's `CommandsBuilder` has fixed-arity `buildBlock` plus conditional builders but no `buildArray`, so it cannot express append-at-any-time top-level catalogs. A catalog menu whose title names a system menu already on the bar (File, Edit, View, Window, Help) MERGES into it: the catalog's items first, then a separator and the system's own items, less any the catalog supplies by title, by standard-command role or by chord; a system item anywhere on the bar holding a chord the catalog claims is hidden too. Every other catalog menu is a menu of kaya's own, placed after the last catalog menu and never before Edit. One title appears on the bar once (ruled 2026-10-27, docs/deferred.md). |
| Windows | The catalog is a real in-window `MenuBar` in window chrome. |
| Linux | The catalog is a real window menu bar backed by the platform menu/action model. |
| iOS | Two arms on the size class. REGULAR (iPad): the platform's own system menu bar, built through `UIMenuBuilder` — SwiftUI's `.commands` cannot express an append-at-any-time number of top-level menus, since CommandsBuilder has no `buildArray`. Same-titled menus merge into the system's as on macOS, and a chorded leaf is a `UIKeyCommand`, so a hardware keyboard reaches it. COMPACT: the entire catalog from an adaptive trailing More/ellipsis menu in the existing top/navigation bar, with promoted actions as trailing bar actions. The build runs on both — on iPhone it feeds the hardware-keyboard HUD — and only the VISIBLE arm keys on the size class. |
| Android | The entire catalog is available from the top app bar's overflow; promoted actions become app-bar actions. |

The glyph, exact capacity, grouping chrome, and whether a nested menu
cascades or drills in are dress. In compact presentation, top-level
grouping nodes become labeled groups in overflow; one nested `menu`
level survives, while a nested `radio_group` remains inline with the
platform's checkmark idiom. The declaration does not prescribe
Android's vertical ellipsis on iOS or otherwise style the trigger.

macOS's About and Quit entries and the standard Edit menu are also
dress: the backend supplies them with zero Kaya API, preserving native
responder behavior such as Command-C in text controls, until the app
declares an Edit of its own, which merges into it (the table above). Kaya declares
no SwiftUI Settings scene, so no phantom native Settings item appears.
Settings/Preferences has no placement role in v1. An app may author an
ordinary `Settings…` action in its own catalog, but native
Settings-menu placement waits for the role vocabulary below. Dress can
also arrive INSIDE an authored menu when their titles coincide: macOS
inserts its own Enter Full Screen item into a menu titled `View` as
that menu is displayed. The insertion is display-time and never enters
the catalog — the model, the paths, and the harness see exactly the
items the app declared.

### Items, properties, ids, and occurrences

Menu items have their own guest-allocated id space and counter
(`c_menu_item`) and a distinct handle type in every binding that can
express one. They are not widget, node, or surface ids. Handler tables
are keyed by item id and remain separate from the other dispatch
tables. The kinds are:

| Kind | Meaning |
|------|---------|
| `menu` | A neutral grouping node, at bar level or nested as a submenu. |
| `action` | A leaf command emitting `menu_activated`. |
| `toggle` | A stateful leaf reusing the Checkbox contract. |
| `radio_group` | A grouping node and Choice-contract state owner; its selected option is an integral index. |
| `radio_option` | A labeled option belonging to a radio group. |
| `separator` | Native grouping chrome with no label or handler. |

A `radio_group` is admissible in every anchor or menu-child slot that
admits a `menu` grouping node. Every top-level window entry is
therefore a grouping node (`menu` or `radio_group`). At bar level a
radio group materializes as a top-level menu whose options use the
platform's checkmark idiom. Nested inside a menu it materializes
inline — a Picker, action-target group, RadioMenuFlyoutItem group, or
radio rows according to the host. Paths follow the semantic tree
directly: `"Sort>Date"` addresses option `Date` in group `Sort`, and
`"Sort"` addresses that group's `value`.

The allowed edges are closed. A window bar accepts `menu` and
`radio_group`. A context anchor accepts a root `menu`, `radio_group`,
`action`, `toggle`, or `separator`. A `menu` accepts those same five
kinds as children; a `radio_group` accepts only `radio_option`
children. Actions, toggles, radio options, and separators accept no
children. Every other anchor or parent/child edge is a root error.

`MENU_PROPS`, separate from widget, window, entry, and section props,
is:

| Prop | Wire kind | Contract |
|------|-----------|----------|
| `label` | Str | Required except on separators; constant or signal-bound. |
| `enabled` | Bool | Defaults true; constant or signal-bound. |
| `checked` | Bool | Toggle only; signal-bound in both directions under the Checkbox contract. |
| `value` | F64, integral | Radio group only; the selected option index under the Choice contract. |
| `icon` | Blob | Optional; the app's own art, drawn in chrome promotion when the item declares no `symbol`, and ignored where native menu dress has no icon. |
| `symbol` | Enum | Optional; the semantic icon name, drawn from each backend's own symbol set. Const-only like `icon` beside it, which stays for app-specific art. |
| `primary` | Bool | Defaults false; action only; the chrome-promotion hint — the top bar on a compact host, the toolbar on a desktop one (see "Chrome promotion and `primary`"). |
| `shortcut` | Str | A normalized shortcut spelling; any window-anchored LEAF command — action, toggle, or radio option. |
| `role` | Str | A standard-command role from the closed vocabulary; action only. |
| `keyboard_bar` | Bool | Defaults false; a top-level window `menu` only; const-only. Where there is a software keyboard, the bar above it carries the menu's items while a textarea of that window is edited; the menu stays where the catalog puts it everywhere (docs/phone-format-plan.md §2). |

State follows the echo doctrine without a new exception. User
activation emits; programmatic `checked` and `value` writes are
configuration and remain QUIET; `enabled` and label writes emit
nothing. `menu_activated(item)` represents either selecting an action
or invoking its shortcut — the affordances share one occurrence and
one dispatch path. `menu_toggled(item, bool)` carries the new toggle
state, and `menu_value_changed(group, index)` carries the selected
radio option. Node-anchored context versions additionally carry the
stamped key path using the `on_click_node` encoding.

Handlers scope to their creator. `on_activate` rides an action,
`on_toggle` a toggle, and `on_select` a radio group; no binding exposes
an app-global menu dispatcher. One menu item is one command identity
in v1. Items cannot be shared between anchors or parents, and there is
no reusable `Action`/command object behind them.

Topology is append-only and live: items may be created and appended at
any time, while all applicable props remain mutable. An item may
acquire exactly one parent or anchor and ids are never reused. There
is no removal operation in v1.

### Shortcuts and root policy

A shortcut is a normalized string parsed in exactly one place in each
binding's generated layer, never at individual call sites. The
portable modifiers are `primary`, `shift`, and `alt`; `primary` means
Command on Apple hosts and Control elsewhere. The strict key floor is
one ASCII alphanumeric (`a` through `z`, `0` through `9`) or one member
of the closed named set: `enter`, `escape`, `delete`, `f1` through
`f12`, `left`, `right`, `up`, `down`, `comma`, `period`, `slash`,
`backslash`, `minus`, `equal`, `leftbracket`, `rightbracket`.

Punctuation is NAMED rather than spelled with the character itself, for
the same reason `enter` is: a name keeps the wire spelling clear of
characters the step grammar and menu paths already use. Each name
denotes the UNSHIFTED US position, and the host binds its own key code
and draws the chord its own way, so an app asks for what macOS shows as
Command-plus by spelling `primary+shift+equal`. There is no `plus` key.

The binding parser accepts ASCII case variants and any ordering of the
modifiers before the final key, then emits lowercase canonical wire
spelling with modifiers ordered `primary`, `shift`, `alt`, key — for
example `primary+shift+s`. Whitespace, repeated modifiers, aliases
such as `ctrl`/`cmd`/`option`, and multiple or missing keys are
invalid. The core validates that the wire spelling is already
canonical and rejects it otherwise; it never rewrites guest data. The
C floor therefore documents and emits the canonical wire form and
receives the same root errors as every generated binding.

The intentionally strict, later-relaxable floor protects ordinary
typing and native dismissal:

- `shift` is valid only when `primary` or `alt` is also present;
- an ASCII alphanumeric or punctuation key requires `primary` or `alt`,
  so bare `s`, `shift+s`, and bare `comma` are invalid;
- named keys may be unmodified, but `shift+enter` is invalid under the
  same modifier rule; and
- `escape` is a recognized spelling but is invalid whether unmodified
  or combined with any modifiers because it is the platforms'
  universal dismiss key.

Scene construction rejects every malformed or inapplicable item at
the root, before a backend can choose its own behavior. The policy
also rejects:

- duplicate normalized shortcuts inside one window catalog (the same
  chord in separate windows is valid);
- the strict cross-platform reserved union `primary+q` and `alt+f4`;
- a non-canonical wire spelling or a key outside the closed floor;
- a shortcut anywhere except a window-anchored leaf command (a
  grouping node or separator carrying one is a root error, as is any
  context-anchored item);
- `primary` or `role` on a non-action, a role on a context-anchored
  item, or a second item claiming a role another already holds;
- a role value outside the closed vocabulary;
- an anchor or parent/child edge outside the closed kind grammar;
- depth beyond bar > grouping node > one nested grouping node > leaf;
  a context anchor may hold root items plus at most one grouping-node
  depth. Thus `bar > radio_group > radio_option` and
  `bar > menu > radio_group > radio_option` are legal, while another
  grouping node is not;
- a second parent or anchor for an item; and
- context attachment to an editable text control (`Entry` or
  `TextArea`).

Each rejection is a deterministic scene error with a `#[should_panic]`
test. The reserved union does not grow, and the modifier floor does
not loosen, by implementation accident.

### Standard commands

A command may declare itself a STANDARD command with `role`, from a
closed vocabulary: `settings`, `cut`, `copy`, `paste`, `undo`, `redo`
(crates/kaya/src/scene.rs's MENU_ROLES; tools/check-roles.py holds
every backend to that line). The declaration
is uniform and what the host does with it is the host's business —
macOS shows the settings command in the application menu, where users
press Command-comma to look for it, and every other host leaves the
item exactly where the app declared it. This is the same shape as the
phone-promotion hint: one uniform bit, lowered per platform, inert
where it does not apply.

The three clipboard roles do the other thing a role can do: they hand
the item's BEHAVIOUR to the platform. Such an item lowers to the host's
own command, acts on the FOCUSED widget, emits no occurrence of its
own, and configures its own enablement — kaya computes that from what
the clipboard offers and what the focused widget declared it accepts,
rather than handing the app a signal to compute it with. See the
Clipboard section for why copy of a selection has to be a command at
all. `undo` and `redo` (added 2026-08-04) are that same gesture layer
one tier deeper: they act on the FOCUSED widget first — a text widget
whose native stack has something to give answers before the core's
ledger does — and configure their own enablement from that same
question, which is why they are roles and not app-authored actions.

Two rules keep the vocabulary from becoming a placement grammar. One
item per role per app, judged at the root: the host that relocates a
role has exactly one slot to put it in. And `settings` never invents a
chord — an app that wants Command-comma spells the shortcut too, so
every host answers the same key. The five editing roles are the other
case: they ARE the platform's command, and the platform's command has
a chord its text controls already answer, so an item that spells none
shows the host's own (Command-Z and Shift-Command-Z on Apple hosts,
Ctrl+Y for redo on Windows, Ctrl+Shift+Z on GTK). On macOS and iOS the
item binds it, since it replaces the system item that held it; GTK and
WinUI only draw it, and the focused control keeps the key (ruled with
the menu merge, 2026-10-27). A role is the only thing that can move
an authored item into dress-owned chrome, which is why it stays this
small; roles beyond those six wait for the trigger recorded under the
deliberate cuts.

macOS keeps the item addressable where it was DECLARED: paths, reads,
and activation all resolve through the model, so a scene written
against `File>Settings…` works on every host regardless of where the
chrome shows it.

### Chrome promotion and `primary`

Read this with "Form factor and adaptivity". The policy below is
correct, and its TRIGGER — once written as a platform test (desktop vs
phone) — is now the window's size class. "Compact" below means a
compact window, not a phone, and a regular-width iPad is not compact.
The restatement is APPLIED, not pending; the policy itself never moved.

With no hint, regular windows render the full catalog and compact
windows place the entire catalog in overflow. `primary: true` asks a
host to promote an action into whatever chrome that window has, as a
real native action: the top bar on a compact host, the toolbar on a
desktop one. The host
promotes the first *k* primary actions in catalog preorder: top-level
grouping nodes in menubar-append order, then each node's children in
append order, depth-first. Creation time is irrelevant. *k* is the
platform's own idiomatic capacity, and the rest stay where that
platform keeps the remainder — the overflow menu where there is one,
the menu bar on hosts that carry the whole catalog there anyway.
The promoted set recomputes on every catalog mutation, including a
structural append or `primary` prop change. A later append under an
earlier node may therefore displace an item, deterministically on
every host. This is advisory like initial window size: the catalog and
every command remain reachable regardless of capacity.

One bit, one meaning, five hosts. The promoted action is the SAME item
it was declared as — promotion confers no second identity, no separate
handler table and no ordering of its own — so nothing here is a toolbar
grammar. There is no toolbar construct, no placement knob, no capacity
knob and no chrome style: the modern bar geometry is what HAVING the
bar produces on every desktop, which is why this needs no styling
vocabulary at all (docs/chrome-plan.md C2, ratified 2026-08-16).

### Where a platform cannot say it

Two limits are recorded rather than papered over. Neither changes what
a program means or what it emits; each is stated once, here, instead
of being re-decided per binding.

- **A disabled grouping node's own header is never grayed.** Every
  command under it is inert on every host — the AND of its own flag
  and its ancestors' reaches each leaf — but the header that opens it
  still looks live. GTK's menubar is the binding constraint:
  `GtkPopoverMenuBarItem` binds only the model item's label, so a
  bar-level header has no sensitivity to bind at all. macOS is asked
  for it (the segment's holders carry the effective flag) and AppKit
  declines: the main menu is dress-owned and keeps its automatic
  enablement, the same validation that keeps Command-C alive in text
  controls. Rather than gray the header on the hosts that can and
  leave the rest behind, the behavior is uniform: the menu opens
  everywhere, and every command inside it is visibly unavailable.
- **A context menu cannot be presented programmatically, so the
  harness resolves context items through the model.**
  `UIContextMenuInteraction` offers `dismissMenu` and
  `updateVisibleMenu` and nothing that opens one; SwiftUI's
  `.contextMenu` hands out no `NSMenu` on macOS either. `context_open`
  and the `menu_activate` after it therefore resolve the anchored
  catalog in the interpreter's model and land in the same activation
  path the real gesture takes — one emit, one occurrence, one dispatch
  table. The window catalog and its shortcuts stay real chrome: the
  Kaya-owned `NSMenu` walk and `performKeyEquivalent`.

### Deliberate cuts and admission triggers

- **Shared command identity across anchors** waits for an artifact
  needing one command's enablement shared between its window and context
  placements. That is the responder-chain/target problem; v1 does not
  pre-solve it.
- **For-stamped menu items** wait for a dynamic command collection
  such as Recent Files.
- ~~**`bind_field` labels on context items** wait for a stamped row whose
  command label must derive from row data.~~ ARRIVED 2026-10-26 with the
  music app's Like / Unlike (docs/media-player-plan.md M26): the per-copy
  label above, `context_label` in all nine bindings.
- **Merging authored items into native text-control menus** — GTK
  extra-menu and UIKit edit-menu APIs — waits for an app that needs
  both its own command and the native editing commands on one control. The text editor's Format menu is such an app (2026-10-27); the phones
  carry it on the keyboard bar instead (`keyboard_bar`), and the
  selection-menu half is RULED a later slice on all five hosts (docs/phone-format-plan.md §5).
- **A GTK hamburger presentation hint** waits for an artifact showing
  that the default bar is the wrong Linux idiom; if admitted, it is a
  presentation value, not a separate menu grammar.
- **Item removal** waits for a command lifetime shorter than its
  owning window/widget; **context-item shortcuts** wait for a portable
  native dispatch home.
- **Roles beyond the six** (close-window, About) wait for an artifact
  needing their placement and lifecycle semantics. About, Quit, and the
  standard Edit menu remain dress meanwhile. The responder-chain edit
  roles were the named example under this trigger and ARRIVED: `cut`,
  `copy` and `paste` with the clipboard milestone (2026-08-02), `undo`
  and `redo` with the undo one (2026-08-04).
- **Punctuation keys beyond the closed set** (semicolon, quote, grave,
  and the numeric-keypad keys) wait for an artifact. The set admitted
  in v1 covers the common chords — settings, zoom, comment, and
  bracket navigation.
- **A toolbar grammar is not on the roadmap.** It is admitted only if
  an artifact demands semantics that adaptive menu promotion cannot
  express. ANSWERED 2026-08-17, and the answer was that no grammar was
  needed: what the artifacts wanted was DESKTOP PRESENCE, which
  adaptive menu promotion expresses exactly — `primary` grew its
  desktop lowerings and nothing else moved (no record, no prop, no spec
  hash, no binding spelling). App-declared toolbar ORDER remains
  unadmitted under this same trigger; promotion order is catalog
  preorder. See "Chrome promotion and `primary`" above and
  docs/chrome-plan.md.

## Clipboard (ratified 2026-08-02)

The full argument, the probe results and the build order live in
docs/clipboard-plan.md. What follows is the shape and the reasons that
outlive the milestone.

### A clip is not a string

Every host models the clipboard as ONE item available in several types,
with the consumer taking the richest it understands. kaya's set is
closed — `text`, `html`, `image`, `files` — plus `custom(id, bytes)` as
the escape hatch.

Closed because the lowering per representation is not a rename but real
work only kaya can absorb: `CF_HTML` mandates a header carrying byte
offsets, Android's `ClipData` cannot carry image bytes at all and needs
a `content://` provider, and files are three unrelated encodings
(`CF_HDROP`'s struct, `text/uri-list`, file URLs). An open MIME map
would push all of it onto guest authors in eight languages. A closed
set is also what lets a gate check every backend against every case.

`custom` round-trips verbatim and kaya does nothing clever with it. The
id reaches each platform's own registry unchanged — a UTI on Apple,
`RegisterClipboardFormat` on Windows, a target atom on X11 and Wayland,
a MIME type on Android. The id's grammar is MIME-SHAPED: it contains a
slash, is lowercase, and carries no spaces, validated at the root. The
slash is a measured platform charge, not taste: GDK's serving path
interns the requested type as a mime type and a slashless id is
ADVERTISED BUT NEVER SERVED — every reader can see it, no reader can
get it, with no error anywhere (docs/clipboard-plan.md §5b finding 4).
Lowercase because GDK canonicalizes case on the same path, and an id
that surfaces lowercased on one platform and verbatim on four others
is a divergence. No other platform objects: macOS round-trips a
slashed id byte-identically through the lane's own foreign reader
(measured), Windows registers any string, Android wants a mime type
anyway.

### Copy takes a record. Paste returns a sum.

You offer many and you receive one, and the shapes say so. A record
makes at-most-one-per-kind structural instead of a runtime duplicate
check; a sum makes it structural that four of five fields would always
be empty on the receiving side.

kaya DERIVES NOTHING between representations. Whether list bullets
survive html-to-text is the app's decision, and a bad auto-derivation
silently degrades every paste into a plain field. The one exception is
a file list, which also gets the platform's own text rendition of the
paths: universal convention, no judgment in it.

The wire order is DESCENDING CLIP VALUE — custom (16), files (8), image
(4), html (2), text (1) — which is descending richness and is
preference order on every host that has one. A backend offers the
values in the order it reads them and is right.

### Reading is a request, not a property read

Every platform is converging on "reading is a user-authorised action":
iOS 16 prompts for another app's content, Android returns nothing
without focus, Wayland delivers no offer to an unfocused client. So
`read_clipboard` is a request answered exactly once, on the alert's
grammar, and an EMPTY answer covers denied, absent, unfocused and
nothing-we-accept alike. The guest is not told which, because the
platforms deliberately do not say.

macOS is the measured exception: it does not prompt (2026-08-02, macOS
26.5.2, bundled and unbundled alike).

### Gestures are commands. Content is data.

kaya has no selection READ — `select_range` moves a textarea's
selection, and by the no-mirror-reads doctrine nothing reads one back —
so an app cannot construct the payload for "copy the selected text"
itself; only the widget knows what is selected. Copy of a selection is
therefore necessarily a COMMAND, and Paste is its mirror; they live in
the standard-command vocabulary.

The data layer (`copy`, `read_clipboard`, `on_paste`) is for overriding
that default and for targets with no native behaviour.

THE PASTE SPLIT: a widget that declared what it `accepts` takes the
content itself, through its paste hook; one that declared nothing gets
the platform's own insertion and reports it through the ordinary change
path. A plain text editor writes none of this and works.

### Acceptance is per-widget, and it is a list

Whether Paste should be live is the INTERSECTION of what the clipboard
offers and what the FOCUSED target accepts — a search field wants plain
text, a rich editor also wants images. Every platform asks exactly this
of the focused target (`canPerformAction` on Apple, and Android's
`setOnReceiveContentListener` takes the accepted MIME types as an
argument ON THE VIEW).

`accepts` is a space-separated ACCEPT LIST — the closed kinds by name
plus any custom ids — and not a mask, because a mask can name four
things and nothing else. A custom format that could be written and
never accepted would be an escape hatch that only opens outward, and
round-tripping an app's own data is the whole reason to have one.
`read_clipboard` takes the same string.

The focus restriction is not a problem here, which is worth writing
down because it looks like one: Wayland and Android only let you know
while you are focused, and you only NEED to know while you are focused,
because that is the only time your menu can open.

### Files are the file dialog's capability

`text/uri-list`, `CF_HDROP`, `public.file-url` and `ClipData.newUri`
are all "a reference to a file the receiver may open" — exactly what
the picker returns and what `kaya_open_picked` redeems. One capability,
two doors, and the bytes never move through kaya in either.

The two channels spell it differently on purpose: a guest names a file
by the handle it can open, a backend needs the platform's own
reference, and the core resolves one to the other at lowering, where
the picked table lives.

### Deliberately out

- **Lazy rendering.** What needs it is images and files, and file
  references already solve it by never moving bytes. It would add a
  callback the platform can block on, arriving on the app thread at a
  moment kaya does not control.
- **Multiple items per clip.** iOS, macOS and Android support it;
  Windows, X11 and Wayland do not. One clip, with "three files" living
  INSIDE one representation.
- **The X11/Wayland PRIMARY selection.** No analogue on the other four
  targets, so it would be a Linux-only verb.

## Notifications (docs/tasks-s3-plan.md, landed 2026-09-08)

One grammar in all nine bindings, spelled as each binding spells its
alert: `show_notification(id)` with a title, a body and an `at`, bound at
the show to ONE result handler that retires when the result arrives —
`activated` when the user opened it, `refused` when the platform would
not take it — and `cancel_notification(id)`. The id is the app's own
(a task's, a message's), reused to replace and to cancel; no dismissal is
reported, because no platform reports one reliably. `at` is a UNIX time
handed to the OS scheduler where one exists — Apple's calendar trigger,
Android's exact alarm into a manifest receiver, Windows' scheduled toast,
a systemd user timer on Linux — so the post fires with the app closed;
0 posts now, and the core rewrites a past instant to now, since the
schedulers disagree about one. The app's identity — name, mark and
reverse-DNS id — is declared once in the asset root's manifest and read
by the core and by each build (the mac wrapper bundle, GTK's application
id, Windows' AUMID), spelled in no guest.

Whether THIS process can post is a runtime bit in `capabilities`, granted
before the app thread's first read: a bundled process on macOS, always on
iOS, `areNotificationsEnabled` at attach on Android, a registration on
Windows, and on Linux only where the desktop will remember the post and
relaunch the app for its click — GNOME's own registry or the notification
portal served by any backend. Where nothing will, the bit is false and a
post is `refused`: the floor is no resident process and no inert click,
not a banner that leads nowhere.

**The harness reads the platform's record and drives the platform's tap
where a test can reach it.** `expect_notification <id> "<title>"` reads
what the platform says it DELIVERED — the centre's delivered list, the
active notifications, the toast history by tag, the session daemon's
record — never kaya's memory of what it posted, and `expect_no_target`'s
rule (a target is a live widget) is what a reminder that opens a screen
leans on. `notification_activate <id>` is a real tap on Android (the
runner opens the shade and taps the row by title) and on Linux (the lane's
daemon invokes the default action over the bus). On macOS, iOS and
Windows it enters the backend's own activation path one step past the
tap, and that carve-out is stated here once: macOS and Windows have no
programmatic tap, and the iOS simulator's shade will not activate a
notification by any route (docs/traps.md). A scheduled post is not in
any delivered list, so the scenes exercise the post-now route; the
scheduled routes are measured by hand and named on the ledger.

**A tap after the app has exited reaches the app** (docs/tasks-s9-plan.md).
The platform starts the process through its own door — the centre's
delegate on macOS and iOS, the content intent on Android, the portal's
action on Linux, the COM activator on Windows — and that launch is handed
to the core as the same `notification_result` a running app would have
received, queued when it arrives before the app thread exists. A
relaunched process never called show, so the one-shot registration cannot
exist and the app registers a process-level activation handler beside it;
the id is the app's own, which is what lets it map the tap back to the
thing the reminder was about. macOS and iOS have no programmatic tap, so
the lanes exercise the app's handling through the same funnel the delegate
uses and the OS's own relaunch is measured by hand and recorded — the
carve-out already stated for `notification_activate`, one step further.
The harness continues a scene in the relaunched process: a `relaunch`
line ends act one, the core consumes the marker act one left before the
app thread exists, and the runner joins the two verdicts as one leg.

## App data and preferences (docs/tasks-s4-plan.md, rulings taken 2026-09-09)

Two stores, because every platform teaches the split and its surfaces
key on it (backup rules, `defaults`, the Settings bundle): the app's DATA
is a SQLite database the guest keeps through its language's own binding
in the directory `app_data_dir()` answers — Application Support/<id> on
macOS, Documents on iOS, the files directory on Android, `$XDG_DATA_HOME/
<id>` on Linux, `%LOCALAPPDATA%\<id>` on Windows — and kaya answers the
directory and nothing else, since a kaya database API in nine bindings
would be a worse SQL than any of theirs. The app's SETTINGS are a typed
key-value store, `prefs()`, on the platform's own backing: `UserDefaults`
on macOS and iOS (the plist `defaults` reads), `SharedPreferences` on
Android (the file Auto Backup restores), and kaya's own keyfile under
`~/.config/<id>` and `%LOCALAPPDATA%\<id>` on the two desktops that have
no convention worth adopting. ONE semantics in all nine bindings: string,
i64, f64 and bool, each get taking a default and answering it when the
key is absent OR holds another type (the platforms disagree — one
coerces, one throws — and neither is the rule); a set is durable when it
returns; keys under `kaya.` are kaya's own and a guest write to one is
refused by name, in the binding's own idiom, with one sentence in all
nine (`kaya: preference key "<key>" is reserved (the kaya. prefix is
kaya's own)`) before the floor call, which refuses it again; an empty key
is refused the same way, and so is `app_data_dir()` asked before the
platform has handed one over (Android before attach), which the floor
reports as a zero length and every binding turns into the one refusal
rather than an absent value a guest cannot plan around. Two spellings
are on the record: Haskell's `Prefs` record fields carry a `pref` prefix
(a record field is a top-level selector there and the module already
exports the collection's `remove`), and OCaml's handle is a record of
closures because its module system has no value to hand back. Kaya uses the reserved keys for WINDOW MEMORY: the
desktops remember a window's frame across launches and restore it before
the first frame, clamped onto a screen that still has it, with the
`remember_frame` window prop the opt-out and the phones inert.
UNDER THE HARNESS both stores are scratch — a preference file and a data
directory under the leg's state home, never a name among the user's own
preferences — emptied by the process that
starts a scene's first act and kept by the process a relaunch marker
adopts, which is what lets `relaunch launch` (the plain door: the same
artifact started the way a user would, no notification) measure
persistence, and `expect_pref` reads the platform's own store back rather
than the core's memory.

## App links (docs/app-links-plan.md, built 2026-09-09)

A URL the platform hands to the app instead of a browser opens the app
on the thing it names. THE APP DECLARES ROUTES, NOTHING ELSE: a pattern on
the handler it already has — `link("task/{key}", |params| Msg)` in Rust
and each language's idiom for the other eight — and the core matches
every incoming URL against the declared patterns ONCE, handing the
handler its captures as the language's string map; the handler then does
what a click does. The pattern rides the wire on a `declare_link_route`
record and a malformed or repeated one faults at apply with the whole
sentence, so no binding parses a pattern or spells a reason — one author,
nine bindings, zero parsers. A link arrives whether the app was running
or was started by it (the early queue delivers one that lands before the
app thread exists), and a URL no route took is announced by the core
naming the patterns it tried — unless the app declared the catch-all
`*`, a route matched last whose one parameter is the URL, which is how an
app answers every other link without a second registrar. THE SCHEME DEFAULTS
TO THE DECLARED ID (a reverse-DNS string is a valid scheme and unique by
construction), so the manifest needs nothing new; `[links] scheme`
overrides it and `[links] hosts` declares web links, which the build
generates into every artifact and no lane drives, since verification
needs a served domain. Each platform's door is its own: two on macOS (the
delegate for a launch, the raw Apple event for a running app), `onOpenURL`
on iOS, the single-task activity's intent on Android, GApplication's
`open` over D-Bus on Linux, and on Windows the App SDK's protocol
activation with the instance redirection — where an app that declares no
route claims no scheme and takes no instance key, because every kaya app
claims the same scheme and a pooled lane runs many at once. That last
fact is the one every lane had to meet: a scheme claimed by more than one
installed app resolves silently to a chooser or a pick, so each lane
targets its own guest (the bundle on macOS, the package on Android, the
leg's own desktop entry on Linux, the sole claimant on iOS, the leg's exe
read back on Windows). The harness drives both halves: `open_link`
through the platform's own open from inside the process, and
`relaunch link` through the cold door every lane can push.

## Session restoration and durable file references (docs/restoration-plan.md, built 2026-11-18)

An app comes back the way the user left it when the platform says this
launch continues the last one, and starts fresh when the user dismissed
it. TWO OWNERS, SPLIT BY WHO HOLDS THE STATE. kaya restores presentation
on its own, keyed by `a11y_id` within a window's scope: a textarea's caret
and selection and a named `For`'s top row, re-applied through the app's own
ops after the transaction that mounts the widget unless that transaction
commanded the widget itself, a `For`'s row held until its key arrives. The
app restores its model through a session store with the preference store's
four types and walls (`session()`, `window_session(id)`,
`document_session(id)`), read before the first build, and `restored()`
answers fresh, resumed or recovered. The core records each window's shape
(its documents in order, the active one, the selected section, the
navigation depth) and hands it back through `restored_windows()`; the app
recreates what it wants with `.restore(saved_id)` on the window or document
builder, the primary window is adopted without a call, and a scope nobody
took is discarded at the first idle after the first build. WHETHER TO
RESTORE IS THE PLATFORM'S ANSWER, read at the save point: the Mac's
`NSQuitAlwaysKeepsWindows` (true resumes; false or absent starts fresh), a
session id carried by SwiftUI's `@SceneStorage` on iOS, where the first
store read waits for it, and by the activity's saved state on Android; GTK
and WinUI have no rule and always resume. kaya's Mac windows are never
AppKit-restored (`ApplePersistenceIgnoreState`), since SwiftUI reopened aux
windows for ids the guest never allocated. The file (`kaya-session/` in the
app's data directory, `no_backup` on Android) carries a session id, is
written at idle and at each platform save point, is bounded at 256 KiB, and
a second live process (an advisory lock) starts fresh and writes nothing;
`restoration`, `restore_version` and `restore_always` are identity-manifest
keys, because the store is read before any transaction. A DURABLE
REFERENCE is a picked file's text token, `kaya-ref1:<platform>:<payload>:
<check>` within 8 KiB: a bookmark on macOS and iOS, a persisted URI grant
on Android, the path on GTK and Windows. `redeem` answers a picked handle
or a refusal (missing, revoked, provider gone, foreign naming the platform
it came from, or the cap of 128, counted durably), and `forget` releases
it. The harness drives `relaunch resume` and `relaunch fresh` on every lane
(docs/restoration-plan.md SR15 says which doors are the platform's own and
which are a runner's knob), `expect_restored` reads the answer, and
tools/check-restore.py holds every facet's report on every backend. What the
build settled beyond the rulings is the plan's §9.

## Accessibility (the universal props, landed 2026-07-25)

Native widgets ARE the accessibility tree (see the Accessibility case
analysis under Case analyses) — but "for free" is a claim, and a claim
needs a gate. Three props and two harness verbs are what turn it into a
matrix fact.

**The props are universal.** Every widget kind carries both, and that is
the whole design decision:

- `a11y_id` — a stable authored key that assistive tooling and UI
  automation address the widget by, NEVER spoken.
- `a11y_label` — what an assistive client SPEAKS for it.

A third prop, `a11y_hint`, says what ACTIVATING the control does. It is
the one accessibility prop that is NOT universal, and the reason is the
platforms' own definition rather than a gap in the lowering: Apple
defines `accessibilityHint` as describing the result of performing an
action, and Android's author-supplied hint IS an action's label (the
click action's, which TalkBack speaks as "double tap to <label>"). A
hint therefore needs an activation to describe, so the root admits it on
the ACTIVATION KINDS ONLY — button, checkbox, select, radio — and
rejects it elsewhere rather than letting it reach four backends and
silently miss the fifth. Authored text is a VERB PHRASE ("save the
draft"): VoiceOver speaks it as written and Apple forbids naming the
gesture, while TalkBack prefixes its own, so only that form reads
correctly on both. Adjustable and editable kinds are a deliberate cut —
their Android route is a different action's label — and wait for an
artifact.

They are deliberately separate: an automation key is not a spoken name.
Leaving the label unset keeps whatever the platform DERIVES from the
control's own content — a button's caption, a checkbox's caption, a
label's text — and setting it overrides that, so a control that already
reads well needs nothing. Empty means unset everywhere: writing `""`
would SILENCE a control that had a perfectly good derived name, which is
the opposite of what an app asking for accessibility wants.

Containers take them too, and that is the point of "universal": a named
container is a GROUP to an assistive client — a landmark in the tree —
and its children stay individually reachable. Naming one is how an app
declares it a group, and every backend needs a different step to make
that true (SwiftUI needs the container made its own element with
`children: .contain`; GTK must promote GtkBox from GENERIC to Group;
WinUI gives an unnamed Grid no automation peer at all).

**The verb reads the platform's own tree, never kaya's model.**
`expect_ax <target> "<role>/<name>"` resolves a target to its authored
identifier and then asks the PLATFORM what it publishes. Reading kaya's
model would make the scene agree with itself and prove nothing. The
`role` half is a closed set — `button`, `label`, `field`, `checkbox`,
`slider`, `image`, `progress`, `combobox`, `group`, `heading`
(joined 2026-08-12 with the styling pass, the one role-tier value with
a real-tree observable on every platform), `datetime` (joined
2026-09-04 with the pickers: a date or time chooser, whichever
components it shows — macOS publishes one AXDateTimeArea role for
both, so one normalized name is what every platform can agree on;
docs/datetime-plan.md P4. What each platform PUBLISHES for it, measured
the same day: macOS the role itself; iOS a `UIDatePicker` with NO
traits, so its class classifies it; WinUI `Button` for a
CalendarDatePicker and `Group` for a TimePicker, so the automation
peer's own class name is the discriminator, as the heading role's
level is; Compose an EditText with no picker `Role` in compose-ui
1.7.5, so the node carries kaya's picker semantics property; and GTK
4.18 a `grouping` that no property can qualify — it drops
ROLE_DESCRIPTION on the bus — so the AT-SPI reader names the composed
root kaya built, by object identity and never by the target's kind.
The last two are the closed set's name for what the platform CAN say,
the way AXScrollArea reads as `group`), `unknown` — which
NORMALIZES the platforms' own vocabularies so one shared scene reads the
same everywhere. Two rules keep it honest:

- A role only one platform can produce is normalized DOWN to the
  coarsest one they all publish (macOS's AXRadioGroup and AXScrollArea
  and UIA's List are all `group`), because a name only one backend can
  say is a name no shared scene can assert.
- `combobox` earns its place the other way: every platform HAS a chooser
  role and only the spelling differs (AXPopUpButton, a UIButton owning a
  menu, `Role.DropdownList`, AT-SPI and UIA ComboBox).
- Anything kaya has no name for reports `unknown` rather than a guess.
  An honest "the platform said something else" is a finding; a guess
  hides one.

**How each backend reads, and what correspondence it offers.** These
differ for real reasons, and each cost a measured discovery. The hint
rides each platform's own slot for it — `.accessibilityHint()` (AXHelp
on macOS), the click action's LABEL on Compose, GTK's `Description`
property, `AutomationProperties.HelpText` on WinUI — read back through
`expect_ax_hint`, its own verb because `expect_ax`'s `<role>/<label>`
spelling is byte-frozen in every scene:

| backend | read | correspondence |
| --- | --- | --- |
| macOS | the AXUIElement CLIENT API against our own pid. The server-side NSAccessibility protocol is for SETTING accessibility; a server-side walk returns nil for every identifier. The tree is built LAZILY — the harness announces itself with AXEnhancedUserInterface/AXManualAccessibility, which is what an assistive client does. THE RULE THAT ACTUALLY BINDS: for your OWN pid the call sends no message — it short-circuits into AppKit and runs INLINE on the calling thread — so it must be made ON THE MAIN THREAD, and a messaging timeout cannot bound it. (A timeout was the first diagnosis and it changed nothing; see docs/traps.md, "Reading your OWN process's accessibility tree runs INLINE".) | identity (`accessibilityIdentifier`) |
| iOS | UIKit publishes in-process, but SwiftUI materializes NO accessibility elements until an assistive technology attaches — the same laziness as macOS, spelled differently. The harness flips the AX runtime's automation switch (what XCUITest, KIF and EarlGrey all flip) and the tree appears. Identifiers come off the ObjC selector: SwiftUI's elements are not UIViews and do not conform to UIAccessibilityIdentification. Roles come from a TRAIT BITMASK plus the element's class, so the specific signals must be weighed before `.button` — a toggle is a button that toggles, a chooser is a button that owns a menu. | identity (`accessibilityIdentifier`) |
| Android (Compose) | the MERGED semantics tree. Compose hands a service the UNMERGED nodes plus merge instructions and the SERVICE merges, so `createAccessibilityNodeInfo` — the obvious call — returns a pre-merge node no client sees as such. Roles come from Compose's own `Role`, falling back to the class name for the controls it classifies without one. | identity (`TestTag`) |
| GTK | AT-SPI, over the bus, as a real client. GTK exposes no getter for accessible properties — the accessible surface IS AT-SPI — so an in-process read would only return kaya's own writes. | ORDINAL: GTK publishes no settable accessible id below 4.22 (the widget name does not surface as one). kaya's `kind#index` resolves a widget, and the widget's rank among the widgets publishing the SAME bus role is the ordinal to ask for — the bus tree is not kaya's tree (every button contains a Label node; an entry's internal text widget is hidden; an unmapped popover publishes nothing). |
| WinUI | the real UIA peer, created on demand exactly as a client walking the tree would. | per-kind registry index |

**Where a platform fights an authored name.** GTK's name computation
reads the LABELLED_BY relation before the label property, so a control
that points a relation at its own content outranks the app: a named
select read back as its selected option. The lowering drops that
relation when it authors a name — the uniform semantics is that an
authored label WINS, and the spelling of "wins" is per platform.

**The carve-out worth stating plainly: this read is IN-PROCESS.** Every
backend answers the verb from inside the app — through the client API
on macOS, the materialized element tree on iOS, the merged semantics
tree on Compose, the automation peer on WinUI. GTK is the exception
that proves the rule: it has no in-process accessible surface at all,
so its read goes out over the AT-SPI bus and is the only one that is
literally a separate client.

Android is where that costs the most fidelity. The highest-fidelity
read there would be out-of-process — `adb shell uiautomator dump` from
the runner — which is the exact analogue of AXUIElement, AT-SPI and
automation peers, and it would need `testTagsAsResourceId` because
UiAutomator cannot match on anything else (which is why Appium and
Detox users all enable it; it is mainstream practice, not a hack). It
is not what kaya does, and the reason is architectural rather than
technical: scene steps are interpreted IN-PROCESS by each backend's
interpreter, and moving one verb out to the runner would break that
uniformity for one platform (scenes are shared verbatim). So the merged
semantics tree is what Compose asserts against, and it is one step
removed from what a service would compute for itself.

Per-platform correspondence already varies this way by design —
identity on macOS, iOS, Compose and WinUI, an ordinal over same-role
nodes on GTK — and the table above says which each offers. The claim
the scene proves is uniform; the distance from the assertion to a real
assistive client is not, and that is the honest statement of it.

**The conformance scene** (`tools/scenes/a11y.steps`, every guest
language) asserts every widget kind, both halves — DERIVED names where a
control has a caption, AUTHORED names where it draws nothing readable —
and that a named group's children stay individually reachable. All five
backends produce byte-identical strings.

## Brand identity and the styling ceiling (landed 2026-08-12 to 2026-08-16)

Everything admitted below shipped on all five platforms: the accent
slot, the semantic `role` tier and the window `inset` (`55f1873`,
2026-08-12), the per-container `inset` beside it (`5e650a0`, same day),
macOS yielding to a declared accent (`efcfcc7`, 2026-08-12), the brand
applied at every root rather than the primary one (`d94e66f`,
2026-08-16), the twenty symbol names (`c94da13`, 2026-08-16) and the
brand typeface (`31ace6b`, 2026-08-16). docs/styling-plan.md is the
working record. The section keeps its admission voice on purpose —
"ADMITTED" is what each verdict WAS, and the argument for the ceiling is
what outlives the milestone.

The dressed control floor answers one question — what should a *button*
look like — and answers it well: backends normalize, there is no styling
API to call, and per-platform chrome differences are the Zen Garden
point. It does not answer the other question an app has: what should
*this company's* app look like. "Zero styling API" refused both when it
only needed to refuse one, and native apps that are not Electron
demonstrably do carry brand.

Three things get called styling, and they take three different verdicts:

- **Brand identity** — accent, typeface, icon set, logo. App-level, a
  handful of slots, set once. ADMITTED, below.
- **Semantic emphasis** — this button is destructive, this label is a
  heading. Per-widget, closed value set, never a raw value. ADMITTED as
  the `role` grammar the menus milestone already established.
- **Arbitrary per-widget appearance** — a background color on one
  button, a corner radius, a padding override. This is what the dressed
  floor exists to refuse, and it stays refused. Admitting it makes each
  platform stop flowing like itself, which is the whole bet.

The load-bearing fact is that the brand slots are not kaya inventing a
design-token system. Every platform in the roster already has one and
expects an app to fill it: SwiftUI takes the `AccentColor` asset and
`.tint()`; Material 3 derives its whole color-role scheme from a brand
source color through a documented custom-brand flow; libadwaita exposes
`--accent-bg-color` and says explicitly that apps are free to override
the system accent; WinUI takes theme dictionaries. Symbol sets are the
same shape — SF Symbols, Material Symbols, Adwaita icon names, Fluent
icons.

**The WinUI trap.** `SystemAccentColor` is NOT overridable, despite the
documentation saying it is (microsoft-ui-xaml#6394). The working route
is to override the DERIVED accent brushes — `AccentFillColorDefaultBrush`
and its siblings — in `ThemeDictionaries` at startup. A lowering that
sets `SystemAccentColor` silently does nothing, which is the worst
failure shape: it compiles, it runs, and it is ignored.

**Typeface substitutes the family, never the scale.** Apple's system
fonts get Dynamic Type and Bold Text automatically and a custom font
must reimplement that through `UIFontMetrics`; Material's scale is in
`sp` for the same reason. So a brand typeface changes the family while
the platform keeps the size, weight, and metrics that `role: title`
means. The semantic-role tier is therefore not an alternative to brand
fonts — it is the PRECONDITION that makes them safe.

**Icons want names, not bytes.** The current `icon` prop is a Blob, and
a blob is the wrong primitive for a STANDARD icon, for two reasons that
are both independent of file format. The platforms draw the same concept
differently — share is a box-with-up-arrow on Apple and a three-node
graph on Android, and no single asset is right on both. And platform
symbol sets metric-match the text beside them (SF Symbols track weight
and baseline; Material Symbols carry weight/fill/grade axes) while a
blob has no such relationship. The admission is a small closed set of
semantic names mapped per backend — the `role` trick again. The Blob
stays for genuinely app-specific art. (SHIPPED 2026-08-16: the `symbol`
enum, twenty names, on menu items and sections, with each backend
mapping it to its own catalog — SF Symbols, Material Symbols, Adwaita,
Fluent. The ids are append-only forever, since they are wire values in
eight generated bindings.)

**The app's OWN mark is the case that sentence carved out, and it is a
blob (`set_app_identity`, the Windows depth landed 2026-08-18;
docs/app-identity-plan.md is the ratified record).** No semantic name
exists for a company's logo, no platform symbol set contains it, and no
per-platform redraw is right, because the whole point is that it is the
same mark everywhere. So an app declares two things about itself — the
name it goes by and one PNG — and every platform shows both by its own
route: the Dock on macOS, the taskbar, alt-tab and caption on Windows,
the launcher and window switcher on Linux, the launcher on Android and
the Home Screen on iOS. The record is `set_brand_typeface`'s shape
verbatim, walls included: declared once, before the first mount, an
empty declaration refused, the bytes never inspected by kaya's core, and
`UndoVerdict::Refused` because identity is not state.

Two things make it more than a slot. **One PNG goes in and each
lowering converts** — an HICON on Windows, an `NSImage` on macOS, a
`GdkTexture` on Linux — with no `.ico`, no `.icns` and no per-platform
artwork on the wire; the per-platform transforms that genuinely matter
(mac's margin grid, Android's adaptive layer pair, iOS's mask) are
packaging-time work a runtime slot could not serve anyway. And **the
source of truth is a FILE, not a call**: the packaging manifest
(`guests/assets/identity.toml`) names the app and names the icon beside
it, the build reads that file, and the running app sends the same file's
bytes. A build step needs the identity before any program has run, so it
cannot come off the wire — and five routes reading five different files
is how "the icon is the icon everywhere" gets broken quietly. That last
sentence is a gate rather than a hope: `tools/check-app-identity.py`
holds every hand-written copy of the name and the path level with the
declaration, and DECODES the mark's own pixels against the byte-frozen
`expect_app_icon` string the shared scene asserts, so an asset swapped
without moving the expectation fails there instead of on five lanes at
once.

**Why a runtime call at all, when most of what a user calls "the app
icon" is packaging.** Windows is the answer, and it is not a special
case so much as the clearest one: kaya is a LIBRARY loaded into someone
else's process in six of its eight languages, so a build-time `.ico`
inside kaya's own artifacts could never reach `python.exe`, `java.exe`
or `dotnet.exe`. Windows' documented fallback for a window with no icon
ends at the HOST PROCESS's icon, which means with no runtime call the
Python guest wears the Python icon and the Java guest the JVM's. One
runtime call from libkaya reaches all eight identically, which is
exactly what invariant 1 asks for.

**And the observation is of the picture the PLATFORM is holding.** An
icon read has three tiers and only the third is worth shipping: echoing
kaya's model is worthless, echoing back the property just written proves
only that the call did not throw, and a read of the artifact the shell
will draw is the one that fails when the conversion failed.
`expect_app_icon` reports four sampled quadrant CENTRES of that artifact
— on Windows, `WM_GETICON` on the real HWND, decoded to pixels. Four
colours rather than a hash, because a hash cannot survive the
per-platform conversion this design promises while four unmistakable
colours can; centres rather than corners, because a rescale blurs a
quadrant boundary and never the middle of a flat field. The vendored
mark (`guests/assets/icons/kaya-mark.png`) is built so no platform's own
default can equal the expectation — the vendored typeface's argument,
one asset over.

Note what is *not* the reason: tinting. Tinting is a template/mask
operation on the alpha channel (`NSImage.isTemplate`, `.alwaysTemplate`,
Android's `ColorFilter`, `BitmapIcon.ShowAsMonochrome`, GTK's symbolic
icons), and a single-color raster tints perfectly well. Vector art buys
resolution independence, which is a separate open question — see the
ledger.

**Per-platform values, uniform vocabulary.** A brand color often needs
tuning per platform, because one hex does not carry the same contrast
against Material's tonal surfaces as against an Aqua window. Letting a
slot take a per-platform value keeps the vocabulary uniform and varies
only the value: no per-platform guest code, no extra toolchain, no
divergent semantics. That is admissible, and it is a different mechanism
from an escape hatch.

A native-view escape hatch for APP AUTHORS stays rejected for the reason
it always was: per-platform guest code in eight languages plus each
platform's toolchain on the developer's machine, breaking the
cross-platform promise per widget. The escape kaya does have is lowering
tier 2 — interpreter-internal, invisible to apps, kaya's to write. The
two are routinely confused and are not the same mechanism.

**The ceiling, stated deliberately.** A brand tier this size serves a
company that wants its app to feel like theirs on each platform. It does
not serve an app whose identity IS its interface, which will outgrow the
ceiling on macOS first. That app builds from scratch, and that is the
intended outcome rather than a defect: the bet is that enough
cross-platform surface plus just enough branding makes kaya the path of
least resistance for everyone else. Recording the ceiling here means it
was chosen rather than discovered.

## Form factor and adaptivity

RATIFIED AND SHIPPED (the axis moved 2026-07-25; list-detail became its
second lowering 2026-07-27). kaya's adaptivity USED TO BE keyed on
PLATFORM — compile-time `#if os(iOS)` branches, and this document's own
compact-overflow rule written as "desktops render the full catalog and
phones place the entire catalog in overflow." That axis was wrong. The
correct axis is the window's FORM FACTOR, resolved at runtime, per
window.

The defect that proved it: iPadOS 26 gives iPad apps a real system menu
bar — swipe down from the top edge or hover a trackpad, with third-party
apps free to populate it — alongside real windowing. The menus lowering
gated on `#if os(iOS)` and routed the whole catalog into a trailing More
overflow in the top bar, so on a current iPad a full command catalog hid
behind a phone affordance while the platform's own menu bar sat empty.
That is fixed: `KayaMenuFormFactorChrome` reads the live horizontal size
class and takes the system menu bar on regular, the More toolbar on
compact, and the bar itself is built through `UIMenuBuilder`.

Every platform in the roster already had the concept, and kaya now reads
all four: SwiftUI's horizontal size class, Compose's `WindowSizeClass`
(compact / medium / expanded), libadwaita's `AdwBreakpoint`, WinUI's
adaptive triggers (kaya's readings: `horizontalSizeClass` on SwiftUI,
`LocalConfiguration.screenWidthDp` and Material's pane directive on
Compose, `AdwBreakpointBin` on GTK, the client rect on WinUI). Apple's
own `Table` is the model to copy — on a
compact horizontal size class it hides the headers and collapses to a
single-column list, automatically, which is exactly the one-vocabulary,
richer-where-the-idiom-fits shape argued for elsewhere in this document.
Adopting the platforms' size classes is not inventing an adaptivity
policy; it is declining to invent one.

The rule: **an adaptive lowering keys on the window's size class, never
on the operating system.** A phone is a compact window, an iPad is
usually a regular one, and a small window on a desktop is compact — one
code path serves all three. `primary` stays advisory exactly as
specified; what changes is which host treats itself as compact.

This has a harness consequence, and a good one. A size-class lowering
means one scene renders different structure at different window sizes,
which the byte-identical-expectations doctrine must account for.
`resize_window` is that gate and it ships: it drives the real
size-class transition and the scene re-asserts on the far side, so
adaptivity is a matrix fact rather than a claim. Where a host cannot
resize — a phone or tablet owns its own surfaces — the lane supplies the
size class by picking a DEVICE instead, and the scene carries only
assertions true at every width (see "Adaptive panes").

## Threading model and protocol

- The invariant, uniform across platforms: exactly one UI thread runs all
  native-widget code and the core's dispatcher; app logic runs on a
  separate thread; the only bridge between them is the transport below.
  What varies per platform is who provides the UI thread. On macOS and iOS
  it must be the actual process main thread (thread 0), so the core takes
  over `main()` and kaya hosts the language runtime. Windows and GTK bind
  the UI to whichever thread creates the windows and pumps events, so the
  core takes the thread that calls `run()`, main by convention. Android
  inverts the hosting: the OS owns the process entry and the Looper main
  thread, so the core attaches its dispatcher to that thread instead of
  owning it. The hosting relationship flips there; the threading
  invariant does not. The entry points are named by loop ownership.
  `run` (kaya::run, kaya_run): kaya owns the loop — one call from main,
  the seamless default on every platform where the process is yours.
  `attach`: the host owns the loop — kaya adds its scene on the host's
  UI thread and returns the thread; the doorbell needs no host
  cooperation because every platform has a post-to-main-loop primitive
  (GCD's main queue, DispatcherQueue, g_idle_add, runOnUiThread). Attach
  exists today only where it is mandatory: Android, where the anchor is
  explicit as Android context always is — the shell Activity calls
  `Kaya.attach(this, filesDir.absolutePath)` (answered by the android_main! expansion —
  the second argument is the app's state root, which the core cannot derive on
  Android and needs before the app thread exists for the harness's second act,
  docs/tasks-s9-plan.md R6b; the
  return value says whether kaya presented or a guest-side backend like
  Compose should be mounted), or `KayaRing.attach(this, filesDir.absolutePath)` when the JVM
  app is itself the guest — so every Android app validates the shape by
  construction. The desktop JVM guest tier reuses the KayaRing NAME but
  not the attach SHAPE: `dev.kaya.KayaRing.attach()` on a desktop only
  registers the natives (the one name-resolved export; jvm.rs), and the
  loop entry remains `KayaRing.run()` — kaya_run itself, the calling
  thread becoming the UI loop exactly like every C guest's main. On
  macOS that thread must be the process's first, so the launcher
  carries `-XstartOnFirstThread` — the JVM's spelling of the thread-0
  requirement above. dev.kaya.KayaRing therefore exists twice by
  design: Kotlin in android/kaya (Activity-anchored attach, no run),
  Java in bindings/java-desktop (anchorless attach, run) — KayaApp is
  written against the shared ring statics and never sees which twin
  loaded; native registration matches name+signature against whichever
  class is present, so drift dies loudly at attach on that platform. A general-purpose anchorless `kaya_attach` for desktop
  embedders (plugin UIs, tool windows in a host app) was prototyped and
  passed against real foreign hosts — a Swift AppKit app, a Swift UIKit
  app in the Simulator, a C program running a GLib loop — then removed:
  the one platform that requires attach cannot use an anchorless C entry
  (the Activity must be passed, which only JNI can carry), no desktop
  embedder exists yet, and under breadth-first validation an uncalled
  entry would tax every future feature with three more suites. The shape
  is proven; it returns when an embedder does. Mounting into a
  host-provided parent view is likewise deferred (where the scene lives,
  not who owns the loop).
- App logic runs on its own thread. The contract is minimal: some
  blockable thread runs the guest loop, because occurrence consumption
  blocks by design; either side may provide the thread. Native guests
  (Rust, C, Swift) run on any thread — a host-spawned thread calling a
  blocking guest entry is equivalent to the guest spawning its own
  (a guest staticlib can equally spawn internally behind one C entry, as
  the retired Swift-shell leg demonstrated). Managed runtimes prefer providing their own thread,
  for attachment reasons rather than correctness: JNI requires
  AttachCurrentThread for foreign threads, Go code runs on goroutines
  behind a cgo handshake, Python requires PyGILState on foreign threads.
- The hosting scaffolding differs per platform and per composition — who
  owns main (the core on desktop, UIApplicationMain on iOS, @main on the
  SwiftUI leg, the OS on Android), who starts the backend, who spawns the
  guest — and none of it is the app developer's concern. The app is
  exactly one thing on every platform: a loop consuming occurrences and
  writing commands. Scaffolding is provided by kaya or generated by its
  distribution tooling.
- Distinct from thread provisioning is runtime boot, and guest languages
  fall into three classes. No runtime (Rust, C, Swift): link and call the
  entry symbol. Self-booting on load (Go via c-archive constructors, .NET
  NativeAOT, GraalVM native-image): the same, effectively. Embedded
  interpreters (CPython, JVM via libjvm, .NET via hostfxr): the VM must
  be created and configured when the language does not own the process.
  Two canonical compositions cover everything: guest-hosts (the language
  owns the process and calls a run entry — the desktop Python/Go/C# legs,
  and Python hosting the SwiftUI backend via kaya_swiftui_run, since
  @main is compiler sugar over the callable App.main()) and shell-hosts
  (a native shell owns main and calls one guest entry symbol on a
  blockable thread — the SwiftUI + Rust-guest leg). Which composition
  applies is determined by the platform's launch model, not by the
  backend technology. iOS's constraint, stated precisely: the OS execs
  the native executable named in the bundle, so the process entry must be
  a compiled binary — which is indistinguishable from guest-hosts for
  compiled guests (the iOS legs' bundle executable is the Rust guest's own main, and the
  rust-swiftui leg validates that entry dispatching to the SwiftUI
  backend dlopen'd from inside the bundle), and means
  interpreted guests need their binding's native bootstrap as main. On
  desktop either composition works with any backend.
- One backend per platform (ratified 2026-07-20): the SwiftUI
  interpreter on macOS and iOS, Compose on Android, GTK4 on Linux,
  WinUI3 on Windows. The native AppKit, UIKit, and Android Views
  backends are deleted; where SwiftUI/Compose cannot express a
  semantic, the interpreter drops down per widget through the
  platform's sanctioned interop (NSViewRepresentable /
  UIViewRepresentable / AndroidView) — the protocol never names a
  toolkit, observable semantics stay uniform, intersection-first, and
  each drop-down is recorded here with its conformance scene. Today's
  widget vocabulary has three, all on the Apple backends: the macOS
  NSButton bridge (`KayaMacButton: NSViewRepresentable`, reading
  `fittingSize`), which this document elsewhere calls load-bearing
  indefinitely rather than transitional; and the two textarea views the
  interpreter owns outright since 2026-08-06 — `KayaMacTextarea` (an
  NSTextView, because the stock TextEditor pushes an app-driven text
  change into its private AppKit view one main-queue turn later, which
  resets the caret and destroys every declared range) and
  `KayaUITextView` on iOS. Their conformance scenes are `textarea` and
  `ranges`.
- Nothing crosses the boundary synchronously: no callbacks, no unbounded
  rendezvous. All communication reduces to two primitives plus an arena.
  - Logs: lock-free SPSC rings for ordered, lossless, consumed-once
    traffic. Occurrences flow out; commands and signal-write transactions
    flow in, with begin/end markers applied atomically at a frame boundary
    so there are no torn multi-signal states. A handler is a transaction:
    the binding runtime wraps each dispatched occurrence batch in an
    implicit transaction committed when the handler returns, so handlers
    are atomic without any effort from the author. Explicit transactions
    exist only for writes outside handlers, such as timers and background
    completions. Records have a fixed header (u32 size, u16 channel/type,
    u16 flags), 8-byte alignment, and variable-length payloads inline.
    Overflow grows by chained segments; the producer is never blocked and
    no record is dropped. (Chained growth is still to build: the shipped
    ring is fixed-capacity and a full ring fails loudly — ring.rs marks
    segment growth as pending, and no scene has yet filled a ring.) The
    core reads the app's consumer cursor
    directly, so stall detection ("log undrained for N seconds") requires
    no protocol.
  - Slots: seqlock cells for keep-latest traffic, one per channel. A write
    is an overwrite and no queue exists; watchers get an optional
    coalesced wake record, at most one pending per slot. Present state,
    demand, and the app-readable widget-state mirror are all slots: one
    mechanism in three roles.
  - A shared-memory arena for bulk payloads (row batches, pixel surfaces,
    audio, templates), referenced by offset and length. Its v1
    realization is the blob table: kaya_blob_register copies bytes once
    into core-owned refcounted memory and returns a handle the next
    submitted transaction references (handles are consumed by one
    submit — register per transaction); every record stream carries the
    8-byte handle, never payload bytes, so no fixed buffer anywhere
    bounds a payload's size. Reclamation is the refcount: scene state
    (a signal's current value, a collection record's field) holds
    references, restamps re-read without re-upload, and the last drop
    frees — there is no guest-visible free, and an unreferenced
    registration dies at its submit boundary, so the leak class is
    closed by construction. The guest's own buffer is never part of the
    count: the register copy is the ownership boundary (the
    kaya_submit stance), and the guest frees its bytes whenever it
    likes. Presentation-side, the pump publishes a batch-local table
    (fetch by handle, decode within the batch). The offset+length
    arena form returns when the row window and audio need it.

The invariant: every question the platform asks synchronously must be
answerable from state already on the fast (core) side. Events can express
anything, but they cannot arrive back inside the platform's stack frame.

### Traffic taxonomy

Channels are classified by direction, shape, and loss policy.

Core to app (reports of the past, statements of need):

- Occurrence log: clicks, key presses, close requests, lifecycle. Ordered,
  lossless, consumed exactly once. Occurrences originating inside a `For`
  instance carry the instance handle and row key, so per-row handlers
  receive their row identity without per-row closure state.
- Present-state slots: mouse position, scroll offset, geometry during
  resize, widget values. Keep-latest; coalescing is the correct semantics
  for this traffic, not a degraded mode. The same slots double as the
  readable mirror: the app reads current widget state on demand without
  blocking anyone. Uncontrolled inputs are read at decision points instead
  of tracking keystrokes, the way HTML forms work.
- Demand slots: state about the future, such as "the viewport now needs
  rows 300 through 350" or "a frame at 800x600 is needed". Keep-latest;
  supersession is overwrite, so cancellation costs nothing. Each demand is
  paired with a proceed-default (placeholder rows, a scaled stale frame).
  Demand aggregates naturally: a fling coalesces into one range update,
  which is cheaper than per-cell callback pulls.

App to core (content for the future, rules for the gaps):

- Command log: one-shot imperatives. Two are BUILT (`CommandKind`):
  `focus()` and `clear()`. `scrollTo()` is designed and deferred (it
  wants a long-list scene; docs/deferred.md), and closing a window is
  not a command at all — `destroy_window` is a transaction op. The TEXT
  half of the scrollTo instinct did ship, elsewhere in the vocabulary:
  `reveal_range` (kind 40, 2026-08-07) scrolls a textarea range into
  view as a transaction record rather than a command, and it is the
  LIST half that stays deferred on its trigger.
- Content buffers: templates and signal writes (keep-latest per signal),
  row data, drawn frames and display lists, audio samples. The slow side
  works ahead of demand and the freshest data wins (sequential-ahead for
  media). The audio ring is the limiting case, with perfectly predictable
  demand; the row window is the same mechanism with imperfect prediction;
  a placeholder is the visual analogue of an underrun.
- Vocabularies: pre-pushed rules that let the core answer questions during
  app-thread gaps. Validation masks, shortcut tables, accepted drop types
  and operations, declared list counts, closability, accessibility
  annotations as node properties. A vocabulary is a compressed buffer of
  pre-computed answers. The escalation policy: ship the pure event
  protocol first, and add a vocabulary only when a default-now-correct-
  later artifact proves unacceptable. Each addition changes what the core
  answers during the gap, not the shape of the API.

### Answering strategies and the blocking policy

Every synchronous platform question is answered in exactly one of three
ways:

1. From pre-pushed state or a vocabulary (preferred).
2. Default now, correct later: a placeholder cell patched on arrival;
   staying open until an app-initiated `close()` (the request/confirm
   pattern); claiming a key unhandled and re-dispatching it.
3. A bounded wait: park the platform's pull until a deadline, then fall
   back to option 2.

The blocking policy:

- Bounded waits on content are always allowed. Lateness there is cosmetic
  (rows arrive a frame late) and the semantics are identical. In the
  healthy case the round trip is microseconds and the fulfillment lands
  before paint, so no placeholder is ever visible and the behavior matches
  the callback world. Placeholders are the degradation mode, not the
  normal experience.
- Bounded waits on decisions are allowed only when the expiry default is
  fail-safe and retryable. The drop verdict qualifies: on expiry the drop
  is rejected and the drag snaps back, an idiom users already know. A wait
  is never allowed where expiry silently commits an irreversible branch;
  accepting a "move" drop causes the source to delete the original.
- Unbounded waits are prohibited. Any finite deadline, however generous,
  provides three structural guarantees that fail only at infinity:
  deadlock immunity (every wait cycle becomes a one-deadline artifact), OS
  watchdog safety (an unpumped main thread earns "Not Responding", the
  beachball, or an accessibility "busy" state), and a cap on priority
  inversion (a parked user-interactive main thread inherits the app
  thread's QoS, and futex/condvar parks do not donate priority).
  Finiteness also keeps UI liveness a property of the architecture instead
  of a discipline: "keep the app thread responsive" is "don't block the
  main thread" renamed, and abolishing that rule is why the second thread
  exists. Deadlines are per-channel tuning, not architecture.
- Stall diagnostics come free from the transport: the core reads the app's
  log-consumer cursor, and "undrained for N seconds" is the health signal.
  An earlier draft had a Wayland-style liveness ping; the cursor made it
  redundant. The UI does not need app liveness to stay live.

## Case analyses

Each of these was worked through as a stress test of the model before the
model was accepted.

**Virtualized lists.** NOT BUILT — row-window virtualization is
admission-gated on a long-list scene (docs/deferred.md); what follows is
the design it will take, not current behavior. Native list
virtualization is pull-based and
synchronous (`cellForRowAt`, `RecyclerView`). The core holds a materialized
row window, answers pulls from it, publishes viewport demand, and the app
refills ahead of the viewport. In the healthy case fulfillment lands in the
same frame, because the core drains fulfillments before the paint/commit
point; placeholders appear on a teleport or an app stall. React Native ran
this experiment in the other direction: its original async-only bridge
produced the well-known blank-cells problem, later fixed by adding
synchronous JSI. RN had neither fast-side state nor control of the protocol
boundary; kaya has both.

**Window close and the veto class.** Request/confirm: the core defaults to
staying open, emits `CloseRequested`, and the app later issues `destroy_window()` if
it agrees. No response is required and there are no correlation ids. winit,
Tauri, and Electron all converged on this shape.

**Drag and drop.** Hover acceptance is answered from a pre-pushed
vocabulary of accepted types and operations, which matches platform
convention anyway, since fetching drag content mid-hover is discouraged
everywhere. Dynamic hover policy is app-updated state; staleness there
mislabels a cursor badge, which is cosmetic. The drop verdict is a bounded
wait whose expiry rejects the drop and snaps the drag back, a fail-safe and
retryable default. Source-side data provision (`IDataObject::GetData`,
pasteboard promises) is demand with a generous deadline; the blocked party
is the receiving process, and platforms have long normalized slow
providers. A side benefit: app logic keeps running inside the drag and
resize modal loops that stall single-threaded apps. A drag source is an
interactive element, so on the TOUCH platforms it takes the platform's own
minimum touch target — 48dp on Android, 44pt on iOS — and the row it sits
in grows with it; the desktops are unchanged, since a mouse has no touch
slop. A drop target is not a source and takes nothing from that rule. The
app spells none of it: the rule is the lowering's, uniform in all nine
bindings because it is below every one of them (docs/dnd-plan.md D12).

**Accessibility.** Native widgets are the accessibility tree, and they
answer VoiceOver, UIA, and AT-SPI from retained core state, so the app is
not in the answer path at all. (The two universal props that let an app
author identity and names, and the harness verb that reads each
platform's real tree back, are their own section: Accessibility.) Custom-drawn frameworks pay a permanent tax
building semantics trees by hand; wrapping native widgets gets this for
free. Accessibility also stays fully live during app stalls, where a
classic app's stalled main thread reads as "busy" to VoiceOver. The
remainders: virtualized rows outside the window are demand with a generous
deadline (assistive clients tolerate seconds); custom-content annotations
ride the submitted tree; assistive actions are ordinary occurrences.

**Custom drawing.** The compositor model: the app renders into retained
surfaces (`CALayer`/IOSurface, DirectComposition swap chains, Wayland
buffers) on its own schedule, and the core displays the latest completed
frame. WPF (no paint callback, a retained drawing tree) and Chromium
(rasterizer and compositor in different processes) are existence proofs.
Interactive resize is the stress point. A bounded micro-wait for the
matching-size frame covers it, which is what browsers do internally, and
display-list submission does better by letting the core re-rasterize at
any size without an app round trip; only content whose layout depends on
size still needs the app. The degradation is momentarily stale, scaled
content during a violent resize, the same as browsers. Decision: v1 ships
pixel surfaces only, passed as platform surface handles (IOSurface, DXGI
shared handles, dmabuf), so shipping pixels means passing a handle rather
than copying. Display lists are v2 and adopt Vello's scene encoding rather
than inventing a format. THIS PASSAGE IS THE COMPOSITOR CASE ONLY — the
Canvas WIDGET is a different feature and was ratified 2026-08-26 on a
core-owned raster buffer with kaya's own op vocabulary
(docs/canvas-plan.md §0, §1.4).

**IME composition.** Input methods hold a mid-keystroke conversation with
the focused field: they set and update preedit text, read surrounding text,
query the composition rectangle to place the candidate window, and commit.
The platform protocols span the whole synchrony spectrum:
`NSTextInputClient` is fully synchronous; Windows TSF uses `ITextStoreACP`
document locks but has an asynchronous grant path; Android
`InputConnection` is cross-process with timeouts, and a slow app returns
`null` to the IME; Wayland `zwp_text_input_v3` is pure asynchronous state
sync, with pushed surrounding text and cursor rectangle and preedit/commit
events.

For native text widgets, the platform's own controls implement the IME
protocol against their internal buffers, so the app is not in the
conversation at all, the same dividend as accessibility. This does force
one new protocol rule: composition is a transaction. The core, which knows
composition is active, queues app-originated mutations and defers
vocabulary filtering until the commit. This makes the classic
clobbered-preedit bug class (garbled CJK input in controlled inputs)
impossible rather than merely discouraged.

For custom text editors (app-drawn), the app fulfills an IME contract of
three state channels: a windowed text mirror around the cursor, the
selection, and the cursor/composition rectangle. The core implements the
platform protocols against that mirror, and IME edits stream back as
occurrences. The contract adds no mechanism; the three channels are
ordinary app-written signals on the editor widget, and only the convention
is named. The contract has the same shape as Wayland text-input v3, and
Chromium demonstrates it at scale, implementing TSF and
`NSTextInputClient` in the browser process against text mirrored from the
renderer process. Degradations, which apply to custom editors only: preedit
repaint lags an app stall like any canvas content; the candidate window
trails a stale cursor rectangle (cosmetic, and inherent to Wayland's design
as well); reconversion context is limited to the mirror window (IMEs
degrade gracefully with partial context, and browsers ship partial TSF
stores). Contract details: the mirror is the paragraph around the cursor
capped at 4 KB, which is Wayland's cap and far above Android's defaults;
TSF synchronous-only lock demands beyond the mirror receive a partial
store; core-composited preedit for custom editors is deferred to v2
alongside display lists.

**Audio.** The render callback is hard real-time and can never be an event
delivered to the app thread, in any architecture: an SDL-style callback
into a garbage-collected language glitches on the first collection. The
constraint comes from physics and garbage collectors, not from this
protocol. Professional audio practice already forbids callbacks into
application logic from the real-time thread and runs on lock-free rings,
which is this protocol independently invented decades earlier. Decision:
the core owns the real-time callback (Rust, RT-safe) and drains a sample
ring the app fills ahead of playback (20 to 100 ms ahead; an underrun
produces silence). Synthesis is served by a declarative node-graph
vocabulary, which is Web Audio's answer to the same problem, and a native
DSP module serves as the escape hatch for genuinely low-latency work:
pushed code rather than pushed state, in the manner of AudioWorklet.

**The button that measured borderless and drew bezeled.** The mac
align scene shipped a button rendering "t…" for "tick" while its twin
rendered "mid" in full. Every plausible suspect was A/B-innocent: the
baseline alignmentGuide hook, live resize (deterministic recompute),
baseline-vs-center row alignment, the tall no-baseline image. A
pass-through Layout probe finally showed the mechanism: SwiftUI's own
Button answered `sizeThatFits(.unspecified)` with its *borderless*
metrics (38×20 for a 13pt caption) while drawing the *bezeled*
control (52×32), so every consumer of the measurement — the stock
HStack's ideal, KayaFlex's tracks — inherited the lie, proposed the
row its lying ideal back, and the bezel overflowed its slot until the
caption ellipsized. The trigger is the host process, not the view
tree: SwiftUI 26 resolves its design generation from the main
executable's `LC_BUILD_VERSION` — the SDK field specifically, not the
deployment target (verified: minos 14.0 with sdk 26.5 takes the
modern, honest path) — and a pre-26 SDK stamp lands in a
compatibility path whose Button measurement table disagrees with its
own renderer. A plain cargo build against a current Xcode SDK stamps
current and never sees this; the affected population is binaries
LINKED against old SDKs — pinned-SDK environments like our own nix
shell (everything it links stamps 14.4), and the vendor-prebuilt
launchers that host guest runtimes in the wild: JDK launcher stubs
and the jpackage apps that inherit them (zulu stamps 11.3), conda
pythons, PyInstaller-class bootloaders, .NET apphosts. A standalone
twenty-line app reproduces it at `-target arm64-apple-macos14.0` and
is honest built native. The floor
consequence was worse than one truncation. An audit of every leg's
host binary showed the nix shell links everything against its pinned
SDK — python3, go, dotnet, ocaml, rust all stamp 14.4, the zulu JDK
11.3 — so our own suite hit the lie uniformly (and, silver lining,
exercises the compatibility generation daily). But the stamp belongs
to whoever built the host binary, and in the wild that is the runtime
vendor: on this same machine Apple's /usr/bin/python3 stamps 26.5.
Before the fix, button geometry would therefore diverge BY HOST
RUNTIME — same dylib, same machine, two answers depending on which
language's runtime mounted the scene. The fix follows from the diagnosis: bridge the macOS button
to `NSButton` via NSViewRepresentable and answer sizing with
`fittingSize` — an AppKit control cannot disagree with itself, in
either design generation, under any host stamp — On iOS the story inverted under the probe: SwiftUI's Button is
honest there at every proposal (.unspecified included, in kaya's own
26.5 generation), and the naive `.bordered` dress wrapped captions
because of a kaya-side interaction — the flex cell's alignment frame
PLACES a child by re-proposing it its own fitted ideal, and under an
exactly-ideal proposal HStack's fair-share division shortchanges the
button (the division asks it before the label releases its surplus),
which conforms by wrapping. That re-proposal was the `KayaCell`
class — and it had two members: the outer fill-and-align frame AND
the inner stretch frame (a constraint-less `.frame` places the same
way), so deleting one just moved the squeeze down a layer. The
custom cell layout now proposes the full cell at placement, folds
stretch in, and explicitly queries the child's `.top` guide — the
alignmentGuide recording closures only run when a guide is queried,
and the deleted frames had been the accidental querier. iOS keeps
SwiftUI's Button in the bordered dress. The
macOS bridge is permanent, and not for lack of looking for a way
out: in a compat-stamped process every dressed style — automatic,
bordered, borderedProminent — lays out at the same borderless 38x20
while the AppKit bridge paints 52x32 over it (kaya-free repro; even
a GeometryReader reads the 38x20 layout box under the bezel), and in
the modern generation all three are honest. There is no style,
control size, or wrapper that escapes the compat table; only the
control that measures itself does.
Since 2026-10-25 kaya starts every app it launches on the Mac in a
modern-stamped main executable (tools/mac/kaya-host.c hosts python,
java, C# and JS in its own process), so its own lanes no longer run the
compat generation; the bridge stays for apps users start in older hosts,
and whether SwiftUI's Button could replace it under a modern stamp is
unmeasured.
The control assay (probe every vocabulary control both ways) cleared
the rest: entry, label, image, slider, and checkbox measure what they
draw; the knob and focus-ring spill are decoration outside the layout
rect, not lies about it.

## Rejected alternatives

- Classical synchronous callbacks. Reentrancy is a standing bug class, app
  logic is welded to the main thread, and every binding needs FFI callback
  machinery. The callbacks that survive any attempted purge (data pulls,
  paint, input filtering, audio) are precisely the synchronous,
  latency-critical, reentrancy-prone ones, the worst things to expose
  across a language boundary.
- The SDL-style hybrid, mostly events plus a handful of callbacks. It
  keeps nearly all the FFI pain, since the surviving callbacks are the
  hard ones, while adding the queue machinery anyway. Reversibility is
  asymmetric: a narrow opt-in same-thread hook can be added compatibly
  later if a wall is hit, whereas a callback shipped in v1 is a permanent
  contract that welds the threading model into every binding. So v1 ships
  zero callbacks.
- Unbounded cross-thread rendezvous. For identical, disciplined code it
  actually beats the callback world on freeze behavior, with fewer and
  shorter freezes, but it loses to bounded blocking at every point on the
  curve. Unboundedness re-imports main-thread discipline under a new name,
  opens a deadlock class that a deadline closes, trips OS watchdogs, and
  inherits priority inversion. The structural guarantees hold for every
  finite deadline and fail only at infinity, so an infinite deadline is
  not the limit of a generous one. Its failures are also unattributable
  (emergent and timing-dependent), whereas callback-world slowness shows
  up in a profiler pointing at the slow handler. Answering from fast-side
  state is the only arrangement that makes the discipline structural
  rather than conventional.
- Deadline-bounded waits on decisions without fail-safe defaults. They
  produce load-dependent semantics, such as a close veto that works only
  when the machine is idle: heisenbugs written into the platform contract.
- Pure polling, with no events at all. Occurrences don't sample: counters
  lose ordering, and flag-clearing reinvents interrupt-status handshakes.
  Efficient polling requires block-until-changed, which is an event. A
  polling cadence burns battery or adds latency. The idea amounts to
  walking back the invention of the interrupt. Its lasting contribution to
  this design: much upstream traffic is state-shaped, which is where the
  keep-latest slots and the readable mirror came from.
- An own layout engine over absolutely positioned native widgets. This is
  the industry-standard choice, and it was rejected because it serves a
  goal kaya renounces, pixel consistency across platforms. It should be
  revisited only if pixel consistency ever becomes a requirement; that
  requirement, not implementation pain, is what would flip the decision.
- A whole-tree core reconciler as the primary declarative API. The
  original design: submit a full view-tree description and the core diffs
  it against the previous submission. Rejected once the bypass incentive
  became clear. A whole-tree reconciler is policy, one framework's
  worldview of re-render-and-diff, and performance-minded bindings
  (compile-time reactive, signal-based, typed-view) would route around it
  to the imperative layer, contradicting the ceiling principle. It was
  replaced by the signal substrate, which those same strategies compile
  onto instead. What the reconciler provided survives: day-one usability
  for new bindings (signals plus templates is an even lower floor),
  UI-as-data tooling (inert templates), and the sequencing reference
  (inside `For`). Whole-tree diffing remains buildable as an optional
  library on top.
- A public retained-mode C API ("level 0"). Superseded by the reactive
  surface once it became clear that signals subsume property sets and that
  `When`, `For`, and instantiate subsume structural edits, leaving the
  retained C API as a second, redundant way to do everything. Redundant
  public surface is where misuse lives. Internalizing it shrinks the
  hardening burden to the sequences our own operators emit. The
  reversibility asymmetry applies here too: exposing it later is additive,
  retracting it is impossible.
- A core-side expression vocabulary (format, arithmetic, comparison, and
  select evaluated in the core). Killed by three observations. First, for
  app-sourced state the app is already awake when the source changes, so
  app-side derivation adds no round trip, and the motivating example was
  hollow. Second, real display strings need localization and
  pluralization, which must live in the guest's i18n tooling; a core
  `format()` that cannot pluralize works in demos and fails in shipping
  apps. Third, it cannot be adopted transparently, since a Python f-string
  evaluates eagerly, so it would be a second visible way to compute things
  in every binding. It survives only as the flat transform escalation
  path, and as a future consumer-scoped decision if server-driven UI
  arrives.
- Raw Win32 common controls as the primary Windows backend. Dated look and
  no layout engine, which undermines the ride-native-layout strategy. Kept
  as a fallback.

## Degradation modes

When the app thread stalls, these are the accepted behaviors. Each is the
graceful counterpart of what would be a frozen UI in a callback
architecture.

ONE ROW IS CURRENT BEHAVIOR; the rest are the design's answers for
subsystems that are not built yet. "App thread stalled entirely" rests
on the two-thread/ring architecture that ships. Audio underrun, the drop
verdict, list teleport and the custom-editor rows all describe audio,
drag-and-drop and row-window virtualization, none of which exist in the
core (each is admission-gated in docs/deferred.md).

| Situation | Degradation |
|-----------|-------------|
| List teleport, or a stall during a fling | Placeholder rows, patched on arrival |
| Violent interactive resize | Stale frame scaled or cropped, for at most one deadline |
| Drop verdict misses its deadline | Drop rejected; drag snaps back (retryable) |
| Stale hover policy | Wrong cursor badge until the next refresh (cosmetic) |
| Audio ring underrun | Dropout (prevented by buffering ahead) |
| Custom-editor preedit during an app stall | Repaint lags until the app resumes (native widgets unaffected) |
| Candidate window with a stale cursor rectangle | Placed at the trailing position (cosmetic) |
| App thread stalled entirely | UI still scrolls, resizes, and answers accessibility; occurrences queue |

## v1 scope and delivery process

The original v1 feature roster is minimal by policy, 15 entries:

- Layout structure: VStack, HStack, Spacer, ScrollView
- Display: Label, Image
- Controls: Button, Checkbox, Entry (single-line, uncontrolled), Slider,
  Dropdown (select-only)
- Collections: List (virtualized, `For`-driven; the widget the protocol
  machinery exists to serve)
- Presentation/commands: Window, MenuBar (the roster's historical name
  for the window-owned command vocabulary above), Alert

Selection criteria: (a) needed by the archetype apps, meaning a todo-class
app, a settings dialog, and a data browser; (b) a native semantic lowering
exists on every v1 platform; (c) machinery coverage, meaning every protocol
subsystem is validated by at least one roster member. List covers the row
window and demand; Image covers content buffers; MenuBar covers policies;
Slider and Entry cover state slots and uncontrolled state; Button and
Checkbox cover occurrences; the containers cover native layout.

Two decisions inside the set: item-holding widgets (Dropdown, later
RadioGroup) hold items plus a selection signal and never expose child
items, because platform grouping semantics are a trap; and there is no
Table, because a multi-column row is a row template with an HBox inside
List.

That second decision holds, and the 2026-07-24 survey sharpened why.
What a native table buys over List-plus-row-template is not columns —
it is column HEADERS, drag-to-resize, and click-to-sort. Those are a
regular-size-class affordance: macOS has `NSTableView` (which SwiftUI's
own `Table` wraps), Windows has the details-view lineage, and Apple's
`Table` on a COMPACT horizontal size class already hides the headers and
collapses to a single-column list. Android is not a capability gap
either — Material 2 specified data tables, Material 3 dropped the
component, and Compose's implementation was removed pre-1.0, so the
community libraries are re-derived from the deleted code; a Compose
lowering is lowering tier 3, which kaya already ships in. So Table is
not a separate widget admission: it is column props on the existing list
vocabulary, lowered richly where the platform has the idiom and
synthesized from kaya's own header where it does not — the columns are
drawn at every width on every platform (the degrade half of this
sentence died 2026-08-21, docs/tables-plan.md decision 5: Apple's
compact collapse became the reason kaya does NOT use Apple's Table at
compact width, rather than a rule to generalize). Cost is a couple of
props, not a milestone.

The first-admissions queue, post-v1 and in rough order: Grid (forms will
demand cross-row alignment), TextArea, Canvas (~~with the surface-handle
transport~~ — ratified 2026-08-26 on a core-owned raster buffer instead,
docs/canvas-plan.md), Tabs, RadioGroup, ProgressBar, ContextMenu, file dialogs,
Separator, Splitter, Table, Tree~~, and date/time pickers~~ (landed 2026-09-04). Tooltips return as
a plain property. (Half this queue was pulled forward and landed in v1
during the 2026-07-22 widget run: Grid, TextArea, Tabs — as sections,
a presentation context rather than a widget — RadioGroup as radio,
ProgressBar, plus Select and Spacer which never sat in the queue.
ContextMenu has since joined the MenuBar milestone as its second
anchor rather than a separate widget admission, and the menu/context
command vocabulary landed 2026-07-24 with standard commands behind it.
Still ahead: Canvas, Separator, Splitter, Tree~~, and date/time pickers~~ (the pickers landed 2026-09-04, docs/datetime-plan.md).
(File dialogs left this queue: they are a presentation context, not a
widget, and are ratified in "File dialogs" above. The framing here used
to say "the alert grammar with a PATH instead of a button" — the
grammar half held, the path half did not survive contact with Android
and iOS, which have no path to give.) Table
left this queue; see the column-props note above.) Not core: webview (a
separate crate, if
ever), rich text (after display lists), and the audio implementation
(designed above, scheduled when an app needs it).

Delivery is breadth-first by policy: every widget or feature is validated
on all v1 platforms before the next one begins, so parity is enforced per
feature rather than reconstructed per backend afterward.

- Milestone 0 is a skeleton on every platform (window, event loop, Button,
  and one occurrence round trip), brought up in the order already chosen:
  AppKit, WinUI, GTK, UIKit, Android. "Backend order" means the skeleton
  bring-up sequence, not completed backends. Each skeleton is validated
  three times: from Rust, from a function-floor language over the C ABI
  (Python via ctypes), and from a direct-ring language (Go via its own
  atomics), since the multi-language boundary is the point of the library
  and the two boundary tiers are both contract. Android substitutes the
  platform's own managed runtime for the foreign guests — Java over the
  direct ring, the unchanged Rust example behind the one JNI entry —
  since packaging interpreted and compiled guests into an APK is the
  binding-bootstrap subject, deferred with it. The guest roster has since
  grown past the original three: C# (direct ring from a managed runtime),
  C itself, Java (Android), and OCaml — the first of the languages the
  GUI world has historically left behind, which are much of the reason
  the library exists. OCaml rides the direct ring tier, the way
  ocaml-uring binds the real io_uring: pure OCaml has no ordered access
  to foreign memory (OCaml 5's Atomic covers OCaml-heap cells only), so
  a Bigarray carries the data path — record parsing compiles to inline
  loads, byte-wise through the char kind because int32/int64 Bigarray
  elements box and would allocate per read — and two one-line noalloc C
  stubs carry the acquire/release cursor accesses as bare calls. ctypes
  covers the rest of the boundary, with the blocking calls releasing
  the runtime lock. Haskell joins on the same tier with less friction:
  Storable peeks inline to real loads, `ccall unsafe` imports make the
  same two cursor stubs bare calls (GHC's own Addr# atomics are the
  wrong shape: read/write are Word-sized only — mixed-size against the
  producer's 4-byte atomics — the 32-bit primop is CAS-only, and all
  are full-barrier), and `ccall safe` releases the capability around
  the blocking entries. Haskell also earns its slot for what comes
  after milestone 0: its binding is the natural place to try monadic
  sugar over the structural operators — do-notation across When and For
  templates — once the reactive surface lands. A minimal C surface
  exists for this (`kaya_run`, `kaya_next_occurrence`,
  `kaya_occurrence_ring`, `kaya_wait_occurrences`, `kaya_submit`;
  header generated with cbindgen), and occurrences already travel the
  real byte-record ring; milestone 1 replaced the ad-hoc set-text call
  with the full transaction record vocabulary.
- Milestone 1 is the reactive substrate: signals, scene-as-data, and one
  live binding, proven by re-expressing the milestone-0 scene through the
  new surface — the same window, button, and label, but the scene arrives
  as records and the label's text is a signal binding written from the
  app thread. Structural operators (`When`, `For`) wait for milestone 2;
  the substrate earns them. The wire decisions, settled in design:
  creation is a record, not a function — the guest writes
  create_signal/create_widget records with guest-allocated ids (per-type
  id spaces, a monotonic counter in each binding; unique by construction,
  the core fails loud on collisions as a broken-binding tripwire), so
  creating N things costs zero boundary crossings and composes into one
  atomic mount. The transaction is a buffer and one call commits it: the
  guest builds a byte blob of records (the same framing as the occurrence
  ring — one vocabulary document, two transports) and submits it with a
  single call; no second shared ring, so the write path demands no
  atomics from any language — the weakest FFI story gets the full
  surface, and bindings reduce to serializers plus counters (mechanical
  enough to generate from the vocabulary later). A transaction applies
  atomically on the UI thread, last-write-wins per signal within a batch,
  batches in submission order. The milestone-1 vocabulary: create_signal,
  write_signal, create_widget (kinds Column, Button, Label), set_property
  (value is a constant or a signal reference, nothing else — the binding
  rule made wire-concrete; text only for now), add_child (append-only;
  keyed insertion arrives with For), and mount, whose window target is
  reserved now with 0 as the implicit default window (see "Windows are a
  scene layer"). There are no signal reads: the flow is unidirectional —
  occurrences up as a lossless log, state down as keep-latest writes, the
  app a fold over the first producing the second. The app's own variables
  are the source of truth; a signal only holds what the app wrote, so
  read-modify-write has nothing to read, UI-originated state arrives as
  occurrences, and signals are a render pipe, not a state bus. This is
  where framework history points: the systems that shipped architectural
  two-way binding (WPF, Cocoa bindings, AngularJS) retreated from it one
  by one, and the survivors' "two-way" syntax (v-model, SwiftUI Binding,
  Svelte bind:) is compile-time sugar over property-down/event-up with a
  single owner — sugar kaya bindings can offer identically, with the core
  never knowing. The no-callback protocol had already foreclosed true
  two-way (the core cannot write guest memory); no-reads makes the
  surface match. Backends stay dumb appliers: the command enum grows
  Create/SetProp/AddChild/Mount variants, the same doorbell drains them,
  and signal writes resolve core-side through the signal-to-binding index
  into targeted SetProp ops — no backend grows a diff, a reconciler, or a
  subscription system, and the presentation-side pump (SwiftUI, Compose)
  receives the already-resolved op stream as records. Occurrence
  subscription/filtering is deferred: every click emits at milestone 1;
  the log is cheap. The milestone-0 examples migrate rather than fork —
  kaya_set_text and the fixed widget-id constants leave the C surface,
  replaced by kaya_submit plus the vocabulary — and the definition of
  done is the same validation matrix, green, with the scene as data.
- Milestone 2 is the structural operators: `When` and `For`, the scene
  growing and shrinking as a function of data. `For` binds a collection —
  a core-side ordered key→value table, the sibling of a signal, from its
  own guest-allocated id space — and the guest changes it with delta
  records (insert/update/remove), never snapshots. The rejected
  alternative was a list-valued signal: replace semantics destroy the
  information about what changed, forcing the core to reconstruct it by
  diffing, which needs element identity anyway and relocates the
  reconciler we refuse everywhere else. Deltas carry the intent, cost
  O(change) instead of O(n), and keep "nobody diffs" true end to end; a
  binding can still offer assign-a-list as sugar by diffing guest-side,
  where the old list is plain program data. Signals and collections split
  by update algebra, not reactivity: a signal's writes are replacements
  and coalesce (keep-latest), a collection's ops are edits, ordered,
  never coalesced. The right analogy is event sourcing or a database log
  — single writer, FIFO, state as the fold — not CRDTs, whose machinery
  answers a concurrent multi-writer convergence problem this protocol
  does not have. Keys are domain identity: Value-typed, chosen by the
  guest, unique per collection instance (a duplicate insert fails loud;
  update stays explicit), legitimately reusable after removal. Ids answer
  "which of the things you created," keys answer "which of your data" —
  ids are variable names, a static population whose associations are
  fixed when the code is written; keys are dictionary keys, a dynamic
  population named by the data itself. That is why occurrences return
  keys: the guest indexes its own model directly and no id-to-datum
  table exists in any guest. Template bodies are declarations, not
  creations: the For/When record opens a template scope, the records
  inside describe a blueprint, and nothing renders until data arrives.
  Template nodes and live widgets share one id space (Binding
  conventions), so a number always names exactly one of them. An
  instance — the copy stamped per entry — is
  named (template node, key path), one key per enclosing For; the
  variable length is the address's intrinsic dimensionality (a depth-2
  widget has two degrees of freedom), encoded once as a length-prefixed
  sequence of values and shared by occurrences and collection ops.
  Alternatives weighed: core-minted instance ids need a return channel
  the protocol doesn't have and don't survive rebuilds; positional paths
  are nth-child fragility; guest-minted flat handles work — the classic
  retained-mode answer, DOM references and toolkit pointers — but
  handles suit APIs that can return them, mandate runtime translation
  tables in every guest, read as opaque integers in a record dump, and
  name individuals where these instances are positions in a determined
  structure. Hashing or interning paths are compatible compressions if
  addresses ever run hot, not different semantics. A collection declared
  inside a template is itself a blueprint: each stamp gets a fresh
  instance, born empty, destroyed with its copy, addressed in writes by
  the same key path (insert into C at [g], key, value) — nesting costs
  one encoding and is handled now, not deferred. Templates bind props
  through a third source, element (the entry's value), alongside const
  and signal; ordinary signal bindings still work inside a template. The
  up-only rule: key paths appear in occurrences going up and in
  collection ops going down, and a path-addressed widget-property write
  will never exist — an instance must remain a pure function of template
  plus entry, so the core may destroy and re-stamp any copy at any time
  (a When toggling above it, virtualization later) with nothing lost;
  state that lives only in the widget tree is the bug class the rule
  deletes. This is also where the no-reads posture pays against the DOM
  comparison: DOM addresses are queries against a tree that other agents
  populate, kaya addresses are names computed from the guest's own
  writes — the tree holds no information the guest didn't put there, and
  the one genuine source of new information, user action, arrives pushed
  as an occurrence carrying its path. When is For over a zero-or-one
  collection wired to a Bool signal: false to true stamps the template,
  true to false unstamps, a rebuild each time (SwiftUI-if semantics);
  hide-without-forgetting is the `hidden` prop (docs/hidden-plan.md), not a
  second When.
  Scope: elements are scalars at milestone 2 — record values with field
  projection, and sum-typed elements dispatching per-variant templates,
  wait for milestone 3, where multi-field rows make them real; there is
  no list value ever (a sequence as content is a collection); order is
  insertion order until a move says otherwise: collection_move
  repositions an entry before an anchor entry (or at the end), keys,
  never indices — order is data, and an index would race the very
  deltas that change it. On the apply side it lands as move_child, the
  one structural op that edits a container's child order in place. Definition of
  done, as always: a scene exercising both operators — a nested For with
  per-group items and a When toggle — green on the full matrix from
  every guest.
- Milestone 3 is records and field projection: collection elements grow
  from scalars to fixed-shape records, so a todo is `{title, done}` and a
  template binds `title` to a label's text and `done` to a checkbox's
  checked. Every collection declares a schema at creation — an ordered
  list of value types, nothing else — and a scalar collection is the
  one-field case, not a separate mode. The rejected alternative was an
  optional schema (schema-less collections keeping milestone-2 semantics
  beside typed ones): that bifurcation is permanent — every later
  collection feature, reorder ops, sum types, virtualization, would need
  semantics and tests in both modes — and it leaves scalar element
  bindings unchecked forever, while mandatory schemas complete the typing
  story: with the For's collection known and the collection's schema
  known, an element binding is validated at template declaration (field
  index in bounds, field type against the property's type), earlier than
  any other write in the system. Field names never travel: the wire
  carries positional values and type tags, and names live in the binding
  that declared them, because nothing core-side ever resolves one — the
  invariant to preserve is that no hot path anywhere resolves a name;
  the scene's checks are an array-bounds test and a type-tag compare.
  Self-describing records (names on the wire) were rejected as pure
  inspectability with real cost: strings in every insert, a second
  encoding to validate, and the C floor wants indexes anyway. There is
  deliberately no record value type: a schema'd insert is N trailing
  values, positionally matched, and `Value::Record` waits for the
  feature that actually needs a record *as a value* — nested fields or
  sum-typed payloads — because adding it early means dead
  encode/decode/reject paths in every binding (keys in paths must reject
  it, signals cannot hold it) with negative tests for each. Projection
  is one integer: the element source in a template property gains a
  field index (scalar collections use field 0), and stamping resolves
  `record[field]`. Mutation gains one op, update_field(collection, path,
  key, field, value): a single field's delta, so toggling `done` never
  resends `title`, and only bindings on that field re-resolve — the
  O(change) doctrine applied within an entry. Keys stay separate from
  the record on the wire; lifting a named field to the key
  (`collection(key="id")`) is binding sugar at insert time. Guest-side,
  the language's own record declaration is the single source of truth:
  a Python dataclass, a Rust #[derive(KayaGen)] struct, a Haskell Generic
  deriving, an OCaml ppx, a C#/Java record class, a Go tagged struct, a
  Swift prototype — the binding derives the wire schema, the
  conversions, and a set of field tokens from that one declaration, so
  schema, insert order, and indexes cannot drift (the same
  single-source move as the spec-driven emitters, applied to app
  types). Field tokens are first-class typed projections (index plus
  value kind, `Todo::DONE : Field<Bool>`) and exist because two sites
  have no record instance to translate: binding a field in template
  position, and updating one field of one entry — in static languages
  they make prop/field type agreement a compile error, the third
  agreeing layer above the scene's declaration-time check and the
  setters' signatures. Fields whose type the wire cannot carry (a
  handler in the record) are guest-only: they live in the guest's model
  — which stores native records; the patch-producing fold means reads
  never translate, and translation happens once per mutation, outbound
  — and never reach the wire. Derives target the encoder, not a value
  tree: record framing and type tags are compile-time constants, so an
  insert is a constant prefix plus spliced payloads, the shape the
  generated property setters already have; dynamic languages precompile
  per-field encoder closures at declaration. Guests run at occurrence
  rate, not frame rate, so this is discipline rather than necessity —
  but it is cheap discipline, pinned by a benchmark leg rather than
  review vigilance. Definition of done: the appendix's todo scene —
  entry, add button, a For of checkbox-plus-label rows, items-left
  label, field-level toggle updates — green on the full matrix from
  every guest.
- Sum-typed elements complete milestone 3: a collection's schema is one
  ordered field-type list per variant of the element sum, and a record
  collection is the one-variant case, exactly as a scalar collection is
  the one-field case — the same degeneracy move, so nothing bifurcates
  and every existing scene stays valid. Variants are indices; variant
  names live in the bindings, like field names, preserving "no hot path
  resolves a name". Entries carry their discriminant: insert and update
  state it ahead of the fields, the core stores it with the record, and
  an update whose variant differs from the stored one tears down that
  entry's stamped copy and restamps it in place from the new
  constructor's case — the When-toggle rebuild applied per entry, which
  the reproducibility rule already licenses. update_field can never
  change a constructor; the whole record necessarily travels when one
  does. Inside a For over a sum, variant_case records split the
  template into one blueprint per constructor. The declaration as a
  whole is an eliminator, and it is checked *total* at template_end:
  the failure a missing case would otherwise cause is data-dependent —
  the first insert of the unlucky constructor, in production, after the
  fourth variant was added and one of three Fors wasn't extended — so
  the check runs at declaration, the earliest point in the system, and
  declaring an empty case is the explicit way to render a constructor
  as nothing. Element bindings inside case v validate against variant
  v's schema: the record milestone's declaration-time guarantee, per
  constructor. Field-type-level sums (a field whose type is itself a
  union) remain future — that is the feature that would finally summon
  Value::Record; element-level sums encode flat behind their tag.
  Guest-side, the language's own sum is the declaration — a Rust enum
  under #[derive(KayaGen)] (shape decides product or sum, like
  derive(Debug)), a sealed interface of records in Java, an abstract
  record family in C#, an OCaml variant, a Haskell sum via Generic, a
  Swift enum with associated values, a Python union of dataclasses, a
  Go sealed marker interface over structs. The template declaration is
  an eliminator and the binding surfaces it as one: a record of arms,
  one named arm per constructor (`PostCases { note: .., todo: .. }`),
  because a product of arm functions *is* the case analysis — so
  wherever the language checks record literals or interface
  implementations for completeness (Rust struct literals, a sealed
  visitor interface in Java/C#, a record of functions in Haskell),
  template totality is a compile error, and the scene's
  declaration-time check remains the backstop for the languages that
  cannot. Sequential per-case builder calls were rejected for exactly
  the gap they leave: each call is a single-variant handler, and only
  the runtime assembles them into a total match. The convergence
  target, per language: the named, completeness-checked record of arms
  wherever the language's metaprogramming can mint one. The marker is
  ONE NAME in every language that has one — KayaGen — and the marked
  declaration's shape decides what derives: a product type is a record
  (factory, typed field tokens, a named-setter patch, and the typed
  row surface — the record template's arm, tokens plus the
  constructors that consume them, no probes at bind time), a sum type
  is a sum (factory, the compile-total eliminator, and one refined
  patch per constructor: asTodo re-eliminates at call time in the
  language's own refinement idiom — comma-ok, ?., Optional, optional
  chaining — so a stale occurrence folds into nothing, with the
  witnessed update underneath). Rust
  (`#[derive(KayaGen)]`) and OCaml (`[@@deriving kaya_gen]`) derive
  natively at compile time; four generators cover the rest, each
  reading the guest's own declaration (the type is the schema; nothing
  is restated) and emitting a checked-in file that tools/gen-guests.py
  regenerates and holds fresh in the gates. Go's ceiling is
  structural: struct literals are open — an omitted field is a nil
  func, not an error — so its compile-total form is what cmd/kaya-gen
  (a `//go:generate … kaya-gen -type T` directive, the stringer
  tradition; interface = sum, struct = record) emits: a positional
  function with one parameter per constructor, every argument
  required, the literals' parameter types standing as the arm labels.
  Java's annotation processor (tools/java-processor, on `@KayaGen`;
  sealed interface = sum, record = record) generates the staged
  builder — the Immutables idiom for named-and-required; Derive4J
  generates ADT eliminators the same way — where each stage's return
  type offers exactly the next constructor's arm and only the final
  arm yields the widget; records get exact-index field tokens and the
  named-setter patch. C#'s generator (tools/kaya-csgen, Roslyn syntax
  trees over `[KayaGen]` records — abstract = sum, plain = record — a
  standalone CLI rather than an in-build analyzer, so guests stay
  NuGet-free and the VM build compiles plain sources; dunet is the
  in-build precedent) emits an eliminator with one required delegate
  parameter per constructor, named arguments at the call site, and the
  same record surface. Swift's (tools/kaya-swift-gen, swift-syntax
  over `: KayaGen` conformances — an empty marker protocol; enum =
  sum, struct = record — the CasePaths shape, as a CLI rather than a
  macro so guests stay bare swiftc) emits the runtime conformance in a
  generated extension (KayaSumElement's prototypes and
  init(variant:values:), KayaRecord's prototype and init(values:) —
  nothing hand-written), typed field tokens in place of label strings,
  and an eliminator with one required labeled parameter per
  constructor. The typed-token arms product (`Arm<Note>(…)`,
  `arm(Note.class, …)`, prototype tokens) remains the floor the
  generated surfaces compile down to, still checked complete at
  declaration, never later. (TypeScript's
  ts-pattern marks the no-codegen ceiling — type-level union
  subtraction down to `never` — which none of these type systems can
  express; declaration-time checking is the honest floor without
  codegen.)
  Mutation is
  match-refined: a field write on a sum is reachable only through a
  case analysis of the model's current entry, whose arm hands back a
  handle refined to that constructor's fields. Never through a claimed
  tag — a claim is a dynamic cast — and the refinement must be fresh at
  write time because occurrences queue: a handler co-located in one
  constructor's case can run after the guest has already converted the
  entry, and re-eliminating at write time makes the stale arm simply
  not run, the fold-if-applicable answer to that race. The wire's
  update_field still carries the discriminant, as a *witness* of that
  match rather than a claim: the scene asserts it against the stored
  tag, turning every field delta into a consistency check between the
  binding's hand-written model and the core's table — the drift class
  that bit the move ops, structurally guarded at the op where drifting
  would otherwise write a type-correct field of the wrong constructor.
  Definition of done: the feed scene — notes and todos in one
  collection, one case per constructor, a promote handler exercising
  the variant-change restamp, a toggle through the refined patch, a
  derived signal folding over the sum — green on the full matrix from
  every guest.
- The conformance gallery is the definition of done. A widget is admitted
  when its scene passes on every platform, and the scene list grows one
  widget at a time, seeded by the layout-normalization worklist scenes.
- Lowest-common-denominator disputes surface at admission time, while the
  widget's semantics are being normalized across all platforms at once,
  before any single backend's assumptions harden into the API.

## Open questions

The architectural questions raised during design (transport formats,
template encoding, the expression set, `For` with the row window, the
display-list plan, the versioning model, IME contract details, binding and
backend order) are resolved and folded into the sections above. What
remains is implementation-scale:

1. The binding style guide: expand the conventions section into the
   versioned deliverable it commits to. (The former slot-syntax question
   dissolved, since the slot schema is the component function's
   signature.) DEPRIORITIZED 2026-07-24 — kaya maintains its own
   bindings, so cross-binding consistency comes from one set of hands
   plus the gates, not from a document; a style guide is what you write
   when OUTSIDE contributors author bindings. The per-family spellings
   stay ratified and in force. See docs/deferred.md for the three items
   filed under this heading that are NOT style and keep their own
   standing.
2. Shared-arena reclamation: resolved — refcount, shipped with the
   blob channel and the Image widget (see the transport section's blob
   table). The generation alternative lost: the Arc already tracks the
   only fact a generation scheme would approximate, and a stuck
   consumer pins one blob, never an epoch.
3. The Vello scene-encoding subset for v2 display lists. Still open,
   ~~arrives with Canvas, after v1~~ — RE-FILED 2026-08-26 against the
   PIXEL-HANDOFF arm of "Custom drawing" below, which is the feature it
   was written about. The Canvas WIDGET is ratified without it: the core
   rasterizes kaya's own op vocabulary into a buffer and backends blit
   (docs/canvas-plan.md, RATIFIED 2026-08-26), so no rasterizer's format
   reaches a binding.
4. The window vocabulary: resolved — see "Presentation contexts"
   (ratified 2026-07-21). Windows, modal presentations, and navigation
   are three context types with three unmixed lifecycle grammars;
   phase 4 landed windows (primary props, capability-gated
   auxiliaries, the close veto class — the `window` and `panels`
   scenes), alerts landed next, and
   navigation is ratified (core-owned stacks, retained-until-popped
   entries, the intercept_back veto transplant — see the section);
   sections landed too (ratified 2026-07-22, see "Sections (tabs)");
   root-hosting modals remain recorded as future. Milestone 1's
   reserved mount target 0 remains the implicit primary window.

The v1 widget set and the gallery scene list are covered in "v1 scope and
delivery process"; the scene list grows per widget admission.

## Appendix: the shape of an app (Python sugar)

All state at rest is core-owned; the guest language is the transition
function. Bare guest values, like the f-string below, exist only in flight.

```python
app        = kaya.App("Todos")
todos      = app.collection(key="id")   # keyed collection signal
items_left = app.signal("")

def todo_row(row):                      # component function; runs once, at record time
    with kaya.hbox(spacing=8):          # slot schema = the function signature
        kaya.checkbox(checked=row.done, on_toggle=row.toggle)
        kaya.label(text=row.title, grow=1)

with app.window(title="Todos"):
    with kaya.vbox(spacing=12):
        # Uncontrolled: the widget owns its text and reports edits as
        # occurrences; the app folds them into its own state. No read-back.
        entry = kaya.entry(on_change=set_draft)
        kaya.button("Add", on_click=lambda: add(entry))
        kaya.for_each(todos, todo_row)              # For(collection, component fn)
        kaya.label(text=items_left)                 # bound (signal ref)
        kaya.label(text="Todos")                    # constant

draft = ""                                          # plain app state, fed by occurrences

def set_draft(text):
    global draft
    draft = text

def add(entry):
    with app.transaction():                         # atomic multi-signal write
        todos.append({"id": kaya.key(), "title": draft,  # the app's own state
                      "done": False, "toggle": toggle})
        entry.clear()                               # one-shot command
        set_draft("")
        n = sum(1 for t in todos if not t["done"])
        items_left.set(f"{n} item left" if n == 1 else f"{n} items left")

app.run()
```

`kaya.label(text=items_left)` lowers to three wire records in the
submitted transaction (create, text binding, attach), written directly
by the binding's generated wire layer — the builder-function shape was
never needed (see the API-layers note). The `with` sugar, the tracer,
and the derived-signal helpers are binding-side and invisible below
the ABI.

## Practical notes

- The wire format is declared, not described: `KayaRecordHeader` and the
  per-kind record structs (`KayaRecordButtonClicked`, …) are `#[repr(C)]`
  types in the crate, exported through kaya.h (cbindgen needs them in the
  export include list, since no function signature references them, and
  needs constants to be literals — path-valued consts are silently
  dropped, so compile-time asserts pin them to the ring's values). Direct
  consumers cast into the ring instead of bit-twiddling; the Go example
  includes kaya.h, the C# example mirrors the structs.
- `tools/validate-mac.py` runs every scene natively on macOS across all
  EIGHT bindings (Rust, Python, Go, C#, OCaml, Haskell, Swift, Java) on
  the SwiftUI backend; `tools/linux/run-suites.sh` runs seven of them
  plus the C floor in a container, under both X11 and Wayland;
  `tools/deploy-win.py` runs five (Rust, Python, Go, C#, Java) on the
  Windows VM; the two phone lanes run their own guest tiers. The leg
  count is the matrix's own answer, not a number to maintain here.
- Binding order: the Rust crate exists by construction (in-process, no
  C ABI). Python is the first foreign binding. It is the slowest guest
  language and has no build-step culture, so it exercises the signal
  substrate exactly as designed, and its GUI options are an underserved
  area. Further bindings are unordered for now.
- The crate name `kaya` is reserved on crates.io (placeholder v0.0.0,
  published 2026-07-12, empty lib). The `repository` field has been added
  to `crates/kaya/Cargo.toml`; add a crate-level README before the next
  publish.
- Toolchain policy: one C toolchain family, LLVM/clang, hardcoded on every
  platform. Supporting multiple C compilers is a non-goal. kaya has no
  C or C++ sources (`windows-rs` and `objc2` generate pure Rust), so the
  C compiler only surfaces in build scripts, linking, and the validation
  suite's cgo. On Windows this means the msvc ABI without the MSVC
  compiler: cargo-xwin drives clang-cl and lld-link against Microsoft's
  own SDK import libraries. The gnu/MinGW ABI is avoided deliberately
  (WinRT import-lib coverage lags, and PDB debugging assumes msvc). The
  flake pins the Rust toolchain with the Windows msvc targets via
  rust-overlay and carries cargo-xwin plus the validation languages.
  Windows CRT policy (settled after trying full `+crt-static` first):
  hybrid linkage via the `static_vcruntime` crate in build.rs — static
  vcruntime, dynamic UCRT. vcruntime is not an OS contract (it arrives
  with the VC++ redist), so it is linked in; the UCRT ships with Windows
  10+ and stays dynamic so the OS keeps servicing it. The crate applies
  to release builds only, which sets the deployment rule: release
  artifacts are self-contained and are what gets deployed or shipped;
  debug builds import vcruntime140.dll and are for machines that have
  it. Verified under clang-cl/lld-link (cargo-xwin), so this coexists
  with the clang-everywhere policy — "requires the MSVC toolchain" in
  that crate's docs means the msvc target family, not cl.exe.
  Alternatives weighed: full static CRT (works, but freezes the UCRT
  copy against OS servicing); the gnu/MinGW target (rejected above on
  ABI grounds); bundling vcruntime140.dll or requiring the redist
  (rejected — reintroduces install steps). One hygiene rule either way,
  already satisfied by the protocol's construction: CRT-owned resources
  (FILE*, memory freed by the other side) never cross the ABI.
- Windows testing runs in a UTM Windows 11 ARM VM on the Apple hypervisor
  (target `aarch64-pc-windows-msvc`), following the portsh playbook
  (~/Projects/portsh/docs/windows-vm.md): OpenSSH server in the guest,
  key auth, artifacts pushed with scp and driven over ssh, VM
  snapshotted once configured. Cross-compile on the host with
  cargo-xwin; the guest only runs binaries and the Python/Go validation
  suite. Automation notes from the first run: `utmctl start` /
  `utmctl exec` (SYSTEM-level guest agent) can bring the VM and sshd up
  headlessly; GUI processes cannot run in the SSH service session, so
  tests run in the console user's session via `schtasks /create /it`
  plus `schtasks /run`, with output redirected to a file and read back.
  `tools/deploy-win.py user@host [--provision] [rust|python|go|csharp|java|all|<scene>_<lang>]`
  packages the whole flow: artifact push, per-suite scheduled tasks
  (`tools/guest/*.cmd`, CRLF enforced via .gitattributes), output
  polling. The Windows App Runtime installer is a one-time provision
  (`--provision`); Python, Go, and an llvm-mingw ucrt-aarch64 toolchain
  (cgo's C compiler, per the clang-everywhere policy) are one-time winget
  or unzip installs, listed in the script header.
- macOS development needs no Xcode, either the GUI or `xcodebuild`. The
  macOS build links via `objc2` against the SDK from the Command Line
  Tools or nixpkgs' apple-sdk, the SwiftUI interpreter dylib compiles
  with the toolchain's plain `swiftc`, and `cargo run` launches unbundled
  binaries directly, which is sufficient for the conformance gallery. A
  minimal `.app` bundle (scripted, or via `cargo-bundle`) is needed only
  for bundle-identity features: the app-menu name, `Info.plist` behaviors,
  TCC prompts, notifications. Distribution eventually needs the standard
  CLI tail of `codesign` (Developer ID), `notarytool`, `stapler`, and
  `spctl`, plus a one-time GUI certificate setup.
