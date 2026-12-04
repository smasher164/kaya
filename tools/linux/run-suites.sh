#!/usr/bin/env bash
# Runs INSIDE the linux container (tools/validate-linux.py builds the
# image and runs this), under both display protocols. The repo is
# mounted at /work; Linux artifacts go to target-linux so they never
# collide with the host's target directory.
set -uo pipefail

if [ ! -d /work ]; then
    echo "$0: this runs INSIDE the linux container, where the repo is" \
        "mounted at /work. From the host use: nix develop -c" \
        "tools/validate-linux.py (it builds the image and runs this)." >&2
    exit 1
fi
cd /work || exit 1
# The container's own memory account, written for lane_health at any exit
# (tools/validate-linux.py mounts /lane-readings; docs/traps.md, the host
# out of memory under a matrix).
container_memory_record() {
    [ -d /lane-readings ] || return 0
    local k v oom=unread
    while read -r k v; do
        if [ "$k" = oom_kill ]; then oom="$v"; fi
    done </sys/fs/cgroup/memory.events
    {
        echo "peak=$(cat /sys/fs/cgroup/memory.peak 2>&1)"
        echo "current=$(cat /sys/fs/cgroup/memory.current 2>&1)"
        echo "max=$(cat /sys/fs/cgroup/memory.max 2>&1)"
        echo "oom_kill=$oom"
    } >/lane-readings/memory.txt
}
trap container_memory_record EXIT
export CARGO_TARGET_DIR=/work/target-linux
# THE TARGET IS A DOCKER VOLUME, NOT THE BIND MOUNT: written through /work it
# lands in the host's tree and feeds fseventsd (docs/traps.md, the host out of
# memory under a matrix). check-gates holds the mount in validate-linux.
if ! mountpoint -q "$CARGO_TARGET_DIR" \
        || [ "$(stat -f -c %T "$CARGO_TARGET_DIR")" = "$(stat -f -c %T /work)" ]; then
    echo "run-suites: $CARGO_TARGET_DIR is not a volume of its own (filesystem" \
        "$(stat -f -c %T "$CARGO_TARGET_DIR"), the bind mount's is $(stat -f -c %T /work)), so every" \
        "build output is written into the host's tree; tools/validate-linux.py mounts" \
        "the kaya-linux-target volume there (tools/lib/lanes/linux.py's target_mounts)" >&2
    exit 1
fi
# The image carries no crates: unmounted, every core build fetches the index and
# every dependency again (docs/traps.md, the linux lane's core build downloaded
# its dependencies every run).
if ! mountpoint -q /root/.cargo/registry; then
    echo "run-suites: /root/.cargo/registry is not a mount, so this run's core build" \
        "would download the crates.io index and every dependency (64 s against 1.5 s" \
        "measured); tools/validate-linux.py mounts target-linux/cargo-registry there" >&2
    exit 1
fi
# harness-extract.sh refuses to run outside the dev shell and the
# container is not one; without the fingerprint every leg passes and
# produces no stills at all.
KAYA_DEV_SHELL="$(cat flake.nix flake.lock | shasum -a 256 | cut -c1-12)"
export KAYA_DEV_SHELL
export PYTHONPATH=/work/bindings/python
# guests/js/node_modules/kaya-gui is a relative symlink to bindings/js
# (docs/js-plan.md §1); the mount usually carries it from the host's
# js-typecheck run, and a fresh clone gets it here.
(cd guests/js && npm install --offline --no-audit --no-fund --no-package-lock --silent)
# Dune resolves external libraries through OCAMLPATH, which only opam
# env provides; the image's bare PATH export is enough for ocamlfind
# but not for dune.
eval "$(opam env 2>/dev/null)" || true

# --lib builds the cdylib (libkaya.so) the foreign suites load;
# --example alone would build only the rlib it depends on.
SCENES="background stall milestone2 entry search gallery todos reorder feed grow layout align window panels confirm nav split panes table scroll progress select radio grid textarea sections menus rowmenu hiderows commands a11y a11yrows filedialog clipboard undo dirty ranges save styling typeface toolbar identity assets adaptive pickers sliders sheet doctabs submit scrollto fullscreen numberfield timecode colorpicker range media capture secure autofill reveal segmented expander toast safearea netimage netimage_http grounds shapes cards tracks dock codesurface fontpick farend layers restore restoredocs references"
# Scenes this lane declares off rather than wires (tools/check-steps.py
# reads this line): the phone keyboard scripts, since a desktop has no
# software keyboard (docs/safe-area-plan.md A13); windowmem, since libadwaita's
# split views have no divider a user can drag (docs/tasks-s4-plan.md P8).
# saferestore: a rename cannot leave a backup, so there is no second act
# to run (docs/rich-document-plan.md §4.1). auxquit: AppKit's window
# restoration is the Mac's alone (docs/traps.md, SwiftUI reopens an aux window after a quit).
OFF_SCENES="chatkeyboard taskskeyboard autofillkeyboard chatkeyboardland editorkeyboard windowmem saferestore auxquit"
# Depth-slice scenes, rust only. `windowed` and `canvas` are rust BY
# DESIGN rather than by depth — the compiled conformance scenes every
# lane runs (docs/virtualization-plan.md §6.3, docs/canvas-plan.md
# §3.2); `sizepolicy` waits on the other bindings' `fixed`/`on_draw`/
# `on_tick` spelling (docs/deferred.md's size-policy entry); `dnd` waits
# on the bindings sweep (docs/dnd-plan.md §4, §5 step 6); `sliders` waits
# on the eight other bindings' `step`/`tick_spacing`/`on_commit` spelling
# (docs/slider-plan.md §4, docs/deferred.md's sliders entry); `notify`
# waits on the bindings sweep too (docs/tasks-s3-plan.md §6 step 3);
# `richtext`, `ownundo` and `richlabel` wait on the eight other bindings'
# Document/Edit/Format spelling (docs/rich-text-plan.md §4 step 3, §14, §15).
DEPTH_SCENES="windowed canvas sizepolicy dnd tooltips tasks notify richtext richdoc ownundo richlabel notes richrows format flexshrink listrow stampbefore mountfocus tints icons badge emoji layersvideo cut"
BUILD_EXAMPLES=()
for s in $SCENES $DEPTH_SCENES; do BUILD_EXAMPLES+=(--example "$s"); done

KAYA_T0=$SECONDS
timing() {
    echo "TIMING $1 $((SECONDS - KAYA_T0))s"
    KAYA_T0=$SECONDS
}

# The guest builds pool: dotnet and javac never link libkaya, so they
# start BEFORE the cargo build; everything that links (dune, cabal, go's
# cgo, the C floor) pools after it.
BUILDS_DIR="$(mktemp -d)"
build_names=()
build_pids=()
run_build() {
    local name="$1"
    shift
    ("$@") >"$BUILDS_DIR/$name.log" 2>&1 &
    build_pids+=($!)
    build_names+=("$name")
}
drain_builds() {
    local i=0 pid failed=0
    for pid in "${build_pids[@]}"; do
        if ! wait "$pid"; then
            echo "guest build FAILED: ${build_names[$i]}" >&2
            cat "$BUILDS_DIR/${build_names[$i]}.log" >&2
            failed=1
        fi
        i=$((i + 1))
    done
    build_pids=()
    build_names=()
    [ "$failed" = 0 ] || status=1
}

build_csharp() { dotnet build --nologo -v q /tmp/cs/kaya-guests.csproj >/dev/null; }
build_java() {
    mkdir -p /tmp/java-guests
    javac --release 21 -encoding UTF-8 -d /tmp/java-guests \
        bindings/java-desktop/dev/kaya/KayaRing.java \
        bindings/java/dev/kaya/*.java \
        guests/java/dev/kaya/guests/*.java
}
    # dotnet writes obj/bin next to the csproj; build in a scratch copy so
    # the host's in-tree dotnet artifacts (different RID) are untouched.
    # Copied BEFORE the early build starts — the pooled build races it.
mkdir -p /tmp/cs
cp guests/csharp/*.cs guests/csharp/kaya-guests.csproj bindings/csharp/*.cs /tmp/cs/
run_build csharp build_csharp
run_build java build_java

# LINKED BY rust-lld, through the gcc-ld shim rustup ships beside rustc
# (docs/traps.md, "The linux lane linked its examples with BFD ld").
kaya_host_line="$(rustc -vV | grep '^host: ')"
kaya_host="${kaya_host_line#host: }"
kaya_gcc_ld="$(rustc --print sysroot)/lib/rustlib/$kaya_host/bin/gcc-ld"
if [ ! -x "$kaya_gcc_ld/ld.lld" ]; then
    echo "run-suites: no ld.lld under $kaya_gcc_ld; the toolchain in tools/linux/Dockerfile no longer ships rust-lld" >&2
    exit 1
fi
printf '#!/bin/sh\nexec cc -B%s -fuse-ld=lld "$@"\n' "$kaya_gcc_ld" >/tmp/cc-lld
chmod +x /tmp/cc-lld
kaya_linker_var="CARGO_TARGET_$(printf '%s' "$kaya_host" | tr 'a-z-' 'A-Z_')_LINKER"
export "$kaya_linker_var=/tmp/cc-lld"
lld_linked() { # <elf>
    readelf -p .comment "$1" 2>/dev/null | grep -q 'Linker: LLD'
}
lld_selftest() {
    printf 'int main(void) { return 0; }\n' >/tmp/lld-probe.c
    cc -fuse-ld=bfd -o /tmp/lld-probe-bfd /tmp/lld-probe.c || return 1
    /tmp/cc-lld -o /tmp/lld-probe-lld /tmp/lld-probe.c || return 1
    if lld_linked /tmp/lld-probe-bfd; then
        echo "run-suites: SELF-TEST FAIL — the linker census read a BFD-linked probe as rust-lld's" >&2
        return 1
    fi
    if ! lld_linked /tmp/lld-probe-lld; then
        echo "run-suites: SELF-TEST FAIL — the linker census refused a probe /tmp/cc-lld linked" >&2
        return 1
    fi
    echo "run-suites: the linker census refuses a BFD-linked probe and takes an lld-linked one"
}
lld_selftest || exit 1
# Debuginfo off, AND the link parallelism bounded (docs/traps.md:
# "Container linker OOM scales with the example count").
CARGO_PROFILE_DEV_DEBUG=0 tools/lib/content_fresh.py --profile "$CARGO_TARGET_DIR/debug" -- \
    cargo build -j8 --locked --features harness --lib "${BUILD_EXAMPLES[@]}" || exit 1
tools/build-id.py --verify "$CARGO_TARGET_DIR/debug/libkaya.so" || exit 1
for kaya_linked in "$CARGO_TARGET_DIR/debug/libkaya.so" "$CARGO_TARGET_DIR/debug/examples/milestone2"; do
    if ! lld_linked "$kaya_linked"; then
        echo "run-suites: $kaya_linked was not linked by rust-lld (its .comment names no 'Linker: LLD');" \
            "BFD ld takes the core build from about 35 s to about 130 s on a quiet host (docs/traps.md," \
            "\"The linux lane linked its examples with BFD ld\")" >&2
        exit 1
    fi
done
timing core-build

# The repo is mounted at /work, not at the compile-time default.
export KAYA_SCENES_DIR=/work/tools/scenes
# THE `drag` VERB'S HANDS (docs/dnd-plan.md D10): the same gesture and the
# same window-origin read the pointer proof below runs. The verb refuses by
# name when this is unset, because a drag that silently does not happen
# reads exactly like a refused drop.
export KAYA_DRAG_DRIVER=/work/tools/linux/dragdrive.py
# The music app's own declaration (docs/media-player-plan.md M22 (6)), named
# by tools/lib/packaging/identity.py's per-app table.
MUSIC_IDENTITY="$(python3 -c 'import sys; sys.path.insert(0, "tools/lib"); from packaging import identity; print(identity.env_for("music")[identity.IDENTITY_VAR])')"
if [ -z "$MUSIC_IDENTITY" ]; then
    echo "run-suites: tools/lib/packaging/identity.py named no declaration for the music app" >&2
    exit 1
fi

LIB="$CARGO_TARGET_DIR/debug/libkaya.so"
status=0

# THE ACCESSIBILITY BUS IS PER-LEG, NOT LANE-WIDE: exported lane-wide it
# timed out 11 legs at 180s (python/go/csharp/ocaml; rust and c survived)
# — measured 2026-07-25, and docs/traps.md ("On linux, GTK and the
# harness find the session bus by DIFFERENT means") delegates the four
# languages to this line. The a11y legs below launch the bus INSIDE each
# leg through tools/linux/a11y-leg.sh, which tears it down with the leg.

# HEADLESS SWAY, not Weston, and FLOATING IS NOT OPTIONAL: docs/traps.md,
# "Headless Weston has no seat, so it has no clipboard"
# (docs/clipboard-plan.md §0e).
#
# THE RULE IS `app_id=".*"` BECAUSE THE CLASS HAS TWO SOURCES, and this
# block is where docs/deferred.md's identity entry keeps the measurement.
# MEASURED 2026-08-18 in this image, same binary and same protocol,
# differing only in whether a session bus was running:
#
#   x11, every leg           WM_CLASS = the launcher binary's name
#   wayland, no session bus  app_id   = the launcher binary's name
#   wayland, a11y-leg.sh     app_id   = the manifest's `id`
#                                     (guests/assets/identity.toml,
#                                      docs/tasks-s3-plan.md N4;
#                                      "dev.kaya.Milestone2" until
#                                      2026-09-07)
#
# because on Wayland a GtkApplication window's `app_id` comes from the
# GApplication ID, and that startup path runs only over a session bus,
# which `a11y-leg.sh` launches. AUXILIARY windows are plain
# `gtk4::Window`s and carry the program name on both arms. So a rule
# naming any one id would match a fraction of this lane's legs.
export XDG_RUNTIME_DIR=/tmp/xdg
mkdir -p "$XDG_RUNTIME_DIR" && chmod 700 "$XDG_RUNTIME_DIR"
cat >/tmp/sway.conf <<'SWAY'
for_window [app_id=".*"] floating enable
output * resolution 1600x1000
SWAY
# 1600x1000 ON BOTH PROTOCOLS (the Xvfb screen below matches) and THE
# TEXT SCALE PINNED at 1.0: a stage narrower than a scene's resize, or a
# scaled sp unit, moves a breakpoint and the leg reads as a backend bug.
# check-steps' linux_stage_lint holds both (docs/multicolumn-plan.md D4).
unset GDK_DPI_SCALE GDK_SCALE

# Legs run in a background pool (KAYA_JOBS wide, KAYA_JOBS=1 for serial):
# every leg claims a SESSION of its own from a booted-once pool — an
# Xvfb on x11, a headless sway on wayland.
JOBS="${KAYA_JOBS:-8}"

# THE WAYLAND SESSION POOL, one headless sway per pool slot: one window
# per seat and one clipboard per leg, which is what lets the clipboard,
# undo, ranges and editor legs pool and what a real pointer needs
# (docs/clipboard-plan.md §5b "researched escapes", docs/dnd-plan.md §2).
#
# A slot's runtime dir IS its record — socket name, IPC socket, pid —
# because run_one reads them from the pool's subshells. THE SEAT STAYS
# DEVICELESS: nothing holds a keyboard or a pointer on it, and each
# injection (wtype's F24 tap, the `type` verb, tools/linux/wlpointer)
# adds a transient device for exactly the events it delivers.
wayland_session_boot() { # slot
    local dir="/tmp/xdg-wl-$1" old waited=0 candidate socket="" ipc=""
    # A reboot waits the old compositor out first: its exit unlinks its
    # sockets BY NAME, and a fresh sway in the same dir picks the same
    # name.
    old="$(cat "$dir/sway.pid" 2>/dev/null)"
    if [ -n "$old" ]; then
        kill "$old" 2>/dev/null
        while kill -0 "$old" 2>/dev/null && [ "$waited" -lt 60 ]; do
            waited=$((waited + 1))
            sleep 0.05
        done
    fi
    rm -rf "$dir"
    mkdir -p "$dir" && chmod 700 "$dir"
    XDG_RUNTIME_DIR="$dir" WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 \
        sway -c /tmp/sway.conf &>"/tmp/sway-$1.log" &
    echo $! >"$dir/sway.pid"
    # NOT a job (x11_display_boot's reason, below).
    disown
    # The socket name is sway's to choose, so it is discovered after
    # start; -S and not -e, since the lock file beside each socket
    # matches the same glob. The IPC socket sits beside the wayland one
    # as sway-ipc.<uid>.<pid>.sock and is reached through SWAYSOCK,
    # which only sway's own children inherit.
    waited=0
    while [ -z "$socket" ] || [ -z "$ipc" ]; do
        for candidate in "$dir"/wayland-[0-9]; do
            [ -S "$candidate" ] && socket="$(basename "$candidate")"
        done
        for candidate in "$dir"/sway-ipc.*.sock; do
            [ -S "$candidate" ] && ipc="$candidate"
        done
        if [ -n "$socket" ] && [ -n "$ipc" ]; then
            break
        fi
        waited=$((waited + 1))
        if [ "$waited" -gt 160 ]; then
            echo "run-suites: sway (wayland slot $1) never created its sockets" >&2
            tail -5 "/tmp/sway-$1.log" >&2
            return 1
        fi
        sleep 0.05
    done
    echo "$socket" >"$dir/socket"
    echo "$ipc" >"$dir/ipc"
}
WAYLAND_POOL=()
for kaya_slot in $(seq 0 $((JOBS - 1))); do
    wayland_session_boot "$kaya_slot" || exit 1
    WAYLAND_POOL+=("$kaya_slot")
done

# THE SEAT IS THE REQUIREMENT, not the compositor's name: a compositor
# without one has no clipboard at all and nothing else here would notice.
if ! SWAYSOCK="$(cat /tmp/xdg-wl-0/ipc)" swaymsg -t get_seats 2>/dev/null | grep -q '"name"'; then
    echo "run-suites: the wayland compositor advertises NO SEAT." >&2
    echo "  A data device is obtained from a seat, so this session has no" >&2
    echo "  clipboard for any client, including kaya's own apps. Headless" >&2
    echo "  Weston is the known example; use a wlroots compositor" >&2
    echo "  (docs/clipboard-plan.md, docs/traps.md)." >&2
    exit 1
fi

# docs/traps.md, "The Linux font fixture has two settings routes".
if ! GTK_A11Y=none GDK_BACKEND=x11 timeout 15 \
    xvfb-run -a -s "-screen 0 1600x1000x24" \
    python3 /work/tools/linux/font-preflight.py; then
    exit 1
fi
if ! GTK_A11Y=none GDK_BACKEND=wayland XDG_RUNTIME_DIR=/tmp/xdg-wl-0 \
    WAYLAND_DISPLAY="$(cat /tmp/xdg-wl-0/socket)" \
    timeout 15 python3 /work/tools/linux/font-preflight.py; then
    exit 1
fi
LEGS_DIR="$(mktemp -d)"
# The clock24 leg's config home is a COPY of the checked-in keyfile under
# the leg's scratch, never the tree: kaya's preference store lives under
# XDG_CONFIG_HOME too, and the leg's own writes landed in tools/linux/clock24
# and were committed once (2026-09-24; check-shell holds the rule).
clock24_config_home() {
    local home="$LEGS_DIR/clock24-$1.config"
    mkdir -p "$home/glib-2.0/settings"
    cp /work/tools/linux/clock24/glib-2.0/settings/keyfile "$home/glib-2.0/settings/keyfile"
    echo "$home"
}
leg_names=()
leg_pids=()

# The flight recorder (tools/lib/flightrec.sh holds the rules).
# /work IS the root here: this runner runs INSIDE the container and has
# no $ROOT (it `cd /work` at the top, under `set -u`).
FLIGHTREC_ROOT=/work
export FLIGHTREC_ROOT
FLIGHTREC_SCRATCH="$(mktemp -d)"
# shellcheck source=tools/lib/flightrec.sh
source /work/tools/lib/flightrec.sh
flightrec_start linux
# shellcheck source=tools/linux/exclusive.sh
source /work/tools/linux/exclusive.sh
kaya_exclusive_selftest linux
# The plain door's own refusals, watched firing before any leg uses them
# (docs/tasks-s4-plan.md P5): the sentences a taskspersist leg dies with
# are the ones the next reader chases.
python3 /work/tools/linux/persist-leg.py --self-test || exit 1
# THE LINK DOOR'S REFUSALS, and the STAGING refusals no leg can see
# (docs/app-links-plan.md §4): an entry claiming a scheme with no `%u`,
# an activatable entry with no service file, and a service file carrying
# `--gapplication-service` all pass every warm assertion on this lane.
python3 /work/tools/linux/link-leg.py --self-test || exit 1
# The door record both legs print, read back off three real doors
# (docs/traps.md, the plain door's lost Activate).
python3 /work/tools/linux/door_record.py --self-test || exit 1
# THE CAPTURE LEG'S REGIME AND ITS STOP (docs/capture-plan.md §7): a portal
# leg that quietly took the direct route measures the wrong half of §9
# ruling 5 and stays green.
python3 /work/tools/linux/capture-leg.py --self-test || exit 1
# A LEG THAT OUTLIVES ITS CEILING PRINTS ITS STACKS, AND THE BUNDLE NAMES
# THEIR STATIC FRAMES (docs/traps.md, the toast leg that never started and
# the capture that wedged on a freed monitor).
python3 /work/tools/linux/leg-ceiling.py --self-test || exit 1
python3 /work/tools/linux/stack-names.py --self-test || exit 1

# A LEG WHOSE GTK PRINTED `natural size must be >= min size` IS RED: the
# layout GTK clamps to is not the one kaya asked for, and the legs stayed
# green through twenty of them on the tasks scene (docs/traps.md, the
# height-for-width entry). Read off the leg's own log, after its verdict.
gtk_layout_clean() { # leg-log
    local kaya_hits
    kaya_hits="$(grep -c 'natural size must be >= min size' "$1" || true)"
    if [ "${kaya_hits:-0}" != "0" ]; then
        echo "kaya: GTK reported a widget whose natural size fell below its minimum" \
            "($kaya_hits line(s) above) — a layout GTK clamps to is not the one" \
            "kaya asked for; the flex boxes are height-for-width since 2026-09-11" \
            "and this is the wall (docs/traps.md)"
        return 1
    fi
    return 0
}
gtk_layout_clean_selftest() {
    local kaya_f
    kaya_f="$(mktemp)"
    printf 'noise\n(tasks:1): Gtk-WARNING **: 00:00:00.000: GtkBox 0x1 (box) reported min width 2 and natural width 1 in measure() with for_size=1; natural size must be >= min size\n' >"$kaya_f"
    if gtk_layout_clean "$kaya_f" >/dev/null; then
        echo "linux: SELF-TEST FAILED — the planted natural-size warning was not refused" >&2
        rm -f "$kaya_f"
        exit 1
    fi
    printf 'noise\n' >"$kaya_f"
    if ! gtk_layout_clean "$kaya_f" >/dev/null; then
        echo "linux: SELF-TEST FAILED — a clean leg log was refused" >&2
        rm -f "$kaya_f"
        exit 1
    fi
    rm -f "$kaya_f"
    echo "linux: the natural-size guard refused the planted warning and passed a clean log"
}
gtk_layout_clean_selftest
# THE LEGS THAT RUN AS THE ONLY INPUT-DRIVING LEG ON THE HOST (tools/lib/
# exclusive.py): kaya's own x11 drag in the witness legs, three sightings
# under a matrix (docs/deferred.md), and the wayland pastes.
KAYA_EXCLUSIVE_LEGS=" dndwitness-in-x11 dndwitness-out-x11 dndwitness-in-wayland dndwitness-out-wayland clipboard-python-wayland clipboard-js-wayland clipboard-rust-wayland "
# THE QUIET TAIL (tools/lib/lanes/linux.py's QUIET): validate-all runs this lane
# with KAYA_QUIET=skip and then once more with KAYA_QUIET=only.
case "${KAYA_QUIET:-}" in
    ""|skip|only) ;;
    *) echo "run-suites: KAYA_QUIET=$KAYA_QUIET is neither skip nor only" >&2; exit 1 ;;
esac
if ! KAYA_QUIET_SCENES=" $(python3 tools/linux/scene-mods.py --quiet) "; then
    echo "run-suites: the QUIET scenes could not be read (above)" >&2
    exit 1
fi
# A lane that dies mid-run is exactly when the journal matters, and this
# runner has no other EXIT trap to share.
trap 'flightrec_flush; focus_ring_stop; media_server_stop; rm -rf "$FLIGHTREC_SCRATCH"; container_memory_record' EXIT

# THE FOCUS RING (tools/linux/focus-ring.py; docs/deferred.md's wayland
# clipboard seed entry). One sampler for the lane, writing ONE ring per
# session, because a red leg's `desktop` section is the tree at COLLECT
# with the guest already gone. Started once the session pools are up
# (below), stopped by the trap above, and its absence printed.
FOCUS_RING_PID=""
focus_ring_start() {
    python3 /work/tools/linux/focus-ring.py --self-test || exit 1
    python3 /work/tools/linux/focus-ring.py sample "$FLIGHTREC_SCRATCH" \
        --seconds 7200 >"$FLIGHTREC_SCRATCH/focus-sampler.log" 2>&1 &
    FOCUS_RING_PID=$!
    disown
}
focus_ring_stop() {
    [ -n "$FOCUS_RING_PID" ] || return 0
    : >"$FLIGHTREC_SCRATCH/focus.stop" 2>/dev/null || true
    local kaya_waited=0
    while kill -0 "$FOCUS_RING_PID" 2>/dev/null && [ "$kaya_waited" -lt 60 ]; do
        kaya_waited=$((kaya_waited + 1))
        sleep 0.1
    done
    kill "$FOCUS_RING_PID" 2>/dev/null
    sleep 0.2
    if kill -0 "$FOCUS_RING_PID" 2>/dev/null; then
        kill -9 "$FOCUS_RING_PID" 2>/dev/null
        echo "focus-ring: the sampler (pid $FOCUS_RING_PID) had to be killed" >&2
    else
        echo "focus-ring: the sampler (pid $FOCUS_RING_PID) is stopped"
    fi
    FOCUS_RING_PID=""
}

# THE X11 DISPLAY POOL, one Xvfb per pool slot, booted once (2026-08-20:
# xvfb-run per leg re-paid ~half a second of server boot on every one of
# ~280 x11 legs). One leg per display at a time — the claim lock in
# run_one — so nothing in flight shares a screen, a pointer or an input
# focus. The a11y session stays per-leg. Pids live in FILES because
# run_one executes in the pool's subshells. Not booted under
# KAYA_RECORD: a film wants a display of its own, so recording keeps
# xvfb-run.
x11_display_boot() { # display-number
    # A REBOOT WAITS THE OLD SERVER OUT FIRST, wayland_session_boot's rule:
    # killed and replaced at once, the new Xvfb found the old one still
    # listening and exited, 2 of 20 in the image (docs/traps.md).
    local old waited=0
    old="$(cat "$LEGS_DIR/.x11-pid-$1" 2>/dev/null)"
    if [ -n "$old" ]; then
        kill "$old" 2>/dev/null
        while kill -0 "$old" 2>/dev/null && [ "$waited" -lt 60 ]; do
            waited=$((waited + 1))
            sleep 0.05
        done
        rm -f "/tmp/.X11-unix/X$1" "/tmp/.X$1-lock"
        waited=0
    fi
    Xvfb ":$1" -screen 0 1600x1000x24 &>"/tmp/xvfb-$1.log" &
    echo $! >"$LEGS_DIR/.x11-pid-$1"
    # NOT a job: run()'s throttle counts running jobs, and eight
    # forever-running servers in the job table deadlocked it on the
    # first leg (2026-08-20).
    disown
    local waited=0
    until [ -S "/tmp/.X11-unix/X$1" ]; do
        waited=$((waited + 1))
        if [ "$waited" -gt 100 ]; then
            echo "run-suites: Xvfb :$1 never made a socket" >&2
            tail -5 "/tmp/xvfb-$1.log" >&2
            return 1
        fi
        sleep 0.05
    done
}
X11_POOL=()
if [ -z "${KAYA_RECORD:-}" ]; then
    for kaya_d in $(seq 100 $((99 + JOBS))); do
        x11_display_boot "$kaya_d" || exit 1
        X11_POOL+=("$kaya_d")
    done
fi
focus_ring_start

# KAYA_ONLY is a comma-separated list of prefixes (tools/lib/only.py, the
# python lanes' reader; tools/check-gates.py holds the two equal):
# `KAYA_ONLY=menus-java` takes both protocols, `KAYA_ONLY=menus-java-wayland`
# takes one, `KAYA_ONLY=clock24,tasksrtl` takes both families. Empty means
# every leg.
kaya_wanted() { # name proto
    [ -z "${KAYA_ONLY:-}" ] && return 0
    local kaya_prefix kaya_prefixes
    IFS=, read -r -a kaya_prefixes <<< "$KAYA_ONLY"
    for kaya_prefix in "${kaya_prefixes[@]}"; do
        case "$1-$2" in "$kaya_prefix"*) return 0 ;; esac
        case "$1" in "$kaya_prefix"*) return 0 ;; esac
    done
    return 1
}

# A FILTER THAT MATCHES NO LEG IS REFUSED, never a verdict over an empty
# run: the sheet slice's first linux run printed ALL PASS with the legs
# still unspelled (2026-09-21; the android runner's rule).
KAYA_LEGS_TAKEN=0

# A SECURE FIELD'S TEXT REACHES NO TRANSCRIPT (docs/secure-entry-plan.md P6):
# every leg's log and verb trace, scanned for its script's type_secret
# arguments before the leg may pass.
secure_clean() { # <leg> <the leg's command...>
    local leg="$1"
    shift
    python3 /work/tools/linux/secure-scan.py "$LEGS_DIR/$leg.log" \
        "$LEGS_DIR/$leg.vtrace" -- "$@"
}

run() {
    local proto="$1" name="$2"
    shift 2
    kaya_wanted "$name" "$proto" || return 0
    case "${KAYA_QUIET:-}" in
        only) case "$KAYA_QUIET_SCENES" in *" ${name%-*} "*) ;; *) return 0 ;; esac ;;
        skip) case "$KAYA_QUIET_SCENES" in *" ${name%-*} "*) return 0 ;; esac ;;
    esac
    KAYA_LEGS_TAKEN=$((KAYA_LEGS_TAKEN + 1))
    # THE MATRIX-WIDE TOKEN (tools/linux/exclusive.sh): start nothing while
    # another lane holds it; for this lane's exclusive legs, let the pool empty,
    # then hold it and run the pooled body in the foreground.
    kaya_exclusive_wait linux "$name-$proto"
    # KAYA_EXCLUSIVE=only runs the exclusive legs alone, =skip everything
    # but them, unset everything (tools/validate-all.py's flags).
    case "${KAYA_EXCLUSIVE:-}" in
        only) case "$KAYA_EXCLUSIVE_LEGS" in *" $name-$proto "*) ;; *) return 0 ;; esac ;;
        skip) case "$KAYA_EXCLUSIVE_LEGS" in *" $name-$proto "*) return 0 ;; esac ;;
    esac
    case "$KAYA_EXCLUSIVE_LEGS" in *" $name-$proto "*)
        if [ ${#leg_pids[@]} -gt 0 ]; then
            wait "${leg_pids[@]}" 2>/dev/null || true
        fi
        kaya_exclusive_hold_begin linux "$name-$proto"
        (
            local t0=$SECONDS
            local kaya_verdict=FAIL
            if run_one "$proto" "$name" "$@" >"$LEGS_DIR/$name-$proto.log" 2>&1 \
                && gtk_layout_clean "$LEGS_DIR/$name-$proto.log" >>"$LEGS_DIR/$name-$proto.log"; then
                kaya_verdict=PASS
            fi
            if ! secure_clean "$name-$proto" "$@" >>"$LEGS_DIR/$name-$proto.log"; then
                kaya_verdict=FAIL
            fi
            echo "$kaya_verdict" >"$LEGS_DIR/$name-$proto.verdict"
            echo $((SECONDS - t0)) >"$LEGS_DIR/$name-$proto.secs"
        )
        leg_names+=("$name-$proto")
        kaya_exclusive_hold_end linux "$name-$proto"
        return
        ;;
    esac
    if [ "$JOBS" = 1 ]; then
        echo "== $name ($proto) =="
        local t0=$SECONDS
        local serial_verdict=PASS
        run_one "$proto" "$name" "$@" 2>&1 | tee "$LEGS_DIR/$name-$proto.log"
        local serial_rc=${PIPESTATUS[0]}
        if ! secure_clean "$name-$proto" "$@"; then
            serial_rc=1
        fi
        if [ "$serial_rc" -eq 0 ]; then
            echo "$name ($proto): PASS ($((SECONDS - t0))s)"
        else
            serial_verdict=FAIL
            echo "$name ($proto): FAIL ($((SECONDS - t0))s)"
            status=1
        fi
        # SERIAL LEGS JOURNAL TOO: the bundle carries no log on this path,
        # but the record still rides.
        flightrec_leg linux "$name-$proto" "$serial_verdict" "$((SECONDS - t0))" "" ""
        return
    fi
    (
        local t0=$SECONDS
        local kaya_verdict=FAIL
        if run_one "$proto" "$name" "$@" >"$LEGS_DIR/$name-$proto.log" 2>&1 \
            && gtk_layout_clean "$LEGS_DIR/$name-$proto.log" >>"$LEGS_DIR/$name-$proto.log"; then
            kaya_verdict=PASS
        fi
        if ! secure_clean "$name-$proto" "$@" >>"$LEGS_DIR/$name-$proto.log"; then
            kaya_verdict=FAIL
        fi
        echo "$kaya_verdict" >"$LEGS_DIR/$name-$proto.verdict"
        echo $((SECONDS - t0)) >"$LEGS_DIR/$name-$proto.secs"
    ) &
    leg_pids+=($!)
    leg_names+=("$name-$proto")
    while [ "$(jobs -rp | wc -l)" -ge "$JOBS" ]; do
        wait -n || true
    done
}

# WHAT THE USER WOULD HAVE SEEN, and the window tree under it. Both
# sessions are headless, so this is the only picture this lane can ever
# have; it is taken the moment the leg's own process is gone and BEFORE
# the display is rebooted, and the .when sentence says exactly that,
# because a photograph nobody can date answers a question it was never
# asked. Written into the recorder's scratch; drain() adopts them.
# WHO HELD THE FOCUS WHILE THE LEG RAN, cut out of this session's ring
# (tools/linux/focus-ring.py; docs/deferred.md's wayland clipboard seed
# entry). The two sections above are readings taken AFTER the guest has
# gone; this one is the only part of the bundle that covers the leg.
flightrec_focus_cut() { # <leg> <ring-file> <leg-start-epoch> <session>
    python3 /work/tools/linux/focus-ring.py cut "$2" \
        "$FLIGHTREC_SCRATCH/$1.focus.txt" --leg "$1" --since "$3" \
        --until "${EPOCHSECONDS:-0}" --session "$4" >/dev/null 2>&1 || true
    return 0
}

flightrec_shot_x11() { # <leg> <display-number> <leg-start-epoch>
    local dpy="$2" out="$FLIGHTREC_SCRATCH/$1"
    DISPLAY=":$dpy" import -window root "$out.shot.png" 2>/dev/null || true
    DISPLAY=":$dpy" xwininfo -root -tree >"$out.desktop.txt" 2>&1 || true
    printf 'the x11 root window of display :%s, grabbed by `import` the moment the leg exited and before this display was rebooted; the guest process is already gone, so an app window here is one that outlived it\n' \
        "$dpy" >"$out.shotwhen"
    flightrec_focus_cut "$1" "$FLIGHTREC_SCRATCH/focus-x11-$dpy.txt" \
        "${3:-0}" "x11 display :$dpy"
    return 0
}

flightrec_shot_wayland() { # <leg> <xdg-runtime-dir> <leg-start-epoch>
    local dir="$2" out="$FLIGHTREC_SCRATCH/$1"
    XDG_RUNTIME_DIR="$dir" WAYLAND_DISPLAY="$(cat "$dir/socket" 2>/dev/null)" \
        grim "$out.shot.png" 2>/dev/null || true
    XDG_RUNTIME_DIR="$dir" SWAYSOCK="$(cat "$dir/ipc" 2>/dev/null)" \
        swaymsg -t get_tree >"$out.desktop.txt" 2>&1 || true
    printf 'the headless sway output of %s, grabbed by `grim` the moment the leg exited and before this session was rebooted; the guest process is already gone, so a surface here is one that outlived it\n' \
        "$dir" >"$out.shotwhen"
    flightrec_focus_cut "$1" "$FLIGHTREC_SCRATCH/focus-wl-${dir##*-}.txt" \
        "${3:-0}" "wayland slot ${dir##*-} ($dir)"
    return 0
}

# Recording mode (KAYA_RECORD=1): every leg runs inside its own Xvfb and
# is filmed there by record-leg.sh. 24-bit screens either way; x11grab
# cannot encode the 8-bit default.
run_one() {
    local proto="$1" name="$2"
    shift 2
    # EVERY LEG ITS OWN STATE HOME, emptied first: the harness scratch (the
    # app's data directory and its preference domain) lives under it, and
    # two legs of one app sharing it corrupt each other only when the pool
    # overlaps them (docs/traps.md, the pooled-scratch race; tools/
    # check-staging.py's linux clause).
    local kaya_state="$LEGS_DIR/$name-$proto.state"
    rm -rf "$kaya_state"
    mkdir -p "$kaya_state"
    if [ -n "${KAYA_RECORD:-}" ]; then
        local dir="/work/target-linux/recordings/$name-$proto"
        rm -rf "$dir"
        case "$proto" in
            x11)
                XDG_STATE_HOME="$kaya_state" KAYA_SELFTEST=1 GDK_BACKEND=x11 python3 /work/tools/linux/leg-ceiling.py 180 \
                    xvfb-run -a -s "-screen 0 1600x1000x24" \
                    /work/tools/linux/record-leg.sh x11 "$dir" "$@"
                ;;
            wayland)
                XDG_STATE_HOME="$kaya_state" KAYA_SELFTEST=1 GDK_BACKEND=wayland python3 /work/tools/linux/leg-ceiling.py 180 \
                    xvfb-run -a -s "-screen 0 1600x1000x24" \
                    /work/tools/linux/record-leg.sh wayland "$dir" "$@"
                ;;
        esac
        return
    fi
    case "$proto" in
        x11)
            local kaya_display
            while :; do
                for kaya_display in "${X11_POOL[@]}"; do
                    if mkdir "$LEGS_DIR/.x11-$kaya_display" 2>/dev/null; then
                        break 2
                    fi
                done
                sleep 0.05
            done
            local kaya_t0="${EPOCHSECONDS:-0}"
            DISPLAY=":$kaya_display" KAYA_SELFTEST=1 GDK_BACKEND=x11 \
                XDG_STATE_HOME="$kaya_state" KAYA_VERB_TRACE="$LEGS_DIR/$name-$proto.vtrace" \
                python3 /work/tools/linux/leg-ceiling.py 180 "$@"
            local kaya_rc=$?
            if [ "$kaya_rc" -ne 0 ]; then
                # THE PICTURE IS TAKEN HERE, NOT IN drain(): the reboot
                # two lines down replaces this display with an empty one,
                # so a shot at bundle time photographs a fresh desktop
                # and says nothing about the leg.
                flightrec_shot_x11 "$name-$proto" "$kaya_display" "$kaya_t0"
                # A failed leg may leave windows behind; the next leg on
                # this display must not meet them. Reboot it, still under
                # the claim.
                if ! x11_display_boot "$kaya_display"; then
                    echo "run-suites: display :$kaya_display did not come back after $name-$proto's reboot" >&2
                fi
            fi
            rmdir "$LEGS_DIR/.x11-$kaya_display" 2>/dev/null
            return "$kaya_rc"
            ;;
        wayland)
            local kaya_slot
            while :; do
                for kaya_slot in "${WAYLAND_POOL[@]}"; do
                    if mkdir "$LEGS_DIR/.wl-$kaya_slot" 2>/dev/null; then
                        break 2
                    fi
                done
                sleep 0.05
            done
            local kaya_wl="/tmp/xdg-wl-$kaya_slot"
            local kaya_t0="${EPOCHSECONDS:-0}"
            XDG_RUNTIME_DIR="$kaya_wl" WAYLAND_DISPLAY="$(cat "$kaya_wl/socket")" \
                SWAYSOCK="$(cat "$kaya_wl/ipc")" KAYA_SELFTEST=1 GDK_BACKEND=wayland \
                XDG_STATE_HOME="$kaya_state" KAYA_VERB_TRACE="$LEGS_DIR/$name-$proto.vtrace" \
                python3 /work/tools/linux/leg-ceiling.py 180 "$@"
            local kaya_rc=$?
            if [ "$kaya_rc" -ne 0 ]; then
                # Before the reboot, for the x11 arm's reason above.
                flightrec_shot_wayland "$name-$proto" "$kaya_wl" "$kaya_t0"
                wayland_session_boot "$kaya_slot"
            fi
            rmdir "$LEGS_DIR/.wl-$kaya_slot" 2>/dev/null
            return "$kaya_rc"
            ;;
    esac
}

# Wait on the leg jobs by pid — never a bare `wait`, which would also
# wait on unrelated background children (the compositor runs forever; a
# bare wait deadlocked here once).
drain() {
    if [ ${#leg_pids[@]} -gt 0 ]; then
        wait "${leg_pids[@]}" 2>/dev/null || true
    fi
    leg_pids=()
    local name verdict
    for name in "${leg_names[@]}"; do
        verdict=$(cat "$LEGS_DIR/$name.verdict" 2>/dev/null || echo FAIL)
        echo "== $name =="
        if [ "$verdict" != PASS ]; then
            cat "$LEGS_DIR/$name.log" 2>/dev/null
            # THE CLIPBOARD INSTRUMENT, beside the verdict it explains
            # (crates/kaya/src/gtk.rs's clip_note; docs/deferred.md's
            # `clipboard-python-wayland` WATCH). It rides the verb trace's
            # ring, so these records exist only on a failure and only in
            # that file — a green leg carries none of it.
            grep 'verb=clipboard' "$LEGS_DIR/$name.vtrace" 2>/dev/null || true
            # An empty log means the guest died or hung BEFORE the
            # harness printed its first line — a different failure from
            # a failed assertion, and the bare verdict cannot tell them
            # apart (the lane-wide GTK_A11Y=atspi legs, 2026-07-25).
            if [ ! -s "$LEGS_DIR/$name.log" ]; then
                echo "$name: note — NO OUTPUT AT ALL. The guest never reached the harness:" \
                    "it hung or died during startup (library load, display, or a blocking" \
                    "connect), so look before the scene, not inside it."
            fi
            # Verdict OK and the leg still failed: TWO causes share it
            # and the note may not pick one (invariant 3) — a nonzero
            # exit path, or a WRAPPER failing after the verdict.
            # tools/lib/verdict.py's green(), as an ERE.
            if grep -qE "(^|[^'\"\`])KAYA_SELFTEST: OK( [(]|\$)" "$LEGS_DIR/$name.log" 2>/dev/null; then
                echo "$name: note — verdict was OK but the leg exited nonzero: the guest's exit path, or a wrapper clause failing after the verdict — its sentence, if any, is above"
            fi
            status=1
        fi
        local secs bundle
        secs=$(cat "$LEGS_DIR/$name.secs" 2>/dev/null || echo '?')
        bundle=""
        if [ "$verdict" != PASS ]; then
            bundle="$(flightrec_bundle linux "$name")"
            if [ -n "$bundle" ]; then
                # The display pool's state rides too: an X11 leg that
                # failed because its Xvfb died looks exactly like one
                # that failed an assertion, and only the server log
                # tells them apart.
                flightrec_section "$bundle" leg-log "" \
                    cat "$LEGS_DIR/$name.log"
                flightrec_section "$bundle" xvfb "" \
                    sh -c 'cat /tmp/xvfb-*.log 2>/dev/null'
                if grep -qE '^    \[[0-9a-f]+\]@0x' "$LEGS_DIR/$name.log" 2>/dev/null; then
                    flightrec_section "$bundle" stack-names "" \
                        python3 /work/tools/linux/stack-names.py "$LEGS_DIR/$name.log"
                else
                    flightrec_skip "$bundle" stack-names \
                        "flightrec: the leg log carries no thread stacks with build ids — neither the harness's step ceiling nor tools/linux/leg-ceiling.py's 180 s ceiling was reached, so no frame waits to be named"
                fi
                # crates/kaya/src/vtrace.rs; run_one names the file.
                flightrec_adopt "$bundle" verb-trace "$LEGS_DIR/$name.vtrace" \
                    "flightrec: the guest wrote no verb trace ($LEGS_DIR/$name.vtrace). The ring is dumped by the harness on a FAILED verdict and by the step watchdog, so a leg killed before either — the 180s timeout, a crash, a GTK abort — leaves none"
                # THE PICTURE AND THE WINDOW TREE, taken by run_one at the
                # moment the leg exited (the display is rebooted right
                # after, so here is too late).
                flightrec_adopt_shot "$bundle" shot \
                    "$FLIGHTREC_SCRATCH/$name.shot.png" \
                    "flightrec: no picture of this leg's display — the leg ran in serial mode (which keeps no per-leg state), or the session's screenshooter (import on x11, grim on wayland) failed; the desktop section beside this file is the window tree that was there" \
                    "$FLIGHTREC_SCRATCH/$name.shotwhen"
                # The guest's own window at its first failed step, written
                # beside its verb trace (crates/kaya/src/vtrace.rs, sibling).
                flightrec_adopt_shot "$bundle" fail-shot \
                    "$LEGS_DIR/$name-failshot.png" \
                    "flightrec: the guest wrote no picture of its window at a failed step ($LEGS_DIR/$name-failshot.png) — its harness line \`failure picture:\` in the leg log says why, and a leg with none failed no step (a crash, an abort or the 180 s ceiling)"
                flightrec_adopt "$bundle" desktop \
                    "$FLIGHTREC_SCRATCH/$name.desktop.txt" \
                    "flightrec: no window tree was read for this leg's session (xwininfo on x11, swaymsg -t get_tree on wayland) — the leg ran in serial mode, or the session was already gone"
                # WHO HELD FOCUS DURING THE LEG, which neither section
                # above can say (both are read once the guest is gone).
                flightrec_adopt "$bundle" focus \
                    "$FLIGHTREC_SCRATCH/$name.focus.txt" \
                    "flightrec: no focus ring was cut for this leg — the lane's sampler (tools/linux/focus-ring.py) wrote no ring for this leg's session, or the leg ran in serial mode (which keeps no per-leg state)"
                # shellcheck disable=SC2086
                flightrec_finish "$bundle" $FLIGHTREC_SECTIONS_LINUX
            fi
        fi
        flightrec_leg linux "$name" "$verdict" "$secs" \
            "$(flightrec_fail_sentence "$LEGS_DIR/$name.log")" "$bundle"
        echo "$name: $verdict (${secs}s)"
    done
    leg_names=()
}

build_c() { make -C guests/c TARGET_DIR="$CARGO_TARGET_DIR/debug" OUT=/tmp/c-guests; }
run_build c build_c

# The wayland pointer injector: built here because the image is built
# before the tree is mounted.
build_wlpointer() {
    mkdir -p /tmp/wlpointer && cd /tmp/wlpointer \
        && wayland-scanner client-header \
            /work/tools/linux/wlpointer/wlr-virtual-pointer-unstable-v1.xml \
            wlr-virtual-pointer-unstable-v1-client-protocol.h \
        && wayland-scanner private-code \
            /work/tools/linux/wlpointer/wlr-virtual-pointer-unstable-v1.xml \
            wlr-virtual-pointer-unstable-v1-protocol.c \
        && cc -O2 -Wall -I/tmp/wlpointer -o /tmp/wlpointer/wlpointer \
            /work/tools/linux/wlpointer/wlpointer.c \
            wlr-virtual-pointer-unstable-v1-protocol.c -lwayland-client
}
run_build wlpointer build_wlpointer

# The capture legs' synthetic devices (tools/linux/capture-leg.py).
build_pwsynth() {
    local pw_flags
    read -r -a pw_flags <<< "$(pkg-config --cflags --libs libpipewire-0.3)" || return 1
    mkdir -p /tmp/pwsynth \
        && cc -O2 -Wall -Wextra -Werror -o /tmp/pwsynth/pwsynth /work/tools/linux/pwsynth/pwsynth.c \
            "${pw_flags[@]}" -lm \
        && cc -O2 -Wall -Wextra -Werror -shared -fPIC -o /tmp/pwsynth/formatfirst.so \
            /work/tools/linux/pwsynth/formatfirst.c "${pw_flags[@]}" -ldl \
        && cc -O2 -Wall -Wextra -Werror -shared -fPIC -o /tmp/pwsynth/latepermissions.so \
            /work/tools/linux/pwsynth/latepermissions.c "${pw_flags[@]}" -ldl
}
run_build pwsynth build_pwsynth

# Its own build dir: _build is shared with the host through the repo
# mount and dune keys targets on source hashes, not platform, so without
# this the container is handed mac binaries as "fresh".
build_ocaml() {
    # dune's incremental view through the virtiofs mount can produce
    # "Unbound module Dune__exe" (2026-07-22); a forced rebuild heals it.
    if ! dune build --build-dir=_build-linux; then
        echo "dune incremental build failed; forcing a full rebuild" >&2
        dune build --force --build-dir=_build-linux || return 1
    fi
    # Freshness BY CONTENT AND NOT BY MTIME: dune keys targets on source
    # HASHES, so a rewrite with identical bytes produces no new artifact
    # and no new mtime, and an mtime rule reported "stale" forever
    # (measured 2026-07-31; docs/traps.md, "A freshness check by mtime,
    # against a build system that hashes").
    local stamp_file=_build-linux/.kaya-ocaml-sources stamp had=""
    stamp=$(cat bindings/ocaml/*.ml guests/ocaml/*.ml \
        | python3 -c 'import hashlib,sys; print(hashlib.sha256(sys.stdin.buffer.read()).hexdigest()[:16])')
    [ -f "$stamp_file" ] && had=$(cat "$stamp_file")
    if [ "$stamp" != "$had" ]; then
        echo "ocaml sources moved since the last verified build; forcing a full rebuild" >&2
        dune build --force --build-dir=_build-linux || return 1
        printf '%s\n' "$stamp" >"$stamp_file"
    fi
}
run_build ocaml build_ocaml

# The rpath travels via ghc-options — Linux resolves libkaya only by
# rpath or LD_LIBRARY_PATH.
# EVERY EXECUTABLE'S PATH IS READ HERE, ONCE, in the build pool: `cabal
# list-bin` costs 0.13-0.36 s and the leg loop named 138 of them one at a
# time (docs/traps.md, "The linux leg loop asked cabal for every Haskell
# path"). A path missing here fails its leg naming /tmp/hs-bins.
# THE LANE'S OWN BUILDDIR: a dist-newstyle shared with the mac lane holds ONE
# inplace package db per GHC version, so whichever lane registered last breaks
# the other's next relink (docs/traps.md, the shared Haskell package db).
HS_BUILDDIR="$CARGO_TARGET_DIR/cabal-guests"
build_haskell() {
    cd guests/haskell && cabal build all --builddir="$HS_BUILDDIR" \
        --extra-lib-dirs="$CARGO_TARGET_DIR/debug" \
        --ghc-options="-L$CARGO_TARGET_DIR/debug -optl-Wl,-rpath,$CARGO_TARGET_DIR/debug" -v0 || return 1
    rm -rf /tmp/hs-bins && mkdir -p /tmp/hs-bins || return 1
    grep '^executable ' kaya-guests.cabal | cut -d' ' -f2 \
        | xargs -P 8 -I{} sh -c 'cabal list-bin --builddir="$2" "$1" -v0 >"/tmp/hs-bins/$1"' sh {} "$HS_BUILDDIR" || return 1
    local wanted got
    wanted=$(grep -c '^executable ' kaya-guests.cabal)
    got=$(find /tmp/hs-bins -type f -size +0 | wc -l)
    if [ "$got" -ne "$wanted" ] || [ "$wanted" -lt 60 ]; then
        echo "build_haskell: $got of $wanted executables have a path in /tmp/hs-bins" >&2
        return 1
    fi
}
run_build haskell build_haskell
hs_bin() { cat "/tmp/hs-bins/$1" 2>/dev/null || echo "/tmp/hs-bins/$1-has-no-path"; }

CS_GUEST="/tmp/cs/bin/Debug/net10.0/kaya-guests.dll"
build_go() {
    # ONE BINARY FOR EVERY SCENE: guests/go/cmd imports every scene
    # library and picks one from KAYA_SELFTEST (guests/go/cmd/scenes.go).
    mkdir -p /tmp/go-guests
    go build -o /tmp/go-guests/kaya-go dev.kaya/guests/go/cmd || return 1
}
run_build go build_go

# THE SHIPPED CONFIGURATION TOO: every leg links the harness build, and
# check-targets cannot compile the GTK backend at all, so a non-harness
# build that fails on linux is seen by nothing else on the matrix
# (docs/traps.md, the GTK backend that compiled only with the harness).
# Pooled with the guest builds, since no leg runs it.
check_shipped() { CARGO_PROFILE_DEV_DEBUG=0 cargo check -j6 --locked --lib; }
run_build shipped check_shipped

# The pool drains here: csharp/java started before the cargo build (no
# libkaya link), the rest right after it.
drain_builds
timing guest-builds

# THE POINTER ROUTES, PROVEN BEFORE THE FIRST LEG: nothing a scene
# asserts today drives a pointer, so a route nobody exercises would rot
# unseen. tools/linux/dragprobe.py says what it proves. Under
# KAYA_RECORD there is no x11 pool and the skip is PRINTED.
pointer_proof() {
    if ! XDG_RUNTIME_DIR=/tmp/xdg-wl-0 WAYLAND_DISPLAY="$(cat /tmp/xdg-wl-0/socket)" \
        SWAYSOCK="$(cat /tmp/xdg-wl-0/ipc)" GTK_A11Y=none GDK_BACKEND=wayland \
        timeout 60 python3 /work/tools/linux/dragprobe.py wayland /tmp/wlpointer/wlpointer; then
        return 1
    fi
    if [ ${#X11_POOL[@]} -eq 0 ]; then
        echo "run-suites: recording mode boots no x11 pool; the x11 pointer proof is SKIPPED"
        return 0
    fi
    DISPLAY=":${X11_POOL[0]}" GTK_A11Y=none GDK_BACKEND=x11 \
        timeout 60 python3 /work/tools/linux/dragprobe.py x11 xdotool
}
if ! pointer_proof; then
    echo "run-suites: the pointer proof FAILED; no leg runs on a lane whose input route is broken" >&2
    exit 1
fi

# THE IDENTITY LEGS' ASSET, VERIFIED BEFORE ANY LEG RUNS: without the
# mark an identity guest dies inside its build closure on seven legs at
# once. THE PATH COMES OFF THE ONE READER, never retyped and never
# parsed here (tools/lib/packaging/identity.py; docs/packaging-plan.md
# P1, tools/check-app-identity.py C6 and C9).
identity_icon="$(python3 -c 'import sys
sys.path.insert(0, "/work/tools/lib")
from packaging.identity import load
print(load("/work").icon)' 2>&1)"
identity_rc=$?
if [ "$identity_rc" -ne 0 ]; then
    echo "run-suites: guests/assets/identity.toml could not be read: $identity_icon" >&2
    exit 1
fi
if [ ! -s "$identity_icon" ]; then
    echo "run-suites: the declared app mark \"$identity_icon\" is missing or empty" \
        "inside the container. The repo is mounted at /work and this script runs" \
        "from there, so the guests' repo-relative default should resolve —" \
        "check the mount before doubting the guests." >&2
    exit 1
fi
echo "identity: the declared mark resolves at $identity_icon ($(wc -c <"$identity_icon") bytes)"

# Whether a scene's legs run on this protocol: tools/lib/lanes/linux.py's
# WAYLAND_ONLY, read through scene-mods.py, which names each one it leaves out.
scene_runs_on() { # scene proto
    local protocols
    if ! protocols="$(python3 tools/linux/scene-mods.py --protocols "$1")"; then
        echo "run-suites: the $1 scene's protocols could not be read (above)" >&2
        exit 1
    fi
    case " $protocols " in
        *" $2 "*) return 0 ;;
    esac
    return 1
}

# THE MEDIA SUITE'S LOCAL SERVER (docs/media-plan.md §7a): inside this
# container on 127.0.0.1, never the internet, started before the first leg
# and stopped after the last, the stop PROVEN — the pid gone and the port
# closed — or the lane fails (tools/lib/media_server.py's rule).
KAYA_MEDIA_PORT=8765
export KAYA_MEDIA_URL="http://127.0.0.1:$KAYA_MEDIA_PORT"
KAYA_MEDIA_PID=""
media_server_start() {
    local tries=0
    python3 tools/media-server.py --bind 127.0.0.1 --port "$KAYA_MEDIA_PORT" \
        >/tmp/media-server.log 2>&1 &
    KAYA_MEDIA_PID=$!
    until curl -s -o /dev/null -w '%{http_code}' -r 0-1 \
        "$KAYA_MEDIA_URL/h264_aac.mp4" 2>/dev/null | grep -q 206; do
        tries=$((tries + 1))
        if [ "$tries" -gt 150 ] || ! kill -0 "$KAYA_MEDIA_PID" 2>/dev/null; then
            echo "run-suites: the media server never answered a Range fetch:" >&2
            cat /tmp/media-server.log >&2
            exit 1
        fi
        sleep 0.1
    done
    echo "run-suites: media server $KAYA_MEDIA_URL answering Range, pid $KAYA_MEDIA_PID"
}
media_server_stop() {
    [ -n "$KAYA_MEDIA_PID" ] || return 0
    kill "$KAYA_MEDIA_PID" 2>/dev/null
    wait "$KAYA_MEDIA_PID" 2>/dev/null
    if kill -0 "$KAYA_MEDIA_PID" 2>/dev/null \
        || curl -s -o /dev/null "$KAYA_MEDIA_URL/h264_aac.mp4" 2>/dev/null; then
        echo "run-suites: the media server is still running after its stop — pid $KAYA_MEDIA_PID" >&2
        status=1
    else
        echo "run-suites: media server stopped, pid $KAYA_MEDIA_PID gone and port $KAYA_MEDIA_PORT closed"
    fi
    KAYA_MEDIA_PID=""
}
media_server_start
echo "run-suites: declared off on this desktop: $OFF_SCENES"

for proto in x11 wayland; do
    run "$proto" rust "$CARGO_TARGET_DIR/debug/examples/milestone2"
    run "$proto" c /tmp/c-guests/milestone2
    run "$proto" python env KAYA_LIB="$LIB" python3 guests/python/milestone2.py
    run "$proto" js env KAYA_LIB="$LIB" node guests/js/milestone2.ts
    run "$proto" go /tmp/go-guests/kaya-go
    run "$proto" csharp env KAYA_LIB="$LIB" dotnet exec "$CS_GUEST"
    run "$proto" ocaml env KAYA_LIB="$LIB" _build-linux/default/guests/ocaml/milestone2.exe
    run "$proto" haskell "$(hs_bin milestone2)"
    run "$proto" java env KAYA_LIB="$LIB" \
        java -cp /tmp/java-guests dev.kaya.guests.Main
    # The inner env overrides run()'s KAYA_SELFTEST=1.
    run "$proto" entry-rust env KAYA_SELFTEST=entry "$CARGO_TARGET_DIR/debug/examples/entry"
    run "$proto" entry-c env KAYA_SELFTEST=entry /tmp/c-guests/entry
    run "$proto" entry-python env KAYA_SELFTEST=entry KAYA_LIB="$LIB" \
        python3 guests/python/entry.py
    run "$proto" entry-js env KAYA_SELFTEST=entry KAYA_LIB="$LIB" \
        node guests/js/entry.ts
    run "$proto" entry-go env KAYA_SELFTEST=entry /tmp/go-guests/kaya-go
    run "$proto" entry-csharp env KAYA_SELFTEST=entry KAYA_LIB="$LIB" \
        dotnet exec "$CS_GUEST"
    run "$proto" entry-ocaml env KAYA_SELFTEST=entry KAYA_LIB="$LIB" _build-linux/default/guests/ocaml/entry.exe
    run "$proto" entry-haskell env KAYA_SELFTEST=entry "$(hs_bin entry)"
    run "$proto" entry-java env KAYA_SELFTEST=entry KAYA_LIB="$LIB" \
        java -cp /tmp/java-guests dev.kaya.guests.Main
    # THROUGH a11y-leg.sh: the gallery's labelled row is read by the
    # control's accessible name (docs/forms-plan.md §4, F6).
    run "$proto" gallery-rust env KAYA_SELFTEST=gallery \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/gallery"
    run "$proto" gallery-c env KAYA_SELFTEST=gallery \
        tools/linux/a11y-leg.sh /tmp/c-guests/gallery
    run "$proto" gallery-python env KAYA_SELFTEST=gallery KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/gallery.py
    run "$proto" gallery-js env KAYA_SELFTEST=gallery KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/gallery.ts
    run "$proto" gallery-go env KAYA_SELFTEST=gallery \
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" gallery-csharp env KAYA_SELFTEST=gallery KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" gallery-ocaml env KAYA_SELFTEST=gallery KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/gallery.exe
    run "$proto" gallery-haskell env KAYA_SELFTEST=gallery \
        tools/linux/a11y-leg.sh "$(hs_bin gallery)"
    run "$proto" gallery-java env KAYA_SELFTEST=gallery KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" todos-rust env KAYA_SELFTEST=todos "$CARGO_TARGET_DIR/debug/examples/todos"
    run "$proto" todos-c env KAYA_SELFTEST=todos /tmp/c-guests/todos
    run "$proto" todos-python env KAYA_SELFTEST=todos KAYA_LIB="$LIB" \
        python3 guests/python/todos.py
    run "$proto" todos-js env KAYA_SELFTEST=todos KAYA_LIB="$LIB" \
        node guests/js/todos.ts
    run "$proto" todos-go env KAYA_SELFTEST=todos /tmp/go-guests/kaya-go
    run "$proto" todos-csharp env KAYA_SELFTEST=todos KAYA_LIB="$LIB" \
        dotnet exec "$CS_GUEST"
    run "$proto" todos-ocaml env KAYA_SELFTEST=todos KAYA_LIB="$LIB" _build-linux/default/guests/ocaml/todos.exe
    run "$proto" todos-haskell env KAYA_SELFTEST=todos "$(hs_bin todos)"
    run "$proto" todos-java env KAYA_SELFTEST=todos KAYA_LIB="$LIB" \
        java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" reorder-rust env KAYA_SELFTEST=reorder "$CARGO_TARGET_DIR/debug/examples/reorder"
    run "$proto" reorder-c env KAYA_SELFTEST=reorder /tmp/c-guests/reorder
    run "$proto" reorder-python env KAYA_SELFTEST=reorder KAYA_LIB="$LIB" \
        python3 guests/python/reorder.py
    run "$proto" reorder-js env KAYA_SELFTEST=reorder KAYA_LIB="$LIB" \
        node guests/js/reorder.ts
    run "$proto" reorder-go env KAYA_SELFTEST=reorder /tmp/go-guests/kaya-go
    run "$proto" reorder-csharp env KAYA_SELFTEST=reorder KAYA_LIB="$LIB" \
        dotnet exec "$CS_GUEST"
    run "$proto" reorder-ocaml env KAYA_SELFTEST=reorder KAYA_LIB="$LIB" _build-linux/default/guests/ocaml/reorder.exe
    run "$proto" reorder-haskell env KAYA_SELFTEST=reorder "$(hs_bin reorder)"
    run "$proto" reorder-java env KAYA_SELFTEST=reorder KAYA_LIB="$LIB" \
        java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" feed-rust env KAYA_SELFTEST=feed "$CARGO_TARGET_DIR/debug/examples/feed"
    run "$proto" feed-c env KAYA_SELFTEST=feed /tmp/c-guests/feed
    run "$proto" feed-python env KAYA_SELFTEST=feed KAYA_LIB="$LIB" \
        python3 guests/python/feed.py
    run "$proto" feed-js env KAYA_SELFTEST=feed KAYA_LIB="$LIB" \
        node guests/js/feed.ts
    run "$proto" feed-go env KAYA_SELFTEST=feed /tmp/go-guests/kaya-go
    run "$proto" feed-csharp env KAYA_SELFTEST=feed KAYA_LIB="$LIB" \
        dotnet exec "$CS_GUEST"
    run "$proto" feed-ocaml env KAYA_SELFTEST=feed KAYA_LIB="$LIB" _build-linux/default/guests/ocaml/feed.exe
    run "$proto" feed-haskell env KAYA_SELFTEST=feed "$(hs_bin feed)"
    run "$proto" feed-java env KAYA_SELFTEST=feed KAYA_LIB="$LIB" \
        java -cp /tmp/java-guests dev.kaya.guests.Main
    # The C floor stays out of the sugar-tier scenes on purpose — its
    # guests document the explicit wire (see the ledger).
    run "$proto" grow-rust env KAYA_SELFTEST=grow "$CARGO_TARGET_DIR/debug/examples/grow"
    run "$proto" grow-python env KAYA_SELFTEST=grow KAYA_LIB="$LIB" \
        python3 guests/python/grow.py
    run "$proto" grow-js env KAYA_SELFTEST=grow KAYA_LIB="$LIB" \
        node guests/js/grow.ts
    run "$proto" grow-go env KAYA_SELFTEST=grow /tmp/go-guests/kaya-go
    run "$proto" grow-csharp env KAYA_SELFTEST=grow KAYA_LIB="$LIB" \
        dotnet exec "$CS_GUEST"
    run "$proto" grow-ocaml env KAYA_SELFTEST=grow KAYA_LIB="$LIB" _build-linux/default/guests/ocaml/grow.exe
    run "$proto" grow-haskell env KAYA_SELFTEST=grow "$(hs_bin grow)"
    run "$proto" grow-java env KAYA_SELFTEST=grow KAYA_LIB="$LIB" \
        java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" align-rust env KAYA_SELFTEST=align "$CARGO_TARGET_DIR/debug/examples/align"
    run "$proto" align-python env KAYA_SELFTEST=align KAYA_LIB="$LIB" \
        python3 guests/python/align.py
    run "$proto" align-js env KAYA_SELFTEST=align KAYA_LIB="$LIB" \
        node guests/js/align.ts
    run "$proto" align-go env KAYA_SELFTEST=align /tmp/go-guests/kaya-go
    run "$proto" align-csharp env KAYA_SELFTEST=align KAYA_LIB="$LIB" \
        dotnet exec "$CS_GUEST"
    run "$proto" align-ocaml env KAYA_SELFTEST=align KAYA_LIB="$LIB" _build-linux/default/guests/ocaml/align.exe
    run "$proto" align-haskell env KAYA_SELFTEST=align "$(hs_bin align)"
    run "$proto" align-java env KAYA_SELFTEST=align KAYA_LIB="$LIB" \
        java -cp /tmp/java-guests dev.kaya.guests.Main
    # The advisory 640x400 is honored on X11; a Wayland compositor keeps
    # the last word, which is the request semantics.
    run "$proto" window-rust env KAYA_SELFTEST=window "$CARGO_TARGET_DIR/debug/examples/window"
    run "$proto" window-python env KAYA_SELFTEST=window KAYA_LIB="$LIB" \
        python3 guests/python/window.py
    run "$proto" window-js env KAYA_SELFTEST=window KAYA_LIB="$LIB" \
        node guests/js/window.ts
    run "$proto" window-go env KAYA_SELFTEST=window /tmp/go-guests/kaya-go
    run "$proto" window-csharp env KAYA_SELFTEST=window KAYA_LIB="$LIB" \
        dotnet exec "$CS_GUEST"
    run "$proto" window-ocaml env KAYA_SELFTEST=window KAYA_LIB="$LIB" _build-linux/default/guests/ocaml/window.exe
    run "$proto" window-haskell env KAYA_SELFTEST=window "$(hs_bin window)"
    run "$proto" window-java env KAYA_SELFTEST=window KAYA_LIB="$LIB" \
        java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" panels-rust env KAYA_SELFTEST=panels "$CARGO_TARGET_DIR/debug/examples/panels"
    run "$proto" panels-python env KAYA_SELFTEST=panels KAYA_LIB="$LIB" \
        python3 guests/python/panels.py
    run "$proto" panels-js env KAYA_SELFTEST=panels KAYA_LIB="$LIB" \
        node guests/js/panels.ts
    run "$proto" panels-go env KAYA_SELFTEST=panels /tmp/go-guests/kaya-go
    run "$proto" panels-csharp env KAYA_SELFTEST=panels KAYA_LIB="$LIB" \
        dotnet exec "$CS_GUEST"
    run "$proto" panels-ocaml env KAYA_SELFTEST=panels KAYA_LIB="$LIB" _build-linux/default/guests/ocaml/panels.exe
    run "$proto" panels-haskell env KAYA_SELFTEST=panels "$(hs_bin panels)"
    run "$proto" panels-java env KAYA_SELFTEST=panels KAYA_LIB="$LIB" \
        java -cp /tmp/java-guests dev.kaya.guests.Main
    # The dirty scene (docs/dirty-plan.md). THROUGH a11y-leg.sh: the
    # marker is a LABEL kaya drew beside the header-bar title, so the
    # only honest read of it is an assistive client's.
    run "$proto" dirty-rust env KAYA_SELFTEST=dirty \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/dirty"
    run "$proto" dirty-python env KAYA_SELFTEST=dirty KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/dirty.py
    run "$proto" dirty-js env KAYA_SELFTEST=dirty KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/dirty.ts
    run "$proto" dirty-go env KAYA_SELFTEST=dirty \
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" dirty-csharp env KAYA_SELFTEST=dirty KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" dirty-ocaml env KAYA_SELFTEST=dirty KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/dirty.exe
    run "$proto" dirty-haskell env KAYA_SELFTEST=dirty \
        tools/linux/a11y-leg.sh "$(hs_bin dirty)"
    run "$proto" dirty-java env KAYA_SELFTEST=dirty KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" dirty-c env KAYA_SELFTEST=dirty \
        tools/linux/a11y-leg.sh /tmp/c-guests/dirty

    # THE STAMPED-ACCESSIBILITY SCENE (docs/tpl-props-plan.md P3). The
    # read is ordinal-by-role — GTK publishes no settable AX identifier
    # — which is why the scene asserts entries and no containers.
    run "$proto" a11yrows-rust env KAYA_SELFTEST=a11yrows \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/a11yrows"
    run "$proto" a11yrows-python env KAYA_SELFTEST=a11yrows KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/a11yrows.py
    run "$proto" a11yrows-js env KAYA_SELFTEST=a11yrows KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/a11yrows.ts
    run "$proto" a11yrows-go env KAYA_SELFTEST=a11yrows \
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" a11yrows-csharp env KAYA_SELFTEST=a11yrows KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" a11yrows-ocaml env KAYA_SELFTEST=a11yrows KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/a11yrows.exe
    run "$proto" a11yrows-haskell env KAYA_SELFTEST=a11yrows \
        tools/linux/a11y-leg.sh "$(hs_bin a11yrows)"
    run "$proto" a11yrows-java env KAYA_SELFTEST=a11yrows KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" a11yrows-c env KAYA_SELFTEST=a11yrows \
        tools/linux/a11y-leg.sh /tmp/c-guests/a11yrows
    # THE STYLING SCENE (docs/styling-plan.md slice 1). `heading` is the
    # .heading label class published as the AT-SPI heading role, which is
    # what expect_ax freezes — hence a11y-leg.sh.
    run "$proto" styling-rust env KAYA_SELFTEST=styling \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/styling"
    run "$proto" styling-python env KAYA_SELFTEST=styling KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/styling.py
    run "$proto" styling-js env KAYA_SELFTEST=styling KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/styling.ts
    run "$proto" styling-go env KAYA_SELFTEST=styling \
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" styling-csharp env KAYA_SELFTEST=styling KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" styling-ocaml env KAYA_SELFTEST=styling KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/styling.exe
    run "$proto" styling-haskell env KAYA_SELFTEST=styling \
        tools/linux/a11y-leg.sh "$(hs_bin styling)"
    run "$proto" styling-java env KAYA_SELFTEST=styling KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" styling-c env KAYA_SELFTEST=styling \
        tools/linux/a11y-leg.sh /tmp/c-guests/styling
    # THE TYPEFACE SCENE (docs/styling-plan.md slice 2b;
    # tools/scenes/typeface.steps states it in full). Through a11y-leg.sh
    # for the closing expect_ax.
    #
    # NO KAYA_FONT_FILE ON THESE LEGS: the guests default to the
    # repo-relative path and /work IS the repo. That variable is for a
    # runner whose guest cannot see the repo — a phone.
    run "$proto" typeface-rust env KAYA_SELFTEST=typeface \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/typeface"
    run "$proto" typeface-python env KAYA_SELFTEST=typeface KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/typeface.py
    run "$proto" typeface-js env KAYA_SELFTEST=typeface KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/typeface.ts
    run "$proto" typeface-go env KAYA_SELFTEST=typeface \
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" typeface-csharp env KAYA_SELFTEST=typeface KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" typeface-ocaml env KAYA_SELFTEST=typeface KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/typeface.exe
    run "$proto" typeface-haskell env KAYA_SELFTEST=typeface \
        tools/linux/a11y-leg.sh "$(hs_bin typeface)"
    run "$proto" typeface-java env KAYA_SELFTEST=typeface KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    # AND NO C LEG: the floor has no typeface guest. check-steps'
    # C-floor sweep reads the BINARY PATH out of this file, COMMENTS
    # INCLUDED, so the path is not written here even to say it is absent.
    run "$proto" assets-rust env KAYA_SELFTEST=assets \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/assets"
    run "$proto" assets-python env KAYA_SELFTEST=assets KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/assets.py
    run "$proto" assets-js env KAYA_SELFTEST=assets KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/assets.ts
    run "$proto" assets-go env KAYA_SELFTEST=assets \
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" assets-csharp env KAYA_SELFTEST=assets KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" assets-ocaml env KAYA_SELFTEST=assets KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/assets.exe
    run "$proto" assets-haskell env KAYA_SELFTEST=assets \
        tools/linux/a11y-leg.sh "$(hs_bin assets)"
    run "$proto" assets-java env KAYA_SELFTEST=assets KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" assets-c env KAYA_SELFTEST=assets /tmp/c-guests/assets
    # THE TOOLBAR SCENE (docs/chrome-plan.md C2). THROUGH a11y-leg.sh:
    # `expect_toolbar_item` addresses a button by the name the AT-SPI BUS
    # answers with, and an icon-only GtkButton with no explicit
    # accessible label publishes `name=''` (docs/chrome/toolbar-gtk.md).
    # Same roster as typeface: no C leg.
    run "$proto" toolbar-rust env KAYA_SELFTEST=toolbar \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/toolbar"
    run "$proto" toolbar-python env KAYA_SELFTEST=toolbar KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/toolbar.py
    run "$proto" toolbar-js env KAYA_SELFTEST=toolbar KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/toolbar.ts
    run "$proto" toolbar-go env KAYA_SELFTEST=toolbar \
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" toolbar-csharp env KAYA_SELFTEST=toolbar KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" toolbar-ocaml env KAYA_SELFTEST=toolbar KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/toolbar.exe
    run "$proto" toolbar-haskell env KAYA_SELFTEST=toolbar \
        tools/linux/a11y-leg.sh "$(hs_bin toolbar)"
    run "$proto" toolbar-java env KAYA_SELFTEST=toolbar KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    # THE IDENTITY SCENE (docs/app-identity-plan.md). The read is of the
    # X SERVER'S OWN COPY, because there is no read-back for an icon list
    # and kaya's model would pass with no lowering at all.
    #
    # THE ICON IS X11-ONLY HERE (ruling 5). MEASURED 2026-08-18: GTK
    # 4.18.6's wayland backend drops the icon-list property and sway
    # 1.10.1 advertises no xdg_toplevel_icon_manager_v1, so the wayland
    # ring runs a WITNESS requiring the leg to fail on the icon steps AND
    # ONLY on them — RED the day the compositor carries the protocol too
    # (GTK is 4.24 since 2026-10-07 and the witness stayed green on sway 1.12).
    #
    # THE CLASS IS ASSERTED ON BOTH RINGS, outside the leg, since no
    # harness verb reads `WM_CLASS`/`app_id`
    # (tools/linux/identity-class-leg.py).
    case "$proto" in
        x11)
            run "$proto" identity-rust env KAYA_SELFTEST=identity \
                tools/linux/identity-class-leg.py \
                tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/identity"
            run "$proto" identity-python env KAYA_SELFTEST=identity KAYA_LIB="$LIB" \
                tools/linux/identity-class-leg.py \
                tools/linux/a11y-leg.sh python3 guests/python/identity.py
            run "$proto" identity-js env KAYA_SELFTEST=identity KAYA_LIB="$LIB" \
                tools/linux/identity-class-leg.py \
                tools/linux/a11y-leg.sh node guests/js/identity.ts
            run "$proto" identity-go env KAYA_SELFTEST=identity \
                tools/linux/identity-class-leg.py \
                tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
            run "$proto" identity-csharp env KAYA_SELFTEST=identity KAYA_LIB="$LIB" \
                tools/linux/identity-class-leg.py \
                tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
            run "$proto" identity-ocaml env KAYA_SELFTEST=identity KAYA_LIB="$LIB" \
                tools/linux/identity-class-leg.py \
                tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/identity.exe
            run "$proto" identity-haskell env KAYA_SELFTEST=identity \
                tools/linux/identity-class-leg.py \
                tools/linux/a11y-leg.sh "$(hs_bin identity)"
            run "$proto" identity-java env KAYA_SELFTEST=identity KAYA_LIB="$LIB" \
                tools/linux/identity-class-leg.py \
                tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
            ;;
        wayland)
        # The class reader is OUTERMOST, and the nesting matters: the
        # witness converts the icon gap into a PASS, so a class failure
        # inside it would be swallowed.
            run "$proto" identity-witness-rust env KAYA_SELFTEST=identity \
                tools/linux/identity-class-leg.py \
                tools/linux/identity-wayland-witness.sh \
                tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/identity"
            ;;
    esac
    # The stall diagnostic (crates/kaya/src/stall.rs) — the one scene
    # that deliberately blocks the app thread, in EVERY language.
    run "$proto" stall-rust env KAYA_SELFTEST=stall "$CARGO_TARGET_DIR/debug/examples/stall"
    run "$proto" stall-python env KAYA_SELFTEST=stall KAYA_LIB="$LIB" \
        python3 guests/python/stall.py
    run "$proto" stall-js env KAYA_SELFTEST=stall KAYA_LIB="$LIB" \
        node guests/js/stall.ts
    run "$proto" stall-go env KAYA_SELFTEST=stall /tmp/go-guests/kaya-go
    run "$proto" stall-csharp env KAYA_SELFTEST=stall KAYA_LIB="$LIB" \
        dotnet exec "$CS_GUEST"
    run "$proto" stall-ocaml env KAYA_SELFTEST=stall KAYA_LIB="$LIB" _build-linux/default/guests/ocaml/stall.exe
    run "$proto" stall-haskell env KAYA_SELFTEST=stall "$(hs_bin stall)"
    run "$proto" stall-java env KAYA_SELFTEST=stall KAYA_LIB="$LIB" \
        java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" confirm-rust env KAYA_SELFTEST=confirm "$CARGO_TARGET_DIR/debug/examples/confirm"
    run "$proto" confirm-python env KAYA_SELFTEST=confirm KAYA_LIB="$LIB" \
        python3 guests/python/confirm.py
    run "$proto" confirm-js env KAYA_SELFTEST=confirm KAYA_LIB="$LIB" \
        node guests/js/confirm.ts
    run "$proto" confirm-go env KAYA_SELFTEST=confirm /tmp/go-guests/kaya-go
    run "$proto" confirm-csharp env KAYA_SELFTEST=confirm KAYA_LIB="$LIB" \
        dotnet exec "$CS_GUEST"
    run "$proto" confirm-ocaml env KAYA_SELFTEST=confirm KAYA_LIB="$LIB" _build-linux/default/guests/ocaml/confirm.exe
    run "$proto" confirm-haskell env KAYA_SELFTEST=confirm "$(hs_bin confirm)"
    run "$proto" confirm-java env KAYA_SELFTEST=confirm KAYA_LIB="$LIB" \
        java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" nav-rust env KAYA_SELFTEST=nav "$CARGO_TARGET_DIR/debug/examples/nav"
    # The background scene: its worker parks until a click releases it,
    # so a binding that ran background work ON the app thread cannot
    # deliver its own release and this leg TIMES OUT rather than failing
    # an assertion — the deadlock IS the gate
    # (docs/background-work-plan.md §5).
    run "$proto" background-rust env KAYA_SELFTEST=background \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/background"

    # The filedialog scene: GNOME's own picker, driven for real. Through
    # a11y-leg.sh because EVERY read here is an AT-SPI read — the chooser
    # publishes no accessible ids (docs/traps.md, "What GTK's file
    # chooser publishes, and what it does not").
    run "$proto" filedialog-rust env KAYA_SELFTEST=filedialog \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/filedialog"
    run "$proto" filedialog-python env KAYA_SELFTEST=filedialog KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/filedialog.py
    run "$proto" filedialog-js env KAYA_SELFTEST=filedialog KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/filedialog.ts
    run "$proto" filedialog-go env KAYA_SELFTEST=filedialog \
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" filedialog-csharp env KAYA_SELFTEST=filedialog KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" filedialog-ocaml env KAYA_SELFTEST=filedialog KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/filedialog.exe
    run "$proto" filedialog-haskell env KAYA_SELFTEST=filedialog \
        tools/linux/a11y-leg.sh "$(hs_bin filedialog)"
    run "$proto" filedialog-java env KAYA_SELFTEST=filedialog KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    # The save scene (docs/save-plan.md D5). Through a11y-leg.sh: GTK's
    # save panel publishes no accessible ids at all, so EVERY observation
    # here is a bus read. IN THE POOL: it types through the per-leg
    # accessibility bus and touches no session-wide state.
    run "$proto" save-rust env KAYA_SELFTEST=save \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/save"
    # The C floor's save guest, which does not wait on the sugar sweep.
    # Through a11y-leg.sh like every other leg in this block.
    run "$proto" save-c env KAYA_SELFTEST=save \
        tools/linux/a11y-leg.sh /tmp/c-guests/save
    run "$proto" save-java env KAYA_SELFTEST=save KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" background-python env KAYA_SELFTEST=background KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/background.py
    run "$proto" background-js env KAYA_SELFTEST=background KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/background.ts
    run "$proto" background-go env KAYA_SELFTEST=background \
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" background-csharp env KAYA_SELFTEST=background KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" background-ocaml env KAYA_SELFTEST=background KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/background.exe
    run "$proto" background-haskell env KAYA_SELFTEST=background \
        tools/linux/a11y-leg.sh "$(hs_bin background)"
    run "$proto" background-java env KAYA_SELFTEST=background KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" background-c env KAYA_SELFTEST=background \
        tools/linux/a11y-leg.sh /tmp/c-guests/background
    # Through a11y-leg.sh: the scene asserts the REAL accessibility tree,
    # and on GTK that read is AT-SPI.
    run "$proto" split-rust env KAYA_SELFTEST=split \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/split"
    run "$proto" split-python env KAYA_SELFTEST=split KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/split.py
    run "$proto" split-js env KAYA_SELFTEST=split KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/split.ts
    run "$proto" split-go env KAYA_SELFTEST=split \
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" split-csharp env KAYA_SELFTEST=split KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" split-ocaml env KAYA_SELFTEST=split KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/split.exe
    run "$proto" split-haskell env KAYA_SELFTEST=split \
        tools/linux/a11y-leg.sh "$(hs_bin split)"
    run "$proto" split-java env KAYA_SELFTEST=split KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    # listdetail runs the SPLIT guests: a scene selects a SCRIPT, never
    # an app. panes is the THREE-pane ceiling on the nested split views
    # (docs/multicolumn-plan.md). Both through a11y-leg.sh.
    run "$proto" panes-rust env KAYA_SELFTEST=panes \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/panes"
    run "$proto" panes-python env KAYA_SELFTEST=panes KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/panes.py
    run "$proto" panes-js env KAYA_SELFTEST=panes KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/panes.ts
    run "$proto" panes-go env KAYA_SELFTEST=panes \
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" panes-csharp env KAYA_SELFTEST=panes KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" panes-ocaml env KAYA_SELFTEST=panes KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/panes.exe
    run "$proto" panes-haskell env KAYA_SELFTEST=panes \
        tools/linux/a11y-leg.sh "$(hs_bin panes)"
    run "$proto" panes-java env KAYA_SELFTEST=panes KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" listdetail-rust env KAYA_SELFTEST=listdetail \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/split"
    run "$proto" listdetail-python env KAYA_SELFTEST=listdetail KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/split.py
    run "$proto" listdetail-js env KAYA_SELFTEST=listdetail KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/split.ts
    run "$proto" listdetail-go env KAYA_SELFTEST=listdetail \
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" listdetail-csharp env KAYA_SELFTEST=listdetail KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" listdetail-ocaml env KAYA_SELFTEST=listdetail KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/split.exe
    run "$proto" listdetail-haskell env KAYA_SELFTEST=listdetail \
        tools/linux/a11y-leg.sh "$(hs_bin split)"
    run "$proto" listdetail-java env KAYA_SELFTEST=listdetail KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" nav-python env KAYA_SELFTEST=nav KAYA_LIB="$LIB" \
        python3 guests/python/nav.py
    run "$proto" nav-js env KAYA_SELFTEST=nav KAYA_LIB="$LIB" \
        node guests/js/nav.ts
    run "$proto" nav-go env KAYA_SELFTEST=nav /tmp/go-guests/kaya-go
    run "$proto" nav-csharp env KAYA_SELFTEST=nav KAYA_LIB="$LIB" \
        dotnet exec "$CS_GUEST"
    run "$proto" nav-ocaml env KAYA_SELFTEST=nav KAYA_LIB="$LIB" _build-linux/default/guests/ocaml/nav.exe
    run "$proto" nav-haskell env KAYA_SELFTEST=nav "$(hs_bin nav)"
    run "$proto" nav-java env KAYA_SELFTEST=nav KAYA_LIB="$LIB" \
        java -cp /tmp/java-guests dev.kaya.guests.Main
    # The table scene (docs/tables-plan.md).
    run "$proto" table-rust env KAYA_SELFTEST=table "$CARGO_TARGET_DIR/debug/examples/table"
    run "$proto" table-python env KAYA_SELFTEST=table KAYA_LIB="$LIB" \
        python3 guests/python/table.py
    run "$proto" table-js env KAYA_SELFTEST=table KAYA_LIB="$LIB" \
        node guests/js/table.ts
    run "$proto" table-go env KAYA_SELFTEST=table /tmp/go-guests/kaya-go
    run "$proto" table-csharp env KAYA_SELFTEST=table KAYA_LIB="$LIB" \
        dotnet exec "$CS_GUEST"
    run "$proto" table-ocaml env KAYA_SELFTEST=table KAYA_LIB="$LIB" _build-linux/default/guests/ocaml/table.exe
    run "$proto" table-haskell env KAYA_SELFTEST=table "$(hs_bin table)"
    run "$proto" table-java env KAYA_SELFTEST=table KAYA_LIB="$LIB" \
        java -cp /tmp/java-guests dev.kaya.guests.Main
    # ROW WINDOWING'S CONFORMANCE SCENE (docs/virtualization-plan.md
    # §6.3). RUST ALONE, and compiled: it is the one windowing scene the
    # mobile lanes can run too.
    run "$proto" windowed-rust env KAYA_SELFTEST=windowed \
        "$CARGO_TARGET_DIR/debug/examples/windowed"
    # A row wider than its window (docs/flex-shrink-plan.md §6).
    run "$proto" flexshrink-rust env KAYA_SELFTEST=flexshrink \
        "$CARGO_TARGET_DIR/debug/examples/flexshrink"
    run "$proto" listrow-rust env KAYA_SELFTEST=listrow \
        "$CARGO_TARGET_DIR/debug/examples/listrow"
    run "$proto" stampbefore-rust env KAYA_SELFTEST=stampbefore \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/stampbefore"
    run "$proto" mountfocus-rust env KAYA_SELFTEST=mountfocus \
        "$CARGO_TARGET_DIR/debug/examples/mountfocus"
    # The platform tints, light and dark (docs/tints-plan.md).
    run "$proto" tints-rust env KAYA_SELFTEST=tints \
        "$CARGO_TARGET_DIR/debug/examples/tints"
    run "$proto" tintsdark-rust env KAYA_APPEARANCE=dark KAYA_SELFTEST=tints \
        "$CARGO_TARGET_DIR/debug/examples/tints"
    # A symbol on its own (docs/looks-plan.md §3.1).
    run "$proto" icons-rust env KAYA_SELFTEST=icons \
        "$CARGO_TARGET_DIR/debug/examples/icons"
    # Views over views (docs/layering-plan.md LY13) in every language, and
    # in Arabic.
    run "$proto" layers-rust env KAYA_SELFTEST=layers \
        "$CARGO_TARGET_DIR/debug/examples/layers"
    run "$proto" layers-python env KAYA_SELFTEST=layers KAYA_LIB="$LIB" python3 guests/python/layers.py
    run "$proto" layers-js env KAYA_SELFTEST=layers KAYA_LIB="$LIB" node guests/js/layers.ts
    run "$proto" layers-go env KAYA_SELFTEST=layers /tmp/go-guests/kaya-go
    run "$proto" layers-csharp env KAYA_SELFTEST=layers KAYA_LIB="$LIB" dotnet exec "$CS_GUEST"
    run "$proto" layers-ocaml env KAYA_SELFTEST=layers KAYA_LIB="$LIB" \
        _build-linux/default/guests/ocaml/layers.exe
    run "$proto" layers-haskell env KAYA_SELFTEST=layers "$(hs_bin layers)"
    run "$proto" layers-java env KAYA_SELFTEST=layers KAYA_LIB="$LIB" \
        java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" layers-c env KAYA_SELFTEST=layers /tmp/c-guests/layers
    run "$proto" layersrtl-rust env KAYA_LOCALE=ar-EG KAYA_SELFTEST=layersrtl \
        "$CARGO_TARGET_DIR/debug/examples/layers"
    run "$proto" layersdark-rust env KAYA_APPEARANCE=dark KAYA_SELFTEST=layers \
        "$CARGO_TARGET_DIR/debug/examples/layers"
    # THE CLOSED-APP CLICK'S DOOR ON THIS LANE (docs/tasks-s9-plan.md R6):
    # the tasks scene's `relaunch` is answered by the daemon's ActionInvoked,
    # which xdg-desktop-portal-gtk reads as the notification's `app.`-prefixed
    # default action and turns into org.freedesktop.Application.ActivateAction
    # on the app's own bus name — D-Bus activation then starts the app through
    # the service file the desktop entry's arm installs. Driven by
    # tools/linux/act2.py from inside tools/linux/notify-leg.sh, which owns
    # the bus and the recorder; nothing here starts a process.
    export RELAUNCH_DOOR_TASKS=portal-action
    # THE TASK MANAGER, a RUST app by design (docs/tasks-plan.md §0).
    # THROUGH a11y-leg.sh: the Details form's pickers are read by their
    # accessible names (docs/forms-plan.md §4). AND THROUGH notify-leg.sh
    # since S3: a reminder IS a notification (N7), so this leg needs the
    # desktop half too — one session, made by the outer script and reused
    # by the inner one.
    run "$proto" tasks-rust env KAYA_SELFTEST=tasks \
        tools/linux/notify-leg.sh portal \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/tasks"
    # The task manager in Arabic (docs/compliance-plan.md §6): the SAME
    # guest under the locale knob, no notification and no drag.
    run "$proto" tasksrtl-rust env KAYA_LOCALE=ar-EG KAYA_SELFTEST=tasksrtl \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/tasks"
    # At twice the text size (docs/compliance-plan.md §2.1): the knob is the
    # xft dpi GNOME's own setting writes.
    run "$proto" tasksbig-rust env KAYA_TEXT_SCALE=2 KAYA_SELFTEST=tasksbig \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/tasks"
    # WHAT SURVIVES A RELAUNCH (docs/tasks-s4-plan.md §4), the SAME guest
    # under its own scene: the door here is the plain one — the app's
    # desktop entry through tools/linux/launch-entry.py, with nothing
    # pending — so this leg names its own door and tools/linux/persist-leg.py
    # pushes it.
    # No a11y bus: the scene asserts no `expect_ax`.
    export RELAUNCH_DOOR_TASKSPERSIST=launch
    run "$proto" taskspersist-rust env KAYA_SELFTEST=taskspersist \
        python3 tools/linux/persist-leg.py \
        "$CARGO_TARGET_DIR/debug/examples/tasks"
    # THE APP LINK SCENE (docs/app-links-plan.md §4), the SAME guest under
    # its own scene: act one opens links WARM through
    # `g_app_info_launch_default_for_uri` from inside the process, and the
    # door for act two is `gio open` with nothing running — D-Bus
    # activation through the service file the desktop entry's arm
    # installs, 44-49ms, measured 2026-09-09. NOT `xdg-open`: it is absent
    # from this image, ignores DBusActivatable, and blocks for the whole
    # lifetime of the app it starts. tools/linux/link-leg.py owns the XDG
    # home, the registration and the bus.
    export RELAUNCH_DOOR_LINKS=link
    run "$proto" links-rust env KAYA_SELFTEST=links \
        python3 tools/linux/link-leg.py \
        "$CARGO_TARGET_DIR/debug/examples/tasks"
    # THE NOTIFICATION SCENE (docs/tasks-s3-plan.md §5), ONCE PER ROUTE the
    # ruled floor allows — the portal, and GNOME's own org.gtk.Notifications
    # — because kaya's decision has two arms and a lane that ran one of them
    # twice would leave the other unmeasured. Each leg builds its own
    # desktop: a session bus, the recording daemon that IS the platform's
    # list here, the portal (or a bus without one), the two activation files
    # and a recording session scheduler (tools/linux/notify-leg.sh).
    run "$proto" notify-rust env KAYA_SELFTEST=notify \
        tools/linux/notify-leg.sh portal "$CARGO_TARGET_DIR/debug/examples/notify"
    run "$proto" notifygnome-rust env KAYA_SELFTEST=notify \
        tools/linux/notify-leg.sh gnome "$CARGO_TARGET_DIR/debug/examples/notify"
    # The app's icon badge (docs/app-badge-plan.md): the LauncherEntry signal
    # on the leg's own session bus, with a notification beside it.
    run "$proto" badge-rust env KAYA_SELFTEST=badge \
        tools/linux/notify-leg.sh portal "$CARGO_TARGET_DIR/debug/examples/badge"
    # The emoji button (docs/emoji-picker-plan.md): GtkEmojiChooser.
    run "$proto" emoji-rust env KAYA_SELFTEST=emoji "$CARGO_TARGET_DIR/debug/examples/emoji"
    # THE SECURE FIELD (docs/secure-entry-plan.md), through a11y-leg.sh: its
    # masked read and expect_ax are the AT-SPI bus's.
    run "$proto" secure-rust env KAYA_SELFTEST=secure \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/secure"
    run "$proto" secure-python env KAYA_SELFTEST=secure KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/secure.py
    run "$proto" secure-js env KAYA_SELFTEST=secure KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/secure.ts
    run "$proto" secure-go env KAYA_SELFTEST=secure \
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" secure-csharp env KAYA_SELFTEST=secure KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" secure-ocaml env KAYA_SELFTEST=secure KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/secure.exe
    run "$proto" secure-haskell env KAYA_SELFTEST=secure \
        tools/linux/a11y-leg.sh "$(hs_bin secure)"
    run "$proto" secure-java env KAYA_SELFTEST=secure KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    # THE REVEAL TOGGLE (docs/reveal-plan.md), through a11y-leg.sh: both
    # counts are the AT-SPI bus's.
    run "$proto" reveal-rust env KAYA_SELFTEST=reveal \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/reveal"
    run "$proto" reveal-python env KAYA_SELFTEST=reveal KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/reveal.py
    run "$proto" reveal-js env KAYA_SELFTEST=reveal KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/reveal.ts
    run "$proto" reveal-go env KAYA_SELFTEST=reveal \
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" reveal-csharp env KAYA_SELFTEST=reveal KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" reveal-ocaml env KAYA_SELFTEST=reveal KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/reveal.exe
    run "$proto" reveal-haskell env KAYA_SELFTEST=reveal \
        tools/linux/a11y-leg.sh "$(hs_bin reveal)"
    run "$proto" reveal-java env KAYA_SELFTEST=reveal KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    # THE CODE SURFACE (docs/code-surface-plan.md §5): the gutter, the face,
    # the family list and the scale, and at twice the user's text size.
    run "$proto" codesurface-rust env KAYA_SELFTEST=codesurface \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/codesurface"
    run "$proto" codesurface-python env KAYA_SELFTEST=codesurface KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/codesurface.py
    run "$proto" codesurface-js env KAYA_SELFTEST=codesurface KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/codesurface.ts
    run "$proto" codesurface-go env KAYA_SELFTEST=codesurface \
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" codesurface-csharp env KAYA_SELFTEST=codesurface KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" codesurface-ocaml env KAYA_SELFTEST=codesurface KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/codesurface.exe
    run "$proto" codesurface-haskell env KAYA_SELFTEST=codesurface \
        tools/linux/a11y-leg.sh "$(hs_bin codesurface)"
    run "$proto" codesurface-java env KAYA_SELFTEST=codesurface KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" codesurfacebig-rust env KAYA_TEXT_SCALE=2 KAYA_SELFTEST=codesurfacebig \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/codesurface"
    # THE FONT PICKER (docs/font-picker-plan.md §7): the faces, Bold and Italic
    # over Light, and GtkFontDialog's code fonts.
    run "$proto" fontpick-rust env KAYA_SELFTEST=fontpick \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/fontpick"
    run "$proto" fontpick-python env KAYA_SELFTEST=fontpick KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/fontpick.py
    run "$proto" fontpick-js env KAYA_SELFTEST=fontpick KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/fontpick.ts
    run "$proto" fontpick-go env KAYA_SELFTEST=fontpick \
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" fontpick-csharp env KAYA_SELFTEST=fontpick KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" fontpick-ocaml env KAYA_SELFTEST=fontpick KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/fontpick.exe
    run "$proto" fontpick-haskell env KAYA_SELFTEST=fontpick \
        tools/linux/a11y-leg.sh "$(hs_bin fontpick)"
    run "$proto" fontpick-java env KAYA_SELFTEST=fontpick KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    # THE SEGMENTED CONTROL (docs/segmented-plan.md), through a11y-leg.sh for
    # its expect_ax.
    run "$proto" segmented-rust env KAYA_SELFTEST=segmented \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/segmented"
    run "$proto" segmented-python env KAYA_SELFTEST=segmented KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/segmented.py
    run "$proto" segmented-js env KAYA_SELFTEST=segmented KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/segmented.ts
    run "$proto" segmented-go env KAYA_SELFTEST=segmented \
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" segmented-csharp env KAYA_SELFTEST=segmented KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" segmented-ocaml env KAYA_SELFTEST=segmented KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/segmented.exe
    run "$proto" segmented-haskell env KAYA_SELFTEST=segmented \
        tools/linux/a11y-leg.sh "$(hs_bin segmented)"
    run "$proto" segmented-java env KAYA_SELFTEST=segmented KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" segmented-c env KAYA_SELFTEST=segmented \
        tools/linux/a11y-leg.sh /tmp/c-guests/segmented
    # THE TOAST (docs/toast-plan.md), through a11y-leg.sh for its
    # expect_toast_announced.
    run "$proto" toast-rust env KAYA_SELFTEST=toast \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/toast"
    run "$proto" toast-python env KAYA_SELFTEST=toast KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/toast.py
    run "$proto" toast-js env KAYA_SELFTEST=toast KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/toast.ts
    run "$proto" toast-go env KAYA_SELFTEST=toast \
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" toast-csharp env KAYA_SELFTEST=toast KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" toast-ocaml env KAYA_SELFTEST=toast KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/toast.exe
    run "$proto" toast-haskell env KAYA_SELFTEST=toast \
        tools/linux/a11y-leg.sh "$(hs_bin toast)"
    run "$proto" toast-java env KAYA_SELFTEST=toast KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" toast-c env KAYA_SELFTEST=toast \
        tools/linux/a11y-leg.sh /tmp/c-guests/toast
    # THE EXPANDER (docs/expander-plan.md), through a11y-leg.sh: the header's
    # expanded state is read off the bus.
    run "$proto" expander-rust env KAYA_SELFTEST=expander \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/expander"
    run "$proto" expander-python env KAYA_SELFTEST=expander KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/expander.py
    run "$proto" expander-js env KAYA_SELFTEST=expander KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/expander.ts
    run "$proto" expander-go env KAYA_SELFTEST=expander \
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" expander-csharp env KAYA_SELFTEST=expander KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" expander-ocaml env KAYA_SELFTEST=expander KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/expander.exe
    run "$proto" expander-haskell env KAYA_SELFTEST=expander \
        tools/linux/a11y-leg.sh "$(hs_bin expander)"
    run "$proto" expander-java env KAYA_SELFTEST=expander KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" expander-c env KAYA_SELFTEST=expander \
        tools/linux/a11y-leg.sh /tmp/c-guests/expander
    # THE SAFE AREA (docs/safe-area-plan.md A3, A13): `bleed` past kaya's
    # inset on a desktop with no safe area.
    run "$proto" safearea-rust env KAYA_SELFTEST=safearea "$CARGO_TARGET_DIR/debug/examples/safearea"
    run "$proto" safearea-python env KAYA_SELFTEST=safearea KAYA_LIB="$LIB" python3 guests/python/safearea.py
    run "$proto" safearea-js env KAYA_SELFTEST=safearea KAYA_LIB="$LIB" node guests/js/safearea.ts
    run "$proto" safearea-go env KAYA_SELFTEST=safearea /tmp/go-guests/kaya-go
    run "$proto" safearea-csharp env KAYA_SELFTEST=safearea KAYA_LIB="$LIB" dotnet exec "$CS_GUEST"
    run "$proto" safearea-ocaml env KAYA_SELFTEST=safearea KAYA_LIB="$LIB" _build-linux/default/guests/ocaml/safearea.exe
    run "$proto" safearea-haskell env KAYA_SELFTEST=safearea "$(hs_bin safearea)"
    run "$proto" safearea-java env KAYA_SELFTEST=safearea KAYA_LIB="$LIB" java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" safearea-c env KAYA_SELFTEST=safearea /tmp/c-guests/safearea
    # NETWORK IMAGES (docs/network-images-plan.md §5): the affordance scene
    # through a11y-leg.sh for its expect_ax, and the helper against the media
    # server this runner starts (KAYA_MEDIA_URL).
    run "$proto" netimage-rust env KAYA_SELFTEST=netimage \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/netimage"
    run "$proto" netimage_http-rust env KAYA_SELFTEST=netimage_http "$CARGO_TARGET_DIR/debug/examples/netimage_http"
    run "$proto" netimage-python env KAYA_SELFTEST=netimage KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/netimage.py
    run "$proto" netimage-js env KAYA_SELFTEST=netimage KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/netimage.ts
    run "$proto" netimage-go env KAYA_SELFTEST=netimage \
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" netimage-csharp env KAYA_SELFTEST=netimage KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" netimage-ocaml env KAYA_SELFTEST=netimage KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/netimage.exe
    run "$proto" netimage-haskell env KAYA_SELFTEST=netimage \
        tools/linux/a11y-leg.sh "$(hs_bin netimage)"
    run "$proto" netimage-java env KAYA_SELFTEST=netimage KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" netimage-c env KAYA_SELFTEST=netimage \
        tools/linux/a11y-leg.sh /tmp/c-guests/netimage
    run "$proto" netimage_http-python env KAYA_SELFTEST=netimage_http KAYA_LIB="$LIB" python3 guests/python/netimage_http.py
    run "$proto" netimage_http-js env KAYA_SELFTEST=netimage_http KAYA_LIB="$LIB" node guests/js/netimage_http.ts
    run "$proto" netimage_http-go env KAYA_SELFTEST=netimage_http /tmp/go-guests/kaya-go
    run "$proto" netimage_http-csharp env KAYA_SELFTEST=netimage_http KAYA_LIB="$LIB" dotnet exec "$CS_GUEST"
    run "$proto" netimage_http-ocaml env KAYA_SELFTEST=netimage_http KAYA_LIB="$LIB" \
        _build-linux/default/guests/ocaml/netimage_http.exe
    run "$proto" netimage_http-haskell env KAYA_SELFTEST=netimage_http "$(hs_bin netimage_http)"
    run "$proto" netimage_http-java env KAYA_SELFTEST=netimage_http KAYA_LIB="$LIB" \
        java -cp /tmp/java-guests dev.kaya.guests.Main
    # THE MEDIA PLAYER DEMO (docs/media-player-plan.md M3): python alone by
    # design, against this lane's mirror; through a11y-leg.sh for the cards'
    # expect_ax and expect_selected, and hover moves the leg's own pointer.
    run "$proto" music_home-python env KAYA_IDENTITY="$MUSIC_IDENTITY" KAYA_SELFTEST=music_home KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/music.py
    run "$proto" music_playlist-python env KAYA_IDENTITY="$MUSIC_IDENTITY" KAYA_SELFTEST=music_playlist KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/music.py
    # The sidebar's width on x11 is read against the content's (tools/lib/lanes/linux.py).
    if ! music_header_script="$(python3 tools/linux/scene-mods.py --protocol "$proto" music_header)"; then
        echo "run-suites: the music_header scene's $proto mods were refused (above)" >&2
        exit 1
    fi
    run "$proto" music_header-python env KAYA_IDENTITY="$MUSIC_IDENTITY" KAYA_SELFTEST=music_header \
        KAYA_SELFTEST_SCRIPT="$music_header_script" KAYA_LIB="$LIB" tools/linux/a11y-leg.sh python3 guests/python/music.py
    run "$proto" music_headerdark-python env KAYA_IDENTITY="$MUSIC_IDENTITY" KAYA_APPEARANCE=dark KAYA_SELFTEST=music_header \
        KAYA_SELFTEST_SCRIPT="$music_header_script" KAYA_LIB="$LIB" tools/linux/a11y-leg.sh python3 guests/python/music.py
    run "$proto" music_artist-python env KAYA_IDENTITY="$MUSIC_IDENTITY" KAYA_SELFTEST=music_artist KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/music.py
    run "$proto" music_artistdark-python env KAYA_IDENTITY="$MUSIC_IDENTITY" KAYA_APPEARANCE=dark KAYA_SELFTEST=music_artist \
        KAYA_LIB="$LIB" tools/linux/a11y-leg.sh python3 guests/python/music.py
    run "$proto" music_search-python env KAYA_IDENTITY="$MUSIC_IDENTITY" KAYA_SELFTEST=music_search KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/music.py
    run "$proto" music_context-python env KAYA_IDENTITY="$MUSIC_IDENTITY" KAYA_SELFTEST=music_context KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/music.py
    # The player across a relaunch (docs/restoration-plan.md SR17), through
    # persist-leg's resume door as the restore scenes are.
    export RELAUNCH_DOOR_MUSIC_RESTORE=resume
    run "$proto" music_restore-python env KAYA_IDENTITY="$MUSIC_IDENTITY" KAYA_SELFTEST=music_restore KAYA_LIB="$LIB" \
        python3 tools/linux/persist-leg.py tools/linux/a11y-leg.sh python3 /work/guests/python/music.py
    # The dock and the media session: MPRIS on the leg's own bus (media-leg.sh).
    run "$proto" music_dock-python env KAYA_IDENTITY="$MUSIC_IDENTITY" KAYA_SELFTEST=music_dock KAYA_LIB="$LIB" \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh python3 guests/python/music.py
    run "$proto" music_dockdark-python env KAYA_IDENTITY="$MUSIC_IDENTITY" KAYA_APPEARANCE=dark KAYA_SELFTEST=music_dock \
        KAYA_LIB="$LIB" tools/linux/media-leg.sh tools/linux/a11y-leg.sh python3 guests/python/music.py
    # THE SKIN (docs/styling-pass-plan.md §5): grounds and cards read the
    # accessibility tree (expect_ax, expect_selected), so they run through
    # a11y-leg.sh; hover moves the leg's own pointer (tools/linux/dragdrive.py).
    run "$proto" grounds-rust env KAYA_SELFTEST=grounds \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/grounds"
    run "$proto" grounds-python env KAYA_SELFTEST=grounds KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/grounds.py
    run "$proto" grounds-js env KAYA_SELFTEST=grounds KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/grounds.ts
    run "$proto" grounds-go env KAYA_SELFTEST=grounds tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" grounds-csharp env KAYA_SELFTEST=grounds KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" grounds-ocaml env KAYA_SELFTEST=grounds KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/grounds.exe
    run "$proto" grounds-haskell env KAYA_SELFTEST=grounds tools/linux/a11y-leg.sh "$(hs_bin grounds)"
    run "$proto" grounds-java env KAYA_SELFTEST=grounds KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" grounds-c env KAYA_SELFTEST=grounds tools/linux/a11y-leg.sh /tmp/c-guests/grounds
    # The clamp in the dark (docs/styling-pass-plan.md Y2), the mac lane's
    # groundsdark leg.
    run "$proto" groundsdark-rust env KAYA_APPEARANCE=dark KAYA_SELFTEST=grounds \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/grounds"
    run "$proto" shapes-rust env KAYA_SELFTEST=shapes "$CARGO_TARGET_DIR/debug/examples/shapes"
    run "$proto" shapes-python env KAYA_SELFTEST=shapes KAYA_LIB="$LIB" python3 guests/python/shapes.py
    run "$proto" shapes-js env KAYA_SELFTEST=shapes KAYA_LIB="$LIB" node guests/js/shapes.ts
    run "$proto" shapes-go env KAYA_SELFTEST=shapes /tmp/go-guests/kaya-go
    run "$proto" shapes-csharp env KAYA_SELFTEST=shapes KAYA_LIB="$LIB" dotnet exec "$CS_GUEST"
    run "$proto" shapes-ocaml env KAYA_SELFTEST=shapes KAYA_LIB="$LIB" \
        _build-linux/default/guests/ocaml/shapes.exe
    run "$proto" shapes-haskell env KAYA_SELFTEST=shapes "$(hs_bin shapes)"
    run "$proto" shapes-java env KAYA_SELFTEST=shapes KAYA_LIB="$LIB" \
        java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" shapes-c env KAYA_SELFTEST=shapes /tmp/c-guests/shapes
    run "$proto" cards-rust env KAYA_SELFTEST=cards \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/cards"
    run "$proto" cards-python env KAYA_SELFTEST=cards KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/cards.py
    run "$proto" cards-js env KAYA_SELFTEST=cards KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/cards.ts
    run "$proto" cards-go env KAYA_SELFTEST=cards tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" cards-csharp env KAYA_SELFTEST=cards KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" cards-ocaml env KAYA_SELFTEST=cards KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/cards.exe
    run "$proto" cards-haskell env KAYA_SELFTEST=cards tools/linux/a11y-leg.sh "$(hs_bin cards)"
    run "$proto" cards-java env KAYA_SELFTEST=cards KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" cards-c env KAYA_SELFTEST=cards tools/linux/a11y-leg.sh /tmp/c-guests/cards
    # The macOS native table's keyboard is cut here (tools/lib/lanes/linux.py).
    if ! tracks_script="$(python3 tools/linux/scene-mods.py tracks)"; then
        echo "run-suites: the tracks scene's Linux cut was refused (above)" >&2
        exit 1
    fi
    run "$proto" tracks-rust env KAYA_SELFTEST=tracks KAYA_SELFTEST_SCRIPT="$tracks_script" \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/tracks"
    run "$proto" tracks-python env KAYA_SELFTEST=tracks KAYA_SELFTEST_SCRIPT="$tracks_script" KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/tracks.py
    run "$proto" tracks-js env KAYA_SELFTEST=tracks KAYA_SELFTEST_SCRIPT="$tracks_script" KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/tracks.ts
    run "$proto" tracks-go env KAYA_SELFTEST=tracks KAYA_SELFTEST_SCRIPT="$tracks_script" tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" tracks-csharp env KAYA_SELFTEST=tracks KAYA_SELFTEST_SCRIPT="$tracks_script" KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" tracks-ocaml env KAYA_SELFTEST=tracks KAYA_SELFTEST_SCRIPT="$tracks_script" KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/tracks.exe
    run "$proto" tracks-haskell env KAYA_SELFTEST=tracks KAYA_SELFTEST_SCRIPT="$tracks_script" tools/linux/a11y-leg.sh "$(hs_bin tracks)"
    run "$proto" tracks-java env KAYA_SELFTEST=tracks KAYA_SELFTEST_SCRIPT="$tracks_script" KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" tracks-c env KAYA_SELFTEST=tracks KAYA_SELFTEST_SCRIPT="$tracks_script" tools/linux/a11y-leg.sh /tmp/c-guests/tracks
    run "$proto" dock-rust env KAYA_SELFTEST=dock "$CARGO_TARGET_DIR/debug/examples/dock"
    run "$proto" dock-python env KAYA_SELFTEST=dock KAYA_LIB="$LIB" python3 guests/python/dock.py
    run "$proto" dock-js env KAYA_SELFTEST=dock KAYA_LIB="$LIB" node guests/js/dock.ts
    run "$proto" dock-go env KAYA_SELFTEST=dock /tmp/go-guests/kaya-go
    run "$proto" dock-csharp env KAYA_SELFTEST=dock KAYA_LIB="$LIB" dotnet exec "$CS_GUEST"
    run "$proto" dock-ocaml env KAYA_SELFTEST=dock KAYA_LIB="$LIB" _build-linux/default/guests/ocaml/dock.exe
    run "$proto" dock-haskell env KAYA_SELFTEST=dock "$(hs_bin dock)"
    run "$proto" dock-java env KAYA_SELFTEST=dock KAYA_LIB="$LIB" \
        java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" dock-c env KAYA_SELFTEST=dock /tmp/c-guests/dock
    # The content type (docs/autofill-plan.md), read off the GtkText.
    run "$proto" autofill-rust env KAYA_SELFTEST=autofill "$CARGO_TARGET_DIR/debug/examples/autofill"
    run "$proto" autofill-python env KAYA_SELFTEST=autofill KAYA_LIB="$LIB" python3 guests/python/autofill.py
    run "$proto" autofill-js env KAYA_SELFTEST=autofill KAYA_LIB="$LIB" node guests/js/autofill.ts
    run "$proto" autofill-go env KAYA_SELFTEST=autofill /tmp/go-guests/kaya-go
    run "$proto" autofill-csharp env KAYA_SELFTEST=autofill KAYA_LIB="$LIB" dotnet exec "$CS_GUEST"
    run "$proto" autofill-ocaml env KAYA_SELFTEST=autofill KAYA_LIB="$LIB" \
        _build-linux/default/guests/ocaml/autofill.exe
    run "$proto" autofill-haskell env KAYA_SELFTEST=autofill "$(hs_bin autofill)"
    run "$proto" autofill-java env KAYA_SELFTEST=autofill KAYA_LIB="$LIB" \
        java -cp /tmp/java-guests dev.kaya.guests.Main
    # THE FLOOR'S OTHER HALF, which no shared scene can assert: on a bus
    # with a plain freedesktop daemon and no registry at all, kaya posts
    # NOTHING and answers the guest `refused` (docs/tasks-s3-plan.md §0's
    # regime 3, ruled 2026-09-07). A witness leg with its own script, the
    # dragwitness shape.
    run "$proto" notifyrefusal-rust \
        tools/linux/notify-refusal-leg.py "$CARGO_TARGET_DIR/debug/examples/notify"
    # THE ADAPTIVE SCENE (docs/adaptive-layout-plan.md §2).
    run "$proto" adaptive-rust env KAYA_SELFTEST=adaptive \
        "$CARGO_TARGET_DIR/debug/examples/adaptive"
    run "$proto" adaptive-python env KAYA_SELFTEST=adaptive KAYA_LIB="$LIB" \
        python3 guests/python/adaptive.py
    run "$proto" adaptive-js env KAYA_SELFTEST=adaptive KAYA_LIB="$LIB" \
        node guests/js/adaptive.ts
    run "$proto" adaptive-go env KAYA_SELFTEST=adaptive /tmp/go-guests/kaya-go
    run "$proto" adaptive-csharp env KAYA_SELFTEST=adaptive KAYA_LIB="$LIB" \
        dotnet exec "$CS_GUEST"
    run "$proto" adaptive-ocaml env KAYA_SELFTEST=adaptive KAYA_LIB="$LIB" \
        _build-linux/default/guests/ocaml/adaptive.exe
    run "$proto" adaptive-haskell env KAYA_SELFTEST=adaptive "$(hs_bin adaptive)"
    run "$proto" adaptive-java env KAYA_SELFTEST=adaptive KAYA_LIB="$LIB" \
        java -cp /tmp/java-guests dev.kaya.guests.Main
    # THE CANVAS SCENE (docs/canvas-plan.md): the core rasterizes and
    # this backend blits a GdkMemoryTexture, so a leg that disagrees with
    # the shared frozen hash is a finding about the BLIT, never about the
    # drawing. THROUGH a11y-leg.sh for its closing `expect_ax`;
    # check-steps' ax_bus() holds that rule.
    run "$proto" canvas-rust env KAYA_SELFTEST=canvas \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/canvas"
    # The same script under the other appearance, per-process rather than
    # by moving the container's session preference — which pins nothing,
    # so Adwaita's default is light and every leg before this one ran it
    # (docs/canvas-plan.md phase 4).
    run "$proto" canvasdark-rust env KAYA_APPEARANCE=dark KAYA_SELFTEST=canvas \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/canvas"
    # THE SIZE-POLICY SCENE (docs/canvas-plan.md §3.2.1). NO a11y-leg.sh:
    # this scene asserts no ax verb, so it needs no session bus.
    run "$proto" sizepolicy-rust env KAYA_SELFTEST=sizepolicy \
        "$CARGO_TARGET_DIR/debug/examples/sizepolicy"
    # THE DRAG-AND-DROP SCENE (docs/dnd-plan.md), nine languages since the
    # bindings sweep. IT POOLS LIKE EVERY OTHER LEG: the `drag` verb
    # injects REAL pointer input, but a leg already claims a SESSION of
    # its own (run_one's lock — one Xvfb, or one sway, per pool slot), so
    # the pointer it moves is that session's and no other leg's.
    run "$proto" dnd-rust env KAYA_SELFTEST=dnd \
        "$CARGO_TARGET_DIR/debug/examples/dnd"
    run "$proto" dnd-python env KAYA_SELFTEST=dnd KAYA_LIB="$LIB" \
        python3 guests/python/dnd.py
    run "$proto" dnd-js env KAYA_SELFTEST=dnd KAYA_LIB="$LIB" \
        node guests/js/dnd.ts
    run "$proto" dnd-go env KAYA_SELFTEST=dnd /tmp/go-guests/kaya-go
    run "$proto" dnd-csharp env KAYA_SELFTEST=dnd KAYA_LIB="$LIB" \
        dotnet exec "$CS_GUEST"
    run "$proto" dnd-ocaml env KAYA_SELFTEST=dnd KAYA_LIB="$LIB" \
        _build-linux/default/guests/ocaml/dnd.exe
    run "$proto" dnd-haskell env KAYA_SELFTEST=dnd "$(hs_bin dnd)"
    run "$proto" dnd-java env KAYA_SELFTEST=dnd KAYA_LIB="$LIB" \
        java -cp /tmp/java-guests dev.kaya.guests.Main
    # THE CROSS-APP WITNESSES (docs/dnd-plan.md D9, §5 step 7): a FOREIGN
    # GTK client — tools/linux/dragwitness.py, which links nothing of
    # kaya's — beside the guest on the leg's own session, with a real
    # pointer walked between the two windows. `out` drags kaya's declared
    # source into the witness and the witness prints what it took; `in`
    # drags the witness's file into kaya's files target, which is the one
    # route through the REAL GtkDropTargetAsync with `local: false` that
    # the in-process `drag_file` verb cannot exercise. Both legs read BOTH
    # ends, and the driver writes the guest's scene itself (its docstring
    # says why it is not a shared one).
    run "$proto" dndwitness-out python3 tools/linux/dragwitness-leg.py "$proto" out \
        "$CARGO_TARGET_DIR/debug/examples/dnd"
    run "$proto" dndwitness-in python3 tools/linux/dragwitness-leg.py "$proto" in \
        "$CARGO_TARGET_DIR/debug/examples/dnd"
    # THE PICKERS SCENE (docs/datetime-plan.md). GTK ships no date and no
    # time control, so this backend composes both (§0) and the scene reads
    # the CONTROL back with expect_picker (D8). THROUGH a11y-leg.sh for its
    # two closing `expect_ax` lines; check-steps' ax_bus() holds that rule.
    run "$proto" pickers-rust env KAYA_SELFTEST=pickers \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/pickers"
    run "$proto" pickers-python env KAYA_SELFTEST=pickers KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/pickers.py
    run "$proto" pickers-js env KAYA_SELFTEST=pickers KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/pickers.ts
    run "$proto" pickers-go env KAYA_SELFTEST=pickers \
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" pickers-csharp env KAYA_SELFTEST=pickers KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" pickers-ocaml env KAYA_SELFTEST=pickers KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/pickers.exe
    run "$proto" pickers-haskell env KAYA_SELFTEST=pickers \
        tools/linux/a11y-leg.sh "$(hs_bin pickers)"
    run "$proto" pickers-java env KAYA_SELFTEST=pickers KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    # THE SLIDERS SCENE (docs/slider-plan.md). GTK quantizes no drag and
    # has no drag-finished signal, so the arm snaps in its commit path and
    # reads the release off the raw event stream (S1, S2). THROUGH
    # a11y-leg.sh for the closing `expect_ax`; check-steps' ax_bus() holds
    # that rule.
    run "$proto" sliders-rust env KAYA_SELFTEST=sliders \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/sliders"
    run "$proto" sliders-python env KAYA_SELFTEST=sliders KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/sliders.py
    run "$proto" sliders-js env KAYA_SELFTEST=sliders KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/sliders.ts
    run "$proto" sliders-go env KAYA_SELFTEST=sliders \
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" sliders-csharp env KAYA_SELFTEST=sliders KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" sliders-ocaml env KAYA_SELFTEST=sliders KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/sliders.exe
    run "$proto" sliders-haskell env KAYA_SELFTEST=sliders \
        tools/linux/a11y-leg.sh "$(hs_bin sliders)"
    run "$proto" sliders-java env KAYA_SELFTEST=sliders KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" sheet-rust env KAYA_SELFTEST=sheet \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/sheet"
    # docs/doctabs-plan.md §5: every binding and the C floor.
    run "$proto" doctabs-rust env KAYA_SELFTEST=doctabs \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/doctabs"
    run "$proto" doctabs-python env KAYA_SELFTEST=doctabs KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/doctabs.py
    run "$proto" doctabs-js env KAYA_SELFTEST=doctabs KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/doctabs.ts
    run "$proto" doctabs-go env KAYA_SELFTEST=doctabs \
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" doctabs-csharp env KAYA_SELFTEST=doctabs KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" doctabs-ocaml env KAYA_SELFTEST=doctabs KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/doctabs.exe
    run "$proto" doctabs-haskell env KAYA_SELFTEST=doctabs \
        tools/linux/a11y-leg.sh "$(hs_bin doctabs)"
    run "$proto" doctabs-java env KAYA_SELFTEST=doctabs KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" doctabs-c env KAYA_SELFTEST=doctabs \
        tools/linux/a11y-leg.sh /tmp/c-guests/doctabs
    # THE FORMATTER DOOR AND THE CATALOG under three locales
    # (docs/compliance-plan.md §6): the knob installs the generated locale
    # (tools/linux/Dockerfile) and the reads ask glibc and GTK back.
    run "$proto" format-rust env KAYA_SELFTEST=format \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/format"
    run "$proto" formatde-rust env KAYA_LOCALE=de-DE KAYA_SELFTEST=formatde \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/format"
    run "$proto" formatar-rust env KAYA_LOCALE=ar-EG KAYA_SELFTEST=formatar \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/format"
    run "$proto" formatbig-rust env KAYA_TEXT_SCALE=2 KAYA_SELFTEST=formatbig \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/format"
    # THE USER'S 24-HOUR SETTING (docs/compliance-plan.md §4): GNOME's own
    # clock-format key, which the glibc arm reads first, through GIO's
    # keyfile backend over tools/linux/clock24 — the image's dconf answers
    # 12h with no daemon to write to (measured 2026-09-24).
    run "$proto" clock24-rust env GSETTINGS_BACKEND=keyfile \
        XDG_CONFIG_HOME="$(clock24_config_home "$proto")" KAYA_SELFTEST=clock24 \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/format"
    # The eight bindings' format guests under the same three locales
    # (docs/compliance-plan.md §6): nine spellings, one door.
    run "$proto" format-python env KAYA_SELFTEST=format KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/format.py
    run "$proto" format-js env KAYA_SELFTEST=format KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/format.ts
    run "$proto" format-go env KAYA_SELFTEST=format\
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" format-csharp env KAYA_SELFTEST=format KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" format-ocaml env KAYA_SELFTEST=format KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/format.exe
    run "$proto" format-haskell env KAYA_SELFTEST=format\
        tools/linux/a11y-leg.sh "$(hs_bin format)"
    run "$proto" format-java env KAYA_SELFTEST=format KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" formatde-python env KAYA_LOCALE=de-DE KAYA_SELFTEST=formatde KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/format.py
    run "$proto" formatde-js env KAYA_LOCALE=de-DE KAYA_SELFTEST=formatde KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/format.ts
    run "$proto" formatde-go env KAYA_LOCALE=de-DE KAYA_SELFTEST=formatde\
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" formatde-csharp env KAYA_LOCALE=de-DE KAYA_SELFTEST=formatde KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" formatde-ocaml env KAYA_LOCALE=de-DE KAYA_SELFTEST=formatde KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/format.exe
    run "$proto" formatde-haskell env KAYA_LOCALE=de-DE KAYA_SELFTEST=formatde\
        tools/linux/a11y-leg.sh "$(hs_bin format)"
    run "$proto" formatde-java env KAYA_LOCALE=de-DE KAYA_SELFTEST=formatde KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" formatar-python env KAYA_LOCALE=ar-EG KAYA_SELFTEST=formatar KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/format.py
    run "$proto" formatar-js env KAYA_LOCALE=ar-EG KAYA_SELFTEST=formatar KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/format.ts
    run "$proto" formatar-go env KAYA_LOCALE=ar-EG KAYA_SELFTEST=formatar\
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" formatar-csharp env KAYA_LOCALE=ar-EG KAYA_SELFTEST=formatar KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" formatar-ocaml env KAYA_LOCALE=ar-EG KAYA_SELFTEST=formatar KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/format.exe
    run "$proto" formatar-haskell env KAYA_LOCALE=ar-EG KAYA_SELFTEST=formatar\
        tools/linux/a11y-leg.sh "$(hs_bin format)"
    run "$proto" formatar-java env KAYA_LOCALE=ar-EG KAYA_SELFTEST=formatar KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" sheet-python env KAYA_SELFTEST=sheet KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/sheet.py
    run "$proto" sheet-js env KAYA_SELFTEST=sheet KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/sheet.ts
    run "$proto" sheet-go env KAYA_SELFTEST=sheet \
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" sheet-csharp env KAYA_SELFTEST=sheet KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" sheet-ocaml env KAYA_SELFTEST=sheet KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/sheet.exe
    run "$proto" sheet-haskell env KAYA_SELFTEST=sheet \
        tools/linux/a11y-leg.sh "$(hs_bin sheet)"
    run "$proto" sheet-java env KAYA_SELFTEST=sheet KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" tooltips-rust env KAYA_SELFTEST=tooltips \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/tooltips"
    # THE SEARCH FIELD (docs/search-plan.md). THROUGH a11y-leg.sh: the scene
    # closes on expect_ax, which reads the AT-SPI bus.
    run "$proto" search-rust env KAYA_SELFTEST=search \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/search"
    run "$proto" search-python env KAYA_SELFTEST=search KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/search.py
    run "$proto" search-js env KAYA_SELFTEST=search KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/search.ts
    run "$proto" search-go env KAYA_SELFTEST=search \
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" search-csharp env KAYA_SELFTEST=search KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" search-ocaml env KAYA_SELFTEST=search KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/search.exe
    run "$proto" search-haskell env KAYA_SELFTEST=search \
        tools/linux/a11y-leg.sh "$(hs_bin search)"
    run "$proto" search-java env KAYA_SELFTEST=search KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    # THE SUBMIT GESTURE (docs/submit-plan.md §5): Return on the three text kinds.
    run "$proto" submit-rust env KAYA_SELFTEST=submit "$CARGO_TARGET_DIR/debug/examples/submit"
    run "$proto" submit-python env KAYA_SELFTEST=submit KAYA_LIB="$LIB" \
        python3 guests/python/submit.py
    run "$proto" submit-js env KAYA_SELFTEST=submit KAYA_LIB="$LIB" \
        node guests/js/submit.ts
    run "$proto" submit-go env KAYA_SELFTEST=submit /tmp/go-guests/kaya-go
    run "$proto" submit-csharp env KAYA_SELFTEST=submit KAYA_LIB="$LIB" \
        dotnet exec "$CS_GUEST"
    run "$proto" submit-ocaml env KAYA_SELFTEST=submit KAYA_LIB="$LIB" _build-linux/default/guests/ocaml/submit.exe
    run "$proto" submit-haskell env KAYA_SELFTEST=submit "$(hs_bin submit)"
    run "$proto" submit-java env KAYA_SELFTEST=submit KAYA_LIB="$LIB" \
        java -cp /tmp/java-guests dev.kaya.guests.Main
    # THE APP'S SCROLL-TO (docs/scroll-to-plan.md §5).
    run "$proto" scrollto-rust env KAYA_SELFTEST=scrollto "$CARGO_TARGET_DIR/debug/examples/scrollto"
    run "$proto" scrollto-python env KAYA_SELFTEST=scrollto KAYA_LIB="$LIB" \
        python3 guests/python/scrollto.py
    run "$proto" scrollto-js env KAYA_SELFTEST=scrollto KAYA_LIB="$LIB" \
        node guests/js/scrollto.ts
    run "$proto" scrollto-go env KAYA_SELFTEST=scrollto /tmp/go-guests/kaya-go
    run "$proto" scrollto-csharp env KAYA_SELFTEST=scrollto KAYA_LIB="$LIB" \
        dotnet exec "$CS_GUEST"
    run "$proto" scrollto-ocaml env KAYA_SELFTEST=scrollto KAYA_LIB="$LIB" _build-linux/default/guests/ocaml/scrollto.exe
    run "$proto" scrollto-haskell env KAYA_SELFTEST=scrollto "$(hs_bin scrollto)"
    run "$proto" scrollto-java env KAYA_SELFTEST=scrollto KAYA_LIB="$LIB" \
        java -cp /tmp/java-guests dev.kaya.guests.Main
    # SESSION RESTORATION (docs/restoration-plan.md SR15): GTK has no rule
    # that tells a continuation from a dismissal, so `relaunch resume` is the
    # app's entry, persist-leg.py's door.
    export RELAUNCH_DOOR_RESTORE=resume
    export RELAUNCH_DOOR_RESTOREDOCS=resume
    export RELAUNCH_DOOR_REFERENCES=resume
    run "$proto" restore-rust env KAYA_SELFTEST=restore \
        python3 tools/linux/persist-leg.py tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/restore"
    run "$proto" restore-python env KAYA_SELFTEST=restore KAYA_LIB="$LIB" \
        python3 tools/linux/persist-leg.py tools/linux/a11y-leg.sh python3 /work/guests/python/restore.py
    run "$proto" restore-js env KAYA_SELFTEST=restore KAYA_LIB="$LIB" \
        python3 tools/linux/persist-leg.py tools/linux/a11y-leg.sh node /work/guests/js/restore.ts
    run "$proto" restore-go env KAYA_SELFTEST=restore \
        python3 tools/linux/persist-leg.py tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" restore-csharp env KAYA_SELFTEST=restore KAYA_LIB="$LIB" \
        python3 tools/linux/persist-leg.py tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" restore-ocaml env KAYA_SELFTEST=restore KAYA_LIB="$LIB" \
        python3 tools/linux/persist-leg.py tools/linux/a11y-leg.sh /work/_build-linux/default/guests/ocaml/restore.exe
    run "$proto" restore-haskell env KAYA_SELFTEST=restore \
        python3 tools/linux/persist-leg.py tools/linux/a11y-leg.sh "$(hs_bin restore)"
    run "$proto" restore-java env KAYA_SELFTEST=restore KAYA_LIB="$LIB" \
        python3 tools/linux/persist-leg.py tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" restore-c env KAYA_SELFTEST=restore \
        python3 tools/linux/persist-leg.py tools/linux/a11y-leg.sh /tmp/c-guests/restore
    run "$proto" restoredocs-rust env KAYA_SELFTEST=restoredocs \
        python3 tools/linux/persist-leg.py tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/restoredocs"
    run "$proto" restoredocs-python env KAYA_SELFTEST=restoredocs KAYA_LIB="$LIB" \
        python3 tools/linux/persist-leg.py tools/linux/a11y-leg.sh python3 /work/guests/python/restoredocs.py
    run "$proto" restoredocs-js env KAYA_SELFTEST=restoredocs KAYA_LIB="$LIB" \
        python3 tools/linux/persist-leg.py tools/linux/a11y-leg.sh node /work/guests/js/restoredocs.ts
    run "$proto" restoredocs-go env KAYA_SELFTEST=restoredocs \
        python3 tools/linux/persist-leg.py tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" restoredocs-csharp env KAYA_SELFTEST=restoredocs KAYA_LIB="$LIB" \
        python3 tools/linux/persist-leg.py tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" restoredocs-ocaml env KAYA_SELFTEST=restoredocs KAYA_LIB="$LIB" \
        python3 tools/linux/persist-leg.py tools/linux/a11y-leg.sh /work/_build-linux/default/guests/ocaml/restoredocs.exe
    run "$proto" restoredocs-haskell env KAYA_SELFTEST=restoredocs \
        python3 tools/linux/persist-leg.py tools/linux/a11y-leg.sh "$(hs_bin restoredocs)"
    run "$proto" restoredocs-java env KAYA_SELFTEST=restoredocs KAYA_LIB="$LIB" \
        python3 tools/linux/persist-leg.py tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" restoredocs-c env KAYA_SELFTEST=restoredocs \
        python3 tools/linux/persist-leg.py tools/linux/a11y-leg.sh /tmp/c-guests/restoredocs
    run "$proto" references-rust env KAYA_SELFTEST=references \
        python3 tools/linux/persist-leg.py tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/references"
    run "$proto" references-python env KAYA_SELFTEST=references KAYA_LIB="$LIB" \
        python3 tools/linux/persist-leg.py tools/linux/a11y-leg.sh python3 /work/guests/python/references.py
    run "$proto" references-js env KAYA_SELFTEST=references KAYA_LIB="$LIB" \
        python3 tools/linux/persist-leg.py tools/linux/a11y-leg.sh node /work/guests/js/references.ts
    run "$proto" references-go env KAYA_SELFTEST=references \
        python3 tools/linux/persist-leg.py tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" references-csharp env KAYA_SELFTEST=references KAYA_LIB="$LIB" \
        python3 tools/linux/persist-leg.py tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" references-ocaml env KAYA_SELFTEST=references KAYA_LIB="$LIB" \
        python3 tools/linux/persist-leg.py tools/linux/a11y-leg.sh /work/_build-linux/default/guests/ocaml/references.exe
    run "$proto" references-haskell env KAYA_SELFTEST=references \
        python3 tools/linux/persist-leg.py tools/linux/a11y-leg.sh "$(hs_bin references)"
    run "$proto" references-java env KAYA_SELFTEST=references KAYA_LIB="$LIB" \
        python3 tools/linux/persist-leg.py tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" references-c env KAYA_SELFTEST=references \
        python3 tools/linux/persist-leg.py tools/linux/a11y-leg.sh /tmp/c-guests/references
    # The user's dismissal (SR15): no dismissal exists to drive here, so
    # persist-leg hands act two the session knob (KAYA_SESSION_TOKEN=absent).
    export RELAUNCH_DOOR_RESTOREFRESH=fresh
    run "$proto" restorefresh-rust env KAYA_SELFTEST=restorefresh \
        python3 tools/linux/persist-leg.py tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/restore"
    # FULLSCREEN (docs/fullscreen-plan.md §5), on the protocols the lane
    # table admits, with this lane's header-bar steps appended (§9).
    if scene_runs_on fullscreen "$proto"; then
        if ! fullscreen_script="$(python3 tools/linux/scene-mods.py fullscreen)"; then
            echo "run-suites: the fullscreen scene's Linux append was refused (above)" >&2
            exit 1
        fi
        run "$proto" fullscreen-rust env KAYA_SELFTEST=fullscreen KAYA_SELFTEST_SCRIPT="$fullscreen_script" "$CARGO_TARGET_DIR/debug/examples/fullscreen"
        run "$proto" fullscreen-python env KAYA_SELFTEST=fullscreen KAYA_SELFTEST_SCRIPT="$fullscreen_script" KAYA_LIB="$LIB" \
            python3 guests/python/fullscreen.py
        run "$proto" fullscreen-js env KAYA_SELFTEST=fullscreen KAYA_SELFTEST_SCRIPT="$fullscreen_script" KAYA_LIB="$LIB" \
            node guests/js/fullscreen.ts
        run "$proto" fullscreen-go env KAYA_SELFTEST=fullscreen KAYA_SELFTEST_SCRIPT="$fullscreen_script" /tmp/go-guests/kaya-go
        run "$proto" fullscreen-csharp env KAYA_SELFTEST=fullscreen KAYA_SELFTEST_SCRIPT="$fullscreen_script" KAYA_LIB="$LIB" \
            dotnet exec "$CS_GUEST"
        run "$proto" fullscreen-ocaml env KAYA_SELFTEST=fullscreen KAYA_SELFTEST_SCRIPT="$fullscreen_script" KAYA_LIB="$LIB" _build-linux/default/guests/ocaml/fullscreen.exe
        run "$proto" fullscreen-haskell env KAYA_SELFTEST=fullscreen KAYA_SELFTEST_SCRIPT="$fullscreen_script" "$(hs_bin fullscreen)"
        run "$proto" fullscreen-java env KAYA_SELFTEST=fullscreen KAYA_SELFTEST_SCRIPT="$fullscreen_script" KAYA_LIB="$LIB" \
            java -cp /tmp/java-guests dev.kaya.guests.Main
    fi
    # THE NUMBER FIELD (docs/number-field-plan.md §5), through a11y-leg.sh
    # for its `expect_ax`; the German leg runs the same guest in every
    # language.
    run "$proto" timecode-rust env KAYA_SELFTEST=timecode \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/timecode"
    run "$proto" timecode-python env KAYA_SELFTEST=timecode KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/timecode.py
    run "$proto" timecode-js env KAYA_SELFTEST=timecode KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/timecode.ts
    run "$proto" timecode-go env KAYA_SELFTEST=timecode \
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" timecode-csharp env KAYA_SELFTEST=timecode KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" timecode-ocaml env KAYA_SELFTEST=timecode KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/timecode.exe
    run "$proto" timecode-haskell env KAYA_SELFTEST=timecode \
        tools/linux/a11y-leg.sh "$(hs_bin timecode)"
    run "$proto" timecode-java env KAYA_SELFTEST=timecode KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" numberfield-rust env KAYA_SELFTEST=numberfield \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/numberfield"
    run "$proto" numberfieldde-rust env KAYA_LOCALE=de-DE KAYA_SELFTEST=numberfieldde \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/numberfield"
    run "$proto" numberfieldar-rust env KAYA_LOCALE=ar-EG KAYA_SELFTEST=numberfieldar \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/numberfield"
    run "$proto" numberfield-python env KAYA_SELFTEST=numberfield KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/numberfield.py
    run "$proto" numberfield-js env KAYA_SELFTEST=numberfield KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/numberfield.ts
    run "$proto" numberfield-go env KAYA_SELFTEST=numberfield \
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" numberfield-csharp env KAYA_SELFTEST=numberfield KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" numberfield-ocaml env KAYA_SELFTEST=numberfield KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/numberfield.exe
    run "$proto" numberfield-haskell env KAYA_SELFTEST=numberfield \
        tools/linux/a11y-leg.sh "$(hs_bin numberfield)"
    run "$proto" numberfield-java env KAYA_SELFTEST=numberfield KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" numberfieldde-python env KAYA_LOCALE=de-DE KAYA_SELFTEST=numberfieldde KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/numberfield.py
    run "$proto" numberfieldde-js env KAYA_LOCALE=de-DE KAYA_SELFTEST=numberfieldde KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/numberfield.ts
    run "$proto" numberfieldde-go env KAYA_LOCALE=de-DE KAYA_SELFTEST=numberfieldde \
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" numberfieldde-csharp env KAYA_LOCALE=de-DE KAYA_SELFTEST=numberfieldde KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" numberfieldde-ocaml env KAYA_LOCALE=de-DE KAYA_SELFTEST=numberfieldde KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/numberfield.exe
    run "$proto" numberfieldde-haskell env KAYA_LOCALE=de-DE KAYA_SELFTEST=numberfieldde \
        tools/linux/a11y-leg.sh "$(hs_bin numberfield)"
    run "$proto" numberfieldde-java env KAYA_LOCALE=de-DE KAYA_SELFTEST=numberfieldde KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    # THE COLOUR PICKER (docs/color-picker-plan.md §5), through a11y-leg.sh
    # for its `expect_ax`; set_color never opens the dialog.
    run "$proto" colorpicker-rust env KAYA_SELFTEST=colorpicker \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/colorpicker"
    run "$proto" colorpicker-python env KAYA_SELFTEST=colorpicker KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/colorpicker.py
    run "$proto" colorpicker-js env KAYA_SELFTEST=colorpicker KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/colorpicker.ts
    run "$proto" colorpicker-go env KAYA_SELFTEST=colorpicker \
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" colorpicker-csharp env KAYA_SELFTEST=colorpicker KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" colorpicker-ocaml env KAYA_SELFTEST=colorpicker KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/colorpicker.exe
    run "$proto" colorpicker-haskell env KAYA_SELFTEST=colorpicker \
        tools/linux/a11y-leg.sh "$(hs_bin colorpicker)"
    run "$proto" colorpicker-java env KAYA_SELFTEST=colorpicker KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    # THE COLOUR PANEL (docs/color-picker-plan.md §5): pick_color opens the
    # GtkColorDialog the swatch opens and types into its editor's hex entry.
    run "$proto" colorpanel-rust env KAYA_SELFTEST=colorpanel \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/colorpicker"
    run "$proto" colorpanel-python env KAYA_SELFTEST=colorpanel KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/colorpicker.py
    run "$proto" colorpanel-js env KAYA_SELFTEST=colorpanel KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/colorpicker.ts
    run "$proto" colorpanel-go env KAYA_SELFTEST=colorpanel \
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" colorpanel-csharp env KAYA_SELFTEST=colorpanel KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" colorpanel-ocaml env KAYA_SELFTEST=colorpanel KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/colorpicker.exe
    run "$proto" colorpanel-haskell env KAYA_SELFTEST=colorpanel \
        tools/linux/a11y-leg.sh "$(hs_bin colorpicker)"
    run "$proto" colorpanel-java env KAYA_SELFTEST=colorpanel KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    # THE RANGE (docs/range-plan.md §5), through a11y-leg.sh for its
    # `expect_ax`; the Arabic leg runs the same guest in every language.
    run "$proto" range-rust env KAYA_SELFTEST=range \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/range"
    run "$proto" range-python env KAYA_SELFTEST=range KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/range.py
    run "$proto" range-js env KAYA_SELFTEST=range KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/range.ts
    run "$proto" range-go env KAYA_SELFTEST=range \
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" range-csharp env KAYA_SELFTEST=range KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" range-ocaml env KAYA_SELFTEST=range KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/range.exe
    run "$proto" range-haskell env KAYA_SELFTEST=range \
        tools/linux/a11y-leg.sh "$(hs_bin range)"
    run "$proto" range-java env KAYA_SELFTEST=range KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" rangertl-rust env KAYA_LOCALE=ar-EG KAYA_SELFTEST=rangertl \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/range"
    run "$proto" rangertl-python env KAYA_LOCALE=ar-EG KAYA_SELFTEST=rangertl KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/range.py
    run "$proto" rangertl-js env KAYA_LOCALE=ar-EG KAYA_SELFTEST=rangertl KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/range.ts
    run "$proto" rangertl-go env KAYA_LOCALE=ar-EG KAYA_SELFTEST=rangertl \
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" rangertl-csharp env KAYA_LOCALE=ar-EG KAYA_SELFTEST=rangertl KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" rangertl-ocaml env KAYA_LOCALE=ar-EG KAYA_SELFTEST=rangertl KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/range.exe
    run "$proto" rangertl-haskell env KAYA_LOCALE=ar-EG KAYA_SELFTEST=rangertl \
        tools/linux/a11y-leg.sh "$(hs_bin range)"
    run "$proto" rangertl-java env KAYA_LOCALE=ar-EG KAYA_SELFTEST=rangertl KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    # THE MEDIA SUITE (docs/media-plan.md §7a), every leg on its own session
    # bus with the x11 idle inhibitor's session manager (media-leg.sh) and
    # through a11y-leg.sh for expect_ax and ax_action; the lane's server is
    # KAYA_MEDIA_URL. Players stay muted (the guests' own props).
    run "$proto" media_formats-rust env KAYA_SELFTEST=media_formats \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/media"
    run "$proto" media_formats-python env KAYA_SELFTEST=media_formats KAYA_LIB="$LIB" \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh python3 guests/python/media.py
    run "$proto" media_formats-js env KAYA_SELFTEST=media_formats KAYA_LIB="$LIB" \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh node guests/js/media.ts
    run "$proto" media_formats-go env KAYA_SELFTEST=media_formats \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" media_formats-csharp env KAYA_SELFTEST=media_formats KAYA_LIB="$LIB" \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" media_formats-ocaml env KAYA_SELFTEST=media_formats KAYA_LIB="$LIB" \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/media.exe
    run "$proto" media_formats-haskell env KAYA_SELFTEST=media_formats \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh "$(hs_bin media)"
    run "$proto" media_formats-java env KAYA_SELFTEST=media_formats KAYA_LIB="$LIB" \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" media_delivery-rust env KAYA_SELFTEST=media_delivery \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/media"
    run "$proto" media_delivery-python env KAYA_SELFTEST=media_delivery KAYA_LIB="$LIB" \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh python3 guests/python/media.py
    run "$proto" media_delivery-js env KAYA_SELFTEST=media_delivery KAYA_LIB="$LIB" \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh node guests/js/media.ts
    run "$proto" media_delivery-go env KAYA_SELFTEST=media_delivery \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" media_delivery-csharp env KAYA_SELFTEST=media_delivery KAYA_LIB="$LIB" \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" media_delivery-ocaml env KAYA_SELFTEST=media_delivery KAYA_LIB="$LIB" \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/media.exe
    run "$proto" media_delivery-haskell env KAYA_SELFTEST=media_delivery \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh "$(hs_bin media)"
    run "$proto" media_delivery-java env KAYA_SELFTEST=media_delivery KAYA_LIB="$LIB" \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" media_session-rust env KAYA_SELFTEST=media_session \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/media"
    run "$proto" media_session-python env KAYA_SELFTEST=media_session KAYA_LIB="$LIB" \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh python3 guests/python/media.py
    run "$proto" media_session-js env KAYA_SELFTEST=media_session KAYA_LIB="$LIB" \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh node guests/js/media.ts
    run "$proto" media_session-go env KAYA_SELFTEST=media_session \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" media_session-csharp env KAYA_SELFTEST=media_session KAYA_LIB="$LIB" \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" media_session-ocaml env KAYA_SELFTEST=media_session KAYA_LIB="$LIB" \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/media.exe
    run "$proto" media_session-haskell env KAYA_SELFTEST=media_session \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh "$(hs_bin media)"
    run "$proto" media_session-java env KAYA_SELFTEST=media_session KAYA_LIB="$LIB" \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" media_tracks-rust env KAYA_SELFTEST=media_tracks \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/media"
    run "$proto" media_tracks-python env KAYA_SELFTEST=media_tracks KAYA_LIB="$LIB" \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh python3 guests/python/media.py
    run "$proto" media_tracks-js env KAYA_SELFTEST=media_tracks KAYA_LIB="$LIB" \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh node guests/js/media.ts
    run "$proto" media_tracks-go env KAYA_SELFTEST=media_tracks \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" media_tracks-csharp env KAYA_SELFTEST=media_tracks KAYA_LIB="$LIB" \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" media_tracks-ocaml env KAYA_SELFTEST=media_tracks KAYA_LIB="$LIB" \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/media.exe
    run "$proto" media_tracks-haskell env KAYA_SELFTEST=media_tracks \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh "$(hs_bin media)"
    run "$proto" media_tracks-java env KAYA_SELFTEST=media_tracks KAYA_LIB="$LIB" \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" media_feed-rust env KAYA_SELFTEST=media_feed \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/media"
    run "$proto" media_feed-python env KAYA_SELFTEST=media_feed KAYA_LIB="$LIB" \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh python3 guests/python/media.py
    run "$proto" media_feed-js env KAYA_SELFTEST=media_feed KAYA_LIB="$LIB" \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh node guests/js/media.ts
    run "$proto" media_feed-go env KAYA_SELFTEST=media_feed \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" media_feed-csharp env KAYA_SELFTEST=media_feed KAYA_LIB="$LIB" \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" media_feed-ocaml env KAYA_SELFTEST=media_feed KAYA_LIB="$LIB" \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/media.exe
    run "$proto" media_feed-haskell env KAYA_SELFTEST=media_feed \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh "$(hs_bin media)"
    run "$proto" media_feed-java env KAYA_SELFTEST=media_feed KAYA_LIB="$LIB" \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    # The media reader and the canvas's images (docs/media-plan.md §8).
    run "$proto" media_reader-rust env KAYA_SELFTEST=media_reader \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/media"
    run "$proto" media_reader-python env KAYA_SELFTEST=media_reader KAYA_LIB="$LIB" \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh python3 guests/python/media.py
    run "$proto" media_reader-js env KAYA_SELFTEST=media_reader KAYA_LIB="$LIB" \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh node guests/js/media.ts
    run "$proto" media_reader-go env KAYA_SELFTEST=media_reader \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" media_reader-csharp env KAYA_SELFTEST=media_reader KAYA_LIB="$LIB" \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" media_reader-ocaml env KAYA_SELFTEST=media_reader KAYA_LIB="$LIB" \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/media.exe
    run "$proto" media_reader-haskell env KAYA_SELFTEST=media_reader \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh "$(hs_bin media)"
    run "$proto" media_reader-java env KAYA_SELFTEST=media_reader KAYA_LIB="$LIB" \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    # THE CAPTURE (docs/capture-plan.md §7): each leg its own PipeWire, the
    # lane's four synthetic devices and their stop (tools/linux/capture-leg.py).
    # The camera's route is §9 ruling 5's two halves, one per protocol: the
    # portal on wayland, PipeWire directly on x11, each asserted by the leg.
    if [ "$proto" = wayland ]; then capture_regime=portal; else capture_regime=direct; fi
    run "$proto" capture-rust env KAYA_SELFTEST=capture \
        python3 tools/linux/capture-leg.py "$capture_regime" "$CARGO_TARGET_DIR/debug/examples/capture"
    run "$proto" capture-python env KAYA_SELFTEST=capture KAYA_LIB="$LIB" \
        python3 tools/linux/capture-leg.py "$capture_regime" python3 guests/python/capture.py
    run "$proto" capture-js env KAYA_SELFTEST=capture KAYA_LIB="$LIB" \
        python3 tools/linux/capture-leg.py "$capture_regime" node guests/js/capture.ts
    run "$proto" capture-go env KAYA_SELFTEST=capture \
        python3 tools/linux/capture-leg.py "$capture_regime" /tmp/go-guests/kaya-go
    run "$proto" capture-csharp env KAYA_SELFTEST=capture KAYA_LIB="$LIB" \
        python3 tools/linux/capture-leg.py "$capture_regime" dotnet exec "$CS_GUEST"
    run "$proto" capture-ocaml env KAYA_SELFTEST=capture KAYA_LIB="$LIB" \
        python3 tools/linux/capture-leg.py "$capture_regime" _build-linux/default/guests/ocaml/capture.exe
    run "$proto" capture-haskell env KAYA_SELFTEST=capture \
        python3 tools/linux/capture-leg.py "$capture_regime" "$(hs_bin capture)"
    run "$proto" capture-java env KAYA_SELFTEST=capture KAYA_LIB="$LIB" \
        python3 tools/linux/capture-leg.py "$capture_regime" java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" capture-c env KAYA_SELFTEST=capture \
        python3 tools/linux/capture-leg.py "$capture_regime" /tmp/c-guests/capture
    # A self-view over a player (docs/layering-plan.md LY7).
    run "$proto" layersvideo-rust env KAYA_SELFTEST=layersvideo \
        python3 tools/linux/capture-leg.py "$capture_regime" "$CARGO_TARGET_DIR/debug/examples/layersvideo"
    run "$proto" capture_denied-rust env KAYA_SELFTEST=capture_denied \
        python3 tools/linux/capture-leg.py "$capture_regime" "$CARGO_TARGET_DIR/debug/examples/capture"
    run "$proto" capture_denied-python env KAYA_SELFTEST=capture_denied KAYA_LIB="$LIB" \
        python3 tools/linux/capture-leg.py "$capture_regime" python3 guests/python/capture.py
    run "$proto" capture_denied-js env KAYA_SELFTEST=capture_denied KAYA_LIB="$LIB" \
        python3 tools/linux/capture-leg.py "$capture_regime" node guests/js/capture.ts
    run "$proto" capture_denied-go env KAYA_SELFTEST=capture_denied \
        python3 tools/linux/capture-leg.py "$capture_regime" /tmp/go-guests/kaya-go
    run "$proto" capture_denied-csharp env KAYA_SELFTEST=capture_denied KAYA_LIB="$LIB" \
        python3 tools/linux/capture-leg.py "$capture_regime" dotnet exec "$CS_GUEST"
    run "$proto" capture_denied-ocaml env KAYA_SELFTEST=capture_denied KAYA_LIB="$LIB" \
        python3 tools/linux/capture-leg.py "$capture_regime" _build-linux/default/guests/ocaml/capture.exe
    run "$proto" capture_denied-haskell env KAYA_SELFTEST=capture_denied \
        python3 tools/linux/capture-leg.py "$capture_regime" "$(hs_bin capture)"
    run "$proto" capture_denied-java env KAYA_SELFTEST=capture_denied KAYA_LIB="$LIB" \
        python3 tools/linux/capture-leg.py "$capture_regime" java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" capture_denied-c env KAYA_SELFTEST=capture_denied \
        python3 tools/linux/capture-leg.py "$capture_regime" /tmp/c-guests/capture
    # THE FAR END (docs/capture-plan.md §5): the capture leg's PipeWire with a
    # driving null sink and the echo-cancel module the voice output plays into.
    run "$proto" farend-rust env KAYA_SELFTEST=farend KAYA_CAPTURE_FAR_END=1 \
        python3 tools/linux/capture-leg.py "$capture_regime" "$CARGO_TARGET_DIR/debug/examples/farend"
    run "$proto" farend-python env KAYA_SELFTEST=farend KAYA_CAPTURE_FAR_END=1 KAYA_LIB="$LIB" \
        python3 tools/linux/capture-leg.py "$capture_regime" python3 guests/python/farend.py
    run "$proto" farend-js env KAYA_SELFTEST=farend KAYA_CAPTURE_FAR_END=1 KAYA_LIB="$LIB" \
        python3 tools/linux/capture-leg.py "$capture_regime" node guests/js/farend.ts
    run "$proto" farend-go env KAYA_SELFTEST=farend KAYA_CAPTURE_FAR_END=1 \
        python3 tools/linux/capture-leg.py "$capture_regime" /tmp/go-guests/kaya-go
    run "$proto" farend-csharp env KAYA_SELFTEST=farend KAYA_CAPTURE_FAR_END=1 KAYA_LIB="$LIB" \
        python3 tools/linux/capture-leg.py "$capture_regime" dotnet exec "$CS_GUEST"
    run "$proto" farend-ocaml env KAYA_SELFTEST=farend KAYA_CAPTURE_FAR_END=1 KAYA_LIB="$LIB" \
        python3 tools/linux/capture-leg.py "$capture_regime" _build-linux/default/guests/ocaml/farend.exe
    run "$proto" farend-haskell env KAYA_SELFTEST=farend KAYA_CAPTURE_FAR_END=1 \
        python3 tools/linux/capture-leg.py "$capture_regime" "$(hs_bin farend)"
    run "$proto" farend-java env KAYA_SELFTEST=farend KAYA_CAPTURE_FAR_END=1 KAYA_LIB="$LIB" \
        python3 tools/linux/capture-leg.py "$capture_regime" java -cp /tmp/java-guests dev.kaya.guests.Main
    # A clip picked through GNOME's own picker and played (docs/media-plan.md
    # §2): rust-only, pooled like filedialog.
    run "$proto" media_picked-rust env KAYA_SELFTEST=media_picked \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/media"
    # Aurora Cut, one Rust app under a script per screen
    # (docs/video-editor-plan.md §9); the bin imports through the picker.
    run "$proto" cut_bin-rust env KAYA_SELFTEST=cut_bin \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/cut"
    run "$proto" cut_timeline-rust env KAYA_SELFTEST=cut_timeline \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/cut"
    run "$proto" cut_drag-rust env KAYA_SELFTEST=cut_drag \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/cut"
    run "$proto" cut_trim-rust env KAYA_SELFTEST=cut_trim \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/cut"
    run "$proto" cut_monitor-rust env KAYA_SELFTEST=cut_monitor \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/cut"
    export RELAUNCH_DOOR_CUT_RESTORE=resume
    run "$proto" cut_restore-rust env KAYA_SELFTEST=cut_restore \
        python3 tools/linux/persist-leg.py tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/cut"
    # The bound (docs/media-plan.md §7c): rust-only, one 30 s wait.
    run "$proto" media_timeout-rust env KAYA_SELFTEST=media_timeout \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/media"
    # THE TWO WATCHED REDS OF docs/media-plan.md §7a, as legs that must go
    # GREEN: the AV1 decoder demoted (the audio would play alone, silently)
    # and the TS demuxer demoted (the stream would stall), each read by the
    # GTK Stage's table as the item it must see `failed` (gtk_media's
    # demoted_refusal).
    run "$proto" media_formats-rust-noav1dec env KAYA_SELFTEST=media_formats \
        GST_PLUGIN_FEATURE_RANK=av1dec:NONE \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/media"
    # The TS leg drops ONE step, the fMP4 manifest's summary: `can_play` of
    # an HLS manifest asks for both segment demuxers (a manifest does not
    # say which it carries), so under this demotion it answers no for the
    # fMP4 tree that still plays. The drop is counted, never assumed.
    if ! notsdemux_script="$(python3 tools/linux/scene-mods.py media_delivery | grep -v -F '{media:hls_fmp4.m3u8|')"; then
        echo "run-suites: the media_delivery script for the TS leg could not be made (above)" >&2
        exit 1
    fi
    if [ "$(python3 tools/linux/scene-mods.py media_delivery 2>/dev/null | wc -l)" -ne "$(($(printf '%s\n' "$notsdemux_script" | wc -l) + 1))" ]; then
        echo "run-suites: the TS leg's drop of the fMP4 summary did not take exactly one step" >&2
        exit 1
    fi
    run "$proto" media_delivery-rust-notsdemux env KAYA_SELFTEST=media_delivery \
        KAYA_SELFTEST_SCRIPT="$notsdemux_script" GST_PLUGIN_FEATURE_RANK=tsdemux:NONE \
        tools/linux/media-leg.sh tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/media"
    run "$proto" scroll-rust env KAYA_SELFTEST=scroll "$CARGO_TARGET_DIR/debug/examples/scroll"
    # The sideways strip in Arabic (docs/hscroll-plan.md §4).
    run "$proto" scrollrtl-rust env KAYA_LOCALE=ar-EG KAYA_SELFTEST=scrollrtl \
        "$CARGO_TARGET_DIR/debug/examples/scroll"
    run "$proto" scroll-python env KAYA_SELFTEST=scroll KAYA_LIB="$LIB" \
        python3 guests/python/scroll.py
    run "$proto" scroll-js env KAYA_SELFTEST=scroll KAYA_LIB="$LIB" \
        node guests/js/scroll.ts
    run "$proto" scroll-go env KAYA_SELFTEST=scroll /tmp/go-guests/kaya-go
    run "$proto" scroll-csharp env KAYA_SELFTEST=scroll KAYA_LIB="$LIB" \
        dotnet exec "$CS_GUEST"
    run "$proto" scroll-ocaml env KAYA_SELFTEST=scroll KAYA_LIB="$LIB" _build-linux/default/guests/ocaml/scroll.exe
    run "$proto" scroll-haskell env KAYA_SELFTEST=scroll "$(hs_bin scroll)"
    run "$proto" scroll-java env KAYA_SELFTEST=scroll KAYA_LIB="$LIB" \
        java -cp /tmp/java-guests dev.kaya.guests.Main
    # Read off the AT-SPI bus as a real assistive client reads it — the
    # only honest route on GTK, which has no getter for accessible
    # properties.
    run "$proto" a11y-rust env KAYA_SELFTEST=a11y \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/a11y"
    run "$proto" a11y-c env KAYA_SELFTEST=a11y \
        tools/linux/a11y-leg.sh /tmp/c-guests/a11y
    run "$proto" a11y-python env KAYA_SELFTEST=a11y KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/a11y.py
    run "$proto" a11y-js env KAYA_SELFTEST=a11y KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/a11y.ts
    run "$proto" a11y-go env KAYA_SELFTEST=a11y \
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" a11y-csharp env KAYA_SELFTEST=a11y KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" a11y-ocaml env KAYA_SELFTEST=a11y KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/a11y.exe
    run "$proto" a11y-haskell env KAYA_SELFTEST=a11y \
        tools/linux/a11y-leg.sh "$(hs_bin a11y)"
    run "$proto" a11y-java env KAYA_SELFTEST=a11y KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" progress-rust env KAYA_SELFTEST=progress "$CARGO_TARGET_DIR/debug/examples/progress"
    run "$proto" progress-python env KAYA_SELFTEST=progress KAYA_LIB="$LIB" \
        python3 guests/python/progress.py
    run "$proto" progress-js env KAYA_SELFTEST=progress KAYA_LIB="$LIB" \
        node guests/js/progress.ts
    run "$proto" progress-go env KAYA_SELFTEST=progress /tmp/go-guests/kaya-go
    run "$proto" progress-csharp env KAYA_SELFTEST=progress KAYA_LIB="$LIB" \
        dotnet exec "$CS_GUEST"
    run "$proto" progress-ocaml env KAYA_SELFTEST=progress KAYA_LIB="$LIB" _build-linux/default/guests/ocaml/progress.exe
    run "$proto" progress-haskell env KAYA_SELFTEST=progress "$(hs_bin progress)"
    run "$proto" progress-java env KAYA_SELFTEST=progress KAYA_LIB="$LIB" \
        java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" select-rust env KAYA_SELFTEST=select "$CARGO_TARGET_DIR/debug/examples/select"
    run "$proto" select-python env KAYA_SELFTEST=select KAYA_LIB="$LIB" \
        python3 guests/python/select.py
    run "$proto" select-js env KAYA_SELFTEST=select KAYA_LIB="$LIB" \
        node guests/js/select.ts
    run "$proto" select-go env KAYA_SELFTEST=select /tmp/go-guests/kaya-go
    run "$proto" select-csharp env KAYA_SELFTEST=select KAYA_LIB="$LIB" \
        dotnet exec "$CS_GUEST"
    run "$proto" select-ocaml env KAYA_SELFTEST=select KAYA_LIB="$LIB" _build-linux/default/guests/ocaml/select.exe
    run "$proto" select-haskell env KAYA_SELFTEST=select "$(hs_bin select)"
    run "$proto" select-java env KAYA_SELFTEST=select KAYA_LIB="$LIB" \
        java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" radio-rust env KAYA_SELFTEST=radio "$CARGO_TARGET_DIR/debug/examples/radio"
    run "$proto" radio-python env KAYA_SELFTEST=radio KAYA_LIB="$LIB" \
        python3 guests/python/radio.py
    run "$proto" radio-js env KAYA_SELFTEST=radio KAYA_LIB="$LIB" \
        node guests/js/radio.ts
    run "$proto" radio-go env KAYA_SELFTEST=radio /tmp/go-guests/kaya-go
    run "$proto" radio-csharp env KAYA_SELFTEST=radio KAYA_LIB="$LIB" \
        dotnet exec "$CS_GUEST"
    run "$proto" radio-ocaml env KAYA_SELFTEST=radio KAYA_LIB="$LIB" _build-linux/default/guests/ocaml/radio.exe
    run "$proto" radio-haskell env KAYA_SELFTEST=radio "$(hs_bin radio)"
    run "$proto" radio-java env KAYA_SELFTEST=radio KAYA_LIB="$LIB" \
        java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" grid-rust env KAYA_SELFTEST=grid "$CARGO_TARGET_DIR/debug/examples/grid"
    run "$proto" grid-python env KAYA_SELFTEST=grid KAYA_LIB="$LIB" \
        python3 guests/python/grid.py
    run "$proto" grid-js env KAYA_SELFTEST=grid KAYA_LIB="$LIB" \
        node guests/js/grid.ts
    run "$proto" grid-go env KAYA_SELFTEST=grid /tmp/go-guests/kaya-go
    run "$proto" grid-csharp env KAYA_SELFTEST=grid KAYA_LIB="$LIB" \
        dotnet exec "$CS_GUEST"
    run "$proto" grid-ocaml env KAYA_SELFTEST=grid KAYA_LIB="$LIB" _build-linux/default/guests/ocaml/grid.exe
    run "$proto" grid-haskell env KAYA_SELFTEST=grid "$(hs_bin grid)"
    run "$proto" grid-java env KAYA_SELFTEST=grid KAYA_LIB="$LIB" \
        java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" textarea-rust env KAYA_SELFTEST=textarea "$CARGO_TARGET_DIR/debug/examples/textarea"
    run "$proto" textarea-python env KAYA_SELFTEST=textarea KAYA_LIB="$LIB" \
        python3 guests/python/textarea.py
    run "$proto" textarea-js env KAYA_SELFTEST=textarea KAYA_LIB="$LIB" \
        node guests/js/textarea.ts
    run "$proto" textarea-go env KAYA_SELFTEST=textarea /tmp/go-guests/kaya-go
    run "$proto" textarea-csharp env KAYA_SELFTEST=textarea KAYA_LIB="$LIB" \
        dotnet exec "$CS_GUEST"
    run "$proto" textarea-ocaml env KAYA_SELFTEST=textarea KAYA_LIB="$LIB" _build-linux/default/guests/ocaml/textarea.exe
    run "$proto" textarea-haskell env KAYA_SELFTEST=textarea "$(hs_bin textarea)"
    run "$proto" textarea-java env KAYA_SELFTEST=textarea KAYA_LIB="$LIB" \
        java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" sections-rust env KAYA_SELFTEST=sections "$CARGO_TARGET_DIR/debug/examples/sections"
    run "$proto" sections-python env KAYA_SELFTEST=sections KAYA_LIB="$LIB" \
        python3 guests/python/sections.py
    run "$proto" sections-js env KAYA_SELFTEST=sections KAYA_LIB="$LIB" \
        node guests/js/sections.ts
    run "$proto" sections-go env KAYA_SELFTEST=sections /tmp/go-guests/kaya-go
    run "$proto" sections-csharp env KAYA_SELFTEST=sections KAYA_LIB="$LIB" \
        dotnet exec "$CS_GUEST"
    run "$proto" sections-ocaml env KAYA_SELFTEST=sections KAYA_LIB="$LIB" _build-linux/default/guests/ocaml/sections.exe
    run "$proto" sections-haskell env KAYA_SELFTEST=sections "$(hs_bin sections)"
    run "$proto" sections-java env KAYA_SELFTEST=sections KAYA_LIB="$LIB" \
        java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" menus-rust env KAYA_SELFTEST=menus "$CARGO_TARGET_DIR/debug/examples/menus"
    run "$proto" menus-c env KAYA_SELFTEST=menus /tmp/c-guests/menus
    run "$proto" menus-python env KAYA_SELFTEST=menus KAYA_LIB="$LIB" \
        python3 guests/python/menus.py
    run "$proto" menus-js env KAYA_SELFTEST=menus KAYA_LIB="$LIB" \
        node guests/js/menus.ts
    run "$proto" menus-go env KAYA_SELFTEST=menus /tmp/go-guests/kaya-go
    run "$proto" menus-csharp env KAYA_SELFTEST=menus KAYA_LIB="$LIB" \
        dotnet exec "$CS_GUEST"
    run "$proto" menus-ocaml env KAYA_SELFTEST=menus KAYA_LIB="$LIB" _build-linux/default/guests/ocaml/menus.exe
    run "$proto" menus-haskell env KAYA_SELFTEST=menus "$(hs_bin menus)"
    run "$proto" menus-java env KAYA_SELFTEST=menus KAYA_LIB="$LIB" \
        java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" rowmenu-rust env KAYA_SELFTEST=rowmenu "$CARGO_TARGET_DIR/debug/examples/rowmenu"
    run "$proto" rowmenu-python env KAYA_SELFTEST=rowmenu KAYA_LIB="$LIB" \
        python3 guests/python/rowmenu.py
    run "$proto" rowmenu-js env KAYA_SELFTEST=rowmenu KAYA_LIB="$LIB" \
        node guests/js/rowmenu.ts
    run "$proto" rowmenu-go env KAYA_SELFTEST=rowmenu /tmp/go-guests/kaya-go
    run "$proto" rowmenu-csharp env KAYA_SELFTEST=rowmenu KAYA_LIB="$LIB" \
        dotnet exec "$CS_GUEST"
    run "$proto" rowmenu-ocaml env KAYA_SELFTEST=rowmenu KAYA_LIB="$LIB" _build-linux/default/guests/ocaml/rowmenu.exe
    run "$proto" rowmenu-haskell env KAYA_SELFTEST=rowmenu "$(hs_bin rowmenu)"
    run "$proto" rowmenu-java env KAYA_SELFTEST=rowmenu KAYA_LIB="$LIB" \
        java -cp /tmp/java-guests dev.kaya.guests.Main
    # Through a11y-leg.sh: its caret read goes to the accessibility bus.
    run "$proto" hiderows-rust env KAYA_SELFTEST=hiderows \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/hiderows"
    run "$proto" hiderows-python env KAYA_SELFTEST=hiderows KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/hiderows.py
    run "$proto" hiderows-js env KAYA_SELFTEST=hiderows KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/hiderows.ts
    run "$proto" hiderows-go env KAYA_SELFTEST=hiderows \
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" hiderows-csharp env KAYA_SELFTEST=hiderows KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" hiderows-ocaml env KAYA_SELFTEST=hiderows KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/hiderows.exe
    run "$proto" hiderows-haskell env KAYA_SELFTEST=hiderows \
        tools/linux/a11y-leg.sh "$(hs_bin hiderows)"
    run "$proto" hiderows-java env KAYA_SELFTEST=hiderows KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" commands-rust env KAYA_SELFTEST=commands \
        "$CARGO_TARGET_DIR/debug/examples/commands"
    run "$proto" commands-c env KAYA_SELFTEST=commands /tmp/c-guests/commands
    run "$proto" commands-python env KAYA_SELFTEST=commands KAYA_LIB="$LIB" \
        python3 guests/python/commands.py
    run "$proto" commands-js env KAYA_SELFTEST=commands KAYA_LIB="$LIB" \
        node guests/js/commands.ts
    run "$proto" commands-go env KAYA_SELFTEST=commands /tmp/go-guests/kaya-go
    run "$proto" commands-csharp env KAYA_SELFTEST=commands KAYA_LIB="$LIB" \
        dotnet exec "$CS_GUEST"
    run "$proto" commands-ocaml env KAYA_SELFTEST=commands KAYA_LIB="$LIB" \
        _build-linux/default/guests/ocaml/commands.exe
    run "$proto" commands-haskell env KAYA_SELFTEST=commands "$(hs_bin commands)"
    run "$proto" commands-java env KAYA_SELFTEST=commands KAYA_LIB="$LIB" \
        java -cp /tmp/java-guests dev.kaya.guests.Main
    run "$proto" layout-rust env KAYA_SELFTEST=layout "$CARGO_TARGET_DIR/debug/examples/layout"
    run "$proto" layout-python env KAYA_SELFTEST=layout KAYA_LIB="$LIB" \
        python3 guests/python/layout.py
    run "$proto" layout-js env KAYA_SELFTEST=layout KAYA_LIB="$LIB" \
        node guests/js/layout.ts
    run "$proto" layout-go env KAYA_SELFTEST=layout /tmp/go-guests/kaya-go
    run "$proto" layout-csharp env KAYA_SELFTEST=layout KAYA_LIB="$LIB" \
        dotnet exec "$CS_GUEST"
    run "$proto" layout-ocaml env KAYA_SELFTEST=layout KAYA_LIB="$LIB" _build-linux/default/guests/ocaml/layout.exe
    run "$proto" layout-haskell env KAYA_SELFTEST=layout "$(hs_bin layout)"
    run "$proto" layout-java env KAYA_SELFTEST=layout KAYA_LIB="$LIB" \
        java -cp /tmp/java-guests dev.kaya.guests.Main
    # The clipboard scene. Through a11y-leg.sh for its closing expect_ax.
    # POOLED on both protocols: a leg owns its session, so each has a
    # clipboard and a seat of its own (docs/clipboard-plan.md §5b).
    run "$proto" clipboard-rust env KAYA_SELFTEST=clipboard \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/clipboard"
    run "$proto" clipboard-python env KAYA_SELFTEST=clipboard KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/clipboard.py
    run "$proto" clipboard-js env KAYA_SELFTEST=clipboard KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/clipboard.ts
    run "$proto" clipboard-go env KAYA_SELFTEST=clipboard \
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" clipboard-csharp env KAYA_SELFTEST=clipboard KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" clipboard-ocaml env KAYA_SELFTEST=clipboard KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/clipboard.exe
    run "$proto" clipboard-haskell env KAYA_SELFTEST=clipboard \
        tools/linux/a11y-leg.sh "$(hs_bin clipboard)"
    run "$proto" clipboard-java env KAYA_SELFTEST=clipboard KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    # The undo scene (docs/undo-plan.md §3). POOLED for the same reason:
    # the `type` verb's real key events ride a transient virtual keyboard
    # on the leg's OWN seat, where its window is the only one — the
    # exclusivity that held this leg alone (measured 2026-08-03) needs a
    # neighbour to disturb (docs/clipboard-plan.md §5b).
    run "$proto" undo-rust env KAYA_SELFTEST=undo \
        "$CARGO_TARGET_DIR/debug/examples/undo"
    # The text-ranges scene. Through a11y-leg.sh: all three reads go to
    # the accessibility bus.
    run "$proto" ranges-rust env KAYA_SELFTEST=ranges \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/ranges"
    run "$proto" ranges-c env KAYA_SELFTEST=ranges \
        tools/linux/a11y-leg.sh /tmp/c-guests/ranges
    run "$proto" ranges-python env KAYA_SELFTEST=ranges KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/ranges.py
    run "$proto" ranges-js env KAYA_SELFTEST=ranges KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh node guests/js/ranges.ts
    run "$proto" ranges-go env KAYA_SELFTEST=ranges \
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" ranges-csharp env KAYA_SELFTEST=ranges KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh dotnet exec "$CS_GUEST"
    run "$proto" ranges-ocaml env KAYA_SELFTEST=ranges KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh _build-linux/default/guests/ocaml/ranges.exe
    run "$proto" ranges-haskell env KAYA_SELFTEST=ranges \
        tools/linux/a11y-leg.sh "$(hs_bin ranges)"
    run "$proto" ranges-java env KAYA_SELFTEST=ranges KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh java -cp /tmp/java-guests dev.kaya.guests.Main
    # THE RICH TEXT SCENE (docs/rich-text-plan.md R9). Rust alone until the
    # eight other bindings spell Document/Edit/Format. Pooled beside undo
    # and ranges, whose `type` and `compose` it shares. Through a11y-leg.sh
    # since 2026-09-15: its code-run step reads expect_highlights off the
    # bus (§18), and check-steps holds that route.
    run "$proto" richtext-rust env KAYA_SELFTEST=richtext \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/richtext"
    # THE RICH DOCUMENT (docs/rich-document-plan.md §9 step 4): rust alone at
    # depth, light and dark (its colour is drawn through the core's map on a
    # dark page, RD5). Through a11y-leg.sh since the highlighter: its find
    # step reads expect_highlights off the bus (docs/highlight-plan.md §4).
    run "$proto" richdoc-rust env KAYA_SELFTEST=richdoc \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/richdoc"
    run "$proto" richdocdark-rust env KAYA_APPEARANCE=dark KAYA_SELFTEST=richdoc \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/richdoc"
    # What Orca is told of a drawn list marker, off the bus (RD18).
    run "$proto" richdocax-rust env KAYA_SELFTEST=richdocax \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/richdoc"
    # THE RICH ROWS (docs/rich-text-plan.md §19): rust alone for richtext's
    # reason; every read is the core's document, so no a11y-leg.sh.
    run "$proto" richrows-rust env KAYA_SELFTEST=richrows \
        "$CARGO_TARGET_DIR/debug/examples/richrows"
    # The app-owned undo scene, rust alone and pooled beside richtext for
    # its reasons (docs/rich-text-plan.md §14).
    run "$proto" ownundo-rust env KAYA_SELFTEST=ownundo \
        "$CARGO_TARGET_DIR/debug/examples/ownundo"
    # THE RICH LABEL SCENE (docs/rich-text-plan.md R8, §15): the inline
    # vocabulary read-only on a label. Rust alone for richtext's reason,
    # and pooled beside it — the scene drives clicks and reads the core's
    # document, so it asks the host for nothing exclusive.
    run "$proto" richlabel-rust env KAYA_SELFTEST=richlabel \
        "$CARGO_TARGET_DIR/debug/examples/richlabel"
    # notes asserts expect_selection, which GTK answers over the a11y bus.
    run "$proto" notes-rust env KAYA_SELFTEST=notes \
        tools/linux/a11y-leg.sh "$CARGO_TARGET_DIR/debug/examples/notes"
    # THE TEXT EDITOR (docs/editor-plan.md). GO ALONE by the plan's
    # choice, so there is no rust example and `editor` is in neither
    # SCENES nor DEPTH_SCENES (both derive a `cargo build --example`).
    # Through a11y-leg.sh: almost every read it makes is an AT-SPI read.
    run "$proto" editor-go env KAYA_SELFTEST=editor \
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    run "$proto" editortabs-go env KAYA_SELFTEST=editortabs \
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    # The editor across a relaunch (docs/restoration-plan.md SR17), through
    # persist-leg's resume door as the restore scenes are.
    export RELAUNCH_DOOR_EDITORRESTORE=resume
    run "$proto" editorrestore-go env KAYA_SELFTEST=editorrestore \
        python3 tools/linux/persist-leg.py tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    # THE CHAT APP (docs/chat-plan.md): Go alone by R1. It posts
    # notifications (C3), so it runs on the portal's desktop, and it picks a
    # photo (C6), whose dialog is read over the accessibility bus. GDK keeps
    # its own chooser: an activatable portal takes the dialog into the
    # portal's process (tools/linux/Dockerfile's portal note).
    # The reply block is this lane's one drop (tools/lib/lanes/linux.py): no
    # Linux desktop draws a notification's reply field (R1).
    if ! chat_script="$(python3 tools/linux/scene-mods.py chat)"; then
        echo "run-suites: the chat scene's Linux drop was refused (above)" >&2
        exit 1
    fi
    run "$proto" chat-go env KAYA_SELFTEST=chat KAYA_SELFTEST_SCRIPT="$chat_script" \
        GDK_DEBUG=no-portals \
        tools/linux/notify-leg.sh portal \
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    # Chat across a relaunch (docs/restoration-plan.md SR17), through
    # persist-leg's resume door.
    export RELAUNCH_DOOR_CHATRESTORE=resume
    run "$proto" chatrestore-go env KAYA_SELFTEST=chatrestore GDK_DEBUG=no-portals \
        python3 tools/linux/persist-leg.py tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    # THE CHAT APP'S CALLS (docs/capture-plan.md §8): the capture leg's
    # PipeWire, devices and far end around the chat leg's notification
    # desktop, whose portal bus the camera then takes (granted there).
    run "$proto" chatcall-go env KAYA_SELFTEST=chatcall KAYA_CAPTURE_FAR_END=1 \
        KAYA_NOTIFY_GRANT_CAMERA=1 GDK_DEBUG=no-portals \
        python3 tools/linux/capture-leg.py portal \
        tools/linux/notify-leg.sh portal \
        tools/linux/a11y-leg.sh /tmp/go-guests/kaya-go
    drain
    # THE PORTFOLIO APP (docs/portfolio-plan.md): python alone by design.
    # ALONE BETWEEN DRAINS — 15,000 windowed rows are its own load
    # (docs/virtualization-plan.md §6.2). Through a11y-leg.sh for the
    # chart's expect_ax reads; check-steps refuses this leg without it.
    run "$proto" portfolio-python env KAYA_SELFTEST=portfolio KAYA_LIB="$LIB" \
        tools/linux/a11y-leg.sh python3 guests/python/portfolio.py
    drain
    # ROW WINDOWING'S VARIABLE-HEIGHT SCENE (docs/virtualization-plan.md
    # §5): the portfolio's uniform rows drive the EXACT path, this one
    # the CORRECTED path. Python alone, so it stays off the mobile lanes.
    run "$proto" varied-python env KAYA_SELFTEST=varied KAYA_LIB="$LIB" \
        python3 guests/python/varied.py
    drain
done
drain
timing legs
media_server_stop

for kaya_slot in "${WAYLAND_POOL[@]}"; do
    kill "$(cat "/tmp/xdg-wl-$kaya_slot/sway.pid" 2>/dev/null)" 2>/dev/null
done

xvfb-run -a bash -c "
    \"$CARGO_TARGET_DIR/debug/examples/milestone2\" &
    sleep 3
    import -window root /work/target-linux/shot-linux.png
    kill %1
" 2>/dev/null || true

flightrec_flush
# Suites accumulate failures rather than abort, so a truncated log must
# still end with the answer.
kaya_exclusive_summary linux
if [ "${KAYA_QUIET:-}" = only ] && [ -z "${KAYA_ONLY:-}" ] && [ "$KAYA_LEGS_TAKEN" = 0 ]; then
    echo "run-suites: KAYA_QUIET=only ran no leg of the QUIET scenes ($KAYA_QUIET_SCENES) — no verdict" >&2
    exit 1
fi
if [ -n "${KAYA_ONLY:-}" ] && [ "$KAYA_LEGS_TAKEN" = 0 ]; then
    echo "run-suites: KAYA_ONLY=$KAYA_ONLY matched no leg of this runner — no verdict" >&2
    exit 3
fi
if [ -n "${KAYA_ONLY:-}" ]; then
    echo "run-suites: filtered run — KAYA_ONLY=$KAYA_ONLY, $KAYA_LEGS_TAKEN leg(s)"
fi
if [ "$status" = 0 ]; then echo "run-suites: ALL PASS"; else echo "run-suites: FAILURES ABOVE"; fi
exit "$status"
