# Game Boy Advance compatibility

Games checked against the Game Boy Advance core, on 2026-12-25: the 1,543
games of one library, each started on the handheld's BIOS and on Tessera's
own. Three have a known issue.

**How they were checked.** Each game ran for 1,500 frames (25 seconds)
without the app, with Start and A pressed in turn. A game passes when its
picture has more than two colors or is still changing at the end, and a
save state made on the way plays on to the same picture, sound and memory
300 frames later. On the handheld's BIOS all 1,543 pass; on Tessera's
own, 1,540. Every save state replayed. Of the 1,181 games with a save
chip, about 735 wrote a save in that time.

About 45 pictures were looked over by eye on an earlier run, twenty well
known games among them, and were right. A handful have been played in the
app, on Windows and on a handheld with a Snapdragon 865, where four games
measured took 1.8 to 4.3 ms a frame.

**What that doesn't show:** a problem later in a game, or one only a player
would notice. No game has been played through, and the games that link
haven't been played linked by hand. If you find a problem, please open an
issue with the game and where it happens.

Whether the hardware is emulated exactly is measured with test ROMs: see
[the Game Boy Advance's test ROMs](test-roms.md).

## Known issues

| Game | What happens |
|---|---|
| Cyberdrive Zoids: Kijuu no Senshi Hyuu (Japan) | Doesn't start without the handheld's BIOS: it uses the BIOS's own sound driver, which Tessera's BIOS doesn't have. Plays with `gba_bios.bin` |
| Saibara Rieko no Dendou Mahjong (Japan) | The same |
| Daigassou! Band-Brothers: Request Selection (Japan) | Shows nothing. It's an expansion cartridge for a Nintendo DS game, with no program for this handheld: the handheld's BIOS stops at its own logo |

## Games played in the app

Briefly, each on Windows or a handheld:

- Kirby: Nightmare in Dream Land
- Ecks vs. Sever
- Earthworm Jim
