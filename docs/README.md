# Tessera's docs

What's where, and the standard new documents follow. `tools/check-docs.py`
checks the parts of it a script can, and CI runs it.

## Contents

| Document | What it answers |
|---|---|
| [Roadmap](ROADMAP.md) | What's done, what's next, and what each phase has to reach |

**[guide/](guide/): using Tessera**

| Document | What it answers |
|---|---|
| [Installing](guide/install.md) | Which file to download, and the first start |
| [What Tessera needs](guide/requirements.md) | Supported operating systems, and the hardware and BIOS files each system needs |
| [Getting started](guide/getting-started.md) | Adding games, the library, the window, cheats |
| [Controls](guide/controls.md) | Keys, controllers and touch controls |
| [Which systems](guide/roadmap.md) | What Tessera plays, what's coming, and in what order |
| [Game Boy](guide/game-boy.md) | What it does with Game Boy games, and how accurate it is |
| [PlayStation](guide/playstation.md) | The same for the PlayStation, and setting it up |
| [NES and Famicom](guide/nes.md) | The same for the NES, and the Famicom Disk System's BIOS |
| [Game Boy Advance](guide/game-boy-advance.md) | The same for the Game Boy Advance, with or without its BIOS |
| [Super Nintendo](guide/super-nintendo.md) | The same for the Super Nintendo, and the games that need a chip's file |
| [Genesis and Mega Drive](guide/genesis.md) | The same for the Genesis: its controllers, and Sonic & Knuckles |
| [SG-1000](guide/sg-1000.md) | SG-1000 games: what works, and their settings |
| [Master System and Game Gear](guide/master-system.md) | The same for both: their controllers, FM sound and 3-D games |
| [Sega CD and Mega-CD](guide/sega-cd.md) | The same for the Sega CD: its BIOS files, saves and discs |
| [32X](guide/32x.md) | The same for the 32X: its settings and boot ROMs |
| [TurboGrafx-16 and PC Engine](guide/turbografx.md) | The same for its cards: controllers, players and saves |
| [Neo Geo](guide/neo-geo.md) | The same for its cartridges and CDs: the BIOS, coins, controllers and saves |
| [Saves](guide/saves.md) | What Tessera keeps, and moving saves to and from RetroArch |
| [Moving to another device](guide/moving.md) | Taking saves, controls and settings along, or sharing them between devices |
| [Files and folders](guide/files.md) | Where Tessera keeps its files, and finds games and firmware |
| [Skins](guide/skins.md) | Installing a skin, writing one, and the skin contract |
| [Troubleshooting](guide/troubleshooting.md) | What to try, and how to report a problem |

**[systems/](systems/): what Tessera emulates**

| Document | What it answers |
|---|---|
| [Systems](systems/README.md) | Every system Tessera may cover, its folder name, and where it stands |
| [Adding a system](systems/adding-a-system.md) | The checklist for a new core, from first commit to pull request |
| [Game Boy](systems/gb/README.md) | The core's status, options, firmware, design and known gaps |
| [PlayStation](systems/psx/README.md) | The PS1 core's status, options, firmware, design and known gaps |
| [PlayStation plan](systems/psx/plan.md) | How the PS1 core was built, with its measurements, and what's left |
| [Game Boy Advance](systems/gba/README.md) | The GBA core: where it stands |
| [Game Boy Advance plan](systems/gba/plan.md) | How the GBA core was built: what proves it, its features, and the steps |
| [Game Boy Advance test ROMs](systems/gba/test-roms.md) | The suites it's checked against, the results, and the known failures |
| [Game Boy Advance compatibility](systems/gba/compatibility.md) | A library of 1,543 games started, and the known issues |
| [Game Boy Advance saves](systems/gba/saves.md) | Its save file, and what each RetroArch core does differently |
| [Super Nintendo](systems/snes/README.md) | The SNES core: where it stands |
| [Super Nintendo plan](systems/snes/plan.md) | How the SNES core was built: what proves it, its features, and the steps |
| [Super Nintendo test ROMs](systems/snes/test-roms.md) | The suites it's checked against, the results, and the known failures |
| [Super Nintendo compatibility](systems/snes/compatibility.md) | Two libraries started, 359 games set against bsnes, the known issues, and what still differs |
| [Satellaview plan](systems/snes/satellaview.md) | How the Satellaview's downloads play in the SNES core, and what a library of them did |
| [Super Nintendo saves](systems/snes/saves.md) | Its save file, and RetroArch's cores |
| [Genesis and Mega Drive](systems/megadrive/README.md) | The Genesis core: where it stands, and what a library of its games holds |
| [Genesis compatibility](systems/megadrive/compatibility.md) | A library run through it, and what that found |
| [Genesis saves](systems/megadrive/saves.md) | Its save files, and RetroArch's cores |
| [SG-1000](systems/sg-1000/README.md) | The SG-1000 core: where it stands, and how it's built |
| [SG-1000 compatibility](systems/sg-1000/compatibility.md) | A library run through it, and what that found |
| [Master System and Game Gear](systems/mastersystem/README.md) | The core both share: where it stands, and how it's built |
| [Master System compatibility](systems/mastersystem/compatibility.md) | Both libraries run through it, and what that found |
| [Master System saves](systems/mastersystem/saves.md) | Their save files, and RetroArch's cores |
| [Sega CD plan](systems/segacd/plan.md) | How the Sega CD core is being built on the Genesis one: what proves it, the decisions, and the steps |
| [32X plan](systems/sega32x/plan.md) | How the 32X is to be built on the Genesis core: what proves it, the decisions, and the steps |
| [TurboGrafx-16 and PC Engine](systems/pcengine/README.md) | Where the core stands, how its games are told apart, and the library it's built against |
| [TurboGrafx-16 compatibility](systems/pcengine/compatibility.md) | A library of cards run through it, and what that found |
| [TurboGrafx-16 saves](systems/pcengine/saves.md) | Its save file, and RetroArch's cores |
| [TurboGrafx-16 plan](systems/pcengine/plan.md) | How the TurboGrafx-16, PC Engine, SuperGrafx and their CD add-on are to be built: what proves it, the decisions, and the steps |
| [Neo Geo](systems/neogeo/README.md) | Where the core stands, and how its games are told apart |
| [Neo Geo compatibility](systems/neogeo/compatibility.md) | A library of its games run through it, and what that found |
| [Neo Geo plan](systems/neogeo/plan.md) | How the Neo Geo and the Neo Geo CD were built: what proves it, the decisions, and the steps |
| [Genesis plan](systems/megadrive/plan.md) | How the Genesis core will be built, and the Master System, Game Gear and SG-1000 after it: what proves it, the decisions, and the steps |
| [NES](systems/nes/README.md) | The NES core: what plays, its options and how it is built |

**[development/](development/): building and shipping it**

| Document | What it answers |
|---|---|
| [Building](development/building.md) | Requirements, tests, targets, and what's where in the code |
| [Performance](development/performance.md) | The benchmark, and its results over time |
| [Binary size](development/binary-size.md) | What's in the binary, and what shrinks it |
| [Releases](development/releases.md) | Channels, icons, packages and the release workflow |
| [Folders and setup plan](development/folders.md) | One Tessera folder that moves between devices, and the setup page at the first start |
| [Network play plan](development/netplay.md) | Two players on two devices, by address or with a code |
| [Skins repository plan](development/skins-repo.md) | How people will make and share skins, and how each Tessera finds the ones that work on it |

**[design/](design/): how it looks**

| Document | What it answers |
|---|---|
| [Design brief](design/README.md) | What the look had to do, with screenshots from before it |
| [Design hand-off](design/HANDOFF.md) | The chosen look: colors, type, spacing, every screen |
| [Phase 3.6 checklist](design/3.6-checklist.md) | What building it touched, page by page |

**[research/](research/): what was found out before deciding**

| Document | What it answers |
|---|---|
| [GUI toolkits](research/gui-evaluation.md) | Why the app is built on Slint |
| [Heavy systems](research/heavy-systems.md) | What the Xbox 360 and its peers need from Tessera first |
| [Linux handhelds](research/linux-handhelds.md) | What running on Anbernic's and similar devices takes |
| [Box art](research/box-art.md) | Where pictures and videos of games can come from |
| [The NES experiment](research/nes-experiment.md) | What adding a second system showed about shared code |

## Where a new document goes

Ask who it's for:

| Reader | Folder | Kept up to date? |
|---|---|---|
| Someone playing, or writing a skin | `guide/` | Yes, in the pull request that changes what it describes |
| Someone working on one system | `systems/<id>/` | Yes, the same way |
| Someone building or releasing Tessera | `development/` | Yes; measurements are added with their date, not replaced |
| Someone asking why it was decided | `research/` | No: it's a record. Add a dated note if the answer changed |
| Someone drawing or building the interface | `design/` | Until it's built; then the skin is what counts |

Something short about one crate belongs in its code comments instead.

## A system's documents

Each system has a folder named by its ID (its ES-DE folder name, as in
`systems/<id>`). Copy them from [systems/_template](systems/_template/).

| File | Holds | Needed |
|---|---|---|
| `plan.md` | Goal, decisions, steps and risks | Before the first code, for a core that takes more than a pull request or two |
| `README.md` | Status, options, firmware, how it's built, known gaps. The way into the rest | With the crate |
| `test-roms.md` | The suites, how to run them, results and known failures | With the first suite that runs |
| `saves.md` | Its save formats, and what each RetroArch core does differently | With battery saves or memory cards |
| `compatibility.md` | Games checked, how, and what's wrong with them | Before the system counts as done |

Players get a page too, `guide/<system>.md`: what it plays, its features, how
it does in the accuracy tests, and what's not there yet, in words that need
no knowledge of the hardware. [The Game Boy's](guide/game-boy.md) is the
example. When the results in `test-roms.md` or `compatibility.md` change,
change them there.

Once a plan is finished, move what's still true into the README and delete
the plan. Git keeps it.

## Writing one

- **Start with what it's for:** a title, then a sentence or two that tell a
  reader whether they're in the right place.
- **Say how current it is:** plans and research start with their status and
  date ("Draft, 2026-12-15. Nothing here is built yet."). Measurements have a
  date, a commit and a device.
- **One home for each fact.** Link to it from elsewhere instead of repeating
  it. Checklists live in one place too: the roadmap links to
  [Adding a system](systems/adding-a-system.md) rather than copying it.
- **Say what isn't known:** what wasn't tested, and what's a guess.
- **Cite sources,** with the license for code that was ported or tests that
  are run.
- **Names:** lower case with hyphens (`test-roms.md`), dates as 2026-12-15,
  US spelling, lines wrapped at about 80 characters.
- **Pictures** go in `docs/images/`, and show homebrew or test ROMs, never
  commercial games.
- **Add it to the contents above,** or to its system's README.

Check it with:

```sh
python3 tools/check-docs.py
```

## The website

`site/` builds <https://tessera-emu.github.io/tessera/> (Astro and Starlight)
from these same files, so edit them here, never there. For a new page, add it
to `PAGES` in `site/scripts/sync-docs.mjs` and to the sidebar in
`site/astro.config.mjs`; a link to a document that isn't a page goes to
GitHub. The front page is the site's own (`site/src/components/`): its facts
about each system come from the pages in `guide/`, so change both.
`site/released.mjs` turns "Coming soon" into the download buttons. See it
with:

```sh
cd site && pnpm install && pnpm dev
```

`site.yml` builds it on pull requests, and puts main's online.
