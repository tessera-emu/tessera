# Satellaview plan

Agreed 2026-12-27. Steps 0, 1 and 3 are done, step 2 but for its
comparison with bsnes, and step 4 but for a look at its setting in the
app (a cartridge with a slot reads the pack chosen for it): the BS-X cartridge's file starts in the town, and
a download starts straight in, as that cartridge leaves the machine on
starting it; a script, which only the town can run, starts in the town.
Of the library's 300, 285 show moving pictures and the other 15 are
accounted for. A download needs the BS-X cartridge's file, as a chip's
game needs the chip's.

**Goal:** the Satellaview's downloads play in the
[Super Nintendo core](README.md): a game kept on a memory pack starts from
the library, the BS-X cartridge's town can be walked, and a cartridge with
a slot sees the pack put in it.

**What it was.** An add-on for the Super Famicom, sold in Japan from 1995:
a unit under the console that took data from a satellite, the BS-X
cartridge that showed it as a town to walk about, and memory packs of
flash memory that downloads were kept on. A handful of ordinary cartridges
had a slot for a pack too. The broadcasts ended in 2000; what is left is
what players had on their packs.

## What proves it

| Question | Passes when |
|---|---|
| Is the pack right? | The flash chip answers each of its commands as bsnes's does, by unit tests written from its source, and a pack written to and erased by the BS-X cartridge reads back the same |
| Is the BS-X cartridge right? | It starts into its town and is the same as bsnes on every frame, with a pack in its slot and without |
| Do the downloads play? | Every file in a library of 300 starts without the app, and a list of what each does is kept. Each that starts from the town in bsnes shows the same picture here when started straight |
| Do the slotted cartridges see a pack? | Each cartridge with a slot is run with a data pack made for it, against bsnes |
| Is it deterministic? | Save states replay to the same picture, sound and memory, as the rest of the core's do |

## Decisions

Decided 2026-12-27.

| # | Question | Decided |
|---|---|---|
| 1 | How does a download start? | Straight in: the machine is set as the BS-X cartridge leaves it when it starts a pack, and the game runs. The town is its own entry in the library when the BS-X file is in the [`bios` folder](../../guide/files.md). The straight start is held to the real one: the same game started from the town, here and in bsnes |
| 2 | The satellite's data? | A satellite that tells the time and nothing else: the base unit's two streams carry the list of channels and the time, as transmissions in the broadcast's own form, and every other channel is silent. The clock starts at 18:00 when a game does and goes at the game's pace. The data files other emulators feed the town are in Not yet |
| 3 | A pack in a cartridge's slot? | A **Memory pack** setting for each game with a slot, listing the packs in the `satellaview` folder. Empty by default |
| 4 | Where in the library? | A system of its own, Satellaview, from ES-DE's `satellaview` folder, played by the Super Nintendo core, as the Famicom Disk System is by the NES's |
| 5 | What a game writes to its pack? | Kept as a save beside the others, the pack's file never changed: a pack is 1 MB of flash, so the save is the whole pack once anything is written |
| 6 | Which BS-X file? | The Japanese cartridge's own, `BS-X.bin` (also found as `Satellaview_BS-X.sfc` and `BS-X BIOS.sfc`), a megabyte. Which copy it is, the cartridge's own or a translation, is told by its hash when step 2 uses it |

## Parts

| Part | Where | Notes |
|---|---|---|
| The pack's header | `systems/snes/src/pack.rs` | A pack's header is its own: the title, which of its blocks are used, how many starts are left, the date, the wiring, and whether it is a SoundLink game. Read in step 0 |
| Memory pack | `systems/snes/src/bsmemory.rs` | Sharp's LH28F800SUT: 16 blocks of 64 KiB, its commands, status and identity, the page buffer, a block's erase taking its time. Mask-ROM packs, which only read. After bsnes's |
| BS-X cartridge | `systems/snes/src/mcc.rs` | The MCC, which wires the cartridge's ROM, its 512 KiB of PSRAM and the pack to the console by switches a program sets and then commits together; and the cartridge's save memory |
| Base unit | `systems/snes/src/satellaview.rs` | The registers at `$2188` to `$219F`: two streams with their queues, the list of channels on `$0124`, and the time on the channel the list names |
| Slotted cartridges | `systems/snes/src/cart.rs` | Three kinds of board: LoROM and HiROM with a slot, and the SA-1 with one. The LoROM one's ROM wiring is in already |

## Steps

Each step ends with something that can be checked.

### 0. Groundwork

- [x] `.bs` files and the `satellaview` folder in the loader, as a system
  of its own on the Super Nintendo core, with its icon and its place in
  the skins (2026-12-27)
- [x] A pack's header read (`systems/snes/src/pack.rs`, 2026-12-27), and
  a library of 300 files read against it with the `bs_library` example:
  [what it holds](#the-library-it-was-read-against)
- [x] The BS-X file known to the app by name and size (2026-12-27)
- [x] Starting a download says it can't be played yet (2026-12-27)

**Done when:** Satellaview downloads show in the library with their
titles.

### 1. The memory pack

- [x] The flash chip and the mask-ROM pack (`systems/snes/src/bsmemory.rs`,
  2026-12-27), after bsnes's: every command it answers, the three status
  registers, the two page buffers, locks, and a block's erase taking 300
  ms from the chip's next look. A file shorter than a megabyte (32 of the
  library's 300) is taken as the front of a pack and filled out with
  erased memory; bsnes takes only whole ones
- [x] What's written kept as a save, and given back: the pack's memory,
  then each block's count of erasures and its lock. In a save state the
  memory is kept only once it differs from the file's. Giving the save
  to the app is for step 2, when a cartridge holds the pack
- [ ] Which packs were plain ROM: nothing in a file says, and bsnes knows
  them from a list

**Done when:** the unit tests pass. They do: sixteen, each a behavior
read from bsnes's source.

### 2. The BS-X cartridge

- [x] The MCC, the PSRAM and the save memory (`systems/snes/src/mcc.rs`,
  2026-12-27), after bsnes's. The cartridge is known by its code, `ZBSJ`.
  A save is the cartridge's 32 KiB, then the pack's if it was written to
- [x] The base unit's registers (`systems/snes/src/satellaview.rs`,
  2026-12-27), after bsnes's
- [x] The base unit's streams, the list of channels and the time
  (2026-12-27), as nocash's *fullsnes* gives them. bsnes answers for the
  time at one register whatever is asked; the unit's own way is a queue
  for each of two channels, and games use it. The first *BS Zelda* asks
  the BS-X program where the time is (1.1.0.8 in the list of channels),
  tunes the second stream there and reads the packet; with no list it
  tunes to `$AAEE`, where nothing is, and Link never leaves the cave.
  Now the list is on `$0124`, three units long, and names one channel
  for the time under both the names games ask by. The BS-X program
  reads the list as its town opens; a straight start doesn't get that
  far, so the list is put where the program keeps it (`$7E:9BEC`)
- [x] The broadcast's clock (2026-12-27): 18:00 on the day, from the
  first thing the unit is asked, and a second for every 60 pictures, so
  that a game goes the same way each time and a save state holds the
  time. Found by trying: *BS F-Zero Grand Prix 2 - Dai-1-shuu* takes
  entries only in the 18:00 hour and was racing by 18:08; the first
  *BS Zelda* shows its opening before 18:00 and lets go of Link at
  18:07. The day of the week is 1 for Monday, which *fullsnes* guesses
  and nothing here has tested
- [x] A choice of when that clock starts, the Broadcast clock setting
  (2026-12-28). By itself it is 18:06:30 for the seven *BS Zelda*
  episodes, known by a title that begins `BS ZELDA`: held still for seven
  minutes, the game looked broken to its first player here. Started at
  18:54 the first episode ends by 18:57, with a picture of the town.
  Outside the 18:00 hour it goes by the minute, or so it seems: at 12:00
  Link is held, at 19:30 he isn't. *Inishie no Sekiban* counts from its
  own start
- [x] A download waits for the BS-X cartridge's file, and goes in its
  slot when the file is found (2026-12-27). Each download keeps a save of
  its own, so the town asks for a name again with each
- [ ] The town, against bsnes frame for frame, with a pack and without
- [x] A download started from the town's menu by hand (2026-12-27): past
  the name and into the house, whose menu has the pack; *BS F-Zero Grand
  Prix 2 - Practice* loads from there and gets to choosing a machine

**Done when:** the town is bsnes's on every frame, and a pack starts from
it.

### 3. Straight in

- [x] The machine as the BS-X cartridge leaves it (2026-12-27), read from
  the cartridge's own program starting downloads from the house's menu
  (`crates/loader/examples/bsx_trace.rs`). It is the same for every
  download:
  - the board: for one that runs where it is, the cartridge's ROM
    switched out, the memory at `$60` and `$70`, the pack closed to
    writes; for one that is copied, its own blocks one after another in
    the memory, the memory under both halves, the pack open to writes;
    either laid out as the download's header says
  - the processor at the download's start in bank `$80`, in native mode
    with an 8-bit accumulator, 16-bit index registers and interrupts held
    off; A `5A80`, X `FFFF`, Y 0, the stack at `1E7C`, the data bank `$80`
  - the sound chip waiting for a program, interrupts off
  - the save memory and the console's memory as the cartridge's program
    has them: it leaves routines in the first that downloads call
- [x] How a straight start gets there (2026-12-27): the cartridge's
  program runs unseen for 180 frames, to its first picture; then a
  freshly powered console is given that run's save memory, console
  memory and sound chip, and the board and processor are set as above.
  Three simpler ways were tried and each lost some downloads: a fresh
  console alone (30 show nothing, for want of the routines in the save
  memory); with the save memory and console memory but a fresh sound
  chip (one waits on the sound chip for ever); and the console the
  program ran on, carried on with (three run off into nothing, the
  picture and interrupt registers at the program's first picture not
  being what it has them as on starting a download)
- [x] A script starts in the town (2026-12-27), with the pack in the slot
  to pick from the house's menu: the cartridge's program runs a script
  itself and never hands over to it. 13 of the library are scripts, the
  magazines among them
- [x] Each kind of pack started straight shows what it shows started from
  the town (2026-12-27), over 1,500 frames: all of them for *BS F-Zero
  Grand Prix 2 - Practice* and *Wild Guns* (LoROM, in place), *Kirby no
  Omochabako - Arrange Ball* (LoROM, copied), *Chrono Trigger - Jet Bike
  Special* (HiROM, copied) and a pack of two downloads; 1,499 for
  *Konae-chan no Dokidoki Penguin Kazoku*; 1,335 for *Super Bombliss*, a
  SoundLink game; 1,113 for *Jissen Pachi-Slot Hisshouhou! Twin* (HiROM,
  in place). Where the last two part hasn't been looked into
- [x] The whole library swept (`crates/loader/examples/bs_sweep.rs`,
  2026-12-27): of 300, 285 show moving pictures in their first 1,500
  frames (13 of them the town, for a script), 2 more had shown them and
  were between screens, and 13 show nothing. It was 282 and 16 until
  the satellite told the time
- [x] The ones that show nothing, each started from the town too
  (2026-12-27):
  - 11 are data and not programs, which the town doesn't start either:
    *Organic Stone - Honpen*, *Ryouma de Yuku* (two), *Sound Novel
    Tsukuru Data*, *Zapping Gekijou*, *RPG Tsukuru 2*, *Sound Novel 1*,
    *SD Gundam G Next* (two) and *Same Game* (two). The last four are for
    a cartridge with a slot, which is step 4
  - one, a *Kodomo Chousadan Mighty Pockets*, shows nothing started from
    the town either, frame for frame: a SoundLink game with nothing in
    the air
  - the other *Mighty Pockets* has its starts used up, so the town
    refuses it and there is nothing to compare with. The three weeks of
    *BS Fuurai no Shiren - Surara o Sukue* were here too, and waited
    for the time: with it they show their pictures
- [ ] The first download of a pack is the one started: 35 packs hold more
- [ ] A download whose starts are used up starts all the same (103 of
  them): the town refuses those, so there is nothing to compare with

**Done when:** every download starts, or is listed with its reason.

### 4. Cartridges with a slot

- [x] The three boards with a slot (2026-12-27), known by a game code of
  `Z`, two letters and `J`:
  - LoROM: the pack at `$C0-$EF` in banks of 32 KiB, as the board has
    its ROM. bsnes has it end to end there, and with that *Sound Novel
    Tsukuru* says no pack is in: it looks for each block's header at
    `$C0:FFDA`, `$C4:FFDA` and on
  - HiROM: the pack end to end, over `$20-$3F:8000-FFFF` and at
    `$60-$7D`, in both halves
  - the SA-1's: the pack is the megabytes its bank registers call 4 to
    7, read only
  - on the first two the game can write to the pack; what it writes is
    kept with the save, and is in a state
- [x] A pack goes in through the system's own slot (`System::slot`,
  `System::set_slot`, and `fill_slot` in the loader), and the game starts
  again (2026-12-27). `headless --pack` does it
- [x] Each slotted cartridge of the library with a pack made for it
  (2026-12-27), 7 cartridges and packs for 4 of them:
  - *Sound Novel Tsukuru* with *Organic Stone - Honpen*: its Memory Pack
    screen opens and counts 7 blocks free, where with no pack it says the
    pack isn't in properly
  - *RPG Tsukuru 2* with its data pack: asks the pack what it is, then
    reads half a megabyte of it
  - *Same Game* with *Chara Cassette*: asks the pack what it is, then
    reads its header and its data
  - *SD Gundam G Next* (SA-1) with *Unit & Map Collection*: reads the
    pack's header, switches the pack in and reads its data
  - *Derby Stallion 96* never touched its slot in the menus pressed
    through; *Joushou Mahjong Tenpai* and *Itoi Shigesato no Bass Tsuri
    No. 1* have no pack in the library
- [ ] What each of those games then shows of its pack, by someone who can
  read its menus
- [x] The Memory pack setting (2026-12-27): a row on the settings page
  of a game whose cartridge has a slot, while it is played, stepping
  through the library's Satellaview games and "None". It is the game's
  own (`[games."snes/<game>"] memory_pack`, the file's name) and the pack goes
  in the next time the game starts. Seen in the desktop app's log to put
  *Organic Stone - Honpen* in *Sound Novel Tsukuru*'s slot at the start
- [ ] The row itself looked at and stepped in the app, on a desktop and a
  handheld
- [ ] What a game wrote to a pack is kept with the game's save, whichever
  pack is in: it should go with the pack it was written to
- [ ] Against bsnes

**Done when:** each data pack in the library is seen by its game.

### 5. In the app, and the pages

- [x] Started in the desktop app (2026-12-27): *BS F-Zero Grand Prix 2 -
  Practice* from a library's `satellaview` folder, with the BS-X file
  found in the BIOS folder; without the file it isn't started and says it
  needs `BS-X.bin`. By the app's log: nobody was at the screen
- [x] Started in the app on a handheld (2026-12-27): its library lists
  the 300 downloads of the `satellaview` folder, and *BS F-Zero Grand
  Prix 2 - Dai-1-shuu* runs at full speed with the BS-X file found in the
  BIOS folder, as far as the screen where it takes entries
- [ ] Played by hand, on a desktop and a handheld, and listened to
- [x] The player's page (2026-12-27): [Satellaview](../../guide/super-nintendo.md#satellaview).
  The games list is step 3's, above

**Done when:** the pages are written and the roadmap says playable.

## The library it was read against

300 files, each a memory pack as it was dumped, 2026-12-27:

| | |
|---|---|
| Header found, checksum right | All 300 |
| Size | 268 of 1 MB, 27 of 512 KiB, 3 of 256 KiB and 2 of 128 KiB |
| Downloads in a pack | 265 packs hold one, 31 two, and four hold three, four or seven: 344 in all |
| Wiring, of the first in each pack | 204 LoROM, 96 HiROM |
| Runs from | 213 from the pack, 87 copied to the BS-X cartridge's memory first |
| SoundLink | 158 |
| Starts | 134 unlimited, 63 with some left, 103 used up |
| A script for the BS-X cartridge, not a program | 13 |
| Title in Shift-JIS, so the file's name is shown | 186 |

What that taught: a pack holds as many downloads as fit, each with a
header in its own first block and a checksum over its own blocks, which
needn't be next to each other. Read as one file, 52 of the 300 seemed to
have a wrong checksum. And a third of the files are of downloads whose
starts are used up, which the BS-X cartridge would refuse: step 3 has to
start them all the same.

## Not yet

- The satellite's data: the town's shops, news and downloads, from the
  data files other emulators read (`BSX0120-0.bin` and the like).
- *Inishie no Sekiban*'s missing graphics: its four episodes run with
  black rooms (the first background's map holds only the blank tile). A
  [fan's account](https://note.com/soundlink_games/n/nc6a961776d56?hl=en)
  says the data came apart from the download, to the cartridge's memory.
- SoundLink's voices and music, which came by radio beside the data and
  were never kept. Those games run without them where they run at all.
- The prototype packs of 2 and 4 MB, which were never sold.

## References

- **Hardware:** [fullsnes](https://problemkaputt.de/fullsnes.htm), and
  the [SNESdev wiki](https://snes.nesdev.org/wiki/)
- **Code that may be ported, credited:**
  [bsnes](https://github.com/bsnes-emu/bsnes) (GPL-3.0): its memory pack,
  MCC and base unit are what this follows
