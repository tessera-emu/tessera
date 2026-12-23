# Skins repository plan

2026-12-22. Step 1 is built, the rest isn't. A public repository,
`tessera-emu/skins`, where anyone can submit a skin, and later a page in
Tessera that lists and installs them. Each Tessera shows only the skins that
work on it.

How skins work today is in [Skins](../guide/skins.md).

## Decided

| Question | Decision (2026-12-22) |
|---|---|
| Where skins live | In our repository, a folder each, by pull request |
| Compatibility | By Tessera's own version: a skin states the one it was made for |
| Kinds | Full skins, and colors-only skins on top of a built-in one |
| A skin this Tessera can't run | Not listed. If it's already in use, Tessera falls back to the built-in skin and says why |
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
    skin.toml          what it is, and the Tessera it was made for
    skin.slint         a full skin; a colors-only one has no .slint files
    systems/gb.svg     its pictures, if any
    screenshots/       home.png first, 1280 x 720
    LICENSE
templates/             one of each kind to copy
withdrawn.toml         versions no one should get any more
README.md, CONTRIBUTING.md
```

The folder is the skin's ID: lower case with hyphens, never changed or used
again. It's also the folder it's installed to.

### skin.toml

```toml
name = "OLED"
version = "1.2.0"
tessera = "0.2"            # the Tessera it was made for
authors = ["packetThrower"]
description = "Black and white, for OLED screens."
license = "GPL-3.0-or-later"
themes = ["dark"]          # and "light", if it has one
```

A colors-only skin adds the skin it's based on and its colors, by their names
in `Theme`. Whatever it leaves out stays as it is:

```toml
base = "default"           # or "library"

[colors.dark]
base = "#101418"
surface = "#1A2026"
orange = "#4FD1C5"

[colors.light]
base = "#F4F7F8"
```

These age well: they hold no layout to go out of date. A color name that's
gone is skipped with a note in the log. Tessera reads `skin.toml` for skins
put in the folder by hand too. A skin without one, as today's are, still
loads by its `skin-contract` alone.

### Submitting and updating

1. Copy a template, or the built-in skin, into Tessera's skins folder and
   work on it there: Tessera reloads it as you save.
2. Run `tessera --check-skin <folder>`: the same check the repository runs.
3. Open a pull request with the folder. An update is the same, with a higher
   `version`.

A maintainer looks at every one before merging. Only a skin's authors change
it, unless they've gone quiet: then a maintainer may fix it for a new Tessera,
and the skin keeps their names.

**No game pictures that aren't free** in screenshots, and no console makers'
logos: homebrew and test ROMs only, as in Tessera's own documents. Fonts and
icons need a license that allows sharing them.

## The checks

`tessera --check-skin` does the work, so authors, the repository and Tessera's
installer agree. For each changed skin:

- `skin.toml` is complete, its ID is free, and its version went up;
- it compiles without warnings, and has all the contract requires;
- it uses nothing newer than the Tessera it states;
- files stay inside the skin's folder, are of the kinds expected (`.slint`,
  `.svg`, `.png`, `.jpg`, `.ttf`, `.otf`, `.toml`, `.md`, `LICENSE`), and are
  under 10 MB together;
- it doesn't use `Platform.open-url`.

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
| Hang or crash Tessera, or hide its Settings | Review, and the safe start below |
| Show a misleading message | Review |

**Safe start:** if Tessera didn't get through its last start with a skin that
isn't built in, it starts with the built-in one and says so. Without this, a
skin that hangs would lock someone out, on Android most of all.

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
    "themes": ["dark"],
    "screenshots": ["screenshots/home.png"],
    "versions": [
      { "version": "2.0.0", "tessera": "0.6", "commit": "…", "files": [
        { "path": "skin.slint", "bytes": 91234, "sha256": "…" }] },
      { "version": "1.2.0", "tessera": "0.2", "commit": "…", "files": [] }
    ]
  }]
}
```

**It holds every version, not just the newest.** Tessera offers the newest one
it can run. When a skin moves to 0.6, people on an older Tessera still get
1.2.0. The job finds the versions in the repository's history, so there's
nothing to keep by hand.

Files come from GitHub at that commit, as shaders do now (`shader_get.rs`),
and each must match its `sha256`. There are no archives to build or unpack. A
version in `withdrawn.toml` is left out of the list.

`format` is for the list itself: a Tessera that doesn't know the number says
to update instead of guessing.

## In Tessera

**Settings › General › Get skins**, built like Get shaders: a list with a
picture, the author and what it is, and A to install. Only skins that work are
there. An installed one shows Update when there's a newer version that works,
and can be removed.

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

1. Its beta has the change. The repository's checks run every skin on it and
   open an issue for each that needs work, naming its authors, with what
   changed and how to fix it.
2. A colors-only skin that still works gets the new version from the job, in
   one pull request.
3. Authors update in their own time. Until then a skin isn't listed on the new
   Tessera, and stays listed on the old ones.

The checks also run every skin on each new Tessera release.

## Steps

Each is a pull request or two, and useful without the next.

**1. Knowing what breaks skins (Tessera).** Comes first: every release before it can
break skins without anyone noticing.

- [x] The two versions in `skin.rs`, and `tools/check-skins.py`, on every pull
  request
- [x] The release workflow's check of the tag
- [x] [Skins](../guide/skins.md#versions): the rules, and which releases broke
  skins

**2. skin.toml and the check (Tessera, 0.2.0).**

- [ ] Read `skin.toml`: name, version, Tessera; refuse a skin made for a newer
  one, or one from before the last break, with a clear reason
- [ ] Colors-only skins, on Default and Library
- [ ] `tessera --check-skin <folder>`
- [ ] Safe start

**3. The repository.**

- [ ] `tessera-emu/skins`: templates, CONTRIBUTING, checks on pull requests
- [ ] First skins: a colors-only one, and OLED
  ([pull request 62](https://github.com/tessera-emu/tessera/pull/62)) as the
  first full one
- [ ] `index.json` on each merge
- [ ] Open to everyone, once those two went through it as anyone's would

**4. Get skins (Tessera).**

- [ ] The page, installing, updating and removing, on desktop and Android
- [ ] Tried on the Retroid with a controller

**5. Later.**

- [ ] A gallery on the website, from the same `index.json`
- [ ] Screenshots made by the checks instead of by hand

## Not known yet

- **Running the check without a screen.** Compiling needs no window, but
  reading a skin's version and trying its structs creates one. GitHub's
  runners have no display. Try this before the rest of step 2: a virtual
  display is the fallback.
- **How a skin that hangs behaves.** That one can is a guess, not tested. Test
  it with safe start.
- **`Theme`'s colors are fixed today** (`out property`), so colors-only skins
  need them made settable, or the source changed as the Library skin's is.
- **OLED's dimming** needs an `idle` signal the contract doesn't have. It
  would be the first thing added for a skin.
- **How many people submit.** Reviewing by hand is fine for tens of skins, not
  hundreds.
