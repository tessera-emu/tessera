#!/usr/bin/env python3
"""Make crates/loader/src/neogeo.tsv, the list of Neo Geo cartridges, from
MAME's list of them.

    tools/make-neogeo-list.py [neogeo.xml]

With no file it downloads the one pinned below. MAME's list is CC0
(hash/neogeo.xml says so itself), so what's made from it can be in Tessera.

A game's line has its short name, the one it's a variant of, its board and
its title. Each line after it that starts with a tab is a chip, or a part of
the one before (`continue`) or a space filled with a value (`fill`): where it
goes, its CRC-32, offset and size, and how its bytes are laid out.
"""

import hashlib
import re
import sys
import urllib.request
import xml.etree.ElementTree as ET
from pathlib import Path

COMMIT = "954def46685cd0276671138fbd032036b1a771fb"
SHA256 = "7a5336c9d4f337f2cc41a1171ac2a5fa9464662e59b2c1d1133bdbc27fe42402"
URL = f"https://raw.githubusercontent.com/mamedev/mame/{COMMIT}/hash/neogeo.xml"
OUT = Path(__file__).resolve().parent.parent / "crates/loader/src/neogeo.tsv"

AREAS = {
    "maincpu": "P",
    "fixed": "S",
    "audiocpu": "M",
    "audiocrypt": "MX",  # scrambled
    "ymsnd:adpcma": "V1",
    "ymsnd:adpcmb": "V2",
    "sprites": "C",
    # "mcu", the link cable's processor, isn't asked for: many archives lack it.
}


def title(text):
    """`Magician Lord (NGH-005)` as `Magician Lord (Home console)`, and the
    first of two names."""
    name, _, tags = text.partition(" (")
    name = name.split(" / ")[0].strip()
    out = []
    for tag in re.split(r"[,()]+", tags):
        tag = tag.strip()
        # A serial: its third letter is M for the arcade's and H for home.
        serials = re.findall(r"\b[A-Z]{2}([MH])-\d+", tag)
        if serials:
            tag = {"M": "Arcade", "H": "Home console"}.get("".join(sorted(set(serials))), "")
        if tag:
            out.append(tag[0].upper() + tag[1:])
    return f"{name} ({', '.join(out)})" if out else name


def main():
    if len(sys.argv) > 1:
        xml = Path(sys.argv[1]).read_bytes()
    else:
        with urllib.request.urlopen(URL) as r:
            xml = r.read()
    if hashlib.sha256(xml).hexdigest() != SHA256:
        sys.exit("that isn't the pinned neogeo.xml")
    lines = [f"# Made by tools/make-neogeo-list.py from MAME's neogeo.xml (CC0) at {COMMIT}."]
    for game in ET.fromstring(xml):
        slot = game.find("part/feature[@name='slot']")
        slot = slot.get("value") if slot is not None else ""
        # Copies with boards of their own, and what MAME can't run either.
        if slot.startswith("boot_") or game.get("supported") == "no":
            continue
        lines.append("\t".join([game.get("name"), game.get("cloneof", ""), slot, title(game.findtext("description"))]))
        for area in game.iter("dataarea"):
            if area.get("name") not in AREAS:
                continue
            for rom in area:
                flag = rom.get("loadflag", "")
                if rom.get("status") == "nodump":
                    continue
                offset, size = int(rom.get("offset", "0"), 0), int(rom.get("size"), 0)
                what = rom.get("crc") or rom.get("value", "")
                lines.append(f"\t{AREAS[area.get('name')]}\t{what}\t{offset:x}\t{size:x}\t{flag}")
    OUT.write_text("\n".join(lines) + "\n")
    print(f"{sum(not l.startswith(chr(9)) for l in lines) - 1} games in {OUT}")


main()
