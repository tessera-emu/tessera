#!/usr/bin/env python3
"""Check the docs against the standard in docs/README.md.

- Links and images between files lead somewhere, headings included.
- `docs/...` paths named anywhere in the repository exist.
- Every document is in docs/README.md's index, or its system's.
- Every crate in systems/ has docs/systems/<id>/README.md.
"""
import re
import subprocess
import sys
from pathlib import Path
from urllib.parse import unquote

ROOT = Path(__file__).resolve().parent.parent
LINK = re.compile(r"\]\(<?([^)\s>]+)>?\)")
# Not after a slash or a letter: that's another project's docs folder.
NAMED = re.compile(r"(?<![\w/.-])docs/[\w./-]*\w\.(?:md|png)\b")
TEXT = {".md", ".rs", ".slint", ".yml", ".sh", ".ps1", ".toml", ".py", ".in"}
# Other projects' code, and research that names other projects' files.
SKIP = ("vendor/", "docs/research/")


def prose(text):
    """The text without its code blocks and `code`."""
    text = re.sub(r"^```.*?^```", "", text, flags=re.M | re.S)
    return re.sub(r"`[^`\n]*`", "", text)


def anchors(path):
    """The headings' anchors, as GitHub makes them."""
    text = re.sub(r"^```.*?^```", "", path.read_text("utf-8"), flags=re.M | re.S)
    found = set()
    for heading in re.findall(r"^#+ +(.+?) *$", text, re.M):
        heading = re.sub(r"\[([^]]*)\]\([^)]*\)", r"\1", heading).lower()
        slug = re.sub(r"[^\w\- ]", "", heading).replace(" ", "-")
        n, unique = 0, slug
        while unique in found:
            n += 1
            unique = f"{slug}-{n}"
        found.add(unique)
    return found


def links(path):
    for link in LINK.findall(prose(path.read_text("utf-8"))):
        if not re.match(r"[a-z]+:", link):
            yield link, *unquote(link).partition("#")[::2]


def main():
    listed = subprocess.run(
        ["git", "ls-files", "-co", "--exclude-standard"], cwd=ROOT, check=True, capture_output=True, text=True
    ).stdout.splitlines()
    files = [f for f in listed if not f.startswith("vendor/") and (ROOT / f).is_file()]
    problems = []
    for f in files:
        path = ROOT / f
        if path.suffix not in TEXT:
            continue
        if path.suffix == ".md":
            for link, target, anchor in links(path):
                to = (path.parent / target).resolve() if target else path
                if not to.exists():
                    problems.append(f"{f}: nothing at {link}")
                elif anchor and to.suffix == ".md" and anchor not in anchors(to):
                    problems.append(f"{f}: no such heading: {link}")
        if not f.startswith(SKIP):
            for name in NAMED.findall(path.read_text("utf-8", "replace")):
                if not (ROOT / name).exists():
                    problems.append(f"{f}: names {name}, which isn't there")

    # What each index links to. A system's documents are in its own.
    docs = ROOT / "docs"
    for f in files:
        path = ROOT / f
        if path.suffix != ".md" or docs not in path.parents or path.parent.name == "_template":
            continue
        own = path.parent / "README.md"
        in_system = path.parent.parent == docs / "systems"
        index = own if in_system and path != own and own.exists() else docs / "README.md"
        if path != index and path not in {(index.parent / t).resolve() for _, t, _ in links(index) if t}:
            problems.append(f"{f}: not linked from {index.relative_to(ROOT)}")

    for crate in sorted((ROOT / "systems").glob("*/Cargo.toml")):
        readme = f"docs/systems/{crate.parent.name}/README.md"
        if not (ROOT / readme).exists():
            problems.append(f"systems/{crate.parent.name}: no {readme}")

    print("\n".join(problems) or "The docs are in order.")
    return bool(problems)


if __name__ == "__main__":
    sys.exit(main())
