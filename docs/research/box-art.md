# Box art and video previews: read what's already on disk, then download by No-Intro name

Emulator frontends get box art in three ways. They read media that another frontend has already scraped. They download libretro-thumbnails, which are named by No-Intro name and need no account. Or they call ScreenScraper's API by ROM hash, which needs an account and has quotas, and which is the only common source of video previews. Tessera's library already has what each of these matches on: the No-Intro name from DAT matching (`Id::dat_name`), the ROM's file stem, and its CRC32 and SHA-1 ([crates/app/src/library.rs](../../crates/app/src/library.rs)). Today a tile shows the game's newest save-state picture or screenshot (`library::pictures`), and games without either get the gradient and initials from the [design handoff](../design/HANDOFF.md). Handhelds that run ES-DE often have gigabytes of scraped art already, so reading it is the most art for the least work. Video previews need either downloaded clips and a video decoder, which Slint doesn't include, or something only an emulator can do: run the game itself for a few seconds in the tile.

Researched 2026-12-13. Several details below come from community tools and forum posts rather than official documentation; each says so.

## Three sources, from least to most work

| Source | Matches by | Kinds of media | Account | Videos |
|---|---|---|---|---|
| Another frontend's media on disk (ES-DE, Pegasus, RetroArch) | ROM file stem, or No-Intro name for RetroArch | Whatever was scraped | None | If they were scraped |
| [libretro-thumbnails](https://github.com/libretro-thumbnails/libretro-thumbnails) | No-Intro name | Box art, title screen, screenshot, logo (PNG) | None | No |
| [ScreenScraper](https://www.screenscraper.fr/) API | CRC, MD5 or SHA-1, plus a system ID | 2D and 3D boxes, back covers, logos, screenshots, title screens, manuals, region versions, videos | A developer ID for Tessera, plus each user's own login | Yes |

TheGamesDB needs an API key, matches by name and has no videos ([thegamesdb gem](https://www.rubydoc.info/gems/thegamesdb); an [ES-DE commit](https://repo.retrodeck.net/Xargon/ES-DE/commit/c3de18dd96b249c707d7a6ded3c24c02b462b412) disables video scraping for it). IGDB goes through Twitch's developer agreement, and whether its cover art may be used commercially is unclear ([Twitch forum](https://discuss.dev.twitch.com/t/commercial-use-of-igdb-api/23567)). Neither adds anything the three above don't.

## Media other frontends already saved

**ES-DE** keeps media in `ES-DE/downloaded_media/<system folder>/<type>/<rom file stem>.png|jpg`. The types are `covers`, `3dboxes`, `backcovers`, `screenshots`, `titlescreens`, `marquees` (logos), `miximages` (a box, screenshot and logo combined into one image), `physicalmedia`, `fanart`, `manuals` (PDF) and `videos` (`.mp4`, `.mkv`, `.avi`, `.mov`, `.wmv`) ([RetroDECK scraping FAQ](https://repo.retrodeck.net/Xargon/Wiki/src/commit/11b0422176ea3992f69ed899543257d48fcccfe6/wiki-rtd/docs/wiki_faq/faq-scraping.md); [RetroDECK ES-DE guide](https://retrodeck.readthedocs.io/en/latest/wiki_frontend_guides/es-de/esde-guide/)). ES-DE generates the miximages itself. The `MediaDirectory` setting in `ES-DE/settings/es_settings.xml` moves the folder; empty means the default.

Seen on an Android handheld with a scraped ES-DE setup:

- **File names copy the ROM's file name exactly,** tags included, whatever naming the set uses: `10-Pin Bowling (U) [C][!].png` sits beside `10-Pin Bowling (U) [C][!].zip`. A GoodTools-named set gets GoodTools-named art, so a file whose stem doesn't match a No-Intro name still finds its art.
- **The system folder is ES-DE's folder, not the detected system.** A Game Boy Color game kept in the `gb` folder has its art under `gb`. Tessera has to look under the folder the ROM sits in, not under its own idea of the system.
- **The images are large,** about 250–850 KB PNGs. A thousand covers is a few hundred MB, and a scraped set of several systems runs to gigabytes. Tiles need small copies, decoded and scaled off the UI thread and cached.
- **Video scraping is off by default.**
- **`es_settings.xml` stores the user's ScreenScraper username and password in plain text.** Tessera should read only `MediaDirectory` from it and never log or copy the rest.

On Android, Tessera reads game folders through the Storage Access Framework, so the ES-DE folder would need its own grant, as the game folders do.

**Pegasus** looks in a `media/<rom file stem>/` folder next to the games or the metadata file, for `boxFront`, `box_front` or `boxart2D`, `logo`, `screenshot` and `video`. Images can be PNG or JPG and videos WEBM, MP4 or AVI. `metadata.pegasus.txt` can also name files with `assets.<kind>: <path>` ([Pegasus asset searching](https://pegasus-frontend.org/docs/user-guide/meta-assets/)).

**RetroArch** keeps `thumbnails/<playlist name>/Named_Boxarts|Named_Titles|Named_Snaps/<name>.png`. The playlist name is the No-Intro system name, such as `Nintendo - Game Boy`, and the file is named after the game's No-Intro name with ``&*/:`<>?\|"`` replaced by `_` ([RetroArch docs](https://docs.libretro.com/guides/roms-playlists-thumbnails)).

## libretro-thumbnails, downloaded by No-Intro name

libretro keeps one GitHub repository per system, such as `libretro-thumbnails/Nintendo_-_Game_Boy`, with `Named_Boxarts`, `Named_Titles`, `Named_Snaps` and `Named_Logos` folders. A single file downloads from GitHub's raw host with no key:

```
https://raw.githubusercontent.com/libretro-thumbnails/Nintendo_-_Game_Boy/master/Named_Boxarts/Tetris%20(World)%20(Rev%201).png
```

That URL returned 200, as did `Super Mario Bros. (World)` in `Nintendo_-_Nintendo_Entertainment_System`, on 2026-12-13. The Game Boy, Game Boy Color and NES repositories were all updated in the last few months. RetroArch's docs name `thumbnails.libretro.com` as the download host, but on the same day its index was empty and the same paths returned 404, so the GitHub repositories are the safer source.

Matching is exact: the name must be the No-Intro name, with the same character substitution as on disk. That is what `Id::dat_name` holds when the user has a No-Intro DAT. Without a DAT match there's nothing to look up, so a GoodTools-named set gets no art from here. Images are PNG, often at most 512 px ([libretro forum](https://forums.libretro.com/t/4-2-pc-boxart-questions/37619/4)). Per-system packs exist for a whole set at once ([RetroArch docs](https://docs.libretro.com/guides/roms-playlists-thumbnails)).

## ScreenScraper, by hash, with the user's own login

ES-DE, Skraper and Skyscraper mostly use ScreenScraper ([RetroDECK: about scraping](https://retrodeck.readthedocs.io/en/latest/wiki_management/about-scraping/)). Its `api2/jeuInfos.php` endpoint looks a game up by `crc`, `md5` or `sha1`, plus `systemeid`, `romnom` (the file name) and `romtaille` (the size), and returns its names, metadata and media URLs ([RetroPie forum example](https://retropie.org.uk/forum/post/106856); [Skyscraper modules](https://gemba.github.io/skyscraper/SCRAPINGMODULES)). These parameters come from community tools; the official documentation is on screenscraper.fr behind a login.

- **Two kinds of credentials.** Each program registers a developer ID and password with `softname`. Each user signs in with their own account, which sets their quota.
- **Quotas.** Requests are limited per hour and per day, and parallel connections per account. Unregistered users are turned away when the server is busy ([RetroHub scraping guide](https://retrohub.readthedocs.io/en/latest/user_guide/scraping/index.html); [Skyscraper forum thread](https://retropie.org.uk/forum/post/110971)).
- **Terms.** The API is for free programs only, unless ScreenScraper gives permission.
- **Matching.** The system ID has to be right or a hash won't match. Region preference decides which box is returned, and users report getting another region's art when the preferred one is missing ([RetroPie forum](https://retropie.org.uk/forum/post/223859)).

Tessera's hashes fit this directly. It would be an opt-in with the user's own login, mainly for videos and 3D boxes.

## How frontends play video previews

A theme gives the selected game a video slot. The still picture shows first; after a short delay the clip starts and loops, usually quiet or muted. If there's no video, the picture stays ([RetroPie forum on ES video settings](https://retropie.org.uk/forum/post/47729)). The clips come from ScreenScraper. They're short MP4s of a few MB each, so a few thousand games add up to gigabytes; that figure is an estimate.

Slint has no video element. Its examples decode with [FFmpeg](https://cdn.jsdelivr.net/gh/slint-ui/slint@1.16.0/examples/ffmpeg/README.md) or [GStreamer](https://cdn.jsdelivr.net/gh/slint-ui/slint@1.16.0/examples/gstreamer-player/README.md) and push each frame into an `Image`. GStreamer can hand frames over through EGL on Linux; elsewhere they go through CPU buffers. On Android, the platform's hardware decoder (`AMediaCodec` in the NDK) would avoid bundling FFmpeg.

**An emulator can make its own previews.** Two ways, neither needing a download, a decoder or anyone's artwork:

- **Run the game in the tile.** While a tile stays selected, run the core muted from the game's automatic save state for a few seconds. Systems as light as the Game Boy and NES run hundreds of frames per second headless, so this costs little.
- **Keep a few seconds of play.** When the user quits, save the last seconds of rewind history as a short loop beside the automatic state's picture.

Heavier systems would need the clip saved, not run live.

## What Tessera should do, in order

1. **Read local media.** ES-DE first, then Pegasus, then RetroArch. Match ES-DE and Pegasus by the folder and file stem, and RetroArch by `dat_name`. Keep the kinds apart (cover, 3D box, title, screenshot, logo, miximage) so a skin chooses which one a tile shows. Scale and cache tile-sized copies off the UI thread. On Android, ask for the ES-DE folder like a game folder.
2. **Download libretro-thumbnails** for games with a `dat_name` and no local art, from the GitHub repositories, into Tessera's own data folder.
3. **Try previews from the core** before adding a video decoder.
4. **Add ScreenScraper later,** opt-in with the user's own account, for videos and 3D boxes. Register Tessera's developer ID first.
5. **Never ship artwork.** Box art belongs to the publishers. Frontends download it on the user's device at the user's request, and Tessera should too: no art in the repository, test data or packages.
