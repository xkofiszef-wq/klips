<img src="server/public/icon.svg" width="72" alt="">

# Klips

Klips keeps the last seconds of your game. When something good happens, press F8 and it becomes a clip.

It runs on 64-bit Windows 10 and 11. The program is written in Rust, ffmpeg does the recording, and the window is a web page shown by WebView2. The window speaks English and Polish.

![The library with clips from two games](server/public/gold.webp)

## What it does

- Waits next to the clock and starts capturing when it sees a game. It can also capture the whole screen all the time.
- Saves clips from 5 seconds to 5 minutes, with up to five keys or mouse buttons for different lengths.
- Makes long recordings and screenshots.
- Records at up to 144 FPS in H.264 or HEVC. The graphics card does the work (NVIDIA, AMD or Intel, but only NVIDIA has been tried so far), or the processor when the card cannot.
- Puts sound on separate tracks: everything together, the computer, the microphone and Discord.
- Cuts parts out of a clip, changes its speed, volume and shape, and saves the result as a copy.
- Mutes the computer, the microphone or Discord in a clip you already have, if it was recorded with separate tracks.
- Keeps people, tags, albums and bookmarks for each clip. The search finds people and tags too.
- Deletes many files at once: the bin button lets you pick them, and they go to the Recycle Bin.
- Makes a link to a clip in one click, for clips up to 95 MB. Links stop working after 3 days.
- Plays its own short sound after saving, or one you choose. That sound never ends up in a clip.

## Install

Download [Klips-Setup.exe](https://github.com/xkofiszef-wq/klips/releases/latest/download/Klips-Setup.exe) and run it. It brings its own ffmpeg and does not need an administrator. The installer is not signed, so Windows may warn about it.

## Updates

An installed Klips (0.5.0 or newer) updates itself. Every time it starts, it asks GitHub for a new version, installs it and opens as the new one. Without the internet it opens as it is.

While it runs, it asks again a minute after the start and then every 6 hours. It installs what it finds when the window is closed and nothing is being captured, or the next time it starts. To get it at once, right-click Klips next to the clock and pick "Check for updates".

Every version is signed, and Klips refuses a file with a wrong signature. If the new version does not start, the old one comes back. ffmpeg is not part of these updates.

## Keys

| Key | What happens |
| --- | --- |
| F8 | Saves the last 30 seconds |
| F9 | Starts a long recording, and stops it |

Both can be changed in the settings, where you can also set a key for screenshots. Clips are saved in the `Klips` folder inside your Videos folder.

## Separate sound tracks

Track 1 has everything, because most players only play the first one. The rest are for editing:

| Microphone | Track 2 | Track 3 | Track 4 |
| --- | --- | --- | --- |
| On | Computer | Microphone | Discord |
| Off | Computer | Discord | |

While Discord is open, Klips records every other program on its own. A program that has just started making sound can lose its first 2 seconds that way.

In the editor, the speaker button shows these parts and lets you turn each one off. A saved copy keeps every track in its place, but the ones you turned off are silent.

## Keys in the editor

| Key | What happens |
| --- | --- |
| Space | Plays and stops |
| Left, Right | Jumps 5 seconds |
| Page Up, Page Down | Opens the clip before or after this one |
| B | Adds a bookmark, or removes the one under the white line |
| M | Mutes the player |
| S, Delete | Splits the clip, takes a part out |
| Ctrl and the mouse wheel | Zooms the timeline |

![Cutting a clip](server/public/editor.webp)

## Build

You need [Rust](https://rustup.rs) with the Visual Studio C++ tools, and ffmpeg in `PATH`:

```powershell
winget install Gyan.FFmpeg
cargo run --release
```

The installer also needs NSIS. This makes `target\Klips-Setup-<version>.exe` and takes a few minutes, because ffmpeg is big:

```powershell
winget install NSIS.NSIS
.\installer\build.ps1
```

To publish a version, change the number in `Cargo.toml`, run `build.ps1` and then `node installer/publish.js`, which signs it and says what to do next. Only the owner of the key can do that.

Run the tests with `cargo test`. Set `KLIPS_DATA` to an empty folder to try Klips without touching your own settings.

## The page with the clips

`server/` is the site at [klips-gg.pages.dev](https://klips-gg.pages.dev). It runs on Cloudflare Pages and keeps the clips in an R2 bucket named `klips`. To try it on your computer:

```powershell
cd server
npx wrangler@4 pages dev --port 8799
```

The 3D picture on the home page is in `server/scene/scene.js`. After a change run `npm install` and `npm run build` in `server`, which writes `public/scene.js`.

Build Klips with `KLIPS_SERVER` set to `http://127.0.0.1:8799` and it will send links there.

One person can keep 2 GB and 40 clips at a time, less when the server gets full, and only videos get in. Anybody can report a clip on its page, and it goes away when 3 people have done that. The reports lie in the bucket under `reports/`. `node --test server/test.mjs` tries to break these limits.

The limits and the number of days are in `server/wrangler.jsonc`. If you change the days, change `LINK_LIFE` in `src/link.rs` too. `server/old-address.jsonc` is for the old address: it sends people to the new one and removes old clips every night.

## Where things are

| Folder | What is inside |
| --- | --- |
| `src/` | The program. `recorder.rs` runs ffmpeg, `audio.rs` collects the sound, `games.rs` notices games, `update.rs` brings new versions |
| `ui/` | The window. Polish texts are in `polish.js` |
| `server/` | The site and the links |
| `installer/` | The installer and the icons |

## Licences of other people's work

The installer contains ffmpeg from [gyan.dev](https://www.gyan.dev/ffmpeg/builds/), under GPL 3. The Archivo font is under the SIL Open Font License. Both licence texts are installed with Klips. The site also uses [three.js](https://threejs.org), under the MIT licence.
