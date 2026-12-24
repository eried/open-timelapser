# Open Timelapser

[![Latest release](https://img.shields.io/github/v/release/eried/open-timelapser)](https://github.com/eried/open-timelapser/releases)
[![License](https://img.shields.io/github/license/eried/open-timelapser)](LICENSE)
[![Downloads](https://img.shields.io/github/downloads/eried/open-timelapser/total)](https://github.com/eried/open-timelapser/releases)
[![Donate](https://img.shields.io/badge/Donate-PayPal-00457C?logo=paypal&logoColor=white)](https://www.paypal.com/donate/?hosted_button_id=AEB2RPZHNRTKG)

![Open Timelapser on a PC, steered with a phone](docs/main.jpg)

Open-source app that turns a card full of photos, 360 or flat, into a steady timelapse, ready to post.

The camera is *almost* still, the wind disagrees, and somebody always walks past with a headlamp (me). This fixes that. No ads, no accounts, no cloud, no subscriptions.

## Features

* **Steady.** Lines up photos that are *almost* aligned. Wind happens
* **Bad photos out.** Finds the black frames, the headlights, and you walking past with a headlamp
* **Look around.** Record the camera move with the mouse, a game controller, or any phone: scan the code and drag, nothing to install. Waving it like a crazy person needs the Android app (soon)
* **Speed ramps.** Slow for the aurora, fast for the three hours of nothing
* **Missing photos.** AI makes the ones the camera forgot. It runs on your PC, not in a cloud
* **Star trails, clock, colours, music.** The fancy stuff
* **Hide the mount.** What tripod?
* **Export.** Vertical for the phone people, or the whole 360

## Cameras

| Status | Cameras |
|---|---|
| **Works** | DJI Osmo 360 II (`.OSV` clips straight from the card) · Insta360 X5 (stitched 360 JPGs) |
| **Should work** | Any folder of JPGs, stitched 360 or flat |
| **Not yet** | Insta360 `.insv` files |

I only have these two. Yours does something weird? 👉 [open an issue](../../issues)

## Download

### Windows

From [releases](../../releases):

* `*-setup.exe`: the normal one
* `*.zip`: unzip and run, no installing

Windows may say it doesn't know me. We never met, it's fine: **More info → Run anyway**

*Needs 64-bit Windows 10 (2004) or newer and a graphics card with DirectX 12. Osmo clips also need Microsoft's "HEVC Video Extensions" from its Store, which many PCs already have*

### Linux

From [releases](../../releases):

* `*-linux-x64.deb`: Ubuntu, Debian, Mint. `sudo apt install ./OpenTimelapser-*.deb` brings FFmpeg along
* `*-linux-x64.tar.gz`: everybody else, unpack and run `opentimelapser`

Videos go through your system's FFmpeg. If it's missing, the app tells you what to type

*Needs 64-bit Ubuntu 22.04, Debian 12 or newer, and a graphics card with Vulkan*

### Mac

Soon. It builds, I just have to teach Apple who I am

### Build it

Needs [Rust](https://rustup.rs) and [Flutter](https://flutter.dev), plus Visual Studio with C++, Xcode, or clang and the GTK packages:

```sh
tool\get_rife.ps1        # the AI part, optional. sh tool/get_rife.sh linux|macos elsewhere
tool\build_windows.ps1   # Windows
sh tool/build_linux.sh   # Linux
sh tool/build_macos.sh   # Mac
```

## Roadmap

- [x] Windows
- [x] Linux
- [x] Any phone as remote control
- [x] Osmo 360 clips without DJI Studio
- [ ] Microsoft Store
- [ ] The whole app on Android, and steering by waving the phone (being tested, not in the releases yet)
- [ ] Mac
- [ ] iPhone

## Thanks

* [RIFE](https://github.com/hzwer/ECCV2022-RIFE) and [rife-ncnn-vulkan](https://github.com/nihui/rife-ncnn-vulkan), for the photos that never existed
* The aurora, for showing up. Sometimes

[Apache 2.0](LICENSE). Not affiliated with DJI or Insta360, I just own too many of their cameras.
