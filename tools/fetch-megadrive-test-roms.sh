#!/usr/bin/env bash
# Download the Genesis and Mega Drive tests into test-roms/megadrive/
# (ignored by git). Tests aren't redistributed with Tessera, and they run
# locally, not in CI.
#
#   tools/fetch-megadrive-test-roms.sh             # into test-roms/megadrive
#   tools/fetch-megadrive-test-roms.sh <folder>    # somewhere else (TESSERA_MEGADRIVE_TEST_ROMS)
#   tools/fetch-megadrive-test-roms.sh <folder> vdp  # only the tests whose name has "vdp" in it
#
# The two sets of single steps are large: about 200 MB and 290 MB to
# download. Each file is pinned by SHA-256, and by commit where its home
# has commits; a changed file stops the script. A test ROM named `.bin`
# is kept as `.md`, since a `.bin` on its own could as well be a disc's
# track. Needs curl, unzip and sha256sum (or shasum on macOS).
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
dest=${1:-"$here/../test-roms/megadrive"}
only=${2:-}

# folder | URL | SHA-256
files=(
  # SingleStepTests' 680x0 (no license stated): every instruction of the 68000, a step at a time, with its bus accesses.
  "m68000-steps|https://github.com/SingleStepTests/680x0/archive/e0d5ece9670205cc84a0101081837deb446f86a3.zip|02e94fca3f8915175b545b47ffb4956ce9ae231a6d5bd4de2142247f8930b661"
  # SingleStepTests' Z80 (MIT): the same for the Z80, the undocumented instructions included.
  "z80-steps|https://github.com/SingleStepTests/z80/archive/ebe1875d48f374bcfd4b505d8eb8ee751568b5f7.zip|ae74b61c1d43076e38b05783c5a4126219d5771d2ac9b40fe114d9b56ced1fe5"

  # Nemesis's VDP Port Access Test (no license stated): 122 checks of the video chip's ports, queue and DMA. From the Wayback Machine's copy of his own page.
  "vdpfifotesting|https://web.archive.org/web/20231128191503id_/http://nemesis.exodusemulator.com/MegaDrive/Tests/VDPFIFOTesting/VDPFIFOTesting.zip|ed07cebe7681e5c09703a017eb8cd4be2dd9cf124766e7ccd1e9f439596e5c58"
  # jsgroth's vdp-basic-tests (GPL-3.0): twelve things about the video chip that games count on.
  "vdp-basic-tests|https://raw.githubusercontent.com/jsgroth/hw-test-roms/15f775c3981bda853c9a5c9e27b3d8edea6208d5/genesis/vdp-basic-tests/vdp-basic-tests.gen|1175b41c40ee82ee967ec039f9ed62c05014f49ed00cf65ff0b0d1415085bd19|vdp-basic-tests.gen"
  # The rest of this group are the files Nemesis's Exodus pages link (techdocs.exodusemulator.com, Software), which have no other home: the address can change, the SHA-256 can't.
  # Nemesis's Sprite Masking Test (no license stated): sprites a line, dots a line and the masking sprite, in both widths.
  "spritemasking|https://drive.google.com/uc?export=download&id=14qAO4_EKKN2bcumExkv-RgTcl9H_Auzq|0db3f503bc6adc9f9565442f7d72b969cabd3dcc4b378c8da0e7dcba5fcb688b"
  # Nemesis's CRAM Flicker Test (no license stated): where the dots of a color write land. Read by eye.
  "cram-flicker|https://drive.google.com/uc?export=download&id=1-FZqLceTxBnzJv8AR4bBTAUZqS_pyjT-|bd59f1b6be7a8e929f6ad13a5bb10a880fe8274a81f34cd212c35767da431834"
  # flamewing's BCD verifier (GPL-3.0): ABCD, SBCD and NBCD on every operand.
  "bcd-verifier|https://drive.google.com/uc?export=download&id=1EgwX-T4g9bUcsGc6FywO_-4Irxjo1Vgn|a72f581cc39932d65cec8de3db04cbbda8dc5daf2a631115ba44c6302f5a01f4"
  # r57shell's opcode sizes (MIT): every opcode taken or refused, with its length.
  "opcode-sizes|https://drive.google.com/uc?export=download&id=1VGTj6ZTLS7eVzqXuiCXmkdBBVnZ6KfJQ|04115b3488d8147d6f3ef3bd7ab04b251767cb89417423815c4471bd6d50200a"
  # Charles MacDonald's tests (no license stated): illegal opcodes (green is a pass), the line counter in each mode, 1,536 colors at once, and the window's scrolling bug.
  "illegal-opcodes|https://drive.google.com/uc?export=download&id=1NKagoNVmUEZB9DojKcmXSsSlJY96xS8-|df3b0703edae0ed199d32a82bcdb016eac0b4e6f0fdcf4906a6c4b4f29274645"
  "vcounter-test|https://drive.google.com/uc?export=download&id=1OULXRZwJd11D4Y5vVtEX11EugzuUELqf|6fb02e57667396fa5ab6274f385307ca7023fc04e1307f24aae19b674d65272a"
  "test1536|https://drive.google.com/uc?export=download&id=1h5JZkMaq_43X4XTq5uYfBWIJg-cKtMrV|a3f87e98fdd230d308166f591675a98973a9b1118470f09dc32c06e357338761"
  "window-distortion|https://drive.google.com/uc?export=download&id=1nDITsbkmo3BYRve6NX35Aqt7jo7FWtqP|466f75d15fdaf8e9e0f347fd343eda83f587072e191540ad5554b5031eb810a5"
  # Paul Lee's shadow and highlight test, and Fonzie's window test (both given as public domain).
  "shadow-highlight|https://drive.google.com/uc?export=download&id=1bmO4bE1NeDfIC1jxrC4GZc17xggthT3J|d0cdc2eac5acf1ce165a7f1d8785dfdee3f6b409ea6b667a25af56db342499d1"
  "window-test|https://drive.google.com/uc?export=download&id=169ZUeEMrfYFLiKz1jpb53zJQJg1Wba00|b50b5ed12f8d3a6463819e852d9b60e2a5da3078c07b7c10c2194bd25293aed9"
  # Chilly Willy's Direct Color DMA (no license stated): a picture made by a DMA to the colors, which stands still only if the 68000 is held just as long as the chip holds it.
  "direct-color-dma|https://drive.google.com/uc?export=download&id=1YdzJFkB4IrMxCwFfmunIb_hIHPvNZA_Y|34a534b8dff62ff461397d67df257ea09a0cffa358f8bc4af1921f94d764c87d"
  # Artemio Urbina's 240p Test Suite 1.21 (GPL-2.0): the last build with an address of its own.
  "240p-suite|https://downloads.sourceforge.net/project/testsuite240p/OldFiles/Sega_Genesis-MegaDrive-SegaCD_MegaCD/240pSuite-GenesisMD-1.21.zip|2054524a7f8695d8df7f4cf1a773af6b26d4c7fe7f74d8f115fab2641a5a9dc5"
  # Titan's two Overdrive demos (no license stated; released at Evoke 2013 and Revision 2017), which lean on what the video chip does between the lines of its manual. The second is for 50 Hz.
  "overdrive|https://files.scene.org/get/parties/2013/evoke13/wild/titan-overdrivemegademo-v1.1-final.zip|e8cdcc8c828362ed6c4c6d223bc5052a062126d9dc3db6bf85686dfa5856d6ff"
  "overdrive2|https://files.scene.org/get/parties/2017/revision17/oldskool_demo/titan-overdrive2.zip|1fa9ebdfc4129ec8abf17846634427b4b8dca53c060efa27a3391f76ad0742e1"
  # Frank Cringle's Z80 exercisers (GPL-2.0), as CP/M programs: documented flags, and all of them.
  "zexdoc|https://raw.githubusercontent.com/agn453/ZEXALL/8f71d418bae69a476a5a0e5c6e122c8801b8d9f4/zexdoc.com|34923a7ed82285d3038b2d54bd64899e12173eebb61f9d07b4fc72e78af2ae8f|zexdoc.com"
  "zexall|https://raw.githubusercontent.com/agn453/ZEXALL/8f71d418bae69a476a5a0e5c6e122c8801b8d9f4/zexall.com|6e2da55147a04f28d303d5da6a1e6b771557ac244653590a0f24a2d39c8537e8|zexall.com"
)

sha256() {
  if command -v sha256sum >/dev/null; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi
}

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
for entry in "${files[@]}"; do
  IFS='|' read -r name url want plain <<<"$entry"
  case $name in *"$only"*) ;; *) continue ;; esac
  echo "fetching $name"
  curl -fsSL -o "$tmp/$name.zip" "$url"
  got=$(sha256 "$tmp/$name.zip")
  if [ "$got" != "$want" ]; then
    echo "$name: SHA-256 is $got, expected $want; not using it" >&2
    exit 1
  fi
done

mkdir -p "$dest"
dest=$(cd "$dest" && pwd)
for entry in "${files[@]}"; do
  IFS='|' read -r name url want plain <<<"$entry"
  case $name in *"$only"*) ;; *) continue ;; esac
  rm -rf "$dest/$name" "$tmp/unzipped"
  mkdir -p "$dest/$name" "$tmp/unzipped"
  # A file that isn't an archive is kept under its own name.
  if [ -n "$plain" ]; then
    cp "$tmp/$name.zip" "$dest/$name/$plain"
    continue
  fi
  unzip -qo "$tmp/$name.zip" -d "$tmp/unzipped"
  # An archive with one top folder and nothing else: drop the folder.
  set -- "$tmp"/unzipped/*
  if [ $# -eq 1 ] && [ -d "$1" ]; then
    cp -R "$1"/. "$dest/$name/"
  else
    cp -R "$tmp"/unzipped/. "$dest/$name/"
  fi
  for rom in "$dest/$name"/*.bin "$dest/$name"/*.BIN; do
    if [ -f "$rom" ]; then mv "$rom" "${rom%.*}.md"; fi
  done
done
echo "tests in $dest"
