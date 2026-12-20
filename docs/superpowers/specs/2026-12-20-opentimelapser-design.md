# OpenTimelapser: design

Date: 2026-12-20. Status: approved by the user on 2026-12-20.

Source of decisions: the user's answers on the decision page (https://claude.ai/artifact/CcREcTUsr3FwQqD83QvQfS). Items marked **[my call]** were chosen by Claude and can be changed.

## 1. Intent

The user shoots long 360 timelapses (aurora nights, road trips) that are almost aligned but not quite, with headlights, headlamps and black frames in between. They want to open a folder, get a clean and steady timelapse, frame it by moving naturally (mouse, finger, phone gyro) while the sky plays slower or faster, and export fast.

**First finished video:** a vertical 9:16 clip that goes into a phone editing app and then to Instagram as a story or reel.

**Why build it:** camera makers' editors only serve their own files, and the user wants alignment, bad-frame handling, speed-controlled move recording and analysis in one open-source app.

## 2. Goals, non-goals, anti-goals

Goals
- Windows first, then Android, then Mac, later iPhone, from one codebase.
- Smooth scrubbing and playback, with rendering on the graphics card.
- Original photos are never modified. Every edit can be undone.
- Full 360 export stays available for reframing in other software.

Non-goals for now
- GoPro support. The user has a HERO7 and says it is not important.
- ProRes or picture-sequence masters, watch folder, Mac mini export queue (not picked).
- Accounts, cloud, telemetry.

Anti-goals: it fails even if it works when
- evening out brightness flattens a real aurora burst;
- good frames vanish without the user being able to see and restore them;
- the preview stutters while recording a move.

## 3. Constraints and measured facts

- Development PC: RTX 5070 Ti Laptop, Core Ultra 9 275HX, 63 GB RAM, Flutter 3.50.2, Rust 1.93, Visual Studio 2026, Android NDK 28.2.
- Test phone: HTC U23 pro, Android 13, gyroscope and rotation vector sensors, H.264 and HEVC encoders, about 21 GB free.
- X5 stills: stitched 2:1 JPEG, 5888 x 2944, 10 to 13 MB each.

| Set | Frames | Interval | Findings |
|---|---|---|---|
| 10 March | 128 | 23 s | 4 px drift, headlamps, real brightening of more than 2x when the aurora spreads |
| 12 March | 57 | 28 s | 52 px sideways drift and back |
| 2 April | 1,232 | 10 s | split over `Camera02` and `Camera03` (file counter wraps 999 to 001), about 1 px wobble, 16 frames jump more than 15% |

- All three sets end on a nearly black frame.
- At 30 photos per second, April lasts 41 s but 10 March only 4 s and 12 March 2 s. Short sets need a slower base speed to fill a reel.
- The sets are at `E:\DCIM\Camera02` and `E:\DCIM\Camera03`. For development they are copied (18.5 GB) to `D:\timelapse-samples`, outside the repository. **[my call]**
- The card was read at about 48 MB/s during the scan, so the April set (16.2 GB) takes about 6 minutes to copy.
- Baseline to beat: plain FFmpeg turns 5888 x 2944 JPEGs into HEVC at 16 fps on this PC.
- A 90 degree view uses about 1,472 source pixels, so a 1080 x 1920 vertical crop is close to native. Flat 4K is an enlargement, and the app says so.
- Osmo 360 II clips are `.OSV`: two 3840 x 3840 10-bit HEVC fisheye streams plus metadata (`dvtm_OQ102.proto`). The open-source readers found target the first Osmo 360.

## 4. Approaches considered

| Approach | Trade-off |
|---|---|
| **Flutter screens, Rust engine (picked)** | One UI for four platforms and one GPU engine. Handing GPU frames to Flutter needs platform code. |
| All Rust | Fewest parts and the most direct preview, with less native menus, text and touch on phones. |
| Web screens, Rust engine | Quick to design, least predictable preview speed on phones. |

Fallback if the GPU hand-off fails in milestone 0: copy finished preview frames into a Flutter pixel-buffer texture at preview size. It is slower but keeps the architecture.

## 5. Milestones

Each one after milestone 1 gets its own short design and plan.

| | Milestone | Contents |
|---|---|---|
| 0 | Prove the risky part | Rust/wgpu frame shown inside a Flutter window on Windows, scrubbing real frames. Pass: 99% of frames within 16.7 ms at 1920 x 1080, with no copy through main memory. If that can't be reached, use the fallback above. The user gets to try it before milestone 1 continues |
| 1 | **First reel** | Section 6 |
| 2 | Phone as controller | Section 7 |
| 3 | Motion editor and analysis | Speed curve with presets, alignment anchors, light presets, five comparison tools |
| 4 | Effects | RIFE or FILM in-betweens, then the ten extras in section 8 |
| 5 | Osmo 360 II | `.OSV` stitching, then the Bluetooth and Wi-Fi import experiment, then the `.OSV` export experiment |
| 6 | Phone on its own | Import, edit and export on Android |
| 7 | Mac, later iPhone | Built and tested on the Mac mini |

DJI Studio check: open the 360 MP4 from milestone 1 in DJI Studio. The result decides whether the `.OSV` export experiment is worth doing. Installing DJI Studio needs the user's go-ahead.

## 6. Milestone 1: first reel

### What the user does

1. **Open a folder or card.** The app lists the timelapses it found, joined across folders, each with length, interval and a strip of thumbnails.
2. **Pick one.** Small previews load first. Originals copy to disk in the background.
3. **See it cleaned.** Alignment, brightness and bad-frame results appear as lanes. Obvious bad frames are already out, the doubtful ones wait in a Keep / Exclude list.
4. **Frame it.** Choose 9:16, drag to look around, press Record and move while the speed slider runs the sky between 0.25x and 4x. Adjust smoothing. Retake as often as wanted.
5. **Export.** Vertical 1080 x 1920 for Instagram, or the full 360 MP4.

```
+-----------------------------------------------------------+
| April 2 night   1,232 photos   3 h 25      [9:16 v] Export|
|                                                           |
|                 picture, drag to look                     |
|                                       0.5x [=o===] Record |
|-----------------------------------------------------------|
| Frames  [thumbs........x....xx.........................x] |
| Camera  [~~~~~ take 2 ~~~~~~~~~~                        ] |
| Speed   [----- 0.5x recorded, off ------                ] |
| Light   [_____/\______________/\________                ] |
+-----------------------------------------------------------+
```

### Behaviour

**Finding timelapses.** Group by camera, file-name session stamp (`IMG_yyyymmdd_hhmmss_00_nnn`) and steady interval. A counter wrap or folder change does not split a set. Files without a known name pattern are grouped by capture time and interval. Plain (non-360) photo sets open too, with reframing limited to crop, zoom and rotate.

**Choosing a section and a length. [my call]** Two handles on the timeline mark the section to use, starting as the whole set. The user then picks how long the video should be (for example 15 s) or the photos per second, and the other follows. When the section has few photos for that length, the app shows the photos per second and says it may look choppy.

**What works while files arrive. [my call]** Reading, preview and analysis happen in one pass, so the card is read once. The thumbnails inside the photos fill the timeline first. Sharper previews, alignment and bad-frame results then appear from left to right as files arrive, and a move can be recorded on any part that is ready. Export needs the originals of the chosen section only. Folders already on an internal drive are used in place, not copied.

**Copying.** Originals from a card or camera go to a library folder the user chooses, after a free-space check. Copies are verified and resume after an unplug. The card is only ever read.

**Alignment.** Default: lock to the ground. Estimate yaw, pitch and roll per frame against a reference using still areas below the sky, rejecting areas that change. Frames with a weak match take an interpolated value and are marked. Controls in this milestone: on/off and strength. Anchors follow in milestone 3.

**Bad frames.** Compare each frame's brightness and alignment confidence with its neighbours, including the first and last frame.
- Excluded automatically: nearly black or unreadable frames.
- Sent to the review list: brightness jumps above the threshold (15% to start, adjustable) and frames with a weak alignment match.
- Frames waiting for review stay **in** until the user decides, and export says how many are left, with one tap to exclude them all. **[my call]**
- Excluded frames stay visible in the Frames lane and come back with one tap.

**Filling gaps.** The user asked how this is done. In this milestone there are two methods:
- *Blend*: average the aligned neighbours, weighted by time.
- *Motion*: estimate movement between neighbours and meet in the middle.

I hid good frames and rebuilt them. At 10 s between photos, motion was slightly closer in the sky (43.7 against 43.3 dB, better in 85% of 41 tests). At 28 s, blend was closer (41.1 against 40.1 dB, better in 88% of 16 tests). So **Auto** runs this same hide-and-rebuild test on a few good frames of each set and uses the winner. The user can override it. Gaps longer than 3 frames are closed rather than invented, and marked. **[my call]**

**Brightness.** Measure the ground only. Correct changes that come and go within about 5 frames, and leave anything longer alone, because aurora lights the ground too. When unsure, leave some flicker rather than flatten the sky. **[my call]** Off and strength controls. Light presets follow in milestone 3.

**Blending.** Crossfade by default, or hold. Motion trail follows in milestone 3.

**Recording a move.**
- The move is stored against source time, so it stays attached to the same moment in the sky if speed changes later.
- The speed used while recording is saved with the take as a speed track that is **off**. In this milestone the user can switch it on or off. Editing it comes with the motion editor in milestone 3.
- Takes are kept side by side. Smoothing is adjustable afterwards and never destroys the raw take.
- How takes and keyframes combine **[my call]**: the timeline can hold different takes on different sections, with one active at any moment and an adjustable ease between them. Outside takes, the view holds the nearest framing. Hand keyframes are a correction on top of the take, so the take stays untouched. With no take, the keyframes are the framing.
- One move drives every flat format. Each format can have its own zoom. Tiny planet uses the move's direction only.

**Export.**

| Preset | Size | Codec |
|---|---|---|
| Vertical 9:16 | 1080 x 1920, 30 fps | H.264 |
| Flat 16:9 | 1920 x 1080 or 3840 x 2160 | H.264 or HEVC |
| Tiny planet | 1080 x 1080 | H.264 |
| Full 360 | 5888 x 2944, with 360 tags, aligned and cleaned, not reframed | HEVC |

All presets are 30 fps and use the chosen section, length, speed track and blending. Full 360 is the same video without the framing step, so both can be cut together. Export always reads originals, shows progress and can be cancelled without leaving a broken file.

### Parts

| Part | Job |
|---|---|
| `catalog` | Find files, read dates and camera, build sets, copy |
| `analyze` | Brightness, alignment, outliers, gap-fill test. Results cached per file |
| `project` | The edit, saved as versioned JSON in the library. Undo and redo |
| `render` | GPU pipeline: load, align, brightness, blend, project, output. Used by both preview and export |
| `encode` | Hardware encoding, with a system encoder fallback |
| `bridge` | API between Rust and Flutter |
| `app` | Flutter screens |

Rules: `render` takes a project and a time and returns a picture, so preview and export always match. Nothing but `catalog` touches the card.

### When things go wrong

- Damaged or cut-off photo: treated as an excluded frame, listed by name.
- Card unplugged: copying pauses and resumes on return. Previews keep working.
- Disk too full: said before copying, with the amount needed.
- No supported graphics encoder: falls back to the Windows encoder, with a notice.

### Done when

- The three sets above are found with the right frame counts, April as one set of 1,232.
- The black last frame is excluded in all three.
- On 12 March, remaining drift is 2 px or less at full size in 95% of good frames.
- On 10 March, the sky's brightness rise (9-frame median, start against peak) after correction is within 10% of the original.
- A chosen 15 s section of April exports as a 15 s vertical clip with the recorded framing.
- Recording and playback hold 60 fps in a 1920 x 1080 preview on this PC.
- Vertical export runs faster than real time (30 fps) on this PC from copied originals.
- The user puts a vertical clip on their phone and posts it or opens it in their editing app.

### Testing

- Generated 360 frames with known shifts, flicker, black frames and counter wraps, so results can be checked exactly.
- Reference-image tests for projection and blending.
- Local runs against the real sets. **The user's photos and locations are never committed.**
- Installer tried in Windows Sandbox.

## 7. Milestone 2: phone as controller

- The PC shows a QR code holding its local address and a one-time key. The phone app scans it and connects on the same Wi-Fi. No internet or account.
- The phone sends orientation and finger input. The PC sends back a small live preview.
- On the phone: hold to record, a thumb slider for 0.25x to 4x, a recentre button, pinch to zoom.
- It is one input among several: the engine treats mouse, touch and phone gyro the same way, so later the phone can also drive itself.
- The link only accepts the key from the QR code and closes with the app.

## 8. Later milestones, as decided

**Alignment anchors (3).** Ground (automatic), the car or mount (ignore the outside), something outside (ignore the car), or an area the user draws, plus strength per direction. This covers the road trip case.

**Light presets (3).** Starlight and aurora, sunset or sunrise, afternoon, daylight building site, road trip. Each sets the measured area, how quickly corrections react, and strength.

**Comparison tools (3).** Sky strip, two frames with a slider, difference view, time slice, graphs.

**In-between models (4).** RIFE (MIT) and FILM (Apache-2.0) are candidates to compare on the user's footage, next to morph-style blending. GIMM-VFI has no clear licence, so it is out unless that changes.

**Extras (4).** Follow the aurora, remove tripod or car, growing star trails, noise cleanup, day to night smoothing, colour and looks, cut to music, clock and place overlay, level the horizon, remove passing people and cars.

**Osmo 360 II (5).** OpenOSV (Apache-2.0) and Osmosis (MIT) are the starting points. Osmosis lists the Osmo 360 as unplanned, so wireless import may not work. USB stays the dependable route.

## 9. Open source

- **Name: OpenTimelapser [my call, from the user's suggestion].** On 2026-12-20 there was no GitHub repository or user, pub.dev or crates.io package, or .com/.app registration record under it, and a web search found no app. This is not a trademark check. Runners-up that were equally free: Spherelapse, Orblapse.
- **Licence: Apache-2.0 [my call].** It fits the code we expect to reuse. osvtoolbox is GPL-3.0, so it can be studied or run as a separate tool, not copied in.
- FFmpeg, if used, is an LGPL build linked dynamically, without x264 or x265.

## 10. Left to the builder

Crate choices, cache format, preview compression, alignment algorithm details, shader structure, state management in Flutter, and visual styling within the timeline-first layout.
