# Microsoft Store listing

What goes into Partner Center for each submission. The package is `out/windows/*-store.msix`, made by `tool/package_windows.ps1 -Build`.

| Field | Value |
|---|---|
| Price | Free |
| Category | Photo & video |
| Website, support | https://github.com/eried/open-timelapser |
| Privacy policy | https://github.com/eried/open-timelapser/blob/build/first-reel/PRIVACY.md |
| Screenshot | `docs/main.jpg`, saved as PNG |

## Short description

Turns a card full of photos, 360 or flat, into a steady timelapse, ready to post.

## Description

Open-source app that turns a card full of photos, 360 or flat, into a steady timelapse, ready to post.

The camera is almost still, the wind disagrees, and somebody always walks past with a headlamp. This fixes that. No ads, no accounts, no cloud, no subscriptions.

Opens folders of JPG photos, stitched 360 or flat, and Osmo 360 clips (.OSV) straight from the card. For the clips Windows needs the "HEVC Video Extensions" from this Store; many PCs already have them. Insta360 .insv files are not supported yet.

## Features

- Lines up photos that are almost aligned
- Finds black frames, headlights and people walking past, and leaves them out
- Records the camera move with the mouse, a game controller or your phone's browser
- Speed ramps: slow for the aurora, fast for the three hours of nothing
- AI makes the photos the camera missed, on your own PC
- Speed that follows the beats of a song
- Star trails, clock and colours
- Hides the tripod
- Exports vertical, wide or the whole 360

## Why it needs runFullTrust

Open Timelapser is a classic desktop (Win32) app made with Flutter and Rust. It needs full trust to run as one, to use the graphics card through DirectX 12, and to read the photo folders and write the videos the user chooses.

## Notes for the testers

No account is needed. Choose a folder with a series of JPG photos to start. A graphics card with DirectX 12 is needed, and for Osmo clips the HEVC Video Extensions. Steering with a phone is optional; it uses the local network only, and Windows may ask about the firewall.
