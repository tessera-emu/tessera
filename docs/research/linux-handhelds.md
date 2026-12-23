# Linux handhelds (Anbernic and similar)

Notes from an investigation in December 2026 into running Tessera on
Anbernic's non-Android handhelds: their stock Linux firmware and the
community systems people install on them. Nothing here is built yet.

## Summary

Tessera can run on these devices, but not as it is built today. The app
needs **Vulkan** (`crates/gpu` turns on only wgpu's `vulkan` backend, plus
the `ash` presenter) and a **desktop window** (the desktop frontend opens
its window through winit). Most of these systems offer **OpenGL ES** and no
X11 or Wayland session. The emulation side (`core`, `cpu`, `systems/*`) is
portable and needs nothing; the work is all in the display layer.

## The devices and their systems

| System | Anbernic devices | How things reach the screen | Vulkan |
|---|---|---|---|
| **ROCKNIX** | H700 family (RG35XX Plus / H / SP / 2024 / Pro, RG40XX V / H, RG CubeXX, RG34XX, RG28XX), RK3566 (RG353), RK3326 (RG351) | Mainline Linux, Mesa Panfrost (GL / GLES 3.1), Sway (Wayland) under EmulationStation | RK3566: yes in recent builds (Mali blob or PanVK). H700 and RK3326 (Mali-G31): not in practice; upstream PanVK is experimental there |
| **muOS** | H700, A133 | No DRM/KMS: only `/dev/fb0` and Arm's Mali driver (`/dev/mali0`, fbdev EGL, GLES 2/3). Works through muOS's own SDL2, which has a Mali framebuffer video driver upstream SDL doesn't | No official support; a patched route exists |
| **Knulli** (Batocera-based) | H700 family | Panfrost, per community wikis | Wikis say yes; nothing official found, and upstream Mesa contradicts it for Mali-G31 |
| **ArkOS / dArkOS** | RK3326, RK3566 | Debian / Ubuntu-based, Mali driver | dArkOS added Vulkan on RK3566 in April 2026 |
| **Anbernic stock OS** | H700 family | Linux 64-bit; base not documented, likely the same framebuffer-and-Mali setup as muOS | Unlikely |
| GarlicOS / MinUI | original RG35XX | 32-bit ARM, PowerVR SGX544 | Not worth targeting |

GPUs: H700 and RK3326 have a Mali-G31 (Bifrost); RK3566 has a Mali-G52
(Bifrost).

## Path, easiest first

1. **Add an OpenGL ES path.** Turn on wgpu's `gles` backend next to
   `vulkan` in `crates/gpu` and the app, try Vulkan first and fall back to
   GLES. Everything below depends on this.
2. **ROCKNIX first.** Sway gives a real Wayland session, so winit plus wgpu
   on GLES should work with little change. That covers the most Anbernic
   devices with one image; RK3566 can keep Vulkan.
3. **Knulli and ArkOS.** No desktop session: use Slint's LinuxKMS backend,
   which draws straight to the display with OpenGL ES through GBM / EGL
   (`SLINT_BACKEND=linuxkms-femtovg`). `SLINT_KMS_ROTATION` fixes panels
   mounted sideways; `SLINT_DRM_OUTPUT` picks the display.
4. **muOS and the stock OS last.** Without DRM/KMS, LinuxKMS can't work.
   Either a custom Slint platform that creates the GLES context on the
   framebuffer through the system's Mali library (fbdev EGL) and renders
   with FemtoVG, or Slint's software renderer copying to `/dev/fb0`.
   Software rendering is enough for the Game Boy at 640×480; later systems
   need the GPU. Keep SDL3 for audio and gamepads only: upstream SDL3 has no
   video driver for the Mali framebuffer.
5. **Ship through PortMaster**, which already runs on all of these
   systems: one package, a launch script per system that picks the backend.
   Build against an old glibc (PortMaster's porters build on Ubuntu 20.04
   for this reason; `cargo zigbuild` can target an older glibc from any
   host).

## Similar projects to learn from

No PortMaster port is quite like Tessera, but the engine ports come close:
one player program with its own interface that runs content the user
supplies.

- **ScummVM**: the best model. One program runs many "systems" (adventure
  game engines), has its own launcher and uses game data the user brings,
  the same shape as Tessera. ROCKNIX lists it with its engines.
- **EasyRPG, Pico-8, TIC-80, LÖVE**: players for RPG Maker games, fantasy
  consoles and Lua games. PortMaster ships an aarch64 build of every major
  LÖVE version, and many "game" entries are packaging around these engines.
- **Moonlight**: a true app (a game-streaming client), listed under Apps
  next to PortMaster itself on CrossMix-OS. ROCKNIX also lists a media
  player and a music player under "Other".

Outside PortMaster:

- **[Ruffle-Handheld](https://github.com/SilverPsychoo/Ruffle-Handheld)**:
  Ruffle (a Flash emulator written in Rust) packaged for these systems. Its
  muOS issue, a "kmsdrm not available" panic fixed by switching SDL to the
  Mali video driver, is the exact problem Tessera would hit.
- **[Halo CE on the RG35XX H](https://github.com/kirklandsig/halo-ce-anbernic-rg35xx)**:
  a native H700 port under Knulli that routes SDL3 calls through the
  system's own SDL2 to reach the Mali framebuffer.

No PortMaster port written in Rust turned up, but a port is a shell script
that launches a binary, so the language doesn't matter.

## Distribution routes

- **PortMaster** (see the
  [PortMaster-New repo](https://github.com/PortsMaster/PortMaster-New) and
  the [packaging guide](https://portmaster.games/packaging.html)): each port
  is a folder with `port.json`, a launch script, a README, a screenshot and
  the port's files. Copy the layout from the ScummVM or LÖVE entries.
- **Bundled with a system**: most emulators on these devices don't come
  through PortMaster at all; the systems ship them. ArkOS and ROCKNIX
  include standalone emulators (PPSSPP and others) next to RetroArch. Once
  Tessera is stable, getting it packaged into ROCKNIX or Knulli as a
  standalone emulator would reach more people than PortMaster.

## Screen sizes

Most of these devices are 640×480 (RG35XX family, RG40XX, RG353), which the
4:3 designs in [docs/design/HANDOFF.md](../design/HANDOFF.md) cover (on the
`design-screenshots` branch until it merges). The RG CubeXX is 720×720 and
would need a square variant.

## Not verified

- Knulli's real graphics stack (DRM/KMS and Panfrost, or the Mali blob).
- Whether Anbernic's stock OS really works like muOS.
- Nothing has been run on a device yet. Next step: a ROCKNIX build on an
  H700 or RG353 with the GLES fallback from step 1.

## Sources

- ROCKNIX device pages: [RG34XX](https://rocknix.org/devices/anbernic/rg34xx/),
  [RG28XX](https://rocknix.org/devices/anbernic/rg28xx/),
  [RG353](https://rocknix.org/devices/anbernic/rg353pmvvs/)
- ROCKNIX releases: [20250115 (first stable H700 image)](https://newreleases.io/project/github/ROCKNIX/distribution/release/20250115),
  [20260701](https://newreleases.io/project/github/ROCKNIX/distribution/release/20260701),
  [20240517 (RK3566 Panfrost or Mali)](https://github.com/ROCKNIX/distribution/releases/tag/20240517),
  [20240329 (Sway introduced)](https://newreleases.io/project/github/ROCKNIX/distribution/release/20240329),
  [a fork's RK356X Vulkan notes](https://github.com/AveyondFly/distribution_rocknix/releases)
- PanVK status: [Mesa Panfrost docs](https://kusma.pages.freedesktop.org/mesa/drivers/panfrost.html),
  [Mali GPU architectures table](https://github.com/zenithblue-oss/panvk-kbase-android/blob/main/docs/MALI-GPU-ARCHITECTURES.md)
- muOS on H700: [no DRM/KMS, Mali fbdev only](https://github.com/RamazanKara/nightjar/issues/180),
  [SDL video driver issue](https://github.com/SilverPsychoo/Ruffle-Handheld/issues/4),
  [Vulkan on muOS (forum)](https://community.muos.dev/t/ppsspp-muxapp-with-vulkan-support/1873)
- Knulli: [HandheldWiki](https://handheldwiki.com/firmware/knulli/),
  [Emulation Database](https://emulationdatabase.com/os/knulli/),
  [a native H700 port under Knulli](https://github.com/kirklandsig/halo-ce-anbernic-rg35xx)
- ArkOS: [dArkOS v04232026 (Vulkan on RK3566)](https://newreleases.io/project/github/christianhaitian/dArkOS/release/v04232026)
- Slint: [LinuxKMS backend](https://docs.slint.dev/latest/docs/slint/guide/backends-and-renderers/backend_linuxkms/),
  [backends and renderers](https://docs.slint.dev/latest/docs/slint/guide/backends-and-renderers/backends_and_renderers/)
- PortMaster: [build environments](https://portmaster.games/build-environments.html),
  [porting guide](https://portmaster.games/porting.html),
  [packaging guide](https://portmaster.games/packaging.html),
  [PortMaster-New repo](https://github.com/PortsMaster/PortMaster-New),
  [legacy ports list](https://github.com/PortsMaster/PortMaster-Releases/blob/main/ports.md)
- Ports and apps on these systems: [ROCKNIX ports page](https://rocknix.org/systems/ports/),
  [CrossMix-OS PortMaster page](https://github.com/cizia64/CrossMix-OS/wiki/PortMaster),
  [ArkOS emulators and ports](https://github.com/christianhaitian/arkos/wiki/ArkOS-Emulators-and-Ports-information)
- Anbernic: [store listing (Linux 64-bit)](https://anbernic.com/en-de),
  [community stock-OS modifications](https://newreleases.io/project/github/cbepx-me/Anbernic-H700-RG-xx-StockOS-Modification/release/20260826)
