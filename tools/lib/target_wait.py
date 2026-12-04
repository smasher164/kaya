"""An action waits for a target that does not resolve yet, as an expect does,
through ONE waiting resolver per runner (the maintainer, 2026-12-04;
docs/traps.md, a click on a row the step before it creates)."""

import re

from kaya_gate import ROOT

HARNESS = "crates/kaya/src/harness.rs"
SWIFT = "swift/KayaSwiftUI.swift"
KOTLIN = "android/kaya/src/main/kotlin/dev/kaya/KayaCompose.kt"


def balanced(text, at):
    depth = 0
    for i in range(at, len(text)):
        if text[i] == "{":
            depth += 1
        elif text[i] == "}":
            depth -= 1
            if depth == 0:
                return text[at:i + 1]
    return None


def fn_body(text, opener):
    at = text.find(opener)
    if at < 0:
        return None
    return balanced(text, text.index("{", at))


def core_acting(harness):
    """The verbs whose Step `is_assertion` calls false and whose
    `targets_mut` hands over a Target, read off parse()'s arms."""
    parse = harness[harness.index("pub fn parse(script"):harness.index("\nfn parse_window_target")]
    arms = list(re.finditer(r'^            ((?:"[a-z_]+"\s*\|\s*)*"[a-z_]+")\s*=>', parse, re.M))
    steps_of = {}
    for i, m in enumerate(arms):
        end = arms[i + 1].start() if i + 1 < len(arms) else len(parse)
        made = set(re.findall(r"Step::([A-Z]\w*)", parse[m.start():end]))
        for verb in re.findall(r'"([a-z_]+)"', m.group(1)):
            steps_of[verb] = made
    assertion = fn_body(harness, "fn is_assertion(&self)") or ""
    actions = set()
    for line in assertion.split("\n"):
        if "=> false" in line:
            actions |= set(re.findall(r"Step::(\w+)", line))
    targets = fn_body(harness, "fn targets_mut(&mut self)") or ""
    untargeted = set(re.findall(r"Step::(\w+)", targets[targets.find("Step::Settle(..)"):]))
    return {verb for verb, made in steps_of.items()
            if any(s in actions and s not in untargeted for s in made)}


def listed(text, opener, closer):
    at = text.find(opener)
    if at < 0:
        return None
    end = text.find(closer, at + len(opener))
    return set(re.findall(r'"([a-z_]+)"', text[at + len(opener):end]))


# runner, its acting-verb list (opener, closer), the call before the verb's
# arm, the arm a miss takes, the resolver's own retry
RUNNERS = (
    (SWIFT, ("let kayaActingVerbs: Set<Substring> = [", "]"),
     "let missedTarget = attempt == 0 ? kayaAwaitTargets(parts, stepDeadline) : nil",
     "case _ where missedTarget != nil:",
     ("func kayaAwaitTargets(", "Thread.sleep(forTimeInterval: 0.05)")),
    (KOTLIN, ("private val kayaActingVerbs = setOf(", ")"),
     "val missedTarget = if (attempt == 0) kayaAwaitTargets(activity, parts, stepDeadline) else null",
     'when (if (missedTarget != null) "<unresolved target>" else parts[0]) {',
     ("private fun kayaAwaitTargets(", "Thread.sleep(50)")),
)

CORE_CALL = "await_targets(&stage, &mut step_norm, Instant::now() + POLL_DEADLINE)"
CORE_SKIP = "if t.id.is_none() && !acts {"
CORE_RETRY = "std::thread::sleep(Duration::from_millis(50));"


def findings(harness, swift, kotlin):
    texts = {SWIFT: swift, KOTLIN: kotlin}
    acting = core_acting(harness)
    if len(acting) < 30:
        yield (f"target wait: only {len(acting)} acting verbs read out of {HARNESS} — "
               f"the parse/is_assertion/targets_mut shape moved")
    run = fn_body(harness, "fn run_with_log(") or ""
    if CORE_CALL not in run:
        yield (f"target wait: {HARNESS}'s run_with_log never calls `{CORE_CALL}` — "
               f"a step reaches its Stage call with a target nobody waited for")
    resolver = fn_body(harness, "fn await_targets(") or ""
    if CORE_SKIP not in resolver:
        yield (f"target wait: {HARNESS}'s await_targets no longer skips only an "
               f"observation's index target (`{CORE_SKIP}`) — an action's target "
               f"is let through unwaited")
    if CORE_RETRY not in resolver:
        yield f"target wait: {HARNESS}'s await_targets has no retry (`{CORE_RETRY}`)"
    for rel, (opener, closer), call, arm, (fn, retry) in RUNNERS:
        text = texts[rel]
        verbs = listed(text, opener, closer)
        if verbs is None:
            yield f"target wait: {rel} has no `{opener}` list to read"
            continue
        for verb in sorted(acting - verbs):
            yield (f"target wait: `{verb}` acts on a target in the core and {rel}'s "
                   f"kayaActingVerbs leaves it out — its target is never waited for there")
        for verb in sorted(verbs - acting):
            yield (f"target wait: {rel}'s kayaActingVerbs lists `{verb}`, which the core "
                   f"does not treat as an acting verb")
        if call not in text:
            yield f"target wait: {rel}'s step loop never calls the waiting resolver (`{call}`)"
        if arm not in text:
            yield f"target wait: {rel}'s step dispatch has no arm for a missed target (`{arm}`)"
        body = fn_body(text, fn) or ""
        if retry not in body:
            yield f"target wait: {rel}'s `{fn}` has no retry (`{retry}`)"


# label, file, pattern, replacement, the finding it must raise
NEGATIVES = (
    ("hover dropped from the Swift list", SWIFT, r'"hover", ', "", "`hover` acts on a target"),
    ("tap_at dropped from the Kotlin list", KOTLIN, r'"tap_at", ', "", "`tap_at` acts on a target"),
    ("hover made an observation in the core", HARNESS,
     r"Step::Hover\(_\) \| Step::RestPointer\(_\) => false",
     "Step::Hover(_) | Step::RestPointer(_) => true", "lists `hover`, which the core"),
    ("the core's call cut", HARNESS, re.escape(CORE_CALL), "Ok::<(), String>(())",
     "never calls `await_targets"),
    ("the core lets an action's target through", HARNESS, re.escape(CORE_SKIP),
     "if !acts {", "no longer skips only"),
    ("the Swift call cut", SWIFT, re.escape(RUNNERS[0][2]),
     "let missedTarget: String? = nil", "never calls the waiting resolver"),
    ("the Kotlin call cut", KOTLIN, re.escape(RUNNERS[1][2]),
     "val missedTarget: String? = null", "never calls the waiting resolver"),
    ("the Kotlin resolver's retry cut", KOTLIN, r"(private fun kayaAwaitTargets\([^\0]*?)Thread\.sleep\(50\)",
     r"\1Thread.yield()", "has no retry"),
)


def run(g):
    src = {rel: (ROOT / rel).read_text(encoding="utf-8") for rel in (HARNESS, SWIFT, KOTLIN)}
    g.counted("acting verbs read out of the core", core_acting(src[HARNESS]), floor=30)
    bad = list(findings(src[HARNESS], src[SWIFT], src[KOTLIN]))
    for line in bad:
        g.finding(line)
    for label, rel, pattern, repl, want in NEGATIVES:
        cut = dict(src)
        cut[rel] = g.doctor("target wait " + label, src[rel], pattern, repl)
        g.negative("target wait " + label,
                   lambda cut=cut: list(findings(cut[HARNESS], cut[SWIFT], cut[KOTLIN])), want=want)
    g.counted("target wait watched negatives", len(NEGATIVES), floor=8)
    return 1 if bad else 0
