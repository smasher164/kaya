#!/usr/bin/env python3
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent.parent / "lib"))
from kaya_gate import ROOT, dev_shell_or_die

dev_shell_or_die()

# Build, install, and self-test the scenes in the iOS Simulator.
# Usage: tools/ios/run-sim.py [swift|go|python|rust-swiftui|all]
#
# The scene lists, declared-off lists and per-leg modifiers are DATA:
# tools/lib/lanes/ios.py, the one source the gates import too
# (docs/runner-conversion-plan.md §2, stage 2).
#
# split/panels are desktop-only BY DESIGN: split drives resize_window and
# a phone does not command its own window size, and panels'
# create_window is capability-rejected on this host (DESIGN.md, Windows).
# The declared-off lists carry both.
#
# Requires full Xcode (simctl, the iOS SDK, and a downloaded simulator
# runtime); simulator builds are unsigned, so no developer account is
# involved.

import atexit
import base64
import contextlib
import hashlib
import json
import os
import plistlib
import re
import shutil
import signal
import struct
import subprocess
import tempfile
import threading
import time
import urllib.parse

from packaging import identity as app_identity
from packaging import ios as packaging_ios
from lanes import ios as lane
import content_fresh
import exclusive
import only  # noqa: E402
import scene_cut
import secure_scan
import simscreen
import flightrec_lane
import verdict as verdict_reader
import lane_health
import media_server
from swift_sdk import require_ios_sdk

SELF = pathlib.Path(__file__).resolve()

TEXT = {"text": True, "encoding": "utf-8", "errors": "replace"}


def run(argv, **kw):
    return subprocess.run(argv, check=False, **kw)


def out_of(argv, timeout_s=None, env=None, stdin_text=None):
    """Captured stdout of a command, decoded permissively — guest-origin
    text is not clean UTF-8 (docs/traps.md, "NOT UTF-8").

    INTO A FILE, NEVER A PIPE: `simctl spawn` hands the child's stdout
    to the simulator's launchd, which keeps the write end after simctl
    itself has exited, and a pipe read to EOF then waits on a launchd
    that answers nothing — the iOS lane hung 30 minutes on
    `launchctl list` that way, 0 legs (2026-09-01, docs/traps.md). A
    file has no other end to wait for, and every spawn here is
    bounded by `timeout` besides."""
    argv = (["timeout", str(timeout_s), *argv] if timeout_s else list(argv))
    with tempfile.NamedTemporaryFile(prefix="kaya-out-", delete=False) as tf:
        out_path = pathlib.Path(tf.name)
    try:
        with open(out_path, "w", encoding="utf-8") as out:
            subprocess.run(argv, stdout=out, stderr=subprocess.DEVNULL,
                           input=stdin_text, env=env, check=False, **TEXT)
        return out_path.read_text(encoding="utf-8", errors="replace")
    finally:
        out_path.unlink(missing_ok=True)


def die(msg):
    print(msg, file=sys.stderr)
    sys.exit(1)


# Compile the ios target and typecheck the Swift guest before the
# simulator is involved.
for gate_cmd in ([str(ROOT / "tools/check-targets.py"), "ios"],
                 [str(ROOT / "tools/swift-typecheck.sh")]):
    if run(gate_cmd).returncode != 0:
        sys.exit(1)

SUITE = sys.argv[1] if len(sys.argv) > 1 else "all"
if SUITE not in (*lane.SUITES, "all"):
    die(f"run-sim: unknown suite {SUITE!r} (one of: "
        f"{', '.join((*lane.SUITES, 'all'))})")

# The active developer dir may still be the Command Line Tools (simctl
# and the iOS SDK live only in Xcode); point at Xcode without sudo.
if run(["xcrun", "simctl", "help"], stdout=subprocess.DEVNULL,
       stderr=subprocess.DEVNULL).returncode != 0:
    for app in sorted(pathlib.Path("/Applications").glob("Xcode*.app")):
        if (app / "Contents/Developer").is_dir():
            os.environ["DEVELOPER_DIR"] = str(app / "Contents/Developer")
            break

TARGET_DIR = ROOT / "target/aarch64-apple-ios-sim/debug"
BUNDLES = ROOT / "target/ios-bundles"
# THE RESIDENT XCUITEST DRIVER (tools/ios/xcuidrive/KayaDrive.swift).
XCUIDRIVE_SRC = ROOT / "tools/ios/xcuidrive"
XCUIDRIVE_BUILD = ROOT / "target/ios-xcuidrive"
# NOT under dev.kaya.: device preparation uninstalls every dev.kaya. app
# and refuses any that remains, and the driver is installed by xcodebuild
# while that runs (measured 2026-09-02, the first run of this driver).
XCUIDRIVE_RUNNER_ID = "dev.kayalane.drive.runner"
# HOW LONG THE DRIVER MAY WAIT FOR THE APP'S OWN SIGNAL before answering
# with a sentence. It has to be under the GUEST's simdrive deadline
# (KayaSimdrive.ask's 60s, swift/KayaSwiftUI.swift), which is itself under
# this runner's per-verb timeout (90s) and the leg's `timeout 120`: a
# driver that answers after the guest stopped reading answers nobody.
XCUIDRIVE_WAIT_SECONDS = 45
IOS_MIN = "16.0"
os.chdir(ROOT)

# The swift and rust-swiftui suites compile against kaya.h and the
# generated Swift bindings; fail loudly if either has drifted.
for gen in ("gen-header", "gen-bindings"):
    if run([str(ROOT / f"tools/{gen}.py"), "--check"]).returncode != 0:
        sys.exit(1)


def built_tool(rel):
    """A host-side helper's path, from its own build.sh (in-toolchain
    launcher shapes stay shell; docs/runner-conversion-plan.md §6)."""
    got = subprocess.run([str(ROOT / rel)], stdout=subprocess.PIPE,
                         check=False, **TEXT)
    path = got.stdout.strip().splitlines()[-1] if got.stdout.strip() else ""
    if got.returncode != 0 or not path:
        die(f"run-sim: {rel} failed to produce its tool")
    return path


# The admission probe's app: it exercises the LocalStorage export path
# itself, because a live FileProvider pid is not enough (docs/traps.md,
# "A live iOS FileProvider can have a stale LocalStorage item index").
EXPORT_PROBE_APP = built_tool("tools/ios/exportprobe/build.sh")
EXPORT_PROBE_BUNDLE = "dev.kaya.exportpreflight"
KAYA_BUNDLE_PREFIX = "dev.kaya."

# WHERE EACH DIALOG LEG'S SIMDRIVE TIMING LANDS, and deliberately NOT
# in LEGS_DIR: that directory is deleted on exit, and a GREEN run's
# numbers are the healthy baseline a starved run is read against
# (docs/deferred.md's iOS-sheets WATCH entry). Cleared per run.
SIMDRIVE_LOG_DIR = ROOT / "target/ios-simdrive-logs"
shutil.rmtree(SIMDRIVE_LOG_DIR, ignore_errors=True)
SIMDRIVE_LOG_DIR.mkdir(parents=True)


def now_ms():
    return int(time.time() * 1000)


# THE DECLARED APP IDENTITY, THROUGH THE ONE READER
# (tools/lib/packaging/identity.py; docs/packaging-plan.md P1) — every
# refusal below is that reader's, so a half-spelled declaration reads the
# same here, in the mac bundle generator and in the MSIX manifest.
#
# THE LAUNCH SLOT comes off the same declaration (docs/tasks-s2-plan.md
# T4). `UILaunchScreen`'s two keys name ASSET-CATALOG entries. MEASURED
# 2026-09-07 on kaya-sim-2, `simctl launch --wait-for-debugger` holding
# the slot on screen: `UIImageName` DOES resolve a loose PNG in the
# bundle root, but `UIColorName` naming a colour that is in no compiled
# catalog fails SILENTLY and the ground comes up white — there is no
# loose-file spelling of a named colour. So the colour forces the
# catalog, and the picture rides in beside it rather than depending on
# the icon's opt-in copy.
KAYA_IDENTITY_MANIFEST = ROOT / app_identity.MANIFEST
try:
    DECLARED = app_identity.load(ROOT)
except app_identity.Undeclared as _exc:
    die(f"run-sim: {_exc}")
IDENTITY_NAME = DECLARED.name
LAUNCH_BG = DECLARED.launch_background
LAUNCH_IMAGE_REL = DECLARED.launch_image
# The two names the plist keys spell; check-app-identity reads them back
# out of this file.
LAUNCH_COLOR_NAME = "KayaLaunchBackground"
LAUNCH_IMAGE_NAME = "KayaLaunchMark"
LAUNCH_CAR = ROOT / "target/ios-launch/Assets.car"
# The bytes the arm produces for the slot; the catalog's rendition is
# held to THESE and not to the source, since the arm resizes.
LAUNCH_ART = packaging_ios.launch_image(ROOT)


def build_launch_catalog():
    """One actool run per LANE, not per bundle: the catalog is a pure
    function of the declaration and the compile costs ~3s, which over
    the lane's bundles would be minutes of nothing."""
    src = ROOT / "target/ios-launch/Kaya.xcassets"
    shutil.rmtree(src.parent, ignore_errors=True)
    (src / f"{LAUNCH_COLOR_NAME}.colorset").mkdir(parents=True)
    (src / f"{LAUNCH_IMAGE_NAME}.imageset").mkdir(parents=True)
    src.joinpath("Contents.json").write_text(
        '{"info":{"author":"kaya","version":1}}\n', encoding="utf-8")
    r, g, b = (int(LAUNCH_BG[i:i + 2], 16) for i in (1, 3, 5))
    src.joinpath(f"{LAUNCH_COLOR_NAME}.colorset/Contents.json").write_text(
        json.dumps({
            "colors": [{
                "color": {
                    "color-space": "srgb",
                    "components": {"red": f"0x{r:02X}",
                                   "green": f"0x{g:02X}",
                                   "blue": f"0x{b:02X}",
                                   "alpha": "1.000"},
                },
                "idiom": "universal",
            }],
            "info": {"author": "kaya", "version": 1},
        }, indent=2) + "\n", encoding="utf-8")
    # THE SLOT'S PICTURE IS THE ARM'S, resampled from the declared file
    # to the size a centred launch mark reads at
    # (tools/lib/packaging/ios.py LAUNCH_PX): the declaration is a
    # 1024px source and UILaunchScreen draws it centred, not tiled.
    art = pathlib.Path(LAUNCH_IMAGE_REL).name
    (src / f"{LAUNCH_IMAGE_NAME}.imageset" / art).write_bytes(LAUNCH_ART)
    src.joinpath(f"{LAUNCH_IMAGE_NAME}.imageset/Contents.json").write_text(
        json.dumps({
            "images": [{"filename": art, "idiom": "universal",
                        "scale": "1x"}],
            "info": {"author": "kaya", "version": 1},
        }, indent=2) + "\n", encoding="utf-8")
    LAUNCH_CAR.parent.mkdir(parents=True, exist_ok=True)
    if run(["xcrun", "actool", str(src), "--compile",
            str(LAUNCH_CAR.parent), "--platform", "iphonesimulator",
            "--minimum-deployment-target", "15.0", "--output-format",
            "human-readable-text"],
           stdout=subprocess.DEVNULL).returncode != 0 \
            or not LAUNCH_CAR.is_file():
        die(f"run-sim: actool did not compile {src} — the launch slot's "
            f"colour lives only in a compiled catalog, so without one "
            f"every bundle comes up on the system's plain ground "
            f"(DEVELOPER_DIR is {os.environ.get('DEVELOPER_DIR', '?')}; "
            f"actool ships with Xcode, not with the nix SDK)")


def launch_catalog_verify():
    """WHAT THE CATALOG ACTUALLY CARRIES, against the declaration — the
    iOS half of the launch slot's byte check, beside the APK's
    (run-emulator's apk_launch_verify). `actool` RE-ENCODES a rendition,
    so the picture cannot be hash-equal to the source by construction;
    what is measurable is its name and its pixel size, and this prints
    only that. The COLOUR is exact: assetutil reports the components as
    fractions of 255."""
    info = out_of(["/usr/bin/assetutil", "--info", str(LAUNCH_CAR)])
    try:
        entries = json.loads(info)
    except json.JSONDecodeError:
        die(f"run-sim: assetutil could not read {LAUNCH_CAR} — the launch "
            f"slot's colour and picture would go unchecked into every "
            f"bundle this lane assembles")
    colour = next((e for e in entries
                   if e.get("Name") == LAUNCH_COLOR_NAME), None)
    image = next((e for e in entries
                  if e.get("Name") == LAUNCH_IMAGE_NAME), None)
    if colour is None or image is None:
        die(f"run-sim: {LAUNCH_CAR} carries "
            f"{sorted(e['Name'] for e in entries if 'Name' in e)} — the "
            f"Info.plist names {LAUNCH_COLOR_NAME} and "
            f"{LAUNCH_IMAGE_NAME}, and a UILaunchScreen key nothing "
            f"answers to fails SILENTLY (the ground comes up white)")
    want = tuple(int(LAUNCH_BG[i:i + 2], 16) for i in (1, 3, 5))
    got = tuple(round(c * 255) for c in colour.get("Color components",
                                                   [])[:3])
    if got != want:
        die(f"run-sim: {LAUNCH_CAR} carries the launch colour "
            f"{'#%02X%02X%02X' % got if len(got) == 3 else got}, and "
            f"{KAYA_IDENTITY_MANIFEST} declares {LAUNCH_BG}")
    head = LAUNCH_ART[:24]
    if head[:8] != b"\x89PNG\r\n\x1a\n":
        die(f"run-sim: the launch arm produced no PNG from "
            f"{LAUNCH_IMAGE_REL}, so the catalog's rendition is held to "
            f"nothing")
    w, h = struct.unpack(">II", head[16:24])
    if (image.get("PixelWidth"), image.get("PixelHeight")) != (w, h):
        die(f"run-sim: {LAUNCH_CAR} carries a launch picture "
            f"{image.get('PixelWidth')}x{image.get('PixelHeight')} and "
            f"the arm drew {w}x{h} from {LAUNCH_IMAGE_REL}")
    if image.get("RenditionName") != pathlib.Path(LAUNCH_IMAGE_REL).name:
        die(f"run-sim: {LAUNCH_CAR} carries the launch picture "
            f"{image.get('RenditionName')!r}, and "
            f"{KAYA_IDENTITY_MANIFEST} declares {LAUNCH_IMAGE_REL}")
    print(f"launch: {LAUNCH_CAR.relative_to(ROOT)} carries {LAUNCH_BG} "
          f"and {pathlib.Path(LAUNCH_IMAGE_REL).name} at {w}x{h}")


build_launch_catalog()
launch_catalog_verify()

# THE ASSET ROOT, INTO EVERY BUNDLE: staging and PACKAGING are the same
# act here (docs/assets-plan.md A4's iOS row and A5.3). NO
# KAYA_ASSET_DIR: the core asks `Bundle.main` first
# (crates/kaya/src/assets.rs, route 2), so a bundle copy that stops
# happening gets the core's miss sentence rather than a stale file. THE
# WHOLE ROOT (A5.1), and ONE FILE UNDER IT IS DERIVED, never committed.
if run([sys.executable, str(ROOT / "tools/gen-market.py"),
        "--ensure"]).returncode != 0:
    print("run-sim: python3 tools/gen-market.py --ensure failed — the "
          "market", file=sys.stderr)
    print("  family's transactions.csv is derived, so every bundle this "
          "lane", file=sys.stderr)
    print("  assembles would carry an incomplete asset root",
          file=sys.stderr)
    sys.exit(1)
ASSET_SRC = ROOT / "guests/assets"
if not ASSET_SRC.is_dir():
    die(f"run-sim: the asset root {ASSET_SRC} is missing — every bundle "
        f"this lane assembles carries it, and a guest calling asset() "
        f"would get the core's miss sentence on every leg")


def verify_bundle_assets(src, dst, leg):
    """What arrived is what was sent, by hash: the local copy cannot
    half-land the way a push over adb can, but it CAN copy a stale tree
    if the destination was not cleared."""
    def digest(f):
        return hashlib.sha256(f.read_bytes()).hexdigest()
    here = {f.relative_to(src).as_posix(): digest(f)
            for f in sorted(src.rglob("*")) if f.is_file()}
    there = {f.relative_to(dst).as_posix(): digest(f)
             for f in sorted(dst.rglob("*")) if f.is_file()}
    if not here:
        die(f"run-sim: the tree's asset root is empty, so the {leg} "
            f"bundle's copy would agree with anything")
    bad = [f"  {n}: " + ("never arrived" if n not in there
                         else f"is {there[n][:12]}, the tree has {h[:12]}")
           for n, h in sorted(here.items()) if there.get(n) != h]
    bad += [f"  {n}: is in the bundle and not in the tree"
            for n in sorted(set(there) - set(here))]
    if bad:
        print(f"run-sim: the {leg} bundle's asset root does not match the "
              f"tree:", file=sys.stderr)
        print("\n".join(bad), file=sys.stderr)
        sys.exit(1)


def make_bundle(name, bundle_id, executable_path, identity="", session=False,
                landscape=False):
    """One .app: Info.plist from the template, the asset root, the
    executable. A non-empty `identity` puts the declared identity into
    THIS bundle — OPT-IN AND NOT GLOBAL: `expect_app_icon` reads this
    artifact and holds it equal to what the guest declared over the
    wire, so a bundle carrying an identity its guest never declared
    would let the read report one for an app with no declaration."""
    app = BUNDLES / f"{name}.app"
    shutil.rmtree(app, ignore_errors=True)
    app.mkdir(parents=True)
    icon_base = ""
    if identity:
        # THE ICON FAMILY, THROUGH THE GENERATOR'S iOS ARM
        # (tools/lib/packaging/ios.py, docs/packaging-plan.md P6): the 1x
        # file is the declaration's own bytes and @2x/@3x are RENDERED at
        # the sizes the Home Screen draws.
        icon_base = packaging_ios.write_icon_family(ROOT, app)
    tpl = (ROOT / "tools/ios/Info.plist.in").read_text(encoding="utf-8")
    # The icon file name carries its extension in the bundle and NOT in
    # CFBundleIconFiles: iOS matches the entry by BASE NAME, which lets
    # one entry stand for the @2x/@3x family.
    # `identity` is a guest's own declaration (packaging/identity.py APPS)
    # when it names one, else the default's.
    shown_name = (app_identity.load(ROOT, identity).name if identity.endswith(".toml")
                  else IDENTITY_NAME)
    block = "" if not icon_base else (
        "<key>CFBundleDisplayName</key>\n"
        f"    <string>{shown_name}</string>\n"
        "    <key>CFBundleIcons</key>\n"
        "    <dict>\n"
        "        <key>CFBundlePrimaryIcon</key>\n"
        "        <dict>\n"
        "            <key>CFBundleIconFiles</key>\n"
        "            <array>\n"
        f"                <string>{icon_base}</string>\n"
        "            </array>\n"
        "        </dict>\n"
        "    </dict>")
    # THE LAUNCH SLOT IS NOT OPT-IN the way the identity block is: the
    # icon block is per-bundle so `expect_app_icon` cannot read an
    # identity its guest never declared, and the slot has no wire half
    # and no observation to make vacuous (docs/tasks-s2-plan.md T4).
    shutil.copy2(LAUNCH_CAR, app / "Assets.car")
    launch = ("<dict>\n"
              "        <key>UIColorName</key>\n"
              f"        <string>{LAUNCH_COLOR_NAME}</string>\n"
              "        <key>UIImageName</key>\n"
              f"        <string>{LAUNCH_IMAGE_NAME}</string>\n"
              "    </dict>")
    # THE APP-LINK SCHEME, from tools/ONE manifest reader (L1). NOT
    # opt-in like the identity block: a scheme has no wire half and no
    # observation to make vacuous, and every bundle in this lane is the
    # same app.
    declared = app_identity.load(ROOT)
    url_types = ("<array><dict>\n"
                 "        <key>CFBundleURLName</key>\n"
                 f"        <string>{declared.id}.link</string>\n"
                 "        <key>CFBundleURLSchemes</key>\n"
                 f"        <array><string>{declared.scheme}</string></array>\n"
                 "    </dict></array>")
    plist = (tpl.replace("@EXECUTABLE@", name).replace("@BUNDLE_ID@", bundle_id)
             .replace("@NAME@", name).replace("@IDENTITY@", block)
             .replace("@URLTYPES@", url_types)
             .replace("@LAUNCH@", launch)
             .replace("@MEDIA@", "<key>UIBackgroundModes</key>\n"
                      "    <array><string>audio</string></array>" if session else ""))
    if landscape:
        # A LANDSCAPE LEG'S BUNDLE IS PINNED THE OTHER WAY, one orientation
        # still (tools/check-staging.py), so its geometry is no more the
        # device's than the portrait bundle's (docs/safe-area-plan.md §5.4).
        plist = plist.replace("<string>UIInterfaceOrientationPortrait</string>",
                              "<string>UIInterfaceOrientationLandscapeLeft</string>")
    (app / "Info.plist").write_text(plist, encoding="utf-8")
    # PARSED BACK, because the template is TEXT and a plist iOS cannot
    # read is a bundle that fails at INSTALL with the reason on the
    # simulator's side of the fence. Measured 2026-09-07: an XML comment
    # may not carry a double hyphen, and one quoted in the launch slot's
    # own comment made every bundle in this lane malformed.
    # plistlib takes stray text inside a dict that the simulator refuses
    # (measured 2026-09-30, an unsubstituted @MEDIA@), so leftovers are named.
    left = sorted(set(re.findall(r"@[A-Z_]+@", (app / "Info.plist").read_text(encoding="utf-8"))))
    if left:
        die(f"run-sim: the {name} bundle's Info.plist leaves {left} unsubstituted "
            f"— every placeholder in tools/ios/Info.plist.in needs a replace here")
    try:
        plistlib.loads((app / "Info.plist").read_bytes())
    except Exception as exc:                              # noqa: BLE001
        die(f"run-sim: the {name} bundle's Info.plist is not well-formed "
            f"({exc}) — tools/ios/Info.plist.in is a TEXT template and "
            f"something it or make_bundle wrote is not XML")
    shutil.copytree(ASSET_SRC, app / "assets")
    verify_bundle_assets(ASSET_SRC, app / "assets", name)
    shutil.copy2(executable_path, app / name)
    return app


# A pool of dedicated simulators (kaya-sim-0..N-1, KAYA_IOS_SIMS wide);
# devices are created on first use, stay booted across runs, and never
# touch the user's own. One iPad alongside for one reason: the phone
# pool is ALWAYS a compact horizontal size class, so nothing else in
# this lane observes the regular-width lowering.
POOL = int(os.environ.get("KAYA_IOS_SIMS", "3"))
UDIDS = []
PAD_UDID = ""


def device_of(name, dtype, runtime):
    """Resolve a pool device by name, RECREATING it if its type has
    drifted: a device created under a different selector or Xcode keeps
    its old type forever, so the pool silently goes heterogeneous. For
    the iPad it is worse than flaky — a stale kaya-sim-pad of the wrong
    type makes the form-factor gate VACUOUS while still reporting
    PASS."""
    listing = out_of(["xcrun", "simctl", "list", "devices"])
    udid = ""
    for line in listing.splitlines():
        if f"{name} (" in line:
            m = re.search(r"[0-9A-F-]{36}", line)
            udid = m.group(0) if m else ""
            break
    if udid:
        devices = json.loads(
            out_of(["xcrun", "simctl", "list", "devices", "-j"]) or "{}")
        have = ""
        for devs in devices.get("devices", {}).values():
            for x in devs:
                if x.get("udid") == udid:
                    have = x.get("deviceTypeIdentifier", "")
        if have != dtype:
            print(f"recreating {name}: type drifted ({have} != {dtype})",
                  file=sys.stderr)
            run(["xcrun", "simctl", "delete", udid],
                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            udid = ""
    if not udid:
        udid = out_of(["xcrun", "simctl", "create", name, dtype,
                       runtime]).strip()
    return udid


def boot_pool():
    global PAD_UDID
    # simctl lists device types NEWEST FIRST, so `head -1` is the
    # newest and `tail -1` the oldest. The phone selector below says
    # "newest" and takes the tail, which resolves to an iPhone 11 Pro —
    # a real (pre-existing) mismatch between its comment and its
    # behavior. Left alone deliberately: changing the phone changes the
    # screen size every geometry expectation in this lane was frozen
    # against, so it wants its own slice with a full iOS re-validation.
    # Do not copy the tail idiom.
    types = out_of(["xcrun", "simctl", "list", "devicetypes"])
    phone_lines = [ln for ln in types.splitlines()
                   if re.search(r"iPhone [0-9]+ Pro \(", ln)]
    m = (re.search(r"com.apple.CoreSimulator.SimDeviceType[^)]*",
                   phone_lines[-1]) if phone_lines else None)
    dtype = m.group(0) if m else ""
    # Large iPad Pro: unambiguously a regular width in full screen. The
    # trailing `(com` keeps the "(16GB)" memory variants out.
    pad_lines = [ln for ln in types.splitlines()
                 if re.search(r"iPad Pro [0-9]+-inch \(M[0-9]+\) \(com", ln)]
    m = (re.search(r"com.apple.CoreSimulator.SimDeviceType[^)]*",
                   pad_lines[0]) if pad_lines else None)
    pad_dtype = m.group(0) if m else ""
    m = re.search(r"com.apple.CoreSimulator.SimRuntime.iOS[0-9-]+",
                  out_of(["xcrun", "simctl", "list", "runtimes"]))
    runtime = m.group(0) if m else ""
    if not dtype or not runtime:
        die("no iPhone device type / iOS runtime; install one in Xcode")
    if not pad_dtype:
        die("no M-series iPad Pro device type; install one in Xcode")
    for i in range(POOL):
        udid = device_of(f"kaya-sim-{i}", dtype, runtime)
        run(["xcrun", "simctl", "boot", udid], stderr=subprocess.DEVNULL)
        UDIDS.append(udid)
    PAD_UDID = device_of("kaya-sim-pad", pad_dtype, runtime)
    run(["xcrun", "simctl", "boot", PAD_UDID], stderr=subprocess.DEVNULL)
    for udid in [*UDIDS, PAD_UDID]:
        # Bounded: bootstatus blocks forever on a wedged device.
        if run(["timeout", "180", "xcrun", "simctl", "bootstatus", udid,
                "-b"], stdout=subprocess.DEVNULL).returncode != 0:
            die(f"simulator {udid} did not boot within 180s")


# ------------------------------------------------------------ recording
# Recording mode (KAYA_RECORD=1): ONE suite-long recording per
# simulator — per-leg start/stop WEDGES, because a stopped recording's
# device-side session lingers and later recorders fail with "Host
# recording is already in progress". recordVideo's own clock is
# unrecoverable from either end, so a per-device FIDUCIAL (an appearance
# flip, stamped when the flip is VISIBLE) anchors film time to wall
# time, and the flip is read as an EDGE, never an absolute level
# (docs/traps.md's recording-mode entry carries the YAVG numbers).
REC_ROOT = ROOT / "target/recordings/ios"
REC_RUN = ""
# The film's pixels lag the harness transcript by 266-280 ms, measured over
# five alert transitions of one leg with no drift across the film, and a
# dismissed alert is on film for only ~90 ms before the next one, so the
# bias sits just past the measured spread; every step's still is sampled
# this late (docs/measurements/ios-recording-alignment-2026-09-21.md).
REC_LAG_MS = 300
# The two fiducials must agree: the anchor is taken from the dark edge, and
# the light edge predicted from it must land within this of the film's own.
# Measured 53, 129 and 82 ms on three films (the marks are stamped by a
# 200 ms screenshot poll); a wider disagreement means the anchor is wrong
# and every still would be a lie.
REC_FIDUCIAL_TOL_MS = 400
REC_PIDS = []
T_MARKS = {}
L_MARKS = {}
REC_DIRS = {}


def _recording_probe(argv):
    # docs/traps.md: an exclusive-leg rename changed ffprobe's log level.
    try:
        got = subprocess.run(argv, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                             timeout=15, check=False, **TEXT)
    except (OSError, subprocess.TimeoutExpired) as error:
        die(f"recording: {argv!r} could not finish: {error}")
    if got.returncode:
        die(f"recording: {argv!r} exited {got.returncode}: {got.stderr.strip()}")
    return got.stdout


def _luma_of(png):
    got = _recording_probe(["ffprobe", "-v", "error", "-f", "lavfi",
                  f"movie={png},signalstats", "-show_entries",
                  "frame_tags=lavfi.signalstats.YAVG", "-of", "csv=p=0"])
    first = got.splitlines()[0] if got.splitlines() else ""
    if not first.split(".")[0].isdigit():
        die(f"recording: ffprobe returned no numeric luma for {png}: {got!r}")
    return int(first.split(".")[0])


def _await_flip(udid, base, down, rec_i):
    probe = REC_ROOT / ".flip-probe.png"
    for _ in range(50):
        run(["xcrun", "simctl", "io", udid, "screenshot", str(probe)],
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        luma = _luma_of(probe)
        if luma is not None and (
                luma <= base - 25 if down else luma >= base + 25):
            return True
        time.sleep(0.2)
    word = "dark" if down else "light"
    print(f"recording: {word} fiducial never rendered on device {rec_i} "
          f"(base {base})", file=sys.stderr)
    return False


def rec_suite_start(retry=False):
    global REC_RUN
    if not os.environ.get("KAYA_RECORD"):
        return
    if not (shutil.which("ffmpeg") and shutil.which("ffprobe")):
        die("recording mode needs ffmpeg/ffprobe — run inside nix develop")
    if run([str(ROOT / "tools/harness-extract.sh"),
            "--selftest"]).returncode != 0:
        sys.exit(1)
    # The fiducial agreement check, watched refusing before a film exists.
    over = fiducial_disagreement(8220, 8220 + REC_FIDUCIAL_TOL_MS + 1)
    within = fiducial_disagreement(8220, 8167)
    if not (over > REC_FIDUCIAL_TOL_MS and within <= REC_FIDUCIAL_TOL_MS
            and fiducial_disagreement(8220, None) is None):
        die("recording: the fiducial agreement check did not refuse a "
            f"disagreement over {REC_FIDUCIAL_TOL_MS}ms")
    print(f"recording: fiducial agreement check watched refusing {over}ms "
          f"and admitting {within}ms")
    REC_ROOT.mkdir(parents=True, exist_ok=True)
    # A STAMP rather than a wipe: `run-sim.py swift` must not delete
    # the rust-swiftui suite's films.
    REC_RUN = f"{os.getpid()}-{int(time.time())}"
    for stale in REC_ROOT.iterdir():
        if stale.is_dir() and not (stale / "run").is_file():
            shutil.rmtree(stale, ignore_errors=True)
    REC_PIDS.clear()
    for i, udid in enumerate(UDIDS):
        log = open(REC_ROOT / f"rec-{i}.log", "w", encoding="utf-8")
        p = subprocess.Popen(
            ["xcrun", "simctl", "io", udid, "recordVideo", "--codec",
             "h264", "--force", str(REC_ROOT / f"suite-{i}.mov")],
            stdout=log, stderr=log)
        REC_PIDS.append(p)
    time.sleep(2)
    wedged = any("already in progress" in
                 (REC_ROOT / f"rec-{i}.log").read_text(encoding="utf-8",
                                                       errors="replace")
                 for i in range(len(UDIDS))
                 if (REC_ROOT / f"rec-{i}.log").is_file())
    if wedged and not retry:
        # A killed prior run orphans host-side recording sessions.
        print("recording: stale simctl sessions; resetting "
              "CoreSimulatorService and retrying")
        xcuidrive_stop_all()
        for p in REC_PIDS:
            p.kill()
        run(["killall", "-9",
             "com.apple.CoreSimulator.CoreSimulatorService"],
            stderr=subprocess.DEVNULL)
        time.sleep(3)
        UDIDS.clear()
        boot_pool()
        xcuidrive_launch_all()
        xcuidrive_join()
        rec_suite_start(retry=True)
        return
    if wedged:
        die("recording: sessions still wedged after a service reset; "
            "giving up")
    # simctl announces capture in its own log ("Recording started") and
    # the output file stays ZERO bytes until finalize; flipping the
    # fiducial before the announcement films neither edge.
    for i in range(len(UDIDS)):
        for tries in range(76):
            text = (REC_ROOT / f"rec-{i}.log").read_text(
                encoding="utf-8", errors="replace")
            if "Recording started" in text:
                break
            if tries == 75:
                die(f"recording: recorder {i} never announced "
                    f"'Recording started'")
            time.sleep(0.4)
    # The pool's appearance is whatever the previous run left behind,
    # and a drop edge cannot fire from a dark base: normalize to light
    # first; this pre-flip is never stamped.
    for udid in UDIDS:
        run(["xcrun", "simctl", "ui", udid, "appearance", "light"])
    time.sleep(2)
    probe = REC_ROOT / ".flip-probe.png"
    for i, udid in enumerate(UDIDS):
        run(["xcrun", "simctl", "io", udid, "screenshot", str(probe)],
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        base = _luma_of(probe)
        run(["xcrun", "simctl", "ui", udid, "appearance", "dark"])
        if not _await_flip(udid, base, down=True, rec_i=i):
            sys.exit(1)
        T_MARKS[i] = now_ms()
        (REC_ROOT / f"t_mark-{i}").write_text(f"{T_MARKS[i]}\n",
                                              encoding="utf-8")
    # The flip BACK is a second fiducial: a recorder that attaches
    # mid-flip produces a film that OPENS dark, so the dark EDGE is not
    # in it at all. With both edges stamped, extraction anchors on
    # whichever edge the film contains.
    for i, udid in enumerate(UDIDS):
        run(["xcrun", "simctl", "io", udid, "screenshot", str(probe)],
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        base = _luma_of(probe)
        run(["xcrun", "simctl", "ui", udid, "appearance", "light"])
        if not _await_flip(udid, base, down=False, rec_i=i):
            sys.exit(1)
        L_MARKS[i] = now_ms()
        (REC_ROOT / f"l_mark-{i}").write_text(f"{L_MARKS[i]}\n",
                                              encoding="utf-8")
    time.sleep(1)
    probe.unlink(missing_ok=True)


def _film_edge_ms(movie, down):
    """The first frame whose average luma steps by 25 in the wanted
    direction; its presentation time in ms is the fiducial edge."""
    got = _recording_probe(["ffprobe", "-v", "error", "-f", "lavfi",
                  f"movie={movie},select=eq(n\\,0)+gt(scene\\,0.3),signalstats",
                  "-show_entries",
                  "frame=pts_time:frame_tags=lavfi.signalstats.YAVG",
                  "-of", "csv=p=0"])
    prev = None
    for line in got.splitlines():
        parts = line.strip().split(",")
        if len(parts) < 2:
            continue
        try:
            pts, luma = float(parts[0]), float(parts[1])
        except ValueError:
            continue
        if prev is not None and (luma <= prev - 25 if down
                                 else luma >= prev + 25):
            return int(pts * 1000)
        prev = luma
    return None


def fiducial_disagreement(predicted_ms, film_ms):
    """How far the second fiducial's film edge sits from where the anchor
    put it; None when the film has no such edge to compare."""
    if film_ms is None:
        return None
    return abs(predicted_ms - film_ms)


def rec_suite_stop():
    if not os.environ.get("KAYA_RECORD"):
        return True
    # simctl itself must receive the SIGINT to finalize each file, and
    # the xcrun wrapper does not forward signals — hit the children
    # first, then the wrapper, bounded.
    for p in REC_PIDS:
        run(["pkill", "-INT", "-P", str(p.pid)], stderr=subprocess.DEVNULL)
        try:
            p.send_signal(signal.SIGINT)
        except OSError:
            print("recording: a recorder was already gone", file=sys.stderr)
    for p in REC_PIDS:
        try:
            p.wait(timeout=20)
        except subprocess.TimeoutExpired:
            p.kill()
    anchors = {}
    for i in range(len(UDIDS)):
        movie = REC_ROOT / f"suite-{i}.mov"
        t_flip = _film_edge_ms(movie, down=True)
        if t_flip is not None:
            anchors[i] = T_MARKS[i] - t_flip
        else:
            t_flip = _film_edge_ms(movie, down=False)
            if t_flip is None:
                print(f"recording: no fiducial edge in suite-{i}.mov")
                return False
            anchors[i] = L_MARKS[i] - t_flip
        (REC_ROOT / f"anchor-{i}").write_text(f"{anchors[i]}\n",
                                              encoding="utf-8")
        # The anchor is checked against the OTHER edge before any still
        # is cut from it: the light mark predicts a film time, the film
        # has its own, and they must agree.
        light_film = _film_edge_ms(movie, down=False)
        gap = fiducial_disagreement(L_MARKS[i] - anchors[i], light_film)
        if gap is None:
            print(f"recording: suite-{i}.mov has no light edge to check the "
                  f"anchor against (dark edge at {t_flip}ms)")
        else:
            print(f"recording: suite-{i}.mov fiducials {gap}ms apart "
                  f"(light edge predicted {L_MARKS[i] - anchors[i]}ms, "
                  f"filmed {light_film}ms; tolerance {REC_FIDUCIAL_TOL_MS})")
            if gap > REC_FIDUCIAL_TOL_MS:
                print(f"recording: suite-{i}.mov's anchor disagrees with its "
                      f"second fiducial by {gap}ms — no still is cut from an "
                      f"anchor the film contradicts", file=sys.stderr)
                return False
    failed = False
    threads = []
    results = {}

    def _extract(dirp, slot):
        log = dirp / "extract.log"
        with open(log, "w", encoding="utf-8") as lf:
            rc = run([str(ROOT / "tools/harness-extract.sh"),
                      str(REC_ROOT / f"suite-{slot}.mov"),
                      str(dirp / "leg.log"), str(anchors[slot]),
                      str(dirp / "steps")],
                     env=dict(os.environ, KAYA_EXTRACT_LAG_MS=str(REC_LAG_MS)),
                     stdout=lf, stderr=subprocess.STDOUT).returncode
        results[dirp] = rc == 0

    for dirp in REC_ROOT.iterdir():
        if not (dirp / "leg.log").is_file():
            continue
        if (dirp / "run").read_text(encoding="utf-8").strip() != REC_RUN:
            continue
        slot_text = ((dirp / "sim").read_text(encoding="utf-8").strip()
                     if (dirp / "sim").is_file() else "0")
        t = threading.Thread(target=_extract,
                             args=(dirp, int(slot_text or "0")))
        t.start()
        threads.append(t)
    for t in threads:
        t.join()
    for dirp, ok in sorted(results.items()):
        log = dirp / "extract.log"
        if log.is_file():
            print(log.read_text(encoding="utf-8", errors="replace"),
                  end="")
        if not ok:
            failed = True
    if failed:
        print("recording: extraction failures above")
        return False
    return True


def rec_start(name, slot):
    # The pad is NOT filmed: the fiducial scheme indexes films by
    # phone-pool slot and the pad has none.
    if not os.environ.get("KAYA_RECORD") or slot == "pad":
        return
    rec_dir = REC_ROOT / name
    rec_dir.mkdir(parents=True, exist_ok=True)
    (rec_dir / "sim").write_text(f"{slot}\n", encoding="utf-8")
    (rec_dir / "run").write_text(f"{REC_RUN}\n", encoding="utf-8")
    REC_DIRS[name] = rec_dir


def rec_finish(name, out):
    if not os.environ.get("KAYA_RECORD") or name not in REC_DIRS:
        return
    (REC_DIRS[name] / "leg.log").write_text(out + "\n", encoding="utf-8")


# ------------------------------------------------------------ clipboard
# THE CLIPBOARD SCENE'S FOREIGN SIDE, ON THE HOST: iOS has no child
# processes, so the interpreter cannot run the foreign tools the mac arm
# runs. Both directions are a SPAWNED PROCESS on the device, never a
# simctl pasteboard tool, and the macOS pasteboard is never in the path
# (docs/clipboard-plan.md §8).



def clip_decode(b64):
    return base64.b64decode(b64)


def clip_encode(data):
    return base64.b64encode(data).decode()


def clip_press(udid):
    """Answer the per-clip paste prompt, or report there was none — an
    own-content read never raises one, so "none" is an answer. Pressed
    until the press verb FAILS (nothing carries the label), because the
    alert leaving the screen is the only proof a tap landed. None means
    the alert never left; the caller carries the sentence to the guest.
    The press is the driver's, on SpringBoard's tree — the one that is
    always readable while the app's own blocked read holds the alert
    (docs/clipboard-plan.md §8 finding 2)."""
    did = False
    for _ in range(6):
        ok, _body = xcuidrive(udid, "press Allow Paste", timeout=20)
        if not ok:
            return "pressed" if did else "none"
        did = True
        # A PRESS AGAIN ONLY ONCE THE ALERT HAS HAD TIME TO GO: a second
        # press while it animates away taps its old frame, which lands on
        # the app under it (the richdoc leg's "red" button, measured
        # 2026-11-11; docs/traps.md, the paste alert's second press).
        deadline = time.monotonic() + 2.0
        while time.monotonic() < deadline:
            if not (xcuidrive(udid, "sb_find Allow Paste", timeout=20)[0]
                    or xcuidrive(udid, "find Allow Paste", timeout=20)[0]):
                return "pressed"
            time.sleep(0.2)
    return None


def clip_seed(udid, kind, b64, legs_dir):
    """Put content on the device clipboard FROM OUTSIDE the guest: the
    resident driver writes it, as another principal. THE WRITER IS
    ALIVE FOR THE WHOLE LANE by construction — the pasteboard daemon
    serves item DATA by fetching it from the setter, and a writer that
    exits at once left a reader empty 1-in-5 (docs/clipboard-plan.md
    §8 finding 6); the spawned holder processes, their release files
    and their census that this replaced are gone with the need."""
    if kind in ("text", "html"):
        payload = b64
    elif kind == "image":
        path = pathlib.Path(clip_decode(b64).decode("utf-8", "replace"))
        if not path.is_file():
            return None, f"the image seed's file is missing: {path}"
        payload = clip_encode(path.read_bytes())
    elif kind == "files":
        path = pathlib.Path(clip_decode(b64).decode("utf-8", "replace"))
        if not path.is_file():
            return None, f"the files seed's file is missing: {path}"
        payload = b64
    else:
        return None, f"clipboard_seed cannot write {kind} from outside " \
                     f"the app"
    ok, body = xcuidrive(udid, f"pb_write {kind} {payload}")
    if not ok:
        return None, f"the driver refused the {kind} seed on {udid}: {body}"
    if "types=" not in body:
        return None, f"the {kind} seed never reported its write on {udid}"
    return "ok", ""


def clip_read(udid, kind_b64, legs_dir):
    """Read the device clipboard back FROM OUTSIDE the guest, in one
    representation, answering what expect_clipboard compares. The
    driver reads it off its own test thread and presses the paste
    prompt itself (a foreign clip prompts per clip, §8 finding 2), so
    the read and its remedy no longer race across two processes."""
    kind = clip_decode(kind_b64).decode("utf-8", "replace")
    if not kind:
        return None, "clip_read needs a kind"
    ok, body = xcuidrive(udid, f"pb_read {kind}", timeout=40)
    if not ok:
        return None, body
    # THE MISSING LINE IS THE DIAGNOSIS: a kind the board does not
    # carry still prints an EMPTY `S b64=`; no line at all means the
    # read never returned — an unanswered prompt, not an empty board.
    m = re.search(r"^S b64=(.*)$", body, re.M)
    if m is None:
        tm = re.search(r"^S types=.*$", body, re.M)
        return None, (f"the {kind} read returned no data line; the "
                      f"board offered {tm.group(0) if tm else ''}")
    b64 = m.group(1)
    if kind == "image":
        # TWO OF APPLE'S TOOLS, the mac arm's own answer: sips reports
        # the DECODED SIZE. WxH rather than a byte count, because every
        # host re-encodes freely.
        if not b64:
            return "", ""
        png = legs_dir / f"clipread-{udid}.png"
        png.write_bytes(clip_decode(b64))
        sized = out_of(["sips", "-g", "pixelWidth", "-g", "pixelHeight",
                        str(png)])
        size = dict(re.findall(r"^\s+(pixelWidth|pixelHeight):\s*(\d+)",
                               sized, re.M))
        answer = (f"{size['pixelWidth']}x{size['pixelHeight']}"
                  if len(size) == 2 else "")
        return clip_encode(answer.encode()), ""
    if kind == "files":
        # BASENAMES, never paths: the expected string is compared byte
        # for byte across lanes whose containers are at different
        # paths.
        names = []
        for line in clip_decode(b64).decode("utf-8",
                                            "replace").splitlines():
            if line:
                parsed = urllib.parse.urlparse(line)
                names.append(os.path.basename(
                    urllib.parse.unquote(parsed.path.rstrip("/"))))
        return clip_encode("\n".join(names).encode()), ""
    # text, html and any custom id ARE their own answer.
    return b64, ""


def clip_relay_check(a, b):
    """THE DEVICE PASTEBOARD IS NOT ALWAYS THE DEVICE'S: Simulator.app's
    Automatically Sync Pasteboard relays the macOS pasteboard into and
    out of every booted simulator (measured 2026-08-03: a host-side
    copy replaced a booted device's clip in 260ms). So MEASURE isolation
    before any leg: two devices, two different clips, each keeping its
    own — types only, which is prompt-free (§8 finding 2). Through the
    two devices' drivers, which are up before this runs."""
    xcuidrive(a, f"pb_write html {clip_encode(b'<b>kaya relay check</b>')}")
    xcuidrive(b, f"pb_write text {clip_encode(b'kaya relay check')}")
    seen_a = seen_b = ""
    for _ in range(3):
        time.sleep(1)
        ok_a, seen_a = xcuidrive(a, "pb_types")
        ok_b, seen_b = xcuidrive(b, "pb_types")
        if not ok_a or not ok_b:
            seen_a = seen_a if ok_a else ""
            seen_b = seen_b if ok_b else ""
            continue
        shared = ("public.html" not in seen_a) or ("public.html" in seen_b)
        if not shared:
            continue
        print("the simulator clipboards are NOT separate boards:",
              file=sys.stderr)
        print(f"  {a} offers {seen_a}", file=sys.stderr)
        print(f"  {b} offers {seen_b}", file=sys.stderr)
        print("Simulator.app is relaying the macOS pasteboard into every "
              "booted", file=sys.stderr)
        print("simulator (Edit > Automatically Sync Pasteboard, on by "
              "default).", file=sys.stderr)
        print("The clipboard legs cannot run against a board the mac lane",
              file=sys.stderr)
        print("rewrites throughout the matrix. Quit Simulator.app — this "
              "lane", file=sys.stderr)
        print("boots its devices headless with simctl and never needs it "
              "— or", file=sys.stderr)
        print("turn that menu item off, or run", file=sys.stderr)
        print("  defaults write com.apple.iphonesimulator "
              "PasteboardAutomaticSync -bool NO", file=sys.stderr)
        print("and RELAUNCH it: a running Simulator.app reads that pref "
              "only at", file=sys.stderr)
        print("launch. Then re-run.", file=sys.stderr)
        return False
    if not seen_a or not seen_b:
        print(f"the relay check could not read a clipboard on {a} / {b}",
              file=sys.stderr)
        return False
    return True

# --------------------------------------------------------------- picker
# THE FIRST PICKER A DEVICE SHOWS AFTER A BOOT OPENS IN THE WRONG
# DIRECTORY (docs/traps.md): the app's reveal races DocumentManager's
# own default-location strategy, and whichever lands LAST wins
# (measured 2026-08-03: first picker on boot lands at the ROOT every
# time; any picker after that at the asked-for directory). So WARM THE
# STACK before any leg with the system's own Files app; the device says
# when it is done — com.apple.FileProvider carries no pid until
# something on that boot has used the document stack.

def doc_daemon_pid(udid):
    got = out_of(["xcrun", "simctl", "spawn", udid, "launchctl", "list"])
    for line in got.splitlines():
        parts = line.rstrip("\n").split("\t")
        if (len(parts) >= 3 and parts[2] == "com.apple.FileProvider"
                and parts[0].isdigit()):
            return parts[0]
    return ""


def picker_warm(udid):
    if doc_daemon_pid(udid):
        return True
    if run(["timeout", "60", "xcrun", "simctl", "launch", udid,
            "com.apple.DocumentsApp"], stdout=subprocess.DEVNULL,
           stderr=subprocess.DEVNULL).returncode != 0:
        print(f"the stock Files app would not launch on {udid} — this "
              f"lane warms the", file=sys.stderr)
        print("document stack with it so the filedialog scene's first "
              "picker opens", file=sys.stderr)
        print("where it was aimed (docs/traps.md). Check the runtime has",
              file=sys.stderr)
        print(f"com.apple.DocumentsApp: xcrun simctl listapps {udid}",
              file=sys.stderr)
        return False
    for _ in range(80):
        if doc_daemon_pid(udid):
            break
        time.sleep(0.25)
    if not doc_daemon_pid(udid):
        print(f"the file provider daemon never came up on {udid} after "
              f"launching Files", file=sys.stderr)
        return False
    # The daemon answering is the edge; the local-storage tree fills in
    # behind it. Measured: the resolution the picker waits on drops
    # 708ms -> 294ms across this pause.
    time.sleep(3)
    run(["timeout", "60", "xcrun", "simctl", "terminate", udid,
         "com.apple.DocumentsApp"], stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL)
    return True


def kaya_installed_apps(udid):
    listing = out_of(["timeout", "60", "xcrun", "simctl", "listapps",
                      udid])
    converted = subprocess.run(
        ["plutil", "-convert", "json", "-o", "-", "--", "-"],
        input=listing, stdout=subprocess.PIPE, check=False, **TEXT)
    try:
        apps = json.loads(converted.stdout)
    except ValueError:
        apps = None
    if not isinstance(apps, dict) or not apps:
        print(f"run-sim: could not census installed apps on {udid}",
              file=sys.stderr)
        return None
    return [b for b in sorted(apps) if b.startswith(KAYA_BUNDLE_PREFIX)]


def picker_cleanup(udid):
    bundles = kaya_installed_apps(udid)
    if bundles is None:
        return False
    removed = 0
    for bundle in bundles:
        if not bundle.startswith("dev.kaya."):
            print(f"run-sim: refusing to uninstall non-kaya app {bundle} "
                  f"from {udid}", file=sys.stderr)
            return False
        if run(["timeout", "60", "xcrun", "simctl", "uninstall", udid,
                bundle], stdout=subprocess.DEVNULL,
               stderr=subprocess.DEVNULL).returncode != 0:
            print(f"run-sim: could not uninstall prior-run app {bundle} "
                  f"from {udid}", file=sys.stderr)
            return False
        removed += 1
    remaining = kaya_installed_apps(udid)
    if remaining is None:
        return False
    if remaining:
        print(f"run-sim: prior-run kaya apps remain on {udid} after "
              f"cleanup:", file=sys.stderr)
        print("\n".join(remaining), file=sys.stderr)
        return False
    print(f"run-sim: removed {removed} prior-run kaya app(s) from {udid}")
    return True


# WHAT EACH ADMISSION CODE MEANS, said in the attempt line rather than
# left to a reader with the source open.
PROBE_CODES = {
    0: "admitted",
    75: "a measured stale LocalStorage export",
    76: "the export flow did not finish; no export-health verdict",
    1: "the probe itself could not run",
}
_probe_attempts = {}


def picker_export_probe(udid):
    """0 healthy, 75 the measured LocalStorage failure, 76 the flow that
    did not finish (not evidence of a stale export — the two
    read alike under matrix load, and the second erased a healthy
    device twice, 2026-09-01), 1 otherwise.

    EVERY ATTEMPT PRINTS ITS OWN TIME AND CODE: the caller reports one
    elapsed and the LAST code for the whole admission, and the ledger's
    admission WATCH could not tell a single 77s probe from two fast
    ones (docs/deferred.md, the LocalStorage-admission entry).
    """

    def attempt():
        # FAULT INJECTION, by hand only, the reseed path's affordance one
        # code over (KAYA_IOS_RESEED_TEST): the slow-flow answer with no
        # wait in front of it, so the second attempt AND the refusal that
        # follows two of them can be watched rather than trusted.
        if os.environ.get("KAYA_IOS_SLOW_PROBE_TEST") == udid:
            print(f"run-sim: KAYA_IOS_SLOW_PROBE_TEST — answering the "
                  f"export probe on {udid} with the slow-flow code",
                  file=sys.stderr)
            return 76
        probe_name = f"kaya-export-preflight-{os.getpid()}-{now_ms()}"
        run(["timeout", "60", "xcrun", "simctl", "terminate", udid,
             EXPORT_PROBE_BUNDLE], stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL)
        installed = subprocess.run(
            ["timeout", "60", "xcrun", "simctl", "install", udid, EXPORT_PROBE_APP],
            stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, check=False, **TEXT)
        if installed.returncode != 0:
            # The simulator's own reason rides the sentence: a malformed
            # Info.plist and a missing bundle read the same without it.
            print(f"run-sim: the LocalStorage export probe would not install "
                  f"on {udid}: {installed.stderr.strip()[-300:]}", file=sys.stderr)
            return 1
        container = out_of(["timeout", "60", "xcrun", "simctl",
                            "get_app_container", udid, EXPORT_PROBE_BUNDLE,
                            "data"]).strip()
        if not container:
            print(f"run-sim: the LocalStorage export probe has no data "
                  f"container on {udid}", file=sys.stderr)
            return 1
        result_file = pathlib.Path(container) / \
            "Library/Caches/kaya-export-preflight-result"
        ready_file = pathlib.Path(container) / \
            "Library/Caches/kaya-export-preflight-ready"
        result_file.unlink(missing_ok=True)
        ready_file.unlink(missing_ok=True)
        started = time.strftime("%Y-%m-%d %H:%M:%S%z")
        launch = subprocess.run(
            ["timeout", "60", "xcrun", "simctl", "launch", udid,
             EXPORT_PROBE_BUNDLE],
            stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            env=dict(os.environ,
                     SIMCTL_CHILD_KAYA_EXPORT_NAME=probe_name),
            check=False, **TEXT)
        if launch.returncode != 0:
            print(f"run-sim: the LocalStorage export probe would not launch "
                  f"on {udid}: {launch.stdout}", file=sys.stderr)
            return 1
        pid = ""
        for line in reversed(launch.stdout.splitlines()):
            m = re.search(r":\s*([0-9]+)\s*$", line)
            if m:
                pid = m.group(1)
                break
        if not pid:
            print(f"run-sim: the LocalStorage export probe launch named no "
                  f"pid on {udid}: {launch.stdout}", file=sys.stderr)
            return 1
        for _ in range(240):
            if ready_file.is_file() and ready_file.stat().st_size:
                break
            time.sleep(0.25)
        if not (ready_file.is_file() and ready_file.stat().st_size):
            print(f"run-sim: the LocalStorage export probe never presented "
                  f"its picker on {udid} within 60s", file=sys.stderr)
            run(["timeout", "60", "xcrun", "simctl", "terminate", udid,
                 EXPORT_PROBE_BUNDLE], stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL)
            return 76
        # THE SHEET IS DRIVEN BY THE RESIDENT DRIVER, using the verbs the
        # legs use, so admission is the driver's first proof on every run.
        ok, drive_out = xcuidrive(udid, f"attach {EXPORT_PROBE_BUNDLE}")
        if ok:
            ok, drive_out = xcuidrive(udid, f"savename {probe_name}", timeout=90)
        if ok:
            ok, drive_out = xcuidrive(udid, "savepress", timeout=90)
        drive_rc = 0 if ok else 1
        result = ""
        # A drive that failed cannot finish the flow: a short grace for a
        # late result, not the full minute (two slow phones held the
        # admission join 99s past the builds, 2026-09-01).
        for _ in range(240 if drive_rc == 0 else 20):
            if result_file.is_file() and result_file.stat().st_size:
                result = result_file.read_text(
                    encoding="utf-8", errors="replace").splitlines()[0]
                break
            time.sleep(0.25)
        run(["timeout", "60", "xcrun", "simctl", "terminate", udid,
             EXPORT_PROBE_BUNDLE], stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL)
        if result == "ok":
            return 0
        if not result and drive_rc != 0:
            print(f"run-sim: the drive's last words on {udid}: "
                  + " | ".join(drive_out.strip().splitlines()[-3:]),
                  file=sys.stderr)
            # docs/traps.md: An iOS typing wait can succeed before its readiness disappears.
            print(f"run-sim: the LocalStorage export probe did not finish on "
                  f"{udid} (drive rc={drive_rc}); {PROBE_CODES[76]}",
                  file=sys.stderr)
            return 76
        logq = subprocess.run(
            ["timeout", "30", "xcrun", "simctl", "spawn", udid, "log",
             "show", "--style", "compact", "--start", started, "--predicate",
             'eventMessage CONTAINS "FP -1005" OR eventMessage CONTAINS '
             '"Index out of sync" OR eventMessage CONTAINS '
             '"didPickDocumentURLs called with nil or 0 URLS"'],
            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, check=False,
            **TEXT)
        system_log = (logq.stdout if logq.returncode == 0 else
                      f"log query failed with rc={logq.returncode}: "
                      f"{logq.stdout}")
        haystack = f"{result}:{system_log}"
        if (result == "empty" or "FP -1005" in haystack
                or "Index out of sync" in haystack
                or "didPickDocumentURLs called with nil or 0 URLS"
                in haystack):
            print(f"run-sim: LocalStorage export health failed on {udid} "
                  f"({result})", file=sys.stderr)
            if system_log:
                print(system_log, file=sys.stderr)
            return 75
        print(f"run-sim: LocalStorage export probe failed on {udid}",
              file=sys.stderr)
        print(f"  result={result or 'missing'} drive_rc={drive_rc} "
              f"drive={drive_out or '<empty>'}", file=sys.stderr)
        if system_log:
            print(system_log, file=sys.stderr)
        return 1

    _probe_attempts[udid] = _probe_attempts.get(udid, 0) + 1
    which = _probe_attempts[udid]
    started = time.monotonic()
    rc = attempt()
    print(f"run-sim: LocalStorage export attempt {which} on {udid}: "
          f"rc={rc} in {int(time.monotonic() - started)}s "
          f"({PROBE_CODES.get(rc, 'an unclassified code')})",
          file=sys.stderr, flush=True)
    return rc

def picker_reseed(udid):
    xcuidrive_stop(udid)
    run(["timeout", "60", "xcrun", "simctl", "shutdown", udid],
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    for argv, t in ((["xcrun", "simctl", "erase", udid], "180"),
                    (["xcrun", "simctl", "boot", udid], "60"),
                    (["xcrun", "simctl", "bootstatus", udid, "-b"],
                     "180")):
        if run(["timeout", t, *argv], stdout=subprocess.DEVNULL,
               stderr=subprocess.DEVNULL).returncode != 0:
            return False
    xcuidrive_start(udid)
    return _drive_results.get(udid, "").startswith("ready in")


def photo_library_stage(udid):
    """docs/photo-attach-plan.md §5: every picture a scene's `copy_asset`
    names goes into the phone's photo library before any leg, since the
    photo picker shows the library and no folder, and the newest photo is
    the one a phone's `file_choose` takes. Added on every run: a duplicate
    of the same bytes is still the newest photo, and the pool is never
    erased (docs/traps.md)."""
    names = sorted({name for steps in (ROOT / "tools/scenes").glob("*.steps")
                    for name in re.findall(r"^copy_asset (images/\S+)",
                                           steps.read_text(encoding="utf-8"), re.M)})
    for name in names:
        rc = run(["xcrun", "simctl", "addmedia", udid, str(ASSET_SRC / name)]).returncode
        if rc != 0:
            print(f"run-sim: could not add {name} to the photo library on "
                  f"{udid} (simctl addmedia exited {rc}); a photo picker "
                  f"there offers only the sample photos", file=sys.stderr)
            return False
        print(f"run-sim: added {name} to the photo library on {udid}",
              file=sys.stderr, flush=True)
    return True


def picker_prepare(udid):
    if not photo_library_stage(udid):
        return 1
    if not picker_cleanup(udid):
        return 1
    if not picker_warm(udid):
        return 1
    rc = picker_export_probe(udid)
    if rc == 76:
        # tools/check-steps.py holds this to one re-run on code 76.
        print(f"run-sim: re-probing {udid} after an incomplete export flow",
              file=sys.stderr)
        rc = picker_export_probe(udid)
    if rc == 0 and os.environ.get("KAYA_IOS_RESEED_TEST") == udid:
        # FAULT INJECTION, by hand only, so the recovery path that fires
        # once a month is exercised rather than trusted
        # (docs/xcuidrive-plan.md §5 step 6).
        print(f"run-sim: KAYA_IOS_RESEED_TEST — reseeding healthy {udid} "
              f"to exercise the recovery path", file=sys.stderr)
        rc = 75
    if rc == 0:
        return 0
    if rc != 75:
        return rc
    print(f"run-sim: reseeding {udid} after a stale LocalStorage export",
          file=sys.stderr)
    if not picker_reseed(udid) or not picker_warm(udid):
        return 1
    rc = picker_export_probe(udid)
    if rc == 76:
        print(f"run-sim: re-probing {udid} after an incomplete export flow on "
              f"the reseeded device", file=sys.stderr)
        rc = picker_export_probe(udid)
    if rc == 0:
        return 0
    if rc == 75:
        print(f"run-sim: LocalStorage export stayed unhealthy after "
              f"reseeding {udid} once", file=sys.stderr)
    return 1


# ------------------------------------------------------ simdrive watch
def clip_verb(udid, parts):
    """The clipboard verbs, dispatched off the request line's tokens.
    Returns (rc, body)."""
    verb = parts[0]
    if verb == "clip_seed":
        got, err = clip_seed(udid, parts[1] if len(parts) > 1 else "",
                             parts[2] if len(parts) > 2 else "", LEGS_DIR)
    elif verb == "clip_read":
        got, err = clip_read(udid, parts[1] if len(parts) > 1 else "",
                             LEGS_DIR)
    elif verb == "clip_press":
        got = clip_press(udid)
        err = "the paste alert is still up after 6 presses" \
            if got is None else ""
    else:
        return 1, f"unknown clipboard verb {verb}"
    if got is None:
        return 1, err
    return 0, got


MEDIAREMOTE_SIM = ROOT / "target/ios-tools/mediaremote"


SCREEN_MISREADS = simscreen.self_test()
if SCREEN_MISREADS:
    die("run-sim: tools/lib/simscreen.py misreads a screenshot: " + "; ".join(SCREEN_MISREADS))

SCREEN_CAPTURE_BOUND = 20


class Account:
    """One simdrive request's parts as they happen, rewritten into
    kaya-simdrive-doing so a guest that stops waiting can say where the time
    went (docs/traps.md, the iOS media_screen entry)."""

    def __init__(self, path, rid, verb, queued_ms):
        self.path, self.head = path, f"{rid} {verb}".strip()
        self.parts, self.running, self.since = [("queue", queued_ms)], None, 0
        self.write()

    def begin(self, part):
        self.end()
        self.running, self.since = part, now_ms()
        self.write()

    def end(self):
        if self.running:
            self.parts.append((self.running, now_ms() - self.since))
            self.running = None
            self.write()

    def text(self):
        done = ", ".join(f"{p} {ms} ms" for p, ms in self.parts)
        live = f", {self.running} still running after {now_ms() - self.since} ms" \
            if self.running else ""
        return f"the watcher's account of {self.head}: {done}{live}"

    def log(self):
        return ",".join(f"{p}:{ms}" for p, ms in self.parts)

    def write(self):
        part = self.path.with_name(self.path.name + ".part")
        part.write_text(self.text() + "\n", encoding="utf-8")
        part.rename(self.path)

    def run(self, part, argv, bound):
        """(returncode, stderr), or (None, sentence) past `bound` seconds."""
        self.begin(part)
        proc = subprocess.Popen(argv, stdout=subprocess.PIPE, stderr=subprocess.PIPE, **TEXT)
        deadline = time.time() + bound
        while True:
            try:
                _, err = proc.communicate(timeout=0.5)
                break
            except subprocess.TimeoutExpired:
                if time.time() > deadline:
                    proc.kill()
                    proc.communicate()
                    said = self.text()
                    self.end()
                    return None, f"did not finish within {bound} s ({said})"
                self.write()
        self.end()
        return proc.returncode, err.strip()


def media_verb(udid, parts, account):
    """The media suite's host verbs (docs/media-plan.md §6): the device's
    own screenshot read at a pixel, and a MediaRemote command sent from a
    process spawned in the simulator. Returns (rc, body)."""
    verb = parts[0]
    if verb == "media_screen" and len(parts) == 3:
        with tempfile.TemporaryDirectory() as tmp:
            shot = pathlib.Path(tmp) / "screen.bmp"
            rc, err = account.run("capture", ["xcrun", "simctl", "io", udid, "screenshot",
                                              "--type=bmp", str(shot)], SCREEN_CAPTURE_BOUND)
            if rc is None:
                return 1, f"simctl io screenshot {err}"
            if rc != 0 or not shot.is_file():
                return 1, f"simctl io screenshot exited {rc}: {err} ({account.text()})"
            account.begin("read")
            with open(shot, "rb") as f:
                hexed, err = simscreen.screen_pixel(f, int(parts[1]), int(parts[2]))
            account.end()
        return (0, hexed) if hexed else (1, err)
    if verb == "media_send" and len(parts) == 2:
        if not MEDIAREMOTE_SIM.is_file():
            return 1, (f"{MEDIAREMOTE_SIM} was not built; run-sim builds it "
                       f"when a media_ leg is queued")
        got = subprocess.run(["xcrun", "simctl", "spawn", udid, str(MEDIAREMOTE_SIM), parts[1]],
                             capture_output=True, check=False, **TEXT)
        said = (got.stdout + got.stderr).strip()
        return (0 if got.returncode == 0 else 1), said or f"exit {got.returncode}"
    return 1, f"unknown media verb {' '.join(parts)}"


# Every verb the SwiftUI harness answers through KayaSimdrive.ask on iOS:
# the picker's, the save sheet's, the pasteboard's, and the keys of `type`
# and `compose` (swift/KayaSwiftUI.swift, the `#else` arms).
BRIDGE_VERBS = frozenset((
    "type", "type_secret", "compose", "file_dialog_goto", "file_choose", "file_dialog_name",
    "file_save", "expect_file_dialog", "expect_save_dialog", "clipboard_seed",
    "expect_clipboard", "drag_file",
    # The sheet's cancel path is the driver's swipe (docs/sheet-plan.md §4).
    "dismiss_sheet",
    # A badge needs real notification permission, whose prompt only the
    # driver can answer (docs/app-badge-plan.md §4).
    "expect_badge",
    # The screenshot and the remote command are the host's (media_verb).
    "expect_video_ink", "expect_video_corner", "session_send",
    # The held press is the driver's touch (docs/media-player-plan.md M10).
    "hold", "release",
    # The font picker is a remote view the driver reads and taps
    # (docs/font-picker-plan.md §7).
    "pick_font", "expect_font_dialog",
    # The colour picker is a remote view too (docs/color-picker-plan.md §4.2),
    # the text colour's as well; a checklist box is the driver's tap
    # (docs/rich-document-plan.md §11).
    "pick_color", "pick_text_color", "click_marker",
    # A tap at a place of a frame is the driver's touch (docs/layering-plan.md LY13).
    "tap_at",
    # `press tab|space|up|down` is the driver's hardware key (kayaPressFocusKey),
    # and the menu bar read sends one (kayaAwaitMenuBuild).
    "press", "expect_menu_bar",
))


def script_verbs(script):
    """Every step's verb: a lane's extra rides as one `;`-joined line after
    the scene's own lines, and the harness splits it into steps."""
    return [step.split()[0]
            for line in script.splitlines() if not line.lstrip().startswith("#")
            for step in line.split(";") if step.strip()]


def needs_bridge(script):
    """Does this leg's script reach the host bridge? Read off its verbs; a
    read of the built menu bar sends the driver a hardware key first
    (kayaAwaitMenuBuild)."""
    return any(verb in BRIDGE_VERBS or step == "expect_menu_title"
               for verb, step in zip(script_verbs(script), menu_title_steps(script)))


def menu_title_steps(script):
    """script_verbs' steps, with `expect_menu "<path>" titled` spelled
    expect_menu_title."""
    return ["expect_menu_title" if re.match(r'expect_menu ".*" titled$', step.strip()) else ""
            for line in script.splitlines() if not line.lstrip().startswith("#")
            for step in line.split(";") if step.strip()]


# The derivation watched both ways before any leg trusts it, and over a
# phone extra's `;` line (music_search's Search section typed with no
# watcher, sixty seconds of silence; docs/traps.md).
if not needs_bridge('expect label#0 "x"\ntype "an"') \
        or not needs_bridge('expect label#0 "x"\nselect_section 1; type "an"') \
        or not needs_bridge('expect label#0 "x"\nexpect_menu_bar "File"') \
        or not needs_bridge('expect label#0 "x"\nexpect_menu "View>Sort" titled') \
        or needs_bridge('expect label#0 "x"\nexpect_menu "View>Sort" checked') \
        or not needs_bridge('expect label#0 "x"\npress tab') \
        or needs_bridge('expect label#0 "x"\n# type "an"'):
    die("run-sim: needs_bridge does not read the script's verbs — the host "
        "bridge would be started by luck")


# Bridge verbs the watcher answers itself (clip_verb, media_verb), never
# through the device's xcui driver.
HOST_ONLY_VERBS = frozenset(("clipboard_seed", "expect_clipboard", "expect_video_ink",
                             "expect_video_corner", "session_send"))


def needs_driver(script):
    """docs/traps.md, XCTest's notifier loaded over an open animation: a leg
    whose verbs reach the xcui driver attaches it before its first step."""
    return any(verb in BRIDGE_VERBS - HOST_ONLY_VERBS for verb in script_verbs(script))


if not needs_driver('expect label#0 "x"\ntype "an"') \
        or not needs_driver('expect label#0 "x"\nselect_section 1; type "an"') \
        or needs_driver('clipboard_seed text "x"\nexpect_clipboard "x"') \
        or not HOST_ONLY_VERBS < BRIDGE_VERBS:
    die("run-sim: needs_driver does not read the script's driver verbs — the xcui "
        "driver would attach mid-step again")


# docs/traps.md, the iOS save press: the picker's commits stall while the
# device's LocalStorage file provider indexes (a Spotlight purge after an
# expired sync anchor ran 0.3-127 s), so they wait for its indexer to idle,
# with no purge in flight, for PROVIDER_SETTLE seconds of reads (docs/traps.md,
# the export picked after a purge).
PROVIDER_VERBS = frozenset(("savepress", "choose"))
PROVIDER_STEPS = frozenset(("file_save", "file_choose"))
PROVIDER_COMMIT_WAIT = 40
PROVIDER_LAUNCH_WAIT = 150
PROVIDER_SETTLE = 3.0


def provider_reading(text):
    """The LocalStorage indexer's fields out of `fileproviderctl dump`, or None."""
    fields = {}
    for key in ("indexing", "needs-indexing", "errors", "last error"):
        m = re.search(rf"^\s*{key}:\s*(.+?)\s*$", text or "", re.M)
        if m:
            fields[key] = m.group(1)
    fields["purges"] = str(len(re.findall(r"deleteSearchableItemsWith", text or "")))
    return fields if fields.get("indexing") in ("yes", "no") else None


_PURGING = ("     deleteSearchableItemsWithSpotlightDomainIdentifiers:domainIdentifier:"
            "indexReason:completionHandler: (2026-11-18 08:51:33 +0000 - not expired), "
            "no progress\n  + indexer:\n      indexing:       no\n")
for _text, _want in (("  + indexer:\n      indexing:       no\n      errors:         75\n",
                      ("no", "0")),
                     ("      indexing:       yes\n      needs-indexing: yes\n", ("yes", "0")),
                     (_PURGING, ("no", "1")),
                     ("Import Cookie: The operation couldn't be completed.\n", None)):
    _got = provider_reading(_text)
    if (((_got or {}).get("indexing"), (_got or {}).get("purges"))
            != (_want or (None, None))):
        die(f"run-sim: provider_reading read {_got} out of a dump whose indexer is "
            f"{_want} — the picker's commits would wait on a misread")


def provider_indexer(udid):
    """(fields or None, what fileproviderctl printed) for the device's LocalStorage."""
    got = subprocess.run(["timeout", "20", "xcrun", "simctl", "spawn", udid,
                          "fileproviderctl", "dump", "-l",
                          "com.apple.FileProvider.LocalStorage"],
                         capture_output=True, check=False, **TEXT)
    said = (got.stdout + got.stderr).strip()
    return provider_reading(got.stdout), f"exit {got.returncode}: {said[-300:]!r}"


def provider_quiet(udid, bound, settle=PROVIDER_SETTLE):
    """(idle, sentence): waits until the device's LocalStorage indexer reads idle
    with no Spotlight purge in flight on every read for `settle` seconds, or
    `bound` seconds pass. A launch takes settle 0: the settle cost the f6019c50
    matrix's iOS lane its ceiling there, and the press is where it was needed."""
    started = time.monotonic()
    idle_since = None
    while True:
        fields, raw = provider_indexer(udid)
        now = time.monotonic()
        waited = now - started
        if fields is not None and fields["indexing"] == "no" and fields["purges"] == "0":
            idle_since = now if idle_since is None else idle_since
            if now - idle_since >= settle:
                return True, (f"the LocalStorage indexer read idle with no purge in flight "
                              f"for {now - idle_since:.1f}s, after {waited:.1f}s "
                              f"(errors {fields.get('errors', '?')})")
        else:
            idle_since = None
        if waited >= bound:
            said = (f"indexing {fields['indexing']}, Spotlight purges in flight "
                    f"{fields['purges']}, needs-indexing "
                    f"{fields.get('needs-indexing', '?')}, errors {fields.get('errors', '?')}, "
                    f"last error {fields.get('last error', 'none')}"
                    if fields is not None else f"no indexer in fileproviderctl's dump, {raw}")
            held = (f"; idle only for the last {now - idle_since:.1f}s"
                    if idle_since is not None else "")
            return False, (f"the device's LocalStorage file provider was not settled "
                           f"after {waited:.0f}s ({said}{held})")
        time.sleep(0.5)


def simdrive_watch(udid, bundle_id, docs_dir, log_path, stop):
    """Answer the guest's simdrive requests for the life of one leg.
    The protocol is two files: the guest writes `kaya-simdrive-request`
    holding one verb, this writes `kaya-simdrive-response` whose FIRST
    LINE is ok/err — written aside and RENAMED, atomic, so a guest
    reading mid-write keeps waiting rather than acting on half an
    answer. The app's pid is resolved per request: simdrive needs it to
    tell the picker's process from the app's, and the app is launched
    after this starts. This thread captures simdrive's whole output as
    the response the guest parses; the timing side channel is the log
    file KAYA_SIMDRIVE_LOG names (docs/deferred.md's iOS-sheets WATCH
    entry)."""
    docs = pathlib.Path(docs_dir)
    request = docs / "kaya-simdrive-request"
    response = docs / "kaya-simdrive-response"
    doing = docs / "kaya-simdrive-doing"
    docs.mkdir(parents=True, exist_ok=True)
    request.unlink(missing_ok=True)
    response.unlink(missing_ok=True)
    doing.unlink(missing_ok=True)
    attached = False
    with open(log_path, "a", encoding="utf-8") as lg:
        lg.write(f"KAYA_SIMDRIVE: at={now_ms()} src=watch ev=watch_start "
                 f"clock=epochrealtime app={bundle_id}\n")
        lg.flush()
        while not stop.is_set():
            if request.is_file():
                try:
                    queued = now_ms() - int(request.stat().st_mtime * 1000)
                except FileNotFoundError:
                    continue
                verb = request.read_text(encoding="utf-8",
                                         errors="replace").strip()
                request.unlink(missing_ok=True)
                rid = ""
                if verb.startswith("#"):
                    rid, _, verb = verb.partition(" ")
                parts = verb.split()
                started = now_ms()
                account = Account(doing, rid, verb, queued)
                pid, pid_ms = "", "none"
                if parts and parts[0].startswith("clip_"):
                    rc, body = clip_verb(udid, parts)
                elif parts and parts[0].startswith("media_"):
                    rc, body = media_verb(udid, parts, account)
                else:
                    # THE PICKER VERBS GO TO THE DEVICE'S DRIVER, attached
                    # to this leg's app on the first ask (the app is
                    # launched after this watcher starts); re-attached if
                    # a verb finds no app, since a leg's app is one bundle.
                    pid_started = now_ms()
                    ok = attached
                    if not ok:
                        ok, body = xcuidrive(udid, f"attach {bundle_id}")
                        attached = ok
                        pid = "attached" if ok else "unattached"
                    elif parts == ["attach"]:
                        body = "already attached"
                    pid_ms = str(now_ms() - pid_started)
                    quiet, provider = True, ""
                    if attached and parts[0] in PROVIDER_VERBS:
                        account.begin("provider")
                        quiet, provider = provider_quiet(udid, PROVIDER_COMMIT_WAIT)
                        account.end()
                        lg.write(f"KAYA_SIMDRIVE: at={now_ms()} src=watch ev=provider "
                                 f"id={rid or 'none'} verb={parts[0]} idle={quiet} {provider}\n")
                        lg.flush()
                    if attached and parts != ["attach"]:
                        ok, body = xcuidrive(udid, verb, timeout=90)
                        if not ok and "no app attached" in body:
                            attached = False
                        if not ok and not quiet:
                            body = (f"{body}; pressed after {provider} "
                                    f"(docs/traps.md, the iOS save press)")
                    rc = 0 if ok else 1
                lg.write(f"KAYA_SIMDRIVE: at={now_ms()} src=watch "
                         f"ev=request id={rid or 'none'} "
                         f"verb={parts[0] if parts else ''} "
                         f"rc={rc} ms={now_ms() - started} "
                         f"parts={account.log()} "
                         f"pid_ms={pid_ms} pid={pid or 'none'}\n")
                lg.flush()
                part = docs / "kaya-simdrive-response.part"
                part.write_text(
                    ("ok" if rc == 0 else "err") + (f" {rid}" if rid else "")
                    + "\n" + body + "\n",
                    encoding="utf-8")
                part.rename(response)
            time.sleep(0.05)


STACKS_SAMPLE_CAP = 20


def stacks_pids(udid, app_pid):
    """The app the harness named and this device's xcui driver runner."""
    got = subprocess.run(["pgrep", "-f", f"Devices/{udid}/.*KayaDrive-Runner"],
                         capture_output=True, check=False, **TEXT)
    drivers = [p for p in got.stdout.split() if p.isdigit()]
    return [("app", app_pid)] + [("xcui driver runner", p) for p in drivers]


def stacks_take(udid, app_pid, step, dest, deadline):
    """docs/traps.md, the iOS ceiling's stacks: a cold symbol cache made one
    `sample` take 11 s, so the bound is the cap or what the leg has left."""
    bound = max(2, min(STACKS_SAMPLE_CAP, int(deadline - time.time())))
    parts, said = [], []
    with tempfile.TemporaryDirectory() as tmp:
        live = []
        for who, pid in stacks_pids(udid, app_pid):
            out = pathlib.Path(tmp) / f"{pid}.txt"
            live.append((who, pid, out, subprocess.Popen(
                ["timeout", str(bound), "sample", pid, "1", "-file", str(out)],
                stdout=subprocess.PIPE, stderr=subprocess.STDOUT, **TEXT)))
        for who, pid, out, proc in live:
            told, _ = proc.communicate()
            body = (out.read_text(encoding="utf-8", errors="replace")
                    if out.is_file() else "(sample wrote no report)")
            parts.append(f"== `sample {pid} 1` ({who}) exited {proc.returncode} "
                         f"under a {bound} s bound ==\n{told}\n{body}")
            said.append(f"{who} {pid} exit {proc.returncode}")
    dest.write_text(
        f"Every thread of each process below, sampled for 1 s by the host the moment "
        f"the harness's step ceiling fired on step {step!r}, before the app left.\n\n"
        + "\n".join(parts), encoding="utf-8")
    return "; ".join(said)


def stacks_watch(udid, docs_dir, dest, deadline, stop):
    """Answer the harness's one stack request (kayaCeilingStacks)."""
    docs = pathlib.Path(docs_dir)
    request = docs / "kaya-stacks-request"
    done = docs / "kaya-stacks-done"
    request.unlink(missing_ok=True)
    done.unlink(missing_ok=True)
    dest.unlink(missing_ok=True)
    while not stop.is_set():
        if request.is_file():
            lines = request.read_text(encoding="utf-8",
                                      errors="replace").splitlines()
            request.unlink(missing_ok=True)
            pid = lines[0].strip() if lines else ""
            step = lines[1] if len(lines) > 1 else ""
            said = (stacks_take(udid, pid, step, dest, deadline) if pid.isdigit()
                    else f"the request named no pid: {lines!r}")
            part = docs / "kaya-stacks-done.part"
            part.write_text(f"{said} -> {dest.name}\n", encoding="utf-8")
            part.rename(done)
        time.sleep(0.1)


# --------------------------------------------- scene script transforms
def scene_script_cut(scene, cut, keep, extra):
    """The phone-expressible prefix, decided in tools/lib/scene_cut.py —
    one census for run-emulator, this runner and check-steps."""
    path = ROOT / f"tools/scenes/{scene}.steps"
    try:
        prefix, dropped = scene_cut.scene_prefix(path, cut, keep, extra,
                                                 who="run-sim")
    except scene_cut.CutRefused as exc:
        die(str(exc))
    for line in dropped:
        if line.strip():
            print(f"run-sim: NOT RUN on this host (after `{cut}`): {line}",
                  file=sys.stderr)
    return "\n".join(prefix)



def scene_script_drop(scene, drops, keep, prefix=None):
    """DROP NAMED STEPS, not a suffix — for steps out of reach on this
    host while everything AFTER them is expressible. `drops` is a
    sequence of (verb, target) pairs, EACH matching exactly one step: a
    relaunch scene needs two, because the resize and its assertion sit on
    either side of the second act and a tail cut would take the whole
    second act with it (docs/tasks-s4-plan.md §4). The same two guards
    the cut carries: a drop that matches no step is STALE, and the `keep`
    verbs name the assertions the drop may not take with it. A leg that
    also cuts drops from the cut's `prefix`."""
    path = ROOT / f"tools/scenes/{scene}.steps"
    keeps = keep.split()
    named = ", ".join(f"`{verb} {target}`" for verb, target in drops)
    if not keeps:
        die(f"run-sim: dropping {named} from {path} with no "
            f"`keep` verb — say which assertions this drop may not take "
            f"with it, or the leg can be trimmed until it asserts "
            f"nothing")
    text = path.read_text(encoding="utf-8") if prefix is None else prefix
    lines = [" ".join(line.split()) for line in text.splitlines()
             if line.strip() and not line.lstrip().startswith("#")]
    cut_at = set()
    for verb, target in drops:
        want = [verb, *target.split()]
        hits = [i for i, line in enumerate(lines)
                if line.split()[:len(want)] == want]
        if len(hits) != 1:
            die(f"run-sim: {path} has {len(hits)} `{verb} {target}` steps "
                f"and this lane drops exactly one — the scene was reshaped "
                f"and nobody re-read what the phone can express. Fix the "
                f"leg, do not widen the drop.")
        cut_at.add(hits[0])
    kept = [line for i, line in enumerate(lines) if i not in cut_at]

    def asserted(seq, v):
        return {line for line in seq if line.split()[:1] == [v]}

    for v in keeps:
        whole, survived = asserted(lines, v), asserted(kept, v)
        if not survived:
            die(f"run-sim: dropping {named} from {path} leaves "
                f"no `{v}` step at all — the leg would pass without "
                f"asserting the thing it exists for")
        if survived != whole:
            die(f"run-sim: dropping {named} from {path} takes "
                f"{sorted(whole - survived)} — the drop may not take an "
                f"assertion of `{v}` with it")
    for i in sorted(cut_at):
        print(f"run-sim: NOT RUN on this host: {lines[i]}", file=sys.stderr)
    return "\n".join(kept)


# ------------------------------------------------------------- the leg
def act2_dir_on(udid, bundle_id, scene):
    """`<Documents>/act2/<id>` inside the app's data container, which is
    where crates/kaya/src/act2.rs computes it from $HOME on iOS, under the
    id of the declaration the scene's app reads."""
    data = out_of(["xcrun", "simctl", "get_app_container", udid,
                   bundle_id, "data"]).strip()
    from packaging.identity import load, manifest_for
    return pathlib.Path(data) / "Documents" / "act2" / load(
        ROOT, manifest_for(lane.PYTHON_GUEST.get(scene, scene))).id


def relaunch_url(text):
    """The URL act one printed beside its door (docs/app-links-plan.md
    L5), or "". Read from the LINE, not from the scene: what this pushes
    has to be what act one actually reached."""
    marker = "KAYA_RELAUNCH: door link url="
    for line in text.splitlines():
        if line.startswith(marker):
            return line[len(marker):].strip()
    return ""


def sole_claimant(udid, bundle_id, log):
    """EVERY kaya bundle on this device claims the SAME scheme — it
    defaults to the declared id — and `simctl openurl` takes no bundle
    argument, so with two claimants installed the pick is the platform's
    and a link can be delivered to the wrong app with nothing saying so.
    Each leg installs its own bundle, so uninstalling the others costs
    nothing; one leg runs on a device at a time (the pool claims it)."""
    bundles = kaya_installed_apps(udid)
    if bundles is None:
        return False
    for other in bundles:
        if other == bundle_id:
            continue
        if run(["timeout", "60", "xcrun", "simctl", "uninstall", udid,
                other], stdout=log, stderr=log).returncode != 0:
            print(f"run-sim: could not uninstall {other} from {udid}, so "
                  f"two apps claim this scheme and the link's destination "
                  f"is the platform's pick", file=log)
            return False
    return True


def link_door(udid, bundle_id, name, url, verdict, log, seconds=120):
    """Open `url` on the device and join act two's verdict.

    THE FIRST `openurl` ON A DEVICE RAISES A SpringBoard CONFIRMATION and
    delivers NOTHING while it stands — simctl exits 0 and says nothing
    (docs/traps.md, 2026-09-09): the caller is CoreSimulatorBridge, which
    has no bundle record, so LaunchServices asks the user. The lane's own
    driver answers it once and the approval is remembered for that
    device, so this asks, looks for the alert, taps it and asks again.
    The leg is already the SOLE CLAIMANT of the scheme (run_swiftui_on
    made it one before act one), so `openurl`, which takes no bundle
    argument, has only this app to resolve to.
    """
    def ask():
        return run(["timeout", "60", "xcrun", "simctl", "openurl", udid,
                    url], stdout=log, stderr=log).returncode

    if ask() != 0:
        print(f"run-sim: {name}: `simctl openurl {url}` failed on {udid}",
              file=log)
        return False
    # THE ALERT IS LOOKED FOR UNTIL THE VERDICT ARRIVES, not once: it
    # appears after `openurl` has returned, and under host load later
    # than one immediate look — the vello matrix of 2026-09-10 (load 88)
    # read `nothing carries the label Open` 0.05s after the ask, then
    # nothing for 120s, while the same device asked the moment the lane
    # ran alone (docs/traps.md). KAYA_IOS_LATE_ALERT_TEST skips the
    # immediate look so the late arm is watched printing.
    started = time.monotonic()
    deadline = started + seconds
    answered = 0
    late_test = os.environ.get("KAYA_IOS_LATE_ALERT_TEST", "") in (udid, "all")
    next_look = started + 2.0 if late_test else started
    while time.monotonic() < deadline:
        line = (verdict.read_text(encoding="utf-8", errors="replace").strip()
                if verdict.is_file() else "")
        if line:
            print(f"run-sim: {name}: act two verdict {line}", file=log)
            return line.startswith("KAYA_SELFTEST: OK")
        if time.monotonic() >= next_look and answered < 2:
            next_look = time.monotonic() + 1.0
            ok, body = xcuidrive(udid, "sb_find Open")
            if ok:
                answered += 1
                print(f"run-sim: {name}: SpringBoard asked to confirm this "
                      f"scheme ({body.strip()}) {time.monotonic() - started:.1f}s "
                      f"after the door; answering it — the approval is "
                      f"remembered for {udid}", file=log)
                tapped, why = xcuidrive(udid, "sb_tap Open")
                if not tapped:
                    print(f"run-sim: {name}: could not answer SpringBoard's "
                          f"confirmation: {why}", file=log)
                    return False
                # THE ASK THAT RAISED THE ALERT DELIVERED NOTHING, so the
                # door is pushed again now that the approval stands.
                if ask() != 0:
                    print(f"run-sim: {name}: the second `simctl openurl` "
                          f"failed on {udid}", file=log)
                    return False
                still, body = xcuidrive(udid, "sb_find Open")
                if still:
                    print(f"run-sim: {name}: SpringBoard is STILL asking "
                          f"after the tap ({body.strip()}), so nothing was "
                          f"delivered and every later openurl queues "
                          f"another alert", file=log)
                    return False
        time.sleep(0.2)
    # THE TWO CAUSES ARE TOLD APART, not named together (invariant 3): the
    # marker is CONSUMED ON READ (crates/kaya/src/act2.rs), so one still
    # on disk is an app that never reached act two, and one gone is an app
    # that adopted it and published nothing inside the deadline; launchctl
    # says whether the process is alive at expiry (first sighting
    # 2026-09-10, vello matrix #1, ios links-swiftui under host load 88).
    marker = verdict.with_name("marker")
    adopted = "GONE, so the app adopted it and published no verdict in time" \
        if not marker.is_file() else "STILL ON DISK, so no app ever adopted it"
    alive = "running" if app_running(udid, bundle_id) else "NOT running"
    print(f"run-sim: {name}: act two wrote no verdict to {verdict} within "
          f"{seconds}s of the link door — the marker is {adopted}; the app is "
          f"{alive} on {udid} at expiry (launchctl list)", file=log)
    return False


def app_running(udid, bundle_id):
    """Whether launchd on the device lists a process for the bundle —
    `UIKitApplication:<bundle id>[...]` is the label an app gets."""
    got = out_of(["xcrun", "simctl", "spawn", udid, "launchctl", "list"])
    return any(f"UIKitApplication:{bundle_id}[" in line
               for line in got.splitlines())


# `relaunch resume` (docs/restoration-plan.md SR15): the platform's
# continuation is a backgrounded app the system ended, so act one parks after
# its verdict, another app comes to the front, the scene's background save
# point is awaited, and the process is terminated.
BACKGROUND_APP = "com.apple.Preferences"
PARKED = "KAYA_RELAUNCH: parked for the platform's continuation"
BACKGROUND_SAVED = "KAYA_SESSION: background save point"
RESUME_WAIT_S = 100
# The scene's restoration archive is written after the background
# notification, not inside it (docs/traps.md, the iOS resume door).
ARCHIVE_SETTLE_S = 2.0


def act_one_resume(udid, bundle_id, name, env, log):
    """Act one under the resume door: its output, with every step of the
    door logged; a step that does not arrive says which."""
    act_one = subprocess.Popen(
        ["xcrun", "simctl", "launch", "--console-pty", udid, bundle_id],
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT, env=env, **TEXT)
    lines = []
    reader = threading.Thread(target=lambda: lines.extend(act_one.stdout), daemon=True)
    reader.start()

    def wait_for(text, seconds):
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            if any(text in line for line in list(lines)):
                return True
            if act_one.poll() is not None:
                reader.join(2)
                return any(text in line for line in list(lines))
            time.sleep(0.1)
        return False

    door = []
    if not wait_for(PARKED, RESUME_WAIT_S):
        door.append(f"run-sim: {name}: act one never printed {PARKED!r}, so the "
                    f"resume door was not pushed")
    else:
        started = time.monotonic()
        run(["timeout", "60", "xcrun", "simctl", "launch", udid, BACKGROUND_APP],
            stdout=log, stderr=log)
        if wait_for(BACKGROUND_SAVED, 20):
            door.append(f"run-sim: {name}: backgrounded by {BACKGROUND_APP}; the "
                        f"scene's save point printed {time.monotonic() - started:.1f}s "
                        f"later; settling {ARCHIVE_SETTLE_S}s for the archive")
            time.sleep(ARCHIVE_SETTLE_S)
        else:
            door.append(f"run-sim: {name}: {BACKGROUND_APP} came to the front and the "
                        f"scene printed no {BACKGROUND_SAVED!r} within 20s; "
                        f"terminating anyway")
        run(["timeout", "60", "xcrun", "simctl", "terminate", udid, bundle_id],
            stdout=log, stderr=log)
        run(["timeout", "60", "xcrun", "simctl", "terminate", udid, BACKGROUND_APP],
            stdout=log, stderr=log)
    try:
        act_one.wait(timeout=30)
    except subprocess.TimeoutExpired:
        act_one.kill()
        act_one.wait()
        door.append(f"run-sim: {name}: act one's console did not close 30s after the "
                    f"terminate; killed")
    reader.join(5)
    for line in door:
        print(line, file=log)
    return "".join(lines) + "\n".join(door) + "\n"


def second_act(udid, bundle_id, name, scene, env, act_one_out, log):
    """R6a: act one ended at `relaunch` and left the marker. Push this
    lane's door and join act two's verdict — the notification carve-out
    (the simulator activates no shade cell, so the bundle is launched
    again naming it), the PLAIN launch, or the LINK door. Every refusal
    writes its own sentence."""
    if "KAYA_SELFTEST: ACT 1 OK" not in act_one_out:
        print(f"run-sim: {name}: act one did not publish "
              f'"KAYA_SELFTEST: ACT 1 OK", so the door was never pushed',
              file=log)
        return False
    d = act2_dir_on(udid, bundle_id, scene)
    marker, verdict = d / "marker", d / "act2.verdict"
    if not marker.is_file():
        print(f"run-sim: {name}: act one published ACT 1 OK but left no "
              f"marker at {marker} — there is no act two to run", file=log)
        return False
    verdict.unlink(missing_ok=True)
    door = lane.RELAUNCH_DOOR[scene]
    act2_env = dict(env)
    # THE SECOND PROCESS HAS NO SCENE IN ITS ENVIRONMENT: the marker is
    # the only source, exactly as a real tap would leave it.
    act2_env.pop("SIMCTL_CHILD_KAYA_SELFTEST", None)
    act2_env.pop("SIMCTL_CHILD_KAYA_SELFTEST_SCRIPT", None)
    # The simdrive watcher stopped with act one, so an attach would wait out
    # its 40 s for nobody (the references scene's act two drives no picker).
    act2_env.pop("SIMCTL_CHILD_KAYA_DRIVER_ATTACH", None)
    if door == "link":
        # THE LINK DOOR (docs/app-links-plan.md L5): the platform opens
        # the URL and STARTS the app with it, which is the door a tap
        # takes. Its own arm because `simctl openurl` returns as soon as
        # it has asked — there is no launch to wait on — so the verdict
        # FILE is what this joins.
        url = relaunch_url(act_one_out)
        if not url:
            print(f"run-sim: {name}: act one printed no "
                  f"`KAYA_RELAUNCH: door link url=` line, so there is no "
                  f"URL to push the platform's door with", file=log)
            return False
        print(f"== act two: {door} {url} ==", file=log)
        return link_door(udid, bundle_id, name, url, verdict, log)
    if door in ("launch", "resume", "fresh"):
        # THE PLAIN DOOR (docs/tasks-s4-plan.md P5): the bundle again,
        # nothing pending, nothing added; the fresh door adds the session
        # knob, since the switcher's force quit is out of the driver's reach
        # (docs/restoration-plan.md SR15).
        print(f"== act two: {door} ==", file=log)
        if door == "fresh":
            act2_env["SIMCTL_CHILD_KAYA_SESSION_TOKEN"] = "absent"
    else:
        notification = lane.RELAUNCH_NOTIFICATION[scene]
        print(f"== act two: {door} notification {notification} ==", file=log)
        act2_env["SIMCTL_CHILD_KAYA_LAUNCH_NOTIFICATION"] = str(notification)
    got = subprocess.run(
        ["timeout", "120", "xcrun", "simctl", "launch", "--console-pty",
         udid, bundle_id],
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT, env=act2_env,
        check=False, **TEXT)
    print(got.stdout, file=log)
    line = (verdict.read_text(encoding="utf-8", errors="replace").strip()
            if verdict.is_file() else "")
    if not line:
        print(f"run-sim: {name}: act two wrote no verdict to {verdict} "
              f"(the second launch exited {got.returncode}) — it either "
              f"never adopted the marker (no KAYA_ACT2 line above) or "
              f"died before publishing", file=log)
        return False
    print(f"run-sim: {name}: act two verdict {line}", file=log)
    return line.startswith("KAYA_SELFTEST: OK")


LEG_LAUNCH_WALL_S = 120


def run_swiftui_on(udid, slot, app, bundle_id, name, selftest, scene,
                   extra="", cut="", keep="", drops=(),
                   appearance="", log=None):
    """Install the bundle on the claimed simulator and launch with the
    scene script from the environment. The picker/clipboard scenes get
    the simdrive watcher — THE HARNESS'S EYES AND HANDS OUTSIDE THIS
    APP: iOS's document picker is a remote view controller whose UI
    belongs to another process, and the clipboard's foreign side cannot
    run in-process at all; both meet the guest through files in the
    app's own data container (docs/traps.md). Started per leg and
    killed with it."""
    installed_at = time.time()
    run(["xcrun", "simctl", "install", udid, str(app)],
        stdout=log, stderr=log)
    # THE LINK SCENE RUNS AS THE ONLY CLAIMANT OF ITS SCHEME, from act
    # one on: `UIApplication.open` of the app's own scheme resolves
    # through LaunchServices like anyone else's, and with a second kaya
    # bundle installed the warm link went to the platform's pick and this
    # app saw nothing (measured 2026-09-09: `expect_entries 1` read 0).
    if lane.RELAUNCH_DOOR.get(scene) == "link" and not sole_claimant(
            udid, bundle_id, log):
        return False
    container = out_of(["xcrun", "simctl", "get_app_container", udid,
                        bundle_id, "app"]).strip()
    rec_start(name, slot)
    if cut:
        script = scene_script_cut(scene, cut, keep, extra)
        if drops:
            script = scene_script_drop(scene, drops, keep, script)
    elif drops:
        script = scene_script_drop(scene, drops, keep)
    else:
        script = "\n".join(
            line for line in (ROOT / f"tools/scenes/{scene}.steps")
            .read_text(encoding="utf-8").splitlines()
            if not line.startswith("#"))
    if extra:
        script = f"{script}\n{extra}"
    watcher_stop = None
    watcher = None
    simdrive_log = None
    # The host bridge serves the picker, the clipboard AND the `type`
    # verb's keys — decided by the SCRIPT'S VERBS, never the scene's name:
    # a name list left the search scene typing with no watcher, sixty
    # seconds of silence per leg (matrix #20, 2026-09-06; the class
    # tools/lib/scene-features.py was built for, one runner over).
    if scene in lane.RELAUNCH_DOOR:
        # A stale marker or verdict may not serve this run: the core
        # consumes a marker on read, so what survives is from a run that
        # DIED before its second act.
        _act2 = act2_dir_on(udid, bundle_id, scene)
        for _name in ("marker", "act2.verdict"):
            (_act2 / _name).unlink(missing_ok=True)
    data_container = out_of(["xcrun", "simctl", "get_app_container",
                             udid, bundle_id, "data"]).strip()
    stacks_stop = threading.Event()
    stacks = threading.Thread(
        target=stacks_watch,
        args=(udid, f"{data_container}/Documents",
              (LEGS_DIR / f"{name}.log").with_suffix(".stacks"),
              time.time() + 100, stacks_stop))
    stacks.start()
    if needs_bridge(script):
        simdrive_log = SIMDRIVE_LOG_DIR / f"{name}.log"
        simdrive_log.write_text("", encoding="utf-8")
        watcher_stop = threading.Event()
        watcher = threading.Thread(
            target=simdrive_watch,
            args=(udid, bundle_id, f"{data_container}/Documents",
                  simdrive_log, watcher_stop))
        watcher.start()
    # NO MARK IS STAGED FOR THE GUEST: the core resolves it out of THIS
    # BUNDLE'S OWN Resources, and `expect_app_icon` decodes the
    # icon-keys copy make_bundle wrote from the manifest — two files,
    # held equal by the interpreter (docs/app-identity-plan.md ruling 4).
    env = dict(os.environ,
               SIMCTL_CHILD_KAYA_SELFTEST=selftest,
               SIMCTL_CHILD_KAYA_SELFTEST_SCRIPT=script,
               SIMCTL_CHILD_KAYA_SWIFTUI_LIB=(
                   f"{container}/libkaya_swiftui.dylib"))
    if needs_driver(script):
        env["SIMCTL_CHILD_KAYA_DRIVER_ATTACH"] = "1"
    # A simulator child sees only SIMCTL_CHILD_-prefixed variables.
    if appearance:
        env["SIMCTL_CHILD_KAYA_APPEARANCE"] = appearance
    # The locale knob a scene carries (docs/compliance-plan.md §4).
    if selftest in lane.SCENE_LOCALE:
        env["SIMCTL_CHILD_KAYA_LOCALE"] = lane.SCENE_LOCALE[selftest]
    if selftest in lane.SCENE_TEXT_SCALE:
        env["SIMCTL_CHILD_KAYA_TEXT_SCALE"] = lane.SCENE_TEXT_SCALE[selftest]
    if selftest in lane.SCENE_CLOCK:
        env["SIMCTL_CHILD_KAYA_CLOCK"] = lane.SCENE_CLOCK[selftest]
    # The simulator shares the host's loopback (docs/media-plan.md §7a).
    if media_server.serves(scene):
        env["SIMCTL_CHILD_KAYA_MEDIA_URL"] = MEDIA_URL
    for key, value in app_identity.env_for(lane.PYTHON_GUEST.get(selftest, selftest)).items():
        env[f"SIMCTL_CHILD_{key}"] = value
    # THE VERB TRACE AND THE PANIC LOG, both RELATIVE names: the
    # interpreter resolves one under its Documents and the core the
    # other under $HOME/Documents — the same container directory —
    # because this runner cannot name the container before the launch
    # without a simctl call on every passing leg. Both are written on a
    # failure alone and pulled below (crates/kaya/src/vtrace.rs,
    # fault.rs's KAYA_PANIC_LOG).
    env["SIMCTL_CHILD_KAYA_VERB_TRACE"] = f"verb-trace-{name}.txt"
    env["SIMCTL_CHILD_KAYA_PANIC_LOG"] = f"panic-{name}.txt"
    env["SIMCTL_CHILD_KAYA_FAIL_SHOT"] = f"fail-shot-{name}.png"
    for stale in (f"fail-shot-{name}.png", f"fail-shot-{name}.png.when"):
        (pathlib.Path(data_container) / "Documents" / stale).unlink(missing_ok=True)
    # WHAT THE DRIVER WAS WAITING FOR while this leg ran: one device runs
    # one leg at a time, so everything appended to its drive.log between
    # here and the verdict belongs to this leg.
    drive_dir = _drive_dirs.get(udid) or pathlib.Path("/nonexistent")
    drive_log = drive_dir / "drive.log"
    drive_log_at = drive_log.stat().st_size if drive_log.is_file() else 0
    for left_over in ("failshot.png", "failshot.txt"):
        (drive_dir / left_over).unlink(missing_ok=True)
    xcode_log = drive_dir / "xcodebuild.log"
    xcode_log_at = xcode_log.stat().st_size if xcode_log.is_file() else 0
    # THE LEG'S OWN CEILING, HANDED TO THE DRIVER: `timeout 120` below kills
    # the guest with its log, so the driver's waits are clamped to 100s from
    # here and the harness keeps the last 20 to publish a verdict. Without
    # it a sheet that never comes is spent one 45s wait at a time and the
    # leg dies unread.
    if any(line.split()[0] in PROVIDER_STEPS for line in script.splitlines()
           if line.strip() and not line.lstrip().startswith("#")):
        _, provider = provider_quiet(udid, PROVIDER_LAUNCH_WAIT, settle=0)
        print(f"run-sim: {name} launches with {provider}", file=log)
    if drive_dir.is_dir():
        (drive_dir / "deadline").write_text(f"{time.time() + 100:.3f}\n",
                                            encoding="utf-8")
    launched_at = time.time()
    if lane.RELAUNCH_DOOR.get(scene) == "resume":
        out = act_one_resume(udid, bundle_id, name, env, log)
    else:
        got = subprocess.run(
            ["timeout", str(LEG_LAUNCH_WALL_S),
             "xcrun", "simctl", "launch", "--console-pty", udid, bundle_id],
            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, env=env,
            check=False, **TEXT)
        out = got.stdout
        if got.returncode == 124:
            steps = [line for line in out.splitlines()
                     if line.startswith("KAYA_HARNESS: +")]
            last = steps[-1] if steps else "none (the harness printed no step)"
            print(f"run-sim: {name} reached the leg's {LEG_LAUNCH_WALL_S}s launch "
                  f"wall: `timeout` ended the app {time.time() - launched_at:.0f}s "
                  f"after its launch, with no verdict; its last step was {last}",
                  file=log)
    stacks_stop.set()
    stacks.join()
    if watcher is not None:
        watcher_stop.set()
        watcher.join()
    (drive_dir / "deadline").unlink(missing_ok=True)
    print(out, file=log)
    rec_finish(name, out)
    # NO PER-LEG SCREENSHOT: `--console-pty` returns only when the guest
    # EXITS, so any capture here photographs the home screen.
    if scene in lane.RELAUNCH_DOOR:
        # A `relaunch` scene publishes ACT 1 OK here and its ordinary
        # verdict over there (docs/tasks-s9-plan.md R6a).
        ok = second_act(udid, bundle_id, name, scene, env, out, log)
    else:
        ok = verdict_reader.green(out)
    if not ok:
        # THE PICTURE FIRST: a container lookup and two file copies sit
        # between here and the screen, and what is on it is the one
        # thing that does not keep.
        device_capture(udid, pathlib.Path(app).stem, name, log,
                       flightrec_lane.ios_launch_pid(out, bundle_id), launched_at)
        driver_shot(drive_dir, name, log)
        notification_capture(udid, bundle_id, name, installed_at, log)
        system_capture(udid, name, log, launched_at,
                       flightrec_lane.ios_launch_pid(out, bundle_id))
        (LEGS_DIR / f"{name}.log").with_suffix(".animations").write_text(
            flightrec_lane.ios_animation_reading(out), encoding="utf-8")
        pull_container_files(udid, bundle_id, name, log)
        if drive_log.is_file():
            with open(drive_log, "r", encoding="utf-8",
                      errors="replace") as dl:
                dl.seek(drive_log_at)
                mine = dl.read().splitlines()
            print(f"== what the xcui driver on {udid} waited for during "
                  f"{name} ({len(mine)} line(s)) ==", file=log)
            print(flightrec_lane.whole_or_ends(mine) if mine else
                  "(the driver was never asked for anything)", file=log)
        if xcode_log.is_file():
            with open(xcode_log, "r", encoding="utf-8",
                      errors="replace") as xl:
                xl.seek(xcode_log_at)
                said = xl.read().splitlines()
            print(f"== XCTest's own account on {udid} during {name}, its idle "
                  f"waits included ({len(said)} line(s)) ==", file=log)
            print(flightrec_lane.whole_or_ends(said) if said else
                  "(XCTest wrote nothing while this leg ran)", file=log)
    if simdrive_log is not None:
        lines = (len(simdrive_log.read_text(
            encoding="utf-8", errors="replace").splitlines())
            if simdrive_log.is_file() else 0)
        if lines < 1:
            print(f"run-sim: {name} wrote nothing to {simdrive_log} — "
                  f"the watcher never reached its first line, so this "
                  f"leg has no dialog timing at all", file=log)
        elif lines < 2:
            print(f"run-sim: {name} made no simdrive request (only the "
                  f"watcher's own line is in {simdrive_log}): either the "
                  f"scene never reached a dialog verb, or the requests "
                  f"never arrived", file=log)
        elif not ok:
            keep_dir = ROOT / "target/validate-failures"
            keep_dir.mkdir(parents=True, exist_ok=True)
            shutil.copy2(simdrive_log,
                         keep_dir / f"ios-{name}-simdrive.log")
            print(f"== simdrive timing, last 40 of {lines} lines ==",
                  file=log)
            tail = simdrive_log.read_text(
                encoding="utf-8", errors="replace").splitlines()[-40:]
            print("\n".join(tail), file=log)
            print(f"whole simdrive timing log kept at "
                  f"target/validate-failures/ios-{name}-simdrive.log",
                  file=log)
    refused = secure_refusals(script, name, log, out, {
        "driver log": (drive_log, drive_log_at),
        "driver's xcodebuild log": (xcode_log, xcode_log_at),
        "simdrive log": (simdrive_log, 0)})
    if refused:
        print("\n".join(refused), file=log)
        ok = False
    return ok


def secure_refusals(script, name, log, out, slices):
    """tools/lib/secure_scan.py over everything this leg wrote: its console,
    its log and the sidecars the flight recorder adopts, and the slices of
    the device's driver logs written while it ran."""
    log.flush()
    leg_log = LEGS_DIR / f"{name}.log"
    transcripts = {"console": out}
    for label, path in (("leg log", leg_log),
                        ("verb trace", leg_log.with_suffix(".vtrace")),
                        ("app log", leg_log.with_suffix(".applog")),
                        ("system log", leg_log.with_suffix(".syslog")),
                        ("panic log", leg_log.with_suffix(".panic"))):
        if path.is_file():
            transcripts[label] = path.read_text(encoding="utf-8", errors="replace")
    for label, (path, at) in slices.items():
        if path is not None and path.is_file():
            with open(path, "r", encoding="utf-8", errors="replace") as f:
                f.seek(at)
                transcripts[label] = f.read()
    return secure_scan.refusals(script, transcripts)


def driver_shot(drive_dir, name, log):
    """The xcui driver's own picture of the screen as a verb gave up, in
    place of device_capture's, which is taken after the guest has exited
    (docs/traps.md, the iOS save press)."""
    png, said = drive_dir / "failshot.png", drive_dir / "failshot.txt"
    if not (png.is_file() and png.stat().st_size):
        return
    shot = (LEGS_DIR / f"{name}.log").with_suffix(".desktop-shot.png")
    shutil.move(str(png), shot)
    when = said.read_text(encoding="utf-8", errors="replace").strip() if said.is_file() else ""
    (LEGS_DIR / f"{name}.log").with_suffix(".desktopwhen").write_text(
        f"XCUIScreen's screenshot, taken by the xcui driver inside the leg as the leg's "
        f"first picker verb gave up ({when or 'unnamed'}). The guest was still running.\n",
        encoding="utf-8")
    print(f"run-sim: {name} kept the xcui driver's screenshot from the moment "
          f"{when or 'a verb gave up'} ({shot.stat().st_size} bytes)", file=log)


def device_capture(udid, executable, name, log, pid, launched_at):
    """A PICTURE OF THE SIMULATOR AND THE APP'S OWN LOG SLICE, at fail
    time, beside the leg's log for the flight recorder to adopt
    (IosRecorder.ios_leg). HERE AND NOT IN drain(): by then the device is
    back in the pool and another leg may be driving it, so the picture
    would be of somebody else's scene.

    WHAT THE PICTURE IS OF IS WRITTEN DOWN, because `simctl launch
    --console-pty` returns only when the guest EXITS: on an assertion the
    app is already leaving, so this is the screen a moment after it went,
    and on a hang killed by the 120s `timeout` the app is still up. A
    reader who is not told which is reading a guess."""
    shot = (LEGS_DIR / f"{name}.log").with_suffix(".desktop-shot.png")
    got = run(["xcrun", "simctl", "io", udid, "screenshot", str(shot)],
              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    if got.returncode == 0 and shot.is_file() and shot.stat().st_size:
        (LEGS_DIR / f"{name}.log").with_suffix(".desktopwhen").write_text(
            f"`simctl io {udid} screenshot`, taken the moment this leg was "
            f"judged failed. The guest's own process has already exited "
            f"unless the runner's `timeout 120` killed it — `simctl launch "
            f"--console-pty` returns at exit — so a kaya window here "
            f"outlived the verdict and an empty home screen is the app "
            f"having left, not the app having drawn nothing.\n",
            encoding="utf-8")
        print(f"run-sim: {name} kept a simulator screenshot "
              f"({shot.stat().st_size} bytes)", file=log)
    else:
        shot.unlink(missing_ok=True)
        booted = udid in out_of(["xcrun", "simctl", "list", "devices",
                                 "booted"])
        where = ("is still booted, so the call itself failed" if booted
                 else "is NOT in the booted list, which is the cause")
        print(f"run-sim: {name}: `simctl io {udid} screenshot` exited "
              f"{got.returncode} and left no file; that device {where}",
              file=log)
    # The app's own slice of the simulator's log: the crash reporter, the
    # system's view of a launch that never mounted, and anything the
    # runtime said about the process the leg log cannot carry.
    # docs/traps.md, the app log selected by process name.
    applog = (LEGS_DIR / f"{name}.log").with_suffix(".applog")
    since = time.strftime("%Y-%m-%d %H:%M:%S", time.localtime(launched_at - 1))
    predicate = (f"processID == {pid}" if pid is not None
                 else f'process == "{executable}"')
    with tempfile.NamedTemporaryFile(prefix="kaya-applog-", delete=False) as tf:
        raw = pathlib.Path(tf.name)
    try:
        with open(raw, "w", encoding="utf-8", errors="replace") as af:
            got = run(["timeout", "60", "xcrun", "simctl", "spawn", udid, "log",
                       "show", "--start", since, "--style", "compact",
                       "--predicate", predicate], stdout=af,
                      stderr=subprocess.STDOUT, **TEXT)
        body = raw.read_text(encoding="utf-8", errors="replace")
    finally:
        raw.unlink(missing_ok=True)
    why = ("" if pid is not None else
           "; simctl printed no pid for the launch, so this is selected by "
           "process name, which the unified log may give another bundle "
           "sharing this executable")
    applog.write_text(
        f"== the app's own log from {since}, predicate {predicate}{why}; "
        f"log show exited {got.returncode} ==\n"
        f"{flightrec_lane.ios_xctest_idle(body)}\n\n{body}",
        encoding="utf-8")
    print(f"run-sim: {name} kept the app's log slice ({predicate}, "
          f"{body.count(chr(10))} line(s), log show exit {got.returncode})",
          file=log)


def system_capture(udid, name, log, launched_at, pid):
    """docs/traps.md, XCTest's animations-idle wait: testmanagerd, the xcui driver's
    runner and runningboardd over the leg, and any crash report naming the app's pid;
    and the document picker's own process, whose `send control actions` is the only
    record of a press reaching its button, with the LocalStorage provider's Spotlight
    purges that stall it (docs/traps.md, the iOS save press)."""
    dest = (LEGS_DIR / f"{name}.log").with_suffix(".syslog")
    since = time.strftime("%Y-%m-%d %H:%M:%S", time.localtime(launched_at - 1))
    predicate = ('process == "testmanagerd" OR process == "KayaDrive-Runner"'
                 ' OR process == "com.apple.DocumentManager.Service"'
                 ' OR (process == "LocalStorageFileProvider"'
                 ' AND eventMessage CONTAINS "searchable items")'
                 + (f' OR (process == "runningboardd" AND eventMessage CONTAINS "{pid}")'
                    if pid is not None else ""))
    with tempfile.NamedTemporaryFile(prefix="kaya-syslog-", delete=False) as tf:
        raw = pathlib.Path(tf.name)
    try:
        with open(raw, "w", encoding="utf-8", errors="replace") as sf:
            got = run(["timeout", "60", "xcrun", "simctl", "spawn", udid, "log", "show",
                       "--start", since, "--info", "--style", "compact",
                       "--predicate", predicate], stdout=sf,
                      stderr=subprocess.STDOUT, **TEXT)
        body = raw.read_text(encoding="utf-8", errors="replace")
    finally:
        raw.unlink(missing_ok=True)
    crash = flightrec_lane.ios_crash_reports(
        pathlib.Path.home() / "Library/Logs/DiagnosticReports", pid, launched_at - 1)
    dest.write_text(
        f"== the system's account of pid {pid} from {since}, predicate {predicate}; "
        f"log show exited {got.returncode} ==\n"
        f"{flightrec_lane.ios_system_log(body, pid)}\n{crash}\n\n{body}",
        encoding="utf-8")
    print(f"run-sim: {name} kept the system's log slice ({body.count(chr(10))} line(s), "
          f"log show exit {got.returncode}); {crash.splitlines()[0]}", file=log)


def notification_capture(udid, bundle_id, name, since, log):
    """docs/traps.md, the week-old notification that takes a reinstall's."""
    dest = (LEGS_DIR / f"{name}.log").with_suffix(".notifications")
    data = pathlib.Path(out_of(["xcrun", "simctl", "get_app_container", udid,
                                bundle_id, "data"]).strip() or "/nonexistent")
    device = next((p for p in data.parents
                   if p.name == "data" and p.parent.name == udid), None)
    start = time.strftime("%Y-%m-%d %H:%M:%S", time.localtime(since - 2))
    with open(dest, "w", encoding="utf-8") as f:
        f.write(flightrec_lane.ios_notification_store(
            device / "Library" / "UserNotifications" if device else None,
            bundle_id))
        f.write(f"\n== SpringBoard and usernotificationsd on {udid} from {start} "
                f"(the leg's install), predicate {flightrec_lane.IOS_NOTIFICATION_PREDICATE} ==\n")
        f.flush()
        got = run(["timeout", "60", "xcrun", "simctl", "spawn", udid, "log",
                   "show", "--start", start, "--style", "compact",
                   "--predicate", flightrec_lane.IOS_NOTIFICATION_PREDICATE],
                  stdout=f, stderr=subprocess.STDOUT, **TEXT)
        f.write(f"\n== log show exited {got.returncode} ==\n")
    print(f"run-sim: {name} kept the simulator's notification side "
          f"({dest.stat().st_size} bytes, log show exit {got.returncode})", file=log)


def pull_container_files(udid, bundle_id, name, log):
    """A failed leg's verb trace and panic log, copied out of the app's
    data container beside the leg's log for the flight recorder to adopt
    (IosRecorder.ios_leg). FAIL TIME ONLY — the container lookup is a
    simctl call, and the pass path pays nothing."""
    data_container = out_of(["xcrun", "simctl", "get_app_container",
                             udid, bundle_id, "data"]).strip()
    for src_name, suffix in ((f"verb-trace-{name}.txt", ".vtrace"),
                             (f"panic-{name}.txt", ".panic"),
                             (f"fail-shot-{name}.png", ".shot.png"),
                             (f"fail-shot-{name}.png.when", ".shotwhen")):
        src = pathlib.Path(data_container) / "Documents" / src_name
        if not src.is_file():
            continue
        dest = (LEGS_DIR / f"{name}.log").with_suffix(suffix)
        shutil.copy2(src, dest)
        print(f"run-sim: {name} kept {src_name} from the app container "
              f"({dest.stat().st_size} bytes)", file=log)


# ------------------------------------------------------ the xcui driver
_drive_procs = {}
_drive_threads = []
_drive_results = {}
_drive_dirs = {}
_drive_serial = {}
# A dead driver's last words, read once (its logs stop changing).
_drive_words = {}
# Devices whose death has already been diagnosed on stderr.
_drive_told = set()
_drive_lock = threading.Lock()


def _plist_write(path, value):
    with open(path, "wb") as f:
        plistlib.dump(value, f)


def xcuidrive_build():
    """The test bundle, its runner and the stub target app, by hand: a
    .xctest is a dylib plus an Info.plist, XCTRunner.app is shipped in
    the platform's Agents dir as a template, and xcodebuild's
    test-without-building takes an xctestrun that names them
    (`man 5 xcodebuild.xctestrun`) — no project anywhere. The Swift
    overlay for XCTest lives in the platform's usr/lib, which is why
    the -I/-L pair is there; Testing.framework needs lib_TestingInterop
    beside it or the runner dies at load (measured 2026-09-02)."""
    plat = out_of(["xcrun", "-sdk", "iphonesimulator",
                   "--show-sdk-platform-path"]).strip()
    dev = pathlib.Path(plat) / "Developer"
    build = XCUIDRIVE_BUILD
    shutil.rmtree(build, ignore_errors=True)
    xctest = build / "KayaDrive.xctest"
    xctest.mkdir(parents=True)
    if run(["xcrun", "-sdk", "iphonesimulator", "swiftc", "-target",
            "arm64-apple-ios17.0-simulator", "-parse-as-library",
            "-emit-library", "-module-name", "KayaDrive",
            "-F", str(dev / "Library/Frameworks"),
            "-F", str(dev / "Library/PrivateFrameworks"),
            "-I", str(dev / "usr/lib"), "-L", str(dev / "usr/lib"),
            "-lXCTestSwiftSupport", "-framework", "XCTest",
            "-Xlinker", "-rpath", "-Xlinker", "@executable_path/Frameworks",
            "-Xlinker", "-rpath", "-Xlinker", "@loader_path/Frameworks",
            "-o", str(xctest / "KayaDrive"),
            str(XCUIDRIVE_SRC / "KayaDrive.swift")]).returncode != 0:
        return "the xcui driver did not compile (tools/ios/xcuidrive)"
    _plist_write(xctest / "Info.plist", {
        "CFBundleDevelopmentRegion": "en", "CFBundleExecutable": "KayaDrive",
        "CFBundleIdentifier": "dev.kayalane.drive",
        "CFBundleInfoDictionaryVersion": "6.0", "CFBundleName": "KayaDrive",
        "CFBundlePackageType": "BNDL", "CFBundleShortVersionString": "1.0",
        "CFBundleVersion": "1", "CFBundleSupportedPlatforms": ["iPhoneSimulator"],
        "DTPlatformName": "iphonesimulator", "MinimumOSVersion": "17.0",
        "XCTContainsUITests": True})
    target = build / "KayaDriveTarget.app"
    target.mkdir()
    if run(["xcrun", "-sdk", "iphonesimulator", "swiftc", "-target",
            "arm64-apple-ios17.0-simulator", "-parse-as-library",
            "-framework", "UIKit", "-o", str(target / "KayaDriveTarget"),
            str(XCUIDRIVE_SRC / "Target.swift")]).returncode != 0:
        return "the xcui driver's target app did not compile"
    _plist_write(target / "Info.plist", {
        "CFBundleDevelopmentRegion": "en",
        "CFBundleExecutable": "KayaDriveTarget",
        "CFBundleIdentifier": "dev.kayalane.drive.target",
        "CFBundleInfoDictionaryVersion": "6.0",
        "CFBundleName": "KayaDriveTarget", "CFBundlePackageType": "APPL",
        "CFBundleShortVersionString": "1.0", "CFBundleVersion": "1",
        "CFBundleSupportedPlatforms": ["iPhoneSimulator"],
        "DTPlatformName": "iphonesimulator", "LSRequiresIPhoneOS": True,
        "MinimumOSVersion": "17.0", "UIDeviceFamily": [1, 2]})
    runner = build / "KayaDrive-Runner.app"
    shutil.copytree(dev / "Library/Xcode/Agents/XCTRunner.app", runner,
                    symlinks=True)
    (runner / "XCTRunner").rename(runner / "KayaDrive-Runner")
    info = plistlib.loads((runner / "Info.plist").read_bytes())
    info.update(CFBundleExecutable="KayaDrive-Runner",
                CFBundleIdentifier=XCUIDRIVE_RUNNER_ID,
                CFBundleName="KayaDrive-Runner")
    _plist_write(runner / "Info.plist", info)
    shutil.copytree(xctest, runner / "PlugIns/KayaDrive.xctest")
    fw = runner / "Frameworks"
    fw.mkdir()
    # The whole Testing stack, not a hand-picked few (docs/traps.md:
    # "The XCUITest runner dies at load without the whole Testing
    # framework family beside it").
    for name in ("XCTest", "XCUIAutomation", "Testing",
                 "_Testing_Foundation", "_Testing_CoreGraphics",
                 "_Testing_CoreImage", "_Testing_UIKit"):
        shutil.copytree(dev / f"Library/Frameworks/{name}.framework",
                        fw / f"{name}.framework", symlinks=True)
    for name in ("XCTestCore", "XCTestSupport", "XCTAutomationSupport"):
        shutil.copytree(dev / f"Library/PrivateFrameworks/{name}.framework",
                        fw / f"{name}.framework", symlinks=True)
    for lib in ("libXCTestSwiftSupport.dylib", "libXCTestBundleInject.dylib",
                "lib_TestingInterop.dylib"):
        shutil.copy2(dev / "usr/lib" / lib, fw / lib)
    for argv in (["codesign", "--force", "--sign", "-",
                  str(runner / "PlugIns/KayaDrive.xctest")],
                 ["codesign", "--force", "--sign", "-", "--entitlements",
                  str(runner / "RunnerEntitlements.plist"), str(runner)],
                 ["codesign", "--force", "--sign", "-", str(target)]):
        if run(argv, stdout=subprocess.DEVNULL,
               stderr=subprocess.DEVNULL).returncode != 0:
            return f"codesign failed: {' '.join(argv)}"
    return ""


def xcuidrive_start(udid):
    """One resident driver on one device: its own request dir, its own
    xctestrun, one xcodebuild. Ready when the test's loop has written
    `ready`; a driver that never gets there fails the LANE at prep_join,
    since a lane whose hands are missing must not run legs that assume
    them. Restartable: a reseeded device calls this again and gets a
    fresh directory and result bundle."""
    with _drive_lock:
        _drive_serial[udid] = _drive_serial.get(udid, 0) + 1
        serial = _drive_serial[udid]
    d = DRIVE_DIR / f"{udid}-{serial}"
    d.mkdir(parents=True, exist_ok=True)
    _drive_dirs[udid] = d
    testrun = XCUIDRIVE_BUILD / f"kayadrive-{udid}-{serial}.xctestrun"
    _plist_write(testrun, {"KayaDrive": {
        "TestBundlePath": "__TESTHOST__/PlugIns/KayaDrive.xctest",
        "TestHostPath": "__TESTROOT__/KayaDrive-Runner.app",
        "TestHostBundleIdentifier": XCUIDRIVE_RUNNER_ID,
        "UITargetAppPath": "__TESTROOT__/KayaDriveTarget.app",
        "IsUITestBundle": True, "IsXCTRunnerHostedTestBundle": True,
        "ProductModuleName": "KayaDrive",
        "TestingEnvironmentVariables": {
            "DYLD_FRAMEWORK_PATH": "__TESTROOT__/KayaDrive-Runner.app/Frameworks",
            "DYLD_LIBRARY_PATH": "__TESTROOT__/KayaDrive-Runner.app/Frameworks",
            "KAYA_DRIVE_DIR": str(d),
            "KAYA_DRIVE_WAIT_SECONDS": str(XCUIDRIVE_WAIT_SECONDS)},
        "DependentProductPaths": ["__TESTROOT__/KayaDrive-Runner.app",
                                  "__TESTROOT__/KayaDriveTarget.app"],
        "SystemAttachmentLifetime": "deleteOnSuccess",
        "UserAttachmentLifetime": "deleteOnSuccess"}})
    # xcodebuild reads SDKROOT, and the dev shell's names a nix macOS SDK.
    env = {k: v for k, v in os.environ.items() if k != "SDKROOT"}
    with open(d / "xcodebuild.log", "w", encoding="utf-8") as log:
        proc = subprocess.Popen(
            ["xcodebuild", "test-without-building", "-xctestrun",
             str(testrun), "-destination",
             f"platform=iOS Simulator,id={udid}", "-resultBundlePath",
             str(d / "result.xcresult")],
            stdout=log, stderr=subprocess.STDOUT, env=env)
    _drive_procs[udid] = proc
    started = time.monotonic()
    while not (d / "ready").is_file():
        if proc.poll() is not None or time.monotonic() - started > 150:
            tail = (d / "xcodebuild.log").read_text(
                encoding="utf-8", errors="replace").splitlines()[-25:]
            _drive_results[udid] = (
                f"xcodebuild exit={proc.poll()} after "
                f"{int(time.monotonic() - started)}s with no ready file; "
                "last lines:\n" + "\n".join(tail))
            return
        time.sleep(0.2)
    _drive_results[udid] = f"ready in {int(time.monotonic() - started)}s"


def xcuidrive_launch_all():
    """Build once, then one driver per pool device (the pad included),
    each in its own thread; _prep waits for its device's, prep_join for
    all. Started right after the boot, BEFORE admission, since admission
    is the first thing that needs hands (picker_export_probe)."""
    err = xcuidrive_build()
    if err:
        die(f"run-sim: {err}")
    print(f"run-sim: xcui driver logs under {DRIVE_DIR} "
          f"(<udid>-<serial>/xcodebuild.log, drive.log, issues.log); a "
          f"driver that dies has them copied to "
          f"target/validate-failures/", file=sys.stderr, flush=True)
    for udid in (*UDIDS, PAD_UDID):
        th = threading.Thread(target=xcuidrive_start, args=(udid,))
        th.start()
        _drive_threads.append(th)


def xcuidrive_wait(udid):
    """Block until this device's driver is ready, or die with what
    xcodebuild said: a lane whose hands are missing must not run a leg
    that assumes them."""
    for _ in range(900):
        got = _drive_results.get(udid, "")
        if got:
            break
        time.sleep(0.2)
    got = _drive_results.get(udid, "never started")
    print(f"run-sim: xcui driver on {udid}: {got.splitlines()[0]}",
          file=sys.stderr, flush=True)
    if not got.startswith("ready in"):
        die(f"run-sim: the xcui driver on {udid} is not serving:\n{got}\n"
            f"{xcuidrive_last_words(udid)}")


def xcuidrive_join():
    for th in _drive_threads:
        th.join()
    _drive_threads.clear()
    for udid in (*UDIDS, PAD_UDID):
        xcuidrive_wait(udid)


def xcuidrive_stop(udid):
    """One device's driver told to quit, then killed if it lingers."""
    proc = _drive_procs.pop(udid, None)
    if proc is None:
        return
    if proc.poll() is None:
        xcuidrive(udid, "quit", timeout=5)
    deadline = time.monotonic() + 20
    while proc.poll() is None and time.monotonic() < deadline:
        time.sleep(0.1)
    if proc.poll() is None:
        proc.kill()
        proc.wait()
    run(["xcrun", "simctl", "terminate", udid, XCUIDRIVE_RUNNER_ID],
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    _drive_results.pop(udid, None)
    _drive_words.pop(udid, None)


def _drive_tail(path, keep, width=200):
    if not path.is_file():
        return []
    return [line[:width] for line in path.read_text(
        encoding="utf-8", errors="replace").splitlines()[-keep:]]


# Every simulator's xcodebuild log carries this one, on every run, and it
# says "mysterious crashes" — so a plain crash/failure grep answers with a
# paragraph of noise for every cause (measured 2026-09-06, watched).
XCODEBUILD_NOISE = "Class UIAccessibilityLoaderWebShared is implemented in both"
XCODEBUILD_TROUBLE = re.compile(
    r"error:|Testing failed|Test Case .* failed|Fatal error|"
    r"unexpected exit, crash, or test timeout|unable to connect")


def xcuidrive_last_words(udid):
    """WHAT THE DRIVER SAID BEFORE IT DIED, and it is always something: an
    exit code alone sent two sightings of the save-dialog WATCH to the
    sheet when the answer was in a log this runner had in hand. Three
    sources, in the order a reader wants them — the XCTest issue that
    ended the resident loop (the driver's own `issues.log`), the last
    thing it was waiting for (`drive.log`), and xcodebuild's own trouble
    lines. Kept beside the lane's other evidence, since DRIVE_DIR is a
    temp directory nobody can name after the run."""
    d = _drive_dirs.get(udid)
    if d is None:
        return "no driver directory to read"
    # A dead driver's logs never change again, and every later verb on that
    # device asks: read them once.
    if udid in _drive_words:
        return _drive_words[udid]
    issues = _drive_tail(d / "issues.log", 4)
    waits = _drive_tail(d / "drive.log", 4)
    build = [line for line in _drive_tail(d / "xcodebuild.log", 400)
             if XCODEBUILD_TROUBLE.search(line)
             and XCODEBUILD_NOISE not in line][-4:]
    keep_dir = ROOT / "target/validate-failures"
    keep_dir.mkdir(parents=True, exist_ok=True)
    kept = keep_dir / f"ios-xcuidrive-{udid}.log"
    with open(kept, "w", encoding="utf-8") as out:
        for label, path in (("issues", d / "issues.log"),
                            ("waits", d / "drive.log"),
                            ("xcodebuild", d / "xcodebuild.log")):
            out.write(f"== {label}: {path} ==\n")
            if path.is_file():
                out.write(path.read_text(encoding="utf-8",
                                         errors="replace"))
            else:
                out.write("(the driver never wrote this file)\n")
    parts = []
    for label, got in (("XCTest issue", issues), ("last wait", waits),
                       ("xcodebuild", build)):
        parts.append(f"{label}: {' | '.join(got)}" if got
                     else f"{label}: nothing recorded")
    said = (" ; ".join(parts)
            + f" ; whole log kept at target/validate-failures/"
              f"ios-xcuidrive-{udid}.log")
    proc = _drive_procs.get(udid)
    if proc is not None and proc.poll() is not None:
        _drive_words[udid] = said
    return said


def xcuidrive_death_note(udid):
    """The dead-driver sentence a REFUSED VERB carries: short, because the
    guest retries and the runner relays, so the long one was printed two
    hundred times in one leg (watched 2026-09-06). The diagnosis itself
    goes to this runner's stderr ONCE per device."""
    with _drive_lock:
        first = udid not in _drive_told
        _drive_told.add(udid)
    if first:
        print(f"run-sim: the xcui driver on {udid} is gone — "
              f"{xcuidrive_last_words(udid)}", file=sys.stderr, flush=True)
    else:
        xcuidrive_last_words(udid)
    return (f"see target/validate-failures/ios-xcuidrive-{udid}.log and "
            f"run-sim's own stderr for what it said")


def xcuidrive_census():
    """At the verdict: every pool device's driver is still serving. A
    driver that died mid-run left its later legs without hands, and
    their failures would read as backend bugs."""
    dead = [udid for udid, proc in _drive_procs.items()
            if proc.poll() is not None]
    print(f"run-sim: xcui drivers at the verdict: {len(_drive_procs)} "
          f"started, {len(dead)} dead, {sum(_drive_restarts.values())} "
          f"restarted between legs", flush=True)
    for udid in dead:
        print(f"run-sim: the xcui driver on {udid} exited "
              f"{_drive_procs[udid].returncode} before the verdict — "
              f"{xcuidrive_last_words(udid)}", file=sys.stderr)
    return not dead


def xcuidrive(udid, verb, timeout=30):
    """One verb to the device's driver: (ok, body)."""
    d = _drive_dirs.get(udid)
    if d is None:
        return False, f"no driver was ever started on {udid}"
    resp = d / "response"
    resp.unlink(missing_ok=True)
    part = d / "request.part"
    part.write_text(verb + "\n", encoding="utf-8")
    part.rename(d / "request")
    started = time.monotonic()
    while not resp.is_file():
        proc = _drive_procs.get(udid)
        if proc is not None and proc.poll() is not None:
            return False, (f"the driver on {udid} exited "
                           f"{proc.returncode} with `{verb}` unanswered "
                           f"after {time.monotonic() - started:.1f}s — "
                           f"{xcuidrive_death_note(udid)}")
        if time.monotonic() - started > timeout:
            return False, (f"no answer to `{verb}` within {timeout}s; the "
                           f"driver is still alive and its last wait was "
                           f"{' | '.join(_drive_tail(d / 'drive.log', 2)) or 'never recorded'}")
        time.sleep(0.02)
    lines = resp.read_text(encoding="utf-8").splitlines()
    resp.unlink(missing_ok=True)
    return bool(lines) and lines[0] == "ok", "\n".join(lines[1:])


def _frame_of(body):
    x, y, w, h = (int(v) for v in body.split()[0].split(","))
    return x, y, w, h


def xcuidrive_proof(udid, log, app, bundle_id):
    """A REAL TAP REACHES A REAL KAYA WIDGET AND THE MODEL REACTS, before
    the first leg: the milestone2 guest's `step` button is found by its
    label, tapped at its centre, and the two changes its handler makes —
    the status label to `step 1` and the inserted `Work` group — are read
    back, all through the platform's accessibility, none of it through
    kaya's harness. The linux lane's dragprobe.py, on this lane's terms;
    it was watched failing with the driver answering nothing (a dead
    runner) and with the tap aimed off the button (the label never
    changes). DRAG is not asserted here: a synthetic pan does not move
    kaya's SwiftUI ScrollView (docs/traps.md, the same class as the
    simdrive pan chore), and no draggable widget exists yet — the drag
    verb is proven when the iOS drag arm lands (docs/dnd-plan.md §5)."""
    run(["xcrun", "simctl", "install", udid, str(app)], stdout=log,
        stderr=log)
    run(["xcrun", "simctl", "terminate", udid, bundle_id],
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    # LIVE, not a self-test: no KAYA_SELFTEST, so the interpreter shows
    # the scene and stays up for the driver to touch. The dylib is found
    # by ABSOLUTE path — the default leaf-name dlopen does not search the
    # bundle root, so an unset lib is an app that exits at once.
    container = out_of(["xcrun", "simctl", "get_app_container", udid,
                        bundle_id]).strip()
    penv = dict(os.environ,
                SIMCTL_CHILD_KAYA_SWIFTUI_LIB=f"{container}/libkaya_swiftui.dylib")
    if run(["xcrun", "simctl", "launch", udid, bundle_id], stdout=log,
           stderr=log, env=penv).returncode != 0:
        print(f"xcuidrive-proof: {bundle_id} would not launch", file=log)
        return False
    try:
        ok, body = xcuidrive(udid, f"attach {bundle_id}")
        print(f"xcuidrive-proof: attach -> {ok} {body}", file=log)
        if not ok:
            return False
        button = None
        for _ in range(50):
            ok, body = xcuidrive(udid, "find step")
            if ok:
                button = _frame_of(body)
                break
            time.sleep(0.1)
        print(f"xcuidrive-proof: step button -> {ok} {body}", file=log)
        if not ok:
            return False
        bx, by, bw, bh = button
        ok, body = xcuidrive(udid, f"tap {bx + bw // 2} {by + bh // 2}")
        if not ok:
            print(f"xcuidrive-proof: tap -> {body}", file=log)
            return False
        # Retried, for the transaction to apply.
        for want in ("step 1", "Work"):
            found = False
            for _ in range(30):
                ok, body = xcuidrive(udid, f"find {want}")
                if ok:
                    found = True
                    break
                time.sleep(0.1)
            print(f"xcuidrive-proof: after the tap, find {want!r} -> "
                  f"{ok} {body}", file=log)
            if not found:
                print(f"xcuidrive-proof: the tap did not reach the button "
                      f"({want!r} never appeared)", file=log)
                return False
        print(f"xcuidrive-proof: TAP LANDED on {bundle_id} through the "
              f"resident driver (status became `step 1`, `Work` inserted)",
              file=log)
        return True
    finally:
        run(["xcrun", "simctl", "terminate", udid, bundle_id],
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

def xcuidrive_stop_all():
    """Every resident runner told to quit, then killed if it lingers,
    then SHOWN gone: a leaked xcodebuild would sit on the pool device
    into the next run."""
    if not _drive_procs:
        return
    count = len(_drive_procs)
    for udid in list(_drive_procs):
        xcuidrive_stop(udid)
    left = subprocess.run(["pgrep", "-fl", "KayaDrive-Runner"],
                          stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                          check=False, **TEXT).stdout.strip()
    print(f"run-sim: xcui drivers stopped ({count}); runner "
          f"processes left: {left or 'none'}", file=sys.stderr, flush=True)
    _drive_procs.clear()


# ------------------------------------------------------------- the pool
# The iPad's legs are tracked apart from the phone pool's: a running pad
# leg must not count against the phone pool's saturation gate.
LEGS_DIR = pathlib.Path(tempfile.mkdtemp())
PREP_DIR = pathlib.Path(tempfile.mkdtemp())
DRIVE_DIR = pathlib.Path(tempfile.mkdtemp())

# THE FLIGHT RECORDER (tools/lib/flightrec_lane.py). This lane had none
# while it was the lane with the intermittent legs, so every rerun
# erased the only evidence (docs/deferred.md's ios-flaky entry).
FR = flightrec_lane.IosRecorder(ROOT)

_dev_slots = list(range(POOL))
_slots_lock = threading.Condition()
_pad_lock = threading.Lock()
_leg_names = []
_leg_threads = []
_pad_threads = []
_prep_results = {}
_prep_threads = []
_prep_joined = False
status = 0


# The media suite's server on this lane's own port (tools/lib/media_server.py
# LANE_PORTS): up only while a media_ leg is queued, proven gone on exit.
MEDIA_PORT = media_server.LANE_PORTS["ios"]
MEDIA_URL = f"http://{media_server.HOST}:{MEDIA_PORT}"
MEDIA = contextlib.ExitStack()


def media_queued():
    mode = os.environ.get("KAYA_EXCLUSIVE", "")
    suites = lane.SUITES if SUITE == "all" else (SUITE,)
    return any(media_server.serves(name) and only.wanted(name)
               and not (mode in ("only", "skip")
                        and (mode == "only") != (name in lane.EXCLUSIVE))
               for suite in suites for name in lane.suite_legs(suite))


def software_keyboard(udids, up):
    """A10 (docs/safe-area-plan.md §7): the setting that raises the software
    keyboard on the pool, written and READ BACK on every device; the
    devices whose reading disagrees, each with what it read."""
    domain, key = lane.SOFTWARE_KEYBOARD_PREF
    want = "0" if up else "1"
    wrong = []
    for udid in udids:
        run(["timeout", "30", "xcrun", "simctl", "spawn", udid, "defaults",
             "write", domain, key, "-bool", "NO" if up else "YES"],
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        got = out_of(["xcrun", "simctl", "spawn", udid, "defaults", "read",
                      domain, key], timeout_s=30).strip()
        if got != want:
            wrong.append(f"{udid} reads {got or 'nothing'!r}, wanted {want}")
    return wrong


def cleanup():
    with contextlib.suppress(RuntimeError):
        MEDIA.close()
    if UDIDS:
        restored = [*UDIDS, *([PAD_UDID] if PAD_UDID else [])]
        wrong = software_keyboard(restored, False)
        print(f"run-sim: the software keyboard setting put back on "
              f"{len(restored) - len(wrong)} of {len(restored)} device(s)"
              + (f"; {'; '.join(wrong)}" if wrong else " (read back 1)"),
              file=sys.stderr, flush=True)
    xcuidrive_stop_all()
    FR.flush()
    shutil.rmtree(LEGS_DIR, ignore_errors=True)
    shutil.rmtree(PREP_DIR, ignore_errors=True)


atexit.register(cleanup)
signal.signal(signal.SIGTERM, lambda *_: sys.exit(143))


def _claim_device():
    with _slots_lock:
        while not _dev_slots:
            _slots_lock.wait()
        return _dev_slots.pop(0)


def _release_device(slot):
    with _slots_lock:
        _dev_slots.append(slot)
        _slots_lock.notify()


def prep_join():
    """Join the backgrounded per-device preparation before ANY leg
    claims a device, then measure clipboard isolation against the final
    device state. Idempotent, so forty calls cost one join."""
    global _prep_joined
    if _prep_joined:
        return
    _prep_joined = True
    _join_started = time.monotonic()
    for t in _prep_threads:
        t.join()
    print(f"run-sim: device preparation joined after waiting "
          f"{int(time.monotonic() - _join_started)}s past the builds",
          file=sys.stderr, flush=True)
    for udid in UDIDS:
        rc = _prep_results.get(udid, "missing")
        if rc != 0:
            die(f"run-sim: device preparation failed (picker-{udid} "
                f"rc={rc}, {PROBE_CODES.get(rc, 'an unclassified code')}"
                f") after {_probe_attempts.get(udid, 0)} export "
                f"attempt(s) — the attempt lines above carry each one's "
                f"time and code")
    xcuidrive_join()
    if not clip_relay_check(UDIDS[0], PAD_UDID):
        sys.exit(1)


_drive_restarts = {}
_drive_killed = set()


def xcuidrive_revive(udid, log):
    """A driver that died is started again BEFORE the next leg on its
    device, so one death costs the leg it died under and not the rest of
    the device's roster (docs/deferred.md, the save-swiftui entry's open
    note, ruled 2026-09-06). The dead one's exit and last words stay on
    the record; the restart is printed with its count."""
    proc = _drive_procs.get(udid)
    if proc is None or proc.poll() is None:
        return
    with _drive_lock:
        _drive_restarts[udid] = _drive_restarts.get(udid, 0) + 1
        count = _drive_restarts[udid]
        _drive_told.discard(udid)
    note = (f"run-sim: the xcui driver on {udid} exited {proc.returncode} "
            f"before this leg — restarting it (restart #{count} on this "
            f"device; the leg it died under keeps its verdict)")
    print(note, file=sys.stderr, flush=True)
    print(note, file=log, flush=True)
    xcuidrive_start(udid)
    result = _drive_results.get(udid, "no result recorded")
    print(f"run-sim: the xcui driver on {udid} after restart #{count}: {result}",
          file=log, flush=True)
    if not result.startswith("ready"):
        print(f"run-sim: the xcui driver on {udid} did not come back: {result}",
              file=sys.stderr, flush=True)


def keep_binary_stamp(name, app):
    info = plistlib.loads((app / "Info.plist").read_bytes())
    with open(LEGS_DIR / f"{name}.sdk", "w", encoding="utf-8") as log:
        for binary in (app / info["CFBundleExecutable"], app / "libkaya_swiftui.dylib"):
            print(f"binary: {binary}", file=log, flush=True)
            got = run(["xcrun", "vtool", "-show-build", str(binary)], stdout=log, stderr=log)
            print(f"vtool exit: {got.returncode}", file=log)


def _leg_worker(name, args, kwargs, pad):
    keep_binary_stamp(name, args[0])
    with open(LEGS_DIR / f"{name}.log", "w", encoding="utf-8",
              errors="replace", buffering=1) as log:
        if pad:
            _pad_lock.acquire()
            udid, slot = PAD_UDID, "pad"
        else:
            slot = _claim_device()
            udid = UDIDS[slot]
        xcuidrive_revive(udid, log)
        t0 = time.monotonic()
        try:
            ok = run_swiftui_on(udid, slot, *args, log=log, **kwargs)
            # THE REVIVAL WATCHED: with this device named, its driver is
            # killed after the first leg, so the next leg's restart prints
            # rather than being trusted (the slow-probe hook's shape).
            if os.environ.get("KAYA_IOS_KILL_DRIVER_TEST") == udid:
                with _drive_lock:
                    first = udid not in _drive_killed
                    _drive_killed.add(udid)
                proc = _drive_procs.get(udid)
                if first and proc is not None and proc.poll() is None:
                    proc.kill()
                    proc.wait()
                    print(f"run-sim: KAYA_IOS_KILL_DRIVER_TEST — killed the "
                          f"xcui driver on {udid} after {name}", file=log,
                          flush=True)
        finally:
            if pad:
                _pad_lock.release()
            else:
                _release_device(slot)
        secs = int(time.monotonic() - t0)
        (LEGS_DIR / f"{name}.secs").write_text(f"{secs}\n",
                                               encoding="utf-8")
        (LEGS_DIR / f"{name}.verdict").write_text(
            f"{'PASS' if ok else 'FAIL'}\n", encoding="utf-8")


def _proof_worker(name, app, bundle_id):
    keep_binary_stamp(name, app)
    with open(LEGS_DIR / f"{name}.log", "w", encoding="utf-8",
              errors="replace", buffering=1) as log:
        slot = _claim_device()
        t0 = time.monotonic()
        try:
            ok = xcuidrive_proof(UDIDS[slot], log, app, bundle_id)
        finally:
            _release_device(slot)
        secs = int(time.monotonic() - t0)
        (LEGS_DIR / f"{name}.secs").write_text(f"{secs}\n",
                                               encoding="utf-8")
        (LEGS_DIR / f"{name}.verdict").write_text(
            f"{'PASS' if ok else 'FAIL'}\n", encoding="utf-8")


def xcuidrive_pan_witness(udid, log, app, bundle_id):
    """A REAL PAN IN THE EMPTY AREA RIGHT OF THE ROWS scrolls kaya's scroll
    — the scroll ruling of 2026-09-02, witnessed by the one instrument
    that found the 79pt strip: the driver drags at the window's middle,
    where every pan died while the viewport hugged its labels, and row 1
    must move. The scene's expect_breadth holds the geometry on all five
    lanes; this holds the user's gesture on the one lane that has hands."""
    run(["xcrun", "simctl", "install", udid, str(app)], stdout=log,
        stderr=log)
    run(["xcrun", "simctl", "terminate", udid, bundle_id],
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    container = out_of(["xcrun", "simctl", "get_app_container", udid,
                        bundle_id]).strip()
    penv = dict(os.environ,
                SIMCTL_CHILD_KAYA_SWIFTUI_LIB=f"{container}/libkaya_swiftui.dylib")
    if run(["xcrun", "simctl", "launch", udid, bundle_id], stdout=log,
           stderr=log, env=penv).returncode != 0:
        print(f"xcuidrive-pan: {bundle_id} would not launch", file=log)
        return False
    try:
        ok, body = xcuidrive(udid, f"attach {bundle_id}")
        print(f"xcuidrive-pan: attach -> {ok} {body}", file=log)
        if not ok:
            return False
        ok, body = xcuidrive(udid, "frame")
        if not ok:
            return False
        _x, _y, width, height = _frame_of(body)
        before = None
        for _ in range(50):
            ok, body = xcuidrive(udid, "find row 1")
            if ok:
                before = _frame_of(body)
                break
            time.sleep(0.1)
        print(f"xcuidrive-pan: row 1 before -> {ok} {body}", file=log)
        if before is None:
            return False
        mid = width // 2
        ok, body = xcuidrive(udid, f"drag {mid} {int(height * 0.8)} {mid} "
                                   f"{int(height * 0.35)} 60")
        if not ok:
            print(f"xcuidrive-pan: drag -> {body}", file=log)
            return False
        time.sleep(0.8)
        ok, body = xcuidrive(udid, "find row 1")
        print(f"xcuidrive-pan: row 1 after -> {ok} {body}", file=log)
        if not ok:
            return False
        after = _frame_of(body)
        moved = before[1] - after[1]
        if moved < 100:
            print(f"xcuidrive-pan: a pan at x={mid} moved row 1 by {moved}pt "
                  f"— the viewport does not span the window's width", file=log)
            return False
        print(f"xcuidrive-pan: PAN LANDED at x={mid}: row 1 moved {moved}pt",
              file=log)
        return True
    finally:
        run(["xcrun", "simctl", "terminate", udid, bundle_id],
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def _witness_worker(name, fn, app, bundle_id):
    keep_binary_stamp(name, app)
    with open(LEGS_DIR / f"{name}.log", "w", encoding="utf-8",
              errors="replace", buffering=1) as log:
        slot = _claim_device()
        t0 = time.monotonic()
        try:
            ok = fn(UDIDS[slot], log, app, bundle_id)
        finally:
            _release_device(slot)
        secs = int(time.monotonic() - t0)
        (LEGS_DIR / f"{name}.secs").write_text(f"{secs}\n",
                                               encoding="utf-8")
        (LEGS_DIR / f"{name}.verdict").write_text(
            f"{'PASS' if ok else 'FAIL'}\n", encoding="utf-8")


def queue_xcuidrive_pan(app, bundle_id):
    prep_join()
    name = "xcuidrive-pan"
    _leg_names.append(name)
    th = threading.Thread(target=_witness_worker,
                          args=(name, xcuidrive_pan_witness, app, bundle_id))
    th.start()
    _leg_threads.append(th)


def queue_xcuidrive_proof(app, bundle_id):
    """The driver's app-widget proof rides the pool like a leg and
    reports like one (admission is its dialog proof)."""
    prep_join()
    name = "xcuidrive-proof"
    _leg_names.append(name)
    th = threading.Thread(target=_proof_worker, args=(name, app, bundle_id))
    th.start()
    _leg_threads.append(th)


# ONE FILTER ON THE MATRIX (tools/lib/only.py): `KAYA_ONLY=sheet,tasks`
# takes every suite's leg whose name starts with a prefix, and a filter that
# matches no leg is refused rather than a verdict over nothing.
_selected = 0


def queue_leg(name, *args, pad=False, **kwargs):
    global _selected
    if not only.wanted(name):
        return
    _selected += 1
    # THE MATRIX-WIDE TOKEN (tools/lib/exclusive.py): start nothing while
    # another lane holds it; for this lane's exclusive legs, empty the pool
    # first, then hold it and run the leg inline.
    exclusive.wait("ios", name)
    mode = os.environ.get("KAYA_EXCLUSIVE", "")
    if (mode == "only") != (name in lane.EXCLUSIVE) and mode in ("only", "skip"):
        return
    prep_join()
    _leg_names.append(name)
    if name in lane.EXCLUSIVE:
        for t in [*_leg_threads, *_pad_threads]:
            t.join()
        with exclusive.hold("ios", name):
            _leg_worker(name, args, kwargs, pad)
        return
    # Recording is suppressed on the pad: the fiducial scheme indexes
    # films by phone-pool slot and the pad has none.
    if pad:
        t = threading.Thread(target=_leg_worker,
                             args=(name, args, kwargs, True))
        t.start()
        _pad_threads.append(t)
        return
    t = threading.Thread(target=_leg_worker,
                         args=(name, args, kwargs, False))
    t.start()
    _leg_threads.append(t)
    # Watchdog: no slot freeing for 3 minutes is never legitimate — legs
    # are bounded far tighter — and a wedged pool must die loudly rather
    # than silently absorb tens of legs.
    spins = 0
    while sum(t.is_alive() for t in _leg_threads) >= len(UDIDS):
        spins += 1
        if spins > 900:
            die(f"pool wedged: {sum(t.is_alive() for t in _leg_threads)} "
                f"legs running, none finishing; "
                f"queued={len(_leg_names)}")
        time.sleep(0.2)


def drain():
    global status
    for t in [*_leg_threads, *_pad_threads]:
        t.join()
    _leg_threads.clear()
    _pad_threads.clear()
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
        print(f"{name}: {verdict} ({secs}s)", flush=True)
        # THE JOURNAL TAKES EVERY LEG, pass or fail: an intermittent
        # leg is only legible against its own history.
        FR.ios_leg(name, verdict, 0 if secs == "?" else int(secs),
                   LEGS_DIR / f"{name}.log")
    _leg_names.clear()


_t0 = time.monotonic()


def timing(phase):
    global _t0
    print(f"TIMING {phase} {int(time.monotonic() - _t0)}s", flush=True)
    _t0 = time.monotonic()


# The guests must know they are being filmed: the harness holds its
# window briefly after the last step when recording, and a simulator
# child only sees SIMCTL_CHILD_-prefixed variables.
if os.environ.get("KAYA_RECORD"):
    os.environ["SIMCTL_CHILD_KAYA_RECORD"] = "1"
boot_pool()
_keyboard_wrong = software_keyboard([*UDIDS, PAD_UDID], True)
if _keyboard_wrong:
    die("run-sim: the software keyboard did not stay up on the pool ("
        + "; ".join(_keyboard_wrong) + ") — every typing leg would meet A9's "
        "no-keyboard refusal (docs/safe-area-plan.md A10)")
print(f"run-sim: the software keyboard is up on {len(UDIDS) + 1} device(s) "
      f"(read back 0)", file=sys.stderr, flush=True)
_unread = [f"{u} ({raw})" for u in [*UDIDS, PAD_UDID]
           for fields, raw in [provider_indexer(u)] if fields is None]
if _unread:
    die("run-sim: no LocalStorage indexer reading on " + "; ".join(_unread)
        + " — the picker legs' provider wait would wait blind (docs/traps.md, "
        "the iOS save press)")
xcuidrive_launch_all()
# BEFORE ANY LEG: can each phone export and reopen a file through
# LocalStorage? BACKGROUNDED here and JOINED IN queue_leg (prep_join),
# because this needs only booted devices while the build phase that
# follows needs no devices.
for _udid in UDIDS:
    def _prep(u=None):
        # Timed per device: the admission is off the critical path only
        # while it finishes under the swift build it overlaps, and a
        # slow-flow re-probe (76) costs a minute (the 551s iOS lane of
        # 2026-09-01 carried two).
        xcuidrive_wait(u)
        _prep_started = time.monotonic()
        _prep_results[u] = picker_prepare(u)
        print(f"run-sim: LocalStorage admission on {u} took "
              f"{int(time.monotonic() - _prep_started)}s (rc="
              f"{_prep_results[u]}) over {_probe_attempts.get(u, 0)} "
              f"export attempt(s)", file=sys.stderr, flush=True)
    _t = threading.Thread(target=_prep, kwargs={"u": _udid})
    _t.start()
    _prep_threads.append(_t)
# A recovery erases and reboots one device; recording mode cannot start
# its suite-long sessions until that possibility has been retired.
if os.environ.get("KAYA_RECORD"):
    prep_join()
rec_suite_start()
timing("boot")
lane_health.ios_report("ios", "start", [u for u in [*UDIDS, PAD_UDID] if u])
if media_queued():
    MEDIA.enter_context(media_server.serving(
        media_server.HOST, MEDIA_PORT, log=ROOT / "target/ios-media-server.log"))

SDKROOT_SIM = out_of(["xcrun", "-sdk", "iphonesimulator",
                      "--show-sdk-path"]).strip()

# Clean slate: a stale main.swift once put the LAYOUT guest inside the
# milestone2 bundle.
shutil.rmtree(BUNDLES, ignore_errors=True)

if media_queued():
    MEDIAREMOTE_SIM.parent.mkdir(parents=True, exist_ok=True)
    if run(["xcrun", "-sdk", "iphonesimulator", "clang", "-isysroot", SDKROOT_SIM,
            "-target", f"arm64-apple-ios{IOS_MIN}-simulator", "-framework",
            "CoreFoundation", "tools/ios/mediaremote.c", "-o",
            str(MEDIAREMOTE_SIM)]).returncode != 0:
        sys.exit(1)


# THE C COMPILER FOR THIS TARGET IS XCODE'S, NOT THE SHELL'S (the same
# choice the cgo and pyhost.c builds below already make). The dev shell's
# `clang` is nix's cc-wrapper: it injects `-mmacos-version-min` and then
# refuses its own argument beside the simulator's —
#   clang: error: invalid argument '-mmacos-version-min=14.0' not allowed
#          with '-mios-simulator-version-min=26.5'
# — which is what `cc-rs` meets the moment a dependency has C in it
# (measured 2026-09-09, rusqlite's bundled sqlite3.c; the wrapper prints
# its own warning saying it is not built for cross targets). cc-rs reads
# CC_<target> with the dashes and with underscores; both are set.
CC_SIM = out_of(["xcrun", "-sdk", "iphonesimulator", "-f", "clang"]).strip()
AR_SIM = out_of(["xcrun", "-sdk", "iphonesimulator", "-f", "ar"]).strip()
IOS_SIM_TARGET = "aarch64-apple-ios-sim"


def cargo_ios(args):
    env = dict(os.environ, SDKROOT=SDKROOT_SIM)
    for name, tool in (("CC", CC_SIM), ("AR", AR_SIM)):
        env[f"{name}_{IOS_SIM_TARGET}"] = tool
        env[f"{name}_{IOS_SIM_TARGET.replace('-', '_')}"] = tool
    if content_fresh.cargo(lambda: run(["cargo", *args], env=env).returncode, TARGET_DIR,
                         content_fresh.examples_in(args), "{name}", "run-sim") != 0:
        sys.exit(1)


def verify_built(path):
    if run([str(ROOT / "tools/build-id.py"), "--verify",
            str(path)]).returncode != 0:
        sys.exit(1)


def build_swiftui_dylib():
    """The one iOS backend is the SwiftUI interpreter: every bundle
    embeds its dylib, whatever language the guest is written in. Always
    built fresh — a stale interpreter under a new guest is the
    stale-artifact class. Same marker contract as the mac dylib
    (tools/swiftui/build-dylib.sh), generated here so this lane does
    not depend on the mac lane having run."""
    BUNDLES.mkdir(parents=True, exist_ok=True)
    marker = BUNDLES / "KayaBuildId.swift"
    swiftui_id = out_of([str(ROOT / "tools/build-id.py"),
                         "swiftui"]).strip()
    marker.write_text(
        "// Generated by tools/ios/run-sim.py. Do not edit, do not "
        "commit.\n"
        f'public let kayaSwiftUIBuildIdMarker = '
        f'"kaya-build-id:{swiftui_id}"\n', encoding="utf-8")
    if run(["xcrun", "-sdk", "iphonesimulator", "swiftc",
            "-emit-library", "-target", "arm64-apple-ios17.0-simulator",
            "-import-objc-header", "crates/kaya/include/kaya.h",
            "-pch-output-dir", str(BUNDLES / ".pch"),
            "swift/KayaSwiftUI.swift", "swift/KayaSwiftUIEntry.swift",
            str(marker), "-framework", "UIKit", "-framework",
            "Foundation", "-o",
            str(BUNDLES / "libkaya_swiftui_ios.dylib")]).returncode != 0:
        sys.exit(1)
    if run([str(ROOT / "tools/build-id.py"), "--verify",
            "--component", "swiftui",
            str(BUNDLES / "libkaya_swiftui_ios.dylib")]).returncode != 0:
        sys.exit(1)


PKG_SCRATCH = ROOT / "target/swiftpm-ios"
PKG_TRIPLE = f"arm64-apple-ios{IOS_MIN}-simulator"
# SwiftPM drops the OS version from the triple's directory name, so the
# build's own `debug` symlink names the output rather than the triple.
PKG_MODULES = PKG_SCRATCH / "debug/Modules"
PKG_LIB = PKG_SCRATCH / "debug/libKaya.a"


def build_kaya_package():
    """bindings/swift as the Kaya package target, for the simulator.
    `swift build --triple` alone picks the macOS sysroot and cannot load
    the standard library, so the SDK goes in by hand on both sides
    (docs/HACKING.md's Hand tools row)."""
    if run(["bash", "-c",
            'source "$1/tools/lib/swift-toolchain.sh" && shift && '
            'kaya_swift "$@"', "_", str(ROOT), "build",
            "--disable-automatic-resolution",
            "--scratch-path", str(PKG_SCRATCH), "--triple", PKG_TRIPLE,
            "-Xswiftc", "-sdk", "-Xswiftc", SDKROOT_SIM,
            "-Xcc", "-isysroot", "-Xcc", SDKROOT_SIM],
           cwd=ROOT).returncode != 0:
        sys.exit(1)
    if not PKG_LIB.is_file():
        print(f"the Kaya package build left no {PKG_LIB}", file=sys.stderr)
        sys.exit(1)


def with_dylib(app):
    shutil.copy2(BUNDLES / "libkaya_swiftui_ios.dylib",
                 app / "libkaya_swiftui.dylib")
    return app


def queue_scene_leg(suite, scene, name, app, bundle_id, selftest,
                    scene_arg, pad=False, appearance="", landscape=False):
    """One leg from the module's tables: the MODS entry supplies the
    cut/drop/keep/extra the leg asserts (tools/lib/lanes/ios.py). A
    `landscape` leg runs a bundle pinned to landscape (make_bundle) and
    appends the lane's reading of it (docs/safe-area-plan.md §5.4)."""
    mods = lane.MODS.get((suite, scene), {})
    # ONE PAIR OR A LIST OF THEM: a relaunch scene drops the resize AND
    # its assertion, which sit on either side of the second act.
    drop = mods.get("drop", ())
    drops = tuple(drop) if drop and isinstance(drop[0], (tuple, list)) else (
        (tuple(drop),) if drop else ())
    extra = lane.PAD_EXTRAS.get(scene, "") if pad else mods.get("extra",
                                                                "")
    if landscape:
        extra = "; ".join(x for x in (lane.LANDSCAPE_READING, extra) if x)
    queue_leg(name, app, bundle_id, name, selftest, scene_arg,
              extra, mods.get("cut", ""), mods.get("keep", ""),
              drops, appearance, pad=pad)


def suite_end(phase):
    """The interleave rule (2026-08-20): under `all` the phases
    interleave — draining between families queued the ~75s clipboard
    whales behind each other and the serialization was the whole
    matrix's bound. A single-suite run and recording mode keep the old
    serial shape (a film wants its legs in order)."""
    if SUITE == "all" and not os.environ.get("KAYA_RECORD"):
        timing(f"{phase}-built+queued")
    else:
        drain()
        timing(f"{phase}-build+legs")


if SUITE in ("swift", "all"):
    cargo_ios(["build", "--locked", "--target", "aarch64-apple-ios-sim",
               "--lib"])
    # Every app bundle below links this archive; verify it once, here.
    verify_built(TARGET_DIR / "libkaya.a")
    build_swiftui_dylib()
    build_kaya_package()
    # A FILTERED RUN BUILDS ONLY WHAT IT RUNS (tools/lib/only.py).
    def _swift_legs(entry):
        scene = lane.swift_scene(entry)[0]
        return ["swift"] if scene == "milestone2" else [
            f"{scene}-swift", f"{scene}dark-swift"]
    SWIFT_BUILT = [e for e in lane.SWIFT_ENTRIES
                   if not only.active() or only.matches(_swift_legs(e))]
    # With more than one input file, swiftc only allows top-level code
    # in a file named main.swift — each scene stages its own.
    builds = []
    for entry in SWIFT_BUILT:
        guest, src = lane.swift_scene(entry)
        stage = BUNDLES / f".stage-{guest}"
        stage.mkdir(parents=True, exist_ok=True)
        shutil.copy2(ROOT / f"guests/swift/{src}.swift",
                     stage / "main.swift")
        companions = []
        if (ROOT / f"guests/swift/{src}+Kaya.swift").is_file():
            companions = [f"guests/swift/{src}+Kaya.swift"]
        blog = open(stage / "build.log", "w", encoding="utf-8")
        p = subprocess.Popen(
            ["bash", "-c",
             'source "$1/tools/lib/swift-toolchain.sh" && shift && '
             'kaya_swift_guestc "$@"', "_", str(ROOT),
             "-sdk", SDKROOT_SIM, "-target",
             f"arm64-apple-ios{IOS_MIN}-simulator",
             "-I", str(PKG_MODULES), "-I", "bindings/swift/CKaya",
             *companions, str(stage / "main.swift"),
             str(PKG_LIB), str(TARGET_DIR / "libkaya.a"),
             "-framework", "UIKit", "-framework", "Foundation",
             "-framework", "CoreFoundation", "-framework",
             "CoreGraphics", "-framework", "QuartzCore",
             "-o", str(BUNDLES / f"{guest}swift-bin")],
            stdout=blog, stderr=blog)
        builds.append((guest, p))
    swift_ok = True
    for guest, p in builds:
        if p.wait() != 0:
            print(f"swift guest build FAILED: {guest}", file=sys.stderr)
            print((BUNDLES / f".stage-{guest}/build.log").read_text(
                encoding="utf-8", errors="replace"), file=sys.stderr)
            swift_ok = False
    for stage in BUNDLES.glob(".stage-*"):
        shutil.rmtree(stage, ignore_errors=True)
    if not swift_ok:
        sys.exit(1)
    # AND EACH BINARY MUST CARRY THE MARKER ITSELF: the id lives in
    # libkaya.a, so it is in this executable only if the archive really
    # was linked in — `-L -lkaya` would let ld64 prefer the .dylib
    # beside it, and the bundle would name a build-machine path outside
    # itself and tell nobody.
    for entry in SWIFT_BUILT:
        guest, _src = lane.swift_scene(entry)
        verify_built(BUNDLES / f"{guest}swift-bin")
        require_ios_sdk(BUNDLES / f"{guest}swift-bin", pathlib.Path(SDKROOT_SIM))
    for entry in SWIFT_BUILT:
        guest, _src = lane.swift_scene(entry)
        # THE DECLARED IDENTITY GOES INTO ONE BUNDLE, the one whose
        # guest declares an identity (make_bundle's opt-in).
        ident = "identity" if guest == "identity" else ""
        app = with_dylib(make_bundle(f"{guest}swift",
                                     f"dev.kaya.{guest}swift",
                                     BUNDLES / f"{guest}swift-bin",
                                     ident,
                                     session=guest in lane.SESSION_SCENES))
        if guest == "scroll":
            queue_xcuidrive_pan(app, "dev.kaya.scrollswift")
        if guest == "milestone2":
            queue_xcuidrive_proof(app, "dev.kaya.milestone2swift")
            queue_scene_leg("swift", guest, "swift", app,
                            "dev.kaya.milestone2swift", "1", "milestone2")
        elif guest == "canvas":
            # BOTH APPEARANCES, one bundle: every simulator this lane
            # boots is light, so the dark half of expect_ink's frozen
            # string is never evaluated without the dark leg
            # (docs/canvas-plan.md phase 4).
            queue_scene_leg("swift", guest, "canvas-swift", app,
                            "dev.kaya.canvasswift", guest, guest)
            queue_scene_leg("swift", guest, "canvasdark-swift", app,
                            "dev.kaya.canvasswift", guest, guest,
                            appearance="dark")
        else:
            queue_scene_leg("swift", guest, f"{guest}-swift", app,
                            f"dev.kaya.{guest}swift", guest, guest)
    suite_end("swift")

# The Go guest suite: THE SCENE LIST THE SWIFT SUITE'S ENTRY FOR ENTRY
# (minus the rust-only canvas scenes), so the two are comparable leg for
# leg (invariant 1). NOT NARROWER, and nothing enforces it: check-steps'
# wired() keys on scene x runner and never on language, so any future
# divergence has to be written down in the module.
if SUITE in ("go", "all"):
    cargo_ios(["build", "--locked", "--target", "aarch64-apple-ios-sim",
               "--lib"])
    verify_built(TARGET_DIR / "libkaya.a")
    build_swiftui_dylib()
    # cgo needs a cross compiler; both the triple and sysroot ride CC
    # because cgo uses CC to LINK as well as compile.
    clang = out_of(["xcrun", "-sdk", "iphonesimulator", "-f",
                    "clang"]).strip()
    go_cc = (f"{clang} -target arm64-apple-ios{IOS_MIN}-simulator "
             f"-isysroot {SDKROOT_SIM}")
    # ONE CROSS-BUILD FOR THE WHOLE SUITE: guests/go/cmd imports every
    # scene library and picks one from KAYA_SELFTEST.
    if run(["go", "build", "-o", str(BUNDLES / "go-bin"),
            "dev.kaya/guests/go/cmd"],
           env=dict(os.environ, CGO_ENABLED="1", GOOS="ios",
                    GOARCH="arm64", CC=go_cc)).returncode != 0:
        sys.exit(1)
    # The marker test: the id is in this executable only if libkaya.a
    # really was linked in (the go #cgo line's -force_load shape).
    verify_built(BUNDLES / "go-bin")
    for guest in lane.GO_SCENES:
        ident = "identity" if guest == "identity" else ""
        app = with_dylib(make_bundle(f"{guest}go", f"dev.kaya.{guest}go",
                                     BUNDLES / "go-bin", ident,
                                     session=guest in lane.SESSION_SCENES))
        if guest == "milestone2":
            queue_scene_leg("go", guest, "go", app,
                            "dev.kaya.milestone2go", "1", "milestone2")
        else:
            queue_scene_leg("go", guest, f"{guest}-go", app,
                            f"dev.kaya.{guest}go", guest, guest)
    # THE TEXT EDITOR (docs/editor-plan.md): Go with no swift guest to
    # mirror; its cut and keep ride the module's MODS.
    app = with_dylib(make_bundle("editorgo", "dev.kaya.editorgo",
                                 BUNDLES / "go-bin"))
    queue_scene_leg("go", "editor", "editor-go", app, "dev.kaya.editorgo",
                    "editor", "editor")
    queue_scene_leg("go", "editortabs", "editortabs-go", app, "dev.kaya.editorgo",
                    "editortabs", "editortabs")
    # The Format menu on the bar above the keyboard (docs/phone-format-plan.md §4).
    queue_scene_leg("go", "editorkeyboard", "editorkeyboard-go", app, "dev.kaya.editorgo",
                    "editorkeyboard", "editorkeyboard")
    # The editor across the platform's continuation (docs/restoration-plan.md SR17).
    queue_scene_leg("go", "editorrestore", "editorrestore-go", app, "dev.kaya.editorgo",
                    "editorrestore", "editorrestore")
    # THE CHAT APP (docs/chat-plan.md): Go alone by R1.
    app = with_dylib(make_bundle("chatgo", "dev.kaya.chatgo",
                                 BUNDLES / "go-bin"))
    queue_scene_leg("go", "chat", "chat-go", app, "dev.kaya.chatgo",
                    "chat", "chat")
    # Chat across the platform's continuation (docs/restoration-plan.md SR17).
    queue_scene_leg("go", "chatrestore", "chatrestore-go", app, "dev.kaya.chatgo",
                    "chatrestore", "chatrestore")
    # The same app's calls (docs/capture-plan.md §8).
    queue_scene_leg("go", "chatcall", "chatcall-go", app, "dev.kaya.chatgo",
                    "chatcall", "chatcall")
    # The same app with the keyboard up (docs/safe-area-plan.md A15).
    queue_scene_leg("go", "chatkeyboard", "chatkeyboard-go", app,
                    "dev.kaya.chatgo", "chatkeyboard", "chatkeyboard")
    # And pinned to landscape, the keyboard over the thread
    # (docs/safe-area-plan.md A17).
    turned = with_dylib(make_bundle("chatgoland", "dev.kaya.chatgoland",
                                    BUNDLES / "go-bin", landscape=True))
    queue_scene_leg("go", "chatkeyboardland", "chatkeyboardland-go", turned,
                    "dev.kaya.chatgoland", "chatkeyboardland", "chatkeyboardland",
                    landscape=True)
    suite_end("go")

# THE PYTHON GUEST SUITE (docs/python-mobile-plan.md): CPython embedded
# in ONE bundle, booted by a C host (pyhost.c) whose main thread enters
# kaya_run as every iOS guest does. The framework comes off the flake's
# pin (KAYA_CPYTHON_IOS); the stdlib stages as plain directories (§D5's
# simulator exemption).
if SUITE in ("python", "all"):
    cpython = os.environ.get("KAYA_CPYTHON_IOS", "")
    if not cpython or not pathlib.Path(cpython).is_dir():
        print("run-sim: KAYA_CPYTHON_IOS is unset or not a directory — "
              "the dev", file=sys.stderr)
        print("  shell exports it (flake.nix's cpythonIos); re-enter nix "
              "develop", file=sys.stderr)
        sys.exit(1)
    pyfw = pathlib.Path(cpython) / "ios-arm64_x86_64-simulator"
    cargo_ios(["build", "--locked", "--target", "aarch64-apple-ios-sim",
               "--lib"])
    verify_built(TARGET_DIR / "libkaya.a")
    build_swiftui_dylib()
    if run(["xcrun", "-sdk", "iphonesimulator", "clang", "-target",
            f"arm64-apple-ios{IOS_MIN}-simulator", "tools/ios/pyhost.c",
            "-I", str(pyfw / "Python.framework/Headers"), "-F",
            str(pyfw), "-framework", "Python", "-Wl,-rpath,@executable_path/Frameworks",
            f"-Wl,-force_load,{TARGET_DIR / 'libkaya.a'}",
            "-framework", "UIKit", "-framework", "Foundation",
            "-framework", "CoreFoundation", "-framework", "CoreGraphics",
            "-framework", "QuartzCore", "-o",
            str(BUNDLES / "pyhost-bin")]).returncode != 0:
        sys.exit(1)
    # THE FORCE_LOAD WALL (plan §D3, measured both directions): without
    # it the link keeps only what the host itself calls, and
    # ctypes.CDLL(None) resolves NOTHING — silently. Checked on the
    # path nobody can avoid, by the export the binding's spec handshake
    # reads first.
    exports = out_of(["nm", "-gU", str(BUNDLES / "pyhost-bin")])
    if not any(line.endswith(" _kaya_spec_hash")
               for line in exports.splitlines()):
        print("run-sim: pyhost-bin does not export kaya_spec_hash — "
              "libkaya.a", file=sys.stderr)
        print("  was linked without -Wl,-force_load, and every ctypes "
              "lookup in", file=sys.stderr)
        print("  the guest would answer NULL with no error anywhere",
              file=sys.stderr)
        sys.exit(1)
    verify_built(BUNDLES / "pyhost-bin")
    # The home, assembled once: the shared pure stdlib minus its test
    # weight (172 of 233 MB), then the sim slice's arch files over it.
    # Store paths are read-only; the bundle copy must be writable for
    # simctl install's copyfile.
    pyhome = BUNDLES / "py-home"
    shutil.rmtree(pyhome, ignore_errors=True)
    (pyhome / "lib/python3.15").mkdir(parents=True)
    for rsync_args in (
            [f"{cpython}/lib/python3.15/",
             str(pyhome / "lib/python3.15/")],
            [f"{pyfw}/lib-arm64/python3.15/",
             str(pyhome / "lib/python3.15/")]):
        if run(["rsync", "-a", "--exclude", "test", "--exclude",
                "idlelib", "--exclude", "tkinter", "--exclude",
                "turtledemo", "--exclude", "__pycache__",
                *rsync_args]).returncode != 0:
            sys.exit(1)
    run(["chmod", "-R", "u+w", str(pyhome)])
    app = with_dylib(make_bundle("pyhost", "dev.kaya.pyhost",
                                 BUNDLES / "pyhost-bin",
                                 identity=app_identity.manifest_for(app_identity.HOSTS["pyhost"]),
                                 session=any(s in lane.SESSION_SCENES for s in lane.PYTHON_SCENES)))
    (app / "Frameworks").mkdir(exist_ok=True)
    (app / "app").mkdir(exist_ok=True)
    shutil.copytree(pyfw / "Python.framework",
                    app / "Frameworks/Python.framework")
    run(["chmod", "-R", "u+w", str(app / "Frameworks")])
    shutil.copytree(pyhome, app / "python")
    shutil.copy2(ROOT / "tools/pyhost-main.py", app / "app/main.py")
    for entry in lane.PYTHON_SCENES:
        shutil.copy2(ROOT / f"guests/python/{lane.PYTHON_GUEST.get(entry, entry)}.py",
                     app / f"app/{entry}.py")
    shutil.copytree(ROOT / "bindings/python/kaya", app / "app/kaya")
    shutil.rmtree(app / "app/kaya/__pycache__", ignore_errors=True)
    for entry in lane.PYTHON_SCENES:
        queue_scene_leg("python", entry, f"{entry}-python", app,
                        "dev.kaya.pyhost", entry, entry)
        if entry in lane.PYTHON_DARK:
            queue_scene_leg("python", entry, f"{entry}dark-python", app,
                            "dev.kaya.pyhost", entry, entry, appearance="dark")
    suite_end("python")

if SUITE in ("rust-swiftui", "all"):
    # Rust entrypoints + SwiftUI backend: one cargo example per scene,
    # the bundle executable is the example's main, kaya::run dlopens the
    # embedded dylib. The scene order, per-leg cuts and iPad siblings
    # come off the module's tables, and each MODS entry names its plan.
    build_swiftui_dylib()
    # A FILTERED RUN BUILDS ONLY WHAT IT RUNS (tools/lib/only.py): the
    # example of a scene none of whose legs is wanted is not built.
    RUST_BUILT = [scene for scene in lane.RUST_SCENES
                  if not only.active() or only.matches(
                      ["rust-swiftui" if scene == "milestone2"
                       else f"{scene}-swiftui",
                       f"{scene}-swiftui-pad", f"{scene}dark-swiftui",
                       f"{scene}land-swiftui"])]
    # ONE CARGO CALL FOR EVERY EXAMPLE (docs/traps.md, the iOS lane's
    # serial example builds).
    if RUST_BUILT:
        cargo_ios(["build", "--locked", "--target", "aarch64-apple-ios-sim",
                   *(arg for scene in RUST_BUILT
                     for arg in ("--example", lane.rust_example(scene)))])
        timing("swiftui-examples-built")
    for scene in RUST_BUILT:
        example = lane.rust_example(scene)
        if scene == "milestone2":
            app = with_dylib(make_bundle(
                "milestone2rs-swiftui", "dev.kaya.rustswiftui",
                TARGET_DIR / f"examples/{example}"))
            queue_scene_leg("rust-swiftui", scene, "rust-swiftui", app,
                            "dev.kaya.rustswiftui", "1", "milestone2")
            continue
        # THE DECLARED IDENTITY GOES INTO ONE BUNDLE, the one whose
        # guest declares an identity — make_bundle's opt-in, and exactly
        # what expect_app_icon reads.
        ident = "identity" if scene == "identity" else ""
        app = with_dylib(make_bundle(
            f"{scene}rs-swiftui", f"dev.kaya.{scene}swiftui",
            TARGET_DIR / f"examples/{example}", ident,
            session=scene in lane.SESSION_SCENES))
        queue_scene_leg("rust-swiftui", scene, f"{scene}-swiftui", app,
                        f"dev.kaya.{scene}swiftui", scene, scene)
        if scene in lane.PAD_EXTRAS:
            # The iPad sibling — the only observations of the
            # regular-width lowering (the module's PAD_EXTRAS carries
            # what each asserts; table's is empty by decision 5's
            # design, buying that the native path executes at all).
            queue_scene_leg("rust-swiftui", scene,
                            f"{scene}-swiftui-pad", app,
                            f"dev.kaya.{scene}swiftui", scene, scene,
                            pad=True)
        if scene in lane.DARK_EXTRAS:
            queue_scene_leg("rust-swiftui", scene, f"{scene}dark-swiftui", app,
                            f"dev.kaya.{scene}swiftui", scene, scene,
                            appearance="dark")
        if scene in lane.LANDSCAPE_EXTRAS:
            turned = with_dylib(make_bundle(
                f"{scene}rs-swiftui-land", f"dev.kaya.{scene}landswiftui",
                TARGET_DIR / f"examples/{example}", landscape=True))
            queue_scene_leg("rust-swiftui", scene, f"{scene}land-swiftui", turned,
                            f"dev.kaya.{scene}landswiftui", scene, scene,
                            landscape=True)
    suite_end("swiftui")

# The interleaved pool's one collection point.
drain()
if SUITE == "all" and not os.environ.get("KAYA_RECORD"):
    timing("all-legs-drained")
try:
    MEDIA.close()
except RuntimeError as e:
    print(f"run-sim: {e}", file=sys.stderr)
    status = 1

if not rec_suite_stop():
    status = 1
timing("stills-extraction")
lane_health.ios_report("ios", "end", [u for u in [*UDIDS, PAD_UDID] if u])
if not xcuidrive_census():
    status = 1
# Suites accumulate failures rather than abort, so a truncated log must
# still end with the answer: a killed lane otherwise reads exactly like
# a complete one, which is how an ios run that reached no leg at all was
# read as a pass (2026-08-29). tools/check-gates.py holds all five
# runners to this.
exclusive.summary("ios")
only.summary("run-sim", _selected)
if status == 0:
    print("run-sim: ALL PASS")
else:
    print("run-sim: FAILURES ABOVE")
sys.exit(status)
