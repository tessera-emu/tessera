# Controls

Tessera's default keys, controller buttons and touch controls. You can change
any of them in Settings, for every system or for one.

## In a game

The table names a controller's buttons by position: "bottom" is A on an Xbox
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

The left stick works as the D-pad, with two exceptions: on the PlayStation,
whose controller has sticks, and in games you play by tilting or turning the
handheld, where the stick does the tilting.

On the PlayStation the triggers are L2 and R2, so hold Select as well to
fast-forward or rewind. If a key or button is set for both the game and
something in this table, the game gets it.

Controllers can be connected and disconnected at any time. In
[`settings.toml`](files.md) you can set a combination of buttons:
`"Pad:Back+Pad:North"` is Select with the top button. While you hold a
combination, its buttons don't do anything else.

## Light gun and paddle

NES games made for the Zapper, such as Duck Hunt, work without any setup.

| Aim with | Fire with |
|---|---|
| The mouse | Its left button |
| A finger: tap the picture where you want to shoot | The tap |
| A controller's right stick, which shows a crosshair | R1 (W on a keyboard) |

To fire away from the screen, click or tap outside the picture. If a game
doesn't react to the gun, its file probably doesn't say that it uses one. Choose
the light gun under **Controllers** in Settings › Systems › NES, for that game.

Arkanoid's paddle and the Oeka Kids games' drawing tablet work the same way:
point where the paddle or the pen should be, and fire.

## Power Pad

NES games made for the Power Pad, and Famicom ones for the Family Trainer, work
without any setup. The mat's twelve spots are these keys:

| | | | |
|---|---|---|---|
| T | Y | U | I |
| G | H | J | K |
| B | N | M | , |

On a touch screen the spots are part of the on-screen gamepad, half on each side
in landscape. A controller doesn't have enough buttons for them, so none are
set. To use a controller, or a real dance mat that connects as one, set **Mat
1** to **Mat 12** in the NES's controls in Settings. The first controller works
as usual in the games' menus.

If a game doesn't react to the mat, its file probably doesn't say that it uses
one. Choose **Power Pad, side B** under **Controllers** in Settings › Systems ›
NES, for that game. Side B has the numbers, and most games use it. A few use
side A.

## Touch

Touch the game to show the on-screen gamepad. It has the system's own buttons,
plus rewind and fast-forward, which work while you hold them. Press a key or a
controller button to hide it.

To change it, open **Touch controls** in the pause menu. There you can:

- move the buttons, and make them bigger or smaller. Each system keeps its own
  layout, one for landscape and one for portrait.
- hide the rewind and fast-forward buttons (◀◀ ▶▶).

To try the touch controls with a mouse on a computer, set the environment
variable `TESSERA_MOUSE_TOUCH=1`.
