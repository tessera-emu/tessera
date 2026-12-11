# Bundled shaders

These RetroArch slang shader presets come with Tessera. They are copied
from [libretro/slang-shaders](https://github.com/libretro/slang-shaders)
at commit `04d615b86b236e391a12306cb5feefc68d408e3c` (2026-12-04), in the
same folders, and keep their authors' copyright and licence notices.

| Preset | Author | Licence |
|---|---|---|
| `handheld/gameboy`, `handheld/gameboy-color-dot-matrix` | Harlequin; Matt Akins | GPL-3.0-or-later |
| `handheld/sameboy-lcd` | Lior Halphon (LIJI32) | MIT (notice in `handheld/shaders/sameboy-lcd.slang`) |
| `handheld/zfast-lcd` | Greg Hogan (SoltanGris42) | GPL-2.0-or-later |
| `crt/zfast-crt` | Greg Hogan (SoltanGris42) | GPL-2.0-or-later |
| `crt/crt-geom` | cgwg, Themaister and DOLLS | GPL-2.0-or-later |
| `crt/crt-lottes` | Timothy Lottes | Public domain |
| `pixel-art-scaling/sharp-shimmerless` | zadpos; Hyllian | Public domain |
| `edge-smoothing/xbrz/xbrz-freescale` | Hyllian, from xBRZ by Zenju | MIT, with xBRZ's GPL-3.0 |
| `edge-smoothing/scalefx/scalefx` | Sp00kyFox | MIT |
| `edge-smoothing/hqx/hq4x` | Maxim Stepin, Cameron Zemek, Jules Blok | LGPL-2.1-or-later |
| `stock.slang`, `interpolation/shaders/bicubic/b-spline-*` (used by the above) | libretro; Hyllian | Public domain; MIT |

One change: `handheld/shaders/gameboy/shader-files/gb-2-dot.slang` uses
`floor` where upstream uses `modf`, which wgpu's shader compiler (naga)
rejects; the two lines are marked.

Tessera writes them into its shaders folder when it starts, and again
when a new version brings a different set, replacing its own earlier
copies. To change one, copy the preset under another name first.
