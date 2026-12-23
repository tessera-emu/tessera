#!/usr/bin/env python3
"""Check that skins people made still work, or that Tessera says they don't.

Compares everything a skin can use with the last stable release's: `App`'s
contract, the structs, the shared components, tokens and icons, and the
fonts. When something changed, the versions in crates/app/src/skin.rs have to
say so (docs/guide/skins.md, "Versions"):

- something added: `SKINS_CHANGED` is the coming version;
- something removed or changed: `SKINS_BROKE` is too, and `CONTRACT_VERSION`
  went up.

    tools/check-skins.py                   the coming version isn't known yet
    tools/check-skins.py --release 0.2.0   it's this one: the release workflow
    tools/check-skins.py --since <commit>  compare with that instead

It needs the release tags: `git fetch --tags`. What a name means, how a
component looks and which Slint Tessera uses can break skins too, and this
can't see it: raise the versions by hand for those.
"""
import argparse
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SKINS = "crates/app/skins/"
SKIN_RS = "crates/app/src/skin.rs"


def git(*args):
    return subprocess.run(
        ["git", "-C", str(ROOT), *args], check=True, capture_output=True, encoding="utf-8"
    ).stdout


def read(ref, path):
    """A file at `ref`, or as it is now, without its comments."""
    text = git("show", f"{ref}:{path}") if ref else (ROOT / path).read_text("utf-8")
    return re.sub(r"//.*", "", text)


def squeeze(text):
    return " ".join(text.split())


def declarations(body):
    """What a component's or global's root declares for others to use."""
    for line in re.findall(r"^    (\S.*)$", body, re.M):
        if m := re.match(r"((?:in|out|in-out) property *<.+?>) *([\w-]+) *(?:[:;{]|<=>)", line):
            yield m[2], f"{m[1]} {m[2]}"
        elif m := re.match(r"((?:pure )?callback ([\w-]+)[^;{]*)", line):
            yield m[2], squeeze(m[1])
        elif m := re.match(r"(public (?:pure )?function ([\w-]+)[^{]*)", line):
            yield m[2], squeeze(m[1])


def usable(ref):
    """Everything a skin can use, a line each."""
    found = set()
    contract = re.findall(r'^    (req|opt)\("([\w-]+)"', read(ref, SKIN_RS), re.M)
    default = read(ref, SKINS + "default.slint")
    app = default[default.index("export component App "):]
    app = dict(declarations(app))
    for need, name in contract:
        found.add(f"App: {app[name]}")
        if need == "req":
            found.add(f"App needs {name}")
    texts = [default]
    for file in ("tokens.slint", "icons.slint", "design.slint"):
        text = read(ref, SKINS + file)
        texts.append(text)
        # Globals may be exported further down, so take them all.
        for kind, name, base, body in re.findall(
            r"^(export component|(?:export )?global) (\w+)([^{]*)\{\n(.*?)^\}", text, re.M | re.S
        ):
            kind = kind.removeprefix("export ")
            found.add(squeeze(f"{file}: {kind} {name} {base}"))
            found.update(f"{file}: {name}: {d}" for _, d in declarations(body))
        if file == "icons.slint":
            found.update(f"icon {n}" for n in re.findall(r'name == "([\w-]+)"', text))
    for text in texts:
        for name, fields in re.findall(r"^export struct (\w+) *\{([^}]*)\}", text, re.M):
            found.add(squeeze(f"struct {name} {{ {fields} }}"))
    fonts = re.findall(r'"([^"]+)",\s*include_bytes!', read(ref, "crates/app/src/fonts.rs"))
    found.update(f"font {f}" for f in fonts)
    # This reads the files by their layout: notice when that changes.
    for part in ("struct Game ", "tokens.slint: Theme: ", "design.slint: Card: ", "icon ", "font "):
        assert any(l.startswith(part) for l in found), f"found no '{part}': update this script"
    return found


def versions(ref):
    """SKINS_CHANGED, SKINS_BROKE and CONTRACT_VERSION."""
    text = read(ref, SKIN_RS)

    def version(name):
        m = re.search(rf"const {name}: \(u32, u32\) = \((\d+), (\d+)\);", text)
        assert m or ref, f"{SKIN_RS} has no {name}"
        return (int(m[1]), int(m[2])) if m else (0, 1)  # 0.1 came before them

    contract = int(re.search(r"const CONTRACT_VERSION: i32 = (\d+);", text)[1])
    return version("SKINS_CHANGED"), version("SKINS_BROKE"), contract


def stable(tag):
    """A stable release's version as numbers; None for anything else."""
    m = re.fullmatch(r"v?(\d+)\.(\d+)\.(\d+)", tag)
    return m and tuple(map(int, m.groups()))


def main():
    args = argparse.ArgumentParser()
    args.add_argument("--release", metavar="VERSION")
    args.add_argument("--since", metavar="COMMIT")
    args = args.parse_args()

    # A beta's version counts as the one it leads to.
    coming = args.release and stable(args.release.split("-")[0])
    if args.release and not coming:
        sys.exit(f"{args.release} isn't a version")
    released = {v: t for t in git("tag").split() if (v := stable(t)) and (not coming or v < coming)}
    if not released:
        sys.exit("no release to compare with: git fetch --tags")
    last = max(released)
    since = args.since or released[last]

    before, now = usable(since), usable(None)
    needs = "App needs "  # one more of these breaks skins; one fewer doesn't
    gone, new = before - now, now - before
    breaks = {l for l in gone if not l.startswith(needs)} | {l for l in new if l.startswith(needs)}
    for line in sorted(gone | new, key=lambda l: (l.split(":")[0], l.split()[-1])):
        sign = "+" if line in new else "-"
        print(f"  {sign} {line}{'   (breaks skins)' if line in breaks else ''}")

    old_changed, old_broke, old_contract = versions(since)
    changed, broke, contract = versions(None)
    want = "%d.%d" % coming[:2] if coming else "the coming version, after %d.%d" % last[:2]
    right = lambda v: v[:2] == coming[:2] and v > last[:2] if coming else v > last[:2]
    wrong = []
    if (gone or new or changed != old_changed) and not right(changed):
        wrong.append(f"what skins can use changed since {since}: SKINS_CHANGED has to be {want}")
    if (breaks or broke != old_broke) and not right(broke):
        wrong.append(f"skins made for {since} may not work: SKINS_BROKE has to be {want}")
    if (breaks or broke != old_broke) and contract <= old_contract:
        wrong.append(f"skins made for {since} may not work: raise CONTRACT_VERSION, "
                     "and the built-in skin's skin-contract")
    if broke > changed:
        wrong.append("SKINS_BROKE is newer than SKINS_CHANGED")
    if wrong and coming and coming[:2] == last[:2]:
        wrong.append(f"{args.release} is a fix release, which can't change what skins use: "
                     "make it the next minor version")
    for w in wrong:
        print(f"{SKIN_RS}: {w}")
    if wrong:
        sys.exit(1)
    print(f"Skins: {len(now)} things to use, {len(gone | new)} differences since {since}, "
          f"changed in {changed[0]}.{changed[1]}, broke in {broke[0]}.{broke[1]}.")


if __name__ == "__main__":
    main()
