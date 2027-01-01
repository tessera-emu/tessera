# Controls

The keys, controller buttons and touch controls Tessera starts with.
Settings changes any of them, for every system or for one.

## In a game

A controller's buttons go by where they are: "bottom" is A on an Xbox
controller and Cross on a PlayStation one.

| Game Boy | PlayStation | Keyboard | Controller |
|---|---|---|---|
| D-pad | D-pad | Arrows | D-pad, or the left stick |
| B | Cross | Z | Bottom button |
| A | Circle | X | Right button |
| | Square | A | Left button |
| | Triangle | S | Top button |
| | L1 / R1 | Q / W | Shoulder buttons |
| | L2 / R2 | 1 / 2 | Triggers |
| | L3 / R3 | | Press the sticks |
| Start | Start | Enter | Start |
| Select | Select | Right Shift | Select |
| | Analog | 3 | Select + press the left stick |

## Everything else

| What it does | Keyboard | Controller |
|---|---|---|
| Pause menu | Esc | Guide, or Start + Select |
| Fast-forward, while held | Tab | Right trigger |
| Fast-forward on or off | `` ` `` | Select + right trigger |
| Rewind, while held | Backspace | Left trigger, or Select + left trigger |
| Save state | F5 | Select + right shoulder |
| Load state | F7 | Select + left shoulder |
| Previous / next slot | F6 / F8 | Select + D-pad left / right |
| Screenshot | F12 | Select + left button |
| Frame-rate counter | F3 | Select + top button |
| Pause | P | |
| Frame advance | . | |
| Reset | F2 | |
| Fullscreen | F11 | |

The left stick is the D-pad on every system but the PlayStation, whose pad has
sticks of its own, and in games that are tilted or turned, where it does that.

On the PlayStation the triggers alone are L2 and R2, so fast-forward and
rewind there need Select. A key or button that's both a game's button and
one of these is always the game's.

Controllers can be connected and disconnected at any time. In
[`settings.toml`](files.md) a binding can be several buttons held together:
`"Pad:Back+Pad:North"` is Select and the top button, which don't act on
their own meanwhile.

## Light gun and paddle

NES games made for the Zapper, such as Duck Hunt, have one plugged in.

| Aim with | Fire with |
|---|---|
| The mouse | Its left button |
| A finger: tap the picture where you want to shoot | The tap |
| A controller's right stick, which shows a crosshair | R1 (W on a keyboard) |

Clicking or tapping beside the picture fires away from the screen. If a gun
game doesn't react, its file is probably too old to say it uses one: choose
the light gun under **Controllers** in Settings › Systems › NES, for that
game.

Arkanoid's paddle and the Oeka Kids games' drawing tablet work the same way:
point where the paddle or the pen should be, and fire.

## Power Pad

NES games made for the Power Pad, and Famicom ones for the Family Trainer, have
the mat plugged in. Its twelve spots are keys in the same places:

| | | | |
|---|---|---|---|
| T | Y | U | I |
| G | H | J | K |
| B | N | M | , |

On a touch screen they're on the on-screen gamepad, half on each side in
landscape. A controller has too few buttons left for them, so none are set. To
use one, or a real dance mat that connects as a controller, set **Mat 1** to
**Mat 12** in the NES's controls in Settings. The first controller works as usual, for the
games' menus.

If a game doesn't react, its file is probably too old to say it uses the mat:
choose **Power Pad, side B** under **Controllers** in Settings › Systems › NES, for
that game. Side B has the numbers, and most games use it. A few use side A.

## Touch

On a touch screen, touching the game shows an on-screen gamepad laid out
for the system (a d-pad, the face buttons, Select and Start, and rewind
and fast-forward, held like the triggers), beside the picture in
landscape and under it in portrait; pressing a key or a
controller button hides it again. Several fingers work at once. Touch
controls in the pause menu lets you drag its controls where you want them
and make them bigger or smaller, kept per system and orientation, and
turns the rewind and fast-forward buttons off if you'd rather not have
them (the ◀◀ ▶▶ chip). On
desktop, `TESSERA_MOUSE_TOUCH=1` makes the mouse a finger, for trying it.
