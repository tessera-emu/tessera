#!/usr/bin/env bash
# Download the Game Boy test-ROM suites into test-roms/gb/ (ignored by git),
# for systems/gb/tests/test_roms.rs. Test ROMs aren't redistributed with
# Tessera, and they run locally, not in CI (docs/gb-test-roms.md).
#
#   tools/fetch-gb-test-roms.sh            # into test-roms/gb
#   tools/fetch-gb-test-roms.sh <folder>   # somewhere else (TESSERA_GB_TEST_ROMS)
#
# Each file is pinned by version and SHA-256; a changed file stops the script.
# Needs curl, unzip and sha256sum (or shasum on macOS).
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
dest=${1:-"$here/../test-roms/gb"}

# name | URL | SHA-256
files=(
  # Blargg's test ROMs, as gathered in retrio/gb-test-roms (cpu_instrs,
  # instr_timing, mem_timing, halt_bug, dmg_sound, oam_bug and others).
  "blargg.zip|https://github.com/retrio/gb-test-roms/archive/c240dd7d700e5c0b00a7bbba52b53e4ee67b5f15.zip|051264df1cca5a5fdce298289f53c960a6fab83e9d052c89d4091f298f757335"
  # The Mooneye Test Suite, prebuilt (MIT).
  "mooneye.zip|https://gekkio.fi/files/mooneye-test-suite/mts-20260714-0944-31510e1/mts-20260714-0944-31510e1.zip|18aa29462dfe1fcd32a2cb3621733abdc72410074918b9245aa99a6920f7d3f2"
  # dmg-acid2 and cgb-acid2 (MIT), each with its reference screenshot.
  "dmg-acid2.gb|https://github.com/mattcurrie/dmg-acid2/releases/download/v1.0/dmg-acid2.gb|464e14b7d42e7feea0b7ede42be7071dc88913f75b9ffa444299424b63d1dff1"
  "dmg-acid2.png|https://raw.githubusercontent.com/mattcurrie/dmg-acid2/dc2295408f881637ff69f784d8d93f3d2db30181/img/reference-dmg.png|ca966d50895c7efef05838590d148c2cbfd7fba57dab986f25b35b4da71abb57"
  "cgb-acid2.gbc|https://github.com/mattcurrie/cgb-acid2/releases/download/v1.1/cgb-acid2.gbc|197fb0bcec544f0400527fc707e0a94f55435974986e6986b424ace5de81720e"
  "cgb-acid2.png|https://raw.githubusercontent.com/mattcurrie/cgb-acid2/fa5b7f86d6fb599f79e55169494d981a7af75a31/img/reference.png|9ea9c262c5383353e77d715d021a0f7c5ccbe438f88082cb225756e50c4fdf01"
  # Mealybug Tearoom's PPU tests (MIT): registers changed in the middle of mode 3.
  "mealybug.zip|https://raw.githubusercontent.com/mattcurrie/mealybug-tearoom-tests/70e88fb90b59d19dfbb9c3ac36c64105202bb1f4/mealybug-tearoom-tests.zip|e2fa6ca96ad48bd64d7297fda042db04c15117a730da3bbd590f139e89b150bd"
)

# Mealybug Tearoom's reference screenshots, by path in its repository | SHA-256.
mealybug_expected=(
  "expected/CPU CGB C/m2_win_en_toggle.png|7221dbcf11a0a889ad46abe703f6289239faa198795f1421ac1d1178eabca10d"
  "expected/CPU CGB C/m3_bgp_change.png|49cc69a7cef55c61aac122aa6e9a3ac7e760812d7f88036c9e25502ae40db942"
  "expected/CPU CGB C/m3_bgp_change_sprites.png|7cff02b7af7487069a70be3721e2e9b70ef6a6566e2b601f0f24e2a789c42f0e"
  "expected/CPU CGB C/m3_lcdc_bg_en_change.png|4e4b5bd9d674d499811bc8cec7a6fb8967fdc31b3208a364344ba1f4dfb11afe"
  "expected/CPU CGB C/m3_lcdc_bg_en_change2.png|1061caf96c882c3ba19324c5a32874cbc5f428b461bc75ec143c91d5bbf6dac6"
  "expected/CPU CGB C/m3_lcdc_bg_map_change.png|bc61a4fe232e99b6c0fd636dd7235649eaa1f83aede8ccbf5399509240362c15"
  "expected/CPU CGB C/m3_lcdc_bg_map_change2.png|5ca4ec5121b8870c1219e3e1baccb3a0ba8670c1346acc2221c937e83b3d5a26"
  "expected/CPU CGB C/m3_lcdc_obj_en_change.png|5c0f421050253f718f2bf5dc2832b5121773103d3280d387c15d8c13a16795dd"
  "expected/CPU CGB C/m3_lcdc_obj_en_change_variant.png|f3def400c00cc93d94b51e13279d9a947ffed17d1fc3b4ee3c2d5d4280637ba8"
  "expected/CPU CGB C/m3_lcdc_obj_size_change.png|f315219ce38c0cd206577f9e948225944aacbb38a14ca4c01f047b898d2baabd"
  "expected/CPU CGB C/m3_lcdc_obj_size_change_scx.png|69263d215a439d0cf48a363306b388bc32ff8e0307e817a1813fec1626f0083f"
  "expected/CPU CGB C/m3_lcdc_tile_sel_change.png|9bdb358471878386b8c0c837a03e4e26aee1e856dfa045519c522d4a01b311b2"
  "expected/CPU CGB C/m3_lcdc_tile_sel_change2.png|6f9fcf40a6b6fc54ef2afdc884f216dd8525ae1d6a80c5321c1e5d3a8f2fe0d2"
  "expected/CPU CGB C/m3_lcdc_tile_sel_win_change.png|cb1e1723dc52d0257fabe8dee605406caf33e8da01f6c92d5c15b0104f7c5a1f"
  "expected/CPU CGB C/m3_lcdc_tile_sel_win_change2.png|28f93e5fc53046a6a0d6d86fa3e0cdb804f306d7cc6468f10d9ccbd728fa04f5"
  "expected/CPU CGB C/m3_lcdc_win_en_change_multiple.png|215628a9de9e2ef62fc63106e027098b922ae297b901781523aeac9cd113d5e3"
  "expected/CPU CGB C/m3_lcdc_win_en_change_multiple_wx.png|3f0d4c1721e8260b32deafc5efaf28ed20617931971265f9742390526a334180"
  "expected/CPU CGB C/m3_lcdc_win_map_change.png|e56c3e8abec587b89c517826d7d5dbc1ce0b6166b767ea7abd0622e8510fc23b"
  "expected/CPU CGB C/m3_lcdc_win_map_change2.png|9511cffde950aacb5c56705f320397c5d178dc6cfaaf48de2915e034a21e9a2f"
  "expected/CPU CGB C/m3_obp0_change.png|190c65c2c5706b2a67c47b05f866301da017a4cdc91f8dbe9081838ed6897c6d"
  "expected/CPU CGB C/m3_scx_high_5_bits.png|087e0ca7063f0cacd48af47a76e1df7393289144c8ff9b69e11a20f1c863a4b5"
  "expected/CPU CGB C/m3_scx_high_5_bits_change2.png|da5da205bc5c7af21f9d91f3d6130d57f47dc5d4375491e4af969d2477895d40"
  "expected/CPU CGB C/m3_scx_low_3_bits.png|e5f767b601c526bce214ee080cfd31ccf7e4d3a140f91db2a846f34f539e373c"
  "expected/CPU CGB C/m3_scy_change.png|c9919bf442896c0d233ed5c97761ee1a72693e0caa9f67d416e086692c3fdd4f"
  "expected/CPU CGB C/m3_scy_change2.png|f2f37f6e9e2508dd4ab762cf7fda29162fd93c87bf2ba16b3fd689cd13ef12af"
  "expected/CPU CGB C/m3_window_timing.png|e98da2850a6f51dccc2e8dbd678c7e6e31efe7f241ccbf3e65acd28c305e71eb"
  "expected/CPU CGB C/m3_window_timing_wx_0.png|d30c2c8665b952683933525d7b6e4b28c56fdf35ceedf592b0b520b248d0124c"
  "expected/CPU CGB C/m3_wx_4_change.png|3f0d4c1721e8260b32deafc5efaf28ed20617931971265f9742390526a334180"
  "expected/CPU CGB C/m3_wx_4_change_sprites.png|45a9eafca1e9cce7e3a8ddca84358f8e4ea4457abb52de489d275d085567d395"
  "expected/CPU CGB C/m3_wx_5_change.png|3f0d4c1721e8260b32deafc5efaf28ed20617931971265f9742390526a334180"
  "expected/CPU CGB C/m3_wx_6_change.png|3f0d4c1721e8260b32deafc5efaf28ed20617931971265f9742390526a334180"
  "expected/CPU CGB D/m2_win_en_toggle.png|e58a920ffefa7d4a865e1b94134f1c908e9414d6d465100b1eca3d70205288dd"
  "expected/CPU CGB D/m3_bgp_change.png|777f0d2c6a8af51d9565277a839735f434684a9e99132630a27ae0822a884ab9"
  "expected/CPU CGB D/m3_bgp_change_sprites.png|7888b0d4cb9d20e27c99dd6ed158a080ee3562ec8c31e3cf1f2b1d8404462ff5"
  "expected/CPU CGB D/m3_lcdc_bg_en_change.png|c253f2826d5bb75aab26c763d1974bd607c68599336ec2733a059652129460be"
  "expected/CPU CGB D/m3_lcdc_bg_map_change.png|843623097d8e7324dedf287df437abfa376e1a3c344fb1bf5b8a0b0364e519fc"
  "expected/CPU CGB D/m3_lcdc_obj_en_change.png|9e64e8e79cf40361218921f5f16c0b271f8e97eb89a797cc8667e593cb246e31"
  "expected/CPU CGB D/m3_lcdc_obj_en_change_variant.png|2588f66e204610319c22bec693290fdef8b396a4439c496c12fd5d3fb3e384cd"
  "expected/CPU CGB D/m3_lcdc_obj_size_change.png|6b8ac0eb0a348188e1e47712cb59ac9a4e307d22e4e0daf6ffffae336be124dd"
  "expected/CPU CGB D/m3_lcdc_obj_size_change_scx.png|33f1bd1ca1ef875e1f0509fee793dfe68c0ad878afa748e23d3c3e45d8a70b21"
  "expected/CPU CGB D/m3_lcdc_tile_sel_change.png|9bdb358471878386b8c0c837a03e4e26aee1e856dfa045519c522d4a01b311b2"
  "expected/CPU CGB D/m3_lcdc_tile_sel_win_change.png|cb1e1723dc52d0257fabe8dee605406caf33e8da01f6c92d5c15b0104f7c5a1f"
  "expected/CPU CGB D/m3_lcdc_win_en_change_multiple.png|16d83832474e85514de7f9fb2e293318aa08fd80af654a3180a0eda3f2cbbf02"
  "expected/CPU CGB D/m3_lcdc_win_en_change_multiple_wx.png|3f0d4c1721e8260b32deafc5efaf28ed20617931971265f9742390526a334180"
  "expected/CPU CGB D/m3_lcdc_win_map_change.png|aeb5d6907a86442bf08f091e6bb6f6f057a6622396cceb615b9fea1a0057ba03"
  "expected/CPU CGB D/m3_obp0_change.png|c2f8a4038e6986c94f76e7ca0a47eff93cf7795263e07f31eb7c2a6b554c7cad"
  "expected/CPU CGB D/m3_scx_high_5_bits.png|98e73abc9142e9b4accaae519b4b7b304639f86181fa5a229ee8cba5074ff21e"
  "expected/CPU CGB D/m3_scx_low_3_bits.png|444d3aac3c048d6ad61500f2d04aa8b37760df8ddc0ea1b48e78a499629f21d8"
  "expected/CPU CGB D/m3_scy_change.png|e3614fb88df253c5852cbbf8c7b471f000a17e3c476965c9c300efe5dba3f855"
  "expected/CPU CGB D/m3_window_timing.png|48b77b31f8553f6615e3fb1e52c5249d0a5d4b981e5a057e68543a387f863cd3"
  "expected/CPU CGB D/m3_window_timing_wx_0.png|aa28fc2adfddc844e4825b15318ac562af968f84bb44e51b39779f5111055344"
  "expected/CPU CGB D/m3_wx_4_change.png|3f0d4c1721e8260b32deafc5efaf28ed20617931971265f9742390526a334180"
  "expected/CPU CGB D/m3_wx_4_change_sprites.png|d4759c11e1c9c476a45cde2c135416f51415c8d2a343d0488eb162571bfcc0e0"
  "expected/CPU CGB D/m3_wx_5_change.png|3f0d4c1721e8260b32deafc5efaf28ed20617931971265f9742390526a334180"
  "expected/CPU CGB D/m3_wx_6_change.png|3f0d4c1721e8260b32deafc5efaf28ed20617931971265f9742390526a334180"
  "expected/DMG-CPU B/m3_lcdc_bg_en_change.png|c53832ef4e15107a51a162ea7bbbb2a772b42c7ae615096360c31f12af346283"
  "expected/DMG-CPU B/m3_lcdc_win_en_change_multiple_wx.png|710e26839ba70c1b8dab284c26c128b1ea7c9bddb0d89af87c5f116d14509423"
  "expected/DMG-blob/m2_win_en_toggle.png|b3125f1cfedaa0dd0ff8f02b9b44acf2343af9154d05dfd8788b98a0fc153935"
  "expected/DMG-blob/m3_bgp_change.png|c46133683a51f6eed3c79deb99cb0aa516f147918276c73f335c2b7d5d821f98"
  "expected/DMG-blob/m3_bgp_change_sprites.png|7ad05d59b3d03a27ee4efa6a3ad614f00d2a2652f7dd188a6ecde2cfcbd0b4e0"
  "expected/DMG-blob/m3_lcdc_bg_en_change.png|576d75d0b2af8c8e5d86411433a908386ad09cceed62aa59e17e3eac8a687f0a"
  "expected/DMG-blob/m3_lcdc_bg_map_change.png|50f379acec62f7f9cb77a8c9501804405066b51cba8a1fb3b0c716c35d0eab61"
  "expected/DMG-blob/m3_lcdc_obj_en_change.png|fe1ef8c9d8f88fa5c1e0a259a356fb457931ded8a89743a25947f866bb88e405"
  "expected/DMG-blob/m3_lcdc_obj_en_change_variant.png|2ebd7776d32f331057e97676cd9e660541c436a1dfdfc12e01eadd9c43e0259f"
  "expected/DMG-blob/m3_lcdc_obj_size_change.png|3baa299b931912bd5b7869d83eba02de8d1c996e6fa76793c66fa787748384f9"
  "expected/DMG-blob/m3_lcdc_obj_size_change_scx.png|a32dcd889e89623fc6225f1044043bddec22be533626517ad0d2cb2f3447f11a"
  "expected/DMG-blob/m3_lcdc_tile_sel_change.png|89a93cff7409b0b884a4549c4eceb2b246a68e10e0f70a3429842001b9577dd9"
  "expected/DMG-blob/m3_lcdc_tile_sel_win_change.png|4a153db0fbec785a92f0f96a8773e6b55e19ece839e2e45ce0bba081cf0d8a81"
  "expected/DMG-blob/m3_lcdc_win_en_change_multiple.png|319c45421dd1264933a48e43bc4181994683a81d4d8a5013af9890e2e8d08428"
  "expected/DMG-blob/m3_lcdc_win_en_change_multiple_wx.png|93f32c3f5b0ee75d602b3df78fc1c4f172548f2ed36b22d566aa6f5ac870b1c3"
  "expected/DMG-blob/m3_lcdc_win_map_change.png|ce22248c5d9e7b519cd8493564a7cbdf874385f8711072029e05e927659821cd"
  "expected/DMG-blob/m3_obp0_change.png|5f548ccd0a0e1e979911f00184575f64742e66a601a5f2f9fd814757c62b738a"
  "expected/DMG-blob/m3_scx_high_5_bits.png|21750dfddb16dbbc084032f5361a82782685441eaca93bf67249049bb14b3a1b"
  "expected/DMG-blob/m3_scx_low_3_bits.png|a05cd516b63ee547f6a8fa373bdecf46308baa5806be7f55f3eba207c3c03d21"
  "expected/DMG-blob/m3_scy_change.png|ee06038412da1d8a28dc0913d98c6b7185b13fcebdaabeca7d7f1ff67224aacb"
  "expected/DMG-blob/m3_window_timing.png|1a6a63d4978492258bcaaadba2820a4805980ae785a59b1888f088caa163b171"
  "expected/DMG-blob/m3_window_timing_wx_0.png|12d9d8d6124ec45524b8d0e5b5745c5f5481feea9080d557c9a182132538c869"
  "expected/DMG-blob/m3_wx_4_change.png|dc777d9d941414cdf572c4bf765e055b55602a2968969fdd9cc28e706bb67ad5"
  "expected/DMG-blob/m3_wx_4_change_sprites.png|3f1e14d890041162df8b8f30c74f6a9423fc3f8d01aec3d5bb7527a9082f910c"
  "expected/DMG-blob/m3_wx_5_change.png|52e0cc029618912c1f6bb6eb11ea18283c5877d4a4f3adc0b11f926fd34fe4f6"
  "expected/DMG-blob/m3_wx_6_change.png|fb81b02805dd00dbc3bcdc8f568680d1785d38472a6156336b050103adecf19a"
)

sha256() {
  if command -v sha256sum >/dev/null; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi
}

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
for entry in "${files[@]}"; do
  IFS='|' read -r name url want <<<"$entry"
  echo "fetching $name"
  curl -fsSL -o "$tmp/$name" "$url"
  got=$(sha256 "$tmp/$name")
  if [ "$got" != "$want" ]; then
    echo "$name: SHA-256 is $got, expected $want; not using it" >&2
    exit 1
  fi
done
for entry in "${mealybug_expected[@]}"; do
  IFS='|' read -r path want <<<"$entry"
  mkdir -p "$tmp/mealybug-ref/$(dirname "$path")"
  curl -fsSL -o "$tmp/mealybug-ref/$path" "https://raw.githubusercontent.com/mattcurrie/mealybug-tearoom-tests/70e88fb90b59d19dfbb9c3ac36c64105202bb1f4/${path// /%20}"
  got=$(sha256 "$tmp/mealybug-ref/$path")
  if [ "$got" != "$want" ]; then
    echo "$path: SHA-256 is $got, expected $want; not using it" >&2
    exit 1
  fi
done
echo "fetched Mealybug Tearoom's ${#mealybug_expected[@]} reference screenshots"

mkdir -p "$dest"
dest=$(cd "$dest" && pwd)
rm -rf "$dest/blargg" "$dest/mooneye" "$dest/acid2" "$dest/mealybug"
mkdir -p "$dest/blargg" "$dest/mooneye" "$dest/acid2" "$dest/mealybug"
# Each archive has one top folder; drop it.
unzip -q "$tmp/blargg.zip" -d "$tmp/blargg"
cp -R "$tmp"/blargg/*/. "$dest/blargg/"
unzip -q "$tmp/mooneye.zip" -d "$tmp/mooneye"
cp -R "$tmp"/mooneye/*/. "$dest/mooneye/"
cp "$tmp"/dmg-acid2.gb "$tmp"/dmg-acid2.png "$tmp"/cgb-acid2.gbc "$tmp"/cgb-acid2.png "$dest/acid2/"
# Mealybug Tearoom: the ROMs, with expected/<model>/<test>.png beside them.
unzip -q "$tmp/mealybug.zip" -d "$dest/mealybug"
cp -R "$tmp/mealybug-ref/expected" "$dest/mealybug/"
echo "test ROMs in $dest"
