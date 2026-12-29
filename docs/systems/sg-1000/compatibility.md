# SG-1000 compatibility

Games checked against the core, on 2026-12-29: the 90 `.sg` files of one
library, none with a known issue. None has been played through.

**How they were checked.** All on a Mac, without the app:

- Each ran for 1,500 frames (25 seconds) with Start, A and B pressed in
  turn, then 300 more twice over from a save state
  (`crates/loader/examples/snes_sweep.rs`). Every state played on to the
  same picture and sound both times.
- Each ran again for 20,000 frames (five and a half minutes) with the pad
  and both buttons pressed at random. Every game made sound.
- A picture of each from both runs was looked at.

*007 James Bond* was also started in the app on a Retroid handheld, with the
touch buttons, and played for under a minute at a steady 60 frames a second.
*Star Soldier* and *Girl's Garden* were played by hand in the Mac app, for a
few minutes at most, and play as they should.

**What that doesn't show:** later levels, whether the colors, the speed and
the sound are quite those of a real console, and how a game feels to play.
If you find a problem, please open an issue with the game and where it
happens.

## Not faults

| Game | What happens |
|---|---|
| *C_So!* | LOAD in its menu waits for a cassette recorder, which the SG-1000 had no plug for. Reset the game to leave it |
| *Home Mahjong*, *Okamoto Ayako no Match Play Golf* | With two players chosen, they wait for the second controller on that player's turn |
| *SG-1000 M2 Test Cartridge* | Says `EXTENSION PORT BAD`: nothing is plugged in there |

## The SC-3000

Ten `.sc` files, on 2026-12-29. Each started and took keys at its menu;
none was gone through further, but for *Home BASIC*, in which a typed
program ran, on a Mac with its own keyboard and on a Retroid handheld with
the one on the screen.

- Chuugaku Hisshuu Eibunpou, Eisakubun and Eitango (each plays a tune, and
  only then looks at the keys)
- Home BASIC
- Kagaku (Gensokigou Master)
- Music
- Nihonshi Nenpyou
- Sekaishi Nenpyou
- Tanoshii Sansuu
- Uranai Angel Cutie

*BASIC Level 2* and *Level 3* took a typed line too, and the *Music Editor*
starts.

## Games

- 007 James Bond
- Bank Panic
- The Black Onyx
- Bomb Jack
- Bomberman Special
- Borderline
- C_So!
- The Castle
- Chack'n Pop
- Challenge Derby
- Champion Baseball
- Champion Billiards
- Champion Boxing
- Champion Golf
- Champion Ice Hockey
- Champion Kendou
- Champion Pro Wrestling
- Champion Soccer
- Champion Tennis
- Championship Lode Runner
- Choplifter
- Congo Bongo
- Dokidoki Penguin Land
- Dragon Wang
- Drol
- Elevator Action
- Exerion
- Flicky
- Flipper
- Galaga
- Girl's Garden
- Golgo 13
- GP World
- Gulkave
- Guzzler
- H.E.R.O.
- Hang-On II
- Home Mahjong
- Hustle Chumy
- Hyper Sports
- King's Valley
- Knightmare
- The Legend of Kage
- Lode Runner
- Magical Kid Wiz
- Mahjong
- Monaco GP
- N-Sub
- Ninja Princess
- Okamoto Ayako no Match Play Golf
- Orguss
- Othello
- Pacar
- Pachinko
- Pachinko II
- Pippols
- Pitfall II
- Pitfall II - The Lost Caverns
- Pop Flamer
- Q-bert
- Rally-X
- Road Fighter
- Rock n' Bolt
- Safari Hunting
- Safari Race
- San-nin Mahjong
- Sega Flipper
- Sega-Galaga
- Serizawa Hachidan no Tsumeshougi
- SG-1000 M2 Test Cartridge
- Shinnyushain Tooru Kun
- Sindbad Mystery
- Soukoban
- Space Armor
- Space Invaders
- Space Mountain
- Space Slalom
- Star Force
- Star Jacker
- Star Soldier
- Super Tank
- Tank Battalion
- Terebi Oekaki
- TwinBee
- Wonder Boy
- Yamato
- Yie Ar Kung-Fu II
- Zaxxon
- Zippy Race
- Zoom 909
