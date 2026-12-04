# Hacking on kaya — workflows and recipes

Companion to CLAUDE.md/AGENTS.md (operating rules) and DESIGN.md (the
architecture). This file is the how-to layer: the recipes that repeat.

## Repo map (the load-bearing paths)

- `crates/kaya/src/` — the core: `spec.rs` (the protocol as data, the
  root document), `protocol.rs` (in-memory enums), `wire.rs` (byte
  codecs), `scene.rs` (the reducer + validation), `capi.rs` (C ABI +
  KAYA_ constants with const-asserts), `app.rs` (the Rust guest API),
  `harness.rs` (the scene-script interpreter + Stage trait), one file
  per backend (`gtk.rs`, `winui/`, the SwiftUI/Compose interpreters,
  `android.rs`), `swiftui_host.rs` (the vtable the SwiftUI dylib gets),
  `ring.rs` (the occurrence ring).
- `swift/KayaSwiftUI.swift` and
  `android/kaya/src/main/kotlin/dev/kaya/KayaCompose.kt` — the two
  interpreter backends (own their node trees across the C ABI).
- `tools/kaya-bindgen/` — emits the 9 generated wire files
  (bindings/<lang>/...wire...) from spec.rs.
- `bindings/<lang>/` — per-language: generated wire file + hand-written
  runtime + layer-3 surface.
- `cmd/kaya-gen`, `tools/java-processor`, `tools/kaya-csgen`,
  `tools/kaya-swift-gen` — the KayaGen generators (record/sum surfaces
  from guest type declarations), driven by `tools/gen-guests.py`.
- `guests/<lang>/` — the example scenes, one project per language.
- `tools/scenes/*.steps` — the shared scene scripts. TWO transports, no
  registry: `KAYA_SELFTEST_SCRIPT` carries the script's TEXT (the
  interpreters need this — an iOS bundle or an Android intent shares no
  filesystem with the runner), and otherwise the Rust backends read
  `$KAYA_SCENES_DIR/<scene>.steps` FROM DISK at run time. Editing a
  .steps file needs no rebuild; only the default directory is baked in.
  deploy-win ships tools/scenes to the VM and points KAYA_SCENES_DIR at
  it; the linux container points it at the mount.
- `tools/checks/` + `tools/check-*.py` — the gate layer.

## Running one mac leg by hand

    tools/run-leg.py <scene> <lang> [--build] [--appearance=dark]

It runs the leg exactly as tools/validate-mac.py would (the same
command and env, from tools/lib/lanes/mac.py), and REFUSES a stale
libkaya or SwiftUI interpreter first, naming the build — a hand-spelled
env line once ran the interpreter from before the edit and spent a
failure on it (docs/traps.md). `--build` rebuilds both before running.
A Rust leg's example is built and restaged on EVERY run, --build or not:
it links the core statically, so the two dylibs vouch for nothing it
runs (docs/traps.md: A hand-run leg uses whatever interpreter).

`--build` rebuilds libkaya and the interpreter. The leg's own language is
built the way the lane builds it on EVERY run, --build or not (the seven
compiled languages share one copy of each build with tools/validate-mac.py,
in tools/lib/lanes/mac.py's GUEST_BUILDS), because no build id vouches for
a guest binary: a go leg run without --build after a guest edit failed on
last build's label and read as a binding defect (docs/traps.md
2026-09-14). Every one of those builds stamps the spec hash it compiled
against into target/guest-specs/<lang>.spec, and a run whose staged guest
carries another spec is refused by name — both hashes, and the panic the
leg would otherwise die of — rather than started.

A HAND RUN THAT GOES RED LEAVES THE LANE'S OWN BUNDLE. run-leg opens a
flight-recorder run of its own (one run, one leg) and wires the leg
through the same `MacRecorder.watched_leg` and `mac_leg` the pool calls,
so a red prints `flightrec: bundle <path>` with every mac section — the
leg's log, the verb trace, the guest's own window or the desktop, the
window census, the sampler, the sample, WindowServer's load, the bounded
unified log — present or carrying a sentence saying what was measured
instead. Read that first (CLAUDE.md's rule); the leg is also teed to
`target/run-leg-<scene>-<lang>.log`, which is the bundle's `leg-log`. A
green run builds no bundle and writes one journal record. The journal
keeps the newest 20 runs, hand runs included, so a loop of them ages out
older lane runs; a pruned run's red bundles move to `red/` and stay
(the "read a failed leg" row below).

STEPS OTHER THAN THE SCENE'S: `KAYA_SELFTEST_SCRIPT` in the environment
is kept over the ones lane.leg_env reads from tools/scenes (the capture
route, below — a `settle` where the photograph goes, or one expectation
changed to watch a red), and the run prints that it took them, since a
leg naming one scene and running another's steps is the trap that env
per leg exists for.

## Hand tools — how the lanes reach each toolchain, so a hand run does too

Every toolchain the lanes use is wrapped or routed, and the bare name
fails inside the dev shell. A "not found" is a question about the
route, not an answer about the tool (the rule cost a session an
afternoon twice, 2026-09-07). The routes:

| I want to… | the route |
|---|---|
| compile Swift | `source tools/lib/swift-toolchain.sh` first — bare `swiftc` is a shim in the dev shell that says so and exits. THE BINDING IS A PACKAGE TARGET (Package.swift, Swift 6 language mode): build it with `kaya_swift build --disable-automatic-resolution --scratch-path target/swiftpm`, then compile a guest against it with `kaya_swift_guestc -I target/swiftpm/debug/Modules -I bindings/swift/CKaya <guest> target/swiftpm/debug/libKaya.a -L target/debug -lkaya`. For the simulator add `--triple arm64-apple-ios16.0-simulator -Xswiftc -sdk -Xswiftc <iPhoneSimulator SDK> -Xcc -isysroot -Xcc <same>` and read the output through `target/swiftpm-ios/debug/` — `--triple` alone picks the macOS sysroot and cannot load the standard library. The SwiftUI interpreter is NOT in the package: it keeps `-import-objc-header crates/kaya/include/kaya.h` (tools/swiftui/build-dylib.sh). Guests use `KayaApp.run { app in ... }` and `kaya_swift_guestc`, which selects Swift 6 through the app-thread executor. The interpreter keeps Swift 5 and uses `kaya_swiftc`; tools/check-pins.py holds the separate routes. See docs/measurements/swift-executor-2026-09-18.md |
| compile the Java tier by hand | `javac --release 21 -encoding UTF-8 -d <out> bindings/java-desktop/dev/kaya/KayaRing.java bindings/java/dev/kaya/*.java guests/java/dev/kaya/guests/*.java` — the dev shell's JDK is zulu 21, and `--release 21` is not optional: every javac in the repo states it and tools/check-pins.py refuses one that does not, because a bare javac compiles at whatever level the JDK on PATH defaults to. The Android half is one language level's worth narrower than the desktop's — ART has no `Thread.ofVirtual()` at any compileSdk — so a shared guest that compiles here can still fail `:javahost:compileDebugJavaWithJavac` |
| talk to the simulators | `DEVELOPER_DIR=/Applications/Xcode-*.app/Contents/Developer /usr/bin/xcrun simctl …` with `SDKROOT` unset: the dev shell points both at the nix SDK, which has no simctl (tools/ios/run-sim.py does this itself). The pool is kaya-sim-0..2 and kaya-sim-pad |
| photograph a guest window on the mac | `flightrec_lane.MacRecorder(ROOT).shot_pid(pid, dest)` — by pid, never the screen; it compiles tools/mac/flightrec-winlist.swift itself |
| photograph a guest window on GTK | `tools/linux/shot-gtk.py <scene> <out.png> [--layout appmenu:close] [--hold-after N] [--guest tasks] [--env KAYA_LOCALE=ar-EG] [--then STEP] [--go]` — `--then` runs a step at the hold point for a state no scene step leaves showing (an open context menu, or a menu bar menu through `menu_open "Format>Paragraph Style"`), `--wayland` runs the guest on a headless sway of its own and shoots it with grim, `--go` runs a Go app's scene (the chat app), `--guest` names the example when the scene runs another's (tasksrtl and tasksbig run tasks), `--env` hands the guest a knob (the compliance page's Arabic and 200% captures); checked build and core verification, then the scene's Rust example under Xvfb, held after step N, shot and cropped into per-run files; `<out.png>.log` retains build, capture and guest output even on failure. A failed build or capture leaves any previous requested image untouched, not newly validated. `--layout` selects desktop controls; without it, kaya's fallback (docs/gtk-chrome.md). View every capture before publication. |
| photograph a guest window on the VM | `tools/guest/shot-window.ps1 -Process <exe stem> -Out C:\kaya\…png`, run through a schtasks interactive task (`/it`) via `run-hidden-args.vbs` so no console takes the foreground. A menu bar menu drawn open: hold the guest with its own steps (`KAYA_SCENES_DIR` naming a folder with the scene's prefix, then `menu_open "<path>"` and a `settle`) and shoot during the settle |
| build one platform's app artifact by hand | `tools/package.py mac\|linux\|windows\|android\|ios [<exe>] [--out DIR]` (docs/packaging-plan.md): the arms are tools/lib/packaging/*.py, the manifest reader is identity.py, and `--install` on linux copies the staged XDG tree under ~/.local/share. The mac arm ships optimized: it carries target/swiftui-release's interpreter and refuses one, or a linked core, whose opt-level marker reads 0, so build with `tools/swiftui/build-dylib.sh --release` and `cargo build --locked --release` first (docs/traps.md, the mac app's interaction latency). |
| run an app by hand the way it ships (mac) | `tools/swiftui/build-dylib.sh --release`, then launch with `KAYA_SWIFTUI_LIB=target/swiftui-release/libkaya_swiftui.dylib` and, for a guest that loads the core at run time (Python, the KAYA_LIB languages), `KAYA_LIB=target/release/libkaya.dylib`; the lanes' pair under target/swiftui and target/debug is unoptimized. |
| start a python, java, C# or JS app on the mac | through its host, never the runtime's own binary (docs/traps.md, SwiftUI resolves its design generation from the MAIN EXECUTABLE's SDK stamp): `target/mac-hosts/kaya-python guests/python/<app>.py`, `kaya-node guests/js/<app>.ts`, `kaya-dotnet <app>.dll`, `kaya-java -XstartOnFirstThread -cp <classes> <Main>` — the same argv the runtime's own binary takes. run-leg builds a leg's host; all four: `python3 -c 'import sys; sys.path.insert(0, "tools/lib"); from lanes import mac; sys.exit(mac.build_hosts("."))'`. |
| regenerate the example app's mark | `tools/regen-mark.py` (`--check` compares without writing), the ONE caller of mark.py's `render_png`; every packaging step resamples the committed 1024px file instead. |
| build the Windows package by hand | `tools/package.py windows <exe> --out DIR` writes the MSIX staging directory (tools/lib/packaging/windows.py); makeappx and signtool live only on the VM, so the pack, the signature and the install are `tools/guest/pkg-install.ps1`, started through `schtasks /it` (tools/deploy-win.py's `package` phase, run for `all` and for a packaged leg by name). The ssh session is elevated, but `Add-AppxPackage` never works there (docs/traps.md, the PLM entry). |
| run a packaged Windows leg | `tools/deploy-win.py akhil@192.168.64.2 notifypkg_rust` (or `taskspkg_rust`): the same guests out of the installed MSIX. Their launchers are a PAIR — `run_<leg>.cmd` is the lane's door, `pkg_<leg>.cmd` runs inside the package and sets the harness environment, since `Invoke-CommandInDesktopPackage` carries none of the caller's. Every launcher is derived from the roster by tools/lib/win_launchers.py and written to target/win-launchers at deploy. |
| compile a Windows resource script | `nix shell nixpkgs#llvm -c llvm-rc -no-preprocess` — the bare `llvm-rc` runs the nix-wrapped clang as its preprocessor and dies on `-fPIC` for an MSVC target. |
| drive a two-act scene on a warm emulator by hand | the ordinary `am start … --es KAYA_SELFTEST <scene> --es KAYA_SELFTEST_SCRIPT '<steps with a bare relaunch in them>'`; once logcat carries `KAYA_SELFTEST: ACT 1 OK` and `pidof <pkg>` is empty, tap the row the app named in `KAYA_RELAUNCH: door notify_tap … title=<t>` (`cmd statusbar expand-notifications`, `uiautomator dump`, tap the row's centre, `cmd statusbar collapse`). NEVER `am force-stop` between the acts: it cancels the app's notifications and takes the door with it (docs/traps.md). |
| read a second act's artifacts on Android | `adb -s <serial> exec-out run-as <pkg> ls files/act2/<the manifest's id>` and `… cat files/act2/<id>/act2.verdict`. The cat exits 0 on a missing file with its own error on the stream, so read the content, never the code (docs/traps.md). |
| hand-run one notify or tasks leg with its second act on Linux | `docker run --rm -v <repo>:/work kaya-linux bash -c '…'` with a display and the scene dir; `tools/linux/notify-leg.sh portal [tools/linux/a11y-leg.sh] <guest>` does the rest and drives act two itself whenever act one left a marker (tools/linux/act2.py, the recorder's Invoke as the tap). |
| hand-run the taskspersist leg with its plain door on Linux | the same container shape, running `python3 tools/linux/persist-leg.py <guest>` under `KAYA_SELFTEST=taskspersist`: it stages the app's desktop entry into its own XDG home, runs act one, pushes `tools/linux/launch-entry.py <entry>` (never `gio launch`, which loses its Activate under load; docs/traps.md) and joins act two, printing the door record (tools/linux/door_record.py) and act two under `--- act two ---`; `--self-test` watches its six refusals. |
| hand-run the links leg on a lane | mac: `tools/run-leg.py links rust --build` (the cold door is `open -a` on the leg's own bundle); linux: `python3 tools/linux/link-leg.py <guest>` in the container under `KAYA_SELFTEST=links` (`gio open`, never xdg-open; `--self-test` watches eleven refusals); android: `KAYA_ONLY=links tools/android/run-emulator.py` (the door is `am start -a VIEW -d <url> -p <package>`); windows: `tools/deploy-win.py akhil@192.168.64.2 links_rust` (tools/guest/relaunch-link.ps1 reads the URL from `C:\kaya\legs\<leg>\relaunch-url.txt` and refuses by name when the shell started another exe); iOS: the rust-swiftui suite's links leg, whose device preflight uninstalls every other dev.kaya.* bundle (the sole-claimant rule) and answers SpringBoard's one-time `Open in …?` through the driver. |
| hand-run one android scene | `KAYA_ONLY=<scene> tools/android/run-emulator.py` on the warm pool takes every suite's leg for that scene — a filter that matches no leg is refused rather than printing a verdict over an empty run; `run-as dev.kaya.rusthost ls shared_prefs` reads the scratch store back, and `check_real_prefs` after every suite refuses the app's REAL domain on any device. |
| sweep cargo's build caches by hand | `python3 tools/lib/target_sweep.py [--dry-run] target` (stdlib, no dev shell needed): its self-test, then one line per cargo profile under the directory saying what it removed, what it freed, the size after and how that filesystem's atime answers a read. The linux volume: `docker run --rm -v kaya-linux-target:/work/target-linux -v $PWD/tools/lib:/sweep:ro kaya-linux python3 /sweep/target_sweep.py /work/target-linux`. validate-all runs both at the end of every run; deleting a profile's `.kaya-target-sweep.json` restarts its 14 days on the host (docs/traps.md, the host's atime is not last use). |
| read a matrix's lane logs after the next matrix has run | `target/validate-lanes/runs/<stamp>/<lane>.log`, one directory per validate-all run (newest 20 kept) beside the overwritten `target/validate-lanes/<lane>.log` — a duration anomaly is read PER LEG against the run before it, which the S4 windows reading could not be. |
| read a two-act leg's second half on Linux | it is in the leg log under `--- act two ---` (the relaunched process's own stdout, kept by tools/linux/act2-exec.sh) with act2.py's join above it; a D-Bus-activated process's stdio is otherwise the bus daemon's and is thrown away. |
| measure the macOS closed-app relaunch | `tools/mac/notifyprobe/build.sh`, then the executable with `NOTIFYPROBE_PROVISIONAL=1 NOTIFYPROBE_EXIT_AFTER_POST=1`: it posts and exits with the notification delivered, and every launch appends to `/tmp/notifyprobe.log`. Tap the row through the accessibility API on an idle host (docs/traps.md) and the relaunched pid's `ACTIVATED` line is the answer. |
| run one mac leg whose scene has a `relaunch` | `tools/run-leg.py tasks rust --build` runs BOTH acts and joins them: act one publishes `KAYA_SELFTEST: ACT 1 OK`, the runner starts the same bundle with `KAYA_LAUNCH_NOTIFICATION`, and act two's verdict is read back out of `<state>/act2/<id>/act2.verdict`. |
| open the closed-app door by hand (windows) | `ssh akhil@192.168.64.2 'schtasks /create /tn kaya_door /tr "C:\kaya\relaunch-com.cmd <leg> {<clsid>} <aumid> kaya 1 dev.kaya.aurora.notes -" /sc once /st 00:00 /it /rl highest /f && schtasks /run /tn kaya_door'`, then `type C:\kaya\out_<leg>-act2.txt`. The class id is `python3 -c "import uuid;print(uuid.uuid5(uuid.NAMESPACE_DNS,'dev.kaya.aurora.notes'))"` unpackaged and `…'dev.kaya.aurora.notes!tasks'` packaged. NEVER over ssh: COM starts the server in the caller's session and session 0 has no window station. |
| open the plain relaunch door by hand (windows) | the same schtasks shape running `C:\kaya\relaunch-launch.ps1` (tools/guest/) for the leg, which refuses BEFORE launching when act one left no marker or the exe is not on the guest, and prints `code ?` when Start-Process's own object will not answer; `type C:\kaya\out_<leg>-act2.txt` reads act two. |
| ask the Windows notification platform whether it delivers | `tools/guest/notify-ready.ps1` through a schtasks /it task (the shape `notify_ready()` in tools/deploy-win.py runs before any leg): it posts one toast under the app's AUMID, reads the history back and removes it, printing `setting=<Enabled|DisabledForUser> delivered=<n>`. NEVER read the two toast globals back from the registry — the platform reads them lazily (docs/traps.md). |
| read the toast activator's registration | `ssh akhil@192.168.64.2 'reg query "HKCU\Software\Classes\CLSID\{E92B7311-E2B0-5787-BCEA-7DD6B24F166B}\LocalServer32"'` and `reg query "HKCU\Software\Classes\AppUserModelId\dev.kaya.aurora.notes"` (DisplayName, IconUri, CustomActivator). |
| probe macOS notifications without a lane | `tools/mac/notifyprobe/build.sh` builds a bundle-wrapped probe and prints its executable; `NOTIFYPROBE_ID=<id> NOTIFYPROBE_PROVISIONAL=1 <exe>` posts, reads the centre's delivered list back and prints the authorization it measured. A banner request from a headless process is refused AND burns the id for good (docs/traps.md, "A headless macOS notification request burns its bundle id") — probe with a fresh id, and provisionally. |
| probe iOS notifications without a lane | tools/ios/notifyprobe is the mac probe's twin, a minimal simulator .app that asks provisionally, posts and reads the centre's delivered list back; the XCUITest driver's `shade` verb pulls the cover sheet, reveals the list and prints every notification cell with its subtree, and `sb_drag` drags SpringBoard by coordinate. A screen-coordinate tap lands nowhere in that sheet, and no route activates a cell on the simulator (docs/traps.md, "The iOS simulator's shade will not activate a notification"). |
| measure the canvas rasterizers on a paired iPhone | `tools/ios/gpuprobe/build.py --out FILE` builds the probe crate (tools/ios/gpuprobe/probe: vello_cpu, vello_hybrid and classic vello on the same op streams) for aarch64-apple-ios, signs it with the Apple Development identity against the one downloaded profile (which decides the bundle id, scopeprobe's rule), installs and launches it with the console attached and copies the report back; `--mac` runs the same probe on this host. The phone must be unlocked at launch. Records: docs/measurements/canvas-gpu-timing-iphone-2026-09-10.txt |
| drive the rich text protocol against automerge | `cd tools/richtext/automerge-probe && cargo run --release` (its own workspace; automerge never enters libkaya): kaya's mirror model beside an automerge document in UTF-8 bytes, through typing, toolbar acts, two peers merging and the caret oracle, every step compared with `spans()`. Record: docs/measurements/richtext-automerge-2026-09-11.txt |
| run a mac scene that posts notifications | the lane wraps it in a minimal .app (`BUNDLED_SCENES` and `stage_rust` in tools/lib/lanes/mac.py: Info.plist from guests/assets/identity.toml's `id`, ad-hoc signed, LaunchServices-registered); `tools/run-leg.py notify rust --build` does the same for one leg. A machine whose id was burned reads `refused` on every notify leg until System Settings › Notifications re-enables it. |
| probe GTK without a lane | `docker run --rm -i -v "$PWD":/work kaya-linux:latest bash -c 'xvfb-run -a …'` — python3-gi, Xvfb, weston and ImageMagick are in the image; `convert -trim` cuts a root-window grab to the window |
| run one Rust guest on a warm emulator | `adb -s emulator-5554 shell am start -W -n dev.kaya.rusthost/.MainActivity --es KAYA_SELFTEST <scene> --es KAYA_SELFTEST_SCRIPT '<steps folded with ;>'`; the pool stays booted between runs THE SINGLE QUOTES AROUND THE FOLDED SCRIPT ARE LOAD-BEARING: the device shell reads each `;` as a command separator without them (`shlex.quote` the script). |
| run one leg on the VM | `tools/deploy-win.py akhil@192.168.64.2 <leg>` (per-leg names are the grammar; `python` is the milestone2 python leg, not the python suite) |
| hand-run a linux capture leg | `KAYA_ONLY=capture-rust tools/validate-linux.py`; inside the container `tools/linux/capture-leg.py portal\|direct <guest>` owns the leg's PipeWire, WirePlumber, the four `tools/linux/pwsynth` synthetic devices, the portal grant (keyed on the empty app id an unsandboxed process has) and their proven stop; wayland legs take the camera portal, x11 legs PipeWire directly (docs/probes/capture-2026-10-01/linux-measured.md) |
| watch a mac scene negative fail | `tools/mac/scene-negative.py <scene> <lang> <file> <pattern> <repl> "<red sentence>"`: one cut (exactly one substitution, printed), run-leg --build, restore from a saved copy with its sha256 compared, and WATCHED RED only when the leg failed with that sentence in its own output, both artifacts still carried the doctored tree's id after the leg, and the host did not sleep inside the window. The tree is doctored while the leg runs, so nothing else on the host may build then (docs/traps.md, the capture rate cut) |
| hold a scene still for a capture | give the guest its own steps through `KAYA_SELFTEST_SCRIPT` (the mac lane sets it from tools/scenes in `lanes.mac.leg_env`, so build that env and replace the one key) with `settle 9000` where the photograph goes; the tree stays untouched. On the mac, `KAYA_SELFTEST_SCRIPT="$(cat <yours>)" tools/run-leg.py <scene> <lang>` keeps yours over the scene's and prints that it did |
| photograph a mac app's menus drawn open | `tools/mac/menu-shot.py <scene> <lang> <steps> <outdir> <menu>...` (a menu is `Format`, `Format>Paragraph Style`, or a bar position `#5`): the steps end in a `settle` under run-leg's 120 s; the leg runs with KAYA_WINDOW_FRONT=regular, because the guests are `.accessory` and an accessory app HAS NO MENU BAR, which is why every earlier attempt photographed someone else's window. The picture is the guest's own windows and open menus, each shot by window id and composed on grey (no menu bar strip); it refuses if a window to compose is another pid's, and while the host has seen input in the last 20 s that was not its own (docs/traps.md, the menu-shot rect capture). View every shot |
| read a failed leg | the flight recorder's bundle first: `~/.local/state/kaya/flightrec/runs/<run>/bundles/<lane>-<leg>/` while its run is among the newest 20, then `~/.local/state/kaya/flightrec/red/<run>/bundles/<lane>-<leg>/` (the run's journal beside it) for 90 days, the oldest removed first past 2 GB; `tools/lib/flightrec.py prune --dry-run` lists every kept red bundle and what the next prune would move or remove — the leg log, the verb trace, a PICTURE of what the user would have seen, and each lane's own sections, every one present or carrying a sentence saying what was measured instead; the leg's log prints them all with their sizes. The table is in "The flight recorder's bundle, lane by lane" below |

Windows `KAYA_RECORD=1` runs legs serially, regardless of KAYA_WIN_JOBS. A
guest's title replaces the tile suffix record-win uses as identity, so pooled
recording mixes windows into slot 0 (docs/traps.md). The recorder transcript is
retained beside the films; empty frame selections print their slot and time range.

## The regeneration workflow (any spec.rs change)

1. Edit `crates/kaya/src/spec.rs` (records, enums, PROPS). The spec
   hash moves automatically.
2. `cargo test -p kaya --features harness --locked` — the pin tables
   (`tx_kinds_match_wire`,
   `apply_and_occurrence_kinds_match_wire`, `enums_match_wire`,
   `c_abi_constants_cover_the_spec`, round-trips) fail until
   protocol.rs / wire.rs / capi.rs carry matching arms and constants.
   The compiler's non-exhaustive-match errors are the checklist —
   follow them.
3. `tools/gen-header.py` (kaya.h via cbindgen), `tools/gen-bindings.py`
   (the 9 wire files). `cargo build --lib` so the dylib carries the new
   hash — every runtime asserts hash agreement at load, so stale
   artifacts fail loudly rather than decoding garbage. THE TWO
   INTERPRETERS COPY THE HASH BY HAND: `kayaSpecHash` near the top of
   swift/KayaSwiftUI.swift and `SPEC_HASH` in KayaCompose.kt take the
   value bindings/c/kaya_wire.h now carries (tools/check-verbs.py pins
   both, and a SwiftUI dylib built with the old one refuses to load
   against the new core at the first leg).
4. If guest-visible record/sum surfaces changed: `tools/gen-guests.py`.
   Commit generators together with their outputs (the `--check` form
   diffs against git HEAD).

## Adding a widget (the conformance-gallery recipe)

The slider and image commits are the worked examples. The ~30 touchpoints:

1. spec.rs: kind row (+ prop rows with PropKind; + occurrence row ONLY
   if interactive — display-only widgets like Label/Image have none).
2. protocol.rs/wire.rs/capi.rs: enums, constants, codec arms,
   const-asserts (compiler-driven).
3. scene.rs: `check_prop` (prop→kind), `prop_value_type` (prop→value
   type); tag creation arm if interactive.
4. Each Rust backend: NativeWidget variant, view() upcast, registry
   Vec, create arm, SetProp arms, Stage observation if the harness
   needs one.
5. Both interpreters: constants, scene-collect arm, apply/SetProp arm,
   render, step-verb arm (check-verbs enforces the constants).
6. harness.rs: TargetKind + parse arm + Stage method (make observation
   methods NO-DEFAULT so backends fail to compile rather than silently
   skip) + MockStage + grammar tests.
7. Layer-3 constructors in all 9 bindings, in BOTH construction zones —
   the LIVE one an app builds in its build closure and the TEMPLATE one
   inside a collection's prototype row (check-sugar-surface enforces
   both once the kind lands in the generated wire.py; the template half
   is the python census tools/tpl-surfaces.py). Two gate lists still
   spell the kinds by hand and refuse until the new name joins them:
   check-steps's TARGET_KINDS and tpl-surfaces's DEFAULT_KINDS, each
   held equal to wire.py by its own clause (docs/traps.md, "Two kind
   lists in the gates were hand-maintained"). A multi-word kind is
   spelled per language by check-sugar-surface's name derivation
   (date_picker / DatePicker / datePicker).
8. Gallery scene: extend tools/scenes/gallery.steps + every language's
   gallery guest. Scene strings byte-identical everywhere.
9. The full validation ladder.

Interactive widgets additionally follow the occurrence machinery: spec
`payload:` field, tag bytes at create, per-backend emit through the
control's own event path. The echo doctrine (ratified 2026-07-22,
DESIGN's Binding conventions): only the user's act emits — a property
write is configuration and NEVER echoes (GTK and WinUI arm an
apply_quiet guard around every interactive SetProp, because their
native change events cannot tell user from programmatic); commands
(clear) act like the user and DO emit. The gallery scene's quarter
button + signal-bound slider is the standing negative test.

## The blob channel (bulk payloads)

Payload bytes live once in core memory (`kaya_blob_register` — one
copy; refcounted `Arc`); every record stream carries 8-byte handles
only. Handles are consumed by ONE submit — re-register per transaction
that references the bytes (bindings do this automatically at encode
time for record fields). Pump-side handles are batch-local; interpreters
prefetch blob bytes on the pump thread before UI dispatch. The guest's
own buffer is never part of the refcount and may be freed the moment
register returns. Blobs are content, never identity — they cannot be
collection keys. See DESIGN.md's transport section for the doctrine.

## Suites and platforms

- The whole matrix: `tools/validate-all.py` — all five platform lanes run
  CONCURRENTLY by default. When Android finishes, one `nice -n 10` gate
  sweep starts, FOUR GATES WIDE since 2026-09-07 (`KAYA_GATE_JOBS`;
  gates.py's ALONE, AFTER, LAST and WEIGHT tables say which gates may not
  share the tree, which follows which, and the order), so it hides behind
  the longer lanes and the wall is the slowest lane. One gate at a time
  it was Android plus the sweep in series (654 + 422 = 1082s on the last
  such matrix); launched at t0 beside the lanes, four wide and niced, it
  slowed every lane by 150-200s for a 116s gain (matrix #24,
  docs/measurements/gate-sweep-2026-09-07.md), which is why it still
  waits. The per-lane ceilings below are the live budgets. `--serial` is for single-lane
  benchmarking, contention-free debugging, or recording mode. Per-lane
  logs print for any FAIL.
- macOS: `tools/validate-mac.py` (KAYA_JOBS=n for pool width, =1 for
  serial; KAYA_RECORD=1 for recording mode). Legs open real windows.
- Linux: `tools/validate-linux.py` (docker; X11 + Wayland rings;
  container builds use a separate target dir — never share mac build
  artifacts with the container). After touching `gtk.rs`, reach first
  for `tools/check-gtk.py` — a `cargo check` in the cached image, the
  compile rung `check-targets.py` cannot provide for GTK. Every bug in
  the first flex-layout-manager cut needed the container to surface;
  this is the cheap version of that trip.
- iOS: `tools/ios/run-sim.py` (env reaches the app via SIMCTL_CHILD_*).
  On every dedicated pool phone, preparation enumerates exact
  `dev.kaya.` bundle ids, uninstalls that finite list through `simctl`,
  then warms and probes LocalStorage before any leg. Do not keep an
  unrelated `dev.kaya.*` app on those UDIDs.
  THE LANE'S HANDS AND EYES ARE ONE RESIDENT XCUITEST DRIVER PER DEVICE
  (tools/ios/xcuidrive, docs/xcuidrive-plan.md), started at boot before
  admission and stopped at exit with the process list shown empty. It
  serves the picker verbs (`state`/`choose`/`cancel`/`savestate`/
  `savename`/`savepress`/`savecancel`), the paste prompt and the device
  pasteboard over two files, the protocol the interpreter already spoke
  to simdrive; simdrive and clipctl are gone (2026-09-02). Its
  `dev.kayalane.*` ids sit outside the `dev.kaya.` sweep on purpose.
  Admission drives the export probe's sheet through it on every run, and
  a real tap on kaya's `step` button (the `xcuidrive-proof` leg) proves
  the app-widget route. By hand: `KAYA_DRIVE_DIR` names a directory,
  write `<verb>` to `request` (part-then-rename), read `response`.
  An incomplete LocalStorage export flow (code 76) establishes neither
  a slow host nor an unhealthy provider. Read the driver's saved logs;
  never erase the pool to chase that code. To EXERCISE the recovery path on purpose,
  `KAYA_IOS_RESEED_TEST=<udid>` puts that healthy phone through erase,
  boot, driver restart, warm and probe once (fault injection, by hand).
  The `type` verb's keys on this lane are the driver's too.
- Android: `tools/android/run-emulator.py` (env via intent extras;
  scripts fold newlines to `;` for transport — comments are stripped
  first; verdicts read from logcat; on FAIL the runner dumps
  AndroidRuntime:E — crashes are otherwise hidden by the tag filter).
- Windows: `tools/deploy-win.py <user@host> [--provision]
  [rust|python|go|csharp|java|all|<scene>_<lang>]` — the
  UTM VM (default akhil@192.168.64.2; auto-starts it; the VM drops ICMP
  so probe via ssh, which `tools/probe-env.sh` does for every platform).
  THE VM EXCLUDES C:\kaya FROM DEFENDER'S REAL-TIME SCAN (2026-09-07):
  MsMpEng was the VM's top CPU consumer over its uptime (31,000
  CPU-seconds, ahead of the compositor), scanning every deployed file and
  every leg's process; with `Add-MpPreference -ExclusionPath C:\kaya`
  the lane standalone in skip mode read deploy 9s where it had read 28s
  and suites 221s where it had read 232s. `--provision` applies it, and
  every run prints which state it found (`deploy-win: Defender excludes
  …` or `DEFENDER SCANS …` naming the command), since it is VM state
  and a rebuilt VM starts without it.
- THE WINDOWS CAPTURE INSTALL (ruled 2026-10-02, docs/capture-plan.md §9;
  done on the VM 2026-10-02): the capture legs' synthetic devices are two
  Media Foundation virtual cameras and the VB-CABLE loopback, and both need
  an admin install once, plus one reboot. Every deploy prints which state
  it found (`deploy-win: capture install IN PLACE: …` or `NOT IN PLACE`),
  refuses capture legs on a VM without it, and re-copies its own DLL and
  class ids when the deployed DLL moved (the ssh session is elevated). On a
  rebuilt VM: run `tools/deploy-win.py <host> rust` once (it ships the
  script, the DLL and the helper to C:\kaya), copy the vendor zip beside
  them or let the script download it, then run the install IN THE CONSOLE
  SESSION, the way every guest payload runs:
  `ssh <host> 'schtasks /create /tn kaya_capinstall /tr "powershell -NoProfile -ExecutionPolicy Bypass -File C:\kaya\capture-install.ps1 -Mode install" /sc once /st 00:00 /it /rl highest /f && schtasks /run /tn kaya_capinstall'`,
  read `-Mode check` until it says `cable … staged: a reboot is owed`,
  delete the task, and reboot once. What it leaves on the machine
  (tools/guest/capture-install.ps1 holds every value):
  - `C:\Program Files\kaya-capture\kaya_winvcam.dll`, the arm64 media source
    the Frame Server loads (tools/winvcam, `cargo xwin build --locked
    --release --target aarch64-pc-windows-msvc`, static CRT), outside any
    user profile so the Frame Server's account can read it.
  - `HKLM\SOFTWARE\Classes\CLSID\{73D25515-3E88-5187-8020-696B652FA737}` and
    `…\{9D4DF51D-C03E-5430-9201-371FF0648E12}` (kaya Synthetic Camera 1,
    C83C1E; 2, 1E5AC8), each with `InprocServer32` = that path and
    `ThreadingModel` = Both. No camera exists until kaya-capture-lane makes
    one: they are SESSION-lifetime virtual cameras, current user, made by
    the runner around the capture legs and gone when it stops them.
  - VB-CABLE Driver Pack 45 from
    `https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack45.zip`
    (sha256 b950e39f01af1d04ea623c8f6d8eb9b6ea5c477c637295fabf20631c85116bfb,
    held by the script), installed by the vendor's own
    `VBCABLE_Setup_x64.exe -i -h` (silent; the x64 setup installs the ARM64
    driver): driver store `vbmmecable64_win10.inf` 3.3.1.7 (2024-10-07, as
    oem13.inf on this VM), device `ROOT\MEDIA\0000` "VB-Audio Virtual Cable",
    endpoints "CABLE Input" and "CABLE In 16ch" (render) and "CABLE Output"
    (capture), all named "(VB-Audio Virtual Cable)" only after the reboot.
    Donationware, used AS IS from the vendor's zip and never redistributed
    (its licence forbids folding it into another installer). Chosen over
    VirtualDrivers/Virtual-Audio-Driver, which is test-signed (it needs
    `bcdedit /set testsigning on`) and whose speaker does not feed its
    microphone (docs/probes/capture-2026-10-01/windows-measured.md).
  - the desktop-apps camera and microphone switches left on (`check` reads
    HKLM and HKCU ConsentStore and refuses a Deny).
  Uninstalling: the vendor setup's `-u -h`, the two CLSID keys, the
  directory, one reboot. The lane side is kaya-capture-lane (tools/winvcam,
  shipped flat to C:\kaya): deploy-win starts it through
  `tools/guest/capture-lane.cmd` as an interactive task before a capture
  leg, waits for `C:\kaya\capture-lane.ready`, and after the leg writes
  `C:\kaya\capture-lane.stop` and reads the process list back empty; the
  helper also leaves by itself at its wall-clock bound. Its log
  (`C:\kaya\capture-lane.log`, the session's device list included) is a red
  capture leg's `capture-devices` bundle section. By hand:
  `C:\kaya\kaya-capture-lane.exe list|frame <camera>|listen` in an
  interactive task. NEVER open the VM's "Line In": it is UTM's route to the
  host's own input, which is why the arm's wall refuses it under the harness.
- The accessibility scene is the one leg with an environment
  requirement of its own: GTK publishes an accessibility tree only
  under `GTK_A11Y=atspi` with a session bus and the AT-SPI launcher
  running, so the Linux legs go through `tools/linux/a11y-leg.sh`,
  which builds that session per leg and tears it down with it. It is
  per-leg because exported lane-wide it timed out eleven legs that
  never asked for accessibility. `tools/linux/atspi_probe.py` walks the
  bus by hand when a role or name needs measuring rather than guessing.
- The matrix enforces PER-LANE DURATION CEILINGS, not just the doctrine
  in CLAUDE.md's invariant 8: tools/validate-all.py fails a lane that
  exceeds its budget with "DURATION ANOMALY" even when every leg passed
  (today gates 490s, mac 560s, linux 470s, windows 520s, ios 540s,
  android 310s — the live numbers are validate-all.py's per-lane
  `case`, and each one carries the measurement that set it). A lane
  that slows by this much changed in KIND — look for work added to every
  leg before assuming load. Raise a ceiling in validate-all.py only with
  a reason, and set it from a COLD reading: a matrix on a commit that
  changes crates/kaya, so every lane rebuilds the core, never one whose
  lanes were pre-warmed (the maintainer, 2026-11-20: the ceiling measures
  the iteration loop in its worst case, which includes the rebuild;
  docs/measurements/lane-ceilings-2026-11-20.md).
- `DEPTH_SCENES` is the tier for a scene wired RUST-ONLY during a depth
  slice: it builds and runs the rust example without demanding the other
  languages' guests, which SCENES membership does. check-steps enforces
  the difference (a scene in SCENES whose per-language guests do not
  exist fails loudly). It is NOT empty today — validate-mac.py carries
  the current membership, and a scene graduates out of it into SCENES in
  the commit that gives every language a guest.
- Traces, all env-gated and permanent: `KAYA_AX_TRACE` dumps the REAL
  accessibility tree (gtk.rs, winui/mod.rs and KayaSwiftUI.swift all
  honour it — this is the tool for the class that cost most of a day),
  `KAYA_WINUI_TRACE` prints every WinUI op before applying it,
  `KAYA_ALIGN_TRACE` prints every child's cross rect, aligns, baseline
  and preferred sizes as GTK's `expect_aligned` classifier reads them
  (the instrument that found GtkPicture's 0x0 minimum),
  `KAYA_MENU_TRACE` proved the iPadOS menu-build laziness, and
  `KAYA_WINUI_NAV_PROBE` / `KAYA_WINUI_MENU_PROBE` isolate those two
  subsystems.
- The Android pool's panel: 360x800dp at density 160 by default (ruled
  2026-09-05, the most common Android phone box; a Pixel's 412dp sits in
  the 400..840 panes band the runner refuses). `KAYA_ANDROID_LCD=320x640
  tools/android/run-emulator.py compose` runs the compose suite on the
  old 320dp panel for an edge-case look — the AVD is reshaped and its
  quickboot snapshot reseeded once on each change of size, so switch back
  (unset the variable and run again) before the next matrix.
- Pool widths: `KAYA_JOBS` (mac/linux legs), `KAYA_ANDROID_EMUS`
  (emulators, default 4), `KAYA_IOS_SIMS` (simulators, default 3),
  `KAYA_WIN_JOBS` (windows legs, default 4). `tools/probe-env.sh
  --warm` boots the independent surfaces — the iOS simulator pool and
  the Windows VM — and refuses (exit 1) naming any surface it was asked
  to warm and did not; the coupled Android emulator pool is deliberately
  not its job, tools/android/run-emulator.py owns those boots.
- Scene selection everywhere: KAYA_SELFTEST=<scene> names the SCRIPT,
  never the app — two scenes can share one guest, and `split` and
  `listdetail` do. KAYA_SCENES_DIR overrides where the .steps files are
  read from (set by the windows and linux runners, which run the guest
  away from the source tree). There is no
  backend selection — the roster is one backend per platform
  (KAYA_BACKEND is gone); what remains is locating the SwiftUI
  interpreter dylib (KAYA_SWIFTUI_LIB — see validate-mac.py for the
  exact pattern).

## The linux image (tools/linux/Dockerfile)

The lane's image is Debian forky, pinned by digest, with apt frozen at
one snapshot.debian.org date (`ARG SNAPSHOT`); tools/check-pins.py holds
both. tools/validate-linux.py builds it as `kaya-linux:latest` on every
run, from cache unless the Dockerfile moved.

ROLLING BACK TO TRIXIE (GTK 4.18.6), the maintainer's condition on the
2026-10-07 move: `git revert` the commit that moved the image, then run
the lane. The backup image `kaya-linux:trixie-4.18-backup` that kept that
build cached was deleted on 2026-11-14 (the maintainer's ruling, after five
weeks on forky), so the revert's first lane run rebuilds the trixie image
from scratch against its pinned snapshot: about 5 minutes, measured for a
forky build that lost its tag (2026-10-07). The revert also takes back the
code changes the move needed (docs/deferred.md's ruling entry lists them),
which leaves the tree that passed on trixie.

## A target waits to resolve (ruled 2026-12-04)

Every step's targets go through ONE waiting resolver per runner before the
verb runs: harness.rs `await_targets` (the GTK and WinUI lanes),
KayaSwiftUI.swift `kayaAwaitTargets` (mac and iOS), KayaCompose.kt
`kayaAwaitTargets` (Android). A target that does not resolve yet is retried
every 50ms until it does or the step's 15s deadline passes, for an ACTION as
for an observation (the maintainer's ruling of 2026-12-04; docs/traps.md, a
click on a row the step before it creates). So a scene may act on a node an
earlier action creates without an expect in between.

- What counts as unresolved: a `kind@id[keys]` no live widget answers, or an
  acting verb's `kind#index` past its kind's registry (the core reads it
  through `Stage::kind_count`). An observation's index target is still the
  backend read's own business.
- A target that resolves but cannot be acted on (disabled, hidden, inside a
  collapsed expander) is NOT waited for: the verb's arm answers as before.
- The miss is one sentence in all three runners:
  `no such target <spec> after <N>ms: the <kind> registry holds <n>`, plus
  `, no live one carrying a11y_id "<id>"` for an id target, or
  `, a live one carries a11y_id "<id>" but none is keyed [<keys>]` when only
  the keys miss.
- The acting verbs are the core's (a Step that `is_assertion` calls false and
  whose `targets_mut` hands over a Target); the interpreters list them in
  `kayaActingVerbs`, and tools/check-verbs.py (tools/lib/target_wait.py)
  holds the three lists equal and each runner's call in place. A new acting
  verb is waited for in the core by construction and fails check-verbs until
  both interpreters list it.
- The guard on every lane is tools/scenes/stall.steps' `click button#3;
  click button@arrived`: the `late` handler sleeps on the app thread before
  it shows the button the second click names.

## Reading a failed lane leg (the instruments, 2026-09-06)

Every runner prints the verdict; what follows it is where the cause is,
and each lane prints its own instruments under a failed leg's log:

- `KAYA_HARNESS: scene ready after Nms` — every harness, the first line
  after the epoch: the gap between the script's handover and the scene's
  first mount. The first step's clock starts there (the scene-ready wait,
  tools/check-harness-ceiling.py). A leg that never prints it ended in the
  scene-ready sentence, not in a step.
- Android `KAYA_DIAG:` lines — the Compose runner's ring, dumped beside a
  FAILED verdict and echoed by tools/android/run-emulator.py: the verb's
  own dispatch with the node and tag it resolved, the widget's handler
  when a real tap ran it (`header tap`, `select tap`, `radio tap`), every
  apply batch, and the sort's own `apply columns`. A dispatch with no
  handler is a tap that never reached the lambda; a handler with no batch
  is a guest that never answered.
- Android `KAYA_DRAG_EVENT: aim …` — one line per drag: both boxes, both
  injected points and each point's distance to the nearest edge of the
  box the SETTLE observed, with the destination's node id, in screen
  pixels. `entered=0` beside an aim inside the box is the gesture's; an
  aim outside is the plan's. The runner's own `draganddrop #N` line says
  what schedule RAN: the press is held until the app's `KAYA_DRAG_STARTED`
  (`started after Nms`), then eight moves paced over a duration scaled by
  the host's one-minute load (the request's 1500ms at load 8 or under,
  capped at 4500ms), both numbers printed beside the load read.
- Linux `verb=clipboard` records — the flight recorder's, printed by
  tools/linux/run-suites.sh under a failed leg: each seed's settle
  (`rounds`/`ms`) and each read's premise AND answer (what another process
  listed against what this one was handed, and what materialized).
  `gtk_window_active` is on the line but names no cause: it reads false
  for the whole life of a green wayland leg (docs/traps.md).
- run-leg refusals: a compiled guest staged against another spec is
  named before the leg with both hashes; the leg's own language is built
  the lane's way on every run (docs/traps.md 2026-09-14), so the refusal
  is about a guest ANOTHER language staged.

## The flight recorder's bundle, lane by lane (2026-09-16)

Every failed leg prints `flightrec: bundle <path>` and then ONE LINE PER
SECTION with its state, its size and, for a skip, the sentence saying
what was measured — so what the bundle holds is on the lane's log and
nobody has to open the directory to find out what is missing. The shape
is declared in ONE place per half: `SECTIONS` in
tools/lib/flightrec_lane.py for mac, windows, ios and android, and
`FLIGHTREC_SECTIONS_LINUX` in tools/lib/flightrec.sh for the container.
tools/check-flightrec.py holds the two together and holds every declared
section to a branch of its lane's own collect.

| lane | sections |
|------|----------|
| mac | leg-log, verb-trace, shot, desktop-shot, windows, windowserver, sampler, sample, unified-log, power-history |
| windows | leg-log, verb-trace, shot, desktop-shot, desktop, foreground, foreground-text |
| ios | leg-log, verb-trace, shot, panic, app-log, devices |
| android | leg-log, verb-trace, shot, logcat, devices, system-events, anr-history, host-timeline |
| linux | leg-log, verb-trace, shot, desktop, xvfb |

Mac's `power-history` keeps the newest 200 sleep, wake and display events from
pmset, with their original timestamps. It is host history, not attribution to
this leg. Compare it with the step clock when the sampler and watchdog disagree.

Android's `system-events` keeps focus transfers, ANR notices and clipboard
denials from the full saved logcat, not just its final 400 lines. `anr-history`
reads Android's DropBox on the failure path and keeps this package's reports.
It is history, not current-leg attribution: match each report's PID and
Timestamp against the step clock and system events. Empty history, failed
reads and an unrecognized output format have different measured sentences.

Android's `host-timeline` is the HOST once a second through a quiet-row or
capture leg (lane_health.HostTimeline): each process's own CPU across the
tick, the emulators named by serial, and the pager's moves. Every such leg's
log carries its busiest tick, and a capture leg's audio HAL line names the
tick at its first failed read.

- `shot` is the GUEST'S OWN window where a platform can address one (the
  mac by window id, windows by PrintWindow on the WinUI class) and the
  whole screen where it cannot (the phones, the container's headless
  session). `desktop-shot` is the second picture the two desktops take
  when the foreground at failure was NOT the guest's window — on windows
  that is the toast case, and it is the picture docs/traps.md prescribed
  and only a hand tool used to take.
- WHAT A PICTURE IS OF IS WRITTEN DOWN, in `<section>.when` or in the
  skip's sentence, and MEASURED rather than assumed: android reads
  `pidof` before the shot, windows reads the foreground's class, the mac
  names the window id and the second it was taken. An assertion failure
  ends with the guest LEAVING (a verdict is published and the process
  goes within the grace), so a fail-time picture on every lane is of the
  screen a moment after the app left — the launcher on android, the home
  screen on iOS, an empty root on linux. The picture IS the app in the
  case nothing else answers, a HANG: the mac's per-leg sampler
  photographs the live window at `KAYA_FLIGHTREC_SAMPLE_AT` (100s,
  before the 120s kill) and the windows collect runs from deploy-win's
  timeout path while the guest is still alive.
- A SECTION IS NEVER SILENTLY ABSENT. `finish()` marks any section the
  collect never reached, and `skip()` is the one writer of a `.skip`
  file: a caller that names no reason gets a sentence saying so, because
  an empty marker is a diagnostic that cannot discriminate.
- `verb-trace` is the harness's own ring (crates/kaya/src/vtrace.rs and
  its two interpreter copies), written on a FAILED verdict and by the
  step watchdog and on no other path — so a leg that was killed, wedged
  or crashed before publishing leaves none, and the skip says that.

## Layout forensics (when a share assertion fails)

A failing `expect_shares` prints the shares it computed, which cannot
tell you whether the LAYOUT is wrong or the MEASUREMENT is (both have
happened; the second more often — see the layout-rect trap and the
axis-hardwired misreads in docs/traps.md). Get ground truth before
touching layout code:

- **Any platform with stills**: measure the recording still against the
  arithmetic — a pixel run at exactly `share × extent + gap` proves the
  tracks; the drawn control hugging inside its track is normal.
- **Android, live bounds**: uiautomator before the selftest exits —
  ```
  S=emulator-5554   # adb -s: the pool runs KAYA_ANDROID_EMUS (default 4) emulators
  # KAYA_SELFTEST_SCRIPT is REQUIRED, not optional: with KAYA_SELFTEST
  # set and no script the interpreter logs FAILED and calls
  # finishAndRemoveTask, so the app is gone before the dump. (This is
  # run-emulator's scene_script: comments stripped, newlines folded to
  # `;`, since intent extras cannot carry a newline.)
  SCRIPT=$(grep -v '^#' tools/scenes/grow.steps | tr '\n' ';')
  adb -s $S shell am force-stop dev.kaya.rusthost
  adb -s $S shell "am start -n dev.kaya.rusthost/.MainActivity \
      --es KAYA_SELFTEST grow --es KAYA_SELFTEST_SCRIPT \"'$SCRIPT'\" \
      && sleep 0.3 && uiautomator dump /sdcard/kaya-dump.xml"
  adb -s $S pull /sdcard/kaya-dump.xml
  ```
  The one-shell `&&` chain matters: the selftest exits the app within
  a couple of seconds of launch — tighter still since bounded-retry
  expects replaced the settle floors — and a host-side round trip
  plus a ~1.5s dump loses the race. Node bounds
  in the XML are the allocated tracks. `text=` precedes `class=` in
  the dump's attribute order.
- **iOS/macOS**: the pixel measurement above, or expect_shares against
  a throwaway env script — every backend reads KAYA_SELFTEST_SCRIPT
  when it is set, so no rebuild is involved on any of them).

## The fast inner loop (KAYA_FAST=1)

    KAYA_FAST=1 tools/gates.py             # the gate sweep alone, cached
    tools/gates.py                         # the gate sweep alone, always
    KAYA_FAST=1 tools/validate-mac.py      # gates + every leg, cached gates
    tools/validate-mac.py                  # everything, always — the ladder's rung 3

`tools/gates.py` is the sweep: it builds what the gates read and then
runs every one of them, refusing a verdict unless the number that ran
equals the number it declared. validate-mac calls it and holds no gate
list of its own.

Most of those gates are keyed on a declared input set — which ones is
the `keyed` field in tools/gates.py's list, and the sets themselves are
tools/build-id.py's GATES table. (No count here on purpose: this
paragraph said "sixteen" for long enough to be wrong by three, which is
the same drift tools/check-gates.py now refuses between the sweep and
CLAUDE.md.) Under KAYA_FAST=1 a gate whose inputs are unchanged since it
last PASSED prints `CACHED (<key>)` and is skipped. Measured on a warm
tree, 2026-08-20 at 41 gates: 148s cold, 23s warm with 28 gates keyed —
the artifact gates joined the keyed set the same day, on sources plus
the artifact's EMBEDDED build-id (build-id.py's ARTIFACT_GATES), and
gen-guests' restore now hands byte-identical files their old mtimes
back so a sweep no longer relinks libkaya for nothing.

A FULL sweep RECORDS its passes too (never consults — the matrix's
answer still comes from the gates alone), so the first KAYA_FAST run
after any full sweep is already warm. Before 2026-08-20 only fast runs
recorded, and a day of full sweeps warmed nothing.

What the keys actually buy is not the all-cached case — it is that
different work re-runs different gates. Measured 2026-07-28, when 16
gates were keyed; read the ratios, not the denominator:

| edit | gates that re-run |
|---|---|
| a Kotlin file | 6 of 16 (not the cross-compile, not either typechecker) |
| a Rust backend file | 8 of 16 (not the gradle gates, not swift-typecheck) |
| a Python binding file | 5 of 16 |

`swift-typecheck` surviving a `gtk.rs` edit is the point: it is keyed on
`crates/kaya/include/` — the INTERFACE — not on `crates/`. That is sound
only because the header is a checked-in artifact whose freshness is
itself gated by `gen-header`, which IS keyed on all of crates/. Key a
downstream gate on an interface, and something must be guarding that
interface; here it is.

THE ARTIFACT-READING GATES ARE KEYED ON THE ARTIFACT TOO: check-abort,
check-wheel, check-empty-child, check-pane-ladder and check-table-tier
mix the built file's embedded build id into their source key, so an
unchanged source tree beside a different target/ cannot reuse the old
answer. check-build-id alone must never be keyed: caching the staleness
gate is the defect it exists to find. Other gates are unkeyed for their
own reasons — check-case's inputs are every tracked path, check-keyed is
the cache's own gate — and each states that reason beside itself in
tools/gates.py's list, where check-keyed also insists it be non-empty.

Adding a gate to the cache means adding its input set to GATES. Name
DIRECTORIES, not files. The asymmetry is the whole safety argument:
naming too much costs a re-run nobody notices, naming too little hands
back a PASS about code that changed.

## "Is this artifact built from my tree?" (tools/build-id.py)

libkaya carries a marker naming the sources it was compiled from — a
hash over crates/, Cargo.toml and Cargo.lock, baked in by build.rs and
readable straight out of the file.

    tools/build-id.py core                      # what this tree hashes to
    tools/build-id.py --verify target/debug/libkaya.dylib

A STALE verdict names both ids and means the build that should have
refreshed that file did not run, or failed with its exit status masked.
Every lane verifies what it runs or ships (android verifies the COPY in
jniLibs, so the copy is covered too; deploy-win verifies before the scp,
because a stale dll that reaches the VM is stale on a machine where
nothing local can see it). Reach for it by hand the moment a result
disagrees with the code in front of you — that is cheaper than the
alternative, which historically was half a day.

THREE COMPONENTS carry a marker, each keyed on its own sources plus the
interface it compiles against:

    tools/build-id.py core                       # libkaya
    tools/build-id.py swiftui                    # swift/ + kaya.h
    tools/build-id.py compose                    # android/kaya/src + bindings/java
    tools/build-id.py --verify --component swiftui target/swiftui/libkaya_swiftui.dylib
    tools/build-id.py --verify --component compose  …/rusthost-debug.apk

`--component` defaults to `core`. The prefix is the same for all three
on purpose: a file carrying the WRONG component's marker then reads as
the mismatch it is, rather than as "no build id". An apk is a zip, so
the verifier reads its dex members — the string is not visible in the
raw file, and which classes*.dex it lands in is not stable.

The one thing it does NOT tell you: it fingerprints INPUTS, so a
matching id does not promise two byte-identical binaries.

## Multi-agent work

The breadth phases (same change across 9 bindings, or across the 4
backends' 5 platform lanes) parallelize well: give each agent a disjoint file tree, the green
reference implementation to study, exact verification commands with
expected verbatim output, and the constraint list of files it must not
touch. The gate layer catches what an agent misses — that is what it is
for. After parallel work lands, one consolidation pass re-runs all
gates against the final tree (each agent verified against a moving one).

## Exclusive legs: one input-driving leg on the host at a time

The legs that drive a platform's own input, dialog, drag or clipboard
machinery from outside the process (an emulator drag, the iOS save sheet,
kaya's own x11 drag in the witness legs, a wayland paste) fail only under a
matrix and pass alone. tools/lib/exclusive.py is the matrix-wide token they run
under: one `mkdir` lock in `$XDG_STATE_HOME/kaya/exclusive`, which the linux
container already sees at `/flightrec-state/kaya/exclusive`.

- Every runner asks the token at its one leg funnel (`exclusive.wait(<lane>,
  name)`) before starting ANY leg: while another lane holds it, the lane
  starts nothing and its legs in flight finish.
- Each lane's `EXCLUSIVE` set (tools/lib/lanes/*.py; `KAYA_EXCLUSIVE_LEGS` in
  tools/linux/run-suites.sh) names the legs it runs holding the token: the
  pool is emptied first, the leg runs inline, the token is released.
- Every wait and hold prints (`exclusive: ios waits to admit save-swift —
  lane=android leg=dnd-go … holds`, `exclusive: android holds for dnd-go`,
  `exclusive: android released after dnd-go (48.2s held)`), and each lane ends
  with `exclusive: <lane> held N legs for Xs; waited M times for Ys`, so the
  wall cost of quiet stands beside the lane's duration.
- A lock older than 300s is broken with a sentence (a dead lane, not a slow
  leg); a wait longer than 360s proceeds with a sentence. Exclusion never costs
  a lane a leg.
- To add a leg: put its lane-spelled name in the lane's `EXCLUSIVE` set with
  the sighting that earned it. tools/check-exclusive.py holds every name to a
  leg the lane runs, every funnel to the wait and the hold, and the python
  and shell spellings to one set of sentences.
- A lane run by hand takes the token too, in the state home's directory;
  alone on the host it never waits.
- THE FLAGS FILTER, AND NO FLAG SKIPS NOTHING (the maintainer, 2026-09-06):
  `tools/validate-all.py` runs everything; `--exclusive` runs only the
  exclusive legs on every lane, nothing else on the host, and skips the
  sweep, and does not launch a lane whose EXCLUSIVE set is empty (the mac
  lane spent 481s of setup to run zero legs before that rule); `--no-exclusive`
  runs everything but them, the everyday matrix while iterating. A commit
  wants both halves green on the same tree, or the plain run. The choice
  rides to the lanes as KAYA_EXCLUSIVE=only|skip. MEASURED 2026-09-07 on
  one tree: the plain run 1003s (matrix #27, 1,735 legs), `--no-exclusive`
  649s (matrix #28, 1,712 legs; mac 454, linux 445, windows 644, ios 521,
  android 313, the sweep 266 after android), `--exclusive` 461s (25 legs,
  the mac lane not launched). The 350s between the plain run and the
  everyday one is the exclusive legs' serialization: every lane's queue
  stalls at its funnel while another lane holds the token, so a plain run
  spends roughly that long running one leg on the whole host
  (docs/deferred.md, the serialized-holds entry). The windows lane is the
  everyday wall, starved on the VM: halving the mac and linux pools bought
  nothing (654s, linux became the wall), the windows pool at four instead
  of six read 589s where six read 644s with every other lane unchanged
  (matrix #30, 594s of wall), and the matrix sets KAYA_WIN_JOBS=4 since.
- ONE FILTER ON THE MATRIX (the maintainer, 2026-09-24, after two locale
  races took two full matrices to find): `tools/validate-all.py --only
  <prefix,...>` runs the legs whose names start with a prefix, on every
  lane, and nothing else — `--only clock24,tasksrtl` is those two families
  on all five lanes in a few minutes. It rides to the lanes as
  `KAYA_ONLY` (tools/lib/only.py; the shell runner spells the same loop),
  a lane whose roster has no matching leg is not launched, a lane that
  finds none at run time refuses with exit 3 and reads SKIP, the gate
  sweep is not run, and the verdict line says FILTERED and counts the
  legs — a filtered run is the debugging tool, and the record is still one
  plain run on the frozen tree. The same variable filters a lane by hand:
  `KAYA_ONLY=formatde-python tools/validate-linux.py`,
  `KAYA_ONLY=formatde tools/android/run-emulator.py`, and the iOS, mac and
  windows runners alike.
- EXCLUSION CANNOT MAKE A MATRIX FASTER, and the maintainer expected it might
  (2026-09-06): it trades parallelism for isolation. The wall is the
  slowest lane, and no lane is shortened by another holding still; the
  holds cost the lanes that wait (matrix #22: the mac lane waited eight
  times for 226s while android's drags held, the iOS lane emptied its pool
  for its four exclusive legs) and those lanes' ceilings were moved for
  it. The first matrix under the token ran 1026s against 958s the run
  before, the difference the sweep's own growth and the host's load, not
  the token. What does shorten the wall is leaving the exclusive legs out
  (`--no-exclusive`) or, if the wall ever matters more than the isolation,
  a smaller EXCLUSIVE set — never a shorter wait.

## Roadmap

The roadmap page is generated: `tools/roadmap.py` renders
target/roadmap/index.html (built) from docs/roadmap/*.toml.
docs/roadmap/editorial.toml holds the judgment (the menu and its order, the
demo apps, the archetypes' blockers, the cost calibration, the method text,
the review links); docs/roadmap/features.toml holds the research data (each
feature's need, parity, cost, lanes and card text). The changes since the
last read, the open ledger, the latest matrix wall, the scores and the tiers
are derived on every run. The script refuses when the data names a plan,
scene, review file, commit or feature slug that does not exist, and prints a
staleness list; `tools/roadmap.py --self-test` watches every refusal fire.

A refresh: edit the toml if a judgment changed (and move editorial.toml's
`base` to the HEAD of the read being published), run
`tools/roadmap.py --diff`, read the diff, then publish
target/roadmap/index.html (built) to the existing artifact,
https://claude.ai/code/artifact/Lg1PBcYNgpdpnWWwpfX92K.
