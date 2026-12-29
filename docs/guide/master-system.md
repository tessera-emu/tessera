# Master System and Game Gear

What Tessera does with Master System and Game Gear games, and the settings
worth knowing. The core is new: a library of nearly 900 games has been
[run through](../systems/mastersystem/compatibility.md), but few have been
played by hand, so expect one now and then that goes wrong.

| | |
|---|---|
| **Plays** | Master System and Mark III cartridges and cards, and Game Gear cartridges, from every region |
| **Files** | `.sms` and `.gg`, in a `.zip` or `.7z` or not |
| **BIOS** | None needed. A boot ROM shows the console's logo first, if you have one and turn it on |
| **Players** | Two on the Master System; two on the Game Gear with a link cable |

## Features

- **Saves** kept as RetroArch's cores keep them.
- **FM sound:** the second sound chip of Japan's console.
- **Controllers:** the pad, the Light Phaser, the paddle and the Sports Pad.
- **3-D games** without the flicker.
- **All three regions,** by the game or chosen.
- **Cheats:** Game Genie and Pro Action Replay codes.
- With everything Tessera does for every system: save states, rewind,
  fast-forward, shaders and [more](getting-started.md).

Start is the Master System's Pause button, which was on the console, and the
Game Gear's Start.

## Controllers

The games made for something other than a pad are known by themselves. For
another, such as a homebrew one, choose it in Settings › Systems › Master
System › **Controllers**:

| Setting | How it plays |
|---|---|
| Light Phaser | A light gun: aim with a mouse, a finger or the right stick, and fire with a click, a tap or 1. Your pad is in the second port, for the games that use both |
| Paddle | A dial: it follows the mouse, finger or stick from side to side |
| Sports Pad | A trackball: it rolls as far as the mouse, finger or stick moves |

*Laser Ghost* asks which you have on its Caution screen. Press a button on
the pad for the gun: it then has no crosshair of its own, and you aim with the
mouse, finger or stick. Pulling the trigger there chooses the pad, whose D-pad
moves a crosshair.

## Settings

In Settings › Systems, for every game or for one. The Game Gear has only the
first and the last.

- **Region:** Auto goes by the game. A European console runs at 50 frames a
  second and the others at 60, and some games change their language or name.
- **FM sound:** Auto has it in a Japanese console. Many games sold elsewhere
  have music for it too: turn it on and reset the game to hear it.
- **3-D games:** one eye's picture, or both in turn as the glasses had them,
  which flickers.
- **Video chip:** leave it on Auto, unless a game's picture is garbled. The
  Japanese *Ys* needs the first Master System's.

- **Start with the boot ROM:** shows the logo the console started with. It
  needs `bios_U.sms`, `bios_E.sms` or `bios_J.sms` for the game's region, or
  `bios.gg` for the Game Gear, in the [firmware folder](files.md). The
  Master System's refuses a game whose header it doesn't like.

## Two Game Gears

Open the pause menu and choose **Link cable** to join a second Game Gear, with
its own player, controller and save. Both screens show side by side. The game
needs a mode for two consoles, and most call it Versus or 2 Players.
