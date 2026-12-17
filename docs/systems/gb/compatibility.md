# Game Boy compatibility

Games checked against the Game Boy core, on 2026-12-15: 80 games, 40
original and 40 for the Color, with no known issues. 25 games with Super
Game Boy support were also run as one, 15 of them not in the first two lists.

**How they were checked.** Each game ran for 3,600 frames (a minute) from
the real boot ROM, with Start and A pressed at intervals and the pad held
right in the second half: enough to get through the menus and into play in
most. None locked the CPU up, all kept drawing and playing sound, and the
screens at 25 and 60 seconds looked right. The same runs on a desktop
(x86-64) and a Retroid Pocket 5 (arm64) gave the same picture and sound in
every frame.

**What that doesn't show:** a problem later in a game, or one only a player
would notice. If you find one, please open an issue with the game and where
it happens.

Whether the hardware is emulated exactly is measured with test ROMs: see
[the Game Boy's test ROMs](test-roms.md).

## Game Boy

- Tetris
- Super Mario Land
- Super Mario Land 2 - 6 Golden Coins
- Wario Land - Super Mario Land 3
- The Legend of Zelda - Link's Awakening
- Metroid II - Return of Samus
- Kirby's Dream Land
- Kirby's Dream Land 2
- Kirby's Pinball Land
- Dr. Mario
- Pokemon Red
- Donkey Kong
- Donkey Kong Land
- Final Fantasy Adventure
- The Final Fantasy Legend
- Final Fantasy Legend II
- Mega Man - Dr. Wily's Revenge
- Mega Man V
- The Castlevania Adventure
- Castlevania II - Belmont's Revenge
- Gargoyle's Quest - Ghosts'n Goblins
- Batman
- Teenage Mutant Ninja Turtles - Fall of the Foot Clan
- Kid Dracula
- Double Dragon
- R-Type
- Nemesis
- Operation C
- Bionic Commando
- Contra - The Alien Wars
- Lemmings
- Mortal Kombat II
- Earthworm Jim
- Street Fighter II
- Mole Mania
- Harvest Moon GB
- Game & Watch Gallery
- Yoshi
- Tennis
- Faceball 2000

## Game Boy Color

- Pokemon - Crystal Version
- Pokemon - Gold Version
- Pokemon Pinball
- Pokemon Puzzle Challenge
- Pokemon Trading Card Game
- The Legend of Zelda - Link's Awakening DX
- The Legend of Zelda - Oracle of Ages
- The Legend of Zelda - Oracle of Seasons
- Super Mario Bros. Deluxe
- Wario Land 3
- Wario Land II
- Donkey Kong Country
- Mario Golf
- Mario Tennis
- Tetris DX
- Metal Gear Solid
- Shantae
- Kirby - Tilt 'n' Tumble
- Dragon Warrior I & II
- Dragon Warrior III
- Dragon Warrior Monsters
- Harvest Moon 2 GBC
- Crystalis
- Lufia - The Legend Returns
- Resident Evil Gaiden
- Perfect Dark
- Alone in the Dark - The New Nightmare
- Cannon Fodder
- Conker's Pocket Tales
- Bionic Commando - Elite Forces
- Blaster Master - Enemy Below
- Mega Man Xtreme 2
- R-Type DX
- Rayman
- Toki Tori
- Tomb Raider
- Tony Hawk's Pro Skater 2
- Turok 2 - Seeds of Evil
- Game & Watch Gallery 3
- Warlocked

## As a Super Game Boy

Hardware set to "Super Game Boy"; all but Contra, which has none, showed
their own border.

- Aladdin
- Animaniacs
- Battle Arena Toshinden
- Bomberman GB
- Contra - The Alien Wars
- Donkey Kong
- Donkey Kong Land
- FIFA Soccer '96
- FIFA Soccer '97
- Game & Watch Gallery
- Harvest Moon GB
- Ken Griffey Jr. Presents Major League Baseball
- Killer Instinct
- The King of Fighters '95
- Kirby's Block Ball
- Kirby's Dream Land 2
- Kirby's Star Stacker
- Mario's Picross
- Mega Man V
- Mole Mania
- Pokemon Red
- Space Invaders
- Street Fighter II
- Tetris Plus
- Toy Story
