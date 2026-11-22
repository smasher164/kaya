#!/usr/bin/env python3
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent.parent / "lib"))
from kaya_gate import ROOT, dev_shell_or_die

dev_shell_or_die()

# Build, install, and self-test the scenes in the Android emulator.
# Usage: tools/android/run-emulator.py [compose|jvm|go|python|all]
#
# stdout is invisible to an Android app process, so selftest results are
# read from logcat. The roster, the per-leg modifiers and the
# declared-off lists (split and panels are desktop-only BY DESIGN) are
# DATA: tools/lib/lanes/android.py, the source the gates import too.

import atexit
import contextlib
import datetime
import hashlib
import json
import os
import re
import shutil
import signal
import subprocess
import zipfile
import tempfile
import threading
import time

from packaging import android as packaging_android
from packaging import mark
from packaging import identity as app_identity
from lanes import android as lane
import android_modem
import content_fresh
import exclusive
import only  # noqa: E402
import scene_cut
import secure_scan
import flightrec_lane
import verdict as verdict_reader
import lane_health
import media_server
import android_sockets
import emulator_capture

# Device output is not clean UTF-8 (docs/traps.md, "NOT UTF-8").
TEXT = {"text": True, "encoding": "utf-8", "errors": "replace"}



def crash_heads(crash):
    """The lines that name a crash's cause: a panic, an abort message, and a
    JVM exception's FATAL line WITH the exception and message under it and
    every `Caused by:` (docs/traps.md, the Compose crash whose sentence the
    stack's tail dropped)."""
    heads, under = [], False
    for ln in crash.splitlines():
        if re.search(r"panicked at|Abort message|FATAL EXCEPTION|Caused by:", ln):
            heads.append(ln)
            under = "FATAL EXCEPTION" in ln
        elif under and "\tat " not in ln:
            heads.append(ln)
        else:
            under = False
    return heads

def run(argv, **kw):
    return subprocess.run(argv, check=False, **kw)


def out_of(argv, stderr=subprocess.DEVNULL):
    got = subprocess.run(argv, stdout=subprocess.PIPE, stderr=stderr,
                         check=False, **TEXT)
    return got.stdout


def die(msg):
    print(msg, file=sys.stderr)
    sys.exit(1)


def cargo_ndk(args):
    return content_fresh.cargo(
        lambda: run(["cargo", "ndk", "-t", "arm64-v8a", *args]).returncode,
        ROOT / "target/aarch64-linux-android/debug", content_fresh.examples_in(args),
        "lib{name}.so", "run-emulator")


# Two clocks: the lane's phases, and the suites' builds, which run on their own
# thread (SuiteBuilds).
_t0 = {"lane": time.monotonic(), "build": time.monotonic()}


def timing(phase, clock="lane"):
    now = time.monotonic()
    print(f"TIMING {phase} {int(now - _t0[clock])}s", flush=True)
    _t0[clock] = now


# NO check-targets HERE (the maintainer, 2026-10-06; docs/traps.md, the
# lanes' duplicate target checks): each suite's build compiles the target.

SUITE = sys.argv[1] if len(sys.argv) > 1 else "all"
# An unknown suite name is refused rather than run as zero legs, which
# would print ALL PASS having run nothing.
if SUITE not in (*lane.SUITES, "all"):
    die(f"run-emulator: unknown suite {SUITE!r} (one of: "
        f"{', '.join((*lane.SUITES, 'all'))})")
os.chdir(ROOT)

for gen in ("gen-header", "gen-bindings"):
    if run([str(ROOT / f"tools/{gen}.py"), "--check"]).returncode != 0:
        sys.exit(1)
timing("preflight")

# The emulator/snapshot state library stays SHELL: tools/probe-env.sh
# sources it too, so it is called through this bridge rather than
# copied (docs/runner-conversion-plan.md §6).
AESTATE = ROOT / "tools/lib/android-emulator-state.sh"


def aestate(fn, *args):
    argv = ["bash", "-c", f'source "{AESTATE}"; "$@"', "_", fn, *args]
    got = subprocess.run(argv, stdout=subprocess.PIPE,
                         stderr=subprocess.DEVNULL, check=False, **TEXT)
    return got.returncode, got.stdout


if run(["bash", str(AESTATE), "--selftest"]).returncode != 0:
    sys.exit(1)

# AVDs live under target/ so nothing leaks into $HOME.
os.environ["ANDROID_AVD_HOME"] = str(ROOT / "target/avd")
pathlib.Path(os.environ["ANDROID_AVD_HOME"]).mkdir(parents=True,
                                                   exist_ok=True)
AVD = "kaya"
IMAGE = "system-images;android-35;google_apis;arm64-v8a"
GUEST_EMULATOR_ID = "/data/local/tmp/kaya-emulator-identity"
_rc, _state = aestate("android_emulator_state_id",
                      os.environ.get("ANDROID_SDK_ROOT", ""))
if _rc != 0 or "\n" not in _state.strip():
    die("run-emulator: could not resolve the emulator state identity")
EMULATOR_EXE, SYSTEM_IMAGE_DIR = _state.strip().split("\n", 1)
# One tablet alongside the phone pool, for exactly one reason: every
# pool device is 360dp wide (KAYA_ANDROID_LCD below), an unambiguously
# COMPACT window, and Material shows two panes only at 840dp — so nothing
# else in this lane observes the list-detail SPLIT arm, and a wrong one
# compiled and passed everything.
TABLET_AVD = "kaya-tablet"

_avds = out_of(["avdmanager", "list", "avd", "-c"]).splitlines()
if AVD not in _avds:
    run(["avdmanager", "create", "avd", "-n", AVD, "-k", IMAGE],
        input="no\n", stdout=subprocess.DEVNULL, **TEXT)
if TABLET_AVD not in _avds:
    # medium_tablet: a 2560x1600 panel at density 320 whose NATURAL
    # orientation is landscape, so a headless instance comes up at
    # 1280dp, past Material's 840. Measured both ways: rotated to
    # portrait the same device reports 800dp, INSIDE the 400..840 band.
    # config.ini's hw.initialOrientation does NOT decide this, which is
    # why the width is ASSERTED at boot below.
    run(["avdmanager", "create", "avd", "-n", TABLET_AVD, "-k", IMAGE,
         "-d", "medium_tablet"],
        input="no\n", stdout=subprocess.DEVNULL, **TEXT)

# All pool instances share the one AVD READ-ONLY — the sharing rule is
# all-or-nothing, a read-write instance locks every sibling out — and
# read-only instances quickboot from the snapshot in ~2-4s. The snapshot
# itself can only be written by a read-write instance. Pool instances
# stay warm across runs on purpose (docs/traps.md, "An Android toolchain
# move outlives its dev shell").
if not os.environ.get("KAYA_ANDROID_EMUS", "4").isdigit():
    die("run-emulator: KAYA_ANDROID_EMUS must be a positive integer")
POOL = int(os.environ.get("KAYA_ANDROID_EMUS", "4"))
if POOL < 1:
    die("run-emulator: KAYA_ANDROID_EMUS must be at least 1")
TABLET_PORT = 5554 + 2 * POOL
TABLET_SERIAL = f"emulator-{TABLET_PORT}"

# The `drag` verb's injection budget (docs/dnd-plan.md D10): how many
# times one request may be injected while the app has not acked it, and
# how long after an injection ends before the next is allowed. The retry
# is for a press that never became a drag, and that try costs the hold
# alone — three of them and their two gaps come to 16s of the verb's own
# 20s ack ceiling. A try that DID start is not retried at all (the
# in-flight check below), so the long ones are never repeated.
DRAG_INJECT_TRIES = 3
DRAG_INJECT_RETRY_S = 2.0

# THE GESTURE IS BUILT BY HAND, GATED ON THE APP'S OWN START AND PACED BY
# THE HOST'S LOAD (docs/deferred.md's android `dnd-compose` drag WATCH,
# twenty-four sightings). `input draganddrop` is ONE guest-side command
# running a FIXED schedule the runner cannot look into — the press,
# Android's own long-press wait, the moves, the release — so its moves are
# spent whether or not the drag session exists yet, which is exactly what
# the twenty-third sighting read: `KAYA_DRAG_STARTED`, then `ended op=0
# entered=0` with an aim inside both boxes and no DRAG_LOCATION ever
# reaching the app. `input motionevent DOWN|MOVE|UP` (on the pool's image,
# API 35) lets the runner press, WAIT for KAYA_DRAG_STARTED and only then
# walk the moves, so no move can precede the session. Measured on a quiet
# emulator 2026-09-06: the long press fires 497ms after a DOWN followed by
# nothing, each `input motionevent` costs ~20ms, and the drop is taken.
#
# THE WALK'S OWN WINDOW still follows the load, for the OTHER suspect in
# the same reading — a system that compressed the moves past a small
# target: the request's ms at or under DRAG_QUIET_LOAD, proportional above
# it, capped. Deterministic given the host, free when quiet, longest
# exactly when the emulator is slowest. NO RETRY rides on the outcome:
# `ended op=0 entered=0` is also what the dnd scene's own `drag ended
# none` step asserts, and the runner cannot tell the two apart.
DRAG_QUIET_LOAD = 8.0
DRAG_DURATION_CAP_MS = 4500

# THE HELD PRESS IS A DEVICE-GLOBAL SWITCH: a pointer left down makes the
# next DOWN on that device "Invalid DOWN event - pointers already down"
# (InputDispatcher, measured the same day), and this pool stays warm
# across runs — so the release is in the teardown, in a `finally`, AND
# ahead of every press, an UP costing one logged line when nothing is
# down.
DRAG_HOLD_MS = 4000
DRAG_MOVE_MIN_MS = 150
# EIGHT, because every move is its own `adb shell input` and the guest
# pays an app_process for each: ~20ms on a quiet emulator and ~190ms
# under a matrix-shaped load (measured 2026-09-06, sixteen moves costing
# 3.8s of round trip on top of the 4.5s they were pacing). Eight is the
# walk the two-command probe was measured green with.
DRAG_MOVES_MAX = 8

# The scaling's own doctored reading, and NOTHING a lane records: a
# whole-lane run (`all`, which is the matrix's own invocation) refuses it,
# because a forced reading there would put a duration on the record that
# the host never justified. A single-suite run is a hand probe by
# definition and takes it, with the forcing printed here and again on
# every injection line.
DRAG_LOAD_FORCED = os.environ.get("KAYA_DRAG_LOAD", "")
if DRAG_LOAD_FORCED:
    try:
        _forced = float(DRAG_LOAD_FORCED)
    except ValueError:
        die(f"run-emulator: KAYA_DRAG_LOAD={DRAG_LOAD_FORCED!r} is not a "
            f"number")
    if _forced < 0:
        die(f"run-emulator: KAYA_DRAG_LOAD={DRAG_LOAD_FORCED} is negative")
    if SUITE == "all":
        die("run-emulator: KAYA_DRAG_LOAD forces the drag duration's load "
            "reading and this is a whole-lane run — its log would record "
            "durations the host never justified. Probe one suite "
            f"({', '.join(lane.SUITES)}) instead.")
    print(f"run-emulator: KAYA_DRAG_LOAD={DRAG_LOAD_FORCED} — every drag's "
          f"duration is scaled off THAT reading and not this host's. A "
          f"probe run; nothing here is a measurement of the host.",
          flush=True)


def drag_load():
    """The one-minute load average the next injection is scaled by."""
    return float(DRAG_LOAD_FORCED) if DRAG_LOAD_FORCED else os.getloadavg()[0]


def drag_duration(asked_ms, load1):
    """The ms the walk is spread over for a request that asked for
    `asked_ms` on a host reading `load1`. Pure, so the scaling can be
    watched moving and watched holding still (drag_duration_selftest)."""
    if load1 <= DRAG_QUIET_LOAD:
        return asked_ms
    return max(asked_ms, min(DRAG_DURATION_CAP_MS,
                             round(asked_ms * load1 / DRAG_QUIET_LOAD)))


def drag_duration_spelled(asked_ms, load1):
    """(the ms, the injection line's own clause) — a failed leg's reading
    names the schedule that actually ran, not the one that was asked for."""
    ms = drag_duration(asked_ms, load1)
    return ms, (f"{ms}ms (asked {asked_ms}ms, one-minute load "
                f"{load1:.2f}{' FORCED' if DRAG_LOAD_FORCED else ''})")


def drag_moves(ms):
    """(how many moves the walk takes, the wall gap between them) for a
    gesture the host's load bought `ms` for. Paced rather than burst: the
    other half of the sixth sighting's reading is a system that compressed
    the moves past a small target, and a walk fired as fast as adb can
    round-trip is 20ms a move."""
    n = max(4, min(DRAG_MOVES_MAX, int(ms // DRAG_MOVE_MIN_MS)))
    return n, ms / n / 1000.0


def drag_duration_selftest():
    """The scaling watched moving AND watched holding still, on every
    launch — the runner is the only place this rule exists, and a guard
    nobody has seen fail is worse than none (CLAUDE.md invariant 3)."""
    held = 0
    for load1 in (0.0, 1.9, DRAG_QUIET_LOAD):
        got, line = drag_duration_spelled(1500, load1)
        if got != 1500 or "1500ms (asked 1500ms" not in line:
            die(f"run-emulator: SELF-TEST FAIL — a one-minute load of "
                f"{load1} moved the drag duration to {got}ms ({line}); at "
                f"or under {DRAG_QUIET_LOAD} it is the request's own")
        held += 1
    moved = 0
    for load1, want in ((12.0, 2250), (16.0, 3000), (24.0, 4500),
                        (264.0, DRAG_DURATION_CAP_MS)):
        got, line = drag_duration_spelled(1500, load1)
        if got != want:
            die(f"run-emulator: SELF-TEST FAIL — a one-minute load of "
                f"{load1} bought {got}ms of drag, wanted {want}ms")
        if f"{want}ms (asked 1500ms, one-minute load {load1:.2f}" not in line:
            die(f"run-emulator: SELF-TEST FAIL — the injection line reads "
                f"{line!r}, which does not carry the {want}ms it ran")
        moved += 1
    if drag_duration(6000, 400.0) != 6000:
        die("run-emulator: SELF-TEST FAIL — the cap shortened a request "
            "that already asked for longer than it")
    paced = 0
    for ms in (1500, 2250, 3000, DRAG_DURATION_CAP_MS):
        n, gap = drag_moves(ms)
        if n < 4 or n > DRAG_MOVES_MAX:
            die(f"run-emulator: SELF-TEST FAIL — {ms}ms of drag walks in "
                f"{n} moves, outside 4..{DRAG_MOVES_MAX}")
        if abs(n * gap * 1000 - ms) > 1:
            die(f"run-emulator: SELF-TEST FAIL — {n} moves {gap * 1000:.0f}ms "
                f"apart spend {n * gap * 1000:.0f}ms of the {ms}ms the load "
                f"bought")
        if gap * 1000 < DRAG_MOVE_MIN_MS:
            die(f"run-emulator: SELF-TEST FAIL — {ms}ms of drag paces its "
                f"moves {gap * 1000:.0f}ms apart, under the "
                f"{DRAG_MOVE_MIN_MS}ms a move needs to not be coalesced")
        paced += 1
    print(f"run-emulator: the drag duration held at 1500ms for {held} "
          f"quiet loads and grew for {moved} loaded ones (cap "
          f"{DRAG_DURATION_CAP_MS}ms), and {paced} durations walked in "
          f"4..{DRAG_MOVES_MAX} paced moves", flush=True)


drag_duration_selftest()


# docs/traps.md 2026-09-11: the core's stderr reaches logcat through a
# bridge (crates/kaya/src/android.rs forward_stderr_to_logcat), and a bridge
# that died would be as silent as the hole it replaced — so the lane counts
# the legs whose logcat carried the core's own metrics line and refuses at
# its end when none did.
CORE_DIAG = {"legs": 0, "seen": 0}
CORE_DIAG_LINE = "KAYA_DIAG core metrics"


def adb(serial, *args, **kw):
    return run(["adb", "-s", serial, *args], **kw)


def adb_out(serial, *args):
    return out_of(["adb", "-s", serial, *args])


def _log_tail(serial):
    log = ROOT / f"target/emu-{serial.removeprefix('emulator-')}.log"
    if log.is_file():
        for line in log.read_text(encoding="utf-8",
                                  errors="replace").splitlines()[-5:]:
            print(line, file=sys.stderr)


def boot_wait(serial, proc):
    tries = 0
    while "1" not in adb_out(serial, "shell", "getprop",
                             "sys.boot_completed"):
        if proc is not None and proc.poll() is not None:
            print(f"{serial} exited before Android completed boot; "
                  f"emulator log tail:", file=sys.stderr)
            _log_tail(serial)
            return False
        tries += 1
        if tries > 120:
            print(f"{serial} did not boot; emulator log tail:",
                  file=sys.stderr)
            _log_tail(serial)
            return False
        time.sleep(1)
    return True


def avd_name(serial):
    rc, got = aestate("android_avd_name", serial)
    return got.strip() if rc == 0 else None


def connected_emulators():
    out = []
    for line in out_of(["adb", "devices"]).splitlines():
        fields = line.split()
        if (len(fields) == 2 and fields[1] == "device"
                and re.fullmatch(r"emulator-[0-9]+", fields[0])):
            out.append(fields[0])
    return out


def device_present(serial):
    return "device" in adb_out(serial, "get-state")


def wait_device_gone(serial):
    for _ in range(150):
        if not device_present(serial):
            return True
        time.sleep(0.2)
    print(f"run-emulator: {serial} did not stop within 30 seconds",
          file=sys.stderr)
    return False


def stop_avd_instance(serial, expected):
    actual = avd_name(serial)
    if actual is None:
        print(f"run-emulator: could not identify the AVD on {serial}; "
              f"refusing to stop it", file=sys.stderr)
        return False
    if actual != expected:
        print(f"run-emulator: {serial} is {actual}, not {expected}; "
              f"refusing to stop it", file=sys.stderr)
        return False
    if adb(serial, "emu", "kill", stdout=subprocess.DEVNULL,
           stderr=subprocess.DEVNULL).returncode != 0:
        return False
    return wait_device_gone(serial)


def stop_all_avd_instances(expected):
    for serial in connected_emulators():
        if avd_name(serial) == expected:
            if not stop_avd_instance(serial, expected):
                return False
    return True


def wait_emulator_exit(proc, label):
    try:
        proc.wait(timeout=30)
    except subprocess.TimeoutExpired:
        print(f"run-emulator: {label} did not exit within 30 seconds",
              file=sys.stderr)
        return False
    if proc.returncode != 0:
        print(f"run-emulator: {label} exited nonzero after emulator "
              f"console kill", file=sys.stderr)
        return False
    return True


# THE POOL PHONE'S PANEL (ruled 2026-09-05): 360x800dp at density 160 — the
# most common Android phone box (Galaxy class) at the cheapest density
# software rendering draws, 1.4x the pixels of avdmanager's 320x640
# default, which no shipping phone is and which put a three-column form off
# both edges before any real phone would have. NOT the Pixel's 412: that is
# inside the 400..840 band where the platforms disagree about pane count,
# and the pool-width assertion below refuses it. KAYA_ANDROID_LCD ("WxH")
# is the hand knob for an edge-case run at 320x640: the quickboot snapshot
# is tied to the panel, so a changed size reseeds it once.
LCD = os.environ.get("KAYA_ANDROID_LCD", "360x800")


def shape_pool_panel(avd):
    parts = LCD.split("x")
    if len(parts) != 2 or not all(x.isdigit() for x in parts):
        die(f"run-emulator: KAYA_ANDROID_LCD wants WxH in dp, got {LCD!r}")
    want = {"hw.lcd.width": parts[0], "hw.lcd.height": parts[1],
            "hw.lcd.density": "160"}
    avd_dir = pathlib.Path(os.environ["ANDROID_AVD_HOME"]) / f"{avd}.avd"
    ini = avd_dir / "config.ini"
    lines = ini.read_text(encoding="utf-8").splitlines()
    have = dict(ln.split("=", 1) for ln in lines if "=" in ln)
    if all(have.get(k) == v for k, v in want.items()):
        return
    if not stop_all_avd_instances(avd):
        die(f"run-emulator: could not stop {avd} to reshape its panel")
    kept = [ln for ln in lines if ln.split("=", 1)[0] not in want]
    kept += [f"{k}={v}" for k, v in want.items()]
    ini.write_text("\n".join(kept) + "\n", encoding="utf-8")
    shutil.rmtree(avd_dir / "snapshots/default_boot", ignore_errors=True)
    (avd_dir / ".kaya-default-boot-id").unlink(missing_ok=True)
    print(f"run-emulator: {avd} panel is now {parts[0]}x{parts[1]}dp at "
          f"density 160 (was {have.get('hw.lcd.width')}x"
          f"{have.get('hw.lcd.height')}); the quickboot snapshot reseeds")


# THE CAPTURE LEGS' CAMERAS (docs/capture-plan.md §7): the phone AVD's
# front and back cameras are each an `imagefile:` of one flat colour out of
# the core's synthetic table (tools/lib/emulator_capture.py). In the AVD and
# not on the command line: the camera list is the GUEST's, taken at boot, so
# a flag over the read-only snapshot leaves the snapshot's cameras
# (docs/probes/capture-2026-10-01/compose-measured.md). A change reseeds the
# snapshot once, as the panel's does.
CAMERA_DIR = ROOT / "target/avd/kaya-cameras"


def shape_pool_cameras(avd):
    images = emulator_capture.camera_images(CAMERA_DIR)
    want = {"hw.camera.front": f"imagefile:{images['front']}",
            "hw.camera.back": f"imagefile:{images['back']}"}
    avd_dir = pathlib.Path(os.environ["ANDROID_AVD_HOME"]) / f"{avd}.avd"
    ini = avd_dir / "config.ini"
    lines = ini.read_text(encoding="utf-8").splitlines()
    have = dict(ln.split("=", 1) for ln in lines if "=" in ln)
    if all(have.get(k) == v for k, v in want.items()):
        return
    if not stop_all_avd_instances(avd):
        die(f"run-emulator: could not stop {avd} to give it the capture cameras")
    kept = [ln for ln in lines if ln.split("=", 1)[0] not in want]
    kept += [f"{k}={v}" for k, v in want.items()]
    ini.write_text("\n".join(kept) + "\n", encoding="utf-8")
    shutil.rmtree(avd_dir / "snapshots/default_boot", ignore_errors=True)
    (avd_dir / ".kaya-default-boot-id").unlink(missing_ok=True)
    print(f"run-emulator: {avd}'s cameras are now {want} (were "
          f"{have.get('hw.camera.front')}, {have.get('hw.camera.back')}); the "
          f"quickboot snapshot reseeds")


# THE WALL'S ANDROID HALF (docs/capture-plan.md §7): an emulator this runner
# starts never hears the host's microphone or sees the host's camera. Every
# launch goes through here, and an AVD naming a webcam is refused too.
HOST_DEVICE_FLAGS = ("-allow-host-audio", "-webcam", "hostmicon")


def refuse_host_devices(argv, avd):
    said = [a for a in argv if any(flag in a for flag in HOST_DEVICE_FLAGS)
            or a.startswith("webcam")]
    ini = pathlib.Path(os.environ["ANDROID_AVD_HOME"]) / f"{avd}.avd/config.ini"
    said += [ln for ln in ini.read_text(encoding="utf-8").splitlines()
             if ln.startswith("hw.camera.") and "webcam" in ln]
    if said:
        die(f"run-emulator: refusing to start {avd} with {said}: a lane never "
            f"reaches the host's camera or microphone (docs/capture-plan.md §7)")
    return argv


# The emulator's own audio is off (the pool's -no-audio), and its gRPC
# endpoint is on, localhost and token-guarded, for the capture legs' tone.
def emulator_argv(avd, port, *head):
    grpc = emulator_capture.GRPC_BASE + port - emulator_capture.CONSOLE_BASE
    return refuse_host_devices(
        ["emulator", "-avd", avd, *head, "-no-window", *AUDIO_FLAGS,
         "-no-boot-anim", "-gpu", "swiftshader_indirect", "-port", str(port),
         "-grpc", str(grpc), "-grpc-use-token"], avd)


AUDIO_FLAGS = ("-no-audio",)


def make_snapshot(avd, port):
    serial = f"emulator-{port}"
    avd_dir = pathlib.Path(os.environ["ANDROID_AVD_HOME"]) / f"{avd}.avd"
    snapshot = avd_dir / "snapshots/default_boot"
    marker = avd_dir / ".kaya-default-boot-id"
    log = ROOT / f"target/emu-{port}.log"
    if avd not in (AVD, TABLET_AVD):
        print(f"run-emulator: refusing to manage unknown AVD {avd}",
              file=sys.stderr)
        return False
    rc, _ = aestate("android_snapshot_state_current", str(marker),
                    str(snapshot), EMULATOR_EXE, SYSTEM_IMAGE_DIR)
    if rc == 0:
        return True
    print(f"== emulator state moved; reseeding quickboot snapshot for "
          f"{avd} ==")
    if not stop_all_avd_instances(avd):
        return False
    if device_present(serial):
        print(f"run-emulator: {serial} is occupied by another AVD; "
              f"refusing to replace it", file=sys.stderr)
        return False
    shutil.rmtree(snapshot, ignore_errors=True)
    marker.unlink(missing_ok=True)
    with open(log, "w", encoding="utf-8") as lf:
        builder = subprocess.Popen(
            emulator_argv(avd, port, "-no-snapshot-load"),
            stdout=lf, stderr=lf)
    if not boot_wait(serial, builder):
        return False
    if adb(serial, "shell", "rm", "-f", GUEST_EMULATOR_ID).returncode != 0:
        return False
    if adb(serial, "emu", "kill", stdout=subprocess.DEVNULL,
           stderr=subprocess.DEVNULL).returncode != 0:
        return False
    if not wait_emulator_exit(builder, f"{avd} snapshot builder"):
        return False
    if not (snapshot / "snapshot.pb").is_file():
        print(f"run-emulator: {avd} snapshot builder wrote no fresh "
              f"snapshot.pb", file=sys.stderr)
        return False
    bad = [ln for ln in log.read_text(encoding="utf-8",
                                      errors="replace").splitlines()
           if re.search(r"unable to lock snapshot save|Snapshots have "
                        r"been disabled|Failed to save snapshot", ln)]
    if bad:
        print(f"run-emulator: {avd} snapshot builder reported that it "
              f"could not save:", file=sys.stderr)
        print("\n".join(bad), file=sys.stderr)
        return False
    rc, _ = aestate("android_write_snapshot_state", str(marker),
                    EMULATOR_EXE, SYSTEM_IMAGE_DIR)
    return rc == 0


# docs/traps.md, the pool another worktree started: the guest identity names
# the AVD and the toolchain, both the same in every checkout, so the AVD's
# DIRECTORY is asked of the emulator itself.
def avd_dir_of(serial):
    for line in adb_out(serial, "emu", "avd", "path").splitlines():
        line = line.strip()
        if line and line != "OK":
            return line
    return None


def avd_dir_refusal(reported, avd):
    want = pathlib.Path(os.environ["ANDROID_AVD_HOME"]) / f"{avd}.avd"
    if reported is None:
        return "the emulator console did not answer `avd path`"
    if not pathlib.Path(reported).is_dir():
        return (f"it runs {avd} out of {reported}, which no longer exists, "
                f"so its cameras and disks are files nobody can read; this "
                f"lane's is {want}")
    if pathlib.Path(reported).resolve() != want.resolve():
        return (f"it runs {avd} out of {reported}, another checkout's AVD; "
                f"this lane's is {want}")
    return None


def avd_dir_refusal_selftest():
    scratch = pathlib.Path(tempfile.mkdtemp(prefix="kaya-avd-dir-"))
    try:
        mine = pathlib.Path(os.environ["ANDROID_AVD_HOME"]) / f"{AVD}.avd"
        other = scratch / "other" / f"{AVD}.avd"
        other.mkdir(parents=True)
        gone = scratch / "gone" / f"{AVD}.avd"
        mine.mkdir(parents=True, exist_ok=True)
        cases = [(str(mine), None), (str(other), "another checkout's"),
                 (str(gone), "no longer exists"), (None, "did not answer")]
        reds = 0
        for reported, want in cases:
            got = avd_dir_refusal(reported, AVD)
            if (got is None) != (want is None) or (want and want not in got):
                die(f"run-emulator: SELF-TEST FAIL — the AVD directory check "
                    f"answered {got!r} for {reported!r}, wanted {want!r}")
            reds += got is not None
    finally:
        shutil.rmtree(scratch, ignore_errors=True)
    print(f"run-emulator: the AVD directory check refused {reds} of "
          f"{len(cases)} directories (another checkout's, a deleted one, "
          f"no answer) and admitted this lane's", flush=True)


def live_instance_current(serial, avd):
    rc, _ = aestate("android_live_instance_current", serial, avd,
                    EMULATOR_EXE, SYSTEM_IMAGE_DIR, GUEST_EMULATOR_ID)
    if rc != 0:
        return False
    why = avd_dir_refusal(avd_dir_of(serial), avd)
    if why is not None:
        print(f"run-emulator: {serial} is not this lane's: {why}")
        return False
    return True


READERS = []
# docs/traps.md, the host out of memory under a matrix: each device's real
# footprint just after its cold boot, which admission compares against.
FOOTPRINT_STATE = ROOT / "target/android-emulator-footprints.json"


def footprint_now(serial):
    args_text, ps_problem = lane_health.host_args_text()
    pid = None if ps_problem else lane_health.emulator_pids(args_text).get(
        lane_health.serial_port(serial))
    text, problem = lane_health.footprint_text(pid) if pid else ("", None)
    return pid, ps_problem, text, problem


def memory_admits(serial, avd):
    state, state_problem = lane_health.emulator_state_load(FOOTPRINT_STATE)
    restart, sentence = lane_health.emulator_admission(serial, avd, *footprint_now(serial),
                                                       state, state_problem)
    lane_health.say("android", "admission", sentence)
    return not restart


def record_footprint_baseline(serial, avd):
    state, state_problem = lane_health.emulator_state_load(FOOTPRINT_STATE)
    if state_problem:
        lane_health.say("android", "admission", f"emulator {serial}: the baseline state was "
                        f"unreadable ({state_problem}); starting it afresh")
    now = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    sentence = lane_health.emulator_baseline(serial, avd, *footprint_now(serial), state, now)
    problem = lane_health.emulator_state_save(FOOTPRINT_STATE, state)
    lane_health.say("android", "admission",
                    sentence + (f"; the state could not be written ({problem})" if problem else
                                f", in {FOOTPRINT_STATE.relative_to(ROOT)}"
                                if serial in state else ""))


def launch_reader(port, expected_avd):
    serial = f"emulator-{port}"
    if live_instance_current(serial, expected_avd):
        grpc, why = emulator_capture.discovery(serial)
        if grpc is not None and memory_admits(serial, expected_avd):
            return True
        if grpc is None:
            # Started before the capture legs' gRPC endpoint was part of the
            # launch: the instance is current in everything but that.
            print(f"run-emulator: {serial} has no gRPC endpoint ({why}); restarting it")
        if not stop_avd_instance(serial, expected_avd):
            return False
    if device_present(serial):
        actual = avd_name(serial)
        if actual is None:
            print(f"run-emulator: could not identify {serial}; refusing "
                  f"to replace it", file=sys.stderr)
            return False
        print(f"run-emulator: {serial} is {actual} but has no current "
              f"live-instance identity; restarting it")
        if actual in (AVD, TABLET_AVD):
            if not stop_avd_instance(serial, actual):
                return False
        else:
            print(f"run-emulator: {serial} belongs to foreign AVD "
                  f"{actual}; refusing to replace it", file=sys.stderr)
            return False
    with open(ROOT / f"target/emu-{port}.log", "w",
              encoding="utf-8") as lf:
        proc = subprocess.Popen(
            emulator_argv(expected_avd, port, "-read-only", "-snapshot",
                          "default_boot", "-force-snapshot-load"),
            stdout=lf, stderr=lf)
    READERS.append((port, expected_avd, proc))
    return True


def finish_reader(port, expected_avd, proc):
    serial = f"emulator-{port}"
    log = ROOT / f"target/emu-{port}.log"
    if not boot_wait(serial, proc):
        return False
    actual = avd_name(serial)
    if actual != expected_avd:
        print(f"run-emulator: {serial} booted {actual}, wanted "
              f"{expected_avd}", file=sys.stderr)
        return False
    rc, _ = aestate("android_snapshot_log_clean", str(log))
    if rc != 0:
        _rc2, observed = aestate("android_snapshot_log_failure", str(log))
        print(f"run-emulator: {serial} did not restore the required "
              f"quickboot snapshot:", file=sys.stderr)
        print(f"  {observed.strip() or 'emulator log missing'}",
              file=sys.stderr)
        return False
    if adb(serial, "shell", "test", "-e", GUEST_EMULATOR_ID,
           stdout=subprocess.DEVNULL,
           stderr=subprocess.DEVNULL).returncode == 0:
        print(f"run-emulator: {serial} restored a snapshot carrying a "
              f"live-instance identity", file=sys.stderr)
        print(f"  reseed {expected_avd}; a reader must identify only "
              f"its own overlay", file=sys.stderr)
        return False
    rc, _ = aestate("android_write_guest_identity", serial,
                    GUEST_EMULATOR_ID, EMULATOR_EXE, SYSTEM_IMAGE_DIR,
                    expected_avd)
    if rc != 0:
        print(f"run-emulator: {serial} did not retain its emulator "
              f"identity", file=sys.stderr)
        return False
    record_footprint_baseline(serial, expected_avd)
    return True


avd_dir_refusal_selftest()
shape_pool_panel(AVD)
shape_pool_cameras(AVD)
if not make_snapshot(AVD, 5554):
    sys.exit(1)
if not make_snapshot(TABLET_AVD, TABLET_PORT):
    sys.exit(1)

SERIALS = []
for i in range(POOL):
    port = 5554 + 2 * i
    SERIALS.append(f"emulator-{port}")
    if not launch_reader(port, AVD):
        sys.exit(1)
# The tablet takes the port after the pool's and is NOT a pool member:
# a leg that claimed it from the pool would leave the other legs' size
# class up to a race.
if not launch_reader(TABLET_PORT, TABLET_AVD):
    sys.exit(1)

# THE LANE'S FOREIGN CLIPBOARD APP: this host has no `cmd clipboard`, so
# the outside process is an APK that seeds from the BACKGROUND and reads
# back as the DEFAULT IME, whose reads ClipboardService admits before it
# checks focus (docs/clipboard-plan.md §7 finding 1). A SEPARATE GRADLE
# BUILD from android/'s: a harness-only APK must never be one `assemble`
# away from the module graph the apps ship.
CLIPHELPER_PKG = "dev.kaya.cliphelper"
CLIPHELPER_IME = f"{CLIPHELPER_PKG}/.HelperIme"
CLIPHELPER_APK = (ROOT / "tools/android/cliphelper/app/build/outputs/"
                         "apk/debug/app-debug.apk")
if run(["gradle", "--console=plain", "-q", ":app:assembleDebug"],
       cwd=ROOT / "tools/android/cliphelper").returncode != 0:
    sys.exit(1)
if not CLIPHELPER_APK.is_file():
    print("run-emulator: the clipboard helper build produced no apk at",
          file=sys.stderr)
    print(f"  {CLIPHELPER_APK}", file=sys.stderr)
    sys.exit(1)

for _port, _avd, _proc in READERS:
    if not finish_reader(_port, _avd, _proc):
        sys.exit(1)
for _serial in SERIALS:
    if not live_instance_current(_serial, AVD):
        die(f"run-emulator: {_serial} is not a current {AVD} instance")
if not live_instance_current(TABLET_SERIAL, TABLET_AVD):
    die(f"run-emulator: {TABLET_SERIAL} is not a current {TABLET_AVD} "
        f"instance")


# THE DEVICE IS THIS LANE'S WIDTH, so it owes the rule a resize owes:
# check-steps forbids an expect_split between 400 and 840dp, the band
# where GNOME, Material and TwoPaneView legitimately disagree about pane
# count. Read the dp the apps actually see (`am get-config`'s w<N>dp —
# the device's own answer, not width/density arithmetic a skin could
# make a lie) and refuse a device inside the band.
def assert_outside_band(serial, label):
    m = re.search(r"-w([0-9]+)dp-",
                  adb_out(serial, "shell", "am", "get-config"))
    if not m:
        die(f"{label} ({serial}): could not read the display width in "
            f"dp")
    dp = int(m.group(1))
    if 400 <= dp < 840:
        die(f"{label} ({serial}) is {dp}dp wide, inside the 400..840 "
            f"band where the platforms disagree about pane count — the "
            f"listdetail leg would fail there for a reason that is not "
            f"a bug")
    print(f"{label}: {dp}dp")


assert_outside_band(SERIALS[0], "phone pool")
assert_outside_band(TABLET_SERIAL, "tablet")


# THE DEVICE'S NETWORK IS THE MODEM'S, never the virtual WiFi: under host load
# the guest misses the virtual AP's beacons and drops the association for
# seconds, failing whatever fetch is in flight (docs/traps.md, the virtual
# WiFi the host's load disconnected). The snapshot restores with WiFi on, so
# every run turns it off and reads back that the default network is cellular;
# a modem out of service is set home (tools/lib/android_modem.py).
def modem_network(serial, label):
    ok, said = android_modem.modem_network(serial, label)
    if not ok:
        die(said)
    print(said)


for _serial in SERIALS:
    modem_network(_serial, "phone pool")
modem_network(TABLET_SERIAL, "tablet")

status = 0
timing("boot")
lane_health.android_report("android", "start", [*SERIALS, TABLET_SERIAL])

if os.environ.get("KAYA_RECORD"):
    if not (shutil.which("ffmpeg") and shutil.which("ffprobe")):
        die("recording mode needs ffmpeg/ffprobe — run inside nix "
            "develop")
    if run([str(ROOT / "tools/harness-extract.sh"),
            "--selftest"]).returncode != 0:
        sys.exit(1)

# drain() closes the suite before the next build and stage.
LEGS_DIR = pathlib.Path(tempfile.mkdtemp())

# The flight recorder (tools/lib/flightrec_lane.py holds the rules).
FR = flightrec_lane.AndroidRecorder(ROOT)

# THE POOL STAYS WARM ACROSS RUNS (nothing kills it at exit), so every
# device-global switch this run flips has to come back off — on the EXIT
# path and not at the end of the script, since a failed leg, a ^C and an
# abort all leave the same mess.
CLIPHELPER_IME_ON = []
# The held presses, {serial: (x, y)} — a drag gesture is such a switch
# now that the runner holds the press itself (DRAG_HOLD_MS above).
DRAG_POINTER_DOWN = {}
CUTOUT_ON = set()
_torn = threading.Lock()
# The media suite's server (tools/lib/media_server.py) on this lane's own
# host port, which the emulator reaches as 10.0.2.2: up only while a media_
# leg is queued, and proven gone by its own exit.
MEDIA = contextlib.ExitStack()
MEDIA_PORT = media_server.LANE_PORTS["android"]
MEDIA_URL = f"http://10.0.2.2:{MEDIA_PORT}"


def kaya_teardown():
    if not _torn.acquire(blocking=False):
        return
    try:
        MEDIA.close()
    except RuntimeError as e:
        print(f"run-emulator: {e}", file=sys.stderr)
    FR.flush()
    shutil.rmtree(LEGS_DIR, ignore_errors=True)
    for serial, (x, y) in list(DRAG_POINTER_DOWN.items()):
        adb(serial, "shell", "input", "motionevent", "UP", str(x), str(y),
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    for serial in CLIPHELPER_IME_ON:
        adb(serial, "shell", "ime", "reset", stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL)
    for serial, name in list(CUTOUT_ON):
        cutout_overlay(serial, name, False, sys.stderr)


atexit.register(kaya_teardown)
signal.signal(signal.SIGTERM, lambda *_: sys.exit(143))


# THE HELPER LANDS ON EVERY POOL DEVICE BEFORE ANY LEG RUNS, both halves
# VERIFIED: an absent helper times a seed's latch out naming nothing, and
# an `ime set` that did not take turns every foreign read into a null —
# which is also what an empty clipboard, a denied read and a locked
# device answer. NOT ON THE TABLET: it is the one device with no slot
# lock, so two legs there would share one clipboard (check-steps pins it).
def cliphelper_prepare(serial):
    if adb(serial, "install", "-r", str(CLIPHELPER_APK),
           stdout=subprocess.DEVNULL).returncode != 0:
        print(f"run-emulator: could not install {CLIPHELPER_PKG} on "
              f"{serial}", file=sys.stderr)
        return False
    pkgs = adb_out(serial, "shell", "pm", "list",
                   "packages").replace("\r", "")
    if f"package:{CLIPHELPER_PKG}" not in pkgs.splitlines():
        print(f"run-emulator: {CLIPHELPER_PKG} is not on {serial} after "
              f"an install that", file=sys.stderr)
        print("  reported success — every clipboard leg would seed into "
              "nothing", file=sys.stderr)
        return False
    # BOUNDED WAIT: the input method service is registered
    # asynchronously after the install, so `ime enable` on its heels
    # answers "Unknown id" and the `ime set` behind it silently keeps
    # the previous keyboard.
    for _ in range(50):
        imes = adb_out(serial, "shell", "ime", "list", "-a",
                       "-s").replace("\r", "")
        if f"{CLIPHELPER_PKG}/" in imes:
            break
        time.sleep(0.2)
    # AND IT MUST ACTUALLY BE THE SELECTED ONE: `ime set` returns before
    # the setting settles, so poll the setting ClipboardService itself
    # reads (Settings.Secure DEFAULT_INPUT_METHOD, compared by PACKAGE).
    # enable/set RE-ISSUE inside the poll, non-fatal each time: a freshly
    # restored snapshot's input method service drops a one-shot set
    # (docs/traps.md 2026-08-28).
    current = ""
    for _ in range(50):
        adb(serial, "shell", "ime", "enable", CLIPHELPER_IME,
            stdout=subprocess.DEVNULL)
        adb(serial, "shell", "ime", "set", CLIPHELPER_IME,
            stdout=subprocess.DEVNULL)
        current = adb_out(serial, "shell", "settings", "get", "secure",
                          "default_input_method").replace("\r",
                                                          "").strip()
        if current.startswith(f"{CLIPHELPER_PKG}/"):
            return True
        time.sleep(0.2)
    print(f"run-emulator: {CLIPHELPER_IME} did not become the default "
          f"IME on {serial}", file=sys.stderr)
    print(f'  (default_input_method reads "{current}") — the helper\'s '
          f"reads would", file=sys.stderr)
    print("  answer null, which is what an empty clipboard answers too",
          file=sys.stderr)
    return False


# THE SELECTION HALF, ON ITS OWN, because the default input method DOES
# NOT STAY PUT: measured 2026-08-06 on emulator-5554, it reverted to the
# stock keyboard between runs with nothing asking it to. The RANGES leg
# cannot tolerate that — a third-party input method finishes a composing
# region it did not create within tens of milliseconds — so it re-asserts
# this immediately before it runs.
def select_helper_ime(serial, out):
    current = ""
    for _ in range(50):
        adb(serial, "shell", "ime", "enable", CLIPHELPER_IME,
            stdout=subprocess.DEVNULL, stderr=out)
        adb(serial, "shell", "ime", "set", CLIPHELPER_IME,
            stdout=subprocess.DEVNULL, stderr=out)
        current = adb_out(serial, "shell", "settings", "get", "secure",
                          "default_input_method").replace("\r",
                                                          "").strip()
        if current.startswith(f"{CLIPHELPER_PKG}/"):
            return True
        time.sleep(0.2)
    print(f"run-emulator: {CLIPHELPER_IME} is not the default IME on "
          f"{serial}", file=out)
    print(f'  (default_input_method reads "{current}") — the ranges '
          f"leg's D4 step needs a", file=out)
    print("  device where nothing else is composing, and another input "
          "method will", file=out)
    print("  finish the composing region before the select arrives",
          file=out)
    return False


# THE ASSET ROOT, ON EVERY POOL DEVICE BEFORE ANY LEG RUNS
# (docs/assets-plan.md A2). Readability is MEASURED FROM THE APP:
# SELinux stops untrusted_app reading shell_data_file on many images and
# `run-as` cannot answer for it (runas_app may read what the app may
# not). BY HASH AND NOT BY SIZE. AND ONE FILE UNDER THE ROOT IS DERIVED,
# ensured here ahead of BOTH readers — the adb push and the
# assembleDebug that copies the root into the APK.
if run([sys.executable, str(ROOT / "tools/gen-market.py"),
        "--ensure"]).returncode != 0:
    print("run-emulator: python3 tools/gen-market.py --ensure failed — "
          "the market", file=sys.stderr)
    print("  family's transactions.csv is derived, so both the pushed "
          "root and", file=sys.stderr)
    print("  every APK this lane assembles would be missing it",
          file=sys.stderr)
    sys.exit(1)
ASSET_SRC = ROOT / "guests/assets"
ASSET_ON_DEVICE = "/data/local/tmp/kaya-assets"
# One string, three files: this, KayaAssets.kt's `ROOT` and
# android/build.gradle.kts's `kayaAssetPrefix` — tools/check-assets.py's
# C7 refuses if the three disagree.
APK_ASSET_PREFIX = "kaya"


def tree_asset_hashes():
    return {f.relative_to(ASSET_SRC).as_posix():
            hashlib.sha256(f.read_bytes()).hexdigest()
            for f in sorted(ASSET_SRC.rglob("*")) if f.is_file()}


def asset_hashes_agree(serial, listing_text):
    there = {}
    for line in listing_text.splitlines():
        line = line.strip()
        if not line or " " not in line:
            continue
        digest, path = line.split(None, 1)
        if len(digest) != 64:
            continue
        path = path.strip()
        if not path.startswith(ASSET_ON_DEVICE + "/"):
            continue
        there[path[len(ASSET_ON_DEVICE) + 1:]] = digest.lower()
    here = tree_asset_hashes()
    bad = []
    for name, want in sorted(here.items()):
        got = there.get(name)
        if got is None:
            bad.append(f"  {name}: never arrived")
        elif got != want:
            bad.append(f"  {name}: arrived as {got[:12]}, the tree has "
                       f"{want[:12]}")
    for name in sorted(set(there) - set(here)):
        bad.append(f"  {name}: is on the device and not in the tree — "
                   f"a stale asset a guest can still resolve by name")
    if not here:
        bad.append("  the tree's asset root is empty, so this "
                   "comparison would agree with an empty device")
    if bad:
        print(f"run-emulator: the asset root on {serial} does not match "
              f"the tree:")
        print("\n".join(bad))
        print("  a leg would then fail three removes away — a resolved "
              "family that is not Sora, or declared bytes the decoder "
              "refused")
        return False
    print(f"assets: {len(here)} files on {serial}, every one hash-equal "
          f"to the tree")
    return True


# THE DECLARED APP IDENTITY AND ITS LAUNCH SLOT, THROUGH THE ONE READER
# (tools/lib/packaging/identity.py; docs/packaging-plan.md P1). Every
# refusal is that reader's, so a half-spelled declaration reads the same
# in every packaging step. apk_icon_verify and apk_launch_verify hold
# what gradle packaged against these.
KAYA_IDENTITY_MANIFEST = ROOT / app_identity.MANIFEST
try:
    DECLARED = app_identity.load(ROOT)
except app_identity.Undeclared as _exc:
    die(f"run-emulator: {_exc}")
ICON_REL = DECLARED.icon
ICON_SRC = DECLARED.icon_path
LAUNCH_BG = DECLARED.launch_background
LAUNCH_IMAGE_REL = DECLARED.launch_image
LAUNCH_IMAGE_SRC = DECLARED.launch_image_path

# WHERE THE RENDERED LAUNCHER MIPMAPS GO (docs/packaging-plan.md P6).
# android/build.gradle.kts adds this as a res source set and REFUSES a
# build without it, naming this runner: the densities are rendered by
# python (tools/lib/packaging/android.py) and gradle only packages them.
IDENTITY_RES = ROOT / "target/android-identity/res"


def assets_prepare(serial):
    adb(serial, "shell", "rm", "-rf", ASSET_ON_DEVICE,
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    if adb(serial, "push", str(ASSET_SRC), ASSET_ON_DEVICE,
           stdout=subprocess.DEVNULL).returncode != 0:
        print(f"run-emulator: could not push {ASSET_SRC} to {serial}",
              file=sys.stderr)
        return False
    adb(serial, "shell", "chmod", "-R", "755", ASSET_ON_DEVICE,
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    listing = out_of(["adb", "-s", serial, "shell",
                      f"find {ASSET_ON_DEVICE} -type f -exec sha256sum "
                      f"{{}} +"],
                     stderr=subprocess.STDOUT).replace("\r", "")
    return asset_hashes_agree(serial, listing)


def photo_library_stage(serial):
    """docs/photo-attach-plan.md §5: every picture a scene's `copy_asset`
    names goes into the phone's media library before any leg, since the
    photo picker shows the library and no folder, and the newest photo is
    the one a phone's `file_choose` takes. A push to shared storage is
    indexed by the media provider as it lands; the query afterwards is the
    proof, not the push's exit."""
    names = sorted({name for steps in (ROOT / "tools/scenes").glob("*.steps")
                    for name in re.findall(r"^copy_asset (images/\S+)",
                                           steps.read_text(encoding="utf-8"), re.M)})
    for name in names:
        on_device = f"/sdcard/Pictures/kaya-{pathlib.PurePosixPath(name).name}"
        adb(serial, "shell", "rm", "-f", on_device,
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        if adb(serial, "push", str(ASSET_SRC / name), on_device,
               stdout=subprocess.DEVNULL).returncode != 0:
            print(f"run-emulator: could not push {name} to {serial}", file=sys.stderr)
            return False
        adb(serial, "shell", "am", "broadcast", "-a",
            "android.intent.action.MEDIA_SCANNER_SCAN_FILE", "-d",
            f"file://{on_device}", stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        shown = pathlib.PurePosixPath(on_device).name
        deadline = time.monotonic() + 20
        while True:
            listing = out_of(["adb", "-s", serial, "shell", "content", "query",
                              "--uri", "content://media/external/images/media",
                              "--projection", "_display_name"],
                             stderr=subprocess.STDOUT)
            if shown in listing:
                break
            if time.monotonic() > deadline:
                print(f"run-emulator: {shown} never reached the media library on "
                      f"{serial}; a photo picker there offers nothing of the scene's",
                      file=sys.stderr)
                return False
            time.sleep(0.5)
        print(f"run-emulator: added {name} to the photo library on {serial}",
              file=sys.stderr, flush=True)
    return True


LAUNCHER = "com.google.android.apps.nexuslauncher"
STORAGE_FLOOR_MB = 1024
PINNED_READ = r"""ls -l /proc/[0-9]*/fd 2>/dev/null | grep -e '^/proc/' -e 'apk (deleted)$' |
while read perms links user group size day clock fd rest; do
  case "$perms" in
    /proc/*) p=${perms%/fd:} ;;
    *) echo "$(stat -L -c %s $p/fd/$fd) $(cat $p/cmdline)" ;;
  esac
done
echo kaya-pinned-read-done
"""


def data_free_mb(serial):
    lines = adb_out(serial, "shell", "df", "/data").strip().splitlines()
    fields = lines[-1].split() if lines else []
    if len(fields) < 4 or not fields[3].isdigit():
        return None
    return int(fields[3]) // 1024


def pinned_apks(serial):
    got = subprocess.run(["adb", "-s", serial, "shell", "su 0 sh"],
                         input=PINNED_READ, capture_output=True, text=True,
                         errors="replace")
    if "kaya-pinned-read-done" not in got.stdout:
        return None
    held = {}
    for line in got.stdout.splitlines():
        size, _, cmd = line.partition(" ")
        if not size.isdigit():
            continue
        name = cmd.split("\0")[0].strip() or "?"
        count, total = held.get(name, (0, 0))
        held[name] = (count + 1, total + int(size))
    return held


def storage_reading(serial):
    free = data_free_mb(serial)
    held = pinned_apks(serial)
    if held is None:
        pins = "deleted APKs held open: unreadable (`su 0` read no /proc)"
    elif not held:
        pins = "deleted APKs held open: none"
    else:
        pins = "deleted APKs held open: " + ", ".join(
            f"{name} {count} ({total // 2**20} MB)"
            for name, (count, total) in sorted(held.items()))
    return free, held, (f"{'unreadable' if free is None else free} MB free "
                        f"on /data, {pins}")


def release_pinned_apks(serial, out):
    """docs/traps.md: The emulator launcher pins every replaced APK"""
    before, held, said = storage_reading(serial)
    if held is None or LAUNCHER in held:
        adb(serial, "shell", "am", "force-stop", LAUNCHER,
            stdout=out, stderr=out)
        after, _, said_after = storage_reading(serial)
        print(f"storage on {serial}: {said}; force-stopped {LAUNCHER}: "
              f"{said_after}", file=out)
        return after
    print(f"storage on {serial}: {said}", file=out)
    return before


def storage_preflight(serial):
    free = release_pinned_apks(serial, sys.stdout)
    if free is None:
        die(f"run-emulator: {serial}'s free space on /data is unreadable "
            f"(`df /data` answered no available column)")
    if free < STORAGE_FLOOR_MB:
        die(f"run-emulator: {serial} has {free} MB free on /data, under "
            f"the {STORAGE_FLOOR_MB} MB a suite install needs (the "
            f"platform's 500 MB low-storage reserve plus the largest suite "
            f"APK); `adb -s {serial} emu kill` and rerun, and the lane "
            f"boots it fresh from its snapshot")


for _serial in [*SERIALS, TABLET_SERIAL]:
    storage_preflight(_serial)
timing("storage")

for _serial in SERIALS:
    if not cliphelper_prepare(_serial):
        sys.exit(1)
    if not photo_library_stage(_serial):
        sys.exit(1)
    CLIPHELPER_IME_ON.append(_serial)
    if not assets_prepare(_serial):
        sys.exit(1)
    # BIG LOG BUFFERS, so an on-FAIL dump holds the whole leg PLUS the
    # system's side: at the stock size a busy leg's window rotates out
    # of `main` in about a minute (measured 2026-08-20). Persists until
    # the emulator reboots, hence per run rather than per boot.
    for _buf, _size in (("main", "16M"), ("system", "16M"),
                        ("events", "8M")):
        adb(_serial, "logcat", "-b", _buf, "-G", _size,
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    # DocumentsUI's own debug logging (gated on Log.isLoggable of these
    # tags) and the WM_DEBUG_STATES text log — the save-jvm WATCH's
    # instruments (docs/deferred.md carries the entry).
    adb(_serial, "shell", "setprop", "log.tag.Documents", "DEBUG",
        stderr=subprocess.DEVNULL)
    adb(_serial, "shell", "setprop", "log.tag.DocumentsUI", "DEBUG",
        stderr=subprocess.DEVNULL)
    adb(_serial, "shell", "cmd", "window", "logging", "enable-text",
        "WM_DEBUG_STATES", stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL)
timing("cliphelper")

# WHAT "BOUND" IS RECOGNISED BY: `dumpsys accessibility` prints its bound
# set as `Bound services:{Service[label=...]}` — a LABEL and no component
# — so the only match available is a name the harness service gives
# ITSELF. A service with no label inherits the application's, and moving
# that failed the bind check on all three pool devices with nothing
# naming the cause (measured 2026-08-18), so the two sides are checked
# against each other here.
A11Y_LABEL = "kaya harness"


def a11y_label_check():
    manifests = sorted(ROOT.glob("android/*/src/main/AndroidManifest.xml"))
    seen = 0
    bad = []
    for path in manifests:
        text = path.read_text(encoding="utf-8")
        for service in re.findall(r"<service\b.*?</service>", text, re.S):
            if "KayaHarnessAccessibility" not in service:
                continue
            seen += 1
            if f'android:label="{A11Y_LABEL}"' not in service:
                bad.append(
                    f"{path}: the harness accessibility service declares "
                    f'no android:label="{A11Y_LABEL}", so dumpsys prints '
                    f"whatever label it inherits — today the app's "
                    f"DECLARED name — and this runner's bind check greps "
                    f"that label. Every leg on every device would fail "
                    f"saying the picker never came up.")
    if not seen:
        bad.append("no android/*/src/main/AndroidManifest.xml declares "
                   "KayaHarnessAccessibility at all — this check read "
                   "nothing and would agree with any label")
    if bad:
        print("run-emulator: " + "\n  ".join(bad), file=sys.stderr)
        return False
    print(f'run-emulator: harness a11y label "{A11Y_LABEL}" declared '
          f"by {seen} apps")
    return True


if not a11y_label_check():
    sys.exit(1)


def a11y_disarm(serial, package, a11y, out=None):
    err = out or sys.stderr
    enabled = adb_out(serial, "shell", "settings", "get", "secure",
                      "enabled_accessibility_services").replace("\r", "")
    if a11y not in enabled:
        return True
    adb(serial, "shell", "settings", "delete", "secure",
        "enabled_accessibility_services", stdout=subprocess.DEVNULL,
        stderr=err)
    adb(serial, "shell", "settings", "put", "secure",
        "accessibility_enabled", "0", stdout=subprocess.DEVNULL,
        stderr=err)
    adb(serial, "shell", "am", "force-stop", package,
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    bound, process_id = True, ""
    for _ in range(50):
        dump = adb_out(serial, "shell", "dumpsys",
                       "accessibility").replace("\r", "")
        bound = bool(re.search(rf"Bound services:.*{A11Y_LABEL}", dump))
        process_id = adb_out(serial, "shell", "pidof",
                             package).replace("\r", "").strip()
        enabled = adb_out(serial, "shell", "settings", "get", "secure",
                          "enabled_accessibility_services"
                          ).replace("\r", "")
        if not bound and not process_id and a11y not in enabled:
            return True
        time.sleep(0.2)
    print(f"run-emulator: {serial} could not disarm the prior harness "
          f"accessibility service", file=err)
    print(f"  (bound={int(bound)} process={process_id or 'none'} "
          f"enabled={enabled.strip() or 'none'})", file=err)
    return False


# Retire a service left by an interrupted run. One device read per run
# rather than one before every ordinary leg; picker legs keep the
# guarded per-leg retirement inside run_apk_on.
def a11y_hygiene(serial):
    enabled = adb_out(serial, "shell", "settings", "get", "secure",
                      "enabled_accessibility_services"
                      ).replace("\r", "").strip()
    if enabled in ("", "null"):
        return True
    for component in enabled.split(":"):
        if component.endswith("/dev.kaya.KayaHarnessAccessibility"):
            package = component.split("/", 1)[0]
            if not a11y_disarm(serial, package, component):
                return False
    return True


for _serial in [*SERIALS, TABLET_SERIAL]:
    if not a11y_hygiene(_serial):
        sys.exit(1)

# THE STAGED INSTALLS HAVE A WALL: tools/validate-all.py starts the gate
# sweep only after this lane's pid exits, so an `adb install` into a
# wedged emulator costs the whole matrix its verdict. The deadline sits
# on the JOIN and not in front of adb, so tools/lib/android-leg-order.py
# can pin the disarm/install chain. 300s against a measured per-install
# band of 0.73-0.88s median / 1.0-1.7s mean (docs/traps.md's install
# census): it cannot fire on a device that is merely slow.
_deadline_raw = os.environ.get("KAYA_STAGE_DEADLINE", "300")
if not _deadline_raw.isdigit() or int(_deadline_raw) < 1:
    die("run-emulator: KAYA_STAGE_DEADLINE must be a positive integer")
STAGE_DEADLINE = int(_deadline_raw)


def stage_suite_apk(label, apk, package, targets):
    """Install the suite's one APK on every target, per-target verdicts
    printed and counted — a silent install miss surfaces a whole suite
    later as `am start` "Activity class does not exist", which reads as
    a manifest or gradle defect and not as a lost install."""
    if label not in lane.SUITES:
        print(f"run-emulator: refusing to stage unknown suite {label}",
              file=sys.stderr)
        return False
    expected = POOL + 1 if label == "compose" else POOL
    if len(targets) != expected:
        print(f"run-emulator: {label} staging received {len(targets)} "
              f"targets, wanted {expected}", file=sys.stderr)
        return False
    if len(set(targets)) != len(targets):
        print(f"run-emulator: {label} staging names a target twice",
              file=sys.stderr)
        return False
    stage_dir = LEGS_DIR / f"stage-{label}"
    try:
        stage_dir.mkdir()
    except OSError:
        print(f"run-emulator: could not create the {label} staging "
              f"verdict directory", file=sys.stderr)
        return False

    def stage_one(serial):
        with staging_claim(serial):
            stage_on(serial)

    def stage_on(serial):
        with open(stage_dir / f"{serial}.log", "w", encoding="utf-8",
                  errors="replace") as slog:
            target_verdict = "FAIL"
            a11y = f"{package}/dev.kaya.KayaHarnessAccessibility"
            # The disarm sits immediately before the install: package
            # replacement can resurrect a stale service after
            # force-stop (docs/traps.md).
            if a11y_disarm(serial, package, a11y, out=slog) and adb(
                    serial, "install", "-r", str(apk),
                    stdout=subprocess.DEVNULL,
                    stderr=slog).returncode == 0:
                # AN INSTALL THAT REPORTED SUCCESS IS RE-READ, the same
                # postcondition cliphelper_prepare keeps.
                pkgs = adb_out(serial, "shell", "pm", "list",
                               "packages").replace("\r", "")
                if f"package:{package}" in pkgs.splitlines():
                    # THE NOTIFICATION PERMISSION, PRE-GRANTED (docs/
                    # tasks-s3-plan.md N5): on API 33+ the first post
                    # asks, and a modal prompt in front of the scene is
                    # a leg nobody can drive. Granted per install rather
                    # than per leg — it survives every force-stop, and a
                    # package that has just been replaced starts denied.
                    grant = out_of(
                        ["adb", "-s", serial, "shell", "pm", "grant",
                         package, "android.permission.POST_NOTIFICATIONS"],
                        stderr=subprocess.STDOUT)
                    if grant.strip():
                        print(f"run-emulator: pm grant POST_NOTIFICATIONS "
                              f"on {package} said {grant.strip()!r} — the "
                              f"notify legs would meet the runtime prompt",
                              file=slog)
                    # THE CAPTURE'S PLATFORM GRANT, arranged by the lane
                    # (docs/capture-plan.md §7, OPEN C): the prompt a scene
                    # answers is kaya's synthetic one, and a platform
                    # refusal still reads `denied`.
                    if package in CAPTURE_PACKAGES:
                        for perm in ("CAMERA", "RECORD_AUDIO"):
                            said = out_of(
                                ["adb", "-s", serial, "shell", "pm", "grant",
                                 package, f"android.permission.{perm}"],
                                stderr=subprocess.STDOUT)
                            if said.strip():
                                print(f"run-emulator: pm grant {perm} on "
                                      f"{package} said {said.strip()!r} — "
                                      f"the capture legs would read denied",
                                      file=slog)
                    release_pinned_apks(serial, slog)
                    target_verdict = "OK"
                else:
                    print(f"run-emulator: {package} is not on {serial} "
                          f"after an install that", file=slog)
                    print(f"  reported success — every {label} leg on "
                          f"this device would start nothing", file=slog)
            if target_verdict != "OK":
                print(f"storage on {serial}: {storage_reading(serial)[2]}",
                      file=slog)
            (stage_dir / f"{serial}.verdict").write_text(
                target_verdict + "\n", encoding="utf-8")

    threads = []
    for serial in targets:
        t = threading.Thread(target=stage_one, args=(serial,),
                             daemon=True)
        t.start()
        threads.append(t)
    launched = len(threads)
    deadline_at = time.monotonic() + STAGE_DEADLINE
    for serial, t in zip(targets, threads):
        t.join(timeout=max(0.0, deadline_at - time.monotonic()))
        if t.is_alive():
            print(f"run-emulator: {label} APK staging on {serial} "
                  f"passed {STAGE_DEADLINE}s without", file=sys.stderr)
            print(f"  reaching a verdict — the staging phase, before "
                  f"any {label} leg ran.", file=sys.stderr)
            if not (stage_dir / f"{serial}.verdict").is_file():
                (stage_dir / f"{serial}.verdict").write_text(
                    "TIMEOUT\n", encoding="utf-8")
    observed = passed = 0
    for serial in targets:
        print(f"== stage-{label}-{serial} ==")
        slog = stage_dir / f"{serial}.log"
        if slog.is_file():
            print(slog.read_text(encoding="utf-8", errors="replace"),
                  end="")
        vfile = stage_dir / f"{serial}.verdict"
        if vfile.is_file():
            observed += 1
            verdict = vfile.read_text(encoding="utf-8").strip()
        else:
            verdict = "MISSING"
        if verdict == "OK":
            passed += 1
        print(f"stage-{label}-{serial}: {verdict}")
    if launched != expected or observed != expected:
        print(f"run-emulator: {label} staging under-ran (wanted "
              f"{expected}, launched {launched}, reported {observed})",
              file=sys.stderr)
        return False
    if passed != expected:
        print(f"run-emulator: {label} staging failed on "
              f"{expected - passed} of {expected} targets",
              file=sys.stderr)
        return False
    print(f"stage-{label}: OK ({passed}/{expected} targets)")
    return True


def app_shot(serial, package, name, log):
    """THE APP'S OWN PICTURE of its window at its first failed step
    (KayaFailShot, KAYA_FAIL_SHOT), pulled through run-as beside the log
    as the bundle's `shot` with the app's sentence as its note, then
    deleted on the device. device_capture's screencap is taken after the
    verdict, when the process has usually left (docs/traps.md, the android
    red leg that photographed the home screen), so it is the
    `desktop-shot`."""
    base = LEGS_DIR / f"{name}.log"
    for remote, local in ((f"files/fail-shot-{name}.png", base.with_suffix(".shot.png")),
                          (f"files/fail-shot-{name}.png.when", base.with_suffix(".shotwhen"))):
        pulled = subprocess.run(
            ["adb", "-s", serial, "exec-out", "run-as", package, "cat", remote],
            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, check=False)
        if pulled.returncode == 0 and (pulled.stdout.startswith(b"\x89PNG")
                                       or local.suffix == ".shotwhen" and pulled.stdout
                                       and not pulled.stdout.startswith(b"run-as:")
                                       and b"No such file" not in pulled.stdout):
            local.write_bytes(pulled.stdout)
        else:
            local.unlink(missing_ok=True)
    note = base.with_suffix(".shotwhen")
    said = note.read_text(encoding="utf-8").strip() if note.is_file() else ""
    print(f"{name}: the app's own picture: "
          f"{'kept' if base.with_suffix('.shot.png').is_file() else 'none'}"
          f"{' (' + said + ')' if said else ' (no sentence: the app took none)'}", file=log)
    subprocess.run(["adb", "-s", serial, "shell", "run-as", package, "rm", "-f",
                    f"files/fail-shot-{name}.png", f"files/fail-shot-{name}.png.when"],
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=False)


def device_capture(serial, package, name, log):
    """A PICTURE OF THE DEVICE AND ITS LOGCAT TAIL at fail time, beside
    the leg's log for the flight recorder to adopt.

    WHAT THE PICTURE IS OF IS WRITTEN DOWN AND MEASURED, not assumed:
    this runner reads the verdict out of a logcat poll and the scene
    exits about 300ms after printing it, so a shot taken here is a race
    the app usually loses — 48 of 52 per-leg screenshots were the
    launcher's WALLPAPER when this lane last tried them (measured
    2026-07-27, which is why there were none). `pidof` answers whether
    the app's process was still alive AT THE SHOT, which is the only
    thing that tells a picture of the scene from a picture of the
    launcher."""
    shot = (LEGS_DIR / f"{name}.log").with_suffix(".desktop-shot.png")
    alive = out_of(["adb", "-s", serial, "shell", "pidof", package]).strip()
    got = subprocess.run(
        ["adb", "-s", serial, "exec-out", "screencap", "-p"],
        stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, check=False)
    whose = (f"STILL ALIVE (pid {alive}), so this is its own screen"
             if alive else
             "ALREADY GONE, so this is whatever the system drew after it "
             "left — most often the launcher")
    if got.returncode == 0 and got.stdout.startswith(b"\x89PNG"):
        shot.write_bytes(got.stdout)
        (LEGS_DIR / f"{name}.log").with_suffix(".desktopwhen").write_text(
            f"`adb exec-out screencap -p` on {serial}, taken the moment "
            f"this leg was judged failed. The app's process was {whose}.\n",
            encoding="utf-8")
        print(f"{name}: kept a device screenshot ({len(got.stdout)} bytes; "
              f"app {'alive' if alive else 'already gone'} at the shot)",
              file=log)
    else:
        shot.unlink(missing_ok=True)
        print(f"{name}: `adb exec-out screencap -p` exited "
              f"{got.returncode} with {len(got.stdout)} byte(s) and no PNG "
              f"header", file=log)
    # The tail every reader wants and no other section carries WHOLE: the
    # crash-shaped filters above keep five heads and thirty frames, and
    # target/validate-failures keeps the unreadable everything.
    tail = out_of(["timeout", "20", "adb", "-s", serial, "logcat", "-d",
                   "-t", "400"])
    if tail.strip():
        (LEGS_DIR / f"{name}.log").with_suffix(".logcat").write_text(
            tail, encoding="utf-8")
    else:
        print(f"{name}: `adb logcat -d -t 400` answered nothing on "
              f"{serial}", file=log)


def recording_duration_ms(video, log):
    # docs/traps.md: an exclusive-leg rename changed ffprobe's log level.
    argv = ["ffprobe", "-v", "error", "-show_entries", "format=duration",
            "-of", "csv=p=0", str(video)]
    got = subprocess.run(argv, capture_output=True, check=False, **TEXT)
    if got.returncode:
        print(f"recording: {argv!r} exited {got.returncode}: {got.stderr.strip()}", file=log)
        return 0
    try:
        duration = int(float(got.stdout.strip()) * 1000)
    except (ValueError, OverflowError):
        duration = 0
    if duration <= 0:
        print(f"recording: ffprobe returned no positive duration for {video}: "
              f"{got.stdout!r}; stderr={got.stderr!r}", file=log)
        return 0
    return duration


TOUCH_MODE = re.compile(r"Display: 0 TouchMode: ([01])")
SETTINGS_ACTIVITY = "com.android.settings/.Settings"
PACKAGE_UID = re.compile(r"package:(\S+) uid:(\d+)")


def flush_socket_kills(serial, package, log):
    """docs/traps.md: The sockets a stale freeze destroyed. False only when
    the package's uid is still pending after the pings."""
    def read():
        return android_sockets.pending(
            adb_out(serial, "shell", "dumpsys", "connectivity"))

    before = read()
    if before is None:
        print(f"sockets at leg start: `dumpsys connectivity` on {serial} "
              f"carried no mDestroySocketPendingUids line", file=log)
        return True
    if not before:
        return True
    listed = adb_out(serial, "shell", "cmd", "package", "list", "packages",
                     "-U", package)
    uids = {name: int(uid) for name, uid in PACKAGE_UID.findall(listed)}
    uid = uids.get(package)
    said = ", ".join(f"{u} {android_sockets.named(r)}"
                     for u, r in sorted(before.items()))
    if uid not in before:
        print(f"sockets at leg start: pending destruction on {serial}: "
              f"{said}; {package} is uid {uid}, not among them", file=log)
        return True
    t0 = time.monotonic()
    after = before
    for ping in range(1, 6):
        adb(serial, "shell", "ping", "-c", "1", "-W", "1", "10.0.2.2",
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        time.sleep(0.2)
        after = read() or {}
        if uid not in after:
            print(f"sockets at leg start: {package} (uid {uid}) was pending "
                  f"destruction on {serial} ({said}); {ping} ping(s) to "
                  f"10.0.2.2 woke the radio and the platform destroyed them "
                  f"in {int((time.monotonic() - t0) * 1000)} ms, before "
                  f"the app had any", file=log)
            return True
    print(f"sockets at leg start: {package} (uid {uid}) still pending "
          f"destruction on {serial} after 5 pings to 10.0.2.2 (before: "
          f"{said}; after: {after}); the app's first TCP connections will "
          f"be destroyed the moment the radio wakes", file=log)
    return False


def restore_touch_mode(serial, log):
    """docs/traps.md: A key event leaves the emulator out of touch mode"""
    def mode():
        dump = adb_out(serial, "shell", "dumpsys", "input")
        found = TOUCH_MODE.search(dump)
        return (found.group(1) if found else None), len(dump)

    before, size = mode()
    if before is None and device_online(serial, log):
        before, size = mode()
    if before == "1":
        print(f"touch mode at leg start: 1 on {serial}", file=log)
        return True
    if before is None:
        state = out_of(["adb", "-s", serial, "get-state"],
                       stderr=subprocess.STDOUT).strip()
        print(f"touch mode at leg start: unreadable on {serial} — `dumpsys "
              f"input` ({size} bytes) carried no `Display: 0 TouchMode:` "
              f"line; `adb get-state` then answered {state or 'nothing'!r}",
              file=log)
        return False

    def focus():
        windows = adb_out(serial, "shell", "dumpsys", "window")
        return next((line.strip() for line in windows.splitlines()
                     if "mCurrentFocus=" in line), "no mCurrentFocus line")

    def touch():
        for kind in ("DOWN", "CANCEL"):
            adb(serial, "shell", "input", "motionevent", kind, "100", "300",
                stdout=log, stderr=log)
        time.sleep(0.3)
        return mode()

    settings = SETTINGS_ACTIVITY.split("/")[0]
    routes = []
    held = focus()
    after, size = touch()
    routes.append(f"a cancelled touch with {held} read back {after}")
    for _ in range(2):
        if after == "1":
            break
        adb(serial, "shell", "am", "start", "-W", "-n", SETTINGS_ACTIVITY,
            stdout=log, stderr=log)
        for _ in range(15):
            held = focus()
            if settings in held:
                break
            time.sleep(0.2)
        after, size = touch()
        adb(serial, "shell", "am", "force-stop", settings,
            stdout=log, stderr=log)
        routes.append(f"a cancelled touch on a fresh Settings window with "
                      f"{held} read back {after}")
    print(f"touch mode at leg start: 0 on {serial}; "
          f"{', then '.join(routes)}"
          f"{f' (dumpsys input {size} bytes)' if after is None else ''}",
          file=log)
    return after == "1"


def hold_upright(serial, log, when):
    """docs/traps.md: A rotation put back from the home screen comes back"""
    said = adb_out(serial, "shell", "cmd", "window",
                   "user-rotation").strip()
    if said == "lock 0":
        print(f"rotation at {when}: lock 0 on {serial}", file=log)
        return True
    adb(serial, "shell", "cmd", "window", "user-rotation", "lock", "0",
        stdout=log, stderr=log)
    after = adb_out(serial, "shell", "cmd", "window",
                    "user-rotation").strip()
    turned = ("this leg's app came up turned" if when == "leg start"
              else "Settings came up turned")
    print(f"rotation at {when}: {said or 'unreadable'!r} on {serial}, read "
          f"with an unspecified-orientation activity in front; the lane's "
          f"scenes assume the natural rotation, and {turned}. Put back "
          f"with that activity still in front, read back {after!r} "
          f"(docs/traps.md, a rotation put back from the home screen)",
          file=log)
    return False


# THE DEVICES A LANDSCAPE LEG LAST RAN ON (docs/safe-area-plan.md §5.4): that
# leg pins its own activity, never the device, and the next leg there reads the
# display's rotation back with its own app in front (docs/traps.md, a rotation
# put back from the home screen).
LANDSCAPE_RAN = set()


# THE CUTOUT OVERLAY A LEG RAN UNDER (docs/safe-area-plan.md §5.5), per
# device: on before its launch, off when it ends whatever its verdict, each read
# back, and off again at teardown for a lane that died mid-leg.
# Each phone's upright bar with no cutout, read at lane start (docs/traps.md,
# the status bar one overlay behind).
UPRIGHT_BAR = {}
BAR_REFUSED = []


def cutout_overlay(serial, name, on, log):
    """The emulator's own display-cutout emulation overlay, read back, and the
    status bar SystemUI lays out for it."""
    pkg = f"com.android.internal.display.cutout.emulation.{name}"
    if not on and not upright_for_cutout(serial, log):
        return False
    adb(serial, "shell", "cmd", "overlay", "enable" if on else "disable", pkg,
        stdout=log, stderr=log)
    mark = "[x]" if on else "[ ]"
    listed = ""
    for _ in range(50):
        listed = adb_out(serial, "shell", "cmd", "overlay", "list")
        if f"{mark} {pkg}" in listed:
            print(f"cutout {name} {'on' if on else 'off'} on {serial}, read back {mark}",
                  file=log)
            if on:
                CUTOUT_ON.add((serial, name))
            else:
                CUTOUT_ON.discard((serial, name))
            return settle_status_bar(serial, log, f"cutout {name} {'on' if on else 'off'}", on)
        time.sleep(0.1)
    line = next((x for x in listed.splitlines() if pkg in x), "nothing")
    print(f"cutout {name} on {serial}: asked {'on' if on else 'off'}, the overlay "
          f"list reads {line.strip()!r} (docs/safe-area-plan.md §5.5)", file=log)
    return False


def upright_for_cutout(serial, log):
    """The display upright before the cutout goes (docs/traps.md, the status
    bar one overlay behind)."""
    got = None
    for attempt in range(2):
        for _ in range(30):
            got = display_rotation(serial)
            if got == 0:
                return True
            time.sleep(0.1)
        if attempt == 0:
            adb(serial, "shell", "input", "keyevent", "KEYCODE_HOME", stdout=log, stderr=log)
    print(f"cutout off on {serial}: the display reads rotation {got!r} with the leg "
          f"over and the home screen asked for, wanted 0 before the overlay goes "
          f"(docs/traps.md, the status bar one overlay behind)", file=log)
    return False


def global_font_scale(serial):
    """The font scale the window manager's configuration carries, or None."""
    found = re.search(r"mGlobalConfiguration=\{([0-9.]+) ",
                      adb_out(serial, "shell", "dumpsys", "window", "windows"))
    return float(found.group(1)) if found else None


def font_scale_nudge(serial, log):
    """A configuration change and back, each put awaited in the configuration
    (docs/traps.md, the status bar one overlay behind). None, or the sentence
    of what it read."""
    scale = adb_out(serial, "shell", "settings", "get", "system", "font_scale").strip()
    try:
        want = float(scale)
    except ValueError:
        return f"font_scale reads {scale!r}, not a number"
    other = "1.15" if scale != "1.15" else "1.0"
    try:
        adb(serial, "shell", "settings", "put", "system", "font_scale", other,
            stdout=log, stderr=log)
        for _ in range(50):
            if global_font_scale(serial) == float(other):
                break
            time.sleep(0.1)
    finally:
        back, applied = None, None
        for _ in range(10):
            adb(serial, "shell", "settings", "put", "system", "font_scale", scale,
                stdout=log, stderr=log)
            time.sleep(0.3)
            back = adb_out(serial, "shell", "settings", "get", "system", "font_scale").strip()
            applied = global_font_scale(serial)
            if back == scale and applied == want:
                break
    if back == scale and applied == want:
        return None
    return (f"font_scale read {scale!r} before the configuration change and {back!r} "
            f"after ten puts back, the configuration carrying {applied}")


def status_bar_reading(serial):
    """SystemUI's status bar as laid out now and for the upright display, the
    display's rotation and its cutout's top, in px."""
    windows = adb_out(serial, "shell", "dumpsys", "window", "windows")
    now = re.search(r"StatusBar\}:\n.*?mAttrs=\{\(0,0\)\(fillx(\d+)\)", windows, re.S)
    upright = re.search(r"ROTATION_0=\{\(0,0\)\(fillx(\d+)\)[^\n]*ty=STATUS_BAR", windows)
    displays = adb_out(serial, "shell", "dumpsys", "window", "displays")
    rotation = re.search(r"mDisplayRotation=ROTATION_(\d+)", displays)
    cut = re.search(r"mDisplayCutout=DisplayCutout\{insets=Rect\(-?\d+, (-?\d+) - ", displays)
    return tuple(int(m.group(1)) if m else None for m in (now, upright, rotation, cut))


def settle_until(serial, log, wanted):
    """Configuration changes until SystemUI's bar reads as [wanted] says
    (docs/traps.md, the status bar one overlay behind)."""
    reading = (None, None, None, None)
    for _ in range(8):
        nudged = font_scale_nudge(serial, log)
        if nudged:
            return reading, nudged
        for _ in range(10):
            reading = status_bar_reading(serial)
            if None not in reading and wanted(*reading):
                return reading, None
            time.sleep(0.1)
    return reading, None


def settle_status_bar(serial, log, when, on):
    """The bar after the cutout moved: upright, the taller of its own height
    and the cutout's top."""
    own = UPRIGHT_BAR.get(serial)
    if own is None:
        print(f"status bar at {when} on {serial}: its own height was never read at lane "
              f"start (docs/traps.md, the status bar one overlay behind)", file=log)
        return False
    def wanted(now, upright, rotation, cut):
        return rotation == 0 and (cut > 0) == on and now == upright == max(own, cut)
    reading, nudged = settle_until(serial, log, wanted)
    if nudged:
        print(f"status bar at {when} on {serial}: {nudged} (docs/traps.md, the status bar "
              f"one overlay behind)", file=log)
        return False
    now, upright, rotation, cut = reading
    if None not in reading and wanted(*reading):
        print(f"status bar at {when} on {serial}: {upright} px upright, its own {own} px, "
              f"the cutout's top {cut} px", file=log)
        return True
    print(f"status bar at {when} on {serial}: SystemUI's bar reads {now} px as laid out "
          f"and {upright} px upright with the display at rotation {rotation}, the cutout's "
          f"top {cut} px and the bar's own height {own} px; wanted {'a' if on else 'no'} "
          f"cutout and both bar readings the taller of the last two, after eight "
          f"configuration changes (docs/traps.md, the status bar one "
          f"overlay behind)", file=log)
    return False


def upright_bar_at_lane_start(serial, log):
    """The bar's own height, read with the tall cutout on and then off, which
    moves SystemUI's height both ways on a device left stale (docs/traps.md,
    the status bar one overlay behind)."""
    pkg = "com.android.internal.display.cutout.emulation.tall"
    adb(serial, "shell", "cmd", "overlay", "enable", pkg, stdout=log, stderr=log)
    CUTOUT_ON.add((serial, "tall"))
    on, nudged = settle_until(serial, log, lambda now, upright, rotation, cut:
                              rotation == 0 and cut > 0 and now == upright >= cut)
    off = (None, None, None, None)
    adb(serial, "shell", "cmd", "overlay", "disable", pkg, stdout=log, stderr=log)
    if not nudged:
        off, nudged = settle_until(serial, log, lambda now, upright, rotation, cut:
                                   rotation == 0 and cut == 0 and now == upright < (on[1] or 0))
    listed = adb_out(serial, "shell", "cmd", "overlay", "list")
    if f"[ ] {pkg}" in listed:
        CUTOUT_ON.discard((serial, "tall"))
    if (not nudged and None not in on and None not in off and on[3] > 0 and off[3] == 0
            and on[0] == on[1] == max(off[1], on[3]) and off[0] == off[1] < on[1]):
        UPRIGHT_BAR[serial] = off[1]
        print(f"status bar at lane start on {serial}: its own {off[1]} px, {on[1]} px "
              f"under the tall cutout's {on[3]} px", file=log)
        return True
    print(f"status bar at lane start on {serial}: read (laid out, upright, rotation, "
          f"cutout top) {on} with the tall cutout on and {off} with it off"
          f"{f', {nudged}' if nudged else ''}; wanted the cutout's top on and none off, "
          f"the bar's two readings equal each time, and the bar the taller of its own "
          f"height and the cutout's (docs/traps.md, the status bar one overlay behind)",
          file=log)
    return False


def leg_cutout(extras):
    """The cutout a leg's extras name, or None."""
    return extras[extras.index("KAYA_CUTOUT") + 1] if "KAYA_CUTOUT" in extras else None


def display_rotation(serial):
    """The display's rotation in degrees, as the window manager holds it."""
    text = adb_out(serial, "shell", "dumpsys", "window", "displays")
    found = re.search(r"mDisplayRotation=ROTATION_(\d+)", text)
    return int(found.group(1)) if found else None


def leg_rotation(serial, log, pinned):
    """A landscape leg's app turned the display, and the leg after one on the
    same device is upright again, each read with the app in front."""
    want = (90, 270) if pinned else (0,)
    got = None
    for _ in range(30):
        got = display_rotation(serial)
        if got in want:
            print(f"rotation after launch: {got} on {serial}", file=log)
            return True
        time.sleep(0.1)
    print(f"rotation after launch: the display reads {got!r} on {serial} with "
          f"this leg's app in front, wanted {' or '.join(map(str, want))} — "
          + ("the app's landscape pin did not turn it" if pinned else
             "a landscape leg ran here before and the display did not come back")
          + " (docs/safe-area-plan.md §5.4)", file=log)
    return False


def upright_at_lane_start(serial):
    adb(serial, "shell", "am", "start", "-W", "-n", SETTINGS_ACTIVITY,
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    hold_upright(serial, sys.stdout, "lane start")
    if serial != TABLET_SERIAL and not upright_bar_at_lane_start(serial, sys.stdout):
        BAR_REFUSED.append(serial)
    adb(serial, "shell", "am", "force-stop", SETTINGS_ACTIVITY.split("/")[0],
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


_upright = [threading.Thread(target=upright_at_lane_start, args=(_serial,))
            for _serial in [*SERIALS, TABLET_SERIAL]]
for _thread in _upright:
    _thread.start()
for _thread in _upright:
    _thread.join()


def run_apk_on(serial, name, apk, component, script, extras,
               remount_expect, two_act, log, rebooted=False):
    """One leg on one device, everything it prints going to its own
    log. The per-leg setup ORDER is load-bearing and
    tools/lib/android-leg-order.py polices it: guarded disarm of a
    prior service, force-stop the app, force-stop the picker packages
    (DocumentsUI survives the app's force-stop, and left standing it
    sits on top of the app's task — the next `am start` brings that
    task forward, onCreate never runs, and the leg reads as a clean run
    of nothing), logcat -c, the a11y arm with its READY handshake, then
    am start — never `-S`, which would kill the service the bind check
    just confirmed."""
    failed = False
    package = component.split("/", 1)[0]
    a11y = f"{package}/dev.kaya.KayaHarnessAccessibility"
    needs_a11y = script in lane.A11Y_SCENES
    # Startup hygiene handles an interrupted prior run; only an
    # A11Y_SCENES leg can have armed this run's service.
    if needs_a11y and not a11y_disarm(serial, package, a11y, out=log):
        return False
    adb(serial, "shell", "am", "force-stop", package, stdout=log,
        stderr=log)
    for picker in ("com.google.android.documentsui",
                   "com.android.documentsui"):
        adb(serial, "shell", "am", "force-stop", picker,
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    if not restore_touch_mode(serial, log):
        return False
    if (not flush_socket_kills(serial, package, log)
            and media_server.serves(script)):
        return False
    bank_hal_failures(serial, name)
    adb(serial, "logcat", "-c", stdout=log, stderr=log)
    # THE HARNESS'S EYES OUTSIDE THIS APP: the picker is a separate APK
    # and the platform stops one app reading another's UI, so picker
    # scenes need an accessibility service only adb can enable. Armed
    # AFTER force-stop and logcat -c, which kill the service and wipe the
    # connection message that proves it came up (docs/traps.md, "Package
    # replacement can resurrect a service after force-stop"). DELETED
    # BEFORE EACH SET: writing the value already there notifies nobody.
    if needs_a11y:
        ready = False
        bound = False
        for arm in range(1, 4):
            bound = False
            adb(serial, "logcat", "-c", stdout=log, stderr=log)
            adb(serial, "shell", "settings", "delete", "secure",
                "enabled_accessibility_services",
                stdout=subprocess.DEVNULL, stderr=log)
            adb(serial, "shell", "settings", "put", "secure",
                "enabled_accessibility_services", a11y,
                stdout=subprocess.DEVNULL, stderr=log)
            adb(serial, "shell", "settings", "put", "secure",
                "accessibility_enabled", "1", stdout=subprocess.DEVNULL,
                stderr=log)
            for _ in range(50):
                dump = adb_out(serial, "shell", "dumpsys",
                               "accessibility").replace("\r", "")
                if re.search(rf"Bound services:.*{A11Y_LABEL}", dump):
                    bound = True
                tail = adb_out(serial, "logcat", "-d", "-s",
                               "kaya:*").replace("\r", "")
                if bound and "KAYA_A11Y_WINDOWS: READY" in tail:
                    ready = True
                    break
                if "KAYA_A11Y_WINDOWS: BLIND" in tail:
                    break
                time.sleep(0.2)
            if ready:
                break
            if arm < 3:
                print(f"run-emulator: {serial} bound={int(bound)} but "
                      f"had no readable window on arm {arm} — re-arming",
                      file=log)
        if not ready and not rebooted:
            print(f"run-emulator: {serial} did not bind with a readable "
                  f"window after 3 arms — rebooting it once", file=log)
            adb(serial, "reboot", stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL)
            adb(serial, "wait-for-device", stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL)
            for _ in range(90):
                if adb_out(serial, "shell", "getprop",
                           "sys.boot_completed").strip() == "1":
                    break
                time.sleep(1)
            time.sleep(5)
            return run_apk_on(serial, name, apk, component, script,
                              extras, remount_expect, two_act, log,
                              rebooted=True)
        if not ready:
            print(f"run-emulator: the harness accessibility service "
                  f"never bound with a readable window on {serial}",
                  file=log)
            print("  (three arms and a reboot; "
                  "enabled_accessibility_services was set to", file=log)
            print(f"   {a11y}, bound={int(bound)} — the scene would run "
                  f"with blind eyes and report", file=log)
            print("   a picker that never came up)", file=log)
            return False
    # A SECOND ACT STARTS FROM AN EMPTY STATE HOME: the marker act one
    # writes is consumed on read, but a run killed between the two acts
    # leaves both files behind and a stale verdict would answer for this
    # run (docs/tasks-s9-plan.md R6).
    if two_act:
        run_as(serial, package, "rm", "-rf", act2_rel(name))
        # A safe save's backups belong to the leg that left them, and a
        # second act counts the ones it is handed (saferestore.steps).
        run_as(serial, package, "rm", "-rf", "files/kaya-safesave")
    # The ring APPENDS its dump, so a red leg's bundle carried every earlier
    # red's dump on this phone ahead of its own (docs/traps.md, the quick-add
    # field panned above its sheet's top).
    run_as(serial, package, "rm", "-f", f"files/verb-trace-{name}.txt")
    rec_proc = None
    rec_extra = []
    if os.environ.get("KAYA_RECORD"):
        adb(serial, "shell", "rm", "-f", "/data/local/tmp/kaya-rec.mp4",
            stdout=log, stderr=log)
        rec_proc = subprocess.Popen(
            ["adb", "-s", serial, "shell", "screenrecord",
             "/data/local/tmp/kaya-rec.mp4"],
            stdout=log, stderr=log)
        rec_extra = ["--es", "KAYA_RECORD", "1"]
    if name in lane.QUIET:
        print(f"{name}: {lane_health.wait_pool_settled()}", file=log)
    host = (lane_health.HostTimeline().start()
            if script in CAPTURE_SCENES or name in lane.QUIET else None)
    adb(serial, "shell", "am", "start", "-W", "-n", component, "--es",
        "KAYA_SELFTEST", script, *rec_extra, *extras,
        stdout=subprocess.DEVNULL, stderr=log)
    upright = hold_upright(serial, log, "leg start")
    if not upright:
        failed = True
    pinned = "KAYA_ORIENTATION" in extras
    if pinned or serial in LANDSCAPE_RAN:
        if not leg_rotation(serial, log, pinned):
            failed = True
        if pinned:
            LANDSCAPE_RAN.add(serial)
        else:
            LANDSCAPE_RAN.discard(serial)
    # POLLED DUMPS, NEVER ONE STREAM: a streaming watch wedged for its
    # whole 60s with the verdict already sitting in the buffer it was
    # reading (docs/traps.md 2026-08-28). NO PER-LEG SCREENSHOT: 48 of
    # 52 outputs were the launcher's WALLPAPER (measured 2026-07-27) —
    # `am start -W` already blocks until the first frame and the scene
    # exits ~300ms after its verdict.
    out = ""
    # THE `drag` VERB'S ONE HAND (docs/dnd-plan.md D10). The harness runs
    # INSIDE the app and no app may inject a system drag, so it prints
    # both widgets' centres in screen pixels and this poll — which is
    # already re-reading the whole buffer every half second — runs the
    # real gesture on the leg's OWN device.
    #
    # REQUEST, INJECT, and re-inject ONLY while the gesture was lost: a
    # touch injected into the first ~400ms of a leg never starts (the
    # launch transition and the splash window are still coming down,
    # measured 2026-09-03). Re-injection exists for that alone — once the
    # app logs KAYA_DRAG_STARTED (the source's transferData ran, so the
    # gesture took) the seq is IN FLIGHT and a fresh drag would clobber
    # a slow-ending one under load, which is exactly what reddened one
    # reorder under the matrix (docs/traps.md). The app acks the drag that
    # ENDED, refused or taken; drags are serial, so the start count at a
    # seq's first injection dates every later start to that seq.
    served = {}
    # THE CAPTURE LEGS' MICROPHONE (docs/capture-plan.md §7): the tone starts
    # once the app's input EXISTS (an injection with none ends the emulator
    # in SIGSEGV) and BEFORE it records (an injection started under a
    # recording input broke the guest HAL's reads for good under load), the
    # app starting its input on this runner's answer; it streams to the leg's
    # end, since a second call is refused while the first's microphone is
    # still registered (docs/probes/capture-2026-10-01/compose-measured.md).
    mic = {"feed": None, "seen": set()}
    if script in CAPTURE_SCENES:
        print(f"{name}: {lane_capture_state(serial)}", file=log)
    # The shade taps this leg has served, keyed by the app's own sequence
    # number — the drag's bookkeeping, one verb over.
    tapped = {}
    replied = {}
    keyed = {}
    held = set()
    pressed = set()
    # 240 ROUNDS, roughly 0.7s each: the budget has to outlast a leg that
    # is FAILING, and a failing step costs this backend up to 15s now
    # (KayaCompose.kt's stepDeadline, the core's own POLL_DEADLINE). At
    # 120 a red leg with five failed steps could run past the poll and be
    # written down as "no verdict" — a legible failure turned into an
    # illegible one. A green leg breaks on its verdict and pays nothing.
    # A TWO-ACT SCENE PUBLISHES ACT ONE'S VERDICT UNDER ITS OWN WORDS
    # (docs/tasks-s9-plan.md R6), so this poll waits for that one and the
    # ordinary verdict below is act TWO's, out of the file.
    verdict_pat = (r"^.*KAYA_SELFTEST: ACT 1 (?:OK|FAILED).*$" if two_act
                   else r"^.*KAYA_SELFTEST: (?:OK|FAILED).*$")
    for _ in range(240 if upright else 0):
        dump = kaya_logcat(serial)
        m = re.search(verdict_pat, dump, re.M)
        if m:
            out = m.group(0)
            break
        acked = set(re.findall(r"KAYA_ACK: draganddrop (\d+)", dump))
        starts = kaya_starts(dump)
        # THE SHADE TAP the `notification_activate` verb asks for. Re-tried
        # only while the app has not acked: the tap lands on SystemUI, and
        # a second one after the app answered would open the shade over the
        # next step.
        tap_acked = set(re.findall(r"KAYA_ACK: notify_tap (\d+)", dump))
        # AND THE REPLY the `notification_reply` verb asks for, the same
        # bookkeeping one action over (docs/notification-reply-plan.md §4).
        reply_acked = set(re.findall(r"KAYA_ACK: notify_reply (\d+)", dump))
        for seq, title, text in re.findall(
                r"KAYA_REQUEST: notify_reply (\d+) ([^\t\r\n]*)\t([^\r\n]*)", dump):
            tries, last = replied.get(seq, (0, 0.0))
            if seq in reply_acked or tries >= NOTIFY_TAP_TRIES:
                continue
            if tries and time.monotonic() - last < NOTIFY_TAP_RETRY_S:
                continue
            began = time.monotonic()
            told = reply_notification(serial, title, text, log)
            replied[seq] = (tries + 1, time.monotonic())
            reported = report_shade_hand(serial, package, seq, tries + 1, told)
            print(f"{name}: notify_reply #{seq} try {tries + 1} -> {told} in "
                  f"{int((time.monotonic() - began) * 1000)}ms; {reported}", file=log)
        for seq, title in re.findall(r"KAYA_REQUEST: notify_tap (\d+) (.*)",
                                     dump):
            title = title.rstrip("\r")
            tries, last = tapped.get(seq, (0, 0.0))
            if seq in tap_acked or tries >= NOTIFY_TAP_TRIES:
                continue
            if tries and time.monotonic() - last < NOTIFY_TAP_RETRY_S:
                continue
            began = time.monotonic()
            told = tap_notification(serial, title, log)
            tapped[seq] = (tries + 1, time.monotonic())
            reported = report_shade_hand(serial, package, seq, tries + 1, told)
            print(f"{name}: notify_tap #{seq} try {tries + 1} -> {told} in "
                  f"{int((time.monotonic() - began) * 1000)}ms; {reported}", file=log)
        # THE MEDIA VERBS' HAND (docs/media-plan.md §5): a media key
        # dispatched THROUGH THE SYSTEM, re-dispatched until the app acks
        # its arrival, and the window manager's keep-screen-on read back
        # into the app's files directory, since no app may dump it.
        key_acked = set(re.findall(r"KAYA_ACK: media_key (\d+)", dump))
        for seq, key in re.findall(r"KAYA_REQUEST: media_key (\d+) (\S+)", dump):
            tries, last = keyed.get(seq, (0, 0.0))
            if seq in key_acked or tries >= MEDIA_KEY_TRIES:
                continue
            if tries and time.monotonic() - last < MEDIA_KEY_RETRY_S:
                continue
            told = dispatch_media_key(serial, key, log)
            keyed[seq] = (tries + 1, time.monotonic())
            print(f"{name}: media_key #{seq} {key} try {tries + 1} -> {told}", file=log)
        # `press tab|space` (docs/reveal-plan.md V10): a key through the
        # system's input pipeline, which leaves touch mode as a keyboard
        # does; the app's own dispatch reaches no ViewRootImpl stage.
        for seq, code in re.findall(r"KAYA_REQUEST: key (\d+) (\d+)", dump):
            if seq in pressed:
                continue
            pressed.add(seq)
            told = answer_key(serial, package, seq, code)
            print(f"{name}: key #{seq} {code} -> {told}", file=log)
        for seq in re.findall(r"KAYA_REQUEST: hold_screen (\d+)", dump):
            if seq in held:
                continue
            held.add(seq)
            told = answer_hold_screen(serial, package, seq, log)
            print(f"{name}: hold_screen #{seq} -> {told}", file=log)
        for seq, *box, ground_x in re.findall(
                r"KAYA_REQUEST: video_ink (\d+) (-?\d+) (-?\d+) (-?\d+) (-?\d+) (-?\d+)", dump):
            if seq in held:
                continue
            held.add(seq)
            told = answer_video_ink(serial, package, seq, tuple(int(v) for v in box),
                                    int(ground_x), log)
            print(f"{name}: video_ink #{seq} -> {told}", file=log)
        for seq, *point in re.findall(
                r"KAYA_REQUEST: draganddrop (\d+) (-?\d+) (-?\d+) (-?\d+) "
                r"(-?\d+) (\d+)", dump):
            tries, last, starts_at = served.get(seq, (0, 0.0, starts))
            if seq in acked or tries >= DRAG_INJECT_TRIES:
                continue
            # In flight: a start postdates this seq's first injection.
            if tries and starts > starts_at:
                continue
            if tries and time.monotonic() - last < DRAG_INJECT_RETRY_S:
                continue
            *aim, asked = point
            ms, spelled = drag_duration_spelled(int(asked), drag_load())
            began = time.monotonic()
            told = inject_drag(serial, aim, ms, starts, log)
            served[seq] = (tries + 1, time.monotonic(),
                           starts_at if tries else starts)
            print(f"{name}: draganddrop #{seq} try {tries + 1} "
                  f"{' '.join(aim)} {spelled} -> {told} in "
                  f"{int((time.monotonic() - began) * 1000)}ms", file=log)
        for seq in re.findall(r"KAYA_REQUEST: microphone (\d+)", dump):
            if seq not in mic["seen"]:
                mic["seen"].add(seq)
                print(f"{name}: microphone #{seq} -> {lane_microphone(serial, mic)}", file=log)
        time.sleep(0.5)
    if mic["feed"] is not None:
        feed = mic["feed"]
        emulator_capture.stop(feed)
        LIVE_FEEDS.discard(feed)
        print(f"{name}: microphone stopped at the leg's end; {feed.sentence()}", file=log)
    if host is not None:
        (LEGS_DIR / f"{name}.log").with_suffix(".host-timeline").write_text(
            host.stop(), encoding="utf-8")
        print(f"{name}: {host.summary()}", file=log)
    if script in CAPTURE_SCENES:
        print(f"{name}: {capture_audio_timeline(serial, host)}", file=log)
    if out:
        CORE_DIAG["legs"] += 1
        if CORE_DIAG_LINE in dump:
            CORE_DIAG["seen"] += 1
    print(out, file=log)
    if two_act:
        act_one = out
        out = (act_two(serial, name, package, component, dump, log)
               if "KAYA_SELFTEST: ACT 1 OK" in act_one else "")
        # ONE LEG, TWO VERDICTS: the leg is PASS only when act one left
        # cleanly and the process the platform started answered. Act one
        # is named by its VERDICT alone — its whole observation list is
        # already printed above, and a scene as long as the task
        # manager's puts a thousand characters in front of the answer
        # this line exists to give.
        said = re.search(r"KAYA_SELFTEST: (ACT 1 (?:OK|FAILED))", act_one)
        print(f"{name}: two acts — "
              f"{said.group(1) if said else '(no ACT 1 verdict)'} + "
              f"{out or '(no ACT 2 verdict)'}", file=log)
    if not verdict_reader.green(out) and out and served:
        # The drag WATCH's instrument, beside the injections: every drag
        # event the app saw, so "drag ended none" under a matrix says which
        # target the pointer entered and where the drop landed.
        for line in re.findall(r"^.*KAYA_DRAG_EVENT: .*$", dump, re.M):
            print(f"{name}: {line.split('KAYA_DRAG_EVENT: ', 1)[1]}", file=log)
    if not verdict_reader.green(out) and out:
        # THE THREE-LINK TRACE (docs/deferred.md's android
        # `portfolio-python` WATCH): the app dumps its ring just before
        # the verdict, so the verb's own dispatch, the widget's handler
        # and the batch that answered are all in THIS dump — printed
        # here rather than left to the 60-line tail below, which a long
        # scene's trace outruns.
        for line in re.findall(r"^.*\bKAYA_DIAG:? .*$", dump, re.M):
            print(f"{name}: {line.split('KAYA_DIAG', 1)[1].lstrip(': ')}",
                  file=log)
    # THE RECREATION LEG'S OWN PROOF (docs/deferred.md's mount entry):
    # a green verdict does not say the relaunch happened. Both sentences
    # come out of the SAME process's harness thread, so the pair is the
    # whole claim: two onCreates, one process, the remaining expects
    # green after the second. AND THE PRESENTATION RE-REPORTED: the core
    # LATCHES the last scale and appearance, so a composition that never
    # reports again moves nothing observable.
    if remount_expect:
        remount_log = adb_out(serial, "logcat", "-d", "-s",
                              "kaya:*").replace("\r", "")
        if remount_expect not in remount_log:
            print(f"{name}: the recreation never fired — the log "
                  f"carries no", file=log)
            print(f'  "{remount_expect}"', file=log)
            print("  (KAYA_RECREATE_AFTER counts non-comment "
                  "statements; a scene edit moves it)", file=log)
            failed = True
        if "KAYA_REMOUNT: re-attached" not in remount_log:
            print(f"{name}: the re-created activity never re-attached "
                  f"in this process", file=log)
            failed = True
        reports = remount_log.count("KAYA_PRESENTATION:")
        if reports < 2:
            print(f"{name}: the presentation was reported {reports} "
                  f"time(s) across two", file=log)
            print("  compositions — a re-attached surface must report "
                  "its own scale and", file=log)
            print("  appearance (KayaRoot's LaunchedEffect)", file=log)
            failed = True
    if os.environ.get("KAYA_RECORD"):
        rec_dir = ROOT / f"target/recordings/android/{name}"
        rec_dir.mkdir(parents=True, exist_ok=True)
        t_kill = int(time.time() * 1000)
        adb(serial, "shell", "kill -2 $(pidof screenrecord)",
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        if rec_proc is not None:
            rec_proc.wait()
        time.sleep(1)
        pulled = adb(serial, "pull", "/data/local/tmp/kaya-rec.mp4",
                     str(rec_dir / "video.mp4"), stdout=log, stderr=log).returncode
        with open(rec_dir / "leg.log", "w", encoding="utf-8",
                  errors="replace") as lf:
            run(["adb", "-s", serial, "logcat", "-d", "-s", "kaya:*"],
                stdout=lf, stderr=subprocess.DEVNULL, **TEXT)
        if pulled:
            print(f"{name}: adb pull of the recording exited {pulled}", file=log)
            dur_ms = 0
        else:
            dur_ms = recording_duration_ms(rec_dir / "video.mp4", log)
        if not dur_ms:
            print(f"{name}: recording produced no readable video",
                  file=log)
            failed = True
        elif run([str(ROOT / "tools/harness-extract.sh"),
                  str(rec_dir / "video.mp4"), str(rec_dir / "leg.log"),
                  str(t_kill - dur_ms), str(rec_dir / "steps")],
                 stdout=log, stderr=log).returncode != 0:
            failed = True
    if failed or not verdict_reader.green(out):
        # THE PICTURE FIRST, because it is the only evidence with a
        # CLOCK on it: the scene exits about 300ms after its verdict and
        # every adb round trip below spends some of that (the verb
        # trace, the four logcat dumps). Everything else in this block
        # reads buffers that keep. Beside the log for the flight
        # recorder to adopt (AndroidRecorder.android_leg) — drain() is
        # far too late, since the device goes back to the pool when this
        # function returns.
        device_capture(serial, package, name, log)
        app_shot(serial, package, name, log)
        # The DEVICE, first: nothing else in this log says which
        # emulator ran the leg, and the dump below is only chaseable
        # there.
        print(f"leg device: {serial}", file=log)
        windows = adb_out(serial, "shell", "dumpsys", "window")
        turns = [ln.strip() for ln in windows.splitlines()
                 if re.search(r"ROTATION_\d+ to ROTATION_|mode=USER_ROTATION"
                              r"|caller=", ln)]
        print(f"rotation at the verdict: "
              f"{adb_out(serial, 'shell', 'cmd', 'window', 'user-rotation').strip()!r} "
              f"(blind to a turned user rotation while a portrait-only window "
              f"such as the launcher is in front); the window manager's last "
              f"rotation records:", file=log)
        print("\n".join(turns[-12:]) or "  none", file=log)
        print("host load at the verdict: {:.1f} / {:.1f} / {:.1f} (1, 5, 15 min) "
              "on {} cores".format(*os.getloadavg(), os.cpu_count()), file=log)
        # THREE TAGS, NOT ONE: AndroidRuntime carries JVM exceptions
        # only, a Go panic goes under `Go` (measured 2026-08-07), and
        # DEBUG:F is the tombstone header. THE SENTENCE THAT NAMES THE
        # CAUSE COMES FIRST, AND WHOLE — a tombstone puts its `Abort
        # message:` ABOVE its frames, so a bare tail of a forty-frame
        # stack drops exactly the line a reader needs (2026-08-19).
        crash = out_of(["adb", "-s", serial, "logcat", "-d", "-b",
                        "crash,main", "-s", "AndroidRuntime:E", "Go:E",
                        "kaya:E", "DEBUG:F"])
        heads = crash_heads(crash)
        print("\n".join(heads[:12]), file=log)
        stack = out_of(["adb", "-s", serial, "logcat", "-d", "-s",
                        "AndroidRuntime:E", "Go:E", "DEBUG:F"])
        print("\n".join(stack.splitlines()[-30:]), file=log)
        # AND THE HARNESS TRACE: a failure with no crash keeps only
        # crash-shaped lines otherwise, which is NOTHING — four
        # save-dialog sightings were investigated off a one-line verdict
        # because the step timings died with the buffer (2026-08-20).
        trace = out_of(["adb", "-s", serial, "logcat", "-d", "-s",
                        "kaya:*"])
        print("\n".join(trace.splitlines()[-60:]), file=log)
        # AND THE SYSTEM'S SIDE OF A LOST DIALOG RESULT, read AT FAIL
        # TIME because the main buffer rotates in about a minute on a
        # busy leg. The events buffer still held the am_ timeline, which
        # is why it rides along.
        sys_side = out_of(["adb", "-s", serial, "logcat", "-d", "-b",
                           "events,main"])
        wanted = [ln for ln in sys_side.splitlines()
                  if re.search(r"documentsui|has died|am_kill|am_freeze"
                               r"|am_proc_died|ANR in|force.?stop", ln,
                               re.I)]
        print("\n".join(wanted[-60:]), file=log)
        # AND THE WHOLE BUFFER TO A FILE, because the NEXT leg on this
        # device starts with `logcat -c` — this dump is the only
        # complete record the sighting will ever have.
        keep = ROOT / "target/validate-failures"
        keep.mkdir(parents=True, exist_ok=True)
        with open(keep / f"android-{name}-buffers.log", "w",
                  encoding="utf-8", errors="replace") as bf:
            run(["adb", "-s", serial, "logcat", "-d", "-b", "all"],
                stdout=bf, stderr=subprocess.DEVNULL, **TEXT)
        with open(keep / f"android-{name}-activities.txt", "w",
                  encoding="utf-8", errors="replace") as af:
            run(["adb", "-s", serial, "shell", "dumpsys", "activity",
                 "activities"], stdout=af, stderr=subprocess.DEVNULL,
                **TEXT)
        print(f"full buffers kept at target/validate-failures/"
              f"android-{name}-buffers.log", file=log)
        full_buffers = (keep / f"android-{name}-buffers.log").read_text(
            encoding="utf-8", errors="replace")
        print(failed_steps_said(name, out, full_buffers), file=log)
        sidecar = LEGS_DIR / f"{name}.log"
        sidecar.with_suffix(".system-events").write_text(
            flightrec_lane.android_system_events(full_buffers), encoding="utf-8")
        anrs = subprocess.run(
            ["timeout", "20", "adb", "-s", serial, "shell", "dumpsys",
             "dropbox", "--print", "data_app_anr"],
            stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            text=True, encoding="utf-8", errors="replace", check=False)
        sidecar.with_suffix(".anr-history").write_text(
            flightrec_lane.android_anr_history(package, anrs.stdout, anrs.returncode),
            encoding="utf-8")
        shade = subprocess.run(
            ["timeout", "20", "adb", "-s", serial, "shell", "dumpsys", "activity",
             "service", "com.android.systemui/.SystemUIService", "ShadeLog",
             "ShadeWindowLog", "NotifRemoteInputLog"],
            stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            text=True, encoding="utf-8", errors="replace", check=False)
        sidecar.with_suffix(".shade-history").write_text(
            flightrec_lane.android_shade_history(shade.stdout, shade.returncode),
            encoding="utf-8")
        # THE VERB TRACE, out of the app's private files dir through
        # run-as (the debug APKs are debuggable).
        pulled = subprocess.run(
            ["adb", "-s", serial, "exec-out", "run-as", package, "cat",
             f"files/verb-trace-{name}.txt"],
            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, check=False)
        if pulled.returncode == 0 and pulled.stdout:
            dest = (LEGS_DIR / f"{name}.log").with_suffix(".vtrace")
            dest.write_bytes(pulled.stdout)
            print(f"verb trace kept beside the log ({len(pulled.stdout)} "
                  f"bytes)", file=log)
        failed = True
    refused = secure_refusals(serial, name, extras, dump, log, failed)
    if refused:
        print("\n".join(refused), file=log)
        failed = True
    if needs_a11y and not a11y_disarm(serial, package, a11y, out=log):
        failed = True
    if not leg_app_stopped(serial, name, package, log):
        failed = True
    return not failed


def secure_refusals(serial, name, extras, dump, log, failed):
    """tools/lib/secure_scan.py over everything this leg wrote: the app's
    log at the verdict, the device's whole log buffer, the leg's log and
    the sidecars the flight recorder adopts."""
    script = ""
    for flag, value in zip(extras, extras[1:]):
        if flag == "KAYA_SELFTEST_SCRIPT":
            script = value.removeprefix("'").removesuffix("'").replace("'\\''", "'")
    if not secure_scan.secrets_in(script):
        return []
    log.flush()
    leg_log = LEGS_DIR / f"{name}.log"
    transcripts = {"app log": dump,
                   "device log": out_of(["timeout", "20", "adb", "-s", serial,
                                         "logcat", "-d", "-b", "all"])}
    for label, path in (("leg log", leg_log),
                        ("verb trace", leg_log.with_suffix(".vtrace")),
                        ("logcat tail", leg_log.with_suffix(".logcat")),
                        ("system events", leg_log.with_suffix(".system-events")),
                        ("kept buffers",
                         ROOT / f"target/validate-failures/android-{name}-buffers.log")):
        if path.is_file() and (failed or label != "kept buffers"):
            transcripts[label] = path.read_text(encoding="utf-8", errors="replace")
    return secure_scan.refusals(script, transcripts)


# ------------------------------------------------------------ the pool
_dev_slots = list(range(POOL))
_slots_lock = threading.Condition()
_tablet_lock = threading.Lock()
_leg_names = []
_leg_threads = []
_tablet_threads = []


def _claim_device(eligible=None):
    """A free slot; with [eligible], only one of those (a media leg's)."""
    with _slots_lock:
        while True:
            if eligible is None and _dev_slots:
                return _dev_slots.pop(0)
            fit = [s for s in _dev_slots if eligible is not None and s in eligible]
            if fit:
                _dev_slots.remove(fit[0])
                return fit[0]
            _slots_lock.wait()


def _release_device(slot):
    with _slots_lock:
        _dev_slots.append(slot)
        _slots_lock.notify_all()


@contextlib.contextmanager
def staging_claim(serial):
    """The device claimed like a leg's for its staging: the previous suite's
    last legs may still be running, and the disarm writes the device's
    accessibility settings (docs/traps.md, the android pool's suite drains)."""
    slot = SERIALS.index(serial) if serial in SERIALS else None
    if slot is None:
        _tablet_lock.acquire()
    else:
        _claim_device({slot})
    try:
        yield
    finally:
        if slot is None:
            _tablet_lock.release()
        else:
            _release_device(slot)


def device_online(serial, log):
    """The claimed device's adb state, waited back for when it is not
    `device`: a transport that drops for half a second otherwise fails
    every leg that claims it in that half second (docs/traps.md, the
    android pool's suite drains)."""
    state = out_of(["adb", "-s", serial, "get-state"],
                   stderr=subprocess.STDOUT).strip()
    if state == "device":
        return True
    t0 = time.monotonic()
    run(["timeout", "30", "adb", "-s", serial, "wait-for-device"],
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    again = out_of(["adb", "-s", serial, "get-state"],
                   stderr=subprocess.STDOUT).strip()
    print(f"run-emulator: {serial} answered {state or 'nothing'!r} at "
          f"claim; {again or 'nothing'!r} after "
          f"{time.monotonic() - t0:.1f}s of wait-for-device", file=log)
    return again == "device"


def _leg_refused(name):
    """A leg no device could run, written down as the verdict files say."""
    for suffix, text in ((".secs", "0\n"), (".verdict", "FAIL\n")):
        (LEGS_DIR / f"{name}{suffix}").write_text(text, encoding="utf-8")


def _leg_worker(name, script, args, tablet):
    with open(LEGS_DIR / f"{name}.log", "w", encoding="utf-8",
              errors="replace", buffering=1) as log:
        if tablet:
            _tablet_lock.acquire()
            serial, slot = TABLET_SERIAL, None
        elif media_server.serves(script):
            # A MEDIA LEG RUNS ONLY WHERE THE LANE'S SERVER ANSWERS
            # (MEDIA_ROUTES, measured once when it started).
            if not MEDIA_ROUTES:
                print(f"{name}: no device of the pool reaches {MEDIA_URL}: "
                      f"{'; '.join(MEDIA_UNROUTED)}", file=log)
                _leg_refused(name)
                return
            slot = _claim_device(MEDIA_ROUTES)
            serial = SERIALS[slot]
        else:
            slot = _claim_device()
            serial = SERIALS[slot]
        t0 = time.monotonic()
        wall0 = time.time()
        try:
            ready = device_online(serial, log)
            # The ranges leg's slot-local IME re-assert: on the device
            # it just claimed, before the launch, failing through the
            # normal leg verdict path (select_helper_ime carries the
            # reason).
            if (script in lane.IME_SCENES
                    and not select_helper_ime(serial, log)):
                ready = False
            cutout = leg_cutout(args[3])
            if ready and cutout and not cutout_overlay(serial, cutout, True, log):
                ready = False
            try:
                ok = ready and run_apk_on(serial, name, *args, log=log)
            finally:
                if cutout and not cutout_overlay(serial, cutout, False, log):
                    ok = False
        finally:
            if tablet:
                _tablet_lock.release()
            else:
                _release_device(slot)
        secs = int(time.monotonic() - t0)
        (LEGS_DIR / f"{name}.secs").write_text(f"{secs}\n",
                                               encoding="utf-8")
        (LEGS_DIR / f"{name}.window").write_text(
            f"{wall0:.3f} {time.time():.3f}\n", encoding="utf-8")
        (LEGS_DIR / f"{name}.verdict").write_text(
            f"{'PASS' if ok else 'FAIL'}\n", encoding="utf-8")


@contextlib.contextmanager
def scene_setting(name):
    """THE DEVICE'S OWN SETTING around a setting leg (lanes/android.py's
    SCENE_SETTINGS): every phone in the pool, since the worker picks its
    device; deleted after whatever the verdict, since the value was absent
    before this lane touched it. Only an isolated leg may carry one, which
    lanes/android.py refuses otherwise at import."""
    setting = lane.SCENE_SETTINGS.get(lane.scene_of(name))
    if setting:
        namespace, key, value = setting
        for serial in SERIALS:
            adb(serial, "shell", "settings", "put", namespace, key, value)
    try:
        yield
    finally:
        if setting:
            namespace, key, _ = setting
            for serial in SERIALS:
                adb(serial, "shell", "settings", "delete", namespace, key)


def queue_leg(name, script, args, tablet=False):
    # THE MATRIX-WIDE TOKEN (tools/lib/exclusive.py): start nothing while
    # another lane holds it; for this lane's exclusive legs, empty the pool
    # first, then hold it and run the leg inline.
    exclusive.wait("android", name)
    mode = os.environ.get("KAYA_EXCLUSIVE", "")
    if (mode == "only") != (name in lane.EXCLUSIVE) and mode in ("only", "skip"):
        return
    _leg_names.append(name)
    if name in lane.ALONE:
        for t in [*_leg_threads, *_tablet_threads]:
            t.join()
        with scene_setting(name):
            _leg_worker(name, script, args, tablet)
        return
    if name in lane.EXCLUSIVE:
        for t in [*_leg_threads, *_tablet_threads]:
            t.join()
        with exclusive.hold("android", name), scene_setting(name):
            _leg_worker(name, script, args, tablet)
        return
    t = threading.Thread(target=_leg_worker,
                         args=(name, script, args, tablet))
    t.start()
    if tablet:
        # The tablet's legs are tracked apart from the pool's: riding
        # the pool count they would throttle a pool they do not use and
        # eventually trip its wedge watchdog.
        _tablet_threads.append(t)
        return
    _leg_threads.append(t)
    # A wedged pool must die loudly in minutes, not silently absorb
    # tens of legs.
    spins = 0
    while sum(t.is_alive() for t in _leg_threads) >= len(SERIALS):
        spins += 1
        if spins > 900:
            die(f"pool wedged: "
                f"{sum(t.is_alive() for t in _leg_threads)} legs "
                f"running, none finishing; queued={len(_leg_names)}")
        time.sleep(0.2)


def drain():
    global status
    for t in [*_leg_threads, *_tablet_threads]:
        t.join()
    _leg_threads.clear()
    _tablet_threads.clear()
    for name in _leg_names:
        vfile = LEGS_DIR / f"{name}.verdict"
        verdict = (vfile.read_text(encoding="utf-8").strip()
                   if vfile.is_file() else "FAIL")
        print(f"== {name} ==")
        lfile = LEGS_DIR / f"{name}.log"
        if lfile.is_file():
            print(lfile.read_text(encoding="utf-8", errors="replace"),
                  end="", flush=True)
        if verdict != "PASS":
            status = 1
        sfile = LEGS_DIR / f"{name}.secs"
        secs = (sfile.read_text(encoding="utf-8").strip()
                if sfile.is_file() else "?")
        # THE JOURNAL TAKES EVERY LEG, pass or fail; the bundle carries
        # the device roster too, because only the roster tells an
        # offline emulator from a failed assertion.
        FR.android_leg(name, verdict, secs, LEGS_DIR / f"{name}.log",
                       serves=media_server.serves(lane.scene_of(name)))
        print(f"{name}: {verdict} ({secs}s)", flush=True)
    _leg_names.clear()


# ------------------------------------------------- the scene scripts
def scene_script(scene):
    """Comments stripped, every line folded into `;` — the grammar's
    newline stand-in, because intent extras cannot carry newlines
    through the shell."""
    lines = [line for line in
             (ROOT / f"tools/scenes/{scene}.steps").read_text(
                 encoding="utf-8").splitlines()
             if not line.startswith("#")]
    return ";".join(lines) + ";"


def scene_script_cut(scene, cut, keep, extra=""):
    """The phone-expressible prefix, decided in tools/lib/scene_cut.py —
    one census for run-sim, this runner and check-steps."""
    path = ROOT / f"tools/scenes/{scene}.steps"
    try:
        prefix, dropped = scene_cut.scene_prefix(path, cut, keep, extra,
                                                 who="run-emulator")
    except scene_cut.CutRefused as exc:
        die(str(exc))
    for line in dropped:
        if line.strip():
            print(f"run-emulator: NOT RUN on this host (after `{cut}`): "
                  f"{line.strip()}", file=sys.stderr)
    return ";".join(line.strip() for line in prefix if line.strip()) + ";"



drop_block = scene_cut.drop_block
drop_blocks = scene_cut.drop_blocks


def drop_block_selftest():
    """The shared drop's refusals (tools/lib/scene_cut.py), watched firing
    on every launch — the runner is the only wall a lane's drop has."""
    try:
        reds = scene_cut.drop_block_selftest()
    except AssertionError as e:
        die(f"run-emulator: {e}")
    print(f"run-emulator: drop_block refused {reds} bad drops", flush=True)


drop_block_selftest()

_socket_reds = android_sockets.self_test()
if _socket_reds:
    die("run-emulator: " + "; ".join(_socket_reds))
print(f"run-emulator: android_sockets read {len(android_sockets.CASES)} "
      f"pending-destruction dumps", flush=True)


def scene_script_drop(scene, blocks):
    """A BLOCK OUT OF THE MIDDLE, where a CUT can only take a tail: the
    identity scene's `expect_title window#1` reads the declared NAME off
    a window this host has not got, and below it sit the live widgets
    and the SECOND expect_app_icon; the dnd scene's `drag_file` is a
    FOREIGN source no phone app can be handed (docs/dnd-plan.md D9), and
    the one assertion it feeds goes with it — an expect over a step that
    did not run is a lie. EACH SPEC IS A LEADING RUN OF WORDS, AS SHORT
    AS IT CAN BE while naming exactly one step — `drag_file` is the
    whole spec, and identity's stops at `expect_title window#1` rather
    than retyping the declared name after it, which is the second source
    of truth guests/assets/identity.toml exists to prevent. Only a
    discriminator no shorter spec has may be a quoted value: six steps
    share `expect label#4`. THE iOS LANE TAKES THE SAME LIST AND THE
    SAME GRAMMAR — two mobile lanes, one question, and two answers is
    how lanes drift — and tools/ios/run-sim.py's own drop still names
    ONE step by (verb, target): it takes this shape when it next needs a
    block, which is the same `drag_file` cut (docs/dnd-plan.md D9).

    SEVERAL BLOCKS, in the table's order, each refused on its own terms:
    taskspersist's two desktop-only steps sit on opposite sides of the
    `relaunch` (the resize in act one, the frame assertion in act two), so
    no one contiguous block names them and a CUT would take the whole
    second act with it (docs/tasks-s4-plan.md §4, the phone cut)."""
    path = ROOT / f"tools/scenes/{scene}.steps"
    lines = [" ".join(line.split()) for line in
             path.read_text(encoding="utf-8").splitlines()
             if line.strip() and not line.lstrip().startswith("#")]
    try:
        lines, taken = drop_blocks(lines, blocks)
    except ValueError as e:
        die(f"run-emulator: {path}: {e}")
    for why, gone in taken:
        for line in gone:
            print(f"run-emulator: NOT RUN on this host ({why}): {line}",
                  file=sys.stderr)
    return ";".join(lines) + ";"


# Every leg's script is PRECOMPUTED here, so a refused cut or drop — or
# a missing .steps file — kills the lane before any device sees a leg:
# measured 2026-08-16, three legs green-on-nothing ("script has no
# expects") from an inline refusal.
_scripts = {}


def script_for(scene):
    if scene not in _scripts:
        mods = lane.MODS.get(scene, {})
        if "cut" in mods:
            verb, keep, extra = mods["cut"]
            text = scene_script_cut(scene, verb, keep, extra)
        elif "drop" in mods:
            text = scene_script_drop(scene, mods["drop"])
        else:
            text = scene_script(scene)
        _scripts[scene] = text + mods.get("append", "")
    return _scripts[scene]


for _scene in sorted({lane.scene_of(_leg) for _leg in lane.legs()}):
    script_for(_scene)


def relaunch_count(script_text):
    """The `relaunch` statements in a leg's script — the interpreter's own
    flattening, one level simpler: this text is already `;`-joined and no
    quoted string can spell a bare statement. THE VERB, not the whole
    statement: the door rides as one argument (docs/tasks-s4-plan.md P5),
    so `relaunch launch` counts and `relaunch_soon` still does not."""
    return sum(1 for s in re.split(r"[;\n]", script_text)
               if s.split()[:1] == ["relaunch"])


def relaunch_count_selftest():
    """Watched on every launch, drop_block_selftest's shape: this reading
    decides whether a leg WAITS FOR A SECOND ACT, so a count that answers
    0 on a two-act scene runs act one and calls the leg green — the whole
    door untested with nothing red (docs/tasks-s9-plan.md R6)."""
    cases = (
        ("expect_title \"t\";relaunch;expect_entries 1", 1, "the shipped shape"),
        ("expect_title \"t\";expect_entries 0", 0, "no second act"),
        ("a;relaunch;b;relaunch;c", 2, "two acts, which the arm refuses"),
        ("expect label#0 \"relaunch\"", 0, "the word inside a quoted string"),
        ("relaunch_soon;expect_entries 1", 0, "a longer verb starting with it"),
        ("expect_title \"t\";relaunch launch;expect_entries 1", 1,
         "the plain door, whose argument is the door name"),
        ("  relaunch  \n expect_entries 1", 1, "spaces and a real newline"),
    )
    for text, want, why in cases:
        got = relaunch_count(text)
        if got != want:
            die(f"run-emulator: SELF-TEST FAIL — relaunch_count read {got} "
                f"and not {want} for {why}")
    print(f"run-emulator: relaunch_count agrees on {len(cases)} scripts",
          flush=True)


relaunch_count_selftest()


def kaya_logcat(serial):
    return out_of(["timeout", "10", "adb", "-s", serial, "logcat", "-d",
                   "-s", "kaya:*"])


def kaya_starts(dump):
    return len(re.findall(r"KAYA_DRAG_STARTED: draganddrop", dump))


def motionevent(serial, kind, x, y, log):
    return run(["timeout", "30", "adb", "-s", serial, "shell", "input",
                "motionevent", kind, str(int(x)), str(int(y))],
               stdout=log, stderr=log).returncode


# The notification shade's row, found by TEXT: uiautomator's dump is the
# only reader of another app's window this host has, and SystemUI's shade
# is another app's window. The title is what the scene asserted, so the
# row it names is the row it posted.
NOTIFY_TAP_TRIES = 3
MEDIA_KEY_TRIES = 5
MEDIA_KEY_RETRY_S = 2.0


def dispatch_media_key(serial, key, log):
    """session_send's hand: the key through the system's media session
    service, which picks the media button session, and that pick said."""
    got = subprocess.run(["timeout", "20", "adb", "-s", serial, "shell", "cmd",
                          "media_session", "dispatch", key],
                         stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                         check=False, **TEXT)
    dump = out_of(["timeout", "20", "adb", "-s", serial, "shell", "dumpsys",
                   "media_session"])
    chosen = re.search(r"Media button session is (.*)", dump)
    return (f"exit {got.returncode} {got.stdout.strip()!r}; media button "
            f"session: {chosen.group(1).strip() if chosen else 'not named'}")


CAPTURE_SCENES = {"capture", "capture_denied"}
CAPTURE_PACKAGES = {lane.SUITE_APPS[s][1] for s in ("compose", "jvm", "go")}
LIVE_FEEDS = set()


@atexit.register
def _stop_live_feeds():
    for feed in list(LIVE_FEEDS):
        emulator_capture.stop(feed)
        LIVE_FEEDS.discard(feed)


def lane_microphone(serial, mic):
    """The tone on, once per leg; what was done, for the leg's log."""
    if mic["feed"] is None:
        mic["feed"] = emulator_capture.start(serial)
        LIVE_FEEDS.add(mic["feed"])
        return mic["feed"].sentence()
    return f"already streaming; {mic['feed'].sentence()}"


HAL_AUDIO_TAG = "android.hardware.audio@7.1-impl.ranchu"
HAL_HISTORY_DIR = ROOT / "target/android-hal-history"


def hal_failures(serial):
    """The audio HAL's failed reads the device's log buffer holds now:
    (count, first time, last time)."""
    dump = out_of(["timeout", "10", "adb", "-s", serial, "logcat", "-d", "-v", "time",
                   "-s", f"{HAL_AUDIO_TAG}:*"]).replace("\r", "")
    times = [m.group(1) for line in dump.splitlines() if "pcm_readi failed" in line
             for m in [re.match(r"(\S+ \d\d:\d\d:\d\d)", line)] if m]
    return len(times), (times[0] if times else ""), (times[-1] if times else "")


def boot_id(serial):
    """A snapshot restore keeps the kernel's boot_id (measured 2026-11-12: two
    cold boots of emulator-5558 from default_boot read b660fecd), so the boot
    is the id plus when its uptime started, to the minute."""
    kernel = out_of(["timeout", "10", "adb", "-s", serial, "shell", "cat",
                     "/proc/sys/kernel/random/boot_id"]).strip()
    uptime = out_of(["timeout", "10", "adb", "-s", serial, "shell", "cat", "/proc/uptime"]).split()
    began = int((time.time() - float(uptime[0])) // 60) if uptime else 0
    return f"{kernel[:8]}@{began}"


def bank_hal_failures(serial, leg):
    """Before a leg's `logcat -c` wipes them, the HAL's failed reads are banked
    per device BOOT in a file the next lane process reads too, so a capture
    leg's account can say whether its input was broken before it opened
    (docs/traps.md, the emulator's audio input)."""
    count, first, last = hal_failures(serial)
    if not count:
        return
    boot = boot_id(serial)
    path = HAL_HISTORY_DIR / f"{serial}.json"
    try:
        held = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        held = {}
    if held.get("boot") != boot:
        held = {"boot": boot, "events": []}
    held["events"].append({"before": leg, "failed": count, "first": first, "last": last})
    HAL_HISTORY_DIR.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(held), encoding="utf-8")


def hal_history(serial):
    """What earlier legs in this device's boot banked (bank_hal_failures)."""
    boot = boot_id(serial)
    try:
        held = json.loads((HAL_HISTORY_DIR / f"{serial}.json").read_text(encoding="utf-8"))
    except (OSError, ValueError):
        held = {}
    uptime = out_of(["timeout", "10", "adb", "-s", serial, "shell", "cat", "/proc/uptime"]).split()
    up = f"up {float(uptime[0]):.0f}s" if uptime else "uptime unread"
    events = held.get("events", []) if held.get("boot") == boot else []
    head = f"; earlier in this boot ({up}, boot {boot or '?'})"
    if not events:
        return f"{head} no leg's log held a failed read"
    return (f"{head} the HAL had already failed: "
            + ", ".join(f"{e['failed']} read(s) {e['first']}..{e['last']} before {e['before']}"
                        for e in events))


def capture_audio_timeline(serial, host=None):
    """What the guest's audio HAL said while the leg's input ran, per second:
    a read the HAL padded with silence and a read that FAILED. A capture leg
    hearing `samples silent` under an injected tone is the HAL failing its
    reads (docs/probes/capture-2026-10-01/compose-measured.md), which no
    kaya line can show."""
    dump = out_of(["timeout", "10", "adb", "-s", serial, "logcat", "-d", "-v", "time",
                   "-s", f"{HAL_AUDIO_TAG}:*", "kaya:I"]).replace("\r", "")
    seconds = {}
    for line in dump.splitlines():
        m = re.match(r"\S+ (\d\d:\d\d:\d\d)", line)
        if not m:
            continue
        key = ("open" if "KAYA_CAPTURE_AUDIO" in line
               else "silence-padded" if "inserting" in line and "silence" in line
               else "read-failed" if "pcm_readi failed" in line else None)
        if key:
            seconds.setdefault(m.group(1), {}).setdefault(key, 0)
            seconds[m.group(1)][key] += 1
    if not seconds:
        return "audio HAL: nothing logged (no input opened)"
    failed = sum(s.get("read-failed", 0) for s in seconds.values())
    rows = "; ".join(f"{at} " + ",".join(f"{k} {n}" for k, n in s.items())
                     for at, s in sorted(seconds.items()))
    load = os.getloadavg()[0]
    cause = (f"; THE EMULATOR'S AUDIO INPUT BROKE, so the guest heard padded silence "
             f"whatever was injected (docs/traps.md, the emulator's audio input); one-minute "
             f"load {load:.1f} now" if failed
             else f"; one-minute load {load:.1f} now")
    first = min((at for at, s in seconds.items() if s.get("read-failed")), default=None)
    if first and host is not None:
        tick = host.at(first)
        cause += (f"; the host at the first failed read ({first}): {tick}" if tick else
                  f"; the host timeline holds no tick at or after {first}")
    elif first:
        cause += "; the host was not sampled for this leg"
    return f"audio HAL: {failed} failed read(s){cause}; per second: {rows}{hal_history(serial)}"


def lane_capture_state(serial):
    """The lane's capture devices as this device runs them, for a capture
    leg's log: the cameras the AVD declares and the gRPC endpoint the tone
    goes through."""
    running = avd_dir_of(serial)
    ini = pathlib.Path(running or "<no avd path>") / "config.ini"
    try:
        lines = ini.read_text(encoding="utf-8").splitlines()
    except OSError as err:
        lines = []
        running = f"{running} ({err.strerror})"
    have = dict(ln.split("=", 1) for ln in lines if "=" in ln)

    def camera(key):
        spec = have.get(key)
        path = (spec or "").removeprefix("imagefile:")
        if spec and spec.startswith("imagefile:") and not pathlib.Path(path).is_file():
            return f"{spec} (MISSING)"
        return spec
    port, token = emulator_capture.discovery(serial)
    grpc = f"gRPC 127.0.0.1:{port}" if port else f"no gRPC ({token})"
    cams = adb_out(serial, "shell", "dumpsys", "media.camera").replace("\r", "")
    facings = re.findall(r"Facing: (\w+)", cams)
    return (f"capture lane: the device runs {running}; "
            f"hw.camera.front={camera('hw.camera.front')} "
            f"hw.camera.back={camera('hw.camera.back')}; the guest lists "
            f"{len(facings)} camera(s) {facings}; {grpc}")


def answer_key(serial, package, seq, code):
    """`press`'s hand: `input keyevent` to the focused window, its exit
    written into the app's files directory for the verb to read."""
    sent = subprocess.run(["timeout", "20", "adb", "-s", serial, "shell", "input",
                           "keyevent", code],
                          stdout=subprocess.PIPE, stderr=subprocess.STDOUT, check=False, **TEXT)
    line = f"sent exit {sent.returncode} {sent.stdout.strip()!r}"
    name = f"files/kaya-host-{seq}.txt"
    got = subprocess.run(
        ["timeout", "20", "adb", "-s", serial, "exec-in",
         f"run-as {package} sh -c 'cat > {name}'"],
        input=line + "\n", stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        check=False, **TEXT)
    return f"{line}, written exit {got.returncode} {got.stdout.strip()!r}"


def answer_hold_screen(serial, package, seq, log):
    """expect_display_awake's hand: `dumpsys window`'s mHoldScreenWindow,
    the window the window manager keeps the screen on for, written into the
    app's files directory for the verb to read."""
    dump = out_of(["timeout", "20", "adb", "-s", serial, "shell", "dumpsys",
                   "window"])
    held = re.search(r"mHoldScreenWindow=(\S.*)", dump)
    line = held.group(0).strip() if held else "mHoldScreenWindow absent from dumpsys window"
    name = f"files/kaya-host-{seq}.txt"
    got = subprocess.run(
        ["timeout", "20", "adb", "-s", serial, "exec-in",
         f"run-as {package} sh -c 'cat > {name}'"],
        input=line + "\n", stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        check=False, **TEXT)
    return f"{line!r}, written exit {got.returncode} {got.stdout.strip()!r}"


def video_ink_reading(png, box, ground_x):
    """expect_video_ink's reading of a screencap: the pixel at the centre of
    the view's box (screen pixels, left top right bottom) and the ground at
    ground_x beside it, both as RRGGBB, then what the box holds; or None and
    why not. The screencap must say it is sRGB, since the verb compares in
    sRGB."""
    if not png.startswith(b"\x89PNG"):
        return None, f"the screencap is not a PNG ({len(png)} bytes)"
    if b"sRGB" not in png[:4096]:
        return None, "the screencap carries no sRGB chunk, so its colours are in no stated space"
    w, h, ch, rows = mark.decode_png(png)
    left, top, right, bottom = box
    left, top = max(left, 0), max(top, 0)
    right, bottom = min(right, w), min(bottom, h)
    if right <= left or bottom <= top:
        return None, f"the view's box {box} is outside the {w}x{h} screencap"
    cx, cy = (left + right) // 2, (top + bottom) // 2
    centre = "%02X%02X%02X" % tuple(rows[cy][cx * ch:cx * ch + 3])
    ground = ("%02X%02X%02X" % tuple(rows[cy][ground_x * ch:ground_x * ch + 3])
              if 0 <= ground_x < w else f"<x {ground_x} outside the screencap>")
    counts = {}
    for y in range(top, bottom):
        row = rows[y]
        for x in range(left, right):
            px = bytes(row[x * ch:x * ch + 3])
            counts[px] = counts.get(px, 0) + 1
    common, n = max(counts.items(), key=lambda kv: kv[1])
    area = (right - left) * (bottom - top)
    return (f"{centre} {ground} at {cx},{cy} and {ground_x},{cy} of a {w}x{h} screencap; the box "
            f"{left},{top}-{right},{bottom} is {n * 100 // area}% "
            f"{common.hex().upper()} over {len(counts)} colour(s)"), ""


def video_ink_reading_selftest():
    """The reader watched both ways on a synthesized screencap: a red box on
    a black ground reads red at its centre, and a black one reads black."""
    w, h = 40, 30
    rows = [[0, 0, 0] * w for _ in range(h)]
    for y in range(10, 20):
        for x in range(8, 24):
            rows[y][x * 3:x * 3 + 3] = [0xC8, 0x3C, 0x1E]
    png = mark._png(w, h, rows)
    tagged = png[:33] + mark._chunk(b"sRGB", b"\x00") + png[33:]
    red, _ = video_ink_reading(tagged, (8, 10, 24, 20), 30)
    black, _ = video_ink_reading(tagged, (24, 20, 40, 30), 2)
    untagged, why = video_ink_reading(png, (8, 10, 24, 20), 30)
    if not (red or "").startswith("C83C1E 000000 ") \
            or not (black or "").startswith("000000 000000 ") \
            or untagged is not None or "sRGB" not in why:
        die(f"run-emulator: SELF-TEST FAIL — the video ink reader read {red!r}, "
            f"{black!r} and {untagged!r}/{why!r} off a synthesized screencap")


video_ink_reading_selftest()


def answer_video_ink(serial, package, seq, box, ground_x, log):
    """expect_video_ink's hand: the device's own screencap, which holds what
    SurfaceFlinger composed (a SurfaceView's picture included), read at the
    view's box and written into the app's files directory for the verb."""
    got = subprocess.run(["timeout", "20", "adb", "-s", serial, "exec-out", "screencap", "-p"],
                         stdout=subprocess.PIPE, stderr=subprocess.PIPE, check=False)
    if got.returncode != 0:
        line = (f"<no reading: `adb exec-out screencap -p` exited {got.returncode}: "
                f"{got.stderr.decode('utf-8', 'replace').strip()}>")
    else:
        reading, why = video_ink_reading(got.stdout, box, ground_x)
        line = reading or f"<no reading: {why}>"
    name = f"files/kaya-host-{seq}.txt"
    wrote = subprocess.run(
        ["timeout", "20", "adb", "-s", serial, "exec-in",
         f"run-as {package} sh -c 'cat > {name}'"],
        input=line + "\n", stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        check=False, **TEXT)
    return f"{line!r}, written exit {wrote.returncode} {wrote.stdout.strip()!r}"
NOTIFY_TAP_RETRY_S = 4.0


def failed_steps_said(name, verdict, buffers):
    """The app's own failed-step sentences, first first and whole, and
    whether a verdict reached the poll: the trace tail above can be all
    one repeated diagnostic, and a leg whose later steps fail slowly runs
    past the poll with no verdict to carry the first one."""
    failed = [ln for ln in buffers.splitlines() if "KAYA_HARNESS: step-failed" in ln]
    head = (f"{name}: the verdict the poll read: {verdict.strip()!r}" if verdict.strip()
            else f"{name}: no KAYA_SELFTEST verdict reached the runner's poll")
    listed = "\n".join(failed[:8]) if failed else "  none in the full buffers"
    return f"{head}; the app logged {len(failed)} failed step(s), first first:\n{listed}"


def shade_hand_acted(told):
    """Whether a shade hand's sentence says it made its final act: the tap
    on the row, or the reply's send."""
    return told.startswith(("tapped ", "typed "))


def shade_report_line(attempt, told):
    """What one try of a shade hand tells the app: `<try>/<tries> acted|missed
    <the hand's sentence>`, one line."""
    said = " ".join(told.split())
    return (f"{attempt}/{NOTIFY_TAP_TRIES} {'acted' if shade_hand_acted(told) else 'missed'} "
            f"{said}\n")


def report_shade_hand(serial, package, seq, attempt, told):
    """Every try of a shade hand is written into the app's files directory,
    where the verb waiting on it reads it (docs/traps.md, the tap that
    outlasted its wait)."""
    got = subprocess.run(
        ["timeout", "20", "adb", "-s", serial, "exec-in",
         f"run-as {package} sh -c 'cat > files/kaya-shade-{seq}.txt'"],
        input=shade_report_line(attempt, told), stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT, check=False, **TEXT)
    return f"reported to files/kaya-shade-{seq}.txt, exit {got.returncode} {got.stdout.strip()!r}"


def shade_row_centre(dump, title):
    """The centre of the node whose text is exactly `title`, or None. The
    dump is XML, and a title is free text, so the attribute is compared
    after unescaping rather than matched inside the pattern."""
    import html
    for m in re.finditer(r'text="([^"]*)"[^>]*bounds="\[(\d+),(\d+)\]\[(\d+),(\d+)\]"',
                         dump):
        if html.unescape(m.group(1)) != title:
            continue
        x1, y1, x2, y2 = (int(v) for v in m.groups()[1:])
        return (x1 + x2) // 2, (y1 + y2) // 2
    return None


# THE SHADE'S OWN WINDOW, read before every dump (docs/traps.md, the shade
# an expand reopens without focus).
SHADE_GONE_S = 6.0
SHADE_OPEN_S = 2.5
SHADE_SETTLE_S = 1.0
SHADE_STALL_S = 1.2
SHADE_OPEN_ROUNDS = 3


def shade_state(text):
    """`dumpsys window NotificationShade` read as "gone", "open" (visible
    and focusable, so uiautomator's active window), "unfocusable" (visible
    and NOT_FOCUSABLE) or "unreadable"."""
    head = re.search(r"Window\{\S+ u\d+ NotificationShade\}", text)
    visible = re.search(r"\bisVisible=(true|false)\b", text)
    flags = re.search(r"^\s*fl=(.*)$", text, re.M)
    if not (head and visible and flags):
        return "unreadable"
    if visible.group(1) == "false":
        return "gone"
    return "unfocusable" if "NOT_FOCUSABLE" in flags.group(1).split() else "open"


SHADE_READINGS = {
    "gone": ("  Window #0 Window{ff0fb87 u0 NotificationShade}:\n"
             "      fl=NOT_FOCUSABLE TOUCHABLE_WHEN_WAKING WATCH_OUTSIDE_TOUCH SPLIT_TOUCH\n"
             "    mViewVisibility=0x4 mHaveFrame=true mObscured=false\n"
             "    isVisible=false\n"),
    "open": ("  Window #0 Window{ff0fb87 u0 NotificationShade}:\n"
             "      fl=TOUCHABLE_WHEN_WAKING ALT_FOCUSABLE_IM WATCH_OUTSIDE_TOUCH SPLIT_TOUCH\n"
             "    mViewVisibility=0x0 mHaveFrame=true mObscured=false\n"
             "    isVisible=true\n"),
    "unfocusable": ("  Window #0 Window{ff0fb87 u0 NotificationShade}:\n"
                    "      fl=NOT_FOCUSABLE TOUCHABLE_WHEN_WAKING WATCH_OUTSIDE_TOUCH\n"
                    "    mViewVisibility=0x0 mHaveFrame=true mObscured=false\n"
                    "    isVisible=true\n"),
    "unreadable": "",
}


def shade_state_selftest():
    misread = {want: shade_state(text) for want, text in SHADE_READINGS.items()
               if shade_state(text) != want}
    if misread:
        die(f"run-emulator: SELF-TEST FAIL — shade_state misread {misread} "
            f"(wanted the keys of SHADE_READINGS)")


shade_state_selftest()


def wait_shade(serial, want, budget):
    """Poll the shade's window until its state is `want` or `budget`
    seconds pass: the last state, the time taken and every distinct
    state seen, in order."""
    began, seen = time.monotonic(), []
    while True:
        state = shade_state(out_of(["timeout", "10", "adb", "-s", serial, "shell",
                                    "dumpsys", "window", "NotificationShade"]))
        if not seen or seen[-1] != state:
            seen.append(state)
        spent = time.monotonic() - began
        if state == want or spent >= budget:
            return state, int(spent * 1000), seen
        time.sleep(0.1)


def open_shade(serial, log):
    """THE ONE DOOR TO SYSTEMUI'S SHADE: expand and wait for the window to
    be open AND focusable, since `uiautomator dump` reads the focused
    window; a shade that stays unfocusable is collapsed until its window
    is gone and expanded again. A heads-up banner is the same window,
    visible and unfocusable, and expands in place. Returns (opened, what
    each round read)."""
    rounds, state, before = [], "unreadable", "gone"
    for attempt in range(1, SHADE_OPEN_ROUNDS + 1):
        if attempt == 1:
            before, ms, seen = wait_shade(serial, "gone", SHADE_SETTLE_S)
            if seen != ["gone"]:
                rounds.append(f"round 1 settling: {'->'.join(seen)} in {ms}ms")
        else:
            adb(serial, "shell", "cmd", "statusbar", "collapse", stdout=log, stderr=log)
            before, ms, seen = wait_shade(serial, "gone", SHADE_GONE_S)
            rounds.append(f"round {attempt} collapsed: {'->'.join(seen)} in {ms}ms")
        expanded = run(["adb", "-s", serial, "shell", "cmd", "statusbar",
                        "expand-notifications"], stdout=log, stderr=log)
        if expanded.returncode != 0:
            rounds.append(f"round {attempt}: expand-notifications exited {expanded.returncode}")
            continue
        state, ms, seen = wait_shade(serial, "open",
                                     SHADE_OPEN_S if before == "gone" else SHADE_STALL_S)
        rounds.append(f"round {attempt} expanded: {'->'.join(seen)} in {ms}ms")
        if state == "open":
            break
    said = "; ".join(rounds)
    print(f"run-emulator: the shade on {serial}: {said}", file=log)
    return state == "open", said


def tap_notification(serial, title, log):
    """THE `notification_activate` VERB'S ONE HAND (docs/tasks-s3-plan.md
    N5): open the shade, find the row by its title, tap it, collapse.
    An app may not open SystemUI's shade or read its window, so this is
    the drag verb's shape one feature over — the app prints what it
    wants and the host drives the device.

    Returns the clause the injection line prints. The shade is collapsed
    on every path: left open it covers the next leg's first frame."""
    try:
        opened, said = open_shade(serial, log)
        if not opened:
            return f"the shade never opened with focus ({said})"
        for attempt in range(1, 5):
            time.sleep(0.3)
            # The dump lands on the device and is read back: `uiautomator
            # dump /dev/tty` interleaves with the tool's own chatter.
            run(["adb", "-s", serial, "shell", "uiautomator", "dump",
                 "/sdcard/kaya-shade.xml"], stdout=log, stderr=log)
            dump = adb_out(serial, "shell", "cat",
                           "/sdcard/kaya-shade.xml").replace("\r", "")
            if 'package="com.android.systemui"' not in dump:
                packages = sorted(set(re.findall(r'package="([^"]+)"', dump)))
                state, _, _ = wait_shade(serial, "open", 0)
                print(f"run-emulator: the shade dump {attempt} on {serial} read {packages} "
                      f"with the shade's window {state}; opening it again", file=log)
                opened, said = open_shade(serial, log)
                if not opened:
                    return f"the shade never opened with focus again ({said})"
                continue
            centre = shade_row_centre(dump, title)
            # A collapsed group (shade_group) is opened first; the row is then
            # tapped across its middle, where the title's own text node did not
            # activate (measured 2026-09-27).
            badge = shade_group(shade_nodes(dump), title)
            if centre is not None and badge is not None:
                bx = (badge[0] + badge[2]) // 2
                by = (badge[1] + badge[3]) // 2
                adb(serial, "shell", "input", "tap", str(bx), str(by), stdout=log, stderr=log)
                print(f"run-emulator: {title!r} sits in a collapsed group; expanded it at "
                      f"{bx},{by}", file=log)
                time.sleep(0.6)
                continue
            if centre is not None:
                width = max((n[3][2] for n in shade_nodes(dump)), default=centre[0] * 2)
                x, y = width // 2, centre[1] + 8
                adb(serial, "shell", "input", "tap", str(x), str(y), stdout=log, stderr=log)
                return (f"tapped {title!r}'s row at {x},{y} "
                        f"on dump {attempt}")
            texts = sorted({m for m in re.findall(r'text="([^"]+)"', dump)})
            print(f"run-emulator: the shade dump {attempt} on {serial} "
                  f"carries no row {title!r}; it reads {texts}", file=log)
        return f"no row reading {title!r} in four shade dumps"
    finally:
        adb(serial, "shell", "cmd", "statusbar", "collapse", stdout=log,
            stderr=log)


def shade_nodes(dump):
    """Every node's (text, content-desc, resource-id, bounds) out of a
    uiautomator dump, attributes unescaped."""
    import html
    nodes = []
    for m in re.finditer(r"<node ([^>]*?)/?>", dump):
        attrs = dict(re.findall(r'(\w[\w-]*)="([^"]*)"', m.group(1)))
        box = re.match(r"\[(\d+),(\d+)\]\[(\d+),(\d+)\]", attrs.get("bounds", ""))
        if not box:
            continue
        nodes.append((html.unescape(attrs.get("text", "")),
                      html.unescape(attrs.get("content-desc", "")),
                      attrs.get("resource-id", ""),
                      tuple(int(v) for v in box.groups())))
    return nodes


def shade_contains(outer, inner):
    return (outer[0] <= inner[0] and outer[1] <= inner[1]
            and inner[2] <= outer[2] and inner[3] <= outer[3])


def shade_rows(nodes, title):
    """The notification rows holding the node whose text is `title`,
    innermost first; empty when no node reads `title`."""
    node = next((n for n in nodes if n[0] == title), None)
    if node is None:
        return []
    rows = [n[3] for n in nodes if n[2].endswith("expandableNotificationRow")
            and shade_contains(n[3], node[3])]
    return sorted(rows, key=lambda b: (b[2] - b[0]) * (b[3] - b[1]))


def shade_group(nodes, title):
    """The count badge of the COLLAPSED GROUP holding `title`'s row, or
    None: two of an app's notifications are bundled under its name, the
    titles are summary lines carrying no actions, and the badge opens the
    bundle (docs/traps.md, the reply under a collapsed group)."""
    for row in shade_rows(nodes, title):
        badge = next((n[3] for n in nodes if n[2].endswith("expand_button_number")
                      and n[0] and shade_contains(row, n[3])), None)
        if badge is not None:
            return badge
    return None


def reply_move(nodes, title):
    """What the reply hand does next with one dump: ("absent", None),
    ("group", badge), ("reply", action), ("unfold", the row's own chevron)
    or ("stuck", None). Only the row's OWN notification is searched, since
    the nearest chevron below a summary line is the next app's."""
    rows = shade_rows(nodes, title)
    if not rows:
        return "absent", None
    badge = shade_group(nodes, title)
    if badge is not None:
        return "group", badge
    inside = [n for n in nodes if shade_contains(rows[0], n[3])]
    button = next((n[3] for n in inside if "reply" in (n[0].lower(), n[1].lower())), None)
    if button is not None:
        return "reply", button
    chevron = next((n[3] for n in inside if n[2].endswith("expand_button")), None)
    return ("unfold", chevron) if chevron is not None else ("stuck", None)


# Three uiautomator dumps of the chat leg's shade, cut to the nodes the
# shade hands read (emulator-5560, 2026-10-17): Sam and Alex bundled and
# collapsed, the bundle opened with Alex folded, and Alex unfolded.
SHADE_DUMPS = {
    'collapsed': [
        ('', '', 'expandableNotificationRow', (16, 216, 344, 326)),
        ('Aurora Notes', '', 'app_name_text', (68, 235, 140, 252)),
        ('', 'Expand', 'expand_button', (273, 216, 344, 272)),
        ('2', '', 'expand_button_number', (289, 232, 304, 256)),
        ('', '', 'expandableNotificationRow', (16, 264, 344, 283)),
        ('Alex', '', 'notification_title', (68, 264, 98, 283)),
        ('', '', 'expandableNotificationRow', (16, 291, 344, 310)),
        ('Sam', '', 'notification_title', (68, 291, 100, 310)),
        ('', '', 'expandableNotificationRow', (16, 328, 344, 411)),
        ('Set a screen lock', '', 'title', (68, 348, 172, 367)),
        ('', 'Expand', 'expand_button', (288, 328, 344, 411)),
        ('', '', 'expandableNotificationRow', (16, 479, 344, 562)),
        ('Serial console enabled', '', 'title', (68, 499, 205, 518)),
        ('', 'Expand', 'expand_button', (288, 479, 344, 562)),
    ],
    'group_open': [
        ('', '', 'expandableNotificationRow', (16, 216, 344, 438)),
        ('Aurora Notes', '', 'app_name_text', (68, 235, 140, 252)),
        ('', 'Collapse', 'expand_button', (288, 216, 344, 272)),
        ('', '', 'expandableNotificationRow', (16, 272, 344, 355)),
        ('Alex', '', 'title', (68, 292, 94, 311)),
        ('', 'Expand', 'expand_button', (288, 272, 344, 355)),
        ('', '', 'expandableNotificationRow', (16, 355, 344, 438)),
        ('Sam', '', 'title', (68, 375, 96, 394)),
        ('', 'Expand', 'expand_button', (288, 355, 344, 438)),
        ('', '', 'expandableNotificationRow', (16, 440, 344, 523)),
        ('Set a screen lock', '', 'title', (68, 460, 172, 479)),
        ('', 'Expand', 'expand_button', (288, 440, 344, 523)),
        ('', '', 'expandableNotificationRow', (16, 591, 344, 674)),
        ('', 'Expand', 'expand_button', (288, 591, 344, 674)),
    ],
    'unfolded': [
        ('', '', 'expandableNotificationRow', (16, 216, 344, 513)),
        ('Aurora Notes', '', 'app_name_text', (68, 235, 140, 252)),
        ('', 'Collapse', 'expand_button', (288, 216, 344, 272)),
        ('', '', 'expandableNotificationRow', (16, 272, 344, 430)),
        ('', 'Collapse', 'expand_button', (288, 272, 344, 328)),
        ('Alex', '', 'title', (68, 322, 328, 344)),
        ('Reply', 'Reply', 'action0', (56, 376, 114, 424)),
        ('', '', 'expandableNotificationRow', (16, 430, 344, 513)),
        ('Sam', '', 'title', (68, 450, 96, 469)),
        ('', 'Expand', 'expand_button', (288, 430, 344, 513)),
        ('', '', 'expandableNotificationRow', (16, 515, 344, 598)),
        ('Set a screen lock', '', 'title', (68, 535, 172, 554)),
        ('', 'Expand', 'expand_button', (288, 515, 344, 598)),
    ],
}

REPLY_MOVES = {
    ("collapsed", "Alex"): ("group", (289, 232, 304, 256)),
    ("collapsed", "Sam"): ("group", (289, 232, 304, 256)),
    ("group_open", "Alex"): ("unfold", (288, 272, 344, 355)),
    ("group_open", "Sam"): ("unfold", (288, 355, 344, 438)),
    ("unfolded", "Alex"): ("reply", (56, 376, 114, 424)),
    ("unfolded", "Maya"): ("absent", None),
}


def reply_move_selftest():
    wrong = {key: reply_move(SHADE_DUMPS[key[0]], key[1]) for key, want in REPLY_MOVES.items()
             if reply_move(SHADE_DUMPS[key[0]], key[1]) != want}
    if wrong:
        die(f"run-emulator: SELF-TEST FAIL — reply_move misread the measured shade dumps "
            f"{wrong} (wanted REPLY_MOVES)")


reply_move_selftest()


SHADE_SHAPES = {"expandableNotificationRow", "notification_children_container", "actions",
                "remote_input_text", "remote_input_send"}


def shade_reading(nodes):
    """Every node that names something, top to bottom, as
    `'text'[resource-id]@top`: what a shade hand saw when it gave up."""
    said = []
    for text, desc, rid, box in sorted(nodes, key=lambda n: (n[3][1], n[3][0])):
        tail = rid.rsplit("/", 1)[-1]
        if text or desc or tail in SHADE_SHAPES:
            said.append(f"{text or desc!r}" + (f"[{tail}]" if tail else "") + f"@{box[1]}")
    return ", ".join(said)


def reply_notification(serial, title, text, log):
    """THE `notification_reply` VERB'S HAND (docs/notification-reply-plan.md
    §4), tap_notification's shape one action over: expand the shade, find
    the row by its title, open its Reply action (expanding the row first
    when its actions are folded away), type the text into SystemUI's own
    field and send it. The shade is collapsed on every path."""
    import shlex

    def dump():
        run(["adb", "-s", serial, "shell", "uiautomator", "dump",
             "/sdcard/kaya-shade.xml"], stdout=log, stderr=log)
        return shade_nodes(adb_out(serial, "shell", "cat",
                                   "/sdcard/kaya-shade.xml").replace("\r", ""))

    def tap(box):
        x, y = (box[0] + box[2]) // 2, (box[1] + box[3]) // 2
        adb(serial, "shell", "input", "tap", str(x), str(y), stdout=log, stderr=log)

    began = time.monotonic()

    def since():
        return int((time.monotonic() - began) * 1000)

    try:
        opened, said = open_shade(serial, log)
        if not opened:
            return f"the shade never opened with focus ({said})"
        unfolded, saw = False, []
        for attempt in range(1, 5):
            time.sleep(0.6)
            nodes = dump()
            move, box = reply_move(nodes, title)
            saw.append(move)
            if move == "stuck":
                return (f"the row {title!r} shows no Reply action and no expand button "
                        f"of its own; the shade reads {shade_reading(nodes)}")
            if move in ("absent", "group", "unfold"):
                did = {"absent": "nothing to tap",
                       "group": f"its group is collapsed; opened it at the badge {box}",
                       "unfold": ("already unfolded" if unfolded
                                  else f"unfolded its own row at {box}")}[move]
                if move == "group":
                    tap(box)
                    unfolded = False
                elif move == "unfold" and not unfolded:
                    tap(box)
                    unfolded = True
                print(f"run-emulator: the shade dump {attempt} on {serial} at +{since()}ms "
                      f"shows no Reply action under {title!r} ({move}); {did}; it reads "
                      f"{shade_reading(nodes)}", file=log)
                continue
            tap(box)
            time.sleep(0.8)
            nodes = dump()
            if not any(n[2].endswith("remote_input_text") for n in nodes):
                ids = sorted({n[2] for n in nodes if n[2]})
                return (f"tapping the Reply action under {title!r} opened no reply "
                        f"field; the shade's ids read {ids}")
            # The send button is drawn with the field, disabled until text
            # arrives, at the box it keeps (measured 2026-10-17).
            send = next((n for n in nodes if n[2].endswith("remote_input_send")), None)
            typed = text.replace("%", "%%").replace(" ", "%s")
            adb(serial, "shell", "input", "text", shlex.quote(typed), stdout=log, stderr=log)
            time.sleep(0.4)
            if send is None:
                adb(serial, "shell", "input", "keyevent", "ENTER", stdout=log, stderr=log)
                return (f"typed {text!r} under {title!r} and sent it with Enter (no send "
                        f"button) at +{since()}ms")
            tap(send[3])
            return f"typed {text!r} under {title!r} and pressed its send button at +{since()}ms"
        return f"no Reply action under {title!r} in four shade dumps (each read: {', '.join(saw)})"
    finally:
        adb(serial, "shell", "cmd", "statusbar", "collapse", stdout=log, stderr=log)


# ------------------------------------------------------- the second act
# THE APP'S OWN STATE HOME (docs/tasks-s9-plan.md R6): `<files>/act2/<id>`
# under the app's private data, with `<id>` the DECLARED reverse-DNS id
# and not the lane's package. run-as is the door — the same one the verb
# trace comes back through, and the debug APKs are debuggable.
def act2_rel(name):
    """`files/act2/<id>` for the leg's app: the declaration its guest
    reads (music's own, every other guest MANIFEST's)."""
    scene = name.rsplit("-", 1)[0]
    stem = lane.PYTHON_GUESTS.get(scene, scene) if name.endswith("-python") else scene
    return f"files/act2/{app_identity.load(ROOT, app_identity.manifest_for(stem)).id}"
# How long act one's process has to be GONE after its verdict (its own
# exit grace is 3s), and how long the relaunched process has to answer.
ACT2_GONE_S = 20.0
ACT2_VERDICT_S = 120.0
# THE RESUME DOOR (docs/restoration-plan.md SR15): act one parks, HOME
# backgrounds it, its ON_STOP save point prints this line, and the task's
# saved state is written after onStop, so the door settles before the kill.
BACKGROUND_SAVED = "KAYA_SESSION: background save point"
RESUME_SAVE_S = 20.0
RESUME_SETTLE_S = 2.0
RESUME_KILL_S = 5.0


def resume_door(serial, name, package, component, log):
    """Background the parked act one, wait for its save point, end the
    process the way the system ends a cached app (`am kill`, which keeps
    the task and its saved state), and start the component again, which
    brings the task back and re-creates the activity from that state.
    True when the start was made; every step that does not arrive says so."""
    adb(serial, "shell", "input", "keyevent", "KEYCODE_HOME", stdout=log, stderr=log)
    started = time.monotonic()
    saved = False
    while time.monotonic() - started < RESUME_SAVE_S:
        if BACKGROUND_SAVED in kaya_logcat(serial):
            saved = True
            break
        time.sleep(0.25)
    if not saved:
        print(f"{name}: HOME was pressed and the app printed no {BACKGROUND_SAVED!r} "
              f"within {RESUME_SAVE_S:.0f}s, so its activity never stopped; the "
              f"door was not pushed", file=log)
        return False
    print(f"{name}: backgrounded by HOME; the save point printed "
          f"{time.monotonic() - started:.1f}s later; settling {RESUME_SETTLE_S}s "
          f"for the saved state", file=log)
    time.sleep(RESUME_SETTLE_S)
    adb(serial, "shell", "am", "kill", package, stdout=log, stderr=log)
    ended = "`am kill`"
    deadline = time.monotonic() + RESUME_KILL_S
    pid = app_pid(serial, package)
    while pid and time.monotonic() < deadline:
        time.sleep(0.5)
        pid = app_pid(serial, package)
    if pid:
        # The low-memory killer's own shape: SIGKILL to a stopped app.
        adj = adb_out(serial, "shell", "cat", f"/proc/{pid.split()[0]}/oom_score_adj").strip()
        print(f"{name}: `am kill` left pid {pid} alive {RESUME_KILL_S:.0f}s later "
              f"(oom_score_adj {adj or 'unreadable'}; am kill ends only a process "
              f"at or past the service level); sending it SIGKILL as the "
              f"low-memory killer does", file=log)
        run_as(serial, package, "kill", "-9", pid.split()[0])
        ended = "SIGKILL"
        deadline = time.monotonic() + ACT2_GONE_S
        pid = app_pid(serial, package)
        while pid and time.monotonic() < deadline:
            time.sleep(0.5)
            pid = app_pid(serial, package)
    if pid:
        print(f"{name}: pid {pid} survived `am kill` and SIGKILL; the door was "
              f"not pushed", file=log)
        return False
    started = adb(serial, "shell", "am", "start", "-W", "-n", component,
                  stdout=subprocess.DEVNULL, stderr=log).returncode
    print(f"{name}: act one's process ended by {ended} with its task kept; "
          f"door resume -> am start exit {started}", file=log)
    return started == 0


def run_as(serial, package, *args):
    """One command inside the app's private data directory, and what it
    printed. THE EXIT CODE SAYS LITTLE: `adb exec-out run-as … cat` on a
    missing file exits 0 with cat's own "No such file or directory" on
    the stream (measured 2026-09-08), so every caller here reads the
    CONTENT and the code rides along for the record."""
    got = subprocess.run(["adb", "-s", serial, "exec-out", "run-as",
                          package, *args], stdout=subprocess.PIPE,
                         stderr=subprocess.DEVNULL, check=False, **TEXT)
    return got.stdout, got.returncode


def app_pid(serial, package):
    return adb_out(serial, "shell", "pidof", package).strip()


LEG_APP_GONE_S = 3.0
PROC_START = re.compile(r"(\d\d-\d\d \S+) .*am_proc_start: \[\d+,(\d+),\d+,([^,]+),([^,]+),(.*)\]")


def proc_start_record(serial, pid):
    """The events buffer's own account of why `pid` was started: its
    reason and component, or None when the buffer holds no start for it."""
    events = adb_out(serial, "logcat", "-d", "-b", "events", "-s", "am_proc_start")
    for line in reversed(events.splitlines()):
        m = PROC_START.search(line)
        if m and m.group(2) == pid.split()[0]:
            return f"started {m.group(1)} for {m.group(4)} {m.group(5)}"
    return None


def leg_app_stopped(serial, name, package, log):
    """docs/traps.md, the media service the platform restarted: the leg's
    app is force-stopped at the leg's end and shown gone, so nothing it
    left behind runs on under the pool's next legs."""
    left = app_pid(serial, package)
    record = proc_start_record(serial, left) if left else None
    adb(serial, "shell", "am", "force-stop", package, stdout=log, stderr=log)
    t0 = time.monotonic()
    pid = app_pid(serial, package)
    while pid and time.monotonic() - t0 < LEG_APP_GONE_S:
        time.sleep(0.2)
        pid = app_pid(serial, package)
    unknown = "the events buffer holds no start for that pid"
    if not pid and left and (record is None or "activity " not in record):
        print(f"{name}: {package} was running at the leg's end as pid {left} "
              f"({record or unknown}); the closing force-stop ended it",
              file=log)
    if pid:
        print(f"{name}: {package} still runs as pid {pid} "
              f"{LEG_APP_GONE_S:.0f}s after the leg's closing force-stop "
              f"({proc_start_record(serial, pid) or unknown})", file=log)
        return False
    return True


def act_two_recorder(name):
    """The recorder's two extras and nothing the app reads: a door's start
    without them left a red act two with no trace and only the home screen
    for its picture (tools/check-flightrec.py's android door clause)."""
    return ["--es", "KAYA_VERB_TRACE", f"verb-trace-{name}.txt",
            "--es", "KAYA_FAIL_SHOT", f"fail-shot-{name}.png"]


def act_two(serial, name, package, component, dump, log):
    """THE PLATFORM'S OWN DOOR (docs/tasks-s9-plan.md R6, R7;
    docs/tasks-s4-plan.md P5). Act one has published its verdict and left,
    so the door this opens starts a COLD process — the tap a user makes on
    a reminder for an app that is no longer running, or the app started
    again the way a user starts it — and the marker act one wrote is what
    tells that process which scene it is finishing. Returns act two's
    verdict line, or "" with the reason printed."""
    tap = re.search(r"KAYA_RELAUNCH: door notify_tap notification=(\d+) "
                    r"title=(.*)", dump)
    plain = "KAYA_RELAUNCH: door launch" in dump
    link = re.search(r"KAYA_RELAUNCH: door link url=(\S+)", dump)
    resume = "KAYA_RELAUNCH: door resume" in dump
    # THE USER'S DISMISSAL (docs/restoration-plan.md SR15): act one leaves
    # with its task removed, and the plain door's force-stop and start below
    # hand the next activity a null saved state.
    plain = plain or "KAYA_RELAUNCH: door fresh" in dump
    if tap is None and not plain and link is None and not resume:
        print(f"{name}: act one published ACT 1 OK and named no door — "
              f"its log carries no KAYA_RELAUNCH line, so there is nothing "
              f"to open", file=log)
        return ""
    nid, title = (tap.group(1), tap.group(2).rstrip("\r")) if tap else ("", "")
    if resume:
        if not resume_door(serial, name, package, component, log):
            return ""
        return act_two_verdict(serial, name, package, log)
    # THE PROCESS MUST BE GONE FIRST: a tap into a live app is an
    # onNewIntent, which is S3's warm activation and not S9's. AND
    # `am force-stop` IS NOT THE FALLBACK ON THE TAP DOOR — it takes the
    # app's own notifications out of the shade with it, so the door would
    # go with the process; a process still standing here is act one's
    # clean exit failing, and is reported as that. The PLAIN door has no
    # notification to lose and still reports it, because a live process
    # there means the same defect.
    deadline = time.monotonic() + ACT2_GONE_S
    pid = app_pid(serial, package)
    while pid and time.monotonic() < deadline:
        time.sleep(0.5)
        pid = app_pid(serial, package)
    if pid:
        print(f"{name}: act one's process {pid} was still alive "
              f"{ACT2_GONE_S:.0f}s after its verdict, so the door would "
              f"reach the LIVE app; force-stop is not the fallback here "
              f"because it cancels the app's notifications and the tap "
              f"door with them", file=log)
        return ""
    if plain or link:
        # THE PLAIN DOOR (docs/tasks-s4-plan.md P5): the same package
        # started with NO extras and nothing pending, which is what a
        # user's tap on the launcher icon is. THE LINK DOOR
        # (docs/app-links-plan.md L5) is the same act boundary with the
        # URL in place of the component — what `am start -a VIEW -d`
        # does, which is what a tap on a link does. Neither carries an
        # extra the app reads (only the recorder's), so both second acts
        # read their scene off the marker.
        # force-stop after the wait above — the process is already gone,
        # and this drops the task record so the start below cannot bring
        # a stale task forward with the previous leg's intent extras on
        # it; on the link door that matters more, since `singleTask`
        # exists to reuse a task.
        if link:
            url = link.group(1).rstrip("\r")
            # `-p` NARROWS THE IMPLICIT INTENT TO THIS PACKAGE, and it
            # has to: the scheme is the app's DECLARED ID, every host
            # APK on this emulator claims it, and a bare `am start -a
            # VIEW -d` then starts ResolverActivity — the chooser, with
            # act two never launched (measured 2026-09-09,
            # docs/traps.md). The filter is still what resolves it.
            start = ["am", "start", "-W", "-a",
                     "android.intent.action.VIEW", "-d", f"'{url}'",
                     "-p", package, *act_two_recorder(name)]
            told = f"link {url}"
        else:
            start = ["am", "start", "-W", "-n", component, *act_two_recorder(name)]
            told = f"plain launch of {component}"
        print(f"{name}: act one's process is gone; the door is a {told}",
              file=log)
        adb(serial, "shell", "am", "force-stop", package, stdout=log,
            stderr=log)
        started = adb(serial, "shell", *start,
                      stdout=subprocess.DEVNULL, stderr=log).returncode
        print(f"{name}: door {'link' if link else 'launch'} -> am start "
              f"exit {started}", file=log)
        if started != 0:
            return ""
    else:
        print(f"{name}: act one's process is gone; the door is notification "
              f"{nid} {title!r}", file=log)
        told = tap_notification(serial, title, log)
        print(f"{name}: door notify_tap -> {told}", file=log)
        if not shade_hand_acted(told):
            # NOTHING WAS TAPPED, so nothing will arrive: the poll below
            # would spend its whole budget proving what this sentence
            # already says.
            return ""
    return act_two_verdict(serial, name, package, log)


def act_two_verdict(serial, name, package, log):
    """Act two's verdict out of the file beside its marker, or "" with what
    was measured."""
    deadline = time.monotonic() + ACT2_VERDICT_S
    while time.monotonic() < deadline:
        # THE ANSWER IS A VERDICT LINE, never merely output: `adb
        # exec-out run-as … cat` exits 0 and puts cat's own "No such
        # file or directory" on the stream, so a poll that took any
        # non-empty text read the MISS as the answer (measured
        # 2026-09-08, and it is what the first hand run reported).
        text, _rc = run_as(serial, package, "cat",
                           f"{act2_rel(name)}/act2.verdict")
        for line in text.replace("\r", "").splitlines():
            if line.startswith("KAYA_SELFTEST:"):
                return line.strip()
        time.sleep(0.5)
    # WHAT WAS MEASURED, since the causes look alike from outside: an
    # untouched marker means no relaunched process ever read it, a
    # consumed one means the second act started and did not finish. The
    # DIRECTORY IS LISTED rather than the marker cat'd — a cat exits 0
    # either way (see run_as), so a code-keyed sentence here would say
    # the same thing for both causes.
    listing, _rc = run_as(serial, package, "ls", act2_rel(name))
    held = listing.replace("\r", "").split()
    seen = ("the marker is still on disk, so nothing consumed it"
            if "marker" in held else
            "the marker is gone, so a process did read it")
    print(f"{name}: no act2.verdict in {ACT2_VERDICT_S:.0f}s — {seen} "
          f"(the directory holds {held or 'nothing'}); pid now "
          f"{app_pid(serial, package) or 'none'}", file=log)
    for line in re.findall(r"^.*(?:KAYA_ACT2|KAYA_NOTIFICATION_ACTIVATED"
                           r"|KAYA_SELFTEST).*$", kaya_logcat(serial),
                           re.M):
        print(f"{name}: {line}", file=log)
    return ""


def inject_drag(serial, aim, ms, started_before, log):
    """One gesture, GATED ON THE APP'S OWN START (docs/deferred.md's
    android drag WATCH): press, hold until KAYA_DRAG_STARTED says the
    platform drag session exists, then walk the moves over the ms the
    host's load bought and release. No move can precede the session, which
    is the shape twenty-four sightings recorded — STARTED, then `ended
    op=0 entered=0` with no DRAG_LOCATION ever reaching the app.

    Returns the clause the injection line prints. The pointer is released
    on every path, including a failure, and DRAG_POINTER_DOWN carries it
    to the teardown for the paths a `finally` cannot reach."""
    x1, y1, x2, y2 = (int(v) for v in aim)
    # A pointer left down refuses the next DOWN on this device ("Invalid
    # DOWN event - pointers already down") and the pool stays warm across
    # runs, so a release comes FIRST too — with nothing down it is one
    # logged line and no event.
    motionevent(serial, "UP", x1, y1, log)
    if motionevent(serial, "DOWN", x1, y1, log) != 0:
        return "the DOWN was refused by adb"
    DRAG_POINTER_DOWN[serial] = (x1, y1)
    try:
        pressed = time.monotonic()
        held = None
        while time.monotonic() - pressed < DRAG_HOLD_MS / 1000.0:
            if kaya_starts(kaya_logcat(serial)) > started_before:
                held = int((time.monotonic() - pressed) * 1000)
                break
            time.sleep(0.15)
        if held is None:
            return (f"NO START while the press was held {DRAG_HOLD_MS}ms — "
                    f"released without moving")
        moves, gap = drag_moves(ms)
        walked = 0
        for i in range(1, moves + 1):
            time.sleep(gap)
            x, y = x1 + (x2 - x1) * i / moves, y1 + (y2 - y1) * i / moves
            if motionevent(serial, "MOVE", x, y, log) != 0:
                break
            DRAG_POINTER_DOWN[serial] = (int(x), int(y))
            walked += 1
        return (f"started after {held}ms, {walked} of {moves} moves "
                f"{int(gap * 1000)}ms apart")
    finally:
        x, y = DRAG_POINTER_DOWN.pop(serial, (x1, y1))
        motionevent(serial, "UP", x, y, log)


def kaya_write_compose_marker():
    gen_dir = ROOT / "android/kaya/generated/dev/kaya"
    gen_dir.mkdir(parents=True, exist_ok=True)
    compose_id = out_of([str(ROOT / "tools/build-id.py"),
                         "compose"]).strip()
    (gen_dir / "KayaBuildId.java").write_text(
        "// Generated by tools/android/run-emulator.py. Do not edit, "
        "do not commit.\n"
        "package dev.kaya;\n\n"
        "public final class KayaBuildId {\n"
        f'    public static final String MARKER = '
        f'"kaya-build-id:{compose_id}";\n\n'
        "    private KayaBuildId() {}\n"
        "}\n", encoding="utf-8")


def apk_icon_verify(apk):
    """The bytes INSIDE the apk gradle just wrote against the bytes the
    ARM produced (tools/lib/packaging/android.py `apk_entries`, which is
    also what wrote them). HERE AND NOT IN A GATE, so the wall is on the
    path nobody can avoid (invariant 3). android/build.gradle.kts pins
    isCrunchPngs = false so aapt cannot re-encode behind this.

    EVERY DENSITY, not the unqualified entry alone (docs/packaging-plan.md
    P6): the launcher draws the density that matches the device, so a
    rendered set that half arrived would be invisible to a check that read
    only the fallback."""
    want = packaging_android.apk_entries(ROOT)
    for entry, data in sorted(want.items()):
        if run(["unzip", "-l", str(apk), entry],
               stdout=subprocess.DEVNULL,
               stderr=subprocess.DEVNULL).returncode != 0:
            print(f"run-emulator: {apk} carries no {entry} — the app",
                  file=sys.stderr)
            print("  identity's picture never reached the package, so its "
                  "launcher icon", file=sys.stderr)
            print("  is whatever Android draws for an app that declares "
                  "none", file=sys.stderr)
            print(f"  (android/build.gradle.kts packages what "
                  f"{IDENTITY_RES} holds; {ICON_REL} is the source)",
                  file=sys.stderr)
            return False
        declared = hashlib.sha256(data).hexdigest()
        packaged = hashlib.sha256(subprocess.run(
            ["unzip", "-p", str(apk), entry],
            stdout=subprocess.PIPE, check=False).stdout).hexdigest()
        if declared != packaged:
            print(f"run-emulator: the mark inside {apk} is not the one "
                  f"the arm rendered.", file=sys.stderr)
            print(f"  rendered from {ICON_REL}: {declared}",
                  file=sys.stderr)
            print(f"  packaged ({entry}): {packaged}", file=sys.stderr)
            print("  One picture is the picture on all five platforms "
                  "(ruling 1); two", file=sys.stderr)
            print("  readers that disagree is the failure ruling 4 exists "
                  "to prevent.", file=sys.stderr)
            return False
    print(f"identity: {len(want)} launcher mipmaps inside "
          f"{apk.name}, every one the arm's own bytes")
    return True


def build_tool(name, why):
    """A build-tools binary, or None with the reason printed.

    The version is READ from the module that pins it, in minsdk_of's
    shape: retyping it here would go stale the day the nix SDK moves and
    the caller would then blame what it was reading."""
    pin = ROOT / "android/kaya/build.gradle.kts"
    m = re.search(r'buildToolsVersion\s*=\s*"([^"]+)"',
                  pin.read_text(encoding="utf-8"))
    if m is None:
        print(f"run-emulator: {pin} pins no buildToolsVersion, so {name} "
              f"cannot be resolved", file=sys.stderr)
        print(f"  and {why} cannot be read back", file=sys.stderr)
        return None
    tool = pathlib.Path(os.environ.get("ANDROID_HOME", "")) \
        / "build-tools" / m.group(1) / name
    if not tool.is_file():
        print(f"run-emulator: {tool} is not there, so {why}",
              file=sys.stderr)
        print("  cannot be read back — it lives in the compiled package "
              "and in no file of the tree", file=sys.stderr)
        return None
    return tool


def apk_launch_verify(apk):
    """THE LAUNCH SLOT'S TWO HALVES INSIDE THE APK gradle just wrote,
    against guests/assets/identity.toml (docs/tasks-s2-plan.md T4) —
    beside apk_icon_verify, on the same path nobody can avoid. The
    picture is a FILE entry and is hashed; the colour is a value in the
    resource table and is read back with aapt2, which is the only route
    to it — nothing in the APK's file listing carries it."""
    entry = "res/drawable/kaya_launch_mark.png"
    if run(["unzip", "-l", str(apk), entry],
           stdout=subprocess.DEVNULL,
           stderr=subprocess.DEVNULL).returncode != 0:
        print(f"run-emulator: {apk} carries no {entry} — the launch "
              f"slot's picture", file=sys.stderr)
        print("  never reached the package, so Android draws the "
              "windowBackground alone", file=sys.stderr)
        print(f"  (android/build.gradle.kts is the reader; "
              f"{LAUNCH_IMAGE_REL} is the source)", file=sys.stderr)
        return False
    declared = hashlib.sha256(LAUNCH_IMAGE_SRC.read_bytes()).hexdigest()
    packaged = hashlib.sha256(subprocess.run(
        ["unzip", "-p", str(apk), entry],
        stdout=subprocess.PIPE, check=False).stdout).hexdigest()
    if declared != packaged:
        print(f"run-emulator: the launch picture inside {apk} is not the "
              f"declared one.", file=sys.stderr)
        print(f"  declared ({LAUNCH_IMAGE_REL}): {declared}",
              file=sys.stderr)
        print(f"  packaged ({entry}): {packaged}", file=sys.stderr)
        return False
    aapt2 = build_tool("aapt2", f"the launch colour inside {apk}")
    if aapt2 is None:
        return False
    table = out_of([str(aapt2), "dump", "resources", str(apk)],
                   stderr=subprocess.STDOUT)
    m = re.search(r"color/kaya_launch_background\s*\n\s*\(\)\s*"
                  r"(#[0-9a-fA-F]{8})", table)
    if m is None:
        print(f"run-emulator: {apk} declares no "
              f"color/kaya_launch_background —", file=sys.stderr)
        print("  the splash theme names it, and an attribute pointing "
              "at a missing", file=sys.stderr)
        print("  colour leaves the platform's own ground behind the "
              "mark", file=sys.stderr)
        return False
    want = "#ff" + LAUNCH_BG[1:].lower()
    if m.group(1).lower() != want:
        print(f"run-emulator: the launch colour inside {apk} is "
              f"{m.group(1)}, and", file=sys.stderr)
        print(f"  {KAYA_IDENTITY_MANIFEST} declares {LAUNCH_BG} "
              f"({want}).", file=sys.stderr)
        return False
    return True


# The compiled manifest nests by indentation, 4 per element and +2 for an
# element's own attributes, so a block is its header's indent and every
# deeper line under it.
def xmltree_blocks(text, name):
    out, header, body = [], None, []
    for line in text.split("\n"):
        stripped = line.lstrip()
        indent = len(line) - len(stripped)
        if header is not None and stripped and indent <= header:
            out.append("\n".join(body))
            header, body = None, []
        if stripped.startswith(f"E: {name} "):
            header, body = indent, [line]
        elif header is not None:
            body.append(line)
    if header is not None:
        out.append("\n".join(body))
    return out


def xmltree_attr(block, name):
    """One attribute's value, NORMALIZED. aapt2 prints an enum as plain
    decimal (`launchMode(0x0101001d)=2`) and other values as hex, so a
    reader that matched one spelling reported a correct APK as broken —
    measured 2026-09-09, on the first run of this check."""
    m = re.search(rf":{name}\(0x[0-9a-f]+\)=(\S+)", block)
    return None if m is None else m.group(1)


def link_declaration(tree, package, want, hosts=()):
    """The app-link door inside a COMPILED manifest: [] when it is there,
    otherwise the failures. Pure, so the reader itself is watched.
    `hosts` are the declared web hosts (docs/autofill-plan.md A8)."""
    errs = web_declaration(tree, package, hosts)
    activity = [a for a in xmltree_blocks(tree, "activity")
                if f'"{package}.MainActivity"' in a]
    if len(activity) != 1:
        return [f"the compiled manifest holds {len(activity)} activity "
                f"named {package}.MainActivity — the app-link filter is "
                f"declared on it, and aapt2 read none (or more than one)"]
    activity = activity[0]
    # singleTask is launchMode 2, read as a NUMBER: see xmltree_attr.
    mode = xmltree_attr(activity, "launchMode")
    if mode is None or int(mode, 0) != 2:
        errs.append(f"{package}.MainActivity is launchMode "
                    f"{mode or 'unset'} and not singleTask (2) in the "
                    f"COMPILED manifest, so a link tapped while it runs "
                    f"would stack a second activity")
    view = [f for f in xmltree_blocks(activity, "intent-filter")
            if "android.intent.action.VIEW" in f
            and not re.search(r':scheme\(0x[0-9a-f]+\)="https"', f)]
    if not view:
        errs.append(f"{package}.MainActivity carries no VIEW "
                    f"intent-filter, so this package resolves no app link "
                    f"at all")
        return errs
    got = re.findall(r':scheme\(0x[0-9a-f]+\)="([^"]*)"', view[0])
    if got != [want]:
        errs.append(f"the VIEW filter claims {got} and the declaration "
                    f"says {want!r} (tools/lib/packaging/android.py's "
                    f"link_scheme; the manifest placeholder is "
                    f"android/build.gradle.kts's kayaLinkScheme)")
    for category in ("android.intent.category.DEFAULT",
                     "android.intent.category.BROWSABLE"):
        if category not in view[0]:
            errs.append(f"the VIEW filter declares no {category} — an "
                        f"implicit intent is matched against DEFAULT and "
                        f"a followed link carries BROWSABLE")
    return errs


def web_declaration(tree, package, hosts):
    """Every declared host a verified web link on MainActivity and a
    saved-login domain through `asset_statements`, and nothing claimed
    when none is declared (docs/app-links-plan.md L1)."""
    errs = []
    activity = [a for a in xmltree_blocks(tree, "activity")
                if f'"{package}.MainActivity"' in a]
    web = [f for a in activity for f in xmltree_blocks(a, "intent-filter")
           if re.search(r':scheme\(0x[0-9a-f]+\)="https"', f)]
    got = sorted(h for f in web for h in
                 re.findall(r':host\(0x[0-9a-f]+\)="([^"]*)"', f))
    if got != sorted(hosts):
        errs.append(f"MainActivity's https filters claim {got} and "
                    f"[links] hosts declares {sorted(hosts)} (the overlay "
                    f"tools/lib/packaging/android.py writes and "
                    f"android/build.gradle.kts lays over each host)")
    for f in web:
        verify = xmltree_attr(f, "autoVerify")
        if verify is None or verify.lower() not in ("true", "-1",
                                                    "0xffffffff"):
            errs.append("an https filter is not android:autoVerify, so "
                        "Android never checks the site's assetlinks.json "
                        "and the link opens a chooser instead")
    statements = len(re.findall(r':name\(0x[0-9a-f]+\)="asset_statements"',
                                tree))
    if statements != (1 if hosts else 0):
        errs.append(f"the compiled manifest declares asset_statements "
                    f"{statements} time(s) with {len(hosts)} web host(s) "
                    f"declared; the password manager finds a host's "
                    f"saved logins only through it (docs/autofill-plan.md "
                    f"A8)")
    return errs


def link_declaration_selftest():
    """Watched on every launch: the reader above decides whether an APK
    ships an app-link door at all, and its FIRST draft matched
    `launchMode` only in hex and reported a correct package as broken."""
    good = (
        '          E: activity (line=73)\n'
        '            A: android:name(0x01010003)="p.MainActivity" (Raw: "p.MainActivity")\n'
        '            A: android:exported(0x01010010)=true\n'
        '            A: android:launchMode(0x0101001d)=2\n'
        '              E: intent-filter (line=77)\n'
        '                  E: action (line=78)\n'
        '                    A: android:name(0x01010003)="android.intent.action.MAIN"\n'
        '              E: intent-filter (line=82)\n'
        '                  E: action (line=83)\n'
        '                    A: android:name(0x01010003)="android.intent.action.VIEW"\n'
        '                  E: category (line=85)\n'
        '                    A: android:name(0x01010003)="android.intent.category.DEFAULT"\n'
        '                  E: category (line=86)\n'
        '                    A: android:name(0x01010003)="android.intent.category.BROWSABLE"\n'
        '                  E: data (line=88)\n'
        '                    A: android:scheme(0x01010027)="s.c" (Raw: "s.c")\n'
        '          E: service (line=98)\n'
        '            A: android:name(0x01010003)="dev.kaya.KayaHarnessAccessibility"\n'
    )
    if link_declaration(good, "p", "s.c"):
        die(f"run-emulator: SELF-TEST FAIL — link_declaration refused a "
            f"correct manifest: {link_declaration(good, 'p', 's.c')}")
    # The hex spelling must read as singleTask too, since that is the one
    # the first draft assumed and no APK here spells.
    if link_declaration(good.replace("=2\n", "=0x00000002\n"), "p", "s.c"):
        die("run-emulator: SELF-TEST FAIL — link_declaration refused a "
            "hex-spelled launchMode")
    cases = (
        ("the launch mode gone", good.replace(
            "            A: android:launchMode(0x0101001d)=2\n", ""),
         "singleTask"),
        ("standard instead of singleTask",
         good.replace("launchMode(0x0101001d)=2", "launchMode(0x0101001d)=0"),
         "singleTask"),
        ("the VIEW filter gone",
         good.replace("android.intent.action.VIEW", "android.intent.action.SEND"),
         "no VIEW intent-filter"),
        ("BROWSABLE gone",
         good.replace("android.intent.category.BROWSABLE",
                      "android.intent.category.APP_BROWSER"),
         "BROWSABLE"),
        ("an unsubstituted placeholder",
         good.replace('scheme(0x01010027)="s.c"',
                      'scheme(0x01010027)="${kayaLinkScheme}"'),
         "claims"),
        ("no activity by that name", good.replace("p.MainActivity", "q.Other"),
         "holds 0 activity"),
    )
    web = good.replace(
        '          E: service (line=98)\n',
        '              E: intent-filter (line=90)\n'
        '                A: android:autoVerify(0x010104ee)=true\n'
        '                  E: action (line=91)\n'
        '                    A: android:name(0x01010003)="android.intent.action.VIEW"\n'
        '                  E: data (line=94)\n'
        '                    A: android:scheme(0x01010027)="https" (Raw: "https")\n'
        '                  E: data (line=95)\n'
        '                    A: android:host(0x01010028)="example.com" (Raw: "example.com")\n'
        '        E: meta-data (line=60)\n'
        '          A: android:name(0x01010003)="asset_statements" (Raw: "asset_statements")\n'
        '          E: service (line=98)\n')
    if link_declaration(web, "p", "s.c", ["example.com"]):
        die(f"run-emulator: SELF-TEST FAIL — link_declaration refused a "
            f"correct web-host manifest: "
            f"{link_declaration(web, 'p', 's.c', ['example.com'])}")
    hosts_for = {}
    web_cases = (
        ("a declared host the APK does not claim", good, "claim []"),
        ("autoVerify off", web.replace("autoVerify(0x010104ee)=true",
                                       "autoVerify(0x010104ee)=false"),
         "not android:autoVerify"),
        ("asset_statements gone", web.replace('"asset_statements"',
                                              '"other_statements"'),
         "asset_statements 0 time"),
        ("a host claimed with none declared", web, "declares []"),
    )
    for label, doctored, needle in web_cases:
        hosts_for[label] = ([] if label.startswith("a host claimed")
                            else ["example.com"])
    cases = cases + web_cases
    for label, doctored, needle in cases:
        if doctored == good and label not in hosts_for:
            die(f"run-emulator: SELF-TEST BROKEN — the link negative "
                f"{label!r} changed nothing")
        errs = link_declaration(doctored, "p", "s.c",
                                hosts_for.get(label, []))
        if not any(needle in e for e in errs):
            die(f"run-emulator: SELF-TEST FAIL — link_declaration passed "
                f"{label} (wanted {needle!r}; got {errs})")
    print(f"run-emulator: link_declaration refuses {len(cases)} doctored "
          f"manifests and accepts both launchMode spellings", flush=True)


link_declaration_selftest()


def apk_link_verify(apk, package):
    """THE APP-LINK DOOR INSIDE THE APK gradle just wrote
    (docs/app-links-plan.md §4), beside apk_icon_verify and
    apk_launch_verify and for their reason: the manifest in the tree is
    the SOURCE, and what a device resolves is the MERGED, compiled one.
    A placeholder that never substituted, a manifest merge that dropped
    the filter, an activity that lost its launch mode — each ships an APK
    whose only witness is a links leg, and three of the four suites run
    none.

    The compiled manifest is read with aapt2, which is the only route to
    it: the entry inside the package is binary XML and carries no text."""
    aapt2 = build_tool("aapt2", "the app-link filter inside the APK")
    if aapt2 is None:
        return False
    tree = out_of([str(aapt2), "dump", "xmltree", str(apk),
                   "--file", "AndroidManifest.xml"],
                  stderr=subprocess.STDOUT)
    module = pathlib.Path(apk).relative_to(ROOT / "android").parts[0]
    manifest = app_identity.manifest_for(app_identity.HOSTS.get(module, ""))
    want = packaging_android.link_scheme(ROOT, manifest)
    hosts = app_identity.load(ROOT, manifest).hosts
    errs = link_declaration(tree, package, want, hosts)
    for e in errs:
        print(f"run-emulator: {apk}: {e}", file=sys.stderr)
    if errs:
        return False
    print(f"links: {package} claims {want}:// with launchMode=singleTask")
    return True


def apk_assets_verify(apk):
    """THE SAME BYTE EQUALITY FOR THE WHOLE ASSET ROOT
    (docs/assets-plan.md A6 Gate 2): Android is the ONE platform whose
    packaged assets are not files — an entry inside an APK has no path
    and is read through AssetManager, and the leg that arrives with no
    KAYA_ASSET_DIR resolves out of the package itself. BOTH DIRECTIONS:
    a missing entry is the obvious failure; an EXTRA one is the failure
    the frozen census actually catches, because a stray file in
    `assets/` puts a name in the miss sentence no other platform
    prints."""
    listing = out_of(["unzip", "-Z1", str(apk),
                      f"assets/{APK_ASSET_PREFIX}/*"])
    root = f"assets/{APK_ASSET_PREFIX}/"
    packaged = [ln.strip() for ln in listing.splitlines()
                if ln.strip().startswith(root)
                and not ln.strip().endswith("/")]
    here = tree_asset_hashes()
    there = {e[len(root):]: e for e in packaged}
    bad = []
    if not here:
        bad.append("  the tree's asset root is empty, so this "
                   "comparison would agree with an empty package")
    for name, want in sorted(here.items()):
        entry = there.get(name)
        if entry is None:
            bad.append(f"  {name}: is not in the apk under {root}")
            continue
        got_bytes = subprocess.run(["unzip", "-p", str(apk), entry],
                                   stdout=subprocess.PIPE,
                                   check=False).stdout
        got = hashlib.sha256(got_bytes).hexdigest()
        if got != want:
            bad.append(f"  {name}: packaged as {got[:12]}, the tree "
                       f"has {want[:12]}")
    for name in sorted(set(there) - set(here)):
        bad.append(f"  {name}: is in the apk and not in the tree — the "
                   f"app's own census would name an asset no other "
                   f"platform carries")
    if bad:
        print(f"run-emulator: the assets inside {apk} are not the "
              f"tree's:")
        print("\n".join(bad))
        print(f"  android/build.gradle.kts copies {ASSET_SRC} into "
              f"{root} at configuration")
        print("  time; the leg that runs with no KAYA_ASSET_DIR reads "
              "exactly these")
        print("  entries, and tools/scenes/assets.steps freezes their "
              "names")
        return False
    print(f"assets: {len(here)} files inside {pathlib.Path(apk).name} "
          f"under {root}, every one byte-equal to the tree")
    return True


def module_min_sdk(module, tier):
    """The one `minSdk = N` in a module's build.gradle.kts, read rather
    than written twice: a guest cross-built against a newer platform
    links fine and dies at load time with a relocation nobody can
    read."""
    for line in pathlib.Path(module).read_text(
            encoding="utf-8").splitlines():
        if line.lstrip().startswith("//"):
            continue
        m = re.search(r"\bminSdk\s*=\s*(\d+)", line)
        if m:
            return m.group(1)
    die(f"run-emulator: {module} declares no minSdk, so {tier} has no "
        f"platform to cross-build against")


def ndk_clang(api, module):
    ndk = pathlib.Path(os.environ.get("ANDROID_NDK_ROOT", ""))
    bins = sorted(ndk.glob("toolchains/llvm/prebuilt/*/bin"))
    ndkbin = bins[0] if bins else ndk / "toolchains/llvm/prebuilt/none"
    clang = ndkbin / f"aarch64-linux-android{api}-clang"
    if not clang.is_file():
        die(f"run-emulator: the NDK has no aarch64-linux-android{api}-"
            f"clang\n  (looked in {ndkbin}; minSdk {api} comes from "
            f"{module})")
    return ndkbin, clang


def exported_once(ndkbin, so, symbol):
    got = out_of([str(ndkbin / "llvm-nm"), "-D", "--defined-only",
                  str(so)])
    # THE LEADING SPACE IS THE POINT: llvm-nm prints `<addr> T <name>`,
    # and cgo emits a SECOND symbol per //export — the generated
    # trampoline `_cgoexp_<hash>_<name>` ends in the same characters,
    # so an end-anchor alone counts two.
    return sum(1 for ln in got.splitlines()
               if ln.endswith(f" {symbol}"))


def kaya_go_build(lib, jnilibs):
    """The Go guest as `-buildmode=c-shared` (docs/go-mobile-plan.md
    D1). The NDK API level follows the module's own minSdk; cgo uses CC
    to LINK as well as to compile, so the cross compiler rides CC and
    the #cgo android line in bindings/go/runtime.go carries
    -L…/aarch64-linux-android/debug -lkaya, filled by the cargo ndk
    build before this. guests/go/cmd IS THE WHOLE GUEST:
    `-buildmode=c-shared` allows exactly one main package per
    library."""
    module = ROOT / "android/gohost/build.gradle.kts"
    api = module_min_sdk(module, "the Go guest")
    ndkbin, clang = ndk_clang(api, module)
    (ROOT / "target/go-android").mkdir(parents=True, exist_ok=True)
    if run(["go", "build", "-buildmode=c-shared", "-o",
            str(ROOT / f"target/go-android/lib{lib}.so"),
            "dev.kaya/guests/go/cmd"],
           env=dict(os.environ, CGO_ENABLED="1", GOOS="android",
                    GOARCH="arm64", CC=str(clang))).returncode != 0:
        print("run-emulator: the Go guest did not cross-build",
              file=sys.stderr)
        return False
    shutil.copy2(ROOT / f"target/go-android/lib{lib}.so", jnilibs)
    n = exported_once(ndkbin, pathlib.Path(jnilibs) / f"lib{lib}.so",
                      "Java_dev_kaya_KayaGo_attach")
    if n != 1:
        print(f"run-emulator: lib{lib}.so does not export exactly one",
              file=sys.stderr)
        print(f"  Java_dev_kaya_KayaGo_attach (found {n}). That symbol "
              f"is the whole", file=sys.stderr)
        print("  contract between "
              "android/kaya/src/main/kotlin/dev/kaya/KayaGo.kt",
              file=sys.stderr)
        print("  and the //export in bindings/go/android.go; nothing "
              "else checks", file=sys.stderr)
        print("  it, and the failure on a device is an "
              "UnsatisfiedLinkError in", file=sys.stderr)
        print("  onCreate that reads as a leg which never printed a "
              "verdict.", file=sys.stderr)
        return False
    return True


def kaya_py_build(jnilibs):
    """tools/android/pyhost-jni.c as libkaya_pyhost.so.
    Java_dev_kaya_KayaPy_run is the one name binding KayaPy.kt to the
    shim and NO COMPILER ON EITHER SIDE CHECKS IT."""
    module = ROOT / "android/pyhost/build.gradle.kts"
    api = module_min_sdk(module, "the python shim")
    ndkbin, clang = ndk_clang(api, module)
    pypfx = (pathlib.Path(os.environ["KAYA_CPYTHON_ANDROID_AARCH64"])
             / "prefix")
    if run([str(clang), "-shared", "-fPIC",
            str(ROOT / "tools/android/pyhost-jni.c"),
            "-I", str(pypfx / "include/python3.15"),
            "-L", str(pypfx / "lib"), "-lpython3.15",
            "-o", str(pathlib.Path(jnilibs) /
                      "libkaya_pyhost.so")]).returncode != 0:
        print("run-emulator: the python shim did not cross-build",
              file=sys.stderr)
        return False
    n = exported_once(ndkbin,
                      pathlib.Path(jnilibs) / "libkaya_pyhost.so",
                      "Java_dev_kaya_KayaPy_run")
    if n != 1:
        print("run-emulator: libkaya_pyhost.so does not export "
              "Java_dev_kaya_KayaPy_run", file=sys.stderr)
        print(f"  exactly once (found {n}) — KayaPy.run would throw",
              file=sys.stderr)
        print("  UnsatisfiedLinkError at first use", file=sys.stderr)
        return False
    return True


def stage_python_assets():
    """The staged stdlib + guests, re-derived every run: the runner is
    the staging truth, like the jniLibs beside it. AAPT decompresses
    real `.gz` assets, so the rename here is undone by MainActivity's
    extraction; the stamp is a hash of the staged bytes, so an
    unchanged staging is a skipped device copy."""
    pypfx = (pathlib.Path(os.environ["KAYA_CPYTHON_ANDROID_AARCH64"])
             / "prefix")
    dest = ROOT / "android/pyhost/src/main/assets/python"
    shutil.rmtree(dest, ignore_errors=True)
    (dest / "app").mkdir(parents=True)
    skip = {"test", "idlelib", "tkinter", "turtledemo", "__pycache__"}
    src = pypfx / "lib/python3.15"
    out_lib = dest / "lib/python3.15"
    for f in sorted(src.rglob("*")):
        if f.is_dir() or set(f.relative_to(src).parts) & skip:
            continue
        target = out_lib / f.relative_to(src)
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(f, target)
    app = dest / "app"
    shutil.copy2(ROOT / "tools/pyhost-main.py", app / "main.py")
    for scene, guest in lane.PYTHON_GUESTS.items():
        shutil.copy2(ROOT / f"guests/python/{guest}.py",
                     app / f"{scene}.py")
    shutil.copytree(ROOT / "bindings/python/kaya", app / "kaya",
                    ignore=shutil.ignore_patterns("__pycache__"))
    renamed = 0
    for p in dest.rglob("*.gz"):
        p.rename(p.with_name(p.name + "-"))
        renamed += 1
    h = hashlib.sha256()
    count = 0
    for f in sorted(dest.rglob("*")):
        if f.is_file():
            h.update(f.relative_to(dest).as_posix().encode())
            h.update(f.read_bytes())
            count += 1
    if count < 400:
        die(f"run-emulator: python staging copied {count} files — a "
            f"stdlib that small is the copy failing, not the guests "
            f"passing")
    (dest / "kaya-stamp").write_text(h.hexdigest(), encoding="utf-8")
    print(f"python staging: {count} files, {renamed} gz renamed, "
          f"stamp {h.hexdigest()[:12]}")


def fresh_jnilibs(path):
    """Only what this run builds ships: AGP packs every .so in jniLibs,
    so a leftover from a renamed library rode inside the APK for weeks
    (docs/probes/mobilepkg-contract.md §5.4) and a stale one failed the
    lane's own verify after the 2026-09-02 module rename."""
    path.mkdir(parents=True, exist_ok=True)
    for old in path.glob("*.so"):
        old.unlink()


def gradle_assemble(module):
    """THE ONE ASSEMBLE FUNNEL, and where the launcher mipmaps are
    rendered (docs/packaging-plan.md P6): every suite's build comes
    through here, so a density set cannot be missed by one of them.
    Gradle only packages what this wrote — it refuses a build whose
    IDENTITY_RES is absent, naming this runner."""
    packaging_android.write_res(ROOT, IDENTITY_RES)
    return run(["gradle", "--console=plain", "-q",
                f":{module}:assembleDebug"],
               cwd=ROOT / "android").returncode == 0


# THE QUIET TAIL INSTALLS WHAT THE MATRIX'S ANDROID LANE BUILT (docs/traps.md,
# the quiet tail's rebuild): rebuilding there re-ran the lib/example graph
# swap for 140 s of the matrix's last minutes. Reused only when the copied
# library carries this tree's core id, the apk this tree's compose id, and
# the apk packages that library byte for byte.
QUIET_LIBS = {
    "compose": "android/rusthost/src/main/jniLibs/arm64-v8a/librusthost.so",
    "jvm": "android/javahost/src/main/jniLibs/arm64-v8a/libkaya.so",
    "go": "android/gohost/src/main/jniLibs/arm64-v8a/libkaya.so",
}


# What QUIET_LIBS' ids do not cover: the guest sources each apk compiles
# (docs/traps.md, the quiet tail installed an apk of older guest sources).
QUIET_GUESTS = {
    "compose": ["guests/rust"],
    "jvm": ["guests/java", "android/javahost/src"],
    "go": ["guests/go", "bindings/go", "go.mod", "go.sum"],
}


def guest_digest(suite):
    h = hashlib.sha256()
    for name in QUIET_GUESTS[suite]:
        p = ROOT / name
        # jniLibs holds the library QUIET_LIBS proves, copied in after this digest is taken.
        for f in sorted([p] if p.is_file() else
                        (x for x in p.rglob("*") if x.is_file()
                         and not {"__pycache__", "jniLibs"} & set(x.parts))):
            body = f.read_bytes()
            h.update(f"{f.relative_to(ROOT)}\0{len(body)}\0".encode())
            h.update(body)
    return h.hexdigest()[:16]


def guest_stamp(apk):
    return apk.with_name(apk.name + ".guests")


def packaged(apk, lib):
    """The bytes the apk carries for `lib`, or None."""
    try:
        with zipfile.ZipFile(apk) as z:
            return z.read(f"lib/arm64-v8a/{lib.name}")
    except (KeyError, OSError, zipfile.BadZipFile):
        return None


def reuse_why_not(apk, lib, digest, verify):
    """None when `apk` may be installed as built, else the first proof it failed."""
    if not apk.is_file():
        return f"there is no {apk.name}"
    if not lib.is_file():
        return f"there is no {lib.name} to compare it with"
    if packaged(apk, lib) != lib.read_bytes():
        return f"{apk.name} packages other bytes than {lib.name}"
    stamp = guest_stamp(apk)
    if not stamp.is_file():
        return f"there is no {stamp.name}, so the build that wrote it did not finish its proofs"
    was = stamp.read_text(encoding="utf-8")
    if was != digest:
        return f"its guest sources read {digest}, and it was built from {was}"
    if not verify(["--verify", str(lib)]):
        return f"build-id --verify refused {lib.name} (the line above)"
    if not verify(["--verify", "--component", "compose", str(apk)]):
        return f"build-id's interpreter verify refused {apk.name} (the line above)"
    return None


def reuse_built(suite, apk):
    if QUIET_MODE != "only" or suite not in QUIET_LIBS:
        return False
    why = reuse_why_not(apk, ROOT / QUIET_LIBS[suite], guest_digest(suite), lambda args: run(
        [str(ROOT / "tools/build-id.py"), *args]).returncode == 0)
    print(f"quiet: {suite} " + ("installs the apk this matrix built" if why is None
                                else f"builds its apk: {why}"), flush=True)
    return why is None


def reuse_why_not_selftest():
    """Every branch of reuse_why_not made to print, on a scratch apk."""
    with tempfile.TemporaryDirectory(prefix="kaya-reuse-") as tmp:
        tmp = pathlib.Path(tmp)
        apk, lib = tmp / "host-debug.apk", tmp / "libkaya.so"
        lib.write_bytes(b"lib v1")

        def pack(body):
            with zipfile.ZipFile(apk, "w") as z:
                z.writestr(f"lib/arm64-v8a/{lib.name}", body)

        def ok(args):
            return True

        def refuse(flag):
            return lambda args: flag not in args

        cases = [("no apk", lambda: None, ok, "there is no host-debug.apk"),
                 ("no lib", lambda: (pack(b"lib v1"), lib.unlink()), ok, "there is no libkaya.so"),
                 ("other bytes", lambda: (lib.write_bytes(b"lib v1"), pack(b"lib v0")), ok,
                  "packages other bytes"),
                 ("no stamp", lambda: pack(b"lib v1"), ok, "there is no host-debug.apk.guests"),
                 ("moved", lambda: guest_stamp(apk).write_text("0" * 16, encoding="utf-8"), ok,
                  "it was built from 0000000000000000"),
                 ("core id", lambda: guest_stamp(apk).write_text("1" * 16, encoding="utf-8"),
                  refuse(str(lib)), "refused libkaya.so"),
                 ("apk id", lambda: None, refuse(str(apk)), "verify refused host-debug.apk"),
                 ("reused", lambda: None, ok, None)]
        for name, setup, verify, want in cases:
            setup()
            got = reuse_why_not(apk, lib, "1" * 16, verify)
            print(f"run-emulator: reuse self-test {name}: {got or 'installs the apk as built'}",
                  flush=True)
            if (got is None) != (want is None) or (want and want not in got):
                die(f"run-emulator: SELF-TEST FAIL — reuse_why_not answered {got!r} for {name}")


reuse_why_not_selftest()


def build_suite(suite):
    """The suite's build phase, ending in the artifact proofs in order:
    build-id --verify on the copied .so (the COPY, not the source —
    gradle packages from jniLibs, so this covers the build and the copy
    at once), the compose-component verify on the apk, the icon and
    asset byte equalities, then the staging barrier. Builds fail the
    RUN, loudly: an unguarded build failure would install the PREVIOUS
    apk and green the legs against stale code (caught live 2026-07-22,
    a Kotlin compile error produced a zero-verdict run)."""
    apk_rel, package, _activity = lane.SUITE_APPS[suite]
    apk = ROOT / apk_rel
    guests = guest_digest(suite) if suite in QUIET_GUESTS else None
    reused = reuse_built(suite, apk)
    if guests is not None:
        guest_stamp(apk).unlink(missing_ok=True)
    if not reused:
        if suite == "compose":
            jnilibs = ROOT / "android/rusthost/src/main/jniLibs/arm64-v8a"
            fresh_jnilibs(jnilibs)
            if cargo_ndk(["build", "--locked",
                    "--example", "rusthost"]) != 0:
                return False
            shutil.copy2(ROOT / "target/aarch64-linux-android/debug/"
                                "examples/librusthost.so", jnilibs)
            if run([str(ROOT / "tools/build-id.py"), "--verify",
                    str(jnilibs / "librusthost.so")]).returncode != 0:
                return False
            kaya_write_compose_marker()
            if not gradle_assemble("rusthost"):
                return False
        elif suite == "jvm":
            jnilibs = ROOT / "android/javahost/src/main/jniLibs/arm64-v8a"
            fresh_jnilibs(jnilibs)
            if cargo_ndk(["build", "--locked",
                    "--lib"]) != 0:
                return False
            shutil.copy2(ROOT / "target/aarch64-linux-android/debug/"
                                "libkaya.so", jnilibs)
            if run([str(ROOT / "tools/build-id.py"), "--verify",
                    str(jnilibs / "libkaya.so")]).returncode != 0:
                return False
            kaya_write_compose_marker()
            if not gradle_assemble("javahost"):
                return False
        elif suite == "go":
            jnilibs = ROOT / "android/gohost/src/main/jniLibs/arm64-v8a"
            fresh_jnilibs(jnilibs)
            # The Go guest NEEDs libkaya.so by SONAME and the app's linker
            # resolves it out of this directory.
            if cargo_ndk(["build", "--locked",
                    "--lib"]) != 0:
                return False
            shutil.copy2(ROOT / "target/aarch64-linux-android/debug/"
                                "libkaya.so", jnilibs)
            if run([str(ROOT / "tools/build-id.py"), "--verify",
                    str(jnilibs / "libkaya.so")]).returncode != 0:
                return False
            # NO --verify ON THE GO .so: the build id lives inside libkaya,
            # and here libkaya is a SHARED library the guest merely names,
            # so the guest carries no marker. (On iOS the same Go sources DO
            # carry it — there kaya is a static archive linked in.)
            if not kaya_go_build("gohost", jnilibs):
                return False
            kaya_write_compose_marker()
            if not gradle_assemble("gohost"):
                return False
        elif suite == "python":
            cpy = os.environ.get("KAYA_CPYTHON_ANDROID_AARCH64", "")
            if not cpy or not (pathlib.Path(cpy) / "prefix").is_dir():
                print("run-emulator: KAYA_CPYTHON_ANDROID_AARCH64 is unset "
                      "or not a", file=sys.stderr)
                print("  directory — the dev shell exports it (flake.nix's "
                      "cpythonAndroid);", file=sys.stderr)
                print("  re-enter nix develop", file=sys.stderr)
                return False
            jnilibs = ROOT / "android/pyhost/src/main/jniLibs/arm64-v8a"
            fresh_jnilibs(jnilibs)
            if cargo_ndk(["build", "--locked",
                    "--lib"]) != 0:
                return False
            shutil.copy2(ROOT / "target/aarch64-linux-android/debug/"
                                "libkaya.so", jnilibs)
            if run([str(ROOT / "tools/build-id.py"), "--verify",
                    str(jnilibs / "libkaya.so")]).returncode != 0:
                return False
            pfx = pathlib.Path(cpy) / "prefix"
            for so in ("libpython3.15.so", "libcrypto_python.so",
                       "libssl_python.so", "libsqlite3_python.so"):
                # rm first: the source is the read-only nix store, so a
                # prior staging's copy has no write bit and a bare copy
                # refuses it.
                (jnilibs / so).unlink(missing_ok=True)
                shutil.copy2(pfx / "lib" / so, jnilibs / so)
                (jnilibs / so).chmod(0o644)
            if not kaya_py_build(jnilibs):
                return False
            stage_python_assets()
            kaya_write_compose_marker()
            if not gradle_assemble("pyhost"):
                return False
    if run([str(ROOT / "tools/build-id.py"), "--verify",
            "--component", "compose", str(apk)]).returncode != 0:
        return False
    if not apk_icon_verify(apk):
        return False
    if not apk_launch_verify(apk):
        return False
    if not apk_link_verify(apk, package):
        return False
    if not apk_assets_verify(apk):
        return False
    if guests is not None:
        after = guest_digest(suite)
        if after == guests:
            guest_stamp(apk).write_text(guests, encoding="utf-8")
        else:
            print(f"quiet: {suite}'s guest sources read {guests} before its build and {after} "
                  f"after it, so no quiet row can reuse this apk: either a file in QUIET_GUESTS "
                  f"is one the build writes, or the sources moved under the build", flush=True)
    timing(f"build-{suite}", clock="build")
    targets = ([*SERIALS, TABLET_SERIAL] if suite == "compose"
               else list(SERIALS))
    return stage_suite_apk(suite, apk, package, targets)


# ONE LEG BY HAND (CLAUDE.md: validate a change with single-leg runs, not
# a whole lane). A PREFIX, the linux lane's own spelling and semantics
# (tools/linux/run-suites.sh): `KAYA_ONLY=taskspersist` takes every suite's
# taskspersist leg. A filter that selects NOTHING is refused below rather
# than printing ALL PASS over an empty run, and the verdict names the
# filter so a probe can never be read as a lane.
_selected = 0


# THE QUIET TAIL (lanes/android.py's QUIET): validate-all's own two runs of
# this lane, one leaving the microphone legs out and one running them alone.
QUIET_MODE = os.environ.get("KAYA_QUIET", "")
if QUIET_MODE not in ("", "skip", "only"):
    die(f"run-emulator: KAYA_QUIET={QUIET_MODE!r} is neither skip nor only")


def selected_legs(suite):
    legs = only.matches(lane.suite_legs(suite))
    if QUIET_MODE:
        legs = [leg for leg in legs if (leg in lane.QUIET) == (QUIET_MODE == "only")]
    return legs


# ---------------------------------------- the real preferences domain
# NO LEG MAY WRITE THE APP'S OWN SETTINGS (docs/tasks-s4-plan.md §4).
# Under KAYA_SELFTEST the store is `<id>.selftest`, and the shipped
# domain is the USER's — a lane that wrote it would be changing the
# settings of the app on the machine. NOTHING ELSE CAN SEE THIS: every
# scene reads back through the scratch domain, so a backing that ignored
# the harness would pass every leg while quietly writing the real file.
# One `run-as ls` per device at the end of a suite, which is where a leg
# of that suite would have left it.
REAL_PREFS_FILE = f"{DECLARED.id}.xml"


def real_prefs_written(listings, real):
    """(serial, file) for every device whose shared_prefs holds the real
    domain. Pure, so its refusal can be watched firing at import."""
    return [(serial, real) for serial, names in listings if real in names]


def real_prefs_selftest():
    scratch = [f"{DECLARED.id}.selftest.xml"]
    if real_prefs_written([("emulator-1", scratch)], REAL_PREFS_FILE):
        die("run-emulator: SELF-TEST FAIL — the real-domain census named "
            "a device holding only the scratch store")
    leaked = [("emulator-1", scratch), ("emulator-2", [REAL_PREFS_FILE])]
    if len(real_prefs_written(leaked, REAL_PREFS_FILE)) != 1:
        die("run-emulator: SELF-TEST FAIL — the real-domain census missed "
            f"a device holding {REAL_PREFS_FILE}")
    print("run-emulator: the real-domain census refuses a leaked store",
          flush=True)


real_prefs_selftest()


def check_real_prefs(suite, package, targets):
    global status
    listings = []
    for serial in targets:
        listing, _rc = run_as(serial, package, "ls", "shared_prefs")
        listings.append((serial, listing.replace("\r", "").split()))
    leaked = real_prefs_written(listings, REAL_PREFS_FILE)
    if not leaked:
        print(f"prefs-{suite}: OK (the real domain {REAL_PREFS_FILE} is on "
              f"none of {len(targets)} device(s))")
        return
    for serial, real in leaked:
        print(f"run-emulator: a leg of the {suite} suite wrote the app's "
              f"REAL preferences domain on {serial} "
              f"(shared_prefs/{real}) — under KAYA_SELFTEST the store is "
              f"{DECLARED.id}.selftest and the shipped domain is the "
              f"user's (docs/tasks-s4-plan.md §4)", file=sys.stderr)
    status = 1


# THE LANE'S EXCLUSIVE AND ALONE LEGS, every suite's, run after the one drain
# of the pooled legs, each still alone (docs/traps.md, the android pool's
# suite drains).
_isolated = []


def device_shell_quoted(text):
    """One argument for the device's shell (docs/traps.md, a single quote in
    an android leg's script)."""
    return "'" + text.replace("'", "'\\''") + "'"


def run_suite_legs(suite):
    """Every pooled leg from the lane module's roster, in its order, with no
    drain: the next suite's build and staging overlap this one's last legs.
    The suite's EXCLUSIVE and ALONE legs go to `_isolated`. The bare suite
    legs launch with KAYA_SELFTEST=1 (the unprefixed milestone2 arm);
    everything else passes its scene name. The tablet leg, the remount legs
    and the per-leg extras are lanes/android.py's FLAGS."""
    global _selected
    apk_rel, package, activity = lane.SUITE_APPS[suite]
    apk = ROOT / apk_rel
    component = f"{package}/{activity}"
    for leg in selected_legs(suite):
        _selected += 1
        flags = lane.FLAGS.get(leg, {})
        scene = lane.scene_of(leg)
        selftest = "1" if leg in lane.SUITES else scene
        script_text = script_for(scene) + flags.get("append", "")
        extras = []
        remount_expect = ""
        if "remount" in flags:
            step, remount_expect = flags["remount"]
            extras += ["--es", "KAYA_RECREATE_AFTER", str(step)]
        extras += ["--es", "KAYA_SELFTEST_SCRIPT", device_shell_quoted(script_text)]
        if flags.get("asset_dir"):
            extras += ["--es", "KAYA_ASSET_DIR", ASSET_ON_DEVICE]
        if flags.get("appearance"):
            extras += ["--es", "KAYA_APPEARANCE", flags["appearance"]]
        if scene in lane.SCENE_LOCALE:
            extras += ["--es", "KAYA_LOCALE", lane.SCENE_LOCALE[scene]]
        if scene in lane.SCENE_TEXT_SCALE:
            extras += ["--es", "KAYA_TEXT_SCALE", lane.SCENE_TEXT_SCALE[scene]]
        for key, value in lane.SCENE_ENV.get(scene, {}).items():
            extras += ["--es", key, value]
        if flags.get("orientation"):
            extras += ["--es", "KAYA_ORIENTATION", flags["orientation"]]
        if flags.get("cutout"):
            extras += ["--es", "KAYA_CUTOUT", flags["cutout"]]
        if media_server.serves(scene):
            extras += ["--es", "KAYA_MEDIA_URL", MEDIA_URL]
        for key, value in app_identity.env_for(lane.PYTHON_GUESTS.get(scene, scene)).items():
            extras += ["--es", key, value]
        # THE VERB TRACE, a RELATIVE name the interpreter resolves under
        # the app's own files dir — the one place run-as can read back
        # (crates/kaya/src/vtrace.rs).
        extras += ["--es", "KAYA_VERB_TRACE", f"verb-trace-{leg}.txt"]
        extras += ["--es", "KAYA_FAIL_SHOT", f"fail-shot-{leg}.png"]
        # THE SCENE'S OWN SECOND ACT, and the door this lane opens for it
        # (docs/tasks-s9-plan.md R6): a `relaunch` with no door named is
        # a leg that would wait out its ceiling for a tap nobody makes.
        two_act = relaunch_count(script_text) > 0
        door = lane.RELAUNCH_DOOR.get(scene)
        if two_act and door not in ("notify_tap", "launch", "link", "resume", "fresh"):
            die(f"run-emulator: {scene}.steps carries a `relaunch` and "
                f"lanes/android.py names its door {door!r}; this runner "
                f"opens \"notify_tap\", \"launch\", \"link\", \"resume\" and "
                f"\"fresh\" and nothing else")
        if door and not two_act:
            die(f"run-emulator: lanes/android.py names a relaunch door "
                f"for {scene}, whose scene script has no `relaunch`")
        leg_args = (leg, selftest,
                    (apk, component, selftest, extras, remount_expect,
                     two_act),
                    bool(flags.get("tablet")))
        if leg in lane.EXCLUSIVE or leg in lane.ALONE:
            _isolated.append(leg_args)
        else:
            queue_leg(*leg_args)
    timing(f"queued-{suite}")


def media_queued():
    mode = os.environ.get("KAYA_EXCLUSIVE", "")
    return any(media_server.serves(lane.scene_of(leg))
               and not (mode in ("only", "skip")
                        and (mode == "only") != (leg in lane.EXCLUSIVE))
               for suite in lane.SUITES if SUITE in (suite, "all")
               for leg in selected_legs(suite))


MEDIA_ROUTES = set()
MEDIA_UNROUTED = []


def media_route(serial):
    """A Range fetch of the probe file from INSIDE the device: its first
    line, or what nc said instead."""
    got = subprocess.run(
        ["timeout", "20", "adb", "-s", serial, "shell",
         f"printf 'GET /{media_server.PROBE} HTTP/1.0\\r\\nRange: bytes=0-1"
         f"\\r\\n\\r\\n' | nc -w 3 10.0.2.2 {MEDIA_PORT} 2>&1 | head -1"],
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT, check=False, **TEXT)
    return got.stdout.strip() or f"no answer, exit {got.returncode}"


if media_queued():
    FR.media_log = ROOT / "target/android-media-server.log"
    MEDIA.enter_context(media_server.serving(port=MEDIA_PORT, log=FR.media_log))
    # MEASURED 2026-09-30: two of the five pool phones had lost eth0's and
    # wlan0's addresses after five days up, so nothing reached 10.0.2.2 and
    # every stream failed as network (docs/traps.md). The media legs go to
    # the phones that reach the server; the others are named here.
    for _slot, _serial in enumerate(SERIALS):
        _said = media_route(_serial)
        if " 206 " in f"{_said} ":
            MEDIA_ROUTES.add(_slot)
        else:
            MEDIA_UNROUTED.append(f"{_serial}: {_said}")
        print(f"media-server: {_serial} -> {MEDIA_URL}: {_said}", flush=True)

class SuiteBuilds:
    """Every suite's build and staging, in order, on one thread of their own,
    so the pool runs the built suites' legs while the next suite builds and no
    build stands between two suites' legs (docs/traps.md, the android lane's
    serial builds). A failed build ends the thread, and every suite after it
    reads as failed."""

    def __init__(self, suites):
        self.suites = suites
        self.done = {suite: threading.Event() for suite in suites}
        self.ok = {}
        self.thread = threading.Thread(target=self._build_all, name="suite-builds")
        self.thread.start()

    def _build_all(self):
        _t0["build"] = time.monotonic()
        ok = True
        try:
            for suite in self.suites:
                ok = False
                try:
                    ok = build_suite(suite)
                except SystemExit as e:  # die() inside a build ends only this thread
                    print(f"run-emulator: the {suite} build died ({e.code})",
                          file=sys.stderr, flush=True)
                self.ok[suite] = ok
                self.done[suite].set()
                if not ok:
                    return
        finally:
            for suite in self.suites:
                if not self.done[suite].is_set():
                    self.ok[suite] = False
                    self.done[suite].set()

    def wait(self, suite):
        self.done[suite].wait()
        return self.ok[suite]


_suites = [s for s in lane.SUITES if SUITE in (s, "all")
           and not ((only.active() or QUIET_MODE) and not selected_legs(s))]
_builds = SuiteBuilds(_suites)
_staged = []
for _suite in _suites:
    if not _builds.wait(_suite):
        sys.exit(1)
    run_suite_legs(_suite)
    _staged.append(_suite)
drain()
timing("legs-pooled")
for _leg_args in _isolated:
    queue_leg(*_leg_args)
drain()
timing("legs-isolated")
for _suite in _staged:
    check_real_prefs(_suite, lane.SUITE_APPS[_suite][1],
                     [*SERIALS, TABLET_SERIAL] if _suite == "compose"
                     else list(SERIALS))

try:
    MEDIA.close()
except RuntimeError as e:
    print(f"run-emulator: {e}", file=sys.stderr)
    status = 1

only.summary("run-emulator", _selected)
lane_health.android_report("android", "end", [*SERIALS, TABLET_SERIAL])

# Suites accumulate failures rather than abort, so a truncated log must
# still end with the answer: a killed lane otherwise reads exactly like
# a complete one, which is how an ios run that reached no leg at all was
# read as a pass (2026-08-29). tools/check-gates.py holds all five
# runners to this.
exclusive.summary("android")
if BAR_REFUSED:
    print(f"run-emulator: FAIL — the status bar of {', '.join(sorted(BAR_REFUSED))} was not "
          f"read back at lane start (the sentences above), so every leg there ran under "
          f"a bar of unknown height (docs/traps.md, the status bar one overlay behind)")
    status = 1
print(f"run-emulator: the core's own diagnostics reached logcat on "
      f"{CORE_DIAG['seen']} of {CORE_DIAG['legs']} answered leg(s)")
if CORE_DIAG["legs"] and not CORE_DIAG["seen"]:
    print(f"run-emulator: FAIL — no leg's logcat carried `{CORE_DIAG_LINE}`: the "
          f"core's stderr bridge (crates/kaya/src/android.rs) is dead and every "
          f"KAYA_DIAG on this lane went to /dev/null again (docs/traps.md "
          f"2026-09-11)")
    status = 1
if status == 0:
    print("run-emulator: ALL PASS")
else:
    print("run-emulator: FAILURES ABOVE")
sys.exit(status)
