# Skins repository plan

2026-12-22. Step 1 is built, the rest isn't. A public repository,
`tessera-emu/skins`, where anyone can submit a skin; the tools to make one
without building Tessera; and later a page in Tessera that lists and installs
them. Each Tessera shows only the skins that work on it.

How skins work today is in [Skins](../guide/skins.md).

Its first two skins are the ones Tessera had built in before 0.4: Midnight
Mosaic, and Midnight Mosaic Library, which opens on every game with a sidebar
(2026-12-28).

## Decided

All on 2026-12-22.

| Question | Decision |
|---|---|
| Where skins live | In our repository, a folder each, by pull request |
| Compatibility | By Tessera's own version: a skin states the one it was made for |
| Kinds | Full skins, and colors-only skins on top of another |
| Categories | Tags, not folders: a skin fits several, and its folder is its identity |
| What a full skin must have | The basics, Settings among them; the rest is listed as missing |
| Building on someone's skin | Yes, on an exact version of it |
| Names | Unique, the folder's and the one shown |
| Several color sets in one skin | Yes, for colors-only skins |
| Who may update a skin | The GitHub accounts it names; after 60 days without an answer, someone else may take it over |
| An author wants theirs gone | It leaves the list, installed copies keep working, the name isn't used again |
| Updates | Never by themselves: Tessera shows there's one, and what's new |
| Order of the list | By name or newest. No ratings or download counts, which need a server or tracking |
| Screens | 1280 x 720 and 640 x 480, or tagged for desktops only |
| Content | The author answers for it. We don't judge taste or artwork, and remove what a rights holder asks us to, and what's harmful or illegal |
| A skin this Tessera can't run | Not listed. If it's in use, the built-in skin takes over and Tessera says why |
| License | Any GPL-compatible one; GPL-3.0-or-later for a skin that starts from the built-in one, as that is |

## Why today's number isn't enough

A skin says `skin-contract: 3`, and the rule is that everything written for 3
keeps working while Tessera is at 3. It doesn't. The built-in skin from
2026-12-12, when v3 began, was tried in 0.1.1, also v3, and doesn't load:

```
skin.slint:374: Unknown property grow in Card
```

The contract covers the names in `App`. It leaves out the rest of what a skin
builds on: the shared files (`design.slint`, `tokens.slint`, `icons.slint`).
Since v3 began, `Card` lost `grow`, and `Theme` lost `safe-x` and `safe-y`.
Nothing noticed.

The number also can't say that something was added. A skin that uses a
property from 0.2 says 3, and so does 0.1, which doesn't have it.

## Versions: Tessera's own

A skin states the Tessera it was made for, `tessera = "0.2"`. There's no
second number to learn. Tessera knows the last version that broke skins, and:

**a skin works when it was made for that version or later, and not for a
Tessera newer than this one.**

Say 0.6 is the first release after 0.1 to break skins:

| Skin made for | Tessera 0.2 | 0.5 | 0.6 | 0.8 |
|---|---|---|---|---|
| 0.1 | Yes | Yes | No | No |
| 0.4 | No | Yes | No | No |
| 0.6 | No | No | Yes | Yes |

A skin made for 0.4 isn't offered to 0.2, as it may use something added since.
If it doesn't, its author can state 0.2 instead: the check says which is the
oldest version it works on.

**What counts** is everything a skin can use: `App`'s properties, callbacks
and structs; the shared files' components, properties, functions and icon
names; the built-in fonts' names; and the Slint language Tessera compiles.

| Change | |
|---|---|
| Something added that skins can do without | Fine in any 0.x release |
| Something removed, renamed or retyped, or a field added to a struct Tessera fills in | Breaks skins: the last breaking version becomes this one |
| Only the look of the built-in skin | Doesn't count |

A new struct field breaks skins because Slint refuses a struct with a field
the skin doesn't declare.

**Fix releases change nothing skins can use,** so skins leave out the third
number: 0.2 means 0.2.0, 0.2.1 and so on. A beta of 0.3 counts as 0.3. 0.1.0
and 0.1.1 have the same skin files, so skins start at 0.1.

### Keeping the promise

The code holds two versions (`skin.rs`): `SKINS_BROKE`, the last that broke
skins, and `SKINS_CHANGED`, the last that changed anything they can use. The
second is there because a build between releases doesn't know its version yet.
`tools/check-skins.py` compares everything skins can use with the last
release:

- something added: it fails until the second is the coming version;
- something removed or changed: it fails until both are.

Every pull request runs it, and the release workflow again with the tag's
version, so a fix release can't change what skins use. Breaking skins is then
a decision made in the pull request, not something found out by a skin author.
It breaks every full skin, so save such changes up and do them together.

`skin-contract` stays at 3 for skins without a `skin.toml`, and goes up with
the next break as well.

## The repository

```
skins/
  oled/
    skin.toml          what it is, for Tessera and the website to show
    skin.slint         a full skin; a colors-only one has no .slint files
    systems/gb.svg     its pictures, if any
    screenshots/       home.png, library.png, pause.png, settings.png
    LICENSE
withdrawn.toml         versions no one should get any more
README.md, CONTRIBUTING.md
```

Every skin is directly in `skins/`. The folder is the skin's ID: lower case
with hyphens, never changed or used again, and the folder it's installed to.
Category folders would make a skin pick one, and moving it would make it
another skin. ES-DE's list of themes (80) and Obsidian's (1,149) are flat too.

### skin.toml

```toml
name = "OLED"
version = "1.2.0"
tessera = "0.2"            # the Tessera it was made for
description = "Black and white, for OLED screens."
license = "GPL-3.0-or-later"
tags = ["oled", "minimal", "high-contrast"]
link = "https://github.com/packetThrower/oled-skin"   # if it has a page
new = "The pause menu shows the time played."

[[authors]]
name = "packetThrower"
github = "packetThrower"
```

- **Tags** come from a fixed list: `oled`, `minimal`, `retro`,
  `high-contrast`, `small-screens`, `console` (looks like one), `desktop-only`
  (not offered on handhelds and phones). The check adds the ones it can see
  for itself: colors only or full, dark, light.
- **What a skin lacks** isn't stated here either: the check finds it.

Tessera reads `skin.toml` for skins put in the folder by hand too. A skin
without one, as today's are, still loads by its `skin-contract` alone.

### Colors-only skins

No Slint: colors by their names in `Theme`, in one or more sets, and pictures
to put behind everything.

```toml
based-on = "default"       # or another skin

[[sets]]
name = "Frost"
dark = { base = "#2E3440", surface = "#3B4252", orange = "#88C0D0" }
light = { base = "#ECEFF4" }

[[sets]]
name = "Aurora"
dark = { base = "#2E3440", orange = "#A3BE8C" }

[background]
picture = "background.jpg"
small = "background-small.jpg"
systems = { gb = "gb.jpg", psx = "psx.jpg" }
```

What a set leaves out stays as it is. Settings lists each set ("Nord ·
Frost"), so three palettes are one skin to keep up, not three. These skins age
well: they hold no layout to go out of date. A color name that's gone is
skipped, with a note in the log.

### Pictures and high resolution

A skin is laid out at 1280 x 720 and scaled up, so its text and shapes are
sharp at 4K by themselves. Pictures can have any size. Tried in 0.1.1 on macOS,
2026-12-22, with the built-in skin and a 3840 x 2160 picture behind it:

| Picture | Loads | Tessera's memory |
|---|---|---|
| None | | 121 MB |
| JPEG | Yes | 233 MB |
| PNG | Yes | 223 MB |
| WebP | No: Slint is built without it | 119 MB |

The file's size doesn't matter there, only its pixels. A handheld with a
1080p screen or less gets the `small` picture, 1920 x 1080 at most.

### Building on another skin

So that someone can add what an author doesn't want to:

```toml
based-on = "oled 1.2.0"
```

- **An exact version.** The other author's next update changes nothing here
  until this one's author moves to it, and tests it.
- **Only the files that change** are in the folder. The list Tessera reads
  (below) names the other skin's files too, at that version, and a file of the
  skin's own takes the place of one with the same path. Tessera installs one
  complete folder and needs to know nothing about the other skin.
- **The first authors are shown** ("Based on OLED by packetThrower"). Licenses
  are GPL-compatible all through, so the combination is allowed; the result
  has the stricter one.
- A skin that's withdrawn or taken off the list stays there for the ones built
  on it, unless it was for a legal reason: then those go too.

**The built-in skin is one file of 3,274 lines**, so building on it means
copying it. Splitting it into one file per screen lets a skin replace only the
pause menu. Tessera's own copy would fill in the rest, as it does for
`tokens.slint` today. Each file's outside then becomes something skins use,
which `tools/check-skins.py` has to cover.

## Making a skin without building Tessera

The released app is all it takes: it compiles skins itself. Tried with 0.1.1:
an edit to `skin.slint` shows within 3 seconds, and a mistake leaves the last
good version up. What's missing:

- **A start:** `tessera --new-skin my-skin [--from oled]` makes a folder that
  works, with `skin.toml` filled in and Tessera's shared files beside it in a
  folder that isn't submitted, so that editors with Slint support can complete
  names and show previews.
- **Reload for every file:** only `skin.slint` is watched now, not what it
  imports, its pictures or `skin.toml`.
- **Mistakes on the screen:** the compiler's message with file and line, over
  the skin. Now it's only in the log.
- **Skin preview:** `tessera --preview-skin my-skin`, and a row in Settings
  where there's no command line. It shows the skin with made-up games,
  players, saves and cheats, and touches nothing of the user's. A key steps
  through every screen, and others change the size (1280 x 720, 4K,
  ultrawide, 640 x 480), the theme, the button names and the touch controls.
  Another saves the screenshots a submission needs.
- **A guide,** "Make your first skin": change a color, then a picture, then a
  screen. The reference stays in [Skins](../guide/skins.md).

The preview is the biggest piece, and helps most: without it an author needs
their own games, two players and a full set of saves to see every screen. Its
made-up games also keep commercial ones out of screenshots.

## Submitting and updating

1. `tessera --new-skin`, and work on it with the preview.
2. `tessera --check-skin my-skin`: the same check the repository runs.
3. Open a pull request.

**A pull request holds one skin** and touches only its folder. An update is
the same, with a higher `version` and what's `new`. The form asks:

- [ ] Tried with a controller, and on which devices
- [ ] I may share everything in it, and I answer for it
- [ ] What it's based on, if anything, is named

A maintainer checks that it works and does no harm, not whether it's good.

### Who's responsible

The repository, the website and Get skins say: *Skins are made by their
authors, not by Tessera, and Tessera isn't responsible for them.* Each has a
link to report one.

That doesn't settle everything. The files are in our repository, so a
copyright complaint reaches us first, whatever the notice says (this isn't
legal advice). We take the skin out when a rights holder asks, and ask
questions later. ScreenScraper takes this on for the pictures it hosts;
ES-DE's list points to repositories the authors own.

Pictures of consoles are fine. Skins rarely need pictures of games: Tessera
gives them the user's own.

## The checks

`tessera --check-skin` does the work, so authors, the repository and Tessera's
installer agree. It **refuses** a skin when:

- `skin.toml` is incomplete, its name or ID is taken, its version didn't go
  up, or the pull request isn't from an account it names;
- it doesn't compile, or warns;
- a full skin lacks one of the basics: library, playing, pause menu, save
  slots, Settings or search;
- it uses something newer than the Tessera it states;
- a file is outside its folder, of an unexpected kind (`.slint`, `.svg`,
  `.png`, `.jpg`, `.ttf`, `.otf`, `.toml`, `.md` and `LICENSE` are expected),
  or all of them are over 25 MB;
- it uses `Platform.open-url`.

It **reports**, without refusing:

- what else the skin lacks ("No player profiles"), which the list shows before
  someone installs it;
- text that's hard to read on its background, in a colors-only skin;
- the memory its pictures take.

It runs on **two Tesseras**: the one the skin states, and the newest that
should still run it. The first catches a skin that says 0.2 and needs 0.3, the
second catches a promise Tessera broke. As `--check-skin` ships in 0.2.0,
that's the oldest the repository accepts skins for.

Pull requests come from strangers, so the job has no secrets and a read-only
token.

### Can a skin do harm?

Less than a plugin, as a Slint file has no way to run programs, use the
network or read a file's text. From reading the compiler (1.19.1), what's
left:

| A skin can | What stops it |
|---|---|
| Open a web page by itself (`Platform.open-url`) | The check refuses it |
| Show a picture from elsewhere on the disk | The check refuses paths outside its folder |
| Hang or crash Tessera | The safe start |
| Have no Settings, or hide them | The check requires them; the way out |
| Show a misleading message | Review |

**Safe start:** if Tessera didn't get through its last start with a skin that
isn't built in, it starts with the built-in one and says so. Without this, a
skin that hangs would lock someone out, on Android most of all.

**A way out:** a skin without a settings screen is never shown one, so today
nothing in Tessera leads back from it. Holding a button combination, or a key
on a keyboard, brings back the built-in skin whatever the skin does. It needs
a way by touch as well.

## The list Tessera reads

On each merge, a job writes `index.json` to the repository's GitHub Pages
site:

```json
{
  "format": 1,
  "skins": [{
    "id": "oled",
    "name": "OLED",
    "authors": ["packetThrower"],
    "description": "Black and white, for OLED screens.",
    "license": "GPL-3.0-or-later",
    "tags": ["full", "dark", "oled", "minimal", "high-contrast"],
    "added": "2027-01-10",
    "versions": [
      { "version": "2.0.0", "tessera": "0.6", "date": "2027-06-01",
        "new": "Works on Tessera 0.6.", "lacks": ["player profiles"],
        "bytes": 412345, "files": [
          { "path": "skin.slint", "from": "skins/oled/skin.slint",
            "commit": "…", "bytes": 91234, "sha256": "…" }] },
      { "version": "1.2.0", "tessera": "0.2", "files": [] }
    ]
  }]
}
```

**It holds every version, not just the newest.** Tessera offers the newest one
it can run. When a skin moves to 0.6, people on an older Tessera still get
1.2.0. The job finds the versions in the repository's history, so there's
nothing to keep by hand.

Files come from GitHub at their commit, as shaders do now (`shader_get.rs`),
and each must match its `sha256`. There are no archives to build or unpack. A
version in `withdrawn.toml` is left out of the list.

`format` is for the list itself: a Tessera that doesn't know the number says
to update instead of guessing.

## In Tessera

**Settings › General › Get skins**, built like Get shaders: a list with a
picture, the author and what it is, by name or newest, narrowed by tag, with a
"New" mark for a month. A skin's own page has its pictures, what it lacks, its
size and license, what it's based on, and Install. Only skins that work are
there. An installed one shows Update when there's a newer version that works,
with what's new, and can be removed.

- Tessera asks for the list only when the page is opened, not at each start.
- A new version is written to a temporary folder, checked, then swapped in: a
  broken download never replaces a working skin.
- A folder with the same name that Tessera didn't install is left alone, and
  Tessera says so.
- Changes someone made to an installed skin would be lost in an update, so it
  asks first.

**After an update of Tessera** that the skin in use doesn't work on: the
built-in skin, a notice with the reason, and the choice remembered, so the
skin comes back once it has a version that works.

## When a new Tessera breaks skins

1. Its beta has the change, and authors can test on it. The repository's
   checks run every skin on it and open an issue for each that needs work,
   naming its authors, with what changed and how to fix it.
2. A colors-only skin that still works gets the new version from the job, in
   one pull request.
3. Authors update in their own time. Until then a skin isn't listed on the new
   Tessera, and stays listed on the old ones.

The checks also run every skin on each new Tessera release.

## Steps

Each is a pull request or two, and useful without the next.

**1. Knowing what breaks skins (Tessera).** Comes first: every
release before it can break skins without anyone noticing.

- [x] The two versions in `skin.rs`, and `tools/check-skins.py`, on every pull
  request
- [x] The release workflow's check of the tag
- [x] [Skins](../guide/skins.md#versions): the rules, and which releases broke
  skins

**2. Making skins (Tessera, 0.2.0).**

- [ ] Read `skin.toml`; refuse a skin made for a newer Tessera, or one from
  before the last break, with a clear reason
- [ ] Safe start, and the way out
- [ ] Reload for every file, and mistakes on the screen
- [ ] The built-in skin in one file per screen
- [ ] Colors-only skins, with sets and backgrounds
- [ ] `tessera --new-skin` and `--check-skin`

**3. The preview and the guide (Tessera).**

- [ ] Skin preview with made-up content, sizes and screenshots
- [ ] "Make your first skin"

**4. The repository.**

- [ ] `tessera-emu/skins`: CONTRIBUTING, the form, the notice, checks on pull
  requests
- [ ] First skins: a colors-only one, OLED
  ([pull request 62](https://github.com/tessera-emu/tessera/pull/62)) as a
  full one, and one based on it
- [ ] `index.json` on each merge
- [ ] Open to everyone, once those went through it as anyone's would

**5. Get skins (Tessera).**

- [ ] The page, installing, updating and removing, on desktop and Android
- [ ] Tried on the Retroid with a controller

**6. Later.**

- [ ] A gallery on the website, from the same `index.json`
- [ ] Screenshots made by the checks instead of by the author

## Not known yet

- **Running the check without a screen.** Compiling needs no window, but
  reading a skin's version and trying its structs creates one. GitHub's
  runners have no display. Try this before the rest of step 2: a virtual
  display is the fallback.
- **How a skin that hangs behaves.** That one can is a guess, not tested. Test
  it with safe start.
- **`Theme`'s colors are fixed today** (`out property`), so colors-only skins
  need them made settable, or the source changed as the Library skin's is.
- **What splitting the built-in skin costs** in start-up time, and how much of
  each file then counts as something skins use. The more that does, the more
  often a release breaks skins.
- **Memory on Android** with a background: only macOS was measured.
- **How the built-in skin shows a background** behind screens that paint
  their own.
- **OLED's dimming** needs an `idle` signal the contract doesn't have. It
  would be the first thing added for a skin.
- **How many people submit.** Reviewing by hand is fine for tens of skins, not
  hundreds.
