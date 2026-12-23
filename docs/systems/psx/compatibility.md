# PlayStation compatibility

Games checked against the PlayStation core, from 2026-12-18 to 2026-12-20:
70 games, NTSC and PAL, 2D and 3D, with no known issues.

**How they were checked.** Each game ran headless on its region's BIOS
(`psx_sweep` and `psx_picture`), for 90 seconds or more, with Start and
Cross pressed every two seconds after the logos: enough to reach the
menus, a demo or play. The pictures were looked at, and a game counted
when it kept changing screens and the CPU didn't stop. Those marked
*played* were also played into the game, by hand in the app (on the
desktop or the Retroid Pocket 5) or by a script of presses. Eight of them
ran 1,800 frames with the recompiler in lockstep with the interpreter, on
the desktop and the Retroid, with the same results. Games that stop at a
memory card prompt (Final Fantasy VIII, Resident Evil 2 and 3, Suikoden
II) do so as a console does with a blank card.

**What that doesn't show:** a problem later in a game, or one only a player
would notice. If you find one, please open an issue with the game and where
it happens.

Whether the hardware is emulated exactly is measured with test programs: see
[the PlayStation's test ROMs](test-roms.md).

## Known issues

None in the games below. On OpenBIOS (with no Sony BIOS found), OpenBIOS's
own list names two that don't run: Azure Dreams and Wipeout (USA).

## Games

USA unless marked.

- 007: The World Is Not Enough (*played*)
- Ace Combat 3
- Ape Escape (*played*, with the sticks)
- Armored Core (Europe, and USA v1.1; *played*: the first mission)
- Army Men: Green Rogue
- Blade (*played*)
- Breath of Fire III
- Bushido Blade
- Castlevania: Symphony of the Night (*played*: the prologue)
- Chrono Cross
- Colin McRae Rally
- Crash Bandicoot
- Crash Bandicoot 2
- Crash Bandicoot 3
- Crash Bash (*played*: four players on the multitap)
- Crash Team Racing
- Croc
- Dino Crisis (Europe, LibCrypt; *played*: past its check)
- Driver
- Driver 2 (disc 1)
- Einhänder
- Final Fantasy VII (three discs; *played*: the disc change)
- Final Fantasy VIII
- Final Fantasy IX (Europe, LibCrypt, discs 1 and 2)
- Final Fantasy Tactics
- Gran Turismo (Europe; *played*, and saved to the card)
- Gran Turismo 2
- Jet Moto
- Judge Dredd
- Jumping Flash!
- Legacy of Kain: Soul Reaver
- The Legend of Dragoon
- Medal of Honor
- MediEvil
- Mega Man Legends
- Mega Man X4
- Metal Gear Solid (Europe)
- Metal Slug X
- Need for Speed III
- Oddworld: Abe's Oddysee (Europe)
- Pandemonium!
- PaRappa the Rapper
- Parasite Eve
- Quake II
- R4
- Rayman (*played*)
- Resident Evil
- Resident Evil 2
- Resident Evil 3
- Ridge Racer
- Silent Hill
- Soul Blade (Europe)
- Spyro the Dragon
- Spyro 2 (Europe, LibCrypt)
- Spyro 3
- Street Fighter Alpha 3
- Strider 2
- Suikoden II
- Syphon Filter (Europe)
- Tekken 3 (*played*: two players)
- Tenchu: Stealth Assassins (*played*)
- Tony Hawk's Pro Skater 2
- Twisted Metal 2
- Vagrant Story
- Valkyrie Profile
- Vib-Ribbon (Europe)
- Wild Arms
- Wip3out (Europe, LibCrypt; *played*: a race)
- WipEout
- Xenogears
