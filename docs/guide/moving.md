# Moving to another device

How to take your saves, controls and settings to another handheld or
computer, or keep one set for several. It's all in one `Tessera` folder, so
that folder is all there is to move. [Files and
folders](files.md#moving-the-tessera-folder) says what's in it.

Put the same version of Tessera, or a newer one, on the other device. Version
0.4.0 and older don't read this folder.

## With an SD card or a drive

The simplest way, if your games are on the card too.

1. On the first device, open Settings › Folders and choose **Move it beside
   your games**. If it isn't there, open the **Tessera folder** row and pick
   the card or drive. Already on the card? Then there's nothing to move.
2. Quit Tessera, take the card out safely, and put it in the other device.
3. Start Tessera there. Setup finds the folder and offers it first: **Use the
   one on your SD card**, or the drive's name.

![Setup on the second device, with the Tessera folder on a drive called GAMES as the first choice](../images/ui/16-setup-card.png)

If the games and BIOS files are on the same card, that's all. If they aren't,
setup asks where they are on this device.

**On Android** it asks for "All files access" first, which needs Android 11
or later. Without it Tessera can't use a folder another device made.

**If you've used Tessera on that device before,** there's no setup. Open
Settings › Folders › **Go through setup**, or pick the card in the **Tessera
folder** row. If both have saves, it asks:

- **Combine them** if you've played on both. Where both have a save the newer
  is used, and the other is kept as `.bak`.
- **Use the one there** if only the card's matter. What's on the device stays
  there, unused.

## Without a card

Use a USB drive, or any folder both devices reach, to carry it:

1. On the first device, move the Tessera folder to the drive, as above.
2. On the other, choose the one on the drive.
3. There, **Move it to this device** in Settings › Folders takes it off the
   drive.

This moves it: the first device has none of your saves afterwards. To keep a
copy, copy the `Tessera` folder on the drive before the last step.

Games and BIOS files that aren't in the Tessera folder don't come along. Copy
those yourself, and add their folders in setup.

## One folder for several devices

Put the Tessera folder on a network share that's connected on each computer,
and pick it on each. There's nothing to move after that. Android only takes
folders on the card or in its own storage, so a handheld needs the synced
folder below.

- **Quit the game on one before you start it on the other.** If you forget,
  both saves are kept, one of them as `.bak`.
- **A share that can't be reached** doesn't stop you: saves go on the device,
  and move to the folder when it's back.
- **A folder a program syncs** between devices works too. Let it finish before
  you play on the other one: until then, Tessera there has the older saves.

## What stays on each device

The window's size, the sound device and its delay, whether to check for
updates, and game folders that aren't on the card. They're set again on the
other device, if you've changed them.

A handheld may be slower than the one before it. Settings such as the
PlayStation's resolution come along as they are, so if a game runs slowly,
[lower them first](troubleshooting.md#a-game-is-slow).

## If something's missing

- **No saves:** open Settings › Folders. The **Tessera folder** row says which
  folder is in use. If it says "This device" or "Not found", pick the one on
  the card.
- **No games:** they aren't on the card, or are somewhere else on this device.
  Add their folder in Settings › Folders.
- **An older save than you expected:** look for a `.bak` beside it, in
  `saves/<system>/`. With Tessera closed, move `<game>.sav` away and rename
  `<game>.sav.bak` to `<game>.sav`. Move `<game>.auto.state` in
  `states/<system>/` away too: the game would resume from that instead.

Coming from RetroArch instead? See [Saves](saves.md#moving-saves-to-and-from-retroarch).
