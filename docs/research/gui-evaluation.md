# Desktop GUI toolkit evaluation

Phase 3's first task (see the [roadmap](../ROADMAP.md)). Research checked
against current sources on 2026-12-05, then both finalists prototyped.
**Decision: Slint** (see [Decision](#decision)).

## Summary

| | Draw over our Vulkan game image | Windows / Linux / macOS | Android | Gamepad + D-pad focus | Look | Maturity | License |
|---|---|---|---|---|---|---|---|
| **egui** 0.38 | **Yes, directly.** `egui-ash-renderer` (ash 0.38) records into our own command buffer, in the same frame; our image becomes an egui texture | All, pure Rust | Possible (SDL3 touch into egui); eframe's Android path untested | Arrow/Tab directional focus built in; no gamepad events | Plain by default; custom styling takes work | Pre-1.0, breaking release about every 2 months | MIT / Apache-2.0 |
| **Slint** 1.19 | Through **wgpu** only: wrap our `VkImage` with wgpu-hal, or render the UI to a texture. Interop API marked unstable. macOS (Metal) path unclear | All | **Yes**, same `.slint` files | Tab focus only; D-pad nav and gamepad are open RFCs | Polished (Fluent, Material, Cupertino, Cosmic), blur and shadows | Stable 1.x API, minor release every 2–3 months | GPL-3.0-only, royalty-free or commercial (our choice) |
| **GPUI** 0.2 / main | Zero-copy only on macOS; Windows/Linux upload pixels every frame | All (Zed 1.0) | No | Keyboard focus good; no gamepad | Desktop/productivity look (gpui-component) | crates.io release a year stale; standalone repo "in a few weeks" | Apache-2.0 |
| **NSH** 0.8 | GPU views draw **nothing on Windows or Android**, copy via CPU on Linux; nothing can draw over a native child window on Windows | All | Yes (native views) | Tab only; arrows on Android only; no gamepad | shadcn-style app look | Two months old, very active, pre-1.0 | Apache-2.0 |
| iced 0.14 | wgpu `Shader` widget; our image must be imported into wgpu | All | Unofficial | No D-pad nav; no gamepad | Clean, limited theming | No release in 2026 | MIT |

Also looked at: Makepad (no Vulkan, no external textures), Dioxus
(webview on desktop; native renderer still alpha), Freya (promising; no
documented external-texture import), Xilem (experimental).

## What the research changed

- **Nobody supports gamepads.** Every toolkit needs the same layer from us:
  SDL3 gamepad input turned into focus moves and activate/back. That
  belongs in Tessera itself (shared by desktop, couch mode and Android),
  so it doesn't separate the candidates.
- **Zero-copy matters later, not now.** Every system up to the PS1 renders
  in software, so its frame starts in CPU memory and is uploaded once
  either way. Sharing a GPU image only matters for the GPU-emulated
  consoles (N64/PS2 onwards). It still decides the long-term architecture.
- **The real fork is wgpu.** Slint and iced (and NSH's GPU views) want the
  game image as a wgpu texture. Choosing one means either moving the
  presenter to wgpu, keeping ash behind wgpu-hal interop for the later
  consoles, or bridging ash images into wgpu. egui is the only candidate
  that drops into the current ash renderer unchanged.
- **NSH and GPUI are out for now.** Both lack a working GPU path on Windows
  and have no gamepad story. Worth rechecking in 6–12 months (NSH) and
  after GPUI's standalone release.

## Prototype plan

Top two: **egui** and **Slint**. Each prototype shows the same three
things on the running Game Boy core: a library grid, a pause overlay over
the live game, and controller-only navigation.

- **egui:** inside the current SDL3 + ash frontend, via `egui-ash-renderer`
  and a small SDL3-to-egui input layer.
- **Slint:** Slint owns the window on its wgpu renderer, with the Game Boy
  frame uploaded as a wgpu texture. This tests the look, the controller
  navigation and the Android story. The ash interop question is answered
  on paper here and revisited before the GPU-emulated consoles.

Judged on: how good it looks, how natural controller navigation feels,
code size, compile time, binary size and frame-time cost.

## Prototype results

The two prototypes shared the library scan, the SDL input and audio code,
and the menu navigation (`tessera_session::nav`), and showed the same
three screens with the same design. Measured on Windows 11 with a GTX
1070, a 19-game Game Boy library, and a release build.
`TESSERA_PROTO_DEMO=1` ran a scripted walk-through, which is how the
numbers and screenshots were taken. Once Slint was chosen, these two were
not kept. The two Slint spikes below were in `prototypes/`, deleted once
the Game Boy was finished; commit `b063fc0` is the last with them.

| | egui 0.36 + egui-ash-renderer 0.13 | Slint 1.19 (winit + FemtoVG) |
|---|---|---|
| Integration | Draws into our existing Vulkan render pass, after the game blit; we keep the window, the loop and the presenter | Slint owns the window and the event loop; SDL3 runs without video, for audio and gamepads |
| Game image | Our presenter: integer scaling, uploaded once | A Slint `Image` rebuilt from each new frame; `image-fit: contain` gives non-integer scaling (uneven pixels) |
| Frame pacing | One loop: emulate, draw, present on vsync. Steady 60.0 fps | Emulation on a 2 ms timer, Slint redraws on its own schedule. 50–58 redraws/s while playing, so frames get dropped or repeated |
| Keyboard | SDL scancodes, same as the game | Slint key *text* (layout-dependent, no scancodes), mapped back to SDL names by hand |
| GUI CPU time per frame | 0.03–0.16 ms (build + tessellate); drawing shares the frame's command buffer | 0.15–0.23 ms render (5 ms on the first frames) |
| Idle library screen | Redraws every vsync (could be made lazy) | Redraws only on change (~9 fps while idle) |
| Startup, window to first frame | ~1.0 s (Vulkan device + renderer) | ~0.3 s |
| Memory while playing | 122 MB working set | 95 MB working set |
| Code | 473 lines of Rust | 555 lines: 178 lines of `.slint` markup + Rust |
| Clean release build (desktop app alone: 83 s) | 89 s (+6 s) | 117 s (+34 s) |
| Rebuild after editing the UI | 17 s | 29 s |
| Binary (desktop app alone: 5.1 MB) | 10.0 MB | 16.9 MB |
| Crates in the build (desktop: 85) | 132 | 298 |

### How they compare

- **Look.** With the same design both look nearly the same (dark tiles, accent
  selection, pause card over the dimmed game, button hints). Slint got
  there with less effort. It has animated selection glow, menu highlight
  and scrolling with one `animate` line each, native text elision, drop
  shadows, and the system font. In egui each of those is hand-painted
  (titles needed manual clipping; animation is possible but manual) and
  it uses its own bundled font unless we load one.
- **Controller navigation.** Identical, because neither toolkit's focus
  system is used: our nav layer moves the selection and the GUI only draws
  it. Pad, keyboard and mouse all worked in both. This confirms that the
  nav layer, not the toolkit, is where controller support lives.
- **The game image is the real difference.** egui keeps Tessera in charge
  of the frame: integer scaling, vsync-locked pacing, and later the
  zero-copy path for GPU-emulated consoles all stay in our presenter.
  Slint takes over the window and the loop. To get correct pacing and
  scaling back we would draw the game ourselves underneath Slint (its
  OpenGL/wgpu rendering hooks, the interop marked unstable), which is
  what the research expected and the prototype now shows in practice.
- **Cost.** egui adds 47 crates, 5 MB and 6 s to a clean build; Slint adds
  213 crates, 12 MB and 34 s.
- **Upgrades.** `egui-ash-renderer` 0.13 still targets egui 0.36 while egui
  is at 0.38, so with egui we follow the renderer's pace (or maintain our
  own renderer; it is about 1,800 lines). Slint's 1.x API is stable.
- **Android.** Slint has its own Android backend. With egui, Android is
  our own SDL3 + Vulkan frontend, which we need for the game anyway, with
  egui drawn into it as on desktop.

## Slint spike

After trying both, Slint felt and looked more refined, and the feature list
(below) leans on things Slint does well: one layout on every platform,
polish, and user skins. So a spike (`prototypes/slint-spike`) tested
whether Slint can also do what the first Slint prototype got wrong. All
four tests passed.

```
cargo run --release -p tessera-proto-slint-spike -- <folder>
TESSERA_SKIN=prototypes/slint-spike/skins/shelf.slint cargo run --release -p tessera-proto-slint-spike -- <folder>
```

| Test | How | Result |
|---|---|---|
| **Pacing** | Emulation runs inside Slint's per-frame rendering hook, which then requests the next frame, so it is locked to the display instead of a timer | 60.0 renders/s over 30 s of play, 0 late frames, worst gap 16.9–17.2 ms. egui measured the same way: 60.0/s, 0 late, worst gap 17.8–19.4 ms |
| **Game rendering** | Slint renders with wgpu (`require_wgpu_30`); we share its device, upload the core's frame to a texture, run our own shader pass into a second texture at integer scale, and hand that to Slint as an image at 1:1 pixels | Even 5×5 pixels (the first prototype's were uneven); a CRT shader (scanlines + aperture mask) toggled from the pause menu; 0.65–0.69 ms per frame for emulation plus the game pass |
| **Multi-touch** | Slint's own touch handling turns two fingers into pinch/rotate gestures, so Slint buttons can't be held together. Instead raw winit touches (every finger, with ids) come through Slint's winit hook and are hit-tested against an on-screen gamepad that the skin draws | Two injected fingers (Windows touch injection) held D-pad Right and A at the same time; both reached the game |
| **Skins** | The whole UI is a `.slint` file compiled at startup by `slint-interpreter`; Tessera owns the logic and passes the skin data (games, selection, menu items, where the game image goes) | Two skins, `default` (the dark grid) and `shelf` (a light list with preview and a side-sheet pause menu), run from the same binary. A skin compiles in 0.2–0.3 s at startup |

The same winit hook gives physical key codes, which fixes the first
prototype's keyboard problem (key text instead of scancodes).

### Costs

| | Size | Clean release build |
|---|---|---|
| Desktop app, no GUI | 5.1 MB | 83 s |
| egui prototype | 10.0 MB | 89 s |
| Slint prototype (OpenGL renderer) | 16.9 MB | 117 s |
| Slint + wgpu renderer | 24.1 MB | – |
| Slint spike (+ wgpu, + skin interpreter) | 36.1 MB | 223 s |

- **Size.** wgpu adds 7 MB and the skin interpreter 12 MB. Some of this
  can come back by turning off Slint features we don't use (its OpenGL
  and software renderers), full LTO and stripping. Skins could also be
  an optional build feature, but they are the point of item 10.
- **Unstable APIs.** The wgpu and winit hooks are behind Slint's
  `unstable-wgpu-30` / `unstable-winit-030` features: they can change in
  a minor release and follow wgpu's major versions. Pin Slint to `~1.19`
  and upgrade deliberately.
- **Graphics layer.** This path means rendering through wgpu instead of
  our ash presenter. wgpu runs on Vulkan, Metal, DX12 and OpenGL/GLES,
  which also answers the "Vulkan or OpenGL?" question (item 4). Later
  GPU-emulated consoles would render with wgpu, or with raw Vulkan on a
  device shared with wgpu (shown in the [raw Vulkan spike](#raw-vulkan-spike)).
- **Iteration.** Editing a skin file needs no rebuild, only a restart
  (the built-in default skin is embedded, so editing that one rebuilds the
  binary: 73 s). Hot-reloading skins while running is possible later.
- **Startup.** About 1.1 s from the end of the library scan to the first
  frame (skin compile + wgpu), vs about 0.55 s for egui.
- **To fix upstream or work around.** Slint's default wgpu setup logs a
  `MAPPABLE_PRIMARY_BUFFERS` performance warning on discrete GPUs; we can
  pass our own wgpu configuration instead.

## Raw Vulkan spike

wgpu is enough for the UI and for consoles up to roughly the GameCube, but
accurate Xbox 360 and PS3 renderers need raw Vulkan: 360 EDRAM emulation
relies on `VK_EXT_fragment_shader_interlock`, both need runtime shader
translation to SPIR-V and low draw-call overhead, and wgpu has no
geometry shaders. A second spike (`prototypes/slint-vulkan`) checked that
such a renderer can live on the same GPU device as wgpu and Slint, with no
copies.

```
cargo run --release -p tessera-proto-slint-vulkan
SPIKE_HZ=30 cargo run --release -p tessera-proto-slint-vulkan
```

How it works:

1. Tessera creates the `VkDevice` itself with `ash`, with everything wgpu
   needs plus `VK_EXT_fragment_shader_interlock` and a second queue.
2. wgpu wraps that device (`device_from_raw`, `create_device_from_hal`)
   and Slint renders with it (`WGPUConfiguration::Manual`).
3. A raw Vulkan renderer (its own render pass, pipeline, SPIR-V and push
   constants) runs on its own thread and queue, drawing 1280×720 frames
   into three `VkImage`s at the game's rate.
4. Each image is wrapped as a `wgpu::Texture` (`texture_from_raw`) and
   shown by Slint as an image, with a Slint overlay drawn on top. Slint's
   frame hook shows the newest finished frame, and an image goes back to
   the renderer only after wgpu reports the work that used it as done.

| Test | Result (GTX 1070, Windows) |
|---|---|
| Extension wgpu doesn't know | `VK_EXT_fragment_shader_interlock` enabled on our device; wgpu and Slint run on it unchanged |
| Renderer | 59.95 frames/s at a 59.94 Hz target, 0.2–0.65 ms per frame (submit to fence) |
| Display | Slint at 59.9–60 fps showing every new frame, worst gap about 17 ms, overlay and animation on top |
| Game rate ≠ display rate | `SPIKE_HZ=30`: 30 new frames/s in a 60 fps UI; `SPIKE_HZ=50` (PAL): 50 new frames/s |
| Exit | Crashed in the NVIDIA driver (`nvoglv64.dll`) on every exit until fixed; see below |

**The exit crash.** With `WGPUConfiguration::Manual`, Slint keeps its
clones of the wgpu device in global state until the process exits, so the
`VkDevice` was destroyed during process teardown, after the NVIDIA driver
had started unloading. Bisecting showed it is not our device, the extra
extension, the second queue or the image wrapping: a device created by
wgpu itself, handed to Slint the same way, crashed too. Never destroying
the device (a no-op drop callback in `device_from_raw`; the OS reclaims it)
fixes it: 5 of 5 runs exit cleanly. Worth reporting to Slint: an explicit
way to shut its backend down would be cleaner.

So the plan for the GPU-heavy consoles holds: one Vulkan device that
Tessera owns, raw Vulkan renderers for the 360 and PS3 cores, wgpu for the
UI, presentation, shader passes and the simpler systems, and Slint on top.
On platforms without Vulkan (macOS via Metal) those cores would need
MoltenVK or their own path.

## Android spike

The first milestone after the decision: run the whole stack on a real
Android device before building on it (`prototypes/slint-android`). Device:
Retroid Pocket 5 (Snapdragon 865, Adreno 650, Vulkan 1.3, Android 13,
1920×1080). Built without Gradle: `cargo ndk`, then `aapt2`, `zipalign`
and `apksigner` in a script.

```
prototypes/slint-android/build-apk.ps1 -Release
adb logcat -s tessera
```

| Test | Result (Retroid Pocket 5) |
|---|---|
| **Startup** | First frame 250–370 ms after `android_main`, skin compile included (10–15 ms); 32.8 MB release APK |
| **Library** | 2,881 Game Boy files on the SD card listed in 0.11 s; the first frame with all 2,881 tiles 567 ms after start |
| **Pacing** | 60.0 renders/s, 0 late frames, worst gap 18–22 ms; emulation plus the game pass 2.3–4.6 ms, Slint 0.3–1.9 ms per frame. Integer scaling exact (7×, 1120×1008) |
| **Touch** | The on-screen gamepad held two buttons at once (D-pad and B, logged as "2 fingers down") |
| **Controller** | Built-in buttons, D-pad (reported as a hat), both sticks and analog L2/R2 all reach the game and the menus; Back opens the pause menu instead of leaving the app |
| **Skins** | `.slint` files in the app's storage folder switch from the pause menu while running, in 38–49 ms including the compile; an edited skin reloads with no rebuild; a broken skin shows its error and the current skin stays; the choice is remembered |
| **Our own device** | Tessera creates the `VkDevice` with `ash`, wgpu wraps it and Slint's Skia renderer draws with it (`set_requested_graphics_api` with `WGPUConfiguration::Manual`) |
| **Raw Vulkan renderer** | 1280×720 at 59.7–60.2 frames/s on queue 1, 0.7–1.1 ms per frame, shown by Slint at 60 fps with a menu, a toast and a skin switch on top |
| **App lifecycle** | Background and resume: Slint drops and rebuilds its surface on our device and the game and the raw renderer carry on. Activity destroyed and restarted in the same process: our device is reused and the renderer thread stopped |

What it took, or still needs:

- **Slint's Android backend has no input hook.** It handles touch itself
  (pinch gestures, as on desktop), drops gamepad buttons and doesn't
  enable the stick axes. The spike carries a patched copy of the backend
  (now `vendor/`, a small `set_input_filter` hook) that sees every
  raw event first. To propose upstream, as the Android counterpart of the
  winit hook.
- **Skia, not FemtoVG.** On Android Slint draws with its Skia renderer
  through wgpu 30. The rust-skia prebuilt is built with NDK r27 and needs
  a libc++ symbol (`std::__ndk1::__hash_memory`) missing from NDK r29; a
  small Rust shim supplies it. Dropping the shim needs a matching NDK or a
  newer prebuilt.
- **No `VK_EXT_fragment_shader_interlock` on the Adreno 650** (driver
  2023-09-27). Accurate 360 EDRAM emulation leans on it, so Android needs
  a fallback path for that (or newer Adreno/Mali drivers); check other
  GPUs before the 360 work.
- **Android quirks, fixed:** the system shows the soft keyboard on resume
  for Slint's text-input view (`windowSoftInputMode="stateAlwaysHidden"`);
  when an activity ends, the window callbacks and the app state hold each
  other, so work it started (the renderer thread) has to be stopped
  explicitly; Slint's build script can't parse the `android-37.0`
  platform folder name (worked around with `ANDROID_JAR`).
- **Android quirk, fixed (2026-12-12):** while the window is in touch mode
  (always at launch), Android spent the first key press on giving focus to
  Slint's text-input view, so keyboards and key-based D-pads lost one
  press. `TesseraActivity` gives NativeActivity's own view focus instead,
  and Android lets the press through when a view already has it.
- **Not done:** audio (AAudio), immersive full screen (the navigation bar
  shows), display-synced pacing (the timer-driven 59.73 Hz core repeats
  0–11 frames per 3 s on a 60 Hz display), and a Mali device.

## Feature requirements

The feature list from 2026-12-06, and what each needs:

| # | Requirement | Slint (spike path) | egui | Notes |
|---|---|---|---|---|
| 1 | Dual screens (DS, 3DS, dual-screen devices) | ✅ | ✅ | Layout (side by side, stacked, gap, swap) is ours either way: with Slint the skin places two game images. A second physical display needs platform work in both |
| 2 | Resolution scaling | ✅ | ✅ | Internal upscaling is the core's renderer; the spike's game pass already does integer output scaling on the GPU |
| 3, 7 | Expected defaults, Advanced settings, easy for everyone | ✅ | ✅ | A design rule; the settings schema can tag each option Basic or Advanced |
| 4 | Vulkan / OpenGL | ✅ via wgpu | ✅ | wgpu covers Vulkan, Metal, DX12 and GL/GLES (fallback for weak Android drivers) |
| 5 | One layout on every platform | ✅ strongest | ✅ | Slint's Android backend has the wgpu interop feature too (untested) |
| 6 | Touch everywhere, incl. Windows handhelds | ✅ (raw touches) | ✅ | Menus use the toolkit's touch; the on-screen gamepad uses raw touches in both |
| 8 | ROM/BIOS folders | – | – | Library code: identify by header/hash, accept folder-name variants, create the structure only when missing, renaming only as an opt-in "Organize" action with a preview |
| 9 | Dev tools | ⚠️ | ✅ | Slint can do tables and viewers with more work; egui is the stronger tool. Running egui dev tools beside a Slint UI (separate window, or rendered to a texture) is untested |
| 9 | Shaders, fps overlay, controller | ✅ | ✅ | Shown in the spike: shader pass, nav layer. RetroArch shader presets via `librashader` (has a wgpu runtime) |
| 10 | Themes, skins, mods | ✅ full layouts | ⚠️ colors/fonts | Runtime `.slint` skins, shown in the spike |

## Decision

**Slint**, decided 2026-12-06. The spike removes the reasons the first
Slint prototype fell short: pacing, pixel-exact scaling, shaders,
multi-touch and physical keys all work, and Slint keeps its strengths in
look, one layout everywhere and real skins, which is what the feature
requirements lean on. The raw Vulkan spike shows the 360/PS3 path fits
under it. egui would have been quicker for us to build with; Slint is
better for the people using Tessera.

The shape of it:

- **UI:** Slint, with the layout in `.slint` skins loaded at runtime and a
  built-in default skin. Tessera owns the logic and passes the skin its
  data.
- **Graphics:** wgpu for the UI, presentation, shader passes and the
  software-rendered systems. One device that Tessera creates, so raw
  Vulkan renderers (360, PS3) can share it.
- **Input:** our own nav layer for controller and D-pad navigation; raw
  winit touches for the on-screen gamepad; physical key codes from winit.

What it costs, accepted: binary size (36 MB vs 10 MB before trimming),
unstable interop APIs to track (pin Slint to `~1.19`), and moving the
presenter from our ash code to wgpu.

Open questions for the first milestone, in order:

- **Android first.** Done on Adreno (see [Android spike](#android-spike)):
  the wgpu interop, touch, controllers, skins and a shared raw Vulkan
  device all work. Still to check on a Mali device; propose the input hook
  to Slint.
- Trim the binary (Slint features, LTO) and decide whether skins ship in
  every build.
- Check the wgpu interop and the winit hook on macOS, and the shared raw
  Vulkan device on other GPU vendors.
- Report the exit-time device destruction to Slint, or keep the leak
  workaround.
- Decide where dev tools live (egui beside Slint, or Slint).
- Define the skin contract properly (versioned properties and callbacks,
  what a skin may and may not do).
