# Network play plan

Started 2027-01-01. Nothing here is built yet.

**Goal:** two people on different devices play a console's two-player games
together, as if both controllers were plugged into one console. Players on
the same network connect by address, and over the internet with a short code.

## How it works

Both devices run the same game from the same state, and send each other only
the buttons. A core given the same buttons always does the same thing, so the
two stay in step.

The other player's buttons take time to arrive. Tessera doesn't wait for them:
it guesses that they're still holding what they held, and shows the frame.
When the real buttons come and the guess was wrong, it goes back to the last
frame it was sure of and plays the frames since again with the right buttons.
This is called rollback. A frame or two of delay on both players' own buttons
makes wrong guesses rarer.

## Decided

| Question | Answer |
|---|---|
| How do players find each other? | By address, or with a code (2027-01-01) |
| What does the code need? | A small server that tells two devices each other's addresses. The game's data goes straight between the players |
| A relay server, for players whose networks block that? | No. Tessera tells them to open a port or use a VPN. It can come later if players ask for it (2027-01-01) |
| A public list of rooms, accounts, chat? | No |
| How many players? | Two first, then as many as the system takes |

## What's there already

| Piece | Where |
|---|---|
| Games replay exactly on one device, with the same memory, picture and sound | `crates/session/examples/replay.rs` |
| A frame's buttons, sticks, light gun and keys in a few bytes | `Frame` in `crates/session/src/recording.rs` |
| Several players in one game | `System::run_frame_with` |
| Save states for every system | `System::save_state`, `load_state` |
| A player's own game and save left alone while another state plays | `Session::play`, for recordings |
| Linked handhelds run as one system | `systems/gb/src/link.rs`, `systems/gba/src/link.rs`, `systems/mastersystem/src/link.rs` |

## Speed

After a wrong guess, a device has to play several frames in the time of one,
and it saves a state every frame. At 60 frames a second there are 16.7 ms for
all of it. The times are a frame's on a Snapdragon 865, from
[what Tessera needs](../guide/requirements.md#how-these-were-worked-out).

| Systems | A frame | Frames that fit, before save states and drawing | |
|---|--:|--:|---|
| Game Boy, NES, Neo Geo, TurboGrafx-16, Genesis | 0.8 to 2.7 ms | 6 or more | Start with these |
| Game Boy Advance, PlayStation, Super Nintendo | 2.0 to 7.7 ms | 2 to 8 | More delay on slower devices |
| Sega CD, 32X | 4.5 to 14.6 ms | 1 to 3 | Computers first; a fixed delay on handhelds |

How long saving and loading a state takes hasn't been measured. Step 2 does
that first.

## Steps

### 1. The same on every device

Replays have only been compared with themselves on one device. Two different
ones have to agree too.

- [ ] `replay` writes a recording and its checksums to a file, and checks one
      that another device made
- [ ] The same recordings on Windows or Linux (x86-64), a Mac (ARM) and the
      Retroid (ARM, the APK's own build), for every system, with the
      recompilers on
- [ ] Fix what differs. Sines, powers and the like can round differently on
      each platform, so those used in emulation come from one library or a
      table

**Done when** every system's recordings match on all three.

### 2. Rollback on one device

- [ ] Time saving and loading a state for each system, on a computer and the
      Retroid
- [ ] Frames that are played again draw no picture and make no sound
- [ ] Rollback in `crates/session`. Look at [GGRS](https://github.com/gschup/ggrs)
      first, and check its license and that it fits; write our own only if it
      doesn't
- [ ] A test with two sessions in one program and a pretend network that
      delays, drops and reorders what's sent. Both must end with the same
      memory

**Done when** NES, Genesis and Neo Geo games stay the same for 10 minutes at
100 ms each way with 5% lost, and the Retroid keeps full speed at 50 ms.

### 3. Connecting by address

- [ ] The two connect over UDP. The port can be changed
- [ ] Before the game starts, both check that they have the same Tessera
      version, system, game, BIOS, cheats and settings that change the
      emulation. If not, Tessera says what differs
- [ ] The host sends its state, and both start from it. The game and the BIOS
      are never sent: each player needs their own
- [ ] The host's clock is used for games with a clock
- [ ] A checksum every second. If the two differ, the host's state is sent
      again; if that keeps happening, the game stops and says so
- [ ] The host's save is kept as usual. The guest's own save and states aren't
      touched
- [ ] Rewind, fast-forward and loading a state are off. Pausing pauses both

**Done when** a computer and the Retroid play a whole game on a home network.

### 4. Hosting and joining

- [ ] **Host** in the pause menu, and **Join** on Home, both easy to use with a
      controller
- [ ] Joining finds the game in the guest's library by its checksum, or says
      which one is missing
- [ ] How good the connection is, in the corner, if the player wants it
- [ ] If the connection drops, both wait 10 seconds for it. Then the host can
      go on alone, and the guest goes back to where they were
- [ ] A page in the guide

### 5. Codes

- [ ] A small server: a host gets a code, a guest sends it, and each is told
      the other's address. Both then send to each other at once, which opens
      the way through most routers
- [ ] The server keeps a code for 10 minutes at most, in memory only, and
      writes no addresses to a log
- [ ] Codes that are hard to guess, and a limit on how many one address can try
- [ ] When the two can't reach each other, Tessera says so, and explains
      opening a port or using a VPN
- [ ] Its address can be changed in the settings file, so anyone can run one.
      Its code is in this repository
- [ ] Where it runs, what it costs and who looks after it: **to decide before
      this step**

Steps 1 to 4 don't need a server.

### 6. More players, and the link cable

- [ ] Three players or more
- [ ] Two linked Game Boys on two devices, for trades and battles. Each device
      runs both machines and shows its own player's, so the cable itself never
      waits for the network. Each player's game and save has to be on both
      devices for that, so **how that works is to decide**
- [ ] The same for the Game Boy Advance and Game Gear

## Safety

What comes over the network isn't trusted:

- A device only accepts connections while its player is hosting or joining.
  The host says yes to each guest before the game starts.
- Sizes are checked before anything is read, and a broken state is refused
  without a crash. The state readers get a fuzz test before step 3 is done.
- The data is encrypted, so others on the network can't read or change it.
- Players who connect directly can see each other's internet address. The
  Join and Host screens say so.
