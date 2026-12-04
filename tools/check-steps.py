#!/usr/bin/env python3
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent / "lib"))
from kaya_gate import ROOT, dev_shell_or_die

dev_shell_or_die()

# Lint the shared .steps scripts. The first clause: container-kind
# targets index widgets by CREATION order, which legitimately differs per
# language (statement-shaped construction is parent-first, expression
# trees are children-first — docs/traps.md's children-first family), so a
# container is targetable only through a key or the blessed unique #0.

import ast
import contextlib
import hashlib
import io
import platform
import re
import shutil
import subprocess
import tempfile
import time
import types

# Every lane's roster, order and drain structure is DATA
# (docs/runner-conversion-plan.md §2): the clauses below import what the
# runner imports rather than reading its text.
from lanes import android as android_lane
from lanes import ios as ios_lane
from lanes import mac as mac_lane
from lanes import win as win_lane
from packaging import identity as app_identity
import demo_catalog
import flightrec_lane
from packaging import windows as win_package
import scene_cut
import secure_scan
import win_launchers

# Line-buffered stdout: the probes and helper scripts write to the same
# fd, and block-buffered prints would land AFTER output they preceded.
sys.stdout.reconfigure(line_buffering=True)

status = 0


def sub_count(pattern, repl, text, flags=0):
    """re.sub with the number of applications. Rule 6 routes re.subn
    through the prelude's doctor; these perturbations print their
    counts in each clause's own historical words, so they count through
    re.sub instead — same substitutions, same numbers."""
    n = 0

    def _apply(m):
        nonlocal n
        n += 1
        return m.expand(repl)

    return re.sub(pattern, _apply, text, flags=flags), n


def sub_first(pattern, repl, text, flags=0):
    """The first match alone — what re.subn(count=1) did."""
    m = re.compile(pattern, flags).search(text)
    if not m:
        return text, 0
    return text[:m.start()] + m.expand(repl) + text[m.end():], 1


def read_rel(rel):
    return (ROOT / rel).read_text(encoding="utf-8")


STEPS = sorted((ROOT / "tools" / "scenes").glob("*.steps"))
STEPS_TEXT = {p: p.read_text(encoding="utf-8") for p in STEPS}


def steps_rel(p):
    return str(p.relative_to(ROOT))


# --- the container-target lint ----------------------------------------
TARGET_KINDS = (
    "button", "checkbox", "slider", "entry", "label", "column", "row",
    "image", "scroll", "progress", "select", "radio", "grid",
    "textarea", "canvas", "date_picker", "time_picker", "labeled",
    "search", "number_field", "color_picker", "range", "video",
    "secure_field", "segmented", "expander", "surface", "icon", "layers",
)
TARGET_RE = re.compile(r"\b(" + "|".join(TARGET_KINDS) + r")@([^\s;]*)")
INDEX_RE = re.compile(r"\b(" + "|".join(TARGET_KINDS) + r")#([^\s;]*)")


def _unquoted(line):
    quoted = False
    escaped = False
    out = []
    for c in line:
        if quoted:
            out.append(" ")
            if escaped:
                escaped = False
            elif c == "\\":
                escaped = True
            elif c == chr(34):
                quoted = False
        elif c == chr(34):
            quoted = True
            out.append(" ")
        else:
            out.append(c)
    return "".join(out)


def _authored_target(token):
    kind, authored = token.split("@", 1)
    open_at = authored.find("[")
    if open_at >= 0:
        if not authored.endswith("]"):
            return None
        id_ = authored[:open_at]
        key_text = authored[open_at + 1:-1]
        if any(c in id_ for c in "[]@") or "[" in key_text \
                or "]" in key_text:
            return None
        keys = key_text.split(".")
        if not key_text or any(not key for key in keys):
            return None
    else:
        if "]" in authored or "@" in authored:
            return None
        id_, keys = authored, None
    if not id_:
        return None
    return kind, id_, keys


def lint(text, path):
    """Offender lines for one steps script."""
    bad = []
    zero_at = {}
    kinds_seen = {}
    for lineno, line in enumerate(text.splitlines(), 1):
        if line.lstrip().startswith("#"):
            continue
        code = _unquoted(line)
        for match in TARGET_RE.finditer(code):
            token = match.group(0)
            parsed = _authored_target(token)
            if parsed is None:
                bad.append(
                    f"{path}:{lineno}: malformed target {token!r}; "
                    "wanted kind@id or kind@id[key.path] with non-empty "
                    "dot-joined string keys")
                continue
            kind, id_, keys = parsed
            if kind in ("row", "column", "scroll", "grid"):
                suffix = ("" if keys is None
                          else "[" + ".".join(keys) + "]")
                kinds_seen.setdefault(kind, set()).add(
                    "@" + id_ + suffix)
        for match in INDEX_RE.finditer(code):
            kind, index = match.groups()
            token = match.group(0)
            if index != "last" \
                    and re.fullmatch(r"[0-9]+", index) is None:
                bad.append(
                    f"{path}:{lineno}: malformed target {token!r}; "
                    "wanted kind#index with one numeric or last suffix")
                continue
            if kind not in ("row", "column", "scroll", "grid"):
                continue
            # Index 0 of a container kind is blessed on ONE convention:
            # the scene addresses exactly one widget of that kind, so
            # creation order cannot enter. The convention is CHECKED
            # below, not assumed — a Haskell guest builds children first,
            # so an outer container indexes AFTER the inner ones
            # (docs/deferred.md's align-scene entry).
            if index == "0":
                zero_at.setdefault(kind, []).append(lineno)
                kinds_seen.setdefault(kind, set()).add("#0")
                continue
            kinds_seen.setdefault(kind, set()).add("#" + index)
            if index != "last":
                bad.append(f"{path}:{lineno}: {kind}#{index}")
    for kind, lines in zero_at.items():
        if len(kinds_seen.get(kind, set())) > 1:
            others = "/".join(sorted(t for t in kinds_seen[kind]
                                     if t != "#0"))
            for lineno in lines:
                bad.append(
                    f"{path}:{lineno}: {kind}#0 beside {kind}{others} "
                    f"— the scene addresses more than one {kind}, so "
                    f"index 0 is no longer creation-order stable; "
                    f"author a key")
    return bad


def selftest_fail(msg):
    print(f"check-steps: SELF-TEST FAIL ({msg})", file=sys.stderr)
    raise SystemExit(1)


if not lint('click row#1\nexpect column#2 "x"\n', "-"):
    selftest_fail("bad sample passed")
# #0 beside an authored key of the same kind is the shape that broke on
# Haskell (children-first creation).
if not lint('expect_aligned column#0 "stretch"\n'
            'expect_aligned column@x[brokerage] "center"\n', "-"):
    selftest_fail("column#0 beside column@x[brokerage] passed")
# The blessed lone #0 still passes, or every legacy scene reddens.
if lint("expect_fills column#0\nexpect_fills row#0\n", "-"):
    selftest_fail("lone column#0/row#0 refused")
# Both authored forms and a deep string path pass.
if lint('expect_columns column@positions "A|B"\n'
        'expect_columns column@positions[brokerage] "A|B"\n'
        'expect_columns column@positions[brokerage.taxable] "A|B"\n',
        "-"):
    selftest_fail("well-formed authored targets were refused")
# Every delimiter failure the three parsers reject must fail here too.
for target in (
    "column@", "column@positions[]", "column@positions[.a]",
    "column@positions[a.]", "column@positions[a..b]",
    "column@positions[a", "column@positions[a]]",
    "column@positions[[a]", "column@positions][a]",
    "column@positions[a][b]",
):
    grammar_out = lint(f'expect_columns {target} "A|B"\n', "-")
    if not grammar_out:
        selftest_fail(f"malformed target {target} passed")
    if not any(f"malformed target '{target}'" in b
               for b in grammar_out):
        selftest_fail(f"{target} failed for another reason): "
                      + "\n".join(grammar_out))
# Empty or repeated separators must not depend on one parser's split
# defaults.
if lint("click button#0\nclick button#last\n", "-"):
    selftest_fail("well-formed indexed targets were refused")
for target in ("button#", "button##0", "button#0#1", "button#last#"):
    grammar_out = lint(f"click {target}\n", "-")
    if not grammar_out:
        selftest_fail(f"malformed target {target} passed")
    if not any(f"malformed target '{target}'" in b
               for b in grammar_out):
        selftest_fail(f"{target} failed for another reason): "
                      + "\n".join(grammar_out))

for p in STEPS:
    out = lint(STEPS_TEXT[p], steps_rel(p))
    if out:
        print(f"check-steps: {steps_rel(p)} targets a container by "
              f"creation index — only column#0/row#0 "
              f"(unique-by-convention containers) are cross-language "
              f"stable:", file=sys.stderr)
        print("\n".join(out), file=sys.stderr)
        status = 1

# The keyed-target grammar has THREE parsers; the desktop scene reaches
# two, so this source wall keeps Compose on the same route
# (docs/tables-plan.md, dynamic tables).
TARGET_HARNESS = "crates/kaya/src/harness.rs"
TARGET_SWIFT = "swift/KayaSwiftUI.swift"
TARGET_KOTLIN = "android/kaya/src/main/kotlin/dev/kaya/KayaCompose.kt"


def target_surfaces(harness_src=None, swift_src=None, kotlin_src=None):
    """Findings over the three keyed-target parsers; each source is
    None (the real file) or the doctored TEXT a self-test built."""
    findings = []

    def fail(text):
        findings.append("check-steps: " + text)

    def src_of(override, rel):
        if override is not None:
            return override
        try:
            return read_rel(rel)
        except OSError as exc:
            fail(f"cannot read {rel}: {exc}")
            return None

    def section(text, start, stop, label):
        if text is None:
            return None
        at = text.find(start)
        if at < 0:
            fail(f"{label} has no {start!r} block; the keyed-target "
                 f"checker is blind")
            return None
        end = text.find(stop, at + len(start))
        if end < 0:
            fail(f"{label}'s {start!r} block has no {stop!r} boundary; "
                 f"the keyed-target checker is blind")
            return None
        return text[at:end]

    def has_all(text, parts):
        return text is not None and all(part in text for part in parts)

    harness = src_of(harness_src, TARGET_HARNESS)
    swift = src_of(swift_src, TARGET_SWIFT)
    kotlin = src_of(kotlin_src, TARGET_KOTLIN)

    hparse = section(harness, "fn parse_target(spec: &str)",
                     "fn parse_target_kind(", TARGET_HARNESS)
    if hparse is not None and not has_all(hparse, [
        "spec.split_once('@')",
        "authored.find('[')",
        "!authored.ends_with(']')",
        "keys.is_empty() || keys.split('.').any(str::is_empty)",
        "id.contains(['[', ']', '@'])",
        "authored.contains([']', '@'])",
        "(authored, None)",
        "keys: keys.map",
    ]):
        fail("crates/kaya/src/harness.rs target grammar is not "
             "kind@id[key.path] with bare @ preserved")

    if harness is not None and not has_all(harness, [
        "fn resolve_id(&self, kind: TargetKind, id: &str, "
        "keys: Option<&str>)",
        "stage.resolve_id(t.kind, id, t.keys)",
        "*t = Target { kind: t.kind, index, id: None, keys: None }",
    ]):
        fail("crates/kaya/src/harness.rs keyed targets do not carry "
             "keys through Stage::resolve_id")

    htag = section(harness, "fn table_tag_identity(",
                   "/// Format child main-axis extents", TARGET_HARNESS)
    if htag is not None and not has_all(htag, [
        "crate::wire::VALUE_STR => "
        "Some(std::str::from_utf8(payload).ok()?)",
        "crate::wire::VALUE_I64 if len == 8 => None",
        "keys.split('.')",
        "*got == Some(want)",
    ]):
        fail("crates/kaya/src/harness.rs table target matching is not "
             "string-key-only")
    if htag is not None and "if count == 0 || count >" not in htag:
        fail("crates/kaya/src/harness.rs table stamps can resolve "
             "without copy keys")

    stable = section(swift, "private func kayaTableStamp(",
                     "/// Resolves the target grammar", TARGET_SWIFT)
    starget = section(swift, "private func kayaTarget(",
                      "/// An optional leading `window#N`", TARGET_SWIFT)
    if starget is not None and not has_all(starget, [
        'text.firstIndex(of: "@")',
        'authored.firstIndex(of: "[")',
        'authored.last == "]"',
        '!id.contains(where: { $0 == "[" || $0 == "]" || $0 == "@" })',
        '!keyText.contains(where: { $0 == "[" || $0 == "]" })',
        'keyText.split(separator: ".", '
        'omittingEmptySubsequences: false)',
        '!path.contains(where: { $0.isEmpty })',
        '!authored.contains(where: { $0 == "]" || $0 == "@" })',
        'guard !id.isEmpty else { return nil }',
        'registry.first(where: { isLive($0) && $0.a11yId == id })',
    ]):
        fail("swift/KayaSwiftUI.swift target grammar is not "
             "kind@id[key.path] with bare @ preserved")
    if starget is not None and not has_all(starget, [
        'guard text.filter({ $0 == "#" }).count == 1 else '
        '{ return nil }',
        'text.split(separator: "#", omittingEmptySubsequences: false)',
    ]):
        fail("swift/KayaSwiftUI.swift target grammar does not reject "
             "repeated or trailing #")

    if stable is not None and "guard count > 0, count <=" not in stable:
        fail("swift/KayaSwiftUI.swift table stamps can resolve without "
             "copy keys")
    if stable is not None and "encoding: .utf8" not in stable:
        fail("swift/KayaSwiftUI.swift table stamp keys are not strict "
             "UTF-8")

    if (stable is not None and starget is not None) and not (
        "type == valueStr" in stable
        and ('kayaTableStamp(kind == "column" && !$0.sortTag.isEmpty '
             '? $0.sortTag : $0.tag)') in starget
        # Each copy matches under ITS OWN tag's node (2026-09-05, the
        # first-copy read resolved one template of five sharing an id).
        and "$0.a11yId == id && stampOf($0)?.keys == keys" in starget
        and "guard hits.count == 1 else" in starget
    ):
        fail("swift/KayaSwiftUI.swift keyed targets do not resolve "
             "through the table sortTag")

    # A TARGET IS A LIVE WIDGET (docs/traps.md, "A keyed target answers
    # from a popped screen"): destroyed entries out, AND only nodes
    # reachable from a presented root — a popped entry's subtree stays in
    # `nodes`, so the first half alone answered from the dead screen.
    if starget is not None and (
            "kayaScene.nodes[$0.id] === $0 && presented.contains($0.id)"
            not in starget
            or "let live = registry.filter(isLive)" not in starget):
        fail("swift/KayaSwiftUI.swift keyed targets do not filter "
             "destroyed registry entries")
    if starget is not None and (
            "let presented = kayaLiveIds()" not in starget
            or "registry.first(where: { isLive($0) && $0.a11yId == id })"
            not in starget):
        fail("swift/KayaSwiftUI.swift keyed targets answer from an "
             "unpresented root")
    # THE LIVE SET IS THE MAIN THREAD'S (docs/traps.md, the keyed target read
    # off the main thread): a read off it, racing a batch, memoized a partial tree.
    slive = section(swift, "private func kayaLiveIds(", "\n}\n", TARGET_SWIFT)
    if slive is not None and \
            "dispatchPrecondition(condition: .onQueue(.main))" not in slive:
        fail("swift/KayaSwiftUI.swift reads the live set off the main thread")
    for helper in ("kayaTableHorizontal", "kayaTableTrailing"):
        body = section(swift, f"func {helper}(", "\n}\n", TARGET_SWIFT)
        if body is not None and \
                'kayaOnMain({ kayaTarget(spec, "column", kayaScene.columns) })' not in body:
            fail(f"swift/KayaSwiftUI.swift {helper} resolves its target off the "
                 f"main thread")

    sany = section(swift, "private func kayaAnyTarget(",
                   "/// Cut one script LINE", TARGET_SWIFT)
    if sany is not None and \
            'switch String(spec.prefix { $0 != "#" && $0 != "@" })' \
            not in sany:
        fail("swift/KayaSwiftUI.swift target kind extraction does not "
             "stop at the earliest #/@")

    stransition = section(
        swift, "func kayaSelftestAdmissionTransition(",
        "private var kayaSelftestAdmissionState", TARGET_SWIFT)
    sapply = section(
        swift, "private func kayaApply(",
        "private func kayaWindowHasMountedContent(", TARGET_SWIFT)
    smounted = section(
        swift, "private func kayaWindowHasMountedContent(",
        "private func kayaDriveSelftestAdmission(", TARGET_SWIFT)
    sdrive = section(
        swift, "private func kayaDriveSelftestAdmission(",
        "/// The interaction harness's Swift interpreter", TARGET_SWIFT)
    sdiagnosis = section(
        swift,
        '// docs/traps.md, "A scene that never mounts measures an '
        'invisible app".',
        "FileHandle.standardError.write(", TARGET_SWIFT)
    sroot = section(swift, "struct KayaRoot: View {",
                    "// Recording mode tiles", TARGET_SWIFT)
    swift_admission_shape_ok = all(
        part is not None
        for part in (stransition, sapply, smounted, sdrive, sdiagnosis,
                     sroot))
    apply_tail = (
        "if menusTouched {\n"
        "        kayaMenuChanged()\n"
        "    }\n"
        "    kayaDriveSelftestAdmission()\n"
        "}")
    if sapply is not None and (
            sapply.count("kayaDriveSelftestAdmission()") != 1
            or apply_tail not in sapply):
        swift_admission_shape_ok = False
        fail("swift/KayaSwiftUI.swift does not admit the harness at "
             "the completed apply-batch boundary")
    if stransition is not None:
        transition_steps = [
            "if state == .started { return (.started, .none) }",
            "if mounted { return (.started, .start) }",
            "if graceExpired {",
            "return state == .grace ? (.started, .start) : "
            "(state, .none)",
            "if state == .waiting && hasNodes { return (.grace, "
            ".armGrace) }",
            "return (state, .none)",
        ]
        positions = [stransition.find(step)
                     for step in transition_steps]
        if any(at < 0 for at in positions) \
                or positions != sorted(positions) \
                or any(stransition.count(step) != 1
                       for step in transition_steps):
            swift_admission_shape_ok = False
            fail("swift/KayaSwiftUI.swift selftest admission "
                 "transition is not terminal, mounted-first, and "
                 "singly armed")
    if smounted is not None and not has_all(smounted, [
        "window.root != nil",
        "window.entries.contains(where: { $0.root != nil })",
        "window.sections.contains { section in",
        "section.root != nil",
        "section.entries.contains(where: { $0.root != nil })",
    ]):
        swift_admission_shape_ok = False
        fail("swift/KayaSwiftUI.swift mounted-content predicate does "
             "not cover window, section, and navigation roots")
    if sdrive is not None:
        mounted_census = ("let mounted = kayaScene.windows.values"
                          ".contains(where: kayaWindowHasMountedContent)")
        if sdrive.count(mounted_census) != 1:
            swift_admission_shape_ok = False
            fail("swift/KayaSwiftUI.swift selftest admission does not "
                 "inspect every mounted surface")
        drive_steps = [
            "dispatchPrecondition(condition: .onQueue(.main))",
            'ProcessInfo.processInfo.environment["KAYA_SELFTEST"] '
            '!= nil',
            "let (next, effect) = kayaSelftestAdmissionTransition(",
            "mounted: mounted",
            "kayaSelftestAdmissionState = next",
            "switch effect {",
            "case .armGrace:",
            "DispatchQueue.main.asyncAfter(deadline: .now() + "
            "kayaSelftestUnmountedGrace)",
            "kayaDriveSelftestAdmission(graceExpired: true)",
            "case .start:",
            "kayaStartSelftest()",
        ]
        positions = [sdrive.find(step) for step in drive_steps]
        if any(at < 0 for at in positions) \
                or positions != sorted(positions) \
                or any(sdrive.count(step) != 1 for step in drive_steps):
            swift_admission_shape_ok = False
            fail("swift/KayaSwiftUI.swift admission driver is not "
                 "main-thread, state-before-effect, and bounded")
    if sdiagnosis is not None:
        diagnosis_steps = [
            "let unmountedNodeCount = DispatchQueue.main.sync { () -> "
            "Int? in",
            "guard !kayaScene.nodes.isEmpty,",
            "kayaScene.windows",
            "else { return nil }",
            "return kayaScene.nodes.count",
            "if let unmountedNodeCount {",
            '"\\(unmountedNodeCount) widgets exist but NO ROOT IS '
            'MOUNTED on any surface "',
        ]
        positions = [sdiagnosis.find(step) for step in diagnosis_steps]
        if any(at < 0 for at in positions) \
                or positions != sorted(positions) \
                or any(sdiagnosis.count(step) != 1
                       for step in diagnosis_steps) \
                or sdiagnosis.count("kayaScene.nodes") != 2 \
                or sdiagnosis.count("kayaScene.windows") != 1:
            swift_admission_shape_ok = False
            fail("swift/KayaSwiftUI.swift final unmounted diagnosis is "
                 "not snapshotted on the main queue")
    if swift is not None and (
        swift.count("private let kayaSelftestUnmountedGrace: "
                    "TimeInterval = 5.0") != 1
        or "kayaScene.windows.values.allSatisfy({ "
           "!kayaWindowHasMountedContent($0) })" not in swift
    ):
        swift_admission_shape_ok = False
        fail("swift/KayaSwiftUI.swift has no five-second all-surface "
             "fallback to the unmounted-scene diagnostic")
    if sroot is not None and (
            sroot.count('kayaStartPumpOnce("the primary root")') != 1
            or "kayaStartSelftest()" in sroot
            or "kayaDriveSelftestAdmission" in sroot):
        swift_admission_shape_ok = False
        fail("swift/KayaSwiftUI.swift starts the harness from primary "
             "onAppear before a mounted batch")
    if swift is not None and swift_admission_shape_ok:
        def executable_calls(spelling, definition):
            return [
                line for line in swift.splitlines()
                if spelling in line.split("//", 1)[0]
                and definition not in line.split("//", 1)[0]
            ]

        call_census = [
            ("kayaStartSelftest()", "func kayaStartSelftest()", 1),
            ("kayaStartCommandPump()", "func kayaStartCommandPump()",
             1),
            ("kayaDriveSelftestAdmission()",
             "func kayaDriveSelftestAdmission(", 1),
            ("kayaDriveSelftestAdmission(graceExpired: true)",
             "func kayaDriveSelftestAdmission(", 1),
        ]
        for spelling, definition, want in call_census:
            got = len(executable_calls(spelling, definition))
            if got != want:
                fail(f"swift/KayaSwiftUI.swift has {got} executable "
                     f"{spelling} call(s), wanted {want}")

    # `internal` since 2026-09-03: the drag-and-drop surface renders
    # outside `object KayaCompose` and reads a stamped row's keys for the
    # reorder payload (docs/dnd-plan.md D8). The anchor takes either
    # visibility so the census still reads the block.
    ktable = section(kotlin, "fun tableStamp(",
                     "private fun target(", TARGET_KOTLIN)
    ktarget = section(kotlin, "private fun target(",
                      "private fun quotedHead(", TARGET_KOTLIN)
    if ktarget is not None and not has_all(ktarget, [
        "spec.indexOf('@')",
        "authored.indexOf('[')",
        "!authored.endsWith(']')",
        "keyText.contains('[') || keyText.contains(']')",
        "id.any { it == '[' || it == ']' || it == '@' }",
        "keys = keyText.split('.')",
        "keyText.isEmpty() || keys.any { it.isEmpty() }",
        "authored.any { it == ']' || it == '@' }",
        "if (id.isEmpty()) return null",
        # A TARGET IS A LIVE WIDGET, and liveness has TWO halves since
        # 2026-09-07: not destroyed (`nodes`) and not POPPED (reachable
        # from a presented root). A popped entry's subtree stays in
        # `nodes` — APPLY_POP_ENTRY drops the entry alone — so the
        # registries, which are append-only and creation-ordered,
        # answered a re-pushed screen's keyed target from the popped
        # copy (tools/scenes/tasks.steps' expect_no_target).
        "KayaSceneModel.nodes[n.id] === n && n.id in presented",
        "registry.firstOrNull { isLive(it) && it.a11yId == id }",
    ]):
        fail("android/kaya/src/main/kotlin/dev/kaya/KayaCompose.kt "
             "target grammar is not kind@id[key.path] with bare @ "
             "preserved")
    if ktarget is not None and not has_all(ktarget, [
        "val hash = spec.indexOf('#')",
        "hash != spec.lastIndexOf('#')",
        "val index = spec.substring(hash + 1)",
        "index.toIntOrNull()",
    ]):
        fail("android/kaya/src/main/kotlin/dev/kaya/KayaCompose.kt "
             "target grammar does not reject repeated or trailing #")

    if ktable is not None and "if (count == 0L || count >" not in ktable:
        fail("android/kaya/src/main/kotlin/dev/kaya/KayaCompose.kt "
             "table stamps can resolve without copy keys")
    if ktable is not None and not has_all(ktable, [
        "Charsets.UTF_8.newDecoder()",
        ".onMalformedInput(java.nio.charset.CodingErrorAction.REPORT)",
        ".onUnmappableCharacter(java.nio.charset.CodingErrorAction"
        ".REPORT)",
        ".decode(ByteBuffer.wrap(bytes))",
        "catch (_: java.nio.charset.CharacterCodingException)",
    ]):
        fail("android/kaya/src/main/kotlin/dev/kaya/KayaCompose.kt "
             "table stamp keys are not strict UTF-8")

    if (ktable is not None and ktarget is not None) and not (
        "type != VALUE_STR" in ktable
        # The stamp comes off the table's sortTag OR a widget's own
        # occurrence tag (one layout; the keyed-target entry, 2026-09-01).
        and ('tableStamp(if (kind == "column" && n.sortTag.isNotEmpty()) '
             'n.sortTag else n.tag)') in ktarget
        and "it.a11yId == id && stampOf(it)?.keys == keys" in ktarget
        and "if (hits.size != 1)" in ktarget
    ):
        fail("android/kaya/src/main/kotlin/dev/kaya/KayaCompose.kt "
             "keyed targets do not resolve through the table sortTag")

    if ktarget is not None and not has_all(ktarget, [
        "val presented = kayaLivePresentedIds()",
        "val live = registry.filter(isLive)",
    ]):
        fail("android/kaya/src/main/kotlin/dev/kaya/KayaCompose.kt "
             "keyed targets do not filter destroyed or popped registry "
             "entries")

    kwidget = section(kotlin, "private fun kayaWidgetTarget(",
                      "private fun kayaAxRole(", TARGET_KOTLIN)
    if kwidget is not None and \
            "spec.indexOfAny(charArrayOf('#', '@'))" not in kwidget:
        fail("android/kaya/src/main/kotlin/dev/kaya/KayaCompose.kt "
             "target kind extraction does not stop at the earliest #/@")

    kmount = section(kotlin, "fun mount(activity: ComponentActivity)",
                     "/** The visible title", TARGET_KOTLIN)
    kadmit = section(kotlin, "private fun admitSelftestOnFirstDraw(",
                     "private fun startSelftest(", TARGET_KOTLIN)
    if kmount is not None:
        render = kmount.find(
            "activity.setContent { KayaComposedMark(); KayaAppearance { "
            "KayaCompliance { KayaTheme { KayaRoot() } } } }")
        admit = kmount.find("admitSelftestOnFirstDraw(activity)")
        if render < 0 or admit < render \
                or "startSelftest(activity)" in kmount:
            fail("android/kaya/src/main/kotlin/dev/kaya/KayaCompose.kt "
                 "starts the harness before first-draw admission")
    if kadmit is not None:
        admission_steps = [
            "addOnPreDrawListener(",
            "override fun onPreDraw(): Boolean",
            "removeOnPreDrawListener(this)",
            "startSelftest(activity)",
        ]
        admission_positions = [kadmit.find(step)
                               for step in admission_steps]
        if any(at < 0 for at in admission_positions) \
                or admission_positions != sorted(admission_positions) \
                or kadmit.count("ViewTreeObserver.OnPreDrawListener") \
                != 1 \
                or any(kadmit.count(step) != 1
                       for step in admission_steps):
            fail("android/kaya/src/main/kotlin/dev/kaya/KayaCompose.kt "
                 "first-draw admission is not one-shot")

    scroll_ok = kotlin is not None and "fun scrollTarget(" not in kotlin
    if kotlin is not None:
        for verb, stop in [
            ("expect_overflow", "scroll_end"),
            ("scroll_end", "expect_at_end"),
            ("expect_at_start", "expect_at_end"),
            ("expect_at_end", "expect_selection"),
        ]:
            arm = section(kotlin, f'"{verb}" ->', f'"{stop}" ->',
                          TARGET_KOTLIN)
            scroll_ok = scroll_ok and arm is not None and (
                'target(spec, "scroll", KayaSceneModel.scrolls)' in arm)
    if not scroll_ok:
        fail("android/kaya/src/main/kotlin/dev/kaya/KayaCompose.kt's "
             "four scroll arms do not share target()")

    return findings


def target_perturb(source_text, needle, replacement):
    """(doctored text, count) — the shell's replace-all with the count
    of occurrences, printed by the caller in its own words."""
    return (source_text.replace(needle, replacement),
            source_text.count(needle))


def target_watch(label, want, slot, source_text, needle, replacement,
                 finding):
    doctored, hits = target_perturb(source_text, needle, replacement)
    print(f"check-steps: keyed-target self-test {label} applied {hits} "
          f"substitution(s)")
    if hits != want:
        selftest_fail(f"{label} applied {hits} times, want {want} — an "
                      f"unchanged shadow cannot prove the rule fires")
    kwargs = {f"{slot}_src": doctored}
    out = target_surfaces(**kwargs)
    if not out:
        selftest_fail(f"{label} passed its doctored source")
    if "\n".join(out) != finding:
        print(f"check-steps: SELF-TEST FAIL ({label} failed for "
              f"another reason):", file=sys.stderr)
        print("\n".join(out), file=sys.stderr)
        raise SystemExit(1)

target_out = target_surfaces()
if not target_out:
    H = read_rel(TARGET_HARNESS)
    S = read_rel(TARGET_SWIFT)
    K = read_rel(TARGET_KOTLIN)
    target_watch(
        "shared empty-segment wall", 1, "harness", H,
        "keys.is_empty() || keys.split('.').any(str::is_empty)",
        "keys.is_empty()",
        "check-steps: crates/kaya/src/harness.rs target grammar is not "
        "kind@id[key.path] with bare @ preserved")
    target_watch(
        "shared Stage key route", 1, "harness", H,
        "stage.resolve_id(t.kind, id, t.keys)",
        "stage.resolve_id(t.kind, id, None)",
        "check-steps: crates/kaya/src/harness.rs keyed targets do not "
        "carry keys through Stage::resolve_id")
    target_watch(
        "shared string-key wall", 1, "harness", H,
        "crate::wire::VALUE_STR => "
        "Some(std::str::from_utf8(payload).ok()?)",
        "crate::wire::VALUE_STR => None",
        "check-steps: crates/kaya/src/harness.rs table target matching "
        "is not string-key-only")
    target_watch(
        "shared keyed-stamp wall", 1, "harness", H,
        "if count == 0 || count >", "if count >",
        "check-steps: crates/kaya/src/harness.rs table stamps can "
        "resolve without copy keys")
    target_watch(
        "Swift indexed grammar", 1, "swift", S,
        'guard text.filter({ $0 == "#" }).count == 1 else '
        '{ return nil }',
        'guard text.contains("#") else { return nil }',
        "check-steps: swift/KayaSwiftUI.swift target grammar does not "
        "reject repeated or trailing #")
    target_watch(
        "Swift keyed-stamp wall", 1, "swift", S,
        "guard count > 0, count <=", "guard count <=",
        "check-steps: swift/KayaSwiftUI.swift table stamps can resolve "
        "without copy keys")
    target_watch(
        "Swift strict UTF-8", 1, "swift", S,
        "let key = String(bytes: tag[payload..<(payload + length)], "
        "encoding: .utf8)",
        "let key = String(bytes: tag[payload..<(payload + length)], "
        "encoding: .ascii)",
        "check-steps: swift/KayaSwiftUI.swift table stamp keys are not "
        "strict UTF-8")
    target_watch(
        "Swift sortTag route", 1, "swift", S,
        'kayaTableStamp(kind == "column" && !$0.sortTag.isEmpty ? $0.sortTag : $0.tag)',
        "kayaTableStamp($0.tag)",
        "check-steps: swift/KayaSwiftUI.swift keyed targets do not "
        "resolve through the table sortTag")
    target_watch(
        "Swift live-node filter", 1, "swift", S,
        "let live = registry.filter(isLive)",
        "let live = registry",
        "check-steps: swift/KayaSwiftUI.swift keyed targets do not "
        "filter destroyed registry entries")
    target_watch(
        "Swift presence half of the liveness predicate", 1, "swift", S,
        "kayaScene.nodes[$0.id] === $0 && presented.contains($0.id)",
        "presented.contains($0.id)",
        "check-steps: swift/KayaSwiftUI.swift keyed targets do not "
        "filter destroyed registry entries")
    target_watch(
        "Swift reachability half of the liveness predicate", 1, "swift", S,
        "let presented = kayaLiveIds()",
        "let presented = Set(kayaScene.nodes.keys)",
        "check-steps: swift/KayaSwiftUI.swift keyed targets answer from an "
        "unpresented root")
    target_watch(
        "Swift earliest delimiter", 1, "swift", S,
        'switch String(spec.prefix { $0 != "#" && $0 != "@" })',
        'switch String(spec.split(separator: "#").first ?? "")',
        "check-steps: swift/KayaSwiftUI.swift target kind extraction "
        "does not stop at the earliest #/@")
    target_watch(
        "Swift live set read off the main thread", 1, "swift", S,
        "off the main thread).\n    dispatchPrecondition(condition: .onQueue(.main))\n",
        "off the main thread).\n",
        "check-steps: swift/KayaSwiftUI.swift reads the live set off the "
        "main thread")
    target_watch(
        "Swift table reach resolved off the main thread", 1, "swift", S,
        "func kayaTableHorizontal(_ spec: Substring) -> (content: Double, "
        "viewport: Double)? {\n    guard let node = kayaOnMain({ kayaTarget(spec, "
        "\"column\", kayaScene.columns) })",
        "func kayaTableHorizontal(_ spec: Substring) -> (content: Double, "
        "viewport: Double)? {\n    guard let node = kayaTarget(spec, \"column\", "
        "kayaScene.columns)",
        "check-steps: swift/KayaSwiftUI.swift kayaTableHorizontal resolves its "
        "target off the main thread")
    target_watch(
        "Swift direct startup admission", 1, "swift", S,
        '            kayaStartPumpOnce("the primary root")',
        '            kayaStartPumpOnce("the primary root")\n'
        "            kayaStartSelftest()",
        "check-steps: swift/KayaSwiftUI.swift starts the harness from "
        "primary onAppear before a mounted batch")
    target_watch(
        "Swift apply-boundary admission", 1, "swift", S,
        "    kayaDriveSelftestAdmission()",
        "    kayaStartSelftest()",
        "check-steps: swift/KayaSwiftUI.swift does not admit the "
        "harness at the completed apply-batch boundary")
    target_watch(
        "Swift terminal admission", 1, "swift", S,
        "if state == .started { return (.started, .none) }",
        "if state == .started { return (.started, .start) }",
        "check-steps: swift/KayaSwiftUI.swift selftest admission "
        "transition is not terminal, mounted-first, and singly armed")
    target_watch(
        "Swift mounted-batch admission", 1, "swift", S,
        "if mounted { return (.started, .start) }",
        "if mounted { return (.grace, .armGrace) }",
        "check-steps: swift/KayaSwiftUI.swift selftest admission "
        "transition is not terminal, mounted-first, and singly armed")
    target_watch(
        "Swift grace-expiry admission", 1, "swift", S,
        "return state == .grace ? (.started, .start) : (state, .none)",
        "return state == .grace ? (.grace, .none) : (state, .none)",
        "check-steps: swift/KayaSwiftUI.swift selftest admission "
        "transition is not terminal, mounted-first, and singly armed")
    target_watch(
        "Swift single grace timer", 1, "swift", S,
        "if state == .waiting && hasNodes { return (.grace, "
        ".armGrace) }",
        "if hasNodes { return (.grace, .armGrace) }",
        "check-steps: swift/KayaSwiftUI.swift selftest admission "
        "transition is not terminal, mounted-first, and singly armed")
    target_watch(
        "Swift state-before-effect admission", 1, "swift", S,
        "    kayaSelftestAdmissionState = next\n    switch effect {",
        "    switch effect {\n    kayaSelftestAdmissionState = next",
        "check-steps: swift/KayaSwiftUI.swift admission driver is not "
        "main-thread, state-before-effect, and bounded")
    target_watch(
        "Swift all-window immediate admission", 1, "swift", S,
        "let mounted = kayaScene.windows.values.contains(where: "
        "kayaWindowHasMountedContent)",
        "let mounted = kayaScene.windows[0]"
        ".map(kayaWindowHasMountedContent) ?? false",
        "check-steps: swift/KayaSwiftUI.swift selftest admission does "
        "not inspect every mounted surface")
    target_watch(
        "Swift all-surface mounted predicate", 1, "swift", S,
        "section.entries.contains(where: { $0.root != nil })", "false",
        "check-steps: swift/KayaSwiftUI.swift mounted-content "
        "predicate does not cover window, section, and navigation "
        "roots")
    target_watch(
        "Swift bounded diagnostic fallback", 1, "swift", S,
        "private let kayaSelftestUnmountedGrace: TimeInterval = 5.0",
        "private let kayaSelftestUnmountedGrace: TimeInterval = 120.0",
        "check-steps: swift/KayaSwiftUI.swift has no five-second "
        "all-surface fallback to the unmounted-scene diagnostic")
    target_watch(
        "Swift sections-only diagnostic", 1, "swift", S,
        "kayaScene.windows.values.allSatisfy({ "
        "!kayaWindowHasMountedContent($0) })",
        "kayaScene.windows.values.allSatisfy({ $0.root == nil && "
        "$0.sections.isEmpty })",
        "check-steps: swift/KayaSwiftUI.swift has no five-second "
        "all-surface fallback to the unmounted-scene diagnostic")
    target_watch(
        "Swift main-queue diagnosis snapshot", 1, "swift", S,
        "let unmountedNodeCount = DispatchQueue.main.sync { () -> "
        "Int? in",
        "let unmountedNodeCount = DispatchQueue.global().sync { () -> "
        "Int? in",
        "check-steps: swift/KayaSwiftUI.swift final unmounted "
        "diagnosis is not snapshotted on the main queue")
    target_watch(
        "Swift global start census", 1, "swift", S,
        "func kayaStartCommandPump() {",
        "kayaStartSelftest()\n\nfunc kayaStartCommandPump() {",
        "check-steps: swift/KayaSwiftUI.swift has 2 executable "
        "kayaStartSelftest() call(s), wanted 1")
    target_watch(
        "Compose sortTag route", 1, "kotlin", K,
        'tableStamp(if (kind == "column" && n.sortTag.isNotEmpty()) n.sortTag else n.tag)',
        "tableStamp(n.tag)",
        "check-steps: android/kaya/src/main/kotlin/dev/kaya/"
        "KayaCompose.kt keyed targets do not resolve through the "
        "table sortTag")
    target_watch(
        "Compose indexed grammar", 1, "kotlin", K,
        "hash != spec.lastIndexOf('#')", "hash != hash",
        "check-steps: android/kaya/src/main/kotlin/dev/kaya/"
        "KayaCompose.kt target grammar does not reject repeated or "
        "trailing #")
    target_watch(
        "Compose keyed-stamp wall", 1, "kotlin", K,
        "if (count == 0L || count > ((tag.size - 16) / 8).toLong()) "
        "return null",
        "if (count > ((tag.size - 16) / 8).toLong()) return null",
        "check-steps: android/kaya/src/main/kotlin/dev/kaya/"
        "KayaCompose.kt table stamps can resolve without copy keys")
    target_watch(
        "Compose strict UTF-8", 1, "kotlin", K,
        ".onMalformedInput(java.nio.charset.CodingErrorAction.REPORT)",
        ".onMalformedInput(java.nio.charset.CodingErrorAction.REPLACE)",
        "check-steps: android/kaya/src/main/kotlin/dev/kaya/"
        "KayaCompose.kt table stamp keys are not strict UTF-8")
    target_watch(
        "Compose live-node filter", 1, "kotlin", K,
        "val live = registry.filter(isLive)",
        "val live = registry",
        "check-steps: android/kaya/src/main/kotlin/dev/kaya/"
        "KayaCompose.kt keyed targets do not filter destroyed or popped "
        "registry entries")
    target_watch(
        "Compose earliest delimiter", 1, "kotlin", K,
        "val delimiter = spec.indexOfAny(charArrayOf('#', '@'))",
        "val delimiter = spec.indexOf('#')",
        "check-steps: android/kaya/src/main/kotlin/dev/kaya/"
        "KayaCompose.kt target kind extraction does not stop at the "
        "earliest #/@")
    target_watch(
        "Compose shared scroll route", 4, "kotlin", K,
        'target(spec, "scroll", KayaSceneModel.scrolls)',
        "scrollTarget(spec)",
        "check-steps: android/kaya/src/main/kotlin/dev/kaya/"
        "KayaCompose.kt's four scroll arms do not share target()")
    target_watch(
        "Compose first-draw admission", 1, "kotlin", K,
        "admitSelftestOnFirstDraw(activity)", "startSelftest(activity)",
        "check-steps: android/kaya/src/main/kotlin/dev/kaya/"
        "KayaCompose.kt starts the harness before first-draw "
        "admission")
    target_watch(
        "Compose immediate admission", 1, "kotlin", K,
        "        decor.viewTreeObserver.addOnPreDrawListener(",
        "        startSelftest(activity); "
        "decor.viewTreeObserver.addOnPreDrawListener(",
        "check-steps: android/kaya/src/main/kotlin/dev/kaya/"
        "KayaCompose.kt first-draw admission is not one-shot")
    target_watch(
        "Compose one-shot removal", 1, "kotlin", K,
        "                    decor.viewTreeObserver"
        ".removeOnPreDrawListener(this)",
        "                    Unit",
        "check-steps: android/kaya/src/main/kotlin/dev/kaya/"
        "KayaCompose.kt first-draw admission is not one-shot")
else:
    print("\n".join(target_out), file=sys.stderr)
    status = 1

# --- the Swift selftest-admission truth table, driven for real --------
if platform.system() == "Darwin":
    with tempfile.TemporaryDirectory() as admission_t:
        adm = pathlib.Path(admission_t)
        source = read_rel(TARGET_SWIFT)
        start = source.index(
            "enum KayaSelftestAdmissionState: Equatable")
        end = source.index("private var kayaSelftestAdmissionState",
                           start)
        (adm / "admission.swift").write_text(source[start:end],
                                             encoding="utf-8")

        def swiftc(*args):
            return subprocess.run(
                ["bash", "-c",
                 'source "$1/tools/lib/swift-toolchain.sh" && '
                 'cd "$1" && shift && kaya_swiftc "$@"',
                 "swift-toolchain", str(ROOT),
                 *[str(a) for a in args]], check=False).returncode

        if swiftc(adm / "admission.swift",
                  "tools/checks/swiftui-selftest-admission.swift",
                  "-o", adm / "admission-probe") != 0:
            print("check-steps: Swift selftest-admission probe did not "
                  "compile", file=sys.stderr)
            raise SystemExit(1)
        if subprocess.run([str(adm / "admission-probe")],
                          check=False).returncode != 0:
            print("check-steps: Swift selftest-admission truth table "
                  "failed", file=sys.stderr)
            raise SystemExit(1)

        adm_source = (adm / "admission.swift").read_text(
            encoding="utf-8")
        changes = (
            ("if state == .started { return (.started, .none) }",
             "if state == .started { return (.started, .start) }"),
            ("if mounted { return (.started, .start) }",
             "if mounted { return (.grace, .armGrace) }"),
            ("return state == .grace ? (.started, .start) : "
             "(state, .none)",
             "return state == .grace ? (.grace, .none) : "
             "(.started, .start)"),
            ("if state == .waiting && hasNodes { return (.grace, "
             ".armGrace) }",
             "if state == .waiting && hasNodes { return (.waiting, "
             ".none) }"),
            ("return (state, .none)", "return (.started, .start)"),
        )
        counts = []
        for needle, replacement in changes:
            counts.append(adm_source.count(needle))
            adm_source = adm_source.replace(needle, replacement)
        (adm / "admission-doctored.swift").write_text(
            adm_source, encoding="utf-8")
        admission_hits = " ".join(map(str, counts))
        print(f"check-steps: Swift selftest-admission runtime negative "
              f"applied {admission_hits} substitutions")
        if admission_hits != "1 1 1 1 1":
            selftest_fail("Swift admission runtime shadow was not "
                          "changed exactly once per branch")
        if swiftc(adm / "admission-doctored.swift",
                  "tools/checks/swiftui-selftest-admission.swift",
                  "-o", adm / "admission-doctored-probe") != 0:
            print("check-steps: Swift selftest-admission doctored "
                  "probe did not compile", file=sys.stderr)
            raise SystemExit(1)
        doctored_run = subprocess.run(
            [str(adm / "admission-doctored-probe")],
            capture_output=True, text=True, check=False)
        admission_out = doctored_run.stdout + doctored_run.stderr
        if doctored_run.returncode == 0:
            selftest_fail("doctored Swift admission truth table passed")
        for diagnostic in (
            "an empty initial model keeps waiting",
            "an unmounted node batch arms one grace period",
            "another unmounted batch does not arm a second timer",
            "a mounted initial batch starts immediately",
            "a mounted surface outranks an empty node census",
            "a later mount wins during grace",
            "grace expiry starts the diagnostic path",
            "a spurious expiry cannot start an empty model",
            "started is terminal",
        ):
            if diagnostic not in admission_out:
                print(f"check-steps: SELF-TEST FAIL (Swift admission "
                      f"shadow did not red '{diagnostic}')",
                      file=sys.stderr)
                print(admission_out, file=sys.stderr)
                raise SystemExit(1)
        print(f"check-steps: Swift selftest-admission truth table "
              f"watched red (exit {doctored_run.returncode})")
else:
    print("check-steps: Swift selftest-admission runtime truth table "
          "SKIPPED (needs Darwin swiftc)")

# A script must OPEN with an observation, giving every interpreter a
# bounded render retry before its first action. NOT Swift's
# transaction-admission wall: a vacuous expect can pass against an empty
# model, so Swift admits only after a completed mounted apply batch.
def opening_lint(text, path):
    for line in text.splitlines():
        stripped = line.strip()
        if not stripped or stripped.startswith("#"):
            continue
        first = stripped.split(";")[0].split()
        verb = first[0] if first else ""
        if verb.startswith("expect"):
            return []
        return [f"{path}: opens with {verb!r} — the first step must be "
                f"an expect (its bounded retry lets rendering settle)"]
    return []


if not opening_lint('click button#0\nexpect label#0 "x"\n', "-"):
    selftest_fail("action-first script passed")

for p in STEPS:
    out = opening_lint(STEPS_TEXT[p], steps_rel(p))
    if out:
        print(f"check-steps: {steps_rel(p)} must open with an expect "
              f"(the retry lets rendering settle):", file=sys.stderr)
        print("\n".join(out), file=sys.stderr)
        status = 1



# EVERY SCRIPT READS ITS PRIMARY WINDOW'S TITLE, and the core refuses a
# primary mounted untitled under the harness (docs/traps.md, the untitled
# primary): the wall makes every guest declare one, this makes the nine
# declare the same string.
def title_lint(text, path):
    if re.search(r'^expect_title "', text, re.M):
        return []
    return [f"{path}: no `expect_title \"...\"` on the primary window — every "
            f"scene reads the title its app declares (docs/traps.md, the "
            f"untitled primary)"]


def title_wall_lint(scene_src):
    found = []
    apply_at = scene_src.find("fn apply_records(&mut self, tx: Transaction)")
    apply_end = scene_src.find("\n    }\n", apply_at)
    body = scene_src[apply_at:apply_end]
    if "self.untitled_primary_message(mounted_primary, crate::prefs::selftest())" not in body:
        found.append("crates/kaya/src/scene.rs: Scene::apply_records no longer asks "
                     "untitled_primary_message under the harness")
    if "mounted_primary |= window == crate::protocol::DEFAULT_WINDOW;" not in body:
        found.append("crates/kaya/src/scene.rs: the Mount arm no longer records a "
                     "primary mount for the untitled-primary wall")
    if ("self.primary_titled |=\n                        window == "
            "crate::protocol::DEFAULT_WINDOW && prop == WindowProp::Title;") not in body:
        found.append("crates/kaya/src/scene.rs: the SetWindowProp arm no longer "
                     "records the primary's title for the untitled-primary wall")
    return found


title_missing = [line for p in STEPS for line in title_lint(STEPS_TEXT[p], steps_rel(p))]
print(f"check-steps: {len(STEPS) - len(title_missing)} of {len(STEPS)} scripts "
      f"read their primary window's title")
if title_missing:
    print("\n".join(title_missing), file=sys.stderr)
    status = 1
scene_rs = read_rel("crates/kaya/src/scene.rs")
for _line in demo_catalog.run(ROOT, selftest_fail):
    print(f"check-steps: {_line}", file=sys.stderr)
    status = 1
title_wall = title_wall_lint(scene_rs)
if title_wall:
    print("\n".join(title_wall), file=sys.stderr)
    status = 1
title_victim = next(p for p in STEPS if p.stem == "windowed")
title_doctored, title_n = sub_count(r'^expect_title "[^"]*"\n', "",
                                    STEPS_TEXT[title_victim], re.M)
print(f"check-steps: title self-test removed {title_n} expect_title line(s) "
      f"from {steps_rel(title_victim)}")
if title_n < 1 or not title_lint(title_doctored, "-"):
    selftest_fail("a script that never reads its title passed")
for label, needle, repl in (
        ("the apply call", "self.untitled_primary_message(mounted_primary, "
                           "crate::prefs::selftest())", "None::<String>"),
        ("the Mount arm's record", "mounted_primary |= window == "
                                    "crate::protocol::DEFAULT_WINDOW;", ""),
        ("the SetWindowProp arm's record", "self.primary_titled |=\n", "let _ =\n")):
    cut, n = scene_rs.replace(needle, repl, 1), scene_rs.count(needle)
    print(f"check-steps: title-wall self-test cut {label}: {n} match(es)")
    if n != 1 or not title_wall_lint(cut):
        selftest_fail(f"the untitled-primary wall with {label} cut passed")


# A REMOUNT LEG NAMES THE STATEMENT IT CUTS AFTER BY NUMBER, so a line
# added above it moves the cut and the leg dies saying the recreation never
# fired (2026-10-14, the expect_title sweep): the number and the statement
# its expected line quotes must agree with the script.
def remount_lint(flags, scripts):
    found = []
    for leg, flag in sorted(flags.items()):
        if "remount" not in flag:
            continue
        step, line = flag["remount"]
        scene = flag.get("scene") or android_lane.scene_of(leg)
        stmts = [x.strip() for x in scripts[scene].splitlines()
                 if x.strip() and not x.strip().startswith("#")]
        said = re.search(r"after step (\d+) \((.*)\)$", line)
        at = stmts[step - 1] if 0 < step <= len(stmts) else None
        if not said or int(said.group(1)) != step or at != said.group(2):
            found.append(f"{leg}: remount step {step} is {at!r} in {scene}.steps, "
                         f"but its expected line reads {line!r}")
    return found


remount_scripts = {p.stem: STEPS_TEXT[p] for p in STEPS}
remount_out = remount_lint(android_lane.FLAGS, remount_scripts)
remount_legs = sum("remount" in f for f in android_lane.FLAGS.values())
print(f"check-steps: {remount_legs} remount leg(s) name the statement their step counts to")
if remount_out:
    print("\n".join(remount_out), file=sys.stderr)
    status = 1
remount_doctored, remount_n = sub_first(r"^(expect label#0 \"0 items left\")$",
                                        r'expect_title "todos"\n\1', remount_scripts["todos"],
                                        re.M)
print(f"check-steps: remount self-test added {remount_n} line(s) above the todos cut")
if remount_n != 1 or not remount_lint(android_lane.FLAGS,
                                      dict(remount_scripts, todos=remount_doctored)):
    selftest_fail("a remount step moved by a line above it passed")

# WHICH WIDTHS AN expect_split MAY SAMPLE. The backends disagree about
# where one pane becomes two (GNOME below 400sp, Material 840dp,
# TwoPaneView between), so a width inside that band is legitimately one
# pane on one platform and two on another. THE TWO FORMS ARE POLICED
# DIFFERENTLY: a LITERAL names WHICH arm ran and needs a width the file
# set outside the band, while the BARE form asserts the invariant and is
# legal at a width the file never names — the only spelling a phone lane
# can run. A width the file DOES name must clear the band either way.
def _width_lint(text, path, verb, low, high, band_sentence):
    width = None
    bad = []
    for n, line in enumerate(text.splitlines(), 1):
        s = line.strip()
        if not s or s.startswith("#"):
            continue
        parts = s.split()
        if parts[0] == "resize_window" and len(parts) > 1:
            m = re.match(r"([0-9]+)x([0-9]+)$", parts[1])
            width = int(m.group(1)) if m else None
        elif parts[0] == verb:
            bare = len(parts) == 1
            if width is None:
                if not bare:
                    what = ("a presentation" if verb == "expect_split"
                            else "positions")
                    bad.append(
                        f"{path}:{n}: {verb} names {what} with no "
                        f"preceding resize_window; a literal is a "
                        f"claim about the width, and a default window "
                        f"width is host-dependent. The bare form "
                        f"asserts the invariant instead and may run at "
                        f"a width the file never names.")
            elif low <= width < high:
                bad.append(f"{path}:{n}: {verb} at width {width}, "
                           f"inside the {low}..{high} band where "
                           f"platforms disagree {band_sentence}. "
                           f"Sample a width every platform agrees on.")
    return bad


def split_width_lint(text, path):
    # The band where the platforms legitimately disagree.
    return _width_lint(text, path, "expect_split", 400, 840,
                       "(GNOME collapses below 400sp, Material wants "
                       "840dp)")


def panes_width_lint(text, path):
    # The band where the platforms legitimately disagree about THREE
    # panes; the middle rung is deliberately unsampleable by a shared
    # scene (tools/check-pane-ladder.py holds the macOS ladder).
    return _width_lint(text, path, "expect_panes", 400, 1400,
                       "about three panes (Material wants 1200dp, "
                       "GNOME 1075px at large text, the WinUI nest "
                       "more still)")


# All four directions.
if not split_width_lint(
        'expect_entries 0\nresize_window 500x600\n'
        'expect_split "regular/split"\n', "-"):
    selftest_fail("expect_split inside the band passed")
if not split_width_lint(
        "expect_entries 0\nresize_window 500x600\nexpect_split\n",
        "-"):
    selftest_fail("bare expect_split inside the band passed")
if not split_width_lint(
        'expect_entries 0\nexpect_split "regular/split"\n', "-"):
    selftest_fail("literal expect_split at an unnamed width passed")
if split_width_lint(
        'expect_entries 0\nresize_window 900x600\n'
        'expect_split "regular/split"\nresize_window 360x600\n'
        'expect_split "compact/stacked"\n', "-"):
    selftest_fail("agreed widths rejected")
if split_width_lint(
        "expect_entries 0\nexpect_split\nclick button#0\n"
        "expect_split\n", "-"):
    selftest_fail("bare expect_split at an unnamed width rejected")

for p in STEPS:
    out = split_width_lint(STEPS_TEXT[p], steps_rel(p))
    if out:
        print(f"check-steps: {steps_rel(p)} samples a width where "
              f"platforms disagree:", file=sys.stderr)
        print("\n".join(out), file=sys.stderr)
        status = 1

# The same four directions as the split lint.
if not panes_width_lint(
        'expect_entries 0\nresize_window 700x600\n'
        'expect_panes "regular/1,2"\n', "-"):
    selftest_fail("expect_panes inside the band passed")
if not panes_width_lint(
        "expect_entries 0\nresize_window 700x600\nexpect_panes\n",
        "-"):
    selftest_fail("bare expect_panes inside the band passed")
if not panes_width_lint(
        'expect_entries 0\nexpect_panes "regular/0,1,2"\n', "-"):
    selftest_fail("literal expect_panes at an unnamed width passed")
if panes_width_lint(
        'expect_entries 0\nexpect_panes\nresize_window 1400x800\n'
        'expect_panes "regular/0,1,2"\nresize_window 360x600\n'
        'expect_panes "compact/2"\n', "-"):
    selftest_fail("agreed panes widths rejected")

for p in STEPS:
    out = panes_width_lint(STEPS_TEXT[p], steps_rel(p))
    if out:
        print(f"check-steps: {steps_rel(p)} samples a width where "
              f"platforms disagree about three panes:", file=sys.stderr)
        print("\n".join(out), file=sys.stderr)
        status = 1


# THE LINUX STAGES MUST FIT EVERY RESIZE, and the lane's text scale must
# stay pinned (docs/multicolumn-plan.md D4): a resize wider than the Xvfb
# screen leaves the window at whatever the compositor allowed, and
# libadwaita's sp unit scales with the text factor (860sp is 1075px at
# large text), so a byte-frozen width holds only while the factor is 1.0.
def linux_stage_lint(step_files):
    runner = read_rel("tools/linux/run-suites.sh")
    stages = [int(m.group(1)) for m in
              re.finditer(r"-screen 0 (\d+)x\d+x24", runner)]
    stages += [int(m.group(1)) for m in
               re.finditer(r"output \* resolution (\d+)x\d+", runner)]
    bad = []
    if len(stages) < 2:
        bad.append("tools/linux/run-suites.sh: could not read both "
                   "protocol stages (the Xvfb -screen and sway output "
                   "lines moved) — this clause is blind")
    if "unset GDK_DPI_SCALE GDK_SCALE" not in runner:
        bad.append("tools/linux/run-suites.sh: the text-scale pin "
                   "(unset GDK_DPI_SCALE GDK_SCALE) is gone — sp-unit "
                   "breakpoints are then a different pixel width per "
                   "run and no byte-frozen resize is reproducible")
    widest = 0
    where = ""
    for path, text in step_files:
        for n, line in enumerate(text.splitlines(), 1):
            s = line.strip()
            if s.startswith("#"):
                continue
            m = re.match(r"resize_window\s+(\d+)x\d+", s)
            if m and int(m.group(1)) > widest:
                widest, where = int(m.group(1)), f"{path}:{n}"
    for stage in stages:
        if widest > stage:
            bad.append(f"{where}: resize_window to {widest} exceeds a "
                       f"linux stage of {stage}px — grow the Xvfb "
                       f"screen and the sway output in run-suites.sh, "
                       f"or the window silently stays small")
    return bad


# Both directions: an oversized resize must be caught, and the real
# roster must pass.
if not linux_stage_lint([("huge.steps", "expect_entries 0\n"
                          "resize_window 9999x800\nexpect_panes\n")]):
    selftest_fail("a resize wider than the linux stages passed")


# EVERY TwoPaneView KILLS TALL MODE (docs/multicolumn-plan.md §0e.1): a
# third mode no other backend can produce, which expect_split reads as
# "compact/split" while the panes stack and the back affordance
# disappears. Without MinTallModeHeight = infinity the lane's green rests
# on a 41-DIP coincidence. A count, not a proximity match: the two must
# simply never diverge.
def tall_lint(text, path):
    made = text.count("TwoPaneView::new")
    killed = text.count("SetMinTallModeHeight")
    if made == 0:
        return [f"{path}: no TwoPaneView is constructed at all — the "
                f"split lowering moved and this clause is blind"]
    if killed < made:
        return [f"{path}: {made} TwoPaneView(s) constructed but only "
                f"{killed} SetMinTallModeHeight call(s) — a view "
                f"without one enters Tall mode on any tall-enough "
                f"compact window (docs/multicolumn-plan.md)"]
    return []


# A TOAST'S ACTION FOLLOWS ITS READ AT ONCE: a toast lives seconds (GTK and
# WinUI 5, Compose 4, docs/toast-plan.md T6) and every read between may poll
# 15 s, so a read there turns a slow host into a missing toast (docs/traps.md,
# the toast outlived by its reads).
def toast_action_lint(text, path):
    bad = []
    before = None
    for n, raw in enumerate(text.split("\n"), 1):
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        verb = line.split()[0]
        if verb == "toast_action" and before != "expect_toast":
            bad.append(f"{path}:{n}: toast_action follows {before or 'nothing'}, not its "
                       f"expect_toast — read the state after the action, or before the "
                       f"step that raised the toast")
        before = verb
    return bad


toast_findings = [f for p in STEPS
                  for f in toast_action_lint(STEPS_TEXT[p], steps_rel(p))]
if toast_findings:
    print("\n".join(toast_findings), file=sys.stderr)
    status = 1
_toast_doc = 'toggle a\nexpect_toast "x|Undo"\n# a comment\nexpect label#0 "y"\ntoast_action\n'
_toast_seen = toast_action_lint(_toast_doc, "-")
print(f"check-steps: toast self-test a read between expect_toast and toast_action, "
      f"{len(_toast_seen)} finding(s)")
if len(_toast_seen) != 1 or toast_action_lint(_toast_doc.replace('expect label#0 "y"\n', ""), "-"):
    selftest_fail("a toast_action after a read passed, or one at its expect_toast was refused")
_toast_actions = sum(STEPS_TEXT[p].count("toast_action") for p in STEPS)
print(f"check-steps: {_toast_actions} toast_action(s) follow their expect_toast")

winui_text = read_rel("crates/kaya/src/winui/mod.rs")
tall_out = tall_lint(winui_text, "crates/kaya/src/winui/mod.rs")
if tall_out:
    print("\n".join(tall_out), file=sys.stderr)
    status = 1
# A doctored copy with one kill removed must fail, the perturbation
# PROVEN applied by the printed count.
tall_count = winui_text.count("SetMinTallModeHeight")
print(f"check-steps: tall self-test found {tall_count} kill call(s), "
      f"removing one")
if tall_count < 1:
    raise SystemExit(1)
tall_doctored = winui_text.replace("SetMinTallModeHeight",
                                   "XX_removed_XX", 1)
if not tall_lint(tall_doctored, "-"):
    selftest_fail("a TwoPaneView without the Tall kill passed")


# A TOM LINK IS HIDDEN TEXT INSIDE THE STORY (docs/traps.md 2026-09-11;
# docs/measurements/richtext-windows-2026-09-11.md §5). `ITextRange::Link`
# does not attach a URL to a run — it inserts `HYPERLINK "url"` into the
# character stream as hidden characters, 32 of them for one short URL, and
# TOM's cp offsets count them while the guest's bytes do not. NO LANE CAN
# SEE IT: the drawn link looks right, `GetText(NoHidden)` reads right, and
# every offset past that link is silently wrong. So the rich arm draws a
# link and keeps its URL in the run table, and the story is read through
# ONE door with `AdjustCrlf | NoHidden` baked in — the identity
# `StoryLength - 1 == len(GetText(...))` holds only for that flag pair and
# only while nothing hidden is in the story.
TOM_GET_TEXT = re.compile(r"\.GetText\((?!-?\d+\))")


def winui_hidden_text_lint(text, path):
    bad = []
    for call in ("SetLink(", ".Link()"):
        if call in text:
            bad.append(f"{path}: calls {call} — ITextRange::Link INSERTS "
                       f"hidden HYPERLINK text into the story and every cp "
                       f"offset after it counts characters the guest cannot "
                       f"see (docs/traps.md 2026-09-11). A kaya link is DRAWN "
                       f"(underline plus the link colour through "
                       f"CharacterFormat) with the URL in the arm's run "
                       f"table.")
    read = "TextGetOptions::AdjustCrlf | TextGetOptions::NoHidden"
    reads = text.count(read)
    if reads != 1:
        bad.append(f"{path}: spells {read!r} {reads} time(s), want exactly 1 "
                   f"— the story has ONE read door and the flag pair is what "
                   f"drops the undeletable final paragraph mark and any "
                   f"hidden run")
    # ONE CHOKEPOINT, and it is Editable::text: any other GetText forgets a
    # flag and is off by one with no error anywhere. A UIA text range's
    # GetText takes a length, never TOM's flags (expect_ax_text, RD19).
    calls = len(TOM_GET_TEXT.findall(text))
    if calls != 1:
        bad.append(f"{path}: makes {calls} TOM GetText call(s), want exactly "
                   f"1 — every read of a textarea's story goes through "
                   f"Editable::text, whose flags are the invariant")
    door = text.find("fn text(&self)")
    after = text.find("fn set_text(&self")
    at = text.find(read)
    if door < 0 or after < 0:
        bad.append(f"{path}: Editable::text / Editable::set_text moved, so "
                   f"this clause can no longer say where the read lives")
    elif reads == 1 and not door < at < after:
        bad.append(f"{path}: the {read!r} read is not inside Editable::text "
                   f"— the door is the invariant, not the flags")
    return bad


hidden_out = winui_hidden_text_lint(winui_text,
                                    "crates/kaya/src/winui/mod.rs")
if hidden_out:
    print("\n".join(hidden_out), file=sys.stderr)
    status = 1
# Four watched negatives on doctored copies, each count printed.
_h1, _n = sub_count(
    r"(?m)^fn rich_is_on\(",
    "fn rich_link(r: &str) {\\n    let _ = r.SetLink();\\n}\\n"
    "fn rich_is_on(", winui_text)
print(f"check-steps: hidden-text self-test a SetLink call spliced in, "
      f"{_n} substitution(s)")
if _n != 1 or not winui_hidden_text_lint(_h1, "-"):
    selftest_fail("a winui SetLink call passed")
_h2, _n = sub_count(
    r"(?m)^fn rich_is_on\(",
    "fn rich_url(r: &str) {\\n    let _ = r.Link();\\n}\\n"
    "fn rich_is_on(", winui_text)
print(f"check-steps: hidden-text self-test a Link read spliced in, "
      f"{_n} substitution(s)")
if _n != 1 or not winui_hidden_text_lint(_h2, "-"):
    selftest_fail("a winui ITextRange::Link read passed")
_h3, _n = sub_count(r" \| TextGetOptions::NoHidden", "", winui_text)
print(f"check-steps: hidden-text self-test the NoHidden flag dropped, "
      f"{_n} substitution(s)")
if _n != 1 or not winui_hidden_text_lint(_h3, "-"):
    selftest_fail("a winui story read without NoHidden passed")
_h4, _n = sub_count(r"(?m)^fn rich_is_on\(",
                    'fn rich_second_read(d: &Doc) {\n'
                    '    let _ = d.GetText(TextGetOptions::None);\n'
                    '}\nfn rich_is_on(', winui_text)
print(f"check-steps: hidden-text self-test a second GetText spliced in, "
      f"{_n} substitution(s)")
if _n != 1 or not winui_hidden_text_lint(_h4, "-"):
    selftest_fail("a second winui GetText call passed")
_h5, _n = sub_count(
    r"TextGetOptions::AdjustCrlf \| TextGetOptions::NoHidden",
    "TextGetOptions::AdjustCrlf", winui_text)
_h5, _n2 = sub_count(
    r"(?m)^fn rich_is_on\(",
    "// TextGetOptions::AdjustCrlf | TextGetOptions::NoHidden\n"
    "fn rich_is_on(", _h5)
print(f"check-steps: hidden-text self-test the read moved out of "
      f"Editable::text, {_n + _n2} substitution(s)")
if _n != 1 or _n2 != 1 or not winui_hidden_text_lint(_h5, "-"):
    selftest_fail("a winui story read outside Editable::text passed")
print("check-steps: the winui story has one read door "
      f"({len(TOM_GET_TEXT.findall(winui_text))} TOM GetText call, "
      f"{winui_text.count('.GetText(') - len(TOM_GET_TEXT.findall(winui_text))} "
      f"UIA range read) and no "
      f"ITextRange::Link")

# A GUEST ASKED FOR A SCENE IT DOES NOT CARRY STOPS AT LAUNCH, naming it in
# one sentence on every host (the maintainer, 2026-11-01; docs/deferred.md,
# the unknown scene entry); an empty name runs the default demo.
SCENE_HOSTS = ("guests/go/cmd/scenes.go", "guests/csharp/Program.cs",
               "guests/java/dev/kaya/guests/Main.java",
               "android/javahost/src/main/kotlin/dev/kaya/javahost/MainActivity.kt",
               "guests/rust/rusthost.rs", "tools/pyhost-main.py",
               "guests/python/media.py", "guests/swift/media.swift",
               "guests/ocaml/media.ml", "guests/haskell/media.hs",
               "guests/js/media.ts", "guests/rust/media.rs")
SCENE_REFUSAL = "in this guest; the runner asked for a leg it does not carry"


def scene_refusal_lint(texts):
    bad = []
    for path, text in texts.items():
        if "no scene named" not in text or SCENE_REFUSAL not in text:
            bad.append(f"{path}: no longer refuses a scene it does not carry with "
                       f"'no scene named \"<name>\" {SCENE_REFUSAL}'")
        for old in ("have no scene", "has no scene", "no guest for scene",
                    "in this APK", "in this artifact"):
            if old in text:
                bad.append(f"{path}: refuses an unknown scene in its own words ({old!r}); "
                           "the sentence is one on every host")
    return bad


scene_texts = {p: read_rel(p) for p in SCENE_HOSTS}
scene_out = scene_refusal_lint(scene_texts)
if scene_out:
    print("\n".join(scene_out), file=sys.stderr)
    status = 1
_s1, _n = sub_count(re.escape(SCENE_REFUSAL), "in this artifact",
                    scene_texts["guests/csharp/Program.cs"])
print(f"check-steps: scene refusal self-test the C# sentence reworded, "
      f"{_n} substitution(s)")
if _n != 1 or not scene_refusal_lint({"guests/csharp/Program.cs": _s1}):
    selftest_fail("a host refusing an unknown scene in its own words passed")
print(f"check-steps: {len(SCENE_HOSTS)} hosts refuse a scene they do not carry "
      "in one sentence")

stage_out = linux_stage_lint([(steps_rel(p), STEPS_TEXT[p])
                              for p in STEPS])
if stage_out:
    print("\n".join(stage_out), file=sys.stderr)
    print("check-steps: the linux stages cannot hold the scene roster "
          "(above)", file=sys.stderr)
    status = 1


# Raw CR bytes: the scripts are LF files by contract, because Swift's
# grapheme-based split sees CRLF as ONE cluster and a CRLF-ended script
# parses as a single giant line there (docs/traps.md: "Swift graphemes:
# CRLF is one Character"). CR as DATA rides the \r escape.
def cr_lint(data, path):
    if b"\r" in data:
        return [f"{path}: raw CR byte — steps files are LF-only "
                "(use the \\r escape for CR as data)"]
    return []


if not cr_lint(b'expect label#0 "x"\r\n', "-"):
    selftest_fail("CRLF sample passed")

for p in STEPS:
    out = cr_lint(p.read_bytes(), steps_rel(p))
    if out:
        print(f"check-steps: {steps_rel(p)} contains a raw CR byte:",
              file=sys.stderr)
        print("\n".join(out), file=sys.stderr)
        status = 1


# Entries are single-line controls, and what a platform does with an
# embedded line break in one is platform-defined (WinUI strips, GTK
# filters, others vary). The multi-line round trip belongs to the
# textarea.
def entry_newline_lint(text, path):
    bad = []
    for lineno, line in enumerate(text.splitlines(), 1):
        if line.lstrip().startswith("#"):
            continue
        for step in line.split(";"):
            s = step.strip()
            if re.match(r"set_text\s+entry#", s) \
                    and re.search(r"\\[nr]", s):
                bad.append(f"{path}:{lineno}: {s}")
    return bad


if not entry_newline_lint('set_text entry#0 "a\\nb"\n', "-"):
    selftest_fail("entry-newline sample passed")

for p in STEPS:
    out = entry_newline_lint(STEPS_TEXT[p], steps_rel(p))
    if out:
        print(f"check-steps: {steps_rel(p)} drives a line break into a "
              f"single-line entry (platform-defined; textarea owns the "
              f"multi-line contract):", file=sys.stderr)
        print("\n".join(out), file=sys.stderr)
        status = 1

# THE TYPING VERB'S TWO RULES, both about `type` being REAL KEYSTROKES at
# the FOCUSED widget (harness.rs Step::Type, docs/undo-plan.md A8).
# 1. THE PAYLOAD IS PRINTABLE ASCII: the keycode mapping is only
#    platform-independent inside 0x20..0x7e.
# 2. A SCRIPT THAT TYPES MUST HAVE ASSERTED FOCUS FIRST — the verb takes
#    no target, and that assertion is also the WAIT for focus to land,
#    since expects are bounded retries while actions are not.
def typing_lint(text, path):
    bad = []
    focused = False
    # The most recent `type` that is still the newest thing in the
    # focused field's native undo history: (lineno, step, payload). Any
    # OTHER action pushes its own entry in front of it.
    pending = None
    for lineno, line in enumerate(text.splitlines(), 1):
        if line.lstrip().startswith("#"):
            continue
        for step in line.split(";"):
            s = step.strip()
            if not s:
                continue
            if s.startswith("expect_focused"):
                focused = True
                continue
            m = re.match(r'type\s+"(.*)"\s*$', s)
            if not m:
                # HOW MUCH OF A TYPED RUN ONE UNDO SPENDS IS FRONTIER
                # GRANULARITY, which a shared scene may not assert
                # (docs/undo-plan.md §2, §5.2). Measured: a five-character
                # run undone in one step passed on mac, where AppKit
                # coalesces a burst whole, and failed on linux/x11 where
                # GtkTextHistory spends one per undo.
                if re.match(r'menu_activate\s+"Edit>Undo"\s*$', s):
                    if pending is not None and len(pending[2]) > 1:
                        bad.append(
                            f"{path}:{pending[0]}: {pending[1]} — "
                            f"then line {lineno} undoes it. How much "
                            "of a MULTI character typed run one "
                            "Edit>Undo spends is frontier granularity, "
                            "which is platform flavored "
                            "(docs/undo-plan.md §5.2) and which "
                            "invariant 6 forbids a shared scene from "
                            "asserting. Type ONE character before an "
                            "undo that must restore the whole run, or "
                            "put an app action between them so the "
                            "undo spends THAT")
                    pending = None
                elif not s.startswith("expect") \
                        and not s.startswith("settle"):
                    # Anything else that acts becomes the newest history
                    # entry itself.
                    pending = None
                continue
            payload = m.group(1)
            if re.search(r"\\[nrt]", payload) or not payload:
                bad.append(f"{path}:{lineno}: {s} — type carries real "
                           "keystrokes, and a line break is a COMMAND "
                           "whose meaning depends on the widget it "
                           "lands in (newline in a textarea, "
                           "activation in an entry). Type text, or "
                           "drive the command with its own verb")
            elif any(not (" " <= c <= "~") for c in payload):
                bad.append(f"{path}:{lineno}: {s} — type carries real "
                           "keystrokes, and one keycode per character "
                           "is only platform-independent inside "
                           "printable ASCII; composed characters are "
                           "an input method question, not a verb "
                           "argument")
            if not focused:
                bad.append(f"{path}:{lineno}: {s} — nothing has "
                           "asserted focus yet. type has no target: "
                           "whoever holds focus takes the keys, so a "
                           "script must expect_focused first (which is "
                           "also the WAIT for focus to land, since "
                           "actions are not retried)")
            pending = (lineno, s, payload)
    return bad


# Every direction, the well-formed shape included — without it the three
# refusals could be failing for reasons of their own.
if not typing_lint('expect_focused entry#0\ntype "a\\nb"\n', "-"):
    selftest_fail("a line break in a type payload passed")
if not typing_lint('expect_focused entry#0\ntype "héllo"\n', "-"):
    selftest_fail("a composed character in a type payload passed")
if not typing_lint('expect label#0 "x"\ntype "milk"\n', "-"):
    selftest_fail("typing before focus was asserted passed")
if typing_lint('expect_focused entry#0\ntype "milk 2"\n', "-"):
    selftest_fail("a well-formed type step was refused")
# The frontier-granularity clause, all four directions. The two PASSING
# shapes are what make the failing one mean something.
if not typing_lint('expect_focused entry#0\ntype "tail"\n'
                   'expect_dirty true\nmenu_activate "Edit>Undo"\n',
                   "-"):
    selftest_fail("undoing a multi-character typed run passed")
if typing_lint('expect_focused entry#0\ntype "z"\nexpect_dirty true\n'
               'menu_activate "Edit>Undo"\n', "-"):
    selftest_fail("undoing a one-character run was refused")
if typing_lint('expect_focused entry#0\ntype "milk"\nclick button#0\n'
               'menu_activate "Edit>Undo"\n', "-"):
    selftest_fail("an app action between typing and undo was refused")
# AND ON THE REAL FILE THAT PROVOKED IT, in a COPY: an unchanged file is
# a FAILED test.
editor_text = read_rel("tools/scenes/editor.steps")
# The exact shape the lane caught: a multi-character run undone whole.
patched, applied = sub_first(r'^type "z"$', 'type " tail"',
                             editor_text, flags=re.M)
if applied != 1:
    print(f"check-steps: SELF-TEST FAIL (the undo-granularity "
          f"perturbation applied {applied} times, wanted 1 — "
          f"editor.steps was reshaped and this negative test is now "
          f"vacuous)", file=sys.stderr)
    raise SystemExit(1)
if not typing_lint(patched, "-"):
    selftest_fail("editor.steps with a multi-character run before "
                  "Edit>Undo passed the real file")


# ── expect_title MAY NOT SIT INSIDE A DIRTY STRETCH ──────────────────
# docs/dirty-plan.md §2: the WinUI arm composes its asterisk into the
# RENDERED CAPTION, which is what expect_title reads there, so a title
# read while the window is dirty answers "notes" on four lanes and
# "*notes" on the fifth. THE STRETCH IS THE SCENE'S OWN CLAIM: from an
# `expect_dirty true` to the next `expect_dirty false`, and for a window of
# documents from `expect_document_dirty "T" true` to its `false`, since the
# title a window of documents shows is its front document's, marked with it
# (docs/doctabs-plan.md §1.4).
def title_dirty_lint(src, path):
    bad = []
    dirty = None
    dirty_line = 0
    docs = {}
    for lineno, step in enumerate(src.split("\n"), start=1):
        s = step.strip()
        if not s or s.startswith("#"):
            continue
        m = re.match(r"expect_dirty\s+(true|false)\s*$", s)
        if m:
            dirty = m.group(1) == "true"
            dirty_line = lineno
            continue
        m = re.match(r'expect_document_dirty\s+"([^"]*)"\s+(true|false)\s*$', s)
        if m:
            docs[m.group(1)] = (m.group(2) == "true", lineno)
            continue
        t = re.match(r'expect_title\s+"([^"]*)"', s)
        if t and docs.get(t.group(1), (False, 0))[0]:
            dirty, dirty_line = True, docs[t.group(1)][1]
        if s.startswith("expect_title") and dirty:
            bad.append(
                f"{path}:{lineno}: {s} — this window was claimed DIRTY "
                f"at line {dirty_line} and nothing has cleared the "
                "claim. The WinUI arm composes its unsaved-work "
                "asterisk into the RENDERED CAPTION, which is what "
                "expect_title reads there, so this line compares one "
                "string on four lanes and a marked one on the fifth "
                "(docs/dirty-plan.md D1 and its open question 2). Put "
                "an `expect_dirty false` in front of it: a title read "
                "is a five-lane byte comparison only once the scene "
                "has CLAIMED the window clean, and that claim is the "
                "only record a gate has")
    return bad


# Both directions: a title read inside the stretch must FAIL, and the
# same read after the mark comes down must PASS.
if not title_dirty_lint('expect_dirty true\nexpect_title "notes"\n',
                        "-"):
    selftest_fail("expect_title inside a dirty stretch passed")
if title_dirty_lint('expect_dirty true\nexpect_dirty false\n'
                    'expect_title "notes"\n', "-"):
    selftest_fail("expect_title after the mark cleared was refused")
if title_dirty_lint('expect_title "window probe"\n', "-"):
    selftest_fail("a scene with no dirty claim at all was refused")
if not title_dirty_lint('expect_document_dirty "notes" true\nexpect_title "notes"\n', "-"):
    selftest_fail("expect_title of a document claimed dirty passed")
if title_dirty_lint('expect_document_dirty "notes" true\nexpect_document_dirty "notes" false\n'
                    'expect_title "notes"\n', "-"):
    selftest_fail("expect_title after the document's mark cleared was refused")
if title_dirty_lint('expect_document_dirty "notes" true\nexpect_title "draft"\n', "-"):
    selftest_fail("expect_title of a clean document beside a dirty one was refused")
# AND ON THE REAL FILE THAT NEEDS IT: the perturbation moves
# editor.steps' own launch title read to just after an
# `expect_dirty true`; an unchanged file is a FAILED test.
patched, applied = sub_first(
    r'^expect_document_dirty "notes" true$',
    'expect_document_dirty "notes" true\nexpect_title "notes"', editor_text, flags=re.M)
if applied != 1:
    print(f"check-steps: SELF-TEST FAIL (the title/dirty perturbation "
          f"applied {applied} times, wanted 1 — editor.steps no longer "
          f"claims a dirty stretch and this negative test is now "
          f"vacuous)", file=sys.stderr)
    raise SystemExit(1)
if not title_dirty_lint(patched, "-"):
    selftest_fail("editor.steps with a title read inside a dirty "
                  "stretch passed the real file")


# ── TWO ALERTS WITH THE SAME TITLE NEED `expect_alerts 0` BETWEEN ────
# docs/traps.md: "A cancelled alert satisfies the expect for the NEXT one
# with the same title" (measured 2026-08-10, iOS, editor.steps).
# WHAT THIS DELIBERATELY DOES NOT CATCH, since a guard that fires on
# correct scripts gets deleted rather than obeyed — the race needs BOTH
# (1) the titles repeating, and (2) the answer being `cancel`, whose
# continuation leaves everything as it was, so every assertion after it
# was already true.
def alert_wait_lint(src, path):
    bad = []
    cancelled = None         # (line, title) of the last CANCELLED alert
    seen = None              # the title expect_alert last matched
    for lineno, step in enumerate(src.split("\n"), start=1):
        s = step.strip()
        if not s or s.startswith("#"):
            continue
        m = re.match(r'expect_alert\s+"(.*)"\s*$', s)
        if m:
            if cancelled and cancelled[1] == m.group(1):
                bad.append(
                    f"{path}:{lineno}: {s} — the alert CANCELLED at "
                    f"line {cancelled[0]} carries the SAME title and "
                    "nothing has asserted it is gone. expect_alert "
                    "matches by title, so this line can be satisfied "
                    "by the dialog still on screen; the app then shows "
                    "its next one into a live slot and the core aborts "
                    "the guest (\"alert N is already live — one alert "
                    "per process\"). Put `expect_alerts 0` between "
                    "them: a cancel changes nothing, so every other "
                    "assertion here was already true and only the "
                    "dialog count can be the wait")
            seen = m.group(1)
            continue
        if re.match(r"expect_alerts\s+0\s*$", s):
            cancelled = None
            seen = None
            continue
        m = re.match(r"alert_choose\s+(\S+)\s*$", s)
        if m:
            cancelled = ((lineno, seen) if m.group(1) == "cancel"
                         else None)
    return bad


# Every direction, including the three that must PASS: the pair behind a
# count assertion, a repeat after an ACTION (waitable — confirm.steps),
# and two DIFFERENT titles.
if not alert_wait_lint('expect_alert "x"\nalert_choose cancel\n'
                       'expect_alert "x"\n', "-"):
    selftest_fail("a cancelled same-title repeat with no wait passed")
if alert_wait_lint('expect_alert "x"\nalert_choose cancel\n'
                   'expect_alerts 0\nexpect_alert "x"\n', "-"):
    selftest_fail("a same-title repeat behind expect_alerts 0 was "
                  "refused")
if alert_wait_lint('expect_alert "x"\nalert_choose 0\n'
                   'expect_alert "x"\n', "-"):
    selftest_fail("a same-title repeat after an ACTION was refused")
if alert_wait_lint('expect_alert "x"\nalert_choose cancel\n'
                   'expect_alert "y"\n', "-"):
    selftest_fail("two DIFFERENT alert titles were refused")
# AND ON THE REAL FILE THAT PROVOKED IT: delete editortabs.steps' first
# `expect_alerts 0` and the lint must catch what the iOS lane caught.
patched, applied = sub_first(r"^expect_alerts 0\n", "",
                             read_rel("tools/scenes/editortabs.steps"), flags=re.M)
if applied != 1:
    print(f"check-steps: SELF-TEST FAIL (the alert-wait perturbation "
          f"applied {applied} times, wanted 1 — editortabs.steps no longer "
          f"spells the wait and this negative test is now vacuous)",
          file=sys.stderr)
    raise SystemExit(1)
if not alert_wait_lint(patched, "-"):
    selftest_fail("editortabs.steps with its alert wait deleted passed the "
                  "real file")

for p in STEPS:
    out = typing_lint(STEPS_TEXT[p], steps_rel(p))
    if out:
        print(f"check-steps: {steps_rel(p)} types in a way no keyboard "
              f"can:", file=sys.stderr)
        print("\n".join(out), file=sys.stderr)
        status = 1
    out = title_dirty_lint(STEPS_TEXT[p], steps_rel(p))
    if out:
        print(f"check-steps: {steps_rel(p)} asserts a window title "
              f"while the window is dirty:", file=sys.stderr)
        print("\n".join(out), file=sys.stderr)
        status = 1
    out = alert_wait_lint(STEPS_TEXT[p], steps_rel(p))
    if out:
        print(f"check-steps: {steps_rel(p)} reopens a same-titled "
              f"alert with no wait:", file=sys.stderr)
        print("\n".join(out), file=sys.stderr)
        status = 1

# Every scene script must be reachable by name and WIRED into every
# platform runner, which registration alone does not give. EVERY runner
# is held to a STRUCTURAL signature and NEVER to the bare name: a
# name-level check is satisfied by a COMMENT and by unrelated CODE
# (`window` inside resize_window), which is how four pairs once claimed
# wiring that did not exist.
#
# A runner may DECLARE a scene off instead (*_DESKTOP_ONLY_SCENES,
# IOS_UNWIRED_SCENES); a declaration naming a scene the roster lacks, or
# one that is ALSO wired, is a red. EXCEPT where the backend declares
# `depth_stub("<scene>")`, which check-stubs reads from the other side:
# a scene's legs are wired IF AND ONLY IF that backend has the feature.
#
# THE EXEMPTION IS KEYED ON THE SCENE'S FEATURES, NOT ITS NAME, or the
# two gates contradict each other — a scene can demand a feature it is
# not named after (`todos.steps` activates Edit>Undo).
# tools/lib/scene-features.py derives the pairs, for both gates.
def wired():
    r = subprocess.run(
        ["python3", "tools/lib/scene-features.py", "--mode", "exempt"],
        cwd=ROOT, capture_output=True, text=True, check=False)
    if r.returncode != 0:
        print("check-steps: scene-features.py could not derive the "
              "depth-stub exemptions", file=sys.stderr)
        return 1
    exempt = {tuple(line.split("\t"))
              for line in r.stdout.splitlines() if line.strip()}

    # The iOS roster is the lane MODULE's: every suite's scenes plus the
    # declared-off lists come from the import.
    ios_wired = sorted(ios_lane.wired_scenes())
    ios_declared = sorted(set(ios_lane.DESKTOP_ONLY_SCENES)
                          | set(ios_lane.UNWIRED_SCENES)
                          | set(ios_lane.OFF_SCENES))
    android_wired = sorted(android_lane.wired_scenes())
    android_declared = sorted(set(android_lane.DESKTOP_ONLY_SCENES)
                              | set(android_lane.UNWIRED_SCENES))
    # A reader that reads nothing agrees with everything.
    if not ios_wired:
        print("check-steps: wired() read NO scenes out of the ios lane "
              "module's suite lists — they moved, and this clause "
              "is blind", file=sys.stderr)
        return 1
    if not android_wired:
        print("check-steps: wired() read NO scenes out of the android "
              "lane module's suite lists — they moved, and this "
              "clause is blind", file=sys.stderr)
        return 1

    roster = {p.stem for p in STEPS}
    failed = 0
    for decl in ios_declared:
        if decl not in roster:
            print(f'check-steps: the ios lane module declares "{decl}" '
                  f"off, but no such scene exists", file=sys.stderr)
            failed = 1
        if decl in ios_wired:
            print(f'check-steps: the ios lane module declares "{decl}" '
                  f"off AND a suite lists it — one of the two is "
                  f"stale", file=sys.stderr)
            failed = 1
    for decl in android_declared:
        if decl not in roster:
            print(f'check-steps: the android lane module declares '
                  f'"{decl}" off, but no such scene exists',
                  file=sys.stderr)
            failed = 1
        if decl in android_wired:
            print(f'check-steps: the android lane module declares '
                  f'"{decl}" off AND a suite lists it — one of the two '
                  f"is stale", file=sys.stderr)
            failed = 1

    runner_texts = {
        "tools/linux/run-suites.sh":
            read_rel("tools/linux/run-suites.sh"),
        # Read from the lane MODULES, not text; the keys match
        # scene-features.py's RUNNERS rows so the exemptions line up.
        "tools/lib/lanes/win.py": "",
        "tools/lib/lanes/ios.py": "",
        "tools/lib/lanes/android.py": "",
        "tools/lib/lanes/mac.py": "",
    }
    win_scenes = {win_lane.scene_lang(leg)[0] for leg in win_lane.legs()}
    mac_wired = mac_lane.wired_scenes()
    if not mac_wired:
        print("check-steps: wired() read NO scenes out of the mac lane "
              "module's queue — it moved, and this clause is blind",
              file=sys.stderr)
        return 1
    linux_off_line = re.findall(r'^OFF_SCENES="([^"]*)"$',
                                runner_texts["tools/linux/run-suites.sh"], re.M)
    if len(linux_off_line) != 1:
        print("check-steps: tools/linux/run-suites.sh carries "
              f"{len(linux_off_line)} `OFF_SCENES=\"...\"` lines, wanted "
              "exactly one", file=sys.stderr)
        failed = 1
    linux_off = set(" ".join(linux_off_line).split())
    linux_text = runner_texts["tools/linux/run-suites.sh"]
    off_tables = [
        ("mac", mac_lane.OFF_SCENES, lambda s: s in mac_wired),
        ("win", win_lane.OFF_SCENES, lambda s: s in win_scenes),
        ("linux", dict.fromkeys(linux_off, "run-suites.sh's OFF_SCENES"),
         lambda s: f'run "$proto" {s}-' in linux_text),
    ]
    for lane_name, table, is_wired in off_tables:
        for decl, why in table.items():
            if decl not in roster:
                print(f'check-steps: the {lane_name} lane declares "{decl}" off '
                      f"({why}), but no such scene exists", file=sys.stderr)
                failed = 1
            if is_wired(decl):
                print(f'check-steps: the {lane_name} lane declares "{decl}" off '
                      f"AND wires a leg for it — one of the two is stale",
                      file=sys.stderr)
                failed = 1
    for p in STEPS:
        scene = p.stem
        for runner, text in runner_texts.items():
            if (runner, scene) in exempt:
                continue
            if runner == "tools/lib/lanes/ios.py":
                ok = scene in ios_wired or scene in ios_declared
                if not ok:
                    print(f'check-steps: scene "{scene}" has no leg in '
                          f"the ios lane module and is not declared "
                          f"off ({runner})", file=sys.stderr)
                    failed = 1
            elif runner == "tools/lib/lanes/android.py":
                # milestone2 needs no special case here: the bare suite
                # legs map to it through the module's own scene_of.
                ok = (scene in android_wired
                      or scene in android_declared)
                if not ok:
                    print(f'check-steps: scene "{scene}" has no leg in '
                          f"the android lane module and is not "
                          f"declared off ({runner})", file=sys.stderr)
                    failed = 1
            elif runner == "tools/lib/lanes/win.py":
                if scene not in win_scenes and scene not in win_lane.OFF_SCENES:
                    print(f'check-steps: scene "{scene}" has no leg in '
                          f"the win lane module ({runner})",
                          file=sys.stderr)
                    failed = 1
            elif runner == "tools/lib/lanes/mac.py":
                if scene not in mac_wired and scene not in mac_lane.OFF_SCENES:
                    print(f'check-steps: scene "{scene}" has no leg in '
                          f"the mac lane module and is not declared off "
                          f"({runner})", file=sys.stderr)
                    failed = 1
            else:
                sig = f'run "$proto" {scene}-'
                if scene == "milestone2":
                    sig = scene
                if sig not in text and scene not in linux_off:
                    print(f'check-steps: scene "{scene}" has no live '
                          f'legs in {runner} (wanted "{sig}") and is not '
                          f"declared off in its OFF_SCENES",
                          file=sys.stderr)
                    failed = 1
    return failed


if wired():
    status = 1


# THE SECOND ACT (docs/tasks-s9-plan.md R6a). `relaunch` splits a scene
# in two: act one ends there and act two runs in the process the platform
# starts on the tap. Four things no other gate can see.
#
# THE SHAPE. At most one `relaunch` per scene, ALONE ON ITS LINE (all
# three harnesses split the script at that line, so one folded into a `;`
# statement would be parsed as a verb and never split anything), and an
# act two that is not empty — a marker with no steps is a second process
# with nothing to do and a runner waiting out its ceiling on a verdict
# that never comes.
#
# THE DOORS. The RUNNER pushes the platform's relaunch, so every lane
# that carries a `relaunch` scene must name its own door: the four python
# lane modules export `RELAUNCH_DOOR = {"<scene>": "<door>"}` and
# tools/linux/run-suites.sh carries `RELAUNCH_DOOR_<SCENE>=<door>`. A
# lane that runs act one and pushes nothing is a leg that dies at its
# timeout with act one green.
#
# ONE PATH. The core computes `<state>/act2/<id>` once
# (crates/kaya/src/act2.rs) and hands it to whichever harness is running
# through KAYA_ACT2_DIR and KAYA_ACT2_VERDICT. An interpreter that
# composed its own would agree with the core until a state home moved,
# and then the second process would consume nothing and the runner would
# poll a file nobody writes — with every lane green on act one.
RELAUNCH = "relaunch"
# The verb's one optional argument (docs/tasks-s4-plan.md P5). Bare is the
# notification door; `launch` is the plain one — the runner starts the same
# artifact the way a user would, with nothing pending. Held here so the
# grammar and the three harnesses' parsers cannot drift apart.
RELAUNCH_DOORS = {"launch", "resume", "fresh"}
# THE ONE DOOR WITH AN ARGUMENT (docs/app-links-plan.md L5): `relaunch
# link "<url>"` — the runner starts the app THROUGH the platform with
# that URL, and act one prints it on the `KAYA_RELAUNCH:` line for the
# runner to read. Held here so the grammar and the three harnesses'
# parsers cannot drift apart.
RELAUNCH_DOOR_WITH_URL = "link"
# The env names the core exports and each harness reads; the state roots
# it alone may spell.
ACT2_ENV = ("KAYA_ACT2_DIR", "KAYA_ACT2_VERDICT")
# READ COMMENT-STRIPPED, and the PROSE form `<state>/act2/<id>` is
# deliberately not among them: that sentence is how the rule is written
# down, in the doc comments and in the harnesses' own refusals. What is
# refused is the COMPOSITION — the literal segment, and the state roots
# only the core may read.
ACT2_ROOTS = (".local/state", "XDG_STATE_HOME", "LOCALAPPDATA", '"act2"')


def strip_comments(text):
    """Blank `//` and `/* */` outside string literals — one reader for
    Rust, Swift and Kotlin, which spell comments and strings alike. A
    guard named in the prose beside its call is not a call
    (tools/check-appearance.py learned this twice)."""
    out, i, n = [], 0, len(text)
    while i < n:
        c = text[i]
        if c == '"':
            out.append(c)
            i += 1
            while i < n and text[i] != '"':
                if text[i] == "\\" and i + 1 < n:
                    out.append(text[i])
                    i += 1
                out.append(text[i])
                i += 1
            if i < n:
                out.append(text[i])
                i += 1
            continue
        if text.startswith("//", i):
            j = text.find("\n", i)
            j = n if j < 0 else j
            out.append(" " * (j - i))
            i = j
            continue
        if text.startswith("/*", i):
            j = text.find("*/", i + 2)
            j = n if j < 0 else j + 2
            out.append(" " * (j - i))
            i = j
            continue
        out.append(c)
        i += 1
    return "".join(out)
ACT2_READERS = {
    TARGET_SWIFT: ('environment["KAYA_ACT2_DIR"]',
                   'environment["KAYA_ACT2_VERDICT"]'),
    TARGET_KOTLIN: ('"KAYA_ACT2_DIR"', '"KAYA_ACT2_VERDICT"'),
    TARGET_HARNESS: ("crate::act2::ENV_DIR", "crate::act2::ENV_VERDICT"),
}


def relaunch_shape(words, line):
    """Why this `relaunch` line is malformed, or None.

    Three shapes and no fourth: bare (the notification door), one of
    RELAUNCH_DOORS (the plain one), and `link "<url>"` — the only door
    that carries an argument, and the URL must be QUOTED, since the
    three harnesses read it back with their quoted-string readers.
    """
    if len(words) == 1:
        return None
    door = words[1]
    if door == RELAUNCH_DOOR_WITH_URL:
        rest = line.split(None, 2)[2] if len(words) > 2 else ""
        if not (rest.startswith('"') and rest.endswith('"') and len(rest) > 2):
            return (f"`relaunch {RELAUNCH_DOOR_WITH_URL}` takes ONE quoted "
                    f"URL — the runner hands it to the platform and act one "
                    f"prints it on its `KAYA_RELAUNCH:` line — not "
                    f"{line!r}")
        return None
    if len(words) > 2 or door not in RELAUNCH_DOORS:
        return (f"`relaunch` takes no argument (the notification door), "
                f"one of {sorted(RELAUNCH_DOORS)} (the plain one) or "
                f"`{RELAUNCH_DOOR_WITH_URL} \"<url>\"` (the platform "
                f"starts the app with that link), not {line!r}")
    return None


def relaunch_scenes(step_files):
    """(scene -> act-two statement count) and the shape findings."""
    scenes, bad = {}, []
    for path, text in step_files:
        lines = text.splitlines()
        at = []
        for n, raw in enumerate(lines):
            line = raw.strip()
            if line.startswith("#"):
                continue
            # THE VERB IS THE FIRST WORD, and the DOOR may ride beside it
            # (docs/tasks-s4-plan.md P5): bare `relaunch` is the
            # notification door, `relaunch launch` the plain one. Both
            # harnesses split the script on the same first-word rule.
            words = line.split()
            if words[:1] == [RELAUNCH]:
                why = relaunch_shape(words, line)
                if why:
                    bad.append(f"{path}:{n + 1}: {why}")
                    continue
                at.append(n)
            elif re.search(r"(^|;)\s*relaunch\b", line):
                bad.append(f"{path}:{n + 1}: `relaunch` shares its line "
                           f"with another statement. Every harness splits "
                           f"the script at that LINE, so this one would "
                           f"parse as a verb and split nothing: put it on "
                           f"a line of its own")
        if not at:
            continue
        if len(at) > 1:
            bad.append(f"{path}: {len(at)} `relaunch` lines (lines "
                       f"{', '.join(str(n + 1) for n in at)}) — a scene has "
                       f"at most one second act, and the marker carries "
                       f"everything after the FIRST, so the rest would run "
                       f"in a process nobody relaunched")
            continue
        after = [line.strip() for line in lines[at[0] + 1:]]
        after = [line for line in after
                 if line and not line.startswith("#")]
        if not after:
            bad.append(f"{path}: `relaunch` is the last statement — act "
                       f"two would be empty, so the second process would "
                       f"have nothing to run and the runner would wait out "
                       f"its ceiling for a verdict nobody writes")
            continue
        scenes[pathlib.Path(path).stem] = len(after)
    return scenes, bad


def relaunch_doors(scenes, runners, sources):
    """Every runner carrying a `relaunch` scene names its door, and no
    harness spells the core's path."""
    bad = []
    for scene in sorted(scenes):
        for label, doors, wired in runners:
            if scene not in wired:
                continue
            if scene not in doors:
                bad.append(f'{label}: scene "{scene}" carries a '
                           f"`relaunch` and this runner wires it, but "
                           f"names no relaunch door. Act one exits and "
                           f"nothing pushes the platform's own door, so "
                           f"the leg waits out its ceiling with act one "
                           f"green (docs/tasks-s9-plan.md R6a)")
            elif not doors[scene]:
                bad.append(f'{label}: scene "{scene}" is mapped to an '
                           f"EMPTY door name — a door nobody can name is "
                           f"a door nobody built")
    for rel, wanted in ACT2_READERS.items():
        text = sources[rel]
        for name in wanted:
            if name not in text:
                bad.append(f"{rel} does not read {name}: the core "
                           f"computes <state>/act2/<id> once and hands it "
                           f"over, and a harness that stopped reading it "
                           f"is either composing its own or has no second "
                           f"act at all")
        code = strip_comments(text)
        for root in ACT2_ROOTS:
            if root in code:
                bad.append(f"{rel} spells {root!r}: the act-two directory "
                           f"is the CORE's (crates/kaya/src/act2.rs) and "
                           f"arrives in {ACT2_ENV[0]}. A second copy agrees "
                           f"until a state home moves, and then the second "
                           f"process consumes nothing while act one stays "
                           f"green")
    return bad


# ACT ONE'S LINE IS DISTINCT FROM THE ORDINARY VERDICT, IN ALL THREE.
# THE FALSE PASS THIS FORBIDS: every runner decides a leg by looking for
# `KAYA_SELFTEST: OK` in the log, so a harness that spelled act one
# `KAYA_SELFTEST: OK (ACT 1 …)` would be read as a finished green leg —
# the door never pushed, act two never run, and the lane green. No scene
# can fail that, because the scene's own steps all passed.
ACT_ONE_OK = "KAYA_SELFTEST: ACT 1 OK"
ACT_ONE_FAILED = "KAYA_SELFTEST: ACT 1 FAILED"
ORDINARY_OK = "KAYA_SELFTEST: OK"


def act_one_verdict(sources):
    bad = []
    for rel, text in sources.items():
        for wanted in (ACT_ONE_OK, ACT_ONE_FAILED):
            if wanted not in text:
                bad.append(f"{rel} does not spell {wanted!r}: act one's "
                           f"verdict is what the runner reads before it "
                           f"pushes the platform's door, and one spelled "
                           f"another way is a leg that stops after act one")
        # The literal the harness prints, read out of the file: if it
        # CONTAINS the ordinary verdict, every runner reads act one as a
        # finished green leg.
        for line in text.splitlines():
            if ACT_ONE_OK in line or ACT_ONE_FAILED in line:
                continue
            if "ACT 1" in line and ORDINARY_OK in line:
                bad.append(f"{rel}: {line.strip()!r} spells act one's "
                           f"verdict so that it contains "
                           f"{ORDINARY_OK!r} — every runner greps for "
                           f"that, so this leg would be read as a "
                           f"finished green run and act two would never "
                           f"be started")
    return bad


LINUX_DOOR_RE = re.compile(r"RELAUNCH_DOOR_([A-Z0-9_]+)=(\S*)")


def linux_doors(text):
    return {scene.lower(): door
            for scene, door in LINUX_DOOR_RE.findall(text)}


_step_files = [(steps_rel(p), STEPS_TEXT[p]) for p in STEPS]
_relaunch, _relaunch_bad = relaunch_scenes(_step_files)
_act2_sources = {rel: read_rel(rel) for rel in ACT2_READERS}
_runners = [
    ("tools/lib/lanes/mac.py", mac_lane.RELAUNCH_DOOR,
     mac_lane.wired_scenes()),
    ("tools/lib/lanes/ios.py", ios_lane.RELAUNCH_DOOR,
     ios_lane.wired_scenes()),
    ("tools/lib/lanes/android.py", android_lane.RELAUNCH_DOOR,
     android_lane.wired_scenes()),
    ("tools/lib/lanes/win.py", win_lane.RELAUNCH_DOOR,
     {win_lane.scene_lang(leg)[0] for leg in win_lane.legs()}),
    ("tools/linux/run-suites.sh",
     linux_doors(read_rel("tools/linux/run-suites.sh")),
     {p.stem for p in STEPS} - set(" ".join(re.findall(
         r'^OFF_SCENES="([^"]*)"$', read_rel("tools/linux/run-suites.sh"),
         re.M)).split())),
]
_relaunch_bad += relaunch_doors(_relaunch, _runners, _act2_sources)
_relaunch_bad += act_one_verdict(_act2_sources)
for _f in _relaunch_bad:
    print(f"check-steps: {_f}", file=sys.stderr)
    status = 1
if not _relaunch:
    selftest_fail("no scene carries a `relaunch` line — the second act's "
                  "clauses read nothing and agree with everything")

# WATCHED NEGATIVES, counts printed: each is a shape that would ship a
# second act nobody runs.
_ONE = [("tasks.steps", "expect_entries 0\nrelaunch\nexpect_entries 1\n"),
        # THE PLAIN DOOR'S SHAPE, from the other side: taskspersist.steps
        # carries it, and a clause that only ever read the bare form would
        # have refused the whole file (docs/tasks-s4-plan.md P5).
        ("taskspersist.steps",
         "expect_entries 0\nrelaunch launch\nexpect_pref week_start \"1\"\n")]
_one_scenes, _one_bad = relaunch_scenes(_ONE)
if _one_bad:
    selftest_fail(f"the real `relaunch` shapes were refused: {_one_bad}")
if sorted(_one_scenes) != ["tasks", "taskspersist"]:
    selftest_fail(f"the two real `relaunch` scenes did not both parse: "
                  f"{sorted(_one_scenes)}")
for _label, _files, _want in (
        ("two relaunch lines", [("x.steps", "expect_entries 0\nrelaunch\n"
                                 "expect_entries 1\nrelaunch\nexpect_entries 2\n")],
         "at most one second act"),
        ("a relaunch folded onto a `;` line",
         [("x.steps", "expect_entries 0\nback; relaunch\nexpect_entries 1\n")],
         "shares its line"),
        ("an empty act two",
         [("x.steps", "expect_entries 0\nrelaunch\n# nothing\n")],
         "act \ntwo would be empty".replace("\n", "")),
        ("a door no runner has",
         [("x.steps", "expect_entries 0\nrelaunch sideways\n"
                      "expect_entries 1\n")],
         "takes no argument"),
):
    _out = relaunch_scenes(_files)[1]
    if not any(_want in f for f in _out):
        selftest_fail(f"the second act's shape clause passed {_label} "
                      f"(wanted a finding naming {_want!r}; got {_out!r})")
    print(f"check-steps: self-test the second act refuses {_label}, "
          f"{len(_out)} finding(s)", file=sys.stderr)
for _label, _runners_bad, _sources_bad, _want in (
        ("a lane with the door withheld",
         [("tools/lib/lanes/mac.py", {}, {"tasks"})], _act2_sources,
         "names no relaunch door"),
        ("a lane with an empty door name",
         [("tools/linux/run-suites.sh", {"tasks": ""}, {"tasks"})],
         _act2_sources, "EMPTY door name"),
        ("an interpreter that stopped reading the core's path",
         [], {**_act2_sources,
              TARGET_SWIFT: _act2_sources[TARGET_SWIFT].replace(
                  'environment["KAYA_ACT2_DIR"]', 'environment["KAYA_DIR"]')},
         "does not read"),
        ("an interpreter composing the state home itself",
         [], {**_act2_sources,
              TARGET_KOTLIN: _act2_sources[TARGET_KOTLIN]
              + '\nval d = File(home, "act2")\n'},
         "spells"),
):
    _out = relaunch_doors({"tasks": 2}, _runners_bad, _sources_bad)
    if not any(_want in f for f in _out):
        selftest_fail(f"the second act's door clause passed {_label} "
                      f"(wanted a finding naming {_want!r}; got {_out!r})")
    print(f"check-steps: self-test the second act refuses {_label}, "
          f"{len(_out)} finding(s)", file=sys.stderr)
for _label, _doctored, _want in (
        ("a harness that stopped spelling act one's verdict",
         {TARGET_HARNESS: _act2_sources[TARGET_HARNESS].replace(
             ACT_ONE_OK, "KAYA_SELFTEST: FIRST HALF OK")},
         "does not spell"),
        ("act one's line spelled so a runner reads it as a green leg",
         {TARGET_SWIFT: _act2_sources[TARGET_SWIFT].replace(
             f'"{ACT_ONE_OK} (',
             f'"{ORDINARY_OK} (ACT 1 ')},
         "would be read as a"),
):
    _out = act_one_verdict(_doctored)
    if not any(_want in f for f in _out):
        selftest_fail(f"the act-one verdict clause passed {_label} "
                      f"(wanted a finding naming {_want!r}; got {_out!r})")
    print(f"check-steps: self-test the second act refuses {_label}, "
          f"{len(_out)} finding(s)", file=sys.stderr)
print(f"check-steps: the second act: {len(_relaunch)} scene(s) with a "
      f"`relaunch`, {len(_runners)} runner(s) naming a door, "
      f"{len(ACT2_READERS)} harness(es) reading the core's path",
      file=sys.stderr)


# THE ACCESSIBILITY BUS IS PART OF A LEG'S WIRING, on the one lane that
# has to supply it (docs/traps.md: "On linux, GTK and the harness find
# the session bus by DIFFERENT means"). tools/linux/a11y-leg.sh is what
# reconciles them. The bus-reading METHODS are pinned against gtk.rs
# rather than listed here alone: a sixth one must name its verb or this
# gate quietly stops covering the scenes that use it.
AX_VERB = {
    "ax": "expect_ax",
    # A range's thumb: `expect_ax range#0 low "slider/In"` (docs/range-plan.md §5).
    "ax_thumb": "expect_ax",
    "ax_hint": "expect_ax_hint",
    "highlights": "expect_highlights",
    "selection": "expect_selection",
    "revealed": "expect_revealed",
    # The file dialogs are read and driven over the same bus: the chat leg
    # ran without the wrapper and every dialog step answered "no file
    # dialog live" (2026-09-26).
    "file_dialog_state": "expect_file_dialog",
    "choose_file": "file_choose",
    "save_dialog_state": "expect_save_dialog",
    "set_save_name": "file_dialog_name",
    "confirm_save": "file_save",
    # A row's or a section's state, read off the bus's StateSet: tracks ran
    # without the wrapper and every expect_selected read "no accessibility
    # bus" (2026-10-17).
    "selected_read": "expect_selected",
    # A checkbox's checked or pressed state (docs/media-player-plan.md M8).
    "checked_read": "expect_checked",
    "expanded": "expect_expanded",
    # What Orca is told of the caret's list item, and the field's text (RD18).
    "ax_item": "expect_ax_item",
    "ax_text": "expect_ax_text",
}


def ax_bus(root):
    root = pathlib.Path(root)
    bad = []

    gtk = (root / "crates/kaya/src/gtk.rs").read_text(
        encoding="utf-8").splitlines()
    readers = set()
    for i, line in enumerate(gtk):
        if "atspi_collect(" not in line \
                and "atspi_range_read(" not in line \
                and "atspi_states(" not in line \
                and "file_dialog_atspi(" not in line:
            continue
        for j in range(i, -1, -1):
            m = re.match(r"\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?"
                         r"fn\s+(\w+)", gtk[j])
            if m:
                readers.add(m.group(1))
                break
    readers -= {"atspi_collect", "atspi_range_read", "atspi_states", "file_dialog_atspi"}
    # A reader that read nothing agrees with everything.
    if not readers:
        bad.append("check-steps: no caller of "
                   "atspi_collect/atspi_range_read found in gtk.rs — "
                   "the bus readers moved and this clause is blind")
    for r in sorted(readers - set(AX_VERB)):
        bad.append(f'check-steps: gtk.rs method "{r}" reads the '
                   "accessibility bus but AX_VERB does not name its "
                   ".steps verb — add it, or every scene using that "
                   "verb loses its bus-wiring check")

    lines = (root / "tools/linux/run-suites.sh").read_text(
        encoding="utf-8").splitlines()
    legs = {}
    for i, line in enumerate(lines):
        m = re.match(r'\s*run\s+"\$proto"\s+([A-Za-z0-9_-]+)', line)
        if not m:
            continue
        chunk, j = line, i
        while chunk.rstrip().endswith("\\") and j + 1 < len(lines):
            j += 1
            chunk += lines[j]
        legs[m.group(1)] = chunk
    if len(legs) < 100:
        bad.append(f"check-steps: read only {len(legs)} legs out of "
                   'run-suites.sh — the leg spelling moved away from '
                   '`run "$proto" <name>` and this clause is blind')

    scenes = sorted((root / "tools/scenes").glob("*.steps"))
    ax_scenes = []
    for p in scenes:
        body = p.read_text(encoding="utf-8")
        verbs = sorted({v for v in AX_VERB.values()
                        if re.search(r"^\s*" + v + r"\b", body, re.M)})
        if verbs:
            ax_scenes.append((p.stem, verbs))
    if not ax_scenes:
        bad.append("check-steps: no scene asserts any ax-family verb — "
                   "the verbs were renamed and this clause is blind")

    # A scene the GTK backend depth-stubs has no linux leg BY DESIGN
    # (tools/lib/scene-features.py --mode exempt, the same rows wired()
    # reads), so it has no bus wiring to check yet; the clause returns the
    # moment the stub goes.
    r = subprocess.run(
        ["python3", "tools/lib/scene-features.py", "--mode", "exempt"],
        cwd=ROOT, capture_output=True, text=True, check=False)
    linux_exempt = {line.split("\t")[1] for line in r.stdout.splitlines()
                    if line.startswith("tools/linux/run-suites.sh\t")}
    # A scene the runner declares off has no linux leg either.
    off = re.search(r'^OFF_SCENES="([^"]*)"',
                    (root / "tools/linux/run-suites.sh").read_text(encoding="utf-8"), re.M)
    linux_exempt |= set(off.group(1).split()) if off else set()
    for scene, verbs in ax_scenes:
        # BY THE SCENE IT RUNS, not only its name: `richdocdark-rust`
        # runs richdoc and slipped past a name match (2026-11-15).
        mine = {n: c for n, c in legs.items()
                if n == scene or n.startswith(scene + "-")
                or re.search(r"KAYA_SELFTEST=" + re.escape(scene) + r"(\s|$)", c)}
        if not mine and scene in linux_exempt:
            continue
        if not mine:
            bad.append(f'check-steps: scene "{scene}" asserts '
                       f"{verbs[0]} but has no `run \"$proto\" "
                       f"{scene}-` leg in run-suites.sh")
            continue
        for name, cmd in sorted(mine.items()):
            if "tools/linux/a11y-leg.sh" in cmd:
                continue
            bad.append(
                f'check-steps: linux leg "{name}" runs a scene '
                f"asserting {', '.join(verbs)} but does NOT go through "
                "tools/linux/a11y-leg.sh. GTK publishes the tree onto "
                "an autolaunched session bus that the harness's zbus "
                "reader cannot find, so every ax read answers "
                '"<not in the accessibility tree>" on both protocols '
                "(the traps entry on the a11y session bus)")
    return bad


ax_out = ax_bus(ROOT)
if ax_out:
    print("\n".join(ax_out), file=sys.stderr)
    status = 1


# Watched negatives on doctored COPIES of the real files, never the tree,
# with the substitution count printed.
def ax_bus_selftest(label, want, doctor):
    with tempfile.TemporaryDirectory() as td:
        d = pathlib.Path(td)
        (d / "tools/linux").mkdir(parents=True)
        (d / "crates/kaya/src").mkdir(parents=True)
        shutil.copytree(ROOT / "tools/scenes", d / "tools/scenes")
        shutil.copy(ROOT / "tools/linux/run-suites.sh",
                    d / "tools/linux/run-suites.sh")
        shutil.copy(ROOT / "crates/kaya/src/gtk.rs",
                    d / "crates/kaya/src/gtk.rs")
        if not doctor(d):
            print(f'check-steps: ax_bus self-test "{label}" could not '
                  f"doctor its copy", file=sys.stderr)
            return False
        out = ax_bus(d)
        if not out:
            print(f'check-steps: ax_bus self-test "{label}" PASSED a '
                  f"tree it must refuse", file=sys.stderr)
            return False
        if any(want in b for b in out):
            return True
        print(f'check-steps: ax_bus self-test "{label}" refused, but '
              f'not for the stated reason (wanted "{want}"):',
              file=sys.stderr)
        print("\n".join(out), file=sys.stderr)
        return False


# 1. THE SHIPPED BUG ITSELF: the canvas leg as ee7bc41 wired it, with
#    no a11y-leg.sh. It must be refused, and it must NAME canvas-rust.
def ax_bus_doctor_canvas(d):
    p = d / "tools/linux/run-suites.sh"
    src = p.read_text(encoding="utf-8")
    old = ('run "$proto" canvas-rust env KAYA_SELFTEST=canvas \\\n'
           '        tools/linux/a11y-leg.sh '
           '"$CARGO_TARGET_DIR/debug/examples/canvas"')
    new = ('run "$proto" canvas-rust env KAYA_SELFTEST=canvas \\\n'
           '        "$CARGO_TARGET_DIR/debug/examples/canvas"')
    n = src.count(old)
    print(f"  ax_bus self-test 1: un-wired the canvas leg's bus, {n} "
          f"substitution(s)")
    if n != 1:
        return False
    p.write_text(src.replace(old, new), encoding="utf-8")
    return True


if not ax_bus_selftest("the canvas leg with no bus",
                       'leg "canvas-rust"', ax_bus_doctor_canvas):
    status = 1


# 2. THE SAME DEFECT ON A SCENE NOBODY WOULD SUSPECT: a11y-rust itself.
def ax_bus_doctor_a11y(d):
    p = d / "tools/linux/run-suites.sh"
    out, n = sub_count(
        r'(run "\$proto" a11y-rust env KAYA_SELFTEST=a11y \\\n\s*)'
        r"tools/linux/a11y-leg\.sh ", r"\1",
        p.read_text(encoding="utf-8"))
    print(f"  ax_bus self-test 2: un-wired the a11y-rust leg's bus, "
          f"{n} substitution(s)")
    if n != 1:
        return False
    p.write_text(out, encoding="utf-8")
    return True


if not ax_bus_selftest("the a11y leg with no bus", 'leg "a11y-rust"',
                       ax_bus_doctor_a11y):
    status = 1


# 3. A SIXTH BUS READER, unnamed by AX_VERB — the way this gate goes
#    blind.
def ax_bus_doctor_reader(d):
    p = d / "crates/kaya/src/gtk.rs"
    src = p.read_text(encoding="utf-8")
    anchor = ("fn atspi_collect(want: atspi::Role, index: usize, "
              "want_description: bool)")
    n = src.count(anchor)
    print(f"  ax_bus self-test 3: spliced a sixth bus reader, {n} "
          f"anchor(s)")
    if n != 1:
        return False
    p.write_text(src.replace(
        anchor,
        "fn landmarks(&self, target: crate::harness::Target) -> "
        "String {\n"
        "    atspi_collect(atspi::Role::Landmark, 0, false)"
        ".unwrap_or_default()\n"
        "}\n\n" + anchor, 1), encoding="utf-8")
    return True


if not ax_bus_selftest("a bus reader AX_VERB does not name",
                       'method "landmarks"', ax_bus_doctor_reader):
    status = 1


# THE VERB-FEATURE CROSS-CHECK — the other half of the same predicate.
# wired() above says when a stub HOLDS legs off a runner; this says when
# a runner runs legs it must not. Keyed on the scene NAME the question
# cannot be asked at all: a scene's name is not what a backend has to
# implement. tools/lib/scene-features.py holds the derivation.
if subprocess.run(["python3", "tools/lib/scene-features.py", "--mode",
                   "check"], cwd=ROOT, check=False).returncode != 0:
    status = 1


# Against a REAL scene corpus: the synthetic root borrows tools/scenes,
# scene.rs and hand-rolled-stubs.py from this tree and synthesizes only
# the runner and backend files, so the derivation under test ships.
def feature_selftest(scene, stub, extra=""):
    with tempfile.TemporaryDirectory() as td:
        d = pathlib.Path(td)
        for sub in ("tools/lib/lanes", "tools/linux", "tools/ios",
                    "crates/kaya/src", "swift",
                    "crates/kaya/src/winui",
                    "android/kaya/src/main/kotlin/dev/kaya"):
            (d / sub).mkdir(parents=True, exist_ok=True)
        shutil.copytree(ROOT / "tools/scenes", d / "tools/scenes")
        shutil.copy(ROOT / "crates/kaya/src/scene.rs",
                    d / "crates/kaya/src/scene.rs")
        shutil.copy(ROOT / "tools/lib/hand-rolled-stubs.py",
                    d / "tools/lib/hand-rolled-stubs.py")
        for empty in ("tools/linux/run-suites.sh",
                      "crates/kaya/src/gtk.rs",
                      "crates/kaya/src/winui/mod.rs",
                      "swift/KayaSwiftUI.swift"):
            (d / empty).write_text("", encoding="utf-8")
        # The lane modules are IMPORTED with a roster floor, so the
        # fixture's "runner that runs nothing" is a module whose scenes
        # pass the floor and match nothing.
        for lane_stub in ("tools/lib/lanes/win.py",
                          "tools/lib/lanes/ios.py",
                          "tools/lib/lanes/mac.py"):
            (d / lane_stub).write_text(
                "def wired_scenes():\n"
                "    return {f'zzfixture{i}' for i in range(12)}\n",
                encoding="utf-8")
        if extra:
            (d / "tools/scenes/zzprobe.steps").write_text(
                f'expect label#0 "x"\n{extra}\n', encoding="utf-8")
        # The android roster is a lanes module too: the fixture wires
        # exactly one real scene, padded past the import floor.
        (d / "tools/lib/lanes/android.py").write_text(
            "def wired_scenes():\n"
            f"    return {{{scene!r}}} | "
            "{f'zzfixture{i}' for i in range(11)}\n",
            encoding="utf-8")
        (d / "android/kaya/src/main/kotlin/dev/kaya/KayaCompose.kt"
         ).write_text(stub + "\n", encoding="utf-8")
        r = subprocess.run(
            ["python3", str(ROOT / "tools/lib/scene-features.py"),
             "--root", str(d), "--mode", "check"],
            capture_output=True, text=True, check=False)
        return r.returncode, r.stdout + r.stderr


# 1. THE EXACT SHAPE §8 RECORDS: the android runner running todos while
#    Compose stubs undo. It must fail, and it must NAME todos — naming
#    only `undo` sends the reader to the scene that is not the problem.
rc, selftest_out = feature_selftest(
    "todos", 'internal fun x(): Nothing = depthStub("undo")')
if rc == 0 or not re.search(
        r'runs "todos" legs[\s\S]*stubs "undo"[\s\S]*todos\.steps:',
        selftest_out):
    print("check-steps: SELF-TEST FAIL (a todos leg on a backend "
          "stubbing undo was not named):", file=sys.stderr)
    print(selftest_out, file=sys.stderr)
    raise SystemExit(1)
# 2. ...and the SAME stub with the legs pulled must PASS, or the interim
#    state of a depth slice is inexpressible.
rc, _ = feature_selftest(
    "menus", 'internal fun x(): Nothing = depthStub("undo")')
if rc != 0:
    selftest_fail("a stub with no legs wired was refused")
# 3. ...and with no stub at all, the same legs must PASS — otherwise 1
#    is failing for some reason that has nothing to do with the stub.
rc, _ = feature_selftest("todos", "")
if rc != 0:
    selftest_fail("todos legs on an unstubbed backend were refused")
# 4/5. THE CLIPBOARD ROWS FIRING CROSS-SCENE, which nothing in the tree
#    can show: `clipboard.steps` is NAMED after the feature it needs, so
#    a dead verb row and a live one look identical from outside. A probe
#    scene carries the verb under a name that implies nothing, once per
#    derivation — the VERB row and the ROLE row.
for probe in ('expect_clipboard text "x"', 'menu_activate '
              '"Edit>Paste"'):
    rc, selftest_out = feature_selftest(
        "zzprobe",
        'internal fun x(): Nothing = depthStub("clipboard")', probe)
    if rc == 0 or not re.search(
            r'runs "zzprobe" legs[\s\S]*stubs "clipboard"',
            selftest_out):
        print(f"check-steps: SELF-TEST FAIL (a clipboard rule did not "
              f"fire for: {probe})", file=sys.stderr)
        print(selftest_out, file=sys.stderr)
        raise SystemExit(1)

# The Android per-leg setup has an ORDER and every step's place matters
# (docs/traps.md: "An ordering constraint nothing enforces is a comment
# waiting to rot"). None of it is visible at the call site, and the
# failure surfaces much later as "the picker never appeared".
if subprocess.run(["python3", "tools/lib/android-leg-order.py"],
                  cwd=ROOT, check=False).returncode != 0:
    status = 1

# SCENES MEANS "THE LANGUAGE SWEEP LANDED". Each desktop runner derives
# its mechanical per-scene surfaces from SCENES — the source scp, the
# taskkill list — so a rust-only scene added there sends the runner
# looking for guests that do not exist. DEPTH_SCENES is that case.
def sweep_guests():
    LANGS = [
        ("go", "guests/go/{s}/{s}.go"),
        ("python", "guests/python/{s}.py"),
        ("js", "guests/js/{s}.ts"),
        ("csharp", "guests/csharp/{S}Scene.cs"),
        ("swift", "guests/swift/{s}.swift"),
        ("ocaml", "guests/ocaml/{s}.ml"),
        ("haskell", "guests/haskell/{s}.hs"),
    ]
    # The JVM and CLR guests are NOT one file per scene: one package plus
    # a selector with irregular class names, so a path pattern cannot see
    # them. What decides reachability is the selector dispatching it.
    SELECTORS = [
        ("java",
         "guests/java/dev/kaya/guests/Main.java"),
        ("csharp", "guests/csharp/Program.cs"),
    ]
    def desktop_scene_lists():
        """(runner, SCENES-or-None) for the three desktop lanes — the
        mac and windows lists are the lane modules', imported rather
        than regexed, so they cannot drift from what the runners
        stage."""
        out = [("tools/lib/lanes/mac.py", list(mac_lane.SCENES))]
        for runner in ("tools/linux/run-suites.sh",):
            m = re.search(r'^SCENES="([^"]+)"', read_rel(runner), re.M)
            out.append((runner, m.group(1).split() if m else None))
        out.append(("tools/lib/lanes/win.py", list(win_lane.SCENES)))
        return out

    bad = []
    for runner, listed in desktop_scene_lists():
        if listed is None:
            bad.append(f"{runner}: no SCENES variable")
            continue
        for scene in listed:
            for lang, pat in LANGS:
                rel = pat.format(s=scene, S=scene.capitalize())
                if not (ROOT / rel).exists():
                    bad.append(
                        f'{runner}: scene "{scene}" is in SCENES but '
                        f"has no {lang} guest ({rel}) — a rust-only "
                        f"scene belongs in DEPTH_SCENES")
    scenes = set()
    for _runner, listed in desktop_scene_lists():
        if listed:
            scenes.update(listed)
    for lang, selector in SELECTORS:
        text = read_rel(selector)
        for scene in sorted(scenes):
            # milestone2 is the DEFAULT arm in both selectors, reachable
            # without a case of its own — verified below, not assumed.
            if scene == "milestone2":
                continue
            if f'case "{scene}"' not in text:
                bad.append(
                    f'{selector}: scene "{scene}" is in SCENES but the '
                    f"{lang} selector never dispatches it — the guest "
                    f"is unreachable")
    # A GUEST THAT EXISTS BUT NO LEG RUNS IS INVISIBLE TO EVERY OTHER
    # GATE: wired() above demands only that a scene has SOME leg, so one
    # language covers for all of them. mac only, deliberately — this lane
    # names every leg `<scene>-<lang>-swiftui`, so the expectation is
    # exact.
    mac_leg_names = {name for name, _s, _l in mac_lane.legs()}
    if len(mac_leg_names) < 100:
        bad.append(f"tools/lib/lanes/mac.py: the mac queue lists "
                   f"{len(mac_leg_names)} legs — a roster that small "
                   f"is a moved table, and this sweep would agree "
                   f"with anything")
        return bad
    stubbed = read_rel("swift/KayaSwiftUI.swift")
    for scene in mac_lane.SCENES:
        if f'epthStub("{scene}", on: "macos")' in stubbed:
            continue
        for lang, pat in LANGS + [("rust", "guests/rust/{s}.rs")]:
            rel = pat.format(s=scene, S=scene.capitalize())
            if not (ROOT / rel).exists():
                continue
            # milestone2's legs drop the scene prefix — they ARE the
            # unprefixed originals, the same exception wired() carries.
            if mac_lane.leg_name(scene, lang) not in mac_leg_names:
                bad.append(
                    f'tools/lib/lanes/mac.py: scene "{scene}" has a '
                    f"{lang} guest but no leg runs it (wanted "
                    f'"{mac_lane.leg_name(scene, lang)}")')
    return bad


out = sweep_guests()
if out:
    for b in out:
        print(f"check-steps: {b}", file=sys.stderr)
    status = 1


# AND THE C FLOOR IS SWEPT LIKE EVERY OTHER LANGUAGE, on its own terms:
# it cannot be a row in the sweep above, which demands a mac leg for every
# scene whose guest file exists, because the floor is the explicit-tier
# demonstration and not a breadth guest. THE BINARY PATH IS THE LEG
# SIGNATURE: the three runners spell a C leg three ways.
def sweep_c_floor():
    RUNNERS = ("tools/linux/run-suites.sh",
               "tools/deploy-win.py", "tools/ios/run-sim.py",
               "tools/android/run-emulator.py")
    makefile = read_rel("guests/c/Makefile")
    m = re.search(r"^SCENES\s*:?=\s*(.+)$", makefile, re.M)
    if not m:
        print("check-steps: guests/c/Makefile has no SCENES variable",
              file=sys.stderr)
        return 1
    built = m.group(1).split()

    bad = []
    runs = {}   # scene -> the runners that execute its C binary
    # The stem of every `c` leg in the imported queue. A queue with no C
    # legs at all is a moved table, not a shrunk floor.
    mac_c = sorted({mac_lane.guest_stem(scene)
                    for _n, scene, lang in mac_lane.legs()
                    if lang == "c"})
    if not mac_c:
        bad.append("tools/lib/lanes/mac.py: the mac queue carries no "
                   "C legs at all — this census read nothing and "
                   "would agree with anything")
    for name in mac_c:
        if name not in built:
            bad.append(f"tools/lib/lanes/mac.py: runs c-guests/{name}, "
                       f"which guests/c/Makefile never builds (SCENES "
                       f'has no "{name}")')
            continue
        runs.setdefault(name, []).append("tools/lib/lanes/mac.py")
    for runner in RUNNERS:
        text = read_rel(runner)
        for name in re.findall(r"c-guests/([A-Za-z0-9_]+)", text):
            # A leg pointing at a binary the Makefile never builds runs
            # nothing: `make` succeeds, the file is absent, and the leg
            # dies at exec time.
            if name not in built:
                bad.append(f"{runner}: runs c-guests/{name}, which "
                           f"guests/c/Makefile never builds (SCENES "
                           f'has no "{name}")')
                continue
            runs.setdefault(name, []).append(runner)

    # 1. EVERY C GUEST THE FLOOR SHIPS IS RUN SOMEWHERE: a leg that
    #    falls out of a runner leaves a guest that compiles, ships and is
    #    executed by nobody.
    for scene in built:
        if scene not in runs:
            bad.append(f"guests/c/{scene}.c is built by "
                       f"guests/c/Makefile but no lane runs it (wanted "
                       f"a leg naming c-guests/{scene} in the mac lane "
                       f"module or one of: " + ", ".join(RUNNERS) + ")")

    # 2. A RUNNER THAT NAMES THE C SCENES IT BUILDS RUNS THEM: a build
    #    with no leg is a binary compiled for nothing. Runners that build
    #    the whole floor (linux) declare nothing here and are covered by
    #    clause 1.
    for scene in mac_lane.C_SCENES:
        if scene not in mac_c:
            bad.append(f'tools/lib/lanes/mac.py: builds the C '
                       f'"{scene}" guest (C_SCENES) but queues no leg '
                       f"for it — wire the leg, or stop building it")
    for runner in RUNNERS:
        text = read_rel(runner)
        for at in (mm.end() for mm in
                   re.finditer(r"make\s+-C\s+guests/c\b", text)):
            # Continuations joined: the SCENES= assignment and its make
            # are routinely split across two lines.
            line = ""
            for raw in text[at:].splitlines():
                line += raw
                if not raw.rstrip().endswith("\\"):
                    break
            named = re.search(r'SCENES=(?:"([^"]*)"|(\S+))', line)
            if not named:
                continue
            for scene in (named.group(1) or named.group(2)).split():
                if f"c-guests/{scene}" not in text:
                    bad.append(f'{runner}: builds the C "{scene}" '
                               f"guest (SCENES={scene}) but runs no "
                               f"leg for it — wire the leg, or stop "
                               f"building it")
    for b in bad:
        print(f"check-steps: {b}", file=sys.stderr)
    return 1 if bad else 0


if sweep_c_floor():
    status = 1


def save_missing_handles(text):
    lines = [line.strip() for line in text.splitlines()
             if line.strip() and not line.lstrip().startswith("#")
             and not line.startswith("expect_title ")]
    prefix = ['expect label#0 "no file"', 'click button#1',
              'expect label#0 "nothing open to save"', 'click button#3',
              'expect label#0 "nothing to reopen"']
    opened = ['expect label#0 "opened the first draft"', 'click button#3',
              'expect label#0 "nothing to reopen"', 'click button#1',
              'expect label#0 "saved second draft"']
    bad = []
    if lines[:len(prefix)] != prefix:
        bad.append("save.steps must exercise save/reopen before any handle exists")
    if "\n".join(opened) not in "\n".join(lines):
        bad.append("save.steps must exercise reopen with a source but no destination")
    drafts = [re.fullmatch(r'expect label#0 "(opened|saved) (.*)"', line)
              for line in lines]
    drafts = [m for m in drafts if m]
    first_open = next((m for m in drafts if m[1] == "opened"), None)
    first_save = next((m for m in drafts if m[1] == "saved"), None)
    if not first_open or not first_save or len(first_save[2]) >= len(first_open[2]):
        bad.append("save.steps' save-back must write FEWER bytes than the draft "
                   "it opened, or a write that never truncated still reads back "
                   "right (docs/traps.md, the Android provider that keeps the "
                   "old tail)")
    safe = [re.fullmatch(r'expect label#0 "safe saved (.*); nothing else in the folder"',
                         line) for line in lines]
    safe = [m[1] for m in safe if m]
    backs = [m[2] for m in drafts if m[1] == "saved"]
    if (len(safe) != 2 or len(backs) < 2 or len(safe[0]) <= len(backs[0])
            or len(safe[1]) >= len(backs[1])):
        bad.append("save.steps' two safe saves must write MORE bytes over the "
                   "source's save-back and then FEWER over the destination's, "
                   "each reporting nothing else in the folder, or a save that "
                   "kept the old tail or left its temporary file still reads "
                   "back right (docs/rich-document-plan.md §4.1)")
    return bad


save_script = read_rel("tools/scenes/save.steps")
for finding in save_missing_handles(save_script):
    print(f"check-steps: {finding}", file=sys.stderr)
    status = 1
for label, before, after in [
    ("save before open", 'click button#1\nexpect label#0 "nothing open to save"\n', ""),
    ("reopen before open",
     'expect label#0 "nothing open to save"\nclick button#3\n'
     'expect label#0 "nothing to reopen"\n',
     'expect label#0 "nothing open to save"\n'),
    ("reopen before destination",
     'expect label#0 "opened the first draft"\nclick button#3\n'
     'expect label#0 "nothing to reopen"\n',
     'expect label#0 "opened the first draft"\n'),
]:
    changed, count = sub_count(re.escape(before), after, save_script)
    findings = save_missing_handles(changed)
    print(f"check-steps: {label}: {count} substitution(s), {len(findings)} finding(s)")
    if count != 1 or len(findings) != 1:
        selftest_fail(f"{label}: missing-handle script cut did not refuse exactly once")
changed, count = sub_count(re.escape('expect label#0 "opened the first draft"'),
                           'expect label#0 "opened draft"', save_script)
findings = [f for f in save_missing_handles(changed) if "FEWER bytes" in f]
print(f"check-steps: save-back no shorter than the draft: {count} substitution(s), "
      f"{len(findings)} finding(s)")
if count != 1 or len(findings) != 1:
    selftest_fail("save-back no shorter than the draft: the length clause did not refuse")
for label, before, after in [
    ("safe save no longer than the save-back",
     "safe saved the fourth draft, the longest of them;", "safe saved fourth;"),
    ("safe save as no shorter than the save as", "safe saved fifth;",
     "safe saved the fifth and longest draft;"),
    ("a safe save that left a stray", "safe saved fifth; nothing else in the folder",
     "safe saved fifth; also .final.kaya-save-1"),
]:
    changed, count = sub_count(re.escape(before), after, save_script)
    findings = [f for f in save_missing_handles(changed) if "two safe saves" in f]
    print(f"check-steps: {label}: {count} substitution(s), {len(findings)} finding(s)")
    if count < 1 or len(findings) != 1:
        selftest_fail(f"{label}: the safe-save clause did not refuse")


def java_dialog_coverage(rosters):
    return [f"{lane}: missing Java {scene} dialog leg"
            for lane, scenes in rosters.items()
            for scene in ("confirm", "filedialog", "save", "clipboard")
            if scene not in scenes]


java_dialog_rosters = {
    "mac": [scene for _, scene, lang in mac_lane.legs() if lang == "java"],
    "linux": re.findall(r'^\s*run "\$proto" ([\w]+)-java\s',
                        read_rel("tools/linux/run-suites.sh"), re.M),
    "windows": [name.removesuffix("_java") for name in win_lane.legs()
                if name.endswith("_java")],
    "android": [name.removesuffix("-jvm") for name in android_lane.legs()
                if name.endswith("-jvm")],
}
for finding in java_dialog_coverage(java_dialog_rosters):
    print(f"check-steps: {finding}", file=sys.stderr)
    status = 1
for lane, scenes in java_dialog_rosters.items():
    for scene in ("confirm", "filedialog", "save", "clipboard"):
        changed = dict(java_dialog_rosters)
        changed[lane] = [value for value in scenes if value != scene]
        count = len(scenes) - len(changed[lane])
        findings = java_dialog_coverage(changed)
        print(f"check-steps: Java dialog {lane}/{scene}: {count} deletion(s), "
              f"{len(findings)} finding(s)")
        if count != 1 or findings != [f"{lane}: missing Java {scene} dialog leg"]:
            selftest_fail(f"Java dialog coverage {lane}/{scene} did not refuse its cut")


# EVERY WINDOWS LEG NEEDS ITS LAUNCHER: the .cmd files deploy-win
# schedules are DERIVED by tools/lib/win_launchers.py, and a leg with none
# does not fail — schtasks starts nothing and the runner waits out its full
# 300s timeout. NO LEG RUNS TWICE: a name submitted twice runs
# the scene twice against one output file, the second verdict silently
# replacing the first.
def duplicate_legs(legs, path):
    counts = {}
    for n in legs:
        counts[n] = counts.get(n, 0) + 1
    return [f'{path}: leg "{n}" is submitted {c} times'
            for n, c in counts.items() if c > 1]


# Both directions.
if not duplicate_legs(["nav_rust", "nav_rust"], "-"):
    selftest_fail("duplicate leg passed")
if duplicate_legs(["nav_rust", "nav_python"], "-"):
    selftest_fail("distinct legs rejected")

out = duplicate_legs(win_lane.legs(), "tools/lib/lanes/win.py")
if out:
    print("check-steps: the win lane module submits the same leg more "
          "than once — the second run overwrites the first's output "
          "file and buys nothing:", file=sys.stderr)
    print("\n".join(out), file=sys.stderr)
    status = 1


def verb_trace_line(leg):
    """The line every windows launcher carries (since 2026-09-07): the
    Rust verb trace is dumped on a failed verdict to the file this names,
    and the flight recorder pulls it into the leg's bundle. A launcher
    without it fails with an HRESULT and no trace, which is how the
    windows portfolio fault spent a matrix saying nothing."""
    return f"set KAYA_VERB_TRACE=C:\\kaya\\flightrec\\{leg}-vtrace.txt"


# Launchers that run no kaya guest carry no ring to dump: each names its
# reason, and is held to still lacking a KAYA_SELFTEST line, since a
# launcher that grew a guest would need the trace like every other.
VERB_TRACE_EXEMPT = {
    "dndforeign_rust": "runs dnd-witness.ps1 (a foreign drag onto kaya), no guest",
    "dndwitness_rust": "runs dnd-witness.ps1 (kaya's drag out), no guest",
}


# THE PACKAGED LEGS' LAUNCHER PAIR (docs/packaging-plan.md P3). A packaged
# leg does not run an exe out of C:\kaya: the outer .cmd hands the leg to
# tools/guest/pkg-run.ps1, which gives the process package identity, and the
# INNER .cmd is what sets the harness environment and runs the package's own
# exe — because the caller's environment does NOT cross
# Invoke-CommandInDesktopPackage (measured 2026-09-08). Two things no leg can
# fail on its own: a `set KAYA_SELFTEST=` in the OUTER would be inert and the
# leg would run the default scene, and an inner that left KAYA_ASSET_DIR alone
# would read the deploy's asset root instead of the package's own, so the
# package could ship no assets at all and the leg would still pass.
def packaged_problems(leg, outer, inner):
    scene = win_lane.PACKAGED_LEGS[leg]
    inner_name = win_lane.packaged_inner(leg)
    outer = outer.replace("\r\n", "\n")
    bad = []
    # The package carries the exe, so no launcher names one out of C:\kaya and
    # check-staging's `<name>.exe` census cannot see it: the scene has to be a
    # scene the deploy BUILDS, or the package would ship nothing to run.
    if scene not in set(win_lane.SCENES) | set(win_lane.DEPTH_SCENES):
        bad.append(
            f"tools/lib/lanes/win.py: PACKAGED_LEGS maps {leg} to {scene!r}, "
            f"which is in neither SCENES nor DEPTH_SCENES — the deploy never "
            f"builds that exe, so the package would carry nothing to run")
    for want, why in (
        ("pkg-run.ps1",
         "does not go through tools/guest/pkg-run.ps1, so nothing gives the "
         "process package identity"),
        (f"-AppId {scene}",
         f"names no -AppId {scene} — Invoke-CommandInDesktopPackage needs the "
         f"manifest's <Application Id>"),
        (f"-Inner {inner_name}",
         f"names no -Inner {inner_name}, so no launcher runs inside the "
         f"package"),
        (f"out_{leg}-invoke.txt",
         "keeps no invoke log — a pkg-run.ps1 that fails starts nothing and "
         "the runner then waits out its whole deadline in silence (measured "
         "2026-09-08: 298s and not one sentence)"),
        (f"echo EXIT=1 >> C:\\kaya\\out_{leg}.txt",
         "writes no EXIT= when the invoke fails, so the leg dies of the "
         "runner's timeout instead of naming its cause"),
    ):
        if want not in outer:
            bad.append(f"tools/guest/{win_lane.launcher(leg)}: {why}")
    if "set KAYA_SELFTEST=" in outer:
        bad.append(
            f"tools/guest/{win_lane.launcher(leg)}: sets KAYA_SELFTEST, which "
            f"never reaches the packaged process — the caller's environment "
            f"does not cross Invoke-CommandInDesktopPackage, so the leg would "
            f"run the default scene while this line said otherwise")
    if inner is None:
        bad.append(
            f"tools/guest/{inner_name}: does not exist — the packaged leg "
            f"would start nothing and wait out its whole deadline")
        return bad
    inner = inner.replace("\r\n", "\n")
    for want, why in (
        (verb_trace_line(leg),
         "lacks the verb-trace line — a failed verdict inside the package "
         "dumps no trace for the flight recorder to pull"),
        (f"set KAYA_SELFTEST={scene}\n",
         f"does not set KAYA_SELFTEST={scene}; the environment reaches the "
         f"packaged process from HERE and nowhere else"),
        ("set KAYA_ASSET_DIR=\n",
         "does not CLEAR KAYA_ASSET_DIR — the deploy sets it machine-wide "
         "with setx and a packaged process inherits it, so the leg would read "
         "the deploy's asset root and the package could ship none at all"),
        (f'"%~1\\{scene}.exe"',
         f"does not run %~1\\{scene}.exe — the package's own copy, under the "
         f"install location pkg-run.ps1 passes as %1"),
        (f"out_{leg}.txt",
         f"writes no C:\\kaya\\out_{leg}.txt, which is the file the runner "
         f"waits on"),
    ):
        if want not in inner:
            bad.append(f"tools/guest/{inner_name}: {why}")
    return bad


def launcher_problems(leg, text, inner=None):
    if leg in win_lane.PACKAGED_LEGS:
        return packaged_problems(leg, text, inner)
    if leg in VERB_TRACE_EXEMPT:
        if "set KAYA_SELFTEST=" in text:
            return [f"tools/guest/{win_lane.launcher(leg)}: exempt from the "
                    f"verb-trace line ({VERB_TRACE_EXEMPT[leg]}) yet runs a "
                    f"kaya guest — the exemption is stale"]
        return []
    if verb_trace_line(leg) not in text:
        return [f"tools/guest/{win_lane.launcher(leg)}: lacks "
                f"`{verb_trace_line(leg)}` — a failed verdict there dumps "
                f"no verb trace for the flight recorder to pull"]
    return []


def launchers():
    failed = 0
    for leg in win_lane.legs():
        # The module roster covers the milestone2 bare legs too
        # (run_rust.cmd and kin), which a <scene>_<lang> pattern cannot.
        try:
            text = win_launchers.text(win_lane, win_lane.launcher(leg))
        except (KeyError, ValueError) as e:
            print(f'check-steps: the win lane wires leg "{leg}" but '
                  f"tools/lib/win_launchers.py derives no launcher for it "
                  f"({e}) — that leg would wait out its whole timeout "
                  f"in silence", file=sys.stderr)
            failed = 1
            continue
        inner = None
        if leg in win_lane.PACKAGED_LEGS:
            inner = win_launchers.text(win_lane, win_lane.packaged_inner(leg))
        for problem in launcher_problems(leg, text, inner):
            print(f"check-steps: {problem}", file=sys.stderr)
            failed = 1
    return failed


# Watched: a launcher whose verb-trace line is cut must be named.
_launcher_text = win_launchers.text(win_lane, win_lane.launcher("todos_rust"))
_cut, _n = sub_count(re.escape(verb_trace_line("todos_rust")) + r"\r?\n", "",
                     _launcher_text)
print(f"check-steps: self-test the todos_rust launcher's verb-trace line cut, "
      f"{_n} substitution(s)")
if _n != 1:
    selftest_fail("the verb-trace negative perturbed nothing")
if not launcher_problems("todos_rust", _cut):
    selftest_fail("a launcher without its verb-trace line passed")
if launcher_problems("todos_rust", _launcher_text):
    selftest_fail("the real todos_rust launcher was refused")

# A GUEST PAYLOAD IS READ AS ANSI, SO A NON-ASCII BYTE OUTSIDE A COMMENT IS A
# PARSE ERROR WAITING (measured 2026-09-08, docs/traps.md). PowerShell 5.1 and
# cmd.exe read a BOM-less file in the machine's ANSI code page, which on this
# guest is Windows-1252: an em dash's three UTF-8 bytes become three
# characters and the last of them, 0x94, is a RIGHT DOUBLE QUOTATION MARK. In
# a comment that is inert, which is why forty checked-in payloads carry one
# happily; inside a STRING it CLOSES the string, and the rest of the file
# parses as something else — tools/guest/pkg-run.ps1 died that way with the
# error reported twelve lines below the em dash, and the leg it broke waited
# out its whole 298s deadline saying nothing.
def ansi_payload_problems(name, text):
    comment = {"ps1": "#", "cmd": ("rem", "::")}["ps1" if name.endswith(".ps1")
                                                  else "cmd"]
    bad = []
    for number, line in enumerate(text.splitlines(), 1):
        stripped = line.lstrip()
        lowered = stripped.lower()
        if isinstance(comment, tuple):
            if lowered.startswith("::") or lowered.startswith("rem "):
                continue
        elif stripped.startswith(comment):
            continue
        stray = [ch for ch in line if ord(ch) > 127]
        if stray:
            bad.append(
                f"tools/guest/{name}:{number}: {stray[0]!r} outside a comment "
                f"— the guest reads this file in its ANSI code page, where an "
                f"em dash ends in 0x94, a closing double quote, and the "
                f"parse of everything after it is somebody else's problem")
    return bad


_ansi_ok = "Write-Output 'fine'\n# an em dash — in a comment is inert\n"
_ansi_bad = "Write-Output 'an em dash — in a string is not'\n"
if ansi_payload_problems("probe.ps1", _ansi_ok):
    selftest_fail("an em dash in a comment was refused")
if not ansi_payload_problems("probe.ps1", _ansi_bad):
    selftest_fail("an em dash in a string passed")
if ansi_payload_problems("probe.cmd", "rem an em dash — in a rem is inert\n"):
    selftest_fail("an em dash in a rem was refused")
if not ansi_payload_problems("probe.cmd", "echo an em dash — is not\n"):
    selftest_fail("an em dash in an echo passed")
# And the shipped defect itself: pkg-run.ps1's own sentence before the fix.
_shipped = (ROOT / "tools/guest/pkg-run.ps1").read_text(encoding="utf-8")
_broken, _n = sub_count(r"is missing - the package was never staged",
                        "is missing \u2014 the package was never staged",
                        _shipped)
print(f"check-steps: self-test the ANSI payload rule against pkg-run.ps1's "
      f"own shipped defect, {_n} substitution(s)")
if _n != 1:
    selftest_fail("the ANSI payload negative perturbed nothing")
if not ansi_payload_problems("pkg-run.ps1", _broken):
    selftest_fail("the em dash that broke pkg-run.ps1's parse passed")

_ansi = []
for _p in sorted((ROOT / "tools/guest").glob("*.ps1")) + sorted(
        (ROOT / "tools/guest").glob("*.cmd")):
    _ansi += ansi_payload_problems(
        _p.name, _p.read_text(encoding="utf-8", errors="replace"))
for _name in win_launchers.names(win_lane):
    _ansi += ansi_payload_problems(_name, win_launchers.text(win_lane, _name))
print(f"check-steps: {len(list((ROOT / 'tools/guest').glob('*.ps1')))} guest "
      f".ps1 and {len(list((ROOT / 'tools/guest').glob('*.cmd')))} .cmd read "
      f"for non-ASCII outside a comment")
if _ansi:
    status = 1
    print("\n".join(f"check-steps: {problem}" for problem in _ansi),
          file=sys.stderr)


# THE PACKAGED APP'S RUNTIME COMES FROM ITS PACKAGE GRAPH, and the version it
# asks for is spelled twice. A packaged process cannot use the bootstrapper —
# MddBootstrapInitialize2 answers 0x80070032, ERROR_NOT_SUPPORTED — so
# crates/kaya/src/winui/mod.rs's WASDK_MAJOR_MINOR governs the UNPACKAGED half
# and the manifest's <PackageDependency MinVersion> the packaged one. Bump one
# and every packaged leg dies at its first line with no runtime.
def runtime_version_drift(backend, arm):
    packed = re.search(r"WASDK_MAJOR_MINOR: u32 = 0x([0-9A-Fa-f_]+)", backend)
    declared = re.search(r'RUNTIME_MIN_VERSION = "(\d+)\.(\d+)\.', arm)
    if not packed:
        return ["crates/kaya/src/winui/mod.rs declares no WASDK_MAJOR_MINOR — "
                "the constant this clause pins moved"]
    if not declared:
        return ["tools/lib/packaging/windows.py declares no "
                "RUNTIME_MIN_VERSION — the manifest's framework dependency "
                "moved"]
    value = int(packed.group(1).replace("_", ""), 16)
    want = (value >> 16, value & 0xFFFF)
    got = (int(declared.group(1)), int(declared.group(2)))
    if want != got:
        return [f"the bootstrapper asks for Windows App SDK "
                f"{want[0]}.{want[1]} (WASDK_MAJOR_MINOR) and the package "
                f"manifest declares a dependency on {got[0]}.{got[1]} "
                f"(RUNTIME_MIN_VERSION) — the unpackaged and packaged halves "
                f"of one app would load different runtimes"]
    return []


_backend = (ROOT / "crates/kaya/src/winui/mod.rs").read_text(encoding="utf-8")
_arm = (ROOT / "tools/lib/packaging/windows.py").read_text(encoding="utf-8")
if runtime_version_drift(_backend, _arm):
    selftest_fail("the real WASDK version pair was refused")
_drifted, _n = sub_count(r'RUNTIME_MIN_VERSION = "2\.2\.',
                         'RUNTIME_MIN_VERSION = "2.9.', _arm)
print(f"check-steps: self-test the packaged runtime version drifted, "
      f"{_n} substitution(s)")
if _n != 1:
    selftest_fail("the runtime-version negative perturbed nothing")
if not runtime_version_drift(_backend, _drifted):
    selftest_fail("a drifted packaged runtime version passed")
if not runtime_version_drift("", _arm):
    selftest_fail("a backend with no WASDK_MAJOR_MINOR passed")
for problem in runtime_version_drift(_backend, _arm):
    status = 1
    print(f"check-steps: {problem}", file=sys.stderr)


# A POINTER LEG IS NEVER POOLED (tools/lib/lanes/win.py's POINTER_VERBS). The
# tile a pooled leg draws is a POSITION: slots 4 and 5 sit at y=786 on the
# VM's 800-tall screen, and a `drag` from a window there aims below the
# desktop. The roster read is the LANE MODULE's own, so the gate and the
# runner cannot disagree, and the negative is the shipped defect itself — the
# packaged tasks leg folded back into the pool it failed in.
def load_win_lane_from(text):
    import importlib.util
    scratch = tempfile.mkdtemp()
    path = pathlib.Path(scratch) / "win.py"
    path.write_text(text, encoding="utf-8")
    spec = importlib.util.spec_from_file_location("kaya_win_pointer", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    shutil.rmtree(scratch, ignore_errors=True)
    return module


_lane_text = (ROOT / "tools/lib/lanes/win.py").read_text(encoding="utf-8")
_scenes_dir = ROOT / "tools/scenes"
if not win_lane.pointer_scenes(_scenes_dir):
    selftest_fail("no scene uses a pointer verb — the census reads nothing "
                  "and would agree with anything")
_pooled = win_lane.pooled_pointer_legs(_scenes_dir)
if _pooled:
    status = 1
    for _leg, _verb in sorted(_pooled.items()):
        print(f"check-steps: the win lane pools leg {_leg}, whose scene runs "
              f"`{_verb}` — a verb that aims at SCREEN COORDINATES. Tile "
              f"slots 4 and 5 leave this VM's screen, so the pool can place "
              f"that window where the drag's source does not exist. Give it "
              f"a block of its own.", file=sys.stderr)
_folded, _n1 = sub_count(r'    \[\n     "taskspkg_rust",\n    \],\n', "",
                         _lane_text)
_folded, _n2 = sub_count(r'(\n     "notifypkg_rust",\n)',
                         '\\1     "taskspkg_rust",\n', _folded)
print(f"check-steps: self-test the packaged tasks leg folded back into the "
      f"pool, {_n1} removal(s), {_n2} insertion(s)")
if _n1 != 1 or _n2 != 1:
    selftest_fail("the pooled-pointer negative perturbed nothing")
_doctored = load_win_lane_from(_folded)
if not _doctored.pooled_pointer_legs(_scenes_dir):
    selftest_fail("a pooled drag leg passed")
print(f"check-steps: {len(win_lane.pointer_scenes(_scenes_dir))} pointer "
      f"scene(s), no leg of one pooled")


# THE PACKAGE INVOKER'S ONE LOAD-BEARING FLAG. Without -PreventBreakaway the
# process Invoke-CommandInDesktopPackage launches has NO package identity at
# all — measured 2026-09-08 on the VM, `Package.Current` throws 0x80073D54 and
# GetCurrentApplicationUserModelId answers APPMODEL_ERROR_NO_APPLICATION — so
# every packaged leg would run as an ordinary exe out of the install directory
# and PASS while proving nothing about packaging.
def packaged_invoker(text):
    # THE CALL, NOT THE PROSE: this file's own header explains why the flag is
    # there, and a comment saying so is not the flag (check-appearance's
    # lesson).
    text = "\n".join("" if line.lstrip().startswith("#") else line
                     for line in text.splitlines())
    bad = []
    for want, why in (
        ("Invoke-CommandInDesktopPackage",
         "no longer invokes anything in the package"),
        ("-PreventBreakaway",
         "does not pass -PreventBreakaway, so the launched process has no "
         "package identity and every packaged leg would pass while running "
         "as an ordinary exe"),
    ):
        if want not in text:
            bad.append(f"tools/guest/pkg-run.ps1: {why}")
    if re.search(r"\.InstallLocation\b", text):
        bad.append("tools/guest/pkg-run.ps1: reads .InstallLocation, which asks "
                   "the search indexer and blocked 510 s with Windows Search down "
                   "(docs/traps.md, the packaged leg launched eight minutes "
                   "late); read Package.InstalledPath")
    return bad


_invoker = (ROOT / "tools/guest/pkg-run.ps1").read_text(encoding="utf-8")
_invoker_bad = packaged_invoker(_invoker)
if _invoker_bad:
    selftest_fail("the real pkg-run.ps1 was refused: " + "; ".join(_invoker_bad))
_invoker_code = "\n".join("" if line.lstrip().startswith("#") else line
                          for line in _invoker.splitlines())
_cut, _n = sub_count(r"-PreventBreakaway", "", _invoker_code)
print(f"check-steps: self-test pkg-run.ps1's -PreventBreakaway cut, "
      f"{_n} substitution(s)")
if _n != 1:
    selftest_fail("the -PreventBreakaway negative perturbed nothing")
if not packaged_invoker(_cut):
    selftest_fail("a pkg-run.ps1 without -PreventBreakaway passed")
_slow, _n = sub_count(r"\$root, \$Slot", "$pkg.InstallLocation, $Slot", _invoker_code)
print(f"check-steps: self-test pkg-run.ps1's indexer-bound InstallLocation, "
      f"{_n} substitution(s)")
if _n != 1:
    selftest_fail("the InstallLocation negative perturbed nothing")
if not packaged_invoker(_slow):
    selftest_fail("a pkg-run.ps1 reading .InstallLocation passed")
if packaged_invoker(_invoker):
    status = 1
    print("check-steps: tools/guest/pkg-run.ps1 strays from the shape a "
          "packaged leg needs", file=sys.stderr)

# Watched: every clause of the packaged pair, each perturbed on a COPY of the
# real files with the substitution count printed.
_pkg_leg = "notifypkg_rust"
_pkg_outer = win_launchers.text(win_lane, win_lane.launcher(_pkg_leg))
_pkg_inner = win_launchers.text(win_lane, win_lane.packaged_inner(_pkg_leg))
if launcher_problems(_pkg_leg, _pkg_outer, _pkg_inner):
    selftest_fail("the real packaged launcher pair was refused")
if not launcher_problems(_pkg_leg, _pkg_outer, None):
    selftest_fail("a packaged leg with no inner launcher passed")
for _what, _pattern, _repl, _half in (
    ("the inner's KAYA_ASSET_DIR clear", r"set KAYA_ASSET_DIR=\r?\n", "", "inner"),
    ("the inner's verb-trace line",
     re.escape(verb_trace_line(_pkg_leg)) + r"\r?\n", "", "inner"),
    ("the inner's KAYA_SELFTEST", r"set KAYA_SELFTEST=notify",
     "set KAYA_SELFTEST=todos", "inner"),
    ("the inner's own exe", r"%~1\\notify\.exe", "%~1\\todos.exe", "inner"),
    ("the outer's invoker", r"pkg-run\.ps1", "pkg-walk.ps1", "outer"),
    ("a KAYA_SELFTEST added to the outer", r"cd /d C:\\kaya\r?\n",
     "cd /d C:\\\\kaya\nset KAYA_SELFTEST=notify\n", "outer"),
):
    _base = _pkg_inner if _half == "inner" else _pkg_outer
    _doctored, _n = sub_count(_pattern, _repl, _base)
    print(f"check-steps: self-test {_what}, {_n} substitution(s)")
    if _n != 1:
        selftest_fail(f"the packaged negative for {_what} perturbed nothing")
    _outer = _pkg_outer if _half == "inner" else _doctored
    _inner = _doctored if _half == "inner" else _pkg_inner
    if not launcher_problems(_pkg_leg, _outer, _inner):
        selftest_fail(f"a packaged pair with {_what} broken passed")

if launchers():
    status = 1

# --- THE SECOND ACT'S WINDOWS DOOR (docs/tasks-s9-plan.md R6/R6a) ---------
#
# A scene with a `relaunch` line runs its second half in a process the OS
# starts. Windows has no programmatic tap, so the runner opens the door COM
# opens: CoCreateInstance of the app's toast activator class id, one step
# past the tap. FOUR THINGS NO LEG CAN FAIL:
#
#   ONE DERIVATION FOR THE CLASS ID. tools/lib/packaging/windows.py writes it
#   into the manifest and crates/kaya/src/winui/mod.rs registers it under
#   HKCU. Disagreeing, the toast is filed under one id and the door opened on
#   another, and the only symptom is an act two that never runs — a timeout,
#   not a sentence.
#
#   A RELAUNCH LEG RUNS ALONE. Every kaya process registers the class object
#   at launch, so a pooled neighbour would answer the door instead of the
#   fresh process COM was asked for. That is a FLAKE, which is what no lane
#   can see.
#
#   THE DOOR ASKS FOR AN OUT-OF-PROCESS SERVER. CLSCTX_LOCAL_SERVER (4) is
#   what makes COM START the exe; any other context answers out of the
#   caller's own process and would prove nothing while passing.
#
#   THE RUNNER JOINS BOTH VERDICTS. Act one's `ACT 1 OK` alone is a leg that
#   proved half the scene, and it exits 0.
def relaunch_lane_problems(lane_mod):
    bad = []
    if not lane_mod.RELAUNCH_DOOR:
        bad.append("tools/lib/lanes/win.py: RELAUNCH_DOOR names no scene — "
                   "the census reads nothing and agrees with everything")
    wired = lane_mod.wired_scenes()
    for scene, door in sorted(lane_mod.RELAUNCH_DOOR.items()):
        if scene not in wired:
            bad.append(
                f"tools/lib/lanes/win.py: RELAUNCH_DOOR names {scene!r}, "
                f"which no leg of this lane runs — a door for a scene "
                f"nobody drives is never opened")
            continue
        if not door.strip():
            bad.append(f"tools/lib/lanes/win.py: {scene!r}'s door has no name")
        for leg in lane_mod.legs():
            if lane_mod.scene_lang(leg)[0] == scene and not lane_mod.alone(leg) \
                    and door not in lane_mod.POOLED_DOORS:
                bad.append(
                    f"tools/lib/lanes/win.py: {leg} runs a scene with a "
                    f"relaunch door and is POOLED — the door reaches "
                    f"whichever kaya process holds the class object, and "
                    f"every one of them registers it at launch, so a pooled "
                    f"neighbour answers instead. Give it a block of its own.")
    return bad


def relaunch_door_script_problems(text):
    """tools/guest/relaunch-com.ps1's load-bearing lines, read as CALLS with
    the comments stripped — this file's own header explains each of them and
    a comment is not the call (check-appearance's lesson)."""
    code = "\n".join("" if line.lstrip().startswith("#") else line
                     for line in text.splitlines())
    bad = []
    for want, why in (
        ("53E31837-6600-4A81-9395-75CFFE746F94",
         "names no INotificationActivationCallback IID, so it asks COM for "
         "some other interface"),
        ("CoCreateInstance",
         "does not CoCreateInstance, so nothing starts the exe"),
        ("ref iid, out p",
         "does not pass the interface out — the C# declaration drifted"),
        (", 4, ref iid",
         "does not ask for CLSCTX_LOCAL_SERVER (4): any other context "
         "answers inside this process and the leg would pass without the "
         "OS ever starting the app"),
        ("act2.verdict",
         "polls no act2.verdict, so it cannot see act two's answer"),
        ("no act-two verdict after",
         "has no deadline sentence — a door that opened onto nothing would "
         "end in silence"),
        ("ACT2: ",
         "prints no ACT2: line, which is the only thing the runner reads "
         "the second act's verdict out of"),
    ):
        if want not in code:
            bad.append(f"tools/guest/{win_lane.RELAUNCH_DOOR_SCRIPT}: {why}")
    return bad


def relaunch_runner_problems(text):
    bad = []
    for want, why in (
        ("relaunch-com.cmd",
         "never schedules tools/guest/relaunch-com.cmd, so no door is opened"),
        ("KAYA_SELFTEST: ACT 1 OK",
         "does not require act one's own verdict, so a scene that failed "
         "before its `relaunch` line would be judged on act two alone"),
        ("activator_clsid_braced",
         "does not derive the class id through "
         "tools/lib/packaging/windows.py — a second derivation is how the "
         "toast and the door come to name two different classes"),
        ('startswith("KAYA_SELFTEST: OK")',
         "does not read act two's verdict, so the leg's second half decides "
         "nothing"),
    ):
        if want not in text:
            bad.append(f"tools/deploy-win.py: {why}")
    return bad


def relaunch_clsid_problems(rust, manifest_text, decl, entry_points):
    """ONE DERIVATION, three readers: python's uuid5 here, the Rust file's
    frozen table, and the manifest the generator writes."""
    bad = []
    unpackaged = win_package.activator_clsid_braced(decl.id)
    if unpackaged not in rust:
        bad.append(
            f"crates/kaya/src/winui/mod.rs: its frozen table does not carry "
            f"{unpackaged}, which is uuid5(DNS, {decl.id!r}) — the class the "
            f"library registers under HKCU and the class the door opens must "
            f"be one id")
    for entry in entry_points:
        braced = win_package.activator_clsid_braced(decl.id, entry)
        if braced not in rust:
            bad.append(
                f"crates/kaya/src/winui/mod.rs: its frozen table does not "
                f"carry {braced}, which is uuid5(DNS, "
                f"'{decl.id}!{entry}') — the packaged {entry} entry point's "
                f"activator")
        bare = braced.strip("{}")
        for attr in (f'ToastActivatorCLSID="{bare}"', f'com:Class Id="{bare}"'):
            if attr not in manifest_text:
                bad.append(
                    f"tools/lib/packaging/windows.py: the manifest for "
                    f"{entry} carries no {attr} — a packaged app whose "
                    f"manifest declares neither extension has no closed-app "
                    f"door at all, and every toast it posts still works")
    return bad


_decl = app_identity.load(ROOT)
_entry_points = sorted({win_package.application_id(f"{s}.exe")
                        for s in set(win_lane.PACKAGED_LEGS.values())})
_manifest = win_package.manifest(
    _decl, [f"{s}.exe" for s in sorted(set(win_lane.PACKAGED_LEGS.values()))])
_door_text = (ROOT / "tools/guest" / win_lane.RELAUNCH_DOOR_SCRIPT).read_text(
    encoding="utf-8")
_runner_text = (ROOT / "tools/deploy-win.py").read_text(encoding="utf-8")
_winui_text = (ROOT / "crates/kaya/src/winui/mod.rs").read_text(encoding="utf-8")

# Watched: each clause perturbed on a COPY, the substitution count printed,
# and the real files refused by none of them.
for _what, _fn, _base, _pattern, _repl in (
    ("the door's CLSCTX_LOCAL_SERVER", relaunch_door_script_problems,
     _door_text, r", 4, ref iid", ", 1, ref iid"),
    ("the door's deadline sentence", relaunch_door_script_problems,
     _door_text, r"no act-two verdict after", "waited"),
    ("the door's ACT2 line", relaunch_door_script_problems,
     _door_text, r'"ACT2: \$line"', '"$line"'),
    ("the runner's door", relaunch_runner_problems, _runner_text,
     r"relaunch-com\.cmd", "relaunch-com-x.cmd"),
    ("the runner's act-one requirement", relaunch_runner_problems,
     _runner_text, r"KAYA_SELFTEST: ACT 1 OK", "KAYA_SELFTEST: ACT ONE OK"),
    ("the runner's act-two read", relaunch_runner_problems, _runner_text,
     r'startswith\("KAYA_SELFTEST: OK"\)', 'startswith("KAYA")'),
):
    if _fn(_base):
        selftest_fail(f"the real file was refused before {_what} was cut")
    _doctored, _n = sub_count(_pattern, _repl, _base)
    print(f"check-steps: self-test {_what} cut, {_n} substitution(s)")
    if _n != 1:
        selftest_fail(f"the relaunch negative for {_what} perturbed nothing")
    if not _fn(_doctored):
        selftest_fail(f"a file with {_what} cut passed")

# The class id, watched drifting in each of its three readers.
if relaunch_clsid_problems(_winui_text, _manifest, _decl, _entry_points):
    selftest_fail("the real derivations were refused")
_bad_rust, _n = sub_count(
    re.escape(win_package.activator_clsid_braced(_decl.id)),
    "{00000000-0000-5000-8000-000000000000}", _winui_text)
print(f"check-steps: self-test the Rust frozen unpackaged class id drifted, "
      f"{_n} substitution(s)")
if _n < 1:
    selftest_fail("the Rust class-id negative perturbed nothing")
if not relaunch_clsid_problems(_bad_rust, _manifest, _decl, _entry_points):
    selftest_fail("a Rust file naming another class id passed")
_bad_manifest, _n = sub_count(r"ToastActivatorCLSID", "ToastActivatorCLSSID",
                              _manifest)
print(f"check-steps: self-test the manifest's toast extension renamed, "
      f"{_n} substitution(s)")
if _n != len(_entry_points):
    selftest_fail("the manifest negative perturbed nothing")
if not relaunch_clsid_problems(_winui_text, _bad_manifest, _decl,
                               _entry_points):
    selftest_fail("a manifest with no toast activation extension passed")

# The lane table: a door for a scene nobody runs, and a relaunch leg pooled.
if relaunch_lane_problems(win_lane):
    selftest_fail("the real win lane module was refused")
_bad_lane, _n = sub_count(r'RELAUNCH_DOOR = \{"tasks": ',
                          'RELAUNCH_DOOR = {"nosuchscene": ', _lane_text)
print(f"check-steps: self-test a door for a scene no leg runs, "
      f"{_n} substitution(s)")
if _n != 1:
    selftest_fail("the unwired-door negative perturbed nothing")
if not relaunch_lane_problems(load_win_lane_from(_bad_lane)):
    selftest_fail("a door for a scene no leg runs passed")
_pooled_lane, _n1 = sub_count(r'    \[\n     "tasks_rust",\n    \],\n', "",
                              _lane_text)
_pooled_lane, _n2 = sub_count(r'(\n     "canvas_rust",\n)',
                              '\\1     "tasks_rust",\n', _pooled_lane)
print(f"check-steps: self-test a pooled relaunch leg, "
      f"{_n1}+{_n2} substitution(s)")
if _n1 != 1 or _n2 != 1:
    selftest_fail("the pooled-relaunch negative perturbed nothing")
if not relaunch_lane_problems(load_win_lane_from(_pooled_lane)):
    selftest_fail("a pooled relaunch leg passed")

for _problem in (relaunch_lane_problems(win_lane)
                 + relaunch_door_script_problems(_door_text)
                 + relaunch_runner_problems(_runner_text)
                 + relaunch_clsid_problems(_winui_text, _manifest, _decl,
                                           _entry_points)):
    print(f"check-steps: {_problem}", file=sys.stderr)
    status = 1
print(f"check-steps: {len(win_lane.RELAUNCH_DOOR)} windows relaunch door(s), "
      f"class ids derived once for {len(_entry_points) + 1} identities")


# EVERY JS LAUNCHER HAS ONE SHAPE: CRLF (cmd.exe reads a lone LF as part
# of the command), the pinned node on PATH, KAYA_LIB naming the shipped
# dll, KAYA_SELFTEST naming the scene (1 for the bare milestone2 leg),
# and the flat guest run into the leg's own out file (tools/lib/win_launchers.py).
def js_launchers(files, node_version):
    bad = []
    if not files:
        bad.append("tools/guest: no JS launcher read — the census "
                   "compared nothing")
    for name, raw in files:
        leg = name[len("run_"):-len(".cmd")]
        scene, _lang = win_lane.scene_lang(leg)
        if b"\r\n" not in raw or b"\n" in raw.replace(b"\r\n", b""):
            bad.append(f"tools/guest/{name}: not CRLF throughout — "
                       f"cmd.exe reads a lone LF as part of the command")
        text = raw.decode("ascii", "replace")
        guest = "milestone2" if leg == "js" else win_lane.guest_stem(scene)
        selftest = "1" if leg == "js" else scene
        for want in (
                "set KAYA_LIB=C:\\kaya\\kaya.dll",
                f"node-v{node_version}-win-arm64",
                f"set KAYA_SELFTEST={selftest}",
                f"node C:\\kaya\\{guest}.ts > C:\\kaya\\out_{leg}.txt 2>&1",
                f"echo EXIT=%ERRORLEVEL% >> C:\\kaya\\out_{leg}.txt"):
            if want not in text:
                bad.append(f"tools/guest/{name}: lacks `{want}`")
    return bad


# NO `if exist X rmdir X & mkdir Y` IN ONE cmd STRING: cmd runs
# everything after the `&` INSIDE the if, so a directory that never
# existed is never created (measured 2026-09-01, the JS binding's
# staging). Statements are read whole (a python string continues across
# lines), so a shape split over two source lines is still one command.
STRING_PIECE = re.compile(r"'([^']*)'|\"([^\"]*)\"")
SSH_STATEMENT = re.compile(
    r"(?:must_ssh|run_ssh|self\._ssh|self\._ssh_out)\((?:[^()]|\([^()]*\))*\)")


def cmd_precedence(text, rel="tools/deploy-win.py"):
    bad = []
    for m in SSH_STATEMENT.finditer(text):
        pieces = [a or b for a, b in STRING_PIECE.findall(m.group(0))]
        stmt = "".join(pieces)
        if ("if exist" in stmt or "if not exist" in stmt) and " & " in stmt:
            line = text[:m.start()].count("\n") + 1
            bad.append(f"{rel}:{line}: `if [not] exist … & …` in "
                       f"one cmd string — the tail runs inside the if; "
                       f"split it into two ssh calls")
    return bad


ONE_STRING = "must_ssh('cmd /c \"if exist C:\\\\x rmdir /s /q C:\\\\x & mkdir C:\\\\x\"')\n"
SPLIT_PAIR = ("must_ssh('cmd /c \"if exist C:\\\\x rmdir /s /q C:\\\\x\"')\n"
              "must_ssh('cmd /c \"mkdir C:\\\\x\"')\n")
TWO_LINES = ("must_ssh('cmd /c \"if exist C:\\\\x rmdir /s /q '\n"
             "         'C:\\\\x & mkdir C:\\\\x\"')\n")
if not cmd_precedence(ONE_STRING):
    selftest_fail("a one-string `if exist … & mkdir` passed the cmd "
                  "precedence clause")
if cmd_precedence(SPLIT_PAIR):
    selftest_fail("a split rmdir/mkdir pair was refused by the cmd "
                  "precedence clause")
if not cmd_precedence(TWO_LINES):
    selftest_fail("a one-string shape split over two source lines passed")
# The sampler leak's own line (docs/traps.md, 2026-09-09): `if not exist`
# through the recorder's self._ssh, which the first three shapes never saw.
NOT_EXIST = ("self._ssh('if not exist C:\\\\x mkdir C:\\\\x & echo stop > "
             "C:\\\\x\\\\ALL.stop')\n")
if not cmd_precedence(NOT_EXIST, "tools/lib/flightrec_lane.py"):
    selftest_fail("the sampler leak's `if not exist … & echo` through "
                  "self._ssh passed the cmd precedence clause")
for _rel in ("tools/deploy-win.py", "tools/lib/flightrec_lane.py"):
    out = cmd_precedence(read_rel(_rel), _rel)
    if out:
        print("check-steps: cmd runs the tail of `if [not] exist … & …` inside "
              "the if (docs/traps.md, 2026-09-01 and 2026-09-09):", file=sys.stderr)
        print("\n".join(out), file=sys.stderr)
        status = 1

_deploy_text = read_rel("tools/deploy-win.py")
_node_version = re.search(r'^NODE_VERSION = "([0-9.]+)"$', _deploy_text, re.M)
if _node_version is None:
    print("check-steps: tools/deploy-win.py records no NODE_VERSION — the "
          "JS launcher clause cannot know which node the lane pins",
          file=sys.stderr)
    status = 1
    _node_version_s = "0.0.0"
else:
    _node_version_s = _node_version.group(1)
_ok = ("@echo off\r\ncd /d C:\\kaya\r\nset PATH=C:\\kaya;C:\\kaya\\node24\\node-v"
       + _node_version_s + "-win-arm64;%PATH%\r\nset KAYA_LIB=C:\\kaya\\kaya.dll\r\n"
       "set KAYA_SELFTEST=todos\r\nnode C:\\kaya\\todos.ts > C:\\kaya\\out_todos_js.txt 2>&1\r\n"
       "echo EXIT=%ERRORLEVEL% >> C:\\kaya\\out_todos_js.txt\r\n").encode()
if js_launchers([("run_todos_js.cmd", _ok)], _node_version_s):
    selftest_fail("a well-formed JS launcher was refused")
if not js_launchers([("run_todos_js.cmd", _ok.replace(b"\r\n", b"\n"))], _node_version_s):
    selftest_fail("an LF-ended JS launcher passed")
if not js_launchers([("run_todos_js.cmd",
                      _ok.replace(b"set KAYA_LIB=C:\\kaya\\kaya.dll\r\n", b""))],
                    _node_version_s):
    selftest_fail("a JS launcher with no KAYA_LIB passed")
if not js_launchers([("run_todos_js.cmd",
                      _ok.replace(b"node-v" + _node_version_s.encode(),
                                  b"node-v0.0.1"))], _node_version_s):
    selftest_fail("a JS launcher on a stale node passed")
if not js_launchers([("run_todos_js.cmd", _ok.replace(b"todos.ts", b"feed.ts"))], _node_version_s):
    selftest_fail("a JS launcher running another scene's guest passed")
if not js_launchers([], _node_version_s):
    selftest_fail("an EMPTY JS launcher census passed")
out = js_launchers(
    [(n, win_launchers.text(win_lane, n).encode("ascii")) for n in win_launchers.names(win_lane)
     if n.startswith("run_") and n.endswith("_js.cmd") or n == "run_js.cmd"],
    _node_version_s)
if out:
    print("check-steps: a JS launcher strays from the one shape the lane "
          "runs them in:", file=sys.stderr)
    print("\n".join(out), file=sys.stderr)
    status = 1


# The staged WinUI ruling (docs/traps.md), covering FOUR scene families
# that share one cause: the leg needs the DESKTOP to itself — menus_*
# puts a real chord on the system input queue, filedialog_* and save_*
# are OS-global modal chrome found by walking the desktop, and EVERY
# dnd* leg moves the REAL MOUSE and presses it (docs/dnd-plan.md D10) —
# the witness legs (dndwitness_*, dndforeign_*) put a second process's
# window on the desktop and drag between the two, so the prefix is read
# without its underscore. Each runs
# ALONE between drains, which in the lane module's ORDER is "a block of
# its own" — read structurally, so a parallelizing refactor cannot
# re-pool one without moving it into a wider block this refuses.
def menu_serial(order, path):
    bad = []
    seen = 0
    for block in order:
        for leg in block:
            if not re.match(r"(menus|filedialog|save|undo|dnd[a-z]*)_", leg):
                continue
            seen += 1
            if list(block) != [leg]:
                bad.append(f'{path}: leg "{leg}" shares a block with '
                           f"{len(block) - 1} other leg(s) and lacks "
                           f"the drain/run/drain barrier")
    if seen == 0:
        bad.append(f"{path}: no menus_*/filedialog_*/save_*/undo_*/dnd* "
                   f"leg found (all five scenes must stay wired)")
    return bad


# A pooled leg of each family must fail.
if not menu_serial([["layout_java", "menus_rust"]], "-"):
    selftest_fail("pooled menus leg passed")
if not menu_serial([["layout_java", "filedialog_python"]], "-"):
    selftest_fail("pooled filedialog leg passed")
if not menu_serial([["layout_java", "save_rust"]], "-"):
    selftest_fail("pooled save leg passed")
if not menu_serial([["layout_java", "undo_rust"]], "-"):
    selftest_fail("pooled undo leg passed")
if not menu_serial([["layout_java", "dnd_rust"]], "-"):
    selftest_fail("pooled dnd leg passed")
if not menu_serial([["layout_java", "dndwitness_rust"]], "-"):
    selftest_fail("pooled dnd witness leg passed")
if not menu_serial([["layout_java", "dndforeign_rust"]], "-"):
    selftest_fail("pooled foreign dnd witness leg passed")

out = menu_serial(win_lane.ORDER, "tools/lib/lanes/win.py")
if out:
    print("check-steps: the win lane's menus/filedialog/save/undo/dnd* "
          "legs must run in blocks of their own (docs/traps.md — each "
          "needs the desktop to itself):", file=sys.stderr)
    print("\n".join(out), file=sys.stderr)
    status = 1


# NO LINUX CLAUSE HERE, deliberately: every linux leg owns its own
# session, an Xvfb or a headless sway claimed from a pool, so there is no
# neighbour for a tap or a copy to reach. The mac and win lanes keep
# theirs, since each shares one desktop across its pool.

# The mac lane's serial families: a block of its own per leg, read from
# the same ORDER the runner walks (win_clipboard_serial's shape).
def mac_family_serial(order_blocks, family, path):
    bad = []
    seen = 0
    prefix = f"{family}-"
    for block in order_blocks:
        for leg in block:
            if not leg.startswith(prefix):
                continue
            seen += 1
            if list(block) != [leg]:
                bad.append(f'{path}: leg "{leg}" shares a block with '
                           f"{len(block) - 1} other leg(s)")
    if seen == 0:
        bad.append(f"{path}: no {family} leg found (the scene must "
                   f"stay wired)")
    return bad


# The mac spelling, checked on the REASON.
if not mac_family_serial(
        [["clipboard-rust-swiftui", "clipboard-python-swiftui"]],
        "clipboard", "-"):
    selftest_fail("pooled mac clipboard legs passed")
if not mac_family_serial([["nav-rust-swiftui"]], "clipboard", "-"):
    selftest_fail("a mac roster with no clipboard leg passed")

# EVERY SCENE THAT TOUCHES THE SYSTEM CLIPBOARD, read off its own steps rather
# than named here: richdoc's copy and paste ran pooled on the mac lane and its
# legs read one another's boards (the matrix of 2026-11-11).
CLIPBOARD_VERBS = re.compile(
    r'^(clipboard_seed|expect_clipboard)\b|^menu_activate "Edit>(Copy|Cut|Paste)"'
    r'|^shortcut "primary\+[cvx]"', re.M)


def clipboard_scenes(scene_dir):
    return sorted(p.stem for p in pathlib.Path(scene_dir).glob("*.steps")
                  if CLIPBOARD_VERBS.search(p.read_text(encoding="utf-8")))


touching = clipboard_scenes(ROOT / "tools/scenes")
if "clipboard" not in touching or "richdoc" not in touching:
    selftest_fail(f"the clipboard verbs read {touching}, missing clipboard or richdoc")
if mac_family_serial([["richdoc-rust-swiftui", "richtext-rust-swiftui"]], "richdoc", "-") == []:
    selftest_fail("a pooled richdoc leg passed")
out = []
for scene in touching:
    if any(leg.startswith(f"{scene}-") for block in mac_lane.blocks() for leg in block):
        out += mac_family_serial(mac_lane.blocks(), scene, "tools/lib/lanes/mac.py")
if out:
    print("check-steps: the mac lane's clipboard legs must run in "
          "blocks of their own (docs/clipboard-plan.md §0d — one "
          "system clipboard per session):", file=sys.stderr)
    print("\n".join(out), file=sys.stderr)
    status = 1


# The win lane's clipboard rule: a block of its own per leg — the same
# structural read as menu_serial, with §0d's reason rather than the
# desktop's.
def win_clipboard_serial(order, path):
    bad = []
    seen = 0
    for block in order:
        for leg in block:
            if not leg.startswith("clipboard_"):
                continue
            seen += 1
            if list(block) != [leg]:
                bad.append(f'{path}: leg "{leg}" shares a block with '
                           f"{len(block) - 1} other leg(s)")
    if seen == 0:
        bad.append(f"{path}: no clipboard leg found (the scene must "
                   f"stay wired)")
    return bad


if not win_clipboard_serial([["clipboard_rust", "clipboard_python"]], "-"):
    selftest_fail("pooled win clipboard legs passed")
if not win_clipboard_serial([["nav_rust"]], "-"):
    selftest_fail("a win roster with no clipboard leg passed")

out = win_clipboard_serial(win_lane.ORDER, "tools/lib/lanes/win.py")
for scene in touching:
    for block in win_lane.ORDER:
        for leg in block:
            if leg.startswith(f"{scene}_") and list(block) != [leg]:
                out.append(f'tools/lib/lanes/win.py: leg "{leg}" touches the clipboard and '
                           f"shares a block with {len(block) - 1} other leg(s)")
if out:
    print("check-steps: the win lane's clipboard legs must run in "
          "blocks of their own (docs/clipboard-plan.md §0d — one "
          "system clipboard per session):", file=sys.stderr)
    print("\n".join(out), file=sys.stderr)
    status = 1


# The win lane's camera rule (docs/capture-plan.md §7): two capture legs
# never run at once. A pooled capture leg is held by its SERIAL_GROUPS
# group, and the runner's worker takes that group's lock before its slot.
def win_camera_serial(order, group_of, runner, path):
    bad = []
    seen = 0
    for block in order:
        for leg in block:
            if not re.match(r"capture(_denied)?_", leg):
                continue
            seen += 1
            if list(block) != [leg] and group_of(leg) is None:
                bad.append(f'{path}: leg "{leg}" shares a block with '
                           f"{len(block) - 1} other leg(s) and no SERIAL_GROUPS "
                           f"group holds it to one capture leg at a time")
    if seen == 0:
        bad.append(f"{path}: no capture leg found (the scene must stay wired)")
    worker = re.search(r"^def _leg_worker\(name\):\n(.*?)^def ", runner,
                       re.M | re.S)
    if not worker or not re.search(
            r"group = lane\.serial_group\(name\)\n\s+with _group_locks\[group\] "
            r"if group else contextlib\.nullcontext\(\):\n\s+"
            r"_leg_worker_slot\(name, group is not None\)",
            worker.group(1)):
        bad.append("tools/deploy-win.py: _leg_worker does not take the leg's "
                   "SERIAL_GROUPS lock before it claims a slot, so a group's "
                   "legs run at once")
    return bad


_win_runner = read_rel("tools/deploy-win.py")
if not win_camera_serial([["layout_java", "capture_rust", "capture_go"]],
                         lambda leg: None, _win_runner, "-"):
    selftest_fail("pooled capture legs with no serial group passed")
_cut, _n = sub_count(r"with _group_locks\[group\] if group else "
                   r"contextlib\.nullcontext\(\):\n\s+_leg_worker_slot\(name, group is not None\)",
                   "_leg_worker_slot(name, False)", _win_runner)
print(f"check-steps: self-test the runner's group lock cut, {_n} substitution(s)")
if _n != 1 or not win_camera_serial(win_lane.ORDER, win_lane.serial_group,
                                    _cut, "-"):
    selftest_fail("a runner that ignores SERIAL_GROUPS passed")
out = win_camera_serial(win_lane.ORDER, win_lane.serial_group, _win_runner,
                        "tools/lib/lanes/win.py")
if out:
    print("check-steps: the win lane's capture legs must never run two at "
          "once (docs/capture-plan.md §7 — each opens the virtual camera "
          "ExclusiveControl):", file=sys.stderr)
    print("\n".join(out), file=sys.stderr)
    status = 1

# THE SAVE LEGS ARE MUTUALLY EXCLUSIVE ON THE MAC LANE, and the shared
# thing is the PANEL rather than the scene (the refusal below carries the
# measurement). THE OTHER TWO DESKTOP RUNNERS ARE NOT IN THIS LOOP by
# rule: deploy-win's save legs ride the menus/filedialog barrier one
# clause up, and linux is DELIBERATELY pooled — GTK's panel remembers no
# cross-process directory, so a barrier there could not fail for the
# reason it exists (invariant 4).
# Two save legs sharing a block must fail...
if not mac_family_serial(
        [["save-rust-swiftui", "save-python-swiftui"]], "save", "-"):
    selftest_fail("pooled save legs passed")
# ...a save leg sharing a block with another scene's leg, the same
# trample from the other side: the sibling's panel wrote the preference
# this leg is about to read...
if not mac_family_serial(
        [["layout-java-swiftui", "save-rust-swiftui"]], "save", "-"):
    selftest_fail("undrained-before save leg passed")
# ...and a roster with no save leg at all must fail.
if not mac_family_serial([["nav-rust-swiftui"]], "save", "-"):
    selftest_fail("a mac roster with no save leg passed")

out = mac_family_serial(mac_lane.blocks(), "save",
                        "tools/lib/lanes/mac.py")
if out:
    print("check-steps: the mac lane's save legs must run in blocks "
          "of their own (docs/save-plan.md, measured 2026-08-10 — "
          "macOS shares a save panel's last directory as a user "
          "preference across every process, so a pooled leg is shown "
          "a sibling's):", file=sys.stderr)
    print("\n".join(out), file=sys.stderr)
    status = 1

# THE ANDROID LANE IS NOT IN THAT LOOP, AND THE OMISSION IS THE RULE: its
# pool is separate emulators, each with its own ClipboardService
# (docs/clipboard-plan.md §0d, §7 finding 4), so run_apk's slot lock IS
# this runner's exclusion and a drain bracket would exclude nothing. So
# this checks the two things that CAN go wrong: a clipboard leg that
# stops riding the slot-locked pool (the tablet is the live temptation —
# one device, no lock), and a worker that stops claiming a device.
def clipboard_device(text, path, mod):
    bad = []
    clip_legs = [leg for leg in mod.legs()
                 if mod.scene_of(leg) == "clipboard"]
    if not clip_legs:
        bad.append(f"{path}: no clipboard leg found (the scene must "
                   f"stay wired)")
    for leg in clip_legs:
        if mod.FLAGS.get(leg, {}).get("tablet"):
            bad.append(f"{path}: {leg} rides the tablet — the one "
                       f"device with no slot lock, so two clipboard "
                       f"legs on it would share that device clipboard; "
                       f"only a pool leg claims an emulator for the "
                       f"whole leg")
    worker = py_function_body(text, "_leg_worker", path, bad)
    claim = py_function_body(text, "_claim_device", path, bad)
    if worker and ("_claim_device()" not in worker
                   or "_release_device(slot)" not in worker):
        bad.append(f"{path}: _leg_worker no longer claims and releases "
                   f"a device slot, so a leg no longer holds its "
                   f"emulator alone — on this lane that lock IS the "
                   f"clipboard exclusion (docs/clipboard-plan.md §0d, "
                   f"§7 finding 4)")
    if claim and "_dev_slots.pop" not in claim:
        bad.append(f"{path}: _claim_device no longer takes a slot from "
                   f"the device pool, so a leg no longer holds its "
                   f"emulator alone — on this lane that lock IS the "
                   f"clipboard exclusion (docs/clipboard-plan.md §0d, "
                   f"§7 finding 4)")
    return bad


ANDROID_RUNNER_TEXT = read_rel("tools/android/run-emulator.py")
ANDROID_LANE_TEXT = read_rel("tools/lib/lanes/android.py")


# The ANDROID negatives run on the REAL runner and lane module, and are
# checked for their REASON rather than an exit code. Their executions sit
# with the iOS negatives below, after load_lane_copy is defined.
def android_device_selftest(sample, want, label, mod):
    out = clipboard_device(sample, "-", mod)
    if not out:
        selftest_fail(f"{label} passed")
    if not any(want in b for b in out):
        selftest_fail(f"{label} failed for another reason: "
                      + "\n".join(out))


def android_applied(hits, label, want=1):
    print(f"check-steps: android self-test {label} applied {hits} "
          f"substitution(s)")
    if hits != want:
        selftest_fail(f"{label} applied {hits} times, want {want} — "
                      f"an unchanged copy cannot prove the rule fires")


# THE iOS LANE IS THE ANDROID SHAPE, FOR THE ANDROID REASON: two
# simulators held two different clips at once while the host's stayed
# untouched (docs/clipboard-plan.md §8 finding 5). A clipboard leg claims
# a simulator and rides run_swiftui_on, which starts the host-side watcher
# that answers clipboard_seed and expect_clipboard (the guest cannot spawn
# a child process here), and must not ride the ONE lockless pad.
def clipboard_ios(text, path, mod):
    bad = []

    # Which suites carry the clipboard scene, from the same module lists
    # the runner derives its legs from.
    suites_with = []
    for label, scenes in (
            ("swift", [e.split(":")[0] for e in mod.SWIFT_ENTRIES]),
            ("go", mod.GO_SCENES),
            ("python", mod.PYTHON_SCENES),
            ("rust-swiftui", mod.RUST_SCENES)):
        if "clipboard" in scenes:
            suites_with.append(label)
    if not suites_with:
        bad.append(f"{path}: no clipboard leg found (the scene must "
                   f"stay wired)")

    # THE WRITER IS THE RESIDENT DRIVER (docs/xcuidrive-plan.md): the
    # pasteboard daemon fetches an item's DATA from the setter, and a
    # setter that has exited leaves a reader empty (docs/traps.md), so the
    # writer must outlive every read. Hence: the seed goes THROUGH the
    # driver, the verdict is gated on a census of drivers still serving, a
    # driver is told to QUIT before anything kills it and never by process
    # group (a group kill wedged the daemon mid-serve), and it writes
    # kaya's stage marker beside every seed.
    seed = " ".join(py_function_body(text, "clip_seed", path, bad).split())
    if 'xcuidrive(udid, f"pb_write {kind} {payload}")' not in seed:
        bad.append(f"{path}: clip_seed does not seed through the resident "
                   f"driver (the held writer)")
    census = " ".join(py_function_body(text, "xcuidrive_census", path,
                                       bad).split())
    if "proc.poll() is not None" not in census \
            or "return not dead" not in census:
        bad.append(f"{path}: xcuidrive_census does not count the drivers "
                   f"that died before the verdict and refuse on one")
    if re.search(r"(?m)^if not xcuidrive_census\(\):\n    status = 1\n",
                 text) is None:
        bad.append(f"{path}: the driver census does not gate the "
                   f"lane's verdict")
    stop = py_function_body(text, "xcuidrive_stop", path, bad)
    flat_stop = " ".join(stop.split())
    if 'xcuidrive(udid, "quit", timeout=5)' not in flat_stop \
            or flat_stop.find('"quit"') > flat_stop.find("proc.kill()"):
        bad.append(f"{path}: xcuidrive_stop kills a driver before telling "
                   f"it to quit — the writer leaves mid-serve")
    if re.search(r"killpg\(", text):
        bad.append(f"{path}: a process group is killed — a group kill "
                   f"wedged the pasteboard daemon (docs/traps.md)")
    driver = read_rel("tools/ios/xcuidrive/KayaDrive.swift")
    if 'item["dev.kaya/staged"] = "staged"' not in driver:
        bad.append("tools/ios/xcuidrive/KayaDrive.swift: pb_write no longer "
                   "sets kaya's stage marker beside the seed")

    # NOT ON THE PAD: kaya-sim-pad is a single LOCKLESS device, so legs
    # on it would share one pasteboard; the phone pool slot lock IS
    # this lane's clipboard exclusion (§8 finding 5).
    if "clipboard" in mod.PAD_EXTRAS:
        bad.append(f"{path}: a clipboard leg on the iPad — kaya-sim-pad "
                   f"is a single LOCKLESS device, so legs on it would "
                   f"share one pasteboard; the phone pool slot lock IS "
                   f"this lane's clipboard exclusion "
                   f"(docs/clipboard-plan.md §8 finding 5)")

    # ...and the ONLY route to the pad is the PAD_EXTRAS membership
    # test, so the module clause above is the whole story: exactly one
    # pad=True queue site, guarded by that membership.
    pad_sites = [n for n, line in enumerate(text.splitlines(), 1)
                 if "pad=True)" in line]
    if len(pad_sites) != 1:
        bad.append(f"{path}: {len(pad_sites)} pad=True queue sites — "
                   f"one guarded site is the rule, and zero means the "
                   f"pad legs are gone")
    else:
        lines = text.splitlines()
        window = "\n".join(lines[max(0, pad_sites[0] - 10):pad_sites[0]])
        if "if scene in lane.PAD_EXTRAS:" not in window:
            bad.append(f"{path}:{pad_sites[0]}: the pad queue is not "
                       f"guarded by PAD_EXTRAS membership — any scene "
                       f"could ride the lockless pad")

    # THE SLOT LOCK: a leg holds its simulator alone for its whole
    # duration — the claim comes from the device pool and is released
    # after the leg, and the worker runs the leg through
    # run_swiftui_on, the only place the host-side bridge starts.
    worker = py_function_body(text, "_leg_worker", path, bad)
    claim = py_function_body(text, "_claim_device", path, bad)
    if worker:
        flat = " ".join(worker.split())
        if ("_claim_device()" not in worker
                or "_release_device(slot)" not in worker):
            bad.append(f"{path}: _leg_worker no longer claims and "
                       f"releases a device slot, so a leg no longer "
                       f"holds its simulator alone — on this lane that "
                       f"lock IS the clipboard exclusion "
                       f"(docs/clipboard-plan.md §8 finding 5)")
        if "run_swiftui_on(udid, slot, *args, log=log, **kwargs)" \
                not in flat:
            bad.append(f"{path}: _leg_worker no longer runs the leg "
                       f"through run_swiftui_on — the host-side "
                       f"seed/read bridge is started there and nowhere "
                       f"else, and iOS cannot answer either verb in "
                       f"the guest process")
    if claim and "_dev_slots.pop" not in claim:
        bad.append(f"{path}: _claim_device no longer takes a slot from "
                   f"the device pool, so a leg no longer holds its "
                   f"simulator alone — on this lane that lock IS the "
                   f"clipboard exclusion "
                   f"(docs/clipboard-plan.md §8 finding 5)")

    # AND THE BOARD MUST BELONG TO THE DEVICE BEFORE ANY LEG RUNS:
    # Simulator.app relays the macOS pasteboard into and out of every
    # booted simulator while Automatically Sync Pasteboard is on, which is
    # the default (§8 finding 7).
    join_body = py_function_body(text, "prep_join", path, bad)
    if join_body and "clip_relay_check(UDIDS[0], PAD_UDID)" \
            not in join_body:
        bad.append(f"{path}: nothing measures the clipboard isolation "
                   f"— the pasteboard of a booted simulator belongs to "
                   f"Simulator.app too whenever it is running, and the "
                   f"legs then share one board with the mac lane "
                   f"(docs/clipboard-plan.md §8 finding 7). Call "
                   f"clip_relay_check in prep_join")
    queue_body = py_function_body(text, "queue_leg", path, bad)
    if queue_body:
        at_join = queue_body.find("prep_join()")
        at_thread = queue_body.find("threading.Thread")
        if at_join < 0 or (at_thread >= 0 and at_join > at_thread):
            bad.append(f"{path}: queue_leg queues a leg without joining "
                       f"the device preparation first — the isolation "
                       f"is then measured AFTER the first leg, and a "
                       f"lane that dies at leg 40 teaches nothing a "
                       f"lane that dies in five seconds does not")

    # NO LIVE LINE TOUCHES A HOST OR SHARED PASTEBOARD PATH: the ratified
    # shape is an on-device write by another principal (the resident
    # driver, tools/ios/xcuidrive), so the pasteboard tools may appear
    # here only in comments explaining this (§8 finding 6).
    for n, raw in enumerate(text.splitlines(), 1):
        s = raw.strip()
        if s.startswith("#"):
            continue
        if re.search(r"\bpbcopy\b|\bpbpaste\b|\bpbsync\b|"
                     r"set the clipboard", s):
            bad.append(f"{path}:{n}: a live line touches a pasteboard "
                       f"tool (`{s[:60]}`) — the clipboard seed/read "
                       f"is a spawned on-device process precisely so "
                       f"this lane cannot race the mac lane legs or "
                       f"its own delivery window "
                       f"(docs/clipboard-plan.md §8 finding 6)")
    return bad


def py_function_body(text, name, path, bad):
    """One python function's body, # comments stripped. An absent
    function is a finding, never a silent skip."""
    match = re.search(
        rf"(?ms)^def {re.escape(name)}\(.*?(?=^def |^class |^[A-Za-z_]"
        rf"[A-Za-z0-9_]* = |\Z)", text)
    if match is None:
        bad.append(f"{path}: no {name}() is where the iOS admission "
                   f"check looks")
        return ""
    return "\n".join(line for line in match.group(0).splitlines()
                     if not line.lstrip().startswith("#"))


# THE PICKER STACK MUST CLEAN, AIM AND EXPORT before any leg runs: a live
# FileProvider pid does not prove its LocalStorage index can materialize
# an export (docs/traps.md: "A live iOS FileProvider can have a stale
# LocalStorage item index"). This checks the per-phone admission wall and
# the tiny app that supplies its result.
def picker_ios(text, path, probe_text, probe_path):
    bad = []

    def fn(name):
        return py_function_body(text, name, path, bad)

    prepare = fn("picker_prepare")
    cleanup = fn("picker_cleanup")
    installed = fn("kaya_installed_apps")
    reseed = fn("picker_reseed")
    export = fn("picker_export_probe")
    prep_join = fn("prep_join")

    # LocalStorage admission runs once per phone pool device, with a
    # per-device verdict the join reads.
    if ("for _udid in UDIDS:" not in text
            or "_prep_results[u] = picker_prepare(u)" not in text):
        bad.append(f"{path}: LocalStorage admission is not prepared "
                   f"once per phone pool UDID with a per-device "
                   f"verdict")

    # Exactly two warmed export attempts around one measured-failure
    # reseed, cleanup first, no open-ended retry. Each attempt may re-run
    # its probe ONCE, on the slow-flow code (76) alone: under matrix load
    # a flow that did not finish reads like the stale export, and a reseed
    # on that reading erased a healthy device twice (2026-09-01).
    order = []
    for token in ("picker_cleanup(udid)", "picker_warm(udid)",
                  "picker_export_probe(udid)", "picker_reseed(udid)"):
        order.append([m.start() for m in
                      re.finditer(re.escape(token), prepare)])
    cleanup_calls, warm_calls, probe_calls, reseed_calls = order
    if len(cleanup_calls) != 1 or not warm_calls \
            or cleanup_calls[0] > warm_calls[0]:
        bad.append(f"{path}: picker_prepare does not clean every "
                   f"prior-run kaya app before warming and probing "
                   f"LocalStorage")
    slow_guarded = (
        len(probe_calls) == 4
        and prepare[probe_calls[0]:probe_calls[1]].count("if rc == 76:") == 1
        and prepare[probe_calls[2]:probe_calls[3]].count("if rc == 76:") == 1
        and prepare.count("if rc == 76:") == 2)
    if not slow_guarded or len(warm_calls) != 2 \
            or len(reseed_calls) != 1 \
            or not (warm_calls[0] < probe_calls[0] < probe_calls[1]
                    < reseed_calls[0] < warm_calls[1] < probe_calls[2]
                    < probe_calls[3]) \
            or re.search(r"(?m)^\s*(for|while)\b", prepare) \
            or "if rc != 75:" not in prepare:
        bad.append(f"{path}: picker_prepare must spell exactly two "
                   f"warmed export attempts around one "
                   f"measured-failure reseed, each re-run at most once "
                   f"on the slow-flow code alone, with no open-ended "
                   f"retry")

    # The prior-run app census is scoped exactly to the dev.kaya.
    # prefix, and its emitter is live.
    flat_installed = " ".join(installed.split())
    installed_parts = [
        '"simctl", "listapps"',
        '"plutil", "-convert", "json"',
        "json.loads",
        "isinstance(apps, dict)",
        "startswith(KAYA_BUNDLE_PREFIX)",
    ]
    if re.search(r'(?m)^KAYA_BUNDLE_PREFIX = "dev\.kaya\."$', text) \
            is None \
            or not all(part in flat_installed
                       for part in installed_parts):
        bad.append(f"{path}: prior-run app census is not scoped "
                   f"exactly to the dev.kaya. bundle prefix")

    # picker_cleanup: bounded per-device uninstalls, both censuses, the
    # refusal on survivors — and NOTHING destructive.
    flat_cleanup = " ".join(cleanup.split())
    if (cleanup.count("kaya_installed_apps(udid)") != 2
            or 'startswith("dev.kaya.")' not in cleanup
            or '"timeout", "60", "xcrun", "simctl", "uninstall", udid, '
               'bundle]' not in flat_cleanup
            or "if remaining:" not in cleanup
            or re.search(r'"(?:delete|erase|shutdown|boot|bootstatus)"',
                         cleanup)
            or re.search(r"\b(?:rmtree|unlink|remove)\b", cleanup)):
        bad.append(f"{path}: picker_cleanup does not use bounded "
                   f"simctl uninstalls and verify that no prior-run "
                   f"kaya app remains")

    # picker_reseed: a bounded shutdown/erase/boot of exactly $udid.
    flat_reseed = " ".join(reseed.split())
    reseed_steps = ['"shutdown", udid', '"erase", udid', '"boot", udid',
                    '"bootstatus", udid']
    positions = [flat_reseed.find(step) for step in reseed_steps]
    if any(at < 0 for at in positions) \
            or positions != sorted(positions) \
            or re.search(r'"(?:all|booted)"', reseed):
        bad.append(f"{path}: picker_reseed is not a bounded "
                   f"shutdown/erase/boot of exactly $udid")

    # picker_export_probe drives and classifies the REAL export result
    # before admitting a device.
    flat_export = " ".join(export.split())
    export_parts = [
        '"install", udid, EXPORT_PROBE_APP]',
        'f"savename {probe_name}"',
        '"savepress", timeout=90)',
        'if result == "ok": return 0',
        '"FP -1005" in haystack',
        '"Index out of sync" in haystack',
        'or "didPickDocumentURLs called with nil or 0 URLS" in '
        'haystack',
        "return 75",
    ]
    if not all(part in flat_export for part in export_parts) \
            or flat_export.find('f"savename {probe_name}"') \
            > flat_export.find('"savepress", timeout=90)'):
        bad.append(f"{path}: picker_export_probe no longer drives and "
                   f"classifies the real export result before "
                   f"admitting a device")

    probe_parts = [
        "UIDocumentPickerViewController(forExporting: [source], "
        "asCopy: true)",
        "guard let destination = urls.first else",
        "let copied = try Data(contentsOf: destination)",
        "guard copied == payload else",
        "func documentPickerWasCancelled",
        'publish("empty documentPickerWasCancelled")',
    ]
    if not all(part in probe_text for part in probe_parts):
        bad.append(f"{probe_path}: export probe no longer requires a "
                   f"nonempty callback and an exact byte readback, "
                   f"with cancellation kept red")

    # prep_join measures clipboard isolation only after every device's
    # recovery has finished and its verdict has been checked.
    join_steps = [
        prep_join.find("t.join()"),
        prep_join.find("_prep_results.get"),
        prep_join.find("clip_relay_check(UDIDS[0], PAD_UDID)"),
    ]
    if any(at < 0 for at in join_steps) \
            or join_steps != sorted(join_steps):
        bad.append(f"{path}: prep_join measures clipboard isolation "
                   f"before device recovery has finished and its "
                   f"verdicts have been checked")

    # Recording cannot start before a possible erase/reboot recovery
    # has been retired.
    record_wall = ('if os.environ.get("KAYA_RECORD"):\n'
                   "    prep_join()\n"
                   "rec_suite_start()")
    if record_wall not in text:
        bad.append(f"{path}: recording can start before picker "
                   f"recovery retires its erase/reboot")
    return bad


# The negatives run on the REAL runner and lane module, each perturbation
# proven applied and each refusal checked for its REASON.
RUN_SIM = read_rel("tools/ios/run-sim.py")
IOS_LANE_TEXT = read_rel("tools/lib/lanes/ios.py")
EXPORT_PROBE = read_rel("tools/ios/exportprobe/main.swift")


def link_door_ios(text):
    """THE LINK LEG IS THE SOLE CLAIMANT OF ITS SCHEME, AND SPRINGBOARD'S
    ONE QUESTION IS ANSWERED (docs/app-links-plan.md L5; docs/traps.md,
    2026-09-09). Both halves fail SILENTLY on the device:

    Every kaya bundle declares the SAME scheme — it defaults to the
    declared id — and neither door takes a bundle argument, so with a
    second claimant installed `UIApplication.open` and `simctl openurl`
    resolve to the platform's pick and this app is handed nothing. That
    was measured: the links leg's own act one read `entries 0` where the
    scene wanted 1.

    And the first `openurl` on a device raises `Open in "<app>"?`, exits
    0, prints nothing and delivers nothing; every unanswered call queues
    another alert. The lane's own driver answers it once.

    Findings, never a skip: a reader that cannot see the functions says
    so.
    """
    bad = []
    for fn in ("sole_claimant", "link_door"):
        if f"def {fn}(" not in text:
            bad.append(f"tools/ios/run-sim.py: no `{fn}` to read — the "
                       f"link door's sweep and its SpringBoard answer "
                       f"are what keep a link from reaching another "
                       f"app's process with nothing saying so")
    if bad:
        return bad
    if 'RELAUNCH_DOOR.get(scene) == "link"' not in text \
            or "sole_claimant(" not in text.split("def link_door(")[0]:
        bad.append("tools/ios/run-sim.py: nothing makes a link leg the "
                   "SOLE CLAIMANT before act one — `UIApplication.open` "
                   "of the app's own scheme resolves through "
                   "LaunchServices like anyone else's, and a second kaya "
                   "bundle takes the link (measured 2026-09-09)")
    door = text.split("def link_door(")[1].split("\ndef ")[0]
    for want, why in (
            ('ok, body = xcuidrive(udid, "sb_find Open")',
             "never looks for SpringBoard's confirmation, which delivers "
             "NOTHING while it stands and exits 0"),
            ('"sb_tap Open"', "never answers SpringBoard's confirmation"),
            ('still, body = xcuidrive(udid, "sb_find Open")',
             "does not check that the alert is GONE after the tap — "
             "every unanswered openurl queues another"),
    ):
        if want not in door:
            bad.append(f"tools/ios/run-sim.py: link_door {why}")
    if door.count("ask()") < 2:
        bad.append("tools/ios/run-sim.py: link_door pushes the door once "
                   "— the call that RAISED the alert delivered nothing, "
                   "so the door has to be pushed again after the tap")
    return bad


def ios_applied(hits, label, want=1):
    print(f"check-steps: iOS self-test {label} applied {hits} "
          f"substitution(s)")
    if hits != want:
        selftest_fail(f"{label} applied {hits} times, want {want} — "
                      f"an unchanged copy cannot prove the rule fires")


def load_lane_copy(module_text):
    """A doctored lane module, imported from scratch under a throwaway
    name — the negatives must perturb what the census actually reads."""
    import importlib.util
    with tempfile.TemporaryDirectory() as td:
        p = pathlib.Path(td) / "doctored_lane.py"
        p.write_text(module_text, encoding="utf-8")
        spec = importlib.util.spec_from_file_location("kaya_ios_shadow",
                                                      p)
        mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)
        return mod


def ios_selftest(doctored, want, label, mod=ios_lane):
    out = clipboard_ios(doctored, "-", mod)
    if not out:
        selftest_fail(f"{label} passed")
    if not any(want in b for b in out):
        selftest_fail(f"{label} failed for another reason: "
                      + "\n".join(out))


def picker_selftest(runner_text, want, label,
                    probe_text=EXPORT_PROBE):
    out = picker_ios(runner_text, "-", probe_text, "-")
    if not out:
        selftest_fail(f"{label} passed")
    if not any(want in b for b in out):
        selftest_fail(f"{label} failed for another reason: "
                      + "\n".join(out))


# THE LINK DOOR'S TWO SILENT HALVES (link_door_ios above), on the real
# file first and then on three doctored copies.
_link_bad = link_door_ios(RUN_SIM)
if _link_bad:
    print("\n".join(_link_bad), file=sys.stderr)
    status = 1
print("check-steps: the iOS link door: sole claimant before act one, "
      "SpringBoard's one question answered")

_doc, _hits = sub_count(r'RELAUNCH_DOOR\.get\(scene\) == "link"',
                        'RELAUNCH_DOOR.get(scene) == "nosuchdoor"',
                        RUN_SIM)
ios_applied(_hits, "the link leg's sole-claimant sweep")
if not any("SOLE CLAIMANT" in b for b in link_door_ios(_doc)):
    selftest_fail("a link leg that shares its scheme with every other "
                  "kaya bundle passed")

_doc, _hits = sub_count(r'ok, body = xcuidrive\(udid, "sb_find Open"\)',
                        "ok, body = (False, \"\")", RUN_SIM)
ios_applied(_hits, "the SpringBoard confirmation lookup")
if not any("never looks for SpringBoard" in b
           for b in link_door_ios(_doc)):
    selftest_fail("a link door blind to SpringBoard's confirmation "
                  "passed")

_doc, _hits = sub_count(r'        still, body = xcuidrive\(udid, "sb_find Open"\)\n',
                        "        still = False\n", RUN_SIM)
ios_applied(_hits, "the post-tap alert check")
if not any("GONE after the tap" in b for b in link_door_ios(_doc)):
    selftest_fail("a link door that never checks the alert is gone "
                  "passed")

# A clipboard leg moved onto the lockless pad must fail...
doc, hits = sub_count(r"(?m)^PAD_EXTRAS = \{\n",
                      'PAD_EXTRAS = {\n    "clipboard": "",\n',
                      IOS_LANE_TEXT)
ios_applied(hits, "the pad-membership perturbation")
ios_selftest(RUN_SIM, "on the iPad", "a clipboard leg on the pad",
             mod=load_lane_copy(doc))

# ...a pad queue no longer guarded by the module's membership must
# fail...
doc, hits = sub_count(r"if scene in lane\.PAD_EXTRAS:", "if True:",
                      RUN_SIM)
ios_applied(hits, "the unguarded-pad perturbation")
ios_selftest(doc, "not guarded by PAD_EXTRAS",
             "a pad queue any scene could ride")

# ...a worker that stopped claiming a device must fail...
doc, hits = sub_count(r"_dev_slots\.pop\(0\)", "0", RUN_SIM)
ios_applied(hits, "the slot-lock perturbation")
ios_selftest(doc, "no longer takes a slot", "an unlocked device claim")

# ...a worker that stopped running the leg through run_swiftui_on must
# fail...
doc, hits = sub_count(
    r"ok = run_swiftui_on\(udid, slot, \*args, log=log, \*\*kwargs\)",
    "ok = True", RUN_SIM)
ios_applied(hits, "the bridge-bypass perturbation")
ios_selftest(doc, "no longer runs the leg through run_swiftui_on",
             "a leg that bypasses the host-side bridge")

# ...an unwired scene must fail, which takes EVERY suite's membership
# away. The count of suite lists carrying clipboard is STATED rather than
# derived, so a fourth suite lands as a loud "applied 4 times, want 3".
doc, hits = sub_count(r' "clipboard",', "", IOS_LANE_TEXT)
ios_applied(hits, "the guest-list removal", 3)
ios_selftest(RUN_SIM, "no clipboard leg found",
             "a lane with no clipboard leg", mod=load_lane_copy(doc))

# ...and a live host-pasteboard line must fail: a host-side seed races
# both its own delivery window and, under validate-all, the mac lane.
doc, hits = sub_count(r'(?m)^KAYA_BUNDLE_PREFIX = "dev\.kaya\."$',
                      'KAYA_BUNDLE_PREFIX = "dev.kaya."\n'
                      'got = out_of(["pbcopy"])', RUN_SIM)
ios_applied(hits, "the host-pasteboard perturbation")
ios_selftest(doc, "touches a pasteboard tool",
             "a live pbcopy in the runner")

# ...and a runner that never asks whether the board is the device's
# own must fail: with Simulator.app running, it is Simulator.app's
# too.
doc, hits = sub_count(
    r"(?m)^    if not clip_relay_check\(UDIDS\[0\], PAD_UDID\):\n"
    r"        sys\.exit\(1\)\n", "", RUN_SIM)
ios_applied(hits, "the relay-check removal")
ios_selftest(doc, "nothing measures the clipboard isolation",
             "a runner that never measures the isolation")

# ...and a queue that stops joining the preparation first would queue
# legs before the isolation is measured.
doc, hits = sub_count(
    r"(?m)^    prep_join\(\)\n(?=    _leg_names\.append)", "", RUN_SIM)
ios_applied(hits, "the queue-join removal")
ios_selftest(doc, "without joining the device preparation",
             "a queue that skips the preparation join")

# ...and the picker half, with its own refusals.
doc, hits = sub_count(r"for _udid in UDIDS:", "for _udid in UDIDS[:1]:",
                      RUN_SIM)
ios_applied(hits, "the one-device picker preparation")
picker_selftest(doc, "not prepared once per phone pool UDID",
                "a runner that admits only one pool device")

# Prior-run app containers must leave before the probe judges
# LocalStorage.
doc, hits = sub_count(
    r"(?m)^    if not picker_cleanup\(udid\):\n        return 1\n", "",
    RUN_SIM)
ios_applied(hits, "the prior-run app cleanup call")
picker_selftest(doc, "does not clean every prior-run kaya app",
                "a picker admission that leaves old app containers "
                "installed")

doc, hits = sub_count(r'(?m)^KAYA_BUNDLE_PREFIX = "dev\.kaya\."$',
                      'KAYA_BUNDLE_PREFIX = "dev."', RUN_SIM)
ios_applied(hits, "the exact kaya bundle cleanup scope")
picker_selftest(doc, "not scoped exactly to the dev.kaya. bundle "
                     "prefix",
                "a cleanup broad enough to uninstall unrelated apps")

doc, hits = sub_count(
    r"return \[b for b in sorted\(apps\) "
    r"if b\.startswith\(KAYA_BUNDLE_PREFIX\)\]",
    "return []", RUN_SIM)
ios_applied(hits, "the prior-run app census emitter")
picker_selftest(doc, "not scoped exactly to the dev.kaya. bundle "
                     "prefix",
                "a census that silently emits no installed kaya apps")

doc, hits = sub_count(r"if remaining:", "if False:", RUN_SIM)
ios_applied(hits, "the cleanup postcondition")
picker_selftest(doc, "does not use bounded simctl uninstalls and "
                     "verify",
                "a cleanup that never refuses a surviving kaya app")

doc, hits = sub_count(
    r"(?m)^(def picker_cleanup\(udid\):\n)",
    '\\1    run(["xcrun", "simctl", "delete", udid])\n', RUN_SIM)
ios_applied(hits, "the destructive cleanup insertion")
picker_selftest(doc, "does not use bounded simctl uninstalls and "
                     "verify",
                "a cleanup that deletes a whole simulator")

# ANCHORED ON picker_cleanup's OWN CALL: the link leg's sole-claimant
# sweep spells a second bounded uninstall a few lines below (its own
# clause), and an unanchored perturbation would apply to both and prove
# nothing about either.
doc, hits = sub_count(r'"uninstall", udid,\n                bundle\]',
                      '"uninstall", "booted",\n                bundle]',
                      RUN_SIM)
ios_applied(hits, "the bounded per-device uninstall")
picker_selftest(doc, "does not use bounded simctl uninstalls and "
                     "verify",
                "an uninstall aimed at the ambient booted simulator")

# Exactly two attempts: taking away the post-reseed proof must fail.
doc, hits = sub_count(
    r"(?m)(^    if not picker_reseed\(udid\) or not picker_warm\(udid\):\n"
    r"        return 1\n)    rc = picker_export_probe\(udid\)\n", r"\1",
    RUN_SIM)
ios_applied(hits, "the post-reseed export removal")
picker_selftest(doc, "exactly two warmed export attempts",
                "a picker preparation that trusts its reseed without "
                "probing")

# The slow-flow re-run is on code 76 alone: a re-run on any failure turns
# a stale export into two probes of a stale device and a reseed anyway,
# quietly doubling the wait.
doc, hits = sub_count(r"if rc == 76:", "if rc != 0:", RUN_SIM)
ios_applied(hits, "the unguarded slow re-run", want=2)
picker_selftest(doc, "exactly two warmed export attempts",
                "a picker preparation that re-probes on every failure")

# And once: a third probe of the same warmed device is the open-ended
# retry the rule refuses.
doc, hits = sub_count(
    r"(?m)^(    if rc == 76:\n(?:        #.*\n)*"
    r"        print\(f\"run-sim: re-probing \{udid\} after an incomplete export flow\",\n"
    r"              file=sys\.stderr\)\n        rc = picker_export_probe\(udid\)\n)",
    r"\1        if rc == 76:\n            rc = picker_export_probe(udid)\n",
    RUN_SIM)
ios_applied(hits, "the third slow re-run")
picker_selftest(doc, "exactly two warmed export attempts",
                "a picker preparation that re-probes a slow device twice")

# Recovery must stay on the one device that failed admission.
doc, hits = sub_count(r'"erase", udid', '"erase", "all"', RUN_SIM)
ios_applied(hits, "the broad picker reseed")
picker_selftest(doc, "exactly $udid",
                "a picker recovery that erases every simulator")

# The host must drive the name field before Save; picker disappearance
# alone cannot prove the intended destination was materialized.
doc, hits = sub_count(r'f"savename \{probe_name\}"', '"savepress"',
                      RUN_SIM)
ios_applied(hits, "the export-name drive removal")
picker_selftest(doc, "no longer drives and classifies",
                "an export probe that never verifies its destination "
                "name")

doc, hits = sub_count(
    r'\s*or "didPickDocumentURLs called with nil or 0 URLS"\n'
    r"\s*in haystack", "", RUN_SIM)
ios_applied(hits, "the empty-materialization log removal")
picker_selftest(doc, "no longer drives and classifies",
                "an export probe that ignores UIKit's "
                "empty-materialization log")

# Recovery may race neither the clipboard measurement nor recording.
doc, hits = sub_count(
    r"(?m)^    if not clip_relay_check\(UDIDS\[0\], PAD_UDID\):\n"
    r"        sys\.exit\(1\)\n", "", RUN_SIM)
ios_applied(hits, "the final-state relay removal half")
doc, hits = sub_count(
    r"(?m)^    _prep_joined = True\n",
    "    _prep_joined = True\n"
    "    if not clip_relay_check(UDIDS[0], PAD_UDID):\n"
    "        sys.exit(1)\n", doc)
ios_applied(hits, "the early relay insertion half")
picker_selftest(doc, "before device recovery has finished",
                "clipboard isolation measured before a possible "
                "reseed")

doc, hits = sub_count(
    r'(?m)^if os\.environ\.get\("KAYA_RECORD"\):\n    prep_join\(\)\n'
    r"(?=rec_suite_start\(\))", "", RUN_SIM)
ios_applied(hits, "the recording join removal")
picker_selftest(doc, "recording can start before picker recovery",
                "a recorder started while recovery may erase its "
                "device")

# The app side must export, reopen exact bytes, and keep cancel red.
doc, hits = sub_count(
    r"UIDocumentPickerViewController\(forExporting: \[source\], "
    r"asCopy: true\)",
    "UIDocumentPickerViewController(forOpeningContentTypes: "
    "[UTType.item])", EXPORT_PROBE)
ios_applied(hits, "the export-initializer replacement")
picker_selftest(RUN_SIM, "no longer requires a nonempty callback",
                "an admission app that opens instead of exporting",
                probe_text=doc)

doc, hits = sub_count(r"guard copied == payload else",
                      "guard !copied.isEmpty else", EXPORT_PROBE)
ios_applied(hits, "the exact-byte readback replacement")
picker_selftest(RUN_SIM, "no longer requires a nonempty callback",
                "an admission app that trusts any destination bytes",
                probe_text=doc)

doc, hits = sub_count(r'publish\("empty documentPickerWasCancelled"\)',
                      'publish("ok")', EXPORT_PROBE)
ios_applied(hits, "the cancel-green replacement")
picker_selftest(RUN_SIM, "cancellation kept red",
                "an admission app that calls cancellation healthy",
                probe_text=doc)

# A preparation call moved out of the pool loop must still fail even
# if it exists somewhere in the runner.
doc, hits = sub_count(
    r"(?m)^        _prep_results\[u\] = picker_prepare\(u\)\n", "",
    RUN_SIM)
ios_applied(hits, "the late-prepare removal half")
doc, hits = sub_count(
    r"(?m)^rec_suite_start\(\)\n",
    "rec_suite_start()\npicker_prepare(UDIDS[0])\n", doc)
ios_applied(hits, "the late-prepare insertion half")
picker_selftest(doc, "not prepared once per phone pool UDID",
                "a runner that admits LocalStorage too late")

# The driver's discipline, four ways: a census that stops gating the
# verdict, a seed bypassing the driver, a stop that kills before it asks,
# and a group kill anywhere.
doc, hits = sub_count(
    r"(?m)^if not xcuidrive_census\(\):\n    status = 1\n", "", RUN_SIM)
ios_applied(hits, "the driver-census removal")
ios_selftest(doc, "does not gate the lane's verdict",
             "a lane whose verdict ignores dead drivers")
doc, hits = sub_count(r'xcuidrive\(udid, f"pb_write \{kind\} \{payload\}"\)',
                      'xcuidrive(udid, f"pb_types")', RUN_SIM)
ios_applied(hits, "the seed-through-driver removal")
ios_selftest(doc, "does not seed through the resident driver",
             "a seed that bypasses the held writer")
doc, hits = sub_count(r'(?m)^        xcuidrive\(udid, "quit", timeout=5\)\n',
                      "", RUN_SIM)
ios_applied(hits, "the quit-before-kill removal")
ios_selftest(doc, "before telling it to quit",
             "a driver killed without being asked")
doc, hits = sub_count(r"(?m)^        proc\.kill\(\)\n",
                      "        os.killpg(proc.pid, signal.SIGKILL)\n", RUN_SIM)
ios_applied(hits, "the group-kill insertion")
ios_selftest(doc, "process group is killed",
             "a driver killed the measured-wrong way")

# The accept direction is the real check immediately below: a rule that
# refused everything would fail there rather than pass quietly.
out = clipboard_ios(RUN_SIM, "tools/ios/run-sim.py", ios_lane)
if out:
    print("check-steps: an iOS clipboard leg must own its simulator "
          "for the whole leg (docs/clipboard-plan.md §8 finding 5 — "
          "one pasteboard per device, and the slot lock is this lane's "
          "drain):", file=sys.stderr)
    print("\n".join(out), file=sys.stderr)
    status = 1

out = picker_ios(RUN_SIM, "tools/ios/run-sim.py", EXPORT_PROBE,
                 "tools/ios/exportprobe/main.swift")
if out:
    print("check-steps: the iOS lane must admit every phone's real "
          "LocalStorage export before its legs (docs/traps.md — a "
          "live provider can carry a stale item index):",
          file=sys.stderr)
    print("\n".join(out), file=sys.stderr)
    status = 1

probe_nodes = [node for node in ast.parse(RUN_SIM).body
               if (isinstance(node, ast.FunctionDef) and node.name == "picker_export_probe")
               or (isinstance(node, ast.Assign)
                   and any(isinstance(target, ast.Name) and target.id == "PROBE_CODES"
                           for target in node.targets))]
if len(probe_nodes) != 2:
    selftest_fail("the admission diagnostic probe did not find its function and code table")
probe_code = compile(ast.Module(body=probe_nodes, type_ignores=[]), "run-sim-admission", "exec")
probe_scope = {"os": types.SimpleNamespace(environ={"KAYA_IOS_SLOW_PROBE_TEST": "test-device"}),
               "time": time, "sys": sys, "_probe_attempts": {}}
exec(probe_code, probe_scope)


def admission_diagnostic():
    report = io.StringIO()
    with contextlib.redirect_stderr(report):
        rc = probe_scope["picker_export_probe"]("test-device")
    return rc == 76 and "no export-health verdict" in report.getvalue(), report.getvalue()


good, report = admission_diagnostic()
print(report, end="")
if not good:
    selftest_fail("the incomplete admission diagnostic lost its measured meaning")
old_codes = probe_scope["PROBE_CODES"]
wrong, hits = sub_count("no export-health verdict", "a slow host", old_codes[76])
print(f"check-steps: incomplete admission diagnostic mutation: {hits} substitution(s)")
if hits != 1:
    selftest_fail("the incomplete admission diagnostic mutation did not apply once")
old_codes[76] = wrong
good, report = admission_diagnostic()
if good:
    selftest_fail("the incomplete admission diagnostic accepted an unsupported cause")
print("check-steps: incomplete admission diagnostic watched failing")

# The android clipboard clause's negatives, same discipline. A
# clipboard leg moved onto the lockless tablet must fail...
doc, hits = sub_count(r"(?m)^FLAGS = \{\n",
                      'FLAGS = {\n    "clipboard-compose": '
                      '{"tablet": True},\n', ANDROID_LANE_TEXT)
android_applied(hits, "the tablet-flag perturbation")
android_device_selftest(ANDROID_RUNNER_TEXT, "rides the tablet",
                        "a clipboard leg on the tablet",
                        load_lane_copy(doc))
# ...a claim that stopped taking a slot from the pool must fail...
doc, hits = sub_count(r"_dev_slots\.pop\(0\)", "0",
                      ANDROID_RUNNER_TEXT)
android_applied(hits, "the slot-lock perturbation")
android_device_selftest(doc, "no longer takes a slot",
                        "an unlocked device claim", android_lane)
# ...a worker that stopped releasing its slot must fail...
doc, hits = sub_count(r"(?m)^ {16}_release_device\(slot\)$",
                      "                pass", ANDROID_RUNNER_TEXT)
android_applied(hits, "the claim/release perturbation")
android_device_selftest(doc, "no longer claims and releases",
                        "a worker without the slot bracket",
                        android_lane)
# ...an unwired scene must fail, which takes EVERY suite's clipboard
# leg away — 3 today, STATED so a fourth suite lands loudly.
doc, hits = sub_count(r'"clipboard-(?:compose|jvm|go)", ?', "",
                      ANDROID_LANE_TEXT)
android_applied(hits, "the clipboard roster removal", 3)
android_device_selftest(ANDROID_RUNNER_TEXT, "no clipboard leg found",
                        "a lane with no clipboard leg",
                        load_lane_copy(doc))

# The accept direction is the real check itself: a rule that refused
# everything would fail here rather than pass quietly.
out = clipboard_device(ANDROID_RUNNER_TEXT,
                       "tools/android/run-emulator.py", android_lane)
if out:
    print("check-steps: an android clipboard leg must own its emulator "
          "for the whole leg (docs/clipboard-plan.md §0d, §7 finding 4 "
          "— one clipboard per emulator session, and the slot lock is "
          "this lane's drain):", file=sys.stderr)
    print("\n".join(out), file=sys.stderr)
    status = 1


# EVERY ANDROID SCENE SELECTOR NEEDS AN ARM IN THE GUEST. One APK hosts
# every scene, selected through `--es KAYA_SELFTEST <scene>`; the guest
# panics on an unknown name, and this makes it a two-second answer instead
# of an emulator boot. THREE APKs, each with its own selector, so the pair
# is an argument. THE FLOOR IS THE ANTI-VACUITY CLAUSE.
def android_selected(mod, suite):
    """The KAYA_SELFTEST value each of a suite's legs passes — the
    bare suite legs pass "1" (the unprefixed milestone2 arm)."""
    return {"1" if leg in mod.SUITES else mod.scene_of(leg)
            for leg in mod.suite_legs(suite)}


def android_scenes(selected, source, guest_text, guest, arm,
                   exempt=()):
    if len(selected) < 5:
        return [f"{source} selects {len(selected)} scene(s) for this "
                f"suite — a roster that small is the module table "
                f"moved, and this clause compared nothing"]
    armed = set(re.findall(arm, guest_text, re.M))
    missing = sorted(set(selected) - armed - set(exempt))
    return [f"{source} selects scene {name!r}, which {guest} has no "
            f"arm for" for name in missing]


# Every direction, and each ARM SHAPE gets its own negative: a `match`
# arm and a map key are different text.
if not android_scenes(
        {"entry", "ghostscene", "zzf1", "zzf2", "zzf3"}, "-",
        'Ok("entry") => entry::app(ctx),\n'
        'Ok("zzf1") | Ok("zzf2") | Ok("zzf3") => entry::app(ctx),\n',
        "-", r'Ok\("([a-z0-9]+)"\)'):
    selftest_fail("an unarmed android selector passed")
if not android_scenes(
        set(), "-", 'Ok("entry") => entry::app(ctx),\n', "-",
        r'Ok\("([a-z0-9]+)"\)'):
    selftest_fail("an EMPTY selection passed — the clause compared "
                  "nothing and said OK")
if not android_scenes(
        {"entry", "ghostscene", "zzf1", "zzf2", "zzf3"}, "-",
        'var scenes = map[string]func() *kaya.App{\n'
        '\t"entry": entry.App,\n\t"zzf1": entry.App,\n'
        '\t"zzf2": entry.App,\n\t"zzf3": entry.App,\n}\n', "-",
        r'^\t"([a-z0-9]+)":'):
    selftest_fail("an unarmed GO scene table passed — the map-key "
                  "pattern is not reading the table")

out = android_scenes(
    android_selected(android_lane, "compose"),
    "tools/lib/lanes/android.py",
    read_rel("guests/rust/rusthost.rs"),
    "guests/rust/rusthost.rs", r'Ok\("([a-z0-9_]+)"\)')
if out:
    print("check-steps: an android leg selects a scene the APK's guest "
          "cannot run:", file=sys.stderr)
    print("\n".join(out), file=sys.stderr)
    status = 1

# The JVM APK's selector ends in `else -> Milestone2::app`, so an unarmed
# name does not die — it SILENTLY RUNS MILESTONE2. "1" is exempt because
# it IS that default arm, reached deliberately.
out = android_scenes(
    android_selected(android_lane, "jvm"),
    "tools/lib/lanes/android.py",
    read_rel("android/javahost/src/main/kotlin/dev/kaya/"
             "javahost/MainActivity.kt"),
    "android/javahost/src/main/kotlin/dev/kaya/javahost/"
    "MainActivity.kt", r'"([a-z0-9_]+)"(?=(?:, "[a-z0-9_]+")* ->)', exempt=("1",))
if out:
    print("check-steps: an android JVM leg selects a scene "
          "MainActivity.kt has no arm for — it would run milestone2 "
          "instead, silently:", file=sys.stderr)
    print("\n".join(out), file=sys.stderr)
    status = 1

# The Go APK's arms are a map literal, one key per line. THE SAME TABLE
# SERVES THE DESKTOPS, since the Go guests are one binary, and the clause
# below reads it from the other three runners.
out = android_scenes(
    android_selected(android_lane, "go"),
    "tools/lib/lanes/android.py",
    read_rel("guests/go/cmd/scenes.go"), "guests/go/cmd/scenes.go",
    r'^\t"([a-z0-9_]+)":')
if out:
    print("check-steps: an android Go leg selects a scene the Go "
          "guest does not carry (guests/go/cmd/scenes.go's table):",
          file=sys.stderr)
    print("\n".join(out), file=sys.stderr)
    status = 1


# AND EVERY DESKTOP GO LEG, against the same table: the NAME is the only
# thing that decides what runs, and a name the table lacks panics after a
# build, a launch and a window, on three lanes. THE THREE RUNNERS SPELL
# THE SELECTION DIFFERENTLY, so each gets its own pattern (mac and linux
# on the leg line, often continued; windows in the .cmd). AND THE DEFAULT
# IS A NAME LIKE ANY OTHER: a leg passing nothing falls back to
# `defaultScene`, which has to be a key in this table.
def go_desktop_scenes(table_text, table, runners):
    """`runners` is a list of (label, kind, payload): kind "runner"
    carries the runner's text, kind "cmd-dir" a list of (name, text)
    launcher files, kind "selected" a precomputed set of
    KAYA_SELFTEST values (a lane module's go legs) — the three
    spellings the three lanes use."""
    armed = set(re.findall(r'^\t"([a-z0-9_]+)":', table_text, re.M))
    bad = []
    if not armed:
        bad.append(f"{table}: no scene table here — the map-key "
                   f"pattern matched nothing, so this clause compared "
                   f"nothing")
    default = re.search(r'^const defaultScene = "([a-z0-9]+)"',
                        table_text, re.M)
    if not default:
        bad.append(f"{table}: no `const defaultScene` — the desktop "
                   f"tail falls back to it when KAYA_SELFTEST is "
                   f"empty, and this clause cannot check a name it "
                   f"cannot find")
    elif armed and default.group(1) not in armed:
        bad.append(f"{table}: defaultScene is {default.group(1)!r}, "
                   f"which the table has no key for — the bare Go leg "
                   f"would panic")
    for label, kind, payload in runners:
        if kind == "cmd-dir":
            selected = set()
            for name, src in payload:
                if "copy /y C:\\kaya\\goguest.exe " not in src:
                    bad.append(f"{name}: a go launcher that does not "
                               f"run go-warm's C:\\kaya\\goguest.exe")
                    continue
                names = re.findall(r"set KAYA_SELFTEST=([A-Za-z0-9_]+)",
                                   src)
                if not names:
                    bad.append(f"{name}: runs the Go guest and sets "
                               f"no KAYA_SELFTEST, so it runs whatever "
                               f"the default is")
                selected.update(names)
        elif kind == "selected":
            selected = set(payload)
        else:
            src = payload.replace("\\\n", " ")
            selected = set(re.findall(
                r"KAYA_SELFTEST=([a-z0-9_]+)[^\n]*go-guests/kaya-go",
                src))
        if not selected:
            bad.append(f"{label}: names no Go scene — the selection "
                       f"pattern matched nothing, so this clause "
                       f"compared nothing")
            continue
        for name in sorted(selected - armed):
            bad.append(f"{label} runs the Go guest with "
                       f"KAYA_SELFTEST={name}, which {table} has no "
                       f"key for")
    return bad


# Every direction: an unarmed name, a pattern that matches nothing, a
# default that is not a scene, and the windows spelling — a different
# pattern over different files, which the others prove nothing about.
SAMPLE_TABLE = ('var scenes = map[string]func() *kaya.App{\n'
                '\t"entry": entry.App,\n}\n'
                'const defaultScene = "entry"\n')
if not go_desktop_scenes(
        SAMPLE_TABLE, "-",
        [("-", "runner", "run ghost-go env KAYA_SELFTEST=ghost "
          "target/go-guests/kaya-go\n")]):
    selftest_fail("a desktop Go leg naming a scene the table lacks "
                  "passed")
if not go_desktop_scenes(
        SAMPLE_TABLE, "-",
        [("-", "runner",
          "run rust env target/debug/examples/milestone2\n")]):
    selftest_fail("a runner selecting NO go scene passed — the clause "
                  "compared nothing and said OK")
if not go_desktop_scenes(
        'var scenes = map[string]func() *kaya.App{\n'
        '\t"entry": entry.App,\n}\nconst defaultScene = "nope"\n', "-",
        [("-", "runner", "run entry-go env KAYA_SELFTEST=entry "
          "target/go-guests/kaya-go\n")]):
    selftest_fail("a defaultScene with no key in the table passed — "
                  "the bare Go leg is the one that would die")
if not go_desktop_scenes(
        SAMPLE_TABLE, "-",
        [("-", "cmd-dir", [("run_ghost_go.cmd",
          "set KAYA_SELFTEST=ghost\ncopy /y C:\\kaya\\goguest.exe "
          "C:\\kaya\\ghost_go.exe >nul 2>&1 || goto nocopy\n")])]):
    selftest_fail("a windows launcher naming a scene the table lacks "
                  "passed — the .cmd pattern is not reading the "
                  "launchers")
if go_desktop_scenes(
        SAMPLE_TABLE, "-",
        [("-", "runner", "run entry-go env KAYA_SELFTEST=entry "
          "target/go-guests/kaya-go\n")]):
    selftest_fail("a leg naming an armed scene was refused")
# ...and the module spelling — the mac queue is a lanes module now,
# and its go selection is a derived set rather than a text pattern.
if not go_desktop_scenes(SAMPLE_TABLE, "-",
                         [("-", "selected", {"ghost"})]):
    selftest_fail("a module go leg naming a scene the table lacks "
                  "passed")
if not go_desktop_scenes(SAMPLE_TABLE, "-",
                         [("-", "selected", set())]):
    selftest_fail("an EMPTY module go selection passed — the clause "
                  "compared nothing and said OK")

mac_go_selected = {"1" if scene == "milestone2" else scene
                   for _n, scene, lang in mac_lane.legs()
                   if lang == "go"}
out = go_desktop_scenes(
    read_rel("guests/go/cmd/scenes.go"), "guests/go/cmd/scenes.go",
    [("tools/lib/lanes/mac.py", "selected", mac_go_selected),
     ("tools/linux/run-suites.sh", "runner",
      read_rel("tools/linux/run-suites.sh")),
     ("tools/guest", "cmd-dir",
      [(f"tools/lib/win_launchers.py {n}", win_launchers.text(win_lane, n))
       for n in win_launchers.names(win_lane) if n.startswith("run_") and n.endswith("_go.cmd")])])
if out:
    print("check-steps: a desktop Go leg selects a scene the one Go "
          "binary does not carry (guests/go/cmd/scenes.go's table):",
          file=sys.stderr)
    print("\n".join(out), file=sys.stderr)
    status = 1


# THE iOS PICKER'S SILENT WIRINGS: each fails in a way that looks like a
# backend bug rather than a harness one. (The file_mode clause lives in
# tools/check-file-modes.py, which reads the numbers out of spec.rs.)
def ios_picker(driver):
    bad = []
    naming = re.search(r'case "savename":(.*?)case "savepress":', driver, re.S)
    if not naming or not re.search(
            r'if let why = typingRefusal\(.*?return \(false, why\)', naming.group(1), re.S):
        bad.append("tools/ios/xcuidrive/KayaDrive.swift: savename does not refuse "
                   "typing when typingRefusal reports lost readiness")
    # 1. THE DRIVER NAMES THE PICKER BY THE TWO IDENTIFIERS ITS CONTRACT
    #    RESTS ON: the picker's navigation bar and the save sheet's
    #    filename field, both measured on iOS 26.5
    #    (docs/xcuidrive-plan.md §1). Lose either and every picker verb
    #    answers "no picker" for a picker that is on screen.
    for ident in ("FullDocumentManagerViewControllerNavigationBar",
                  "DOCPicker.filenameTextField", "File View"):
        if ident not in driver:
            bad.append(f"tools/ios/xcuidrive/KayaDrive.swift no longer "
                       f"names {ident!r}, the identifier its picker "
                       f"verbs find the sheet by")
    # 3. ONE PRESS OF SAVE GETS ONE WINDOW. savepress presses up to six
    #    times because a press the sheet does not take is a measured
    #    outcome under a matrix (docs/deferred.md, the save-press entry);
    #    an inner wait handed the verb's whole remaining budget makes the
    #    loop one press long, which is what matrix #18 (2026-09-06) ran
    #    into with the five presses that would have followed never coming.
    arm = re.search(r'case "savepress":(.*?)case "savecancel":', driver,
                    re.S)
    if not arm:
        bad.append("tools/ios/xcuidrive/KayaDrive.swift has no savepress "
                   "arm between the savename and savecancel cases")
    else:
        waits = re.findall(r"waitForPickerGone\(a, ([^)]*\))\)", arm.group(1))
        if not waits:
            bad.append("tools/ios/xcuidrive/KayaDrive.swift: savepress "
                       "never waits for the picker to go after a press")
        for w in waits:
            if "savePressWindow" not in w:
                bad.append(f"tools/ios/xcuidrive/KayaDrive.swift: savepress "
                           f"waits `{w}` after a press — one press must "
                           f"get min(savePressWindow, ...) so the next "
                           f"press can follow inside the verb's budget")
    # 2. THE BUNDLE MUST PUBLISH ITS DOCUMENTS: without both keys the
    #    picker cannot see the app's own files at all, and one aimed at
    #    them opens somewhere else with no error anywhere.
    plist = read_rel("tools/ios/Info.plist.in")
    for key in ("UIFileSharingEnabled",
                "LSSupportsOpeningDocumentsInPlace"):
        if key not in plist:
            bad.append(f"tools/ios/Info.plist.in is missing {key} — "
                       f"the picker could not browse the app own "
                       f"Documents and the filedialog leg would fail "
                       f"as though the backend were wrong")
    return bad


DRIVER_SRC = read_rel("tools/ios/xcuidrive/KayaDrive.swift")
out = ios_picker(DRIVER_SRC)
if out:
    print("check-steps: the iOS picker wiring has a silent hole:",
          file=sys.stderr)
    print("\n".join(out), file=sys.stderr)
    status = 1

# The press window watched red: the whole-budget wait matrix #18 ran.
doc, hits = sub_count(r"waitForPickerGone\(a, min\(savePressWindow, "
                      r"left\(deadline\)\)\)",
                      "waitForPickerGone(a, left(deadline))", DRIVER_SRC)
print(f"check-steps: savepress window negative — {hits} wait(s) handed "
      f"the whole budget")
if hits != 1:
    selftest_fail("the savepress window perturbation did not apply once")
if not any("savePressWindow" in b for b in ios_picker(doc)):
    selftest_fail("a savepress that spends its whole budget on one press "
                  "passed")

# A PICKER VERB THAT GIVES UP PHOTOGRAPHS THE SCREEN AND KEEPS WHAT THE
# PICKER SAID (docs/traps.md, the iOS save press): the host's own picture is
# taken after the guest exits, and six taps that fired no control left a
# bundle that could not say whether Save was covered or disabled.
def ios_give_up(driver, runsim):
    bad = []
    for verb, arm in (("savepress", r'case "savepress":(.*?)case "savecancel":'),
                      ("choose", r'case "choose":(.*?)case "')):
        m = re.search(arm, driver, re.S)
        if not m or f'failShot(a, "{verb}")' not in m.group(1):
            bad.append(f"tools/ios/xcuidrive/KayaDrive.swift: {verb} gives up "
                       f"without failShot(a, \"{verb}\") — the red's only "
                       f"picture is the home screen after the guest exits")
    m = re.search(r'case "savepress":(.*?)case "savecancel":', driver, re.S)
    if not m or "enabled=\\(save.isEnabled)" not in m.group(1):
        bad.append("tools/ios/xcuidrive/KayaDrive.swift: a savepress reading no "
                   "longer says whether Save was enabled when it was pressed")
    if not m or "a.alerts.firstMatch" not in m.group(1) or "with an alert, " not in m.group(1):
        bad.append("tools/ios/xcuidrive/KayaDrive.swift: savepress no longer reads the "
                   "picker's alert, which hides the sheet and reads as a save (docs/traps.md, "
                   "the save sheet's alert read as gone)")
    if not re.search(r"device_capture\([^\n]*\n[^\n]*launched_at\)\n\s+"
                     r"driver_shot\(drive_dir, name, log\)",
                     runsim):
        bad.append("tools/ios/run-sim.py: a failed leg no longer adopts the "
                   "driver's own screenshot (driver_shot after device_capture)")
    if 'process == \\"com.apple.DocumentManager.Service\\"' not in runsim \
            and 'process == "com.apple.DocumentManager.Service"' not in runsim:
        bad.append("tools/ios/run-sim.py: system_capture no longer reads the "
                   "document picker's process, whose `send control actions` is "
                   "the only record of a press reaching its button")
    if runsim.count("flightrec_lane.whole_or_ends(") < 2:
        bad.append("tools/ios/run-sim.py: the driver's or XCTest's account is "
                   "cut to its tail again, which lost the failing verb's lines")
    return bad


RUNSIM_SRC = read_rel("tools/ios/run-sim.py")
out = ios_give_up(DRIVER_SRC, RUNSIM_SRC)
if out:
    print("check-steps: an iOS picker red would name nothing:", file=sys.stderr)
    print("\n".join(out), file=sys.stderr)
    status = 1
for label, pattern, repl, src, which, want in (
        ("savepress's give-up picture", r'\n\s*failShot\(a, "savepress"\)\n', "\n",
         DRIVER_SRC, "driver", "savepress gives up without"),
        ("the enabled reading", r'enabled=\\\(save\.isEnabled\)', "",
         DRIVER_SRC, "driver", "whether Save was enabled"),
        ("the picker's alert unread", r"a\.alerts\.firstMatch", "a.sheets.firstMatch",
         DRIVER_SRC, "driver", "picker's alert"),
        ("the driver's shot adopted", r"\n\s+driver_shot\(drive_dir, name, log\)\n", "\n",
         RUNSIM_SRC, "runsim", "adopts the driver's own screenshot"),
        ("the picker service's log",
         r"\n\s+' OR process == \"com\.apple\.DocumentManager\.Service\"'",
         "", RUNSIM_SRC, "runsim", "document picker's process"),
        ("the accounts cut to a tail", r"flightrec_lane\.whole_or_ends\(mine\)",
         "\"\\n\".join(mine[-40:])", RUNSIM_SRC, "runsim", "cut to its tail")):
    doc, hits = sub_count(pattern, repl, src)
    print(f"check-steps: iOS give-up negative ({label}): {hits} substitution(s)")
    args = (doc, RUNSIM_SRC) if which == "driver" else (DRIVER_SRC, doc)
    if hits != 1 or not any(want in b for b in ios_give_up(*args)):
        selftest_fail(f"the iOS give-up negative ({label}) did not fire")

# A FAILED SAVE PRESS SAYS WHAT THE EXPORT'S STAGING HELD (docs/traps.md, the
# save sheet's alert read as gone): the picker's copy said its source did not
# exist, and only the app can read its own tmp.
def ios_save_staging(swiftui):
    m = re.search(r"func kayaSimdriveSaveDrive\(cancel: Bool\) -> String\? \{(.*?)\n    \}",
                  swiftui, re.S)
    if not m or "contentsOfDirectory(atPath: staging)" not in m.group(1) \
            or "the export's staging" not in m.group(1):
        return ["swift/KayaSwiftUI.swift: a failed savepress no longer notes what the "
                "export's staging directory held"]
    return []


SWIFTUI_SRC = read_rel("swift/KayaSwiftUI.swift")
out = ios_save_staging(SWIFTUI_SRC)
if out:
    print("\n".join(out), file=sys.stderr)
    status = 1
doc, hits = sub_count(r"contentsOfDirectory\(atPath: staging\)",
                      "contentsOfDirectory(atPath: \"/\")", SWIFTUI_SRC)
print(f"check-steps: iOS save staging negative: {hits} substitution(s)")
if hits != 1 or not ios_save_staging(doc):
    selftest_fail("the iOS save staging negative did not fire")

# THE PICKER'S COMMITS WAIT FOR THE DEVICE'S FILE PROVIDER (docs/traps.md, the
# iOS save press): a LocalStorage Spotlight purge left Save disabled for 44 s in
# one red and turned a fired Save into an empty pick in another, and no scene can
# see the wait go, since a quiet host never purges.
def body_of(src, head, nxt):
    start = src.find(head)
    if start < 0:
        return ""
    end = src.find(nxt, start + len(head))
    return src[start:end if end > 0 else len(src)]


def ios_provider(driver, runsim, flightrec):
    bad = []
    verbs = re.search(r"^PROVIDER_VERBS = frozenset\(\((.*?)\)\)", runsim, re.M)
    for verb in ("savepress", "choose"):
        if not verbs or f'"{verb}"' not in verbs.group(1):
            bad.append(f"tools/ios/run-sim.py: PROVIDER_VERBS no longer holds {verb}, so "
                       f"its commit reaches the picker while the provider indexes")
    watch = body_of(runsim, "def simdrive_watch(", "\ndef ")
    gate = watch.find("provider_quiet(udid, PROVIDER_COMMIT_WAIT)")
    press = watch.find("xcuidrive(udid, verb, timeout=90)")
    if gate < 0 or press < 0 or gate > press:
        bad.append("tools/ios/run-sim.py: simdrive_watch forwards a picker commit without "
                   "provider_quiet(udid, PROVIDER_COMMIT_WAIT) first")
    leg = body_of(runsim, "def run_swiftui_on(", "\ndef ")
    gate = leg.find("provider_quiet(udid, PROVIDER_LAUNCH_WAIT, settle=0)")
    launch = leg.find("launched_at = time.time()")
    if gate < 0 or launch < 0 or gate > launch:
        bad.append("tools/ios/run-sim.py: run_swiftui_on launches a picker leg without "
                   "provider_quiet(udid, PROVIDER_LAUNCH_WAIT, settle=0) first")
    reading = body_of(runsim, "def provider_reading(", "\n\n_PURGING")
    if 'str(len(re.findall(r"deleteSearchableItemsWith"' not in reading:
        bad.append("tools/ios/run-sim.py: provider_reading no longer counts the Spotlight "
                   "purges in flight, which read `indexing: no` while they run")
    quiet = body_of(runsim, "def provider_quiet(", "\n\ndef ")
    if ('fields["purges"] == "0"' not in quiet or "settle=PROVIDER_SETTLE" not in quiet
            or "now - idle_since >= settle" not in quiet):
        bad.append("tools/ios/run-sim.py: provider_quiet takes one idle read on trust; "
                   "the press needs no purge in flight for PROVIDER_SETTLE seconds")
    if "_got = provider_reading(_text)" not in runsim:
        bad.append("tools/ios/run-sim.py: provider_reading is no longer read over its "
                   "canned dumps before any leg trusts it")
    if not re.search(r"provider_indexer\(u\)\][^\n]*\nif _unread:\n\s+die\(", runsim):
        bad.append("tools/ios/run-sim.py: the lane no longer refuses a device whose "
                   "indexer it cannot read, so the provider wait would wait blind")
    capture = body_of(runsim, "def system_capture(", "\ndef ")
    if 'process == "LocalStorageFileProvider"' not in capture:
        bad.append("tools/ios/run-sim.py: system_capture no longer reads the LocalStorage "
                   "provider's purges, so a red picker leg cannot name the stall")
    if "said.append(ios_provider_purges(lines))" not in flightrec:
        bad.append("tools/lib/flightrec_lane.py: ios_system_log no longer reports the "
                   "provider's Spotlight purges")
    arm = re.search(r'case "savepress":(.*?)case "savecancel":', driver, re.S)
    arm = arm.group(1) if arm else ""
    wait = arm.find("{ save.isEnabled }")
    tap = arm.find('tapSafely(a, save, "the save sheet\'s Save")')
    if wait < 0 or tap < 0 or wait > tap:
        bad.append("tools/ios/xcuidrive/KayaDrive.swift: savepress taps Save without "
                   "waiting for it to be enabled")
    return bad


FLIGHTREC_SRC = read_rel("tools/lib/flightrec_lane.py")
out = ios_provider(DRIVER_SRC, RUNSIM_SRC, FLIGHTREC_SRC)
if out:
    print("check-steps: an iOS picker commit could meet a busy file provider:", file=sys.stderr)
    print("\n".join(out), file=sys.stderr)
    status = 1
for label, pattern, repl, which, want in (
        ("savepress gated", r'\("savepress", "choose"\)', '("choose",)', "runsim",
         "no longer holds savepress"),
        ("the commit gate", r"quiet, provider = provider_quiet\(udid, PROVIDER_COMMIT_WAIT\)",
         "quiet, provider = True, ''", "runsim", "PROVIDER_COMMIT_WAIT) first"),
        ("the launch gate",
         r"_, provider = provider_quiet\(udid, PROVIDER_LAUNCH_WAIT, settle=0\)",
         "provider = ''", "runsim", "PROVIDER_LAUNCH_WAIT, settle=0) first"),
        ("the purge count", r'str\(len\(re\.findall\(r"deleteSearchableItemsWith"', 'str((',
         "runsim", "purges in flight, which read"),
        ("the settle", r'and fields\["purges"\] == "0"', "", "runsim",
         "takes one idle read on trust"),
        ("the reading's self-test", r"_got = provider_reading\(_text\)", "_got = None",
         "runsim", "canned dumps"),
        ("the blind refusal", r"if _unread:\n", "if False:\n", "runsim", "wait blind"),
        ("the purge capture",
         r"\n\s+' OR \(process == \"LocalStorageFileProvider\"[^\n]*", "", "runsim",
         "cannot name the stall"),
        ("the purge report", r"said\.append\(ios_provider_purges\(lines\)\)", "pass",
         "flightrec", "Spotlight purges"),
        ("the enabled wait", r"\{ save\.isEnabled \}", "{ true }", "driver",
         "without waiting for it to be enabled")):
    srcs = {"driver": DRIVER_SRC, "runsim": RUNSIM_SRC, "flightrec": FLIGHTREC_SRC}
    doc, hits = sub_count(pattern, repl, srcs[which])
    srcs[which] = doc
    print(f"check-steps: iOS provider negative ({label}): {hits} substitution(s)")
    if hits != 1 or not any(want in b for b in ios_provider(
            srcs["driver"], srcs["runsim"], srcs["flightrec"])):
        selftest_fail(f"the iOS provider negative ({label}) did not fire")

_clock = [0.0]
_ns = {"re": re, "PROVIDER_SETTLE": 3.0, "time": types.SimpleNamespace(
    monotonic=lambda: _clock[0], sleep=lambda s: _clock.__setitem__(0, _clock[0] + s))}
exec(body_of(RUNSIM_SRC, "def provider_reading(", "\n\n_PURGING")
     + body_of(RUNSIM_SRC, "def provider_quiet(", "\n\ndef "), _ns)
_IDLE = {"indexing": "no", "purges": "0", "errors": "75"}
_PURGE = {"indexing": "no", "purges": "1", "errors": "75"}
for _reads, _bound, _want in (
        ([_IDLE], 10, "read idle with no purge in flight for 3.0s, after 3.0s"),
        ([_PURGE] * 4 + [_IDLE], 10, "for 3.0s, after 5.0s"),
        ([_IDLE, _PURGE] + [_IDLE] * 3, 2,
         "Spotlight purges in flight 0, needs-indexing ?, errors 75, last error none; "
         "idle only for the last 1.0s"),
        ([_PURGE], 1, "not settled after 1s (indexing no, Spotlight purges in flight 1"),
        ([{"indexing": "yes", "purges": "0", "needs-indexing": "yes", "errors": "75",
           "last error": "-1002"}], 0, "not settled after 0s (indexing yes"),
        ([None], 0, "no indexer in fileproviderctl's dump, exit 1")):
    _clock[0] = 0.0
    _seq = list(_reads)
    _ns["provider_indexer"] = lambda _u, _s=_seq: (
        _s.pop(0) if len(_s) > 1 else _s[0], "exit 1: 'Invalid device'")
    _quiet, _said = _ns["provider_quiet"]("udid", _bound)
    print(f"check-steps: provider wait over {len(_reads)} read(s): idle={_quiet} {_said}")
    if _want not in _said or _quiet != ("read idle" in _want or "for 3.0s" in _want):
        selftest_fail(f"the provider wait's sentence missed {_want!r}")
_clock[0] = 0.0
_ns["provider_indexer"] = lambda _u: (_IDLE, "exit 0")
_quiet, _said = _ns["provider_quiet"]("udid", 10, settle=0)
print(f"check-steps: the launch's provider wait over one idle read: idle={_quiet} {_said}")
if not _quiet or "for 0.0s, after 0.0s" not in _said:
    selftest_fail("the launch's provider wait did not pass one idle read")

_purge = flightrec_lane.ios_provider_purges
_start = ("2026-10-14 08:37:36.106 Df LocalStorageFileProvider[51975:1] [spotlight] "
          "deleting all searchable items in spotlight domain D because \"Sync anchor expired\"")
_done = ("2026-10-14 08:38:23.219 Df LocalStorageFileProvider[51975:1] [spotlight] "
         "done deleting all searchable items in 47.111s (because \"Sync anchor expired\")")
for _lines, _want in (([], "purged no Spotlight index"),
                      ([_start, _done], "08:37:36.106 to 08:38:23.219 (47.111 s)"),
                      ([_done], "before the slice to 08:38:23.219"),
                      ([_start], "08:37:36.106 and still running")):
    _said = _purge(_lines)
    print(f"check-steps: provider purge report over {len(_lines)} line(s): {_said}")
    if _want not in _said:
        selftest_fail(f"the provider purge report missed {_want!r}")

doc, hits = sub_count(r'if let why = typingRefusal\(a, "the save sheet\x27s name field",',
                      'if let why = missingTypingRefusal(a, "the save sheet\x27s name field",',
                      DRIVER_SRC)
print(f"check-steps: savename readiness call cut: {hits} substitution(s)")
if hits != 1 or not any("typingRefusal" in b for b in ios_picker(doc)):
    selftest_fail("the savename typing guard cut did not fire")

if platform.system() == "Darwin":
    start = DRIVER_SRC.index("    func typingRefusal(")
    end = DRIVER_SRC.index("    func cancelSheet(", start)
    typing_body = DRIVER_SRC[start:end]
    with tempfile.TemporaryDirectory() as typing_t:
        typing_dir = pathlib.Path(typing_t)
        for name, before, after in (
            ("current", "", ""),
            ("stale", "waited && (focusedNow == true || keyboardsNow > 0)", "waited"),
            ("deadline", "waited && (focusedNow == true || keyboardsNow > 0)",
             "(focusedNow == true || keyboardsNow > 0)"),
            ("remote", "focusedNow == true || keyboardsNow > 0", "focusedNow == true"),
        ):
            body = typing_body
            if before:
                body, hits = sub_count(re.escape(before), after, body)
                print(f"check-steps: typing readiness {name}: {hits} substitution(s)")
                if hits != 1:
                    selftest_fail(f"typing readiness {name} mutation missed its body")
            source = typing_dir / f"{name}.swift"
            source.write_text("import Foundation\nextension TypingProbe {\n" + body + "}\n",
                              encoding="utf-8")
            binary = typing_dir / name
            if swiftc(source, "tools/checks/ios-typing-readiness.swift", "-o", binary) != 0:
                selftest_fail(f"typing readiness {name} did not compile")
            result = subprocess.run([str(binary)], capture_output=True, text=True,
                                    encoding="utf-8", check=False)
            if name == "current":
                print(result.stdout, end="")
                if result.returncode != 0 or "20 cases passed" not in result.stdout:
                    selftest_fail("typing readiness truth table failed: " + result.stderr)
            elif result.returncode != 1 or "FAIL typing case" not in result.stdout:
                selftest_fail(f"typing readiness {name} did not fail by its assertion")
            else:
                print(f"check-steps: typing readiness {name} watched failing, exit 1")


# THE GENERATOR MUST NOT OUTRUN WHAT IT GENERATED (docs/traps.md: "A
# generator edited and never rerun compiles perfectly"). gen-bindings.py
# stamps a hash of tools/kaya-bindgen/src/*.rs beside the bindings it
# wrote. `gen-bindings.py --check` is the authoritative answer and
# regenerates to get it; this is the cheap one, asked constantly.
def generator_stamp(root):
    root = pathlib.Path(root)
    h = hashlib.sha256()
    for p in sorted((root / "tools" / "kaya-bindgen" / "src")
                    .glob("*.rs")):
        h.update(p.read_bytes())
    want = h.hexdigest()[:16]
    stamp = root / "bindings" / ".generator-id"
    have = (stamp.read_text(encoding="utf-8").strip()
            if stamp.is_file() else "")
    if want != have:
        return (f"the binding generator has changed since the bindings "
                f"were generated (generator {want}, bindings say "
                f"{have or '<no stamp>'}) — run tools/gen-bindings.py")
    return None


# A moved generator must be caught.
with tempfile.TemporaryDirectory() as td:
    d = pathlib.Path(td)
    (d / "tools/kaya-bindgen/src").mkdir(parents=True)
    (d / "bindings").mkdir()
    (d / "tools/kaya-bindgen/src/main.rs").write_text(
        "// a generator that moved\n", encoding="utf-8")
    (d / "bindings/.generator-id").write_text("0000000000000000\n",
                                              encoding="utf-8")
    if generator_stamp(d) is None:
        selftest_fail("a stale generator stamp passed")

stamp_out = generator_stamp(ROOT)
if stamp_out is not None:
    print(f"check-steps: {stamp_out}", file=sys.stderr)
    status = 1


# THE TARGET KINDS ARE THE SPEC'S KINDS. TARGET_KINDS above is hand-
# maintained where every other census derives its kinds from the generated
# wire.py, and a kind missing from it lints no scene that names the kind
# (found 2026-09-04 with the pickers, docs/datetime-plan.md §5 step 5). So
# the tuple is held equal to the wire's list, and the watched negative is
# the tuple one kind short.
def target_kinds_match_wire(root, kinds):
    wire = (pathlib.Path(root) / "bindings/python/kaya/wire.py").read_text(
        encoding="utf-8")
    spec = sorted(m.lower() for m in re.findall(r"^KIND_([A-Z_]+) = \d+$", wire,
                                                 flags=re.M))
    have = sorted(kinds)
    if spec != have:
        return (f"check-steps' TARGET_KINDS ({len(have)}) is not the generated "
                f"wire's kind list ({len(spec)}): "
                f"missing {sorted(set(spec) - set(have))}, extra "
                f"{sorted(set(have) - set(spec))} — extend TARGET_KINDS so a "
                f"scene naming the kind is linted")
    return None


if target_kinds_match_wire(ROOT, TARGET_KINDS[:-1]) is None:
    selftest_fail("a TARGET_KINDS one kind short of the wire's list passed")
print(f"check-steps: TARGET_KINDS holds {len(TARGET_KINDS)} kinds, the wire's "
      "own list (a one-short tuple watched refused)")
kinds_out = target_kinds_match_wire(ROOT, TARGET_KINDS)
if kinds_out is not None:
    print(f"check-steps: {kinds_out}", file=sys.stderr)
    status = 1


# EVERY PHONE CUT HOLDS IN THE FAST SWEEP. The two phone runners cut a
# shared scene at the verb their host cannot express and refuse a cut that
# takes a kept assertion with it — a refusal that used to print only on the
# lane, 36s into android's and 513s into iOS's (docs/traps.md, "A cut
# refusal only the lane could print", 2026-09-07). The runners' own census
# (tools/lib/scene_cut.py) runs here over both lane tables.
def phone_cuts(root, android_mods, ios_mods, mac_cuts=None):
    bad, seen = [], 0
    root = pathlib.Path(root)
    for scene, mods in android_mods.items():
        if "cut" not in mods:
            continue
        verb, keep, extra = mods["cut"]
        seen += 1
        try:
            scene_cut.scene_prefix(root / f"tools/scenes/{scene}.steps",
                                   verb, keep, extra, who="android")
        except scene_cut.CutRefused as exc:
            bad.append(str(exc))
    for (suite, scene), mods in ios_mods.items():
        if "cut" not in mods:
            continue
        seen += 1
        try:
            scene_cut.scene_prefix(root / f"tools/scenes/{scene}.steps",
                                   mods["cut"], mods.get("keep", ""),
                                   mods.get("extra", ""), who=f"ios {suite}")
        except scene_cut.CutRefused as exc:
            bad.append(str(exc))
    for scene, mods in (mac_cuts or {}).items():
        seen += 1
        try:
            scene_cut.scene_prefix(root / f"tools/scenes/{scene}.steps",
                                   mods["cut"], mods["keep"], who="mac")
        except scene_cut.CutRefused as exc:
            bad.append(str(exc))
    if seen < 4:
        bad.append(f"{seen} phone cuts read, under the floor of 4 — a census "
                   "that reads nothing agrees with everything")
    return bad, seen


_cut_android = {"sections": android_lane.MODS["sections"]}
_cut_ios = {k: v for k, v in ios_lane.MODS.items()
            if k[1] == "sections" and "cut" in v}
for label, doctor, want in (
    ("a kept assertion below the aux-window cut, the shipped shape",
     lambda s: sub_first(r'(expect_sections_presentation window#1 "sidebar"\n)',
                         r'\1expect_section_symbol "Shelves" "search"\n', s),
     "drops"),
    ("a stale cut verb",
     lambda s: sub_count(r"^expect_windows ", "expect_windowz ", s, flags=re.M),
     "has no `expect_windows` step"),
):
    with tempfile.TemporaryDirectory(prefix="kaya-cut-") as td:
        shadow = pathlib.Path(td)
        (shadow / "tools/scenes").mkdir(parents=True)
        doctored, n = doctor(read_rel("tools/scenes/sections.steps"))
        print(f"check-steps: phone-cut self-test ({label}) applied {n} "
              "substitution(s)")
        if n < 1:
            selftest_fail(f"phone-cut perturbation applied nothing ({label})")
        (shadow / "tools/scenes/sections.steps").write_text(
            doctored, encoding="utf-8")
        out, _ = phone_cuts(shadow, _cut_android, _cut_ios)
    named = [b for b in out if want in b]
    expected = len(_cut_android) + len(_cut_ios)
    if len(named) != expected:
        selftest_fail(f"phone-cut census with {label}: {len(named)} refusals "
                      f"named of {expected}:\n" + "\n".join(out))
    print(f"check-steps: phone-cut self-test ({label}): {len(named)}/"
          f"{expected} lanes refused")

with tempfile.TemporaryDirectory(prefix="kaya-cut-") as td:
    shadow = pathlib.Path(td)
    (shadow / "tools/scenes").mkdir(parents=True)
    doctored, n = sub_count(r"^press tab$", "press tabz", read_rel("tools/scenes/reveal.steps"),
                            flags=re.M)
    print(f"check-steps: mac-cut self-test (a stale cut verb) applied {n} substitution(s)")
    if n < 1:
        selftest_fail("mac-cut perturbation applied nothing (a stale cut verb)")
    (shadow / "tools/scenes/reveal.steps").write_text(doctored, encoding="utf-8")
    out, _ = phone_cuts(shadow, {}, {}, {"reveal": mac_lane.CUTS["reveal"]})
    if not any(b.startswith("mac: ") and "has no `press tab` step" in b for b in out):
        selftest_fail("mac-cut census with a stale cut verb: no mac refusal named:\n"
                      + "\n".join(out))
    print("check-steps: mac-cut self-test (a stale cut verb): the mac's cut refused")

cuts_out, cuts_seen = phone_cuts(ROOT, android_lane.MODS, ios_lane.MODS, mac_lane.CUTS)
if cuts_out:
    print("check-steps: a phone cut takes an assertion its leg exists for, "
          "or is stale:", file=sys.stderr)
    for line in cuts_out:
        print("  " + line, file=sys.stderr)
    status = 1
else:
    print(f"check-steps: {cuts_seen} lane cuts hold (both phone tables and the "
          "mac's, the runners' own census)")

# ONE BUNDLED APP AT A TIME ON THE MAC (docs/traps.md, "Two bundled legs
# cancelled each other's notification"): every .app the lane runs declares
# one identity, so the pool holds a lock around each bundled leg. No scene can
# see it go: a tasks leg's reminder cancelled by a tasksrtl neighbour showed
# only when the pool happened to overlap them.
def bundle_lock_problems(text):
    worker = text[text.find("def _leg_worker("):text.find("def _run_leg(")]
    if ('".app/Contents/MacOS/"' not in text or "with _bundle_lock:" not in worker
            or "if runs_bundle(argv):" not in worker):
        return ["tools/validate-mac.py's leg worker no longer holds the bundle "
                "lock around a leg that runs a .app — two bundled legs "
                "overlapping cancel each other's notifications"]
    return []


_mac_runner = read_rel("tools/validate-mac.py")
_bundle_found = bundle_lock_problems(_mac_runner)
for line in _bundle_found:
    print(f"check-steps: {line}", file=sys.stderr)
    status = 1
_bundle_cut, _n = sub_count(r"    if runs_bundle\(argv\):\n        with _bundle_lock:\n"
                          r"            _run_leg\(name, argv, env, scene\)\n    else:\n"
                          r"        _run_leg\(name, argv, env, scene\)\n",
                          "    _run_leg(name, argv, env, scene)\n", _mac_runner)
print(f"check-steps: bundle-lock self-test applied {_n} substitution(s)")
if _n != 1 or not bundle_lock_problems(_bundle_cut):
    selftest_fail("the mac bundle lock cut was not refused")

# A SECURE FIELD'S TEXT REACHES NO TRANSCRIPT (docs/secure-entry-plan.md P6):
# every type_secret argument is strong enough to scan for, the scan finds a
# planted one and stays quiet on a clean log, its sentences never carry the
# argument, and MacRecorder.watched_leg runs it on every mac leg.

_secrets_seen = 0
for _p in STEPS:
    for _n, _secret in enumerate(secure_scan.secrets_in(STEPS_TEXT[_p]), 1):
        _secrets_seen += 1
        _weak = secure_scan.weakness(_secret)
        if _weak:
            print(f"check-steps: {steps_rel(_p)}: type_secret #{_n} is too weak to scan for: "
                  f"{', '.join(_weak)}", file=sys.stderr)
            status = 1
print(f"check-steps: {_secrets_seen} type_secret argument(s) strong enough to scan for")
_plant = 'click secure_field#0\ntype_secret "Ab3dEf9"\n'
_cases = [
    ("a planted leak", {"leg log": "x Ab3dEf9 y"}, 1),
    ("a clean log", {"leg log": "type_secret <secret: 7 chars>"}, 0),
    ("a planted trace leak", {"leg log": "", "verb trace": "Ab3dEf9"}, 1),
    ("a planted base64 leak", {"leg log": "verb `type_b64 QWIzZEVmOQ==`"}, 1),
]
for _label, _transcripts, _want in _cases:
    _got = secure_scan.refusals(_plant, _transcripts)
    print(f"check-steps: secure scan self-test {_label}: {len(_got)} refusal(s)")
    if len(_got) != _want or any("Ab3dEf9" in _line for _line in _got):
        selftest_fail(f"the secure scan answered {_got!r} for {_label}")
_weak = secure_scan.refusals('type_secret "abc"', {"leg log": ""})
print(f"check-steps: secure scan self-test a weak argument: {len(_weak)} refusal(s)")
if len(_weak) != 1 or "abc" in _weak[0]:
    selftest_fail(f"a weak type_secret argument was not refused: {_weak!r}")


def secure_scan_wiring(text):
    start = text.find("    def watched_leg(")
    body = text[start:text.find("\n    def ", start + 1)]
    if start < 0 or "self.secure_scan(env, log_file, scratch)" not in body:
        return ["tools/lib/flightrec_lane.py's watched_leg no longer runs the secure "
                "scan, so a secure field's text could reach a mac leg's log unread"]
    return []


_flightrec = read_rel("tools/lib/flightrec_lane.py")
for _line in secure_scan_wiring(_flightrec):
    print(f"check-steps: {_line}", file=sys.stderr)
    status = 1
_scan_cut, _n = sub_count(r"        refused = self\.secure_scan\(env, log_file, scratch\)\n",
                          "        refused = []\n", _flightrec)
print(f"check-steps: secure scan wiring self-test applied {_n} substitution(s)")
if _n != 1 or not secure_scan_wiring(_scan_cut):
    selftest_fail("the secure scan's wiring cut was not refused")

# The phone lanes decide a leg's verdict in their runners, so the scan sits
# there: run-sim's run_swiftui_on and run-emulator's run_apk_on.
PHONE_SCANS = (("tools/ios/run-sim.py", "def run_swiftui_on(",
                "    refused = secure_refusals(script, name, log, out, {"),
               ("tools/android/run-emulator.py", "def run_apk_on(",
                "    refused = secure_refusals(serial, name, extras, dump, log, failed)"))


def phone_scan_wiring(rel, text, owner, call):
    start = text.find(owner)
    body = text[start:text.find("\ndef ", start + 1)]
    if start < 0 or call not in body or "secure_scan.refusals(" not in text:
        return [f"{rel}'s {owner[4:-1]} no longer runs the secure scan, so a secure "
                f"field's text could reach that lane's transcripts unread"]
    return []


for _rel, _owner, _call in PHONE_SCANS:
    _text = read_rel(_rel)
    for _line in phone_scan_wiring(_rel, _text, _owner, _call):
        print(f"check-steps: {_line}", file=sys.stderr)
        status = 1
    _cut, _n = sub_count(re.escape(_call), "    refused = []", _text)
    print(f"check-steps: secure scan wiring self-test ({_rel}) applied {_n} substitution(s)")
    if _n != 1 or not phone_scan_wiring(_rel, _cut, _owner, _call):
        selftest_fail(f"the secure scan's wiring cut in {_rel} was not refused")

if status == 0:
    print("check-steps: OK")
raise SystemExit(status)
