# Playing PlayStation games

What's particular to the PlayStation: BIOS files, a sharper picture, the
analog sticks, and games on several discs. What the core does and doesn't do
is in [its own page](../systems/psx/README.md), with
[the games checked](../systems/psx/compatibility.md).

## BIOS

You don't need one. Tessera comes with
[OpenBIOS](https://github.com/pcsx-redux/nugget/tree/main/openbios), a free
replacement, and starts games on it. Two games are known not to run on it:
Azure Dreams and Wipeout (both USA).

With a BIOS from your own console, Tessera uses that instead, and shows
Sony's startup. Put it in the [`bios` folder](files.md) under one of
[these names](../systems/psx/README.md#firmware), such as `scph5501.bin` for
the USA. Settings › Folders says whether it was found.

## A sharper picture

Games start out drawn as the console drew them. In Settings › Systems ›
PlayStation:

1. **Resolution** draws 3D at up to 9 times the console's: 3× fills a 720p
   screen, 5× 1080p, 6× 1440p and 9× 4K. If a game slows down, choose less.
2. **Precise geometry (PGXP)** stops polygons shaking. In a few games a thin
   gap can show now and then; turn it off for a game that looks wrong.
3. **Dithering** off smooths the speckled colors.

The last two need a Resolution other than Software.

All three can be set for every game or for one. The page on the core has
[all the options](../systems/psx/README.md#options).

## Analog sticks

The controller starts in digital mode, as Sony's did, and many games turn
the sticks on themselves. If they do nothing, press Analog: 3 on a keyboard,
or Select and the left stick pressed in.

## Games on several discs

Keep a game's discs together, named alike but for `(Disc 1)`, `(Disc 2)`.
The library shows them as one game. When it asks for the next disc, open the
pause menu and change **Disc**.

## European games with copy protection

Some PAL games stop without a `.sbi` file, which holds what disc images
leave out. Put it beside the disc with the same name:
[LibCrypt](../systems/psx/README.md#libcrypt).

## More than two players

Turn on **Multitap** in the PlayStation's settings, in port 1 for most
games, then give each player a controller in the pause menu.
