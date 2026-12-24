# SideTune

A tiny music player that lives at the edge of your Windows screen. Search a song, click it,
and similar songs keep playing after it. No browser inside, no account, no API key.

At rest it's only a slim tab at the side. Point at the tab and the player slides in; move
away and it slides out again. The music keeps playing.

## Using it

| Do this | To |
| --- | --- |
| Point at the tab (or click it) | Bring the player out |
| Move the mouse away, or press Esc | Send it back; music goes on |
| Click the pin | Keep it open |
| Type and press Enter | Search songs |
| Click a result, or ↓ ↑ then Enter | Play it |
| Click the small player under the results | Go back to the song playing |
| Drag an empty part of the player | Move it, or put it on the other side or screen |
| Scroll over the player | Change the volume |
| Press Space (after clicking a result) | Play or pause |
| Click ⋯, or right-click | Start with Windows, change sides, or quit |

It stays out while you type, and for a few seconds after. It hides itself, tab and all,
while something is full screen. The tab's light shows how much of the song has played. The
colours come from the album cover.

Its position and volume are kept in `SideTune.ini`, next to the app.

## Building it

```powershell
cargo build --release
```

If the linker says it "cannot open file", the folder's path is too long: move the project
somewhere short, such as `C:\dev\sidetune`.

`cargo test --release` checks searching, streaming and seeking against the real service.

## How it works

- `src/yt.rs` asks YouTube Music's web API for songs, similar songs and a song's audio link.
- `src/stream.rs` downloads the song into memory while it plays. Nothing is saved to disk.
- `src/app.rs` is the window: what it shows, and when it comes and goes.
- `src/draw.rs` draws it with plain Windows calls, and picks its colours from the cover.

The approach (which requests to make, and playing them through rodio) comes from
[ytm-rs / Aeri](https://github.com/grapedjuice/ytm-rs). The code here is its own.

## Good to know

This is an unofficial client. YouTube's terms don't allow playing its audio outside its own
players, so use it at your own risk and don't publish it as a product. It can also stop
working whenever YouTube changes something; the client details in `resolve` in `src/yt.rs`
are the first place to look.
