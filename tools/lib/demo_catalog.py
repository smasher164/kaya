"""EVERY DEMO APP DECLARES A WINDOW MENU CATALOG (DESIGN.md, Windows: on
Android a window's title is drawn only in the top bar, and the bar is
chrome only with a catalog, a covered entry or documents; the maintainer's
R2 b of 2026-12-03). Called from tools/check-steps.py."""
import re
import tomllib

# docs/roadmap/editorial.toml's [[demo]] entries, by name, and each one's guest.
DEMO_APPS = {
    "The text editor": "guests/go/editor/editor.go",
    "The portfolio dashboard": "guests/python/portfolio.py",
    "The task manager": "guests/rust/tasks.rs",
    "The chat app": "guests/go/chat/chat.go",
    "The video editor": "guests/rust/cut.rs",
    "The media player": "guests/python/music.py",
}

# Demo apps waiting on the maintainer: a catalog changes their phone chrome
# (docs/deferred.md, the RULING on the music and portfolio catalogs). An
# entry here that already declares one is refused, so the table cannot rot.
PENDING = {
    "The portfolio dashboard": "docs/deferred.md, RULING — a menu catalog for the music app and the portfolio",
    "The media player": "docs/deferred.md, RULING — a menu catalog for the music app and the portfolio",
}

CATALOG = {
    ".rs": re.compile(r'\.menu\(\s*(?:"|kaya::tr!)'),
    ".go": re.compile(r'\.Menu\("'),
    ".py": re.compile(r'\bapp\.menu\('),
}


def catalog_lint(texts):
    """texts: guest path -> source. One sentence per demo app with no catalog."""
    out = []
    for name, path in DEMO_APPS.items():
        text = texts.get(path)
        if text is None:
            out.append(f"{path}: the demo app {name!r} has no guest at that path "
                       f"(tools/lib/demo_catalog.py's DEMO_APPS)")
            continue
        has = CATALOG[path[path.rindex("."):]].search(text)
        if name in PENDING:
            if has:
                out.append(f"{path}: {name!r} declares a catalog now; take it out of "
                           f"tools/lib/demo_catalog.py's PENDING ({PENDING[name]})")
            continue
        if not has:
            out.append(f"{path}: the demo app {name!r} declares no window menu "
                       f"catalog, so Android draws no top bar and no title over it "
                       f"(DESIGN.md, Windows: a title is chrome on Android only with "
                       f"a catalog); give its window a menu")
    return out


def roadmap_lint(root):
    return roadmap_names_lint(tomllib.loads((root / "docs/roadmap/editorial.toml").read_text()))


def roadmap_names_lint(doc):
    """The roadmap's demo apps and DEMO_APPS are one list."""
    names = [d["name"] for d in doc["demo"]]
    missing = [n for n in names if n not in DEMO_APPS]
    stale = [n for n in DEMO_APPS if n not in names]
    return ([f"docs/roadmap/editorial.toml names the demo app {n!r}, which "
             f"tools/lib/demo_catalog.py's DEMO_APPS does not list" for n in missing]
            + [f"tools/lib/demo_catalog.py's DEMO_APPS lists {n!r}, which the "
               f"roadmap's [[demo]] entries do not name" for n in stale])


def run(root, selftest_fail):
    texts = {p: (root / p).read_text() for p in DEMO_APPS.values() if (root / p).exists()}
    problems = catalog_lint(texts) + roadmap_lint(root)
    print(f"check-steps: {len(DEMO_APPS)} demo apps checked for a window menu catalog")
    for app, cut in (("The video editor", ".menu_cut("), ("The chat app", ".Menu_cut(")):
        victim = DEMO_APPS[app]
        suffix = victim[victim.rindex("."):]
        doctored, n = CATALOG[suffix].subn(cut, texts.get(victim, ""))
        print(f"check-steps: demo catalog self-test cut {n} menu declaration(s) from {victim}")
        if n < 1 or not catalog_lint(dict(texts, **{victim: doctored})):
            selftest_fail(f"a demo app with its catalog cut passed ({victim})")
    pending = DEMO_APPS["The media player"]
    grown = texts.get(pending, "") + "\nwith app.menu(\"Playback\"):\n    pass\n"
    print(f"check-steps: demo catalog self-test gave {pending} a catalog while PENDING")
    if not catalog_lint(dict(texts, **{pending: grown})):
        selftest_fail("a PENDING demo app with a catalog passed")
    roadmap = root / "docs/roadmap/editorial.toml"
    renamed = re.sub(r"^name = (['\"])The video editor\1", "name = 'The video cutter'",
                     roadmap.read_text(), flags=re.M)
    if renamed == roadmap.read_text() or not roadmap_names_lint(tomllib.loads(renamed)):
        selftest_fail("a demo app the roadmap names and DEMO_APPS does not list passed")
    print("check-steps: demo catalog self-test renamed a roadmap demo app: refused")
    return problems
