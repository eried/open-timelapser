# Osmo 360 .OSV clips: the app's own stitching

## Why
The user's Osmo 360 II records timelapses as `.OSV` clips. Today the app ignores them, and the
only route is exporting a 360 MP4 from DJI Studio first. The user wants the whole job in the
app, and later on the phone too (Android comes after the PC is finished), so the stitching
must be the app's own, on the graphics card, with no DJI software.

## Decided by the user (2026-12-22)
- **Own stitching** (picked over the camera's 1920×960 built-in preview and over going
  through DJI Studio): full quality, no DJI Studio, and the same code runs on the phone later.
- PC first; the phone gets this with the Android engine later.

## What a clip holds (measured on the user's card)
- Two video streams, one per lens: 3840×3840 HEVC Main10 (10-bit), 29.97 fps. Each video
  frame is one timelapse photo: the 2 h 20 min clip of 24 September has 1,674 frames, about
  one every 5 s.
- One MJPEG stream, 1920×960: the camera's own stitched equirectangular picture of each frame.
- Data streams (`djmd`, `dbgi`, `camd`, protobuf `dvtm_OQ102.proto`): model, firmware and
  serial numbers. DJI does not publish the lens calibration format.
- Windows here has the HEVC Video Extensions, so Media Foundation decodes both streams.
- All 16 clips on the card are tagged bt709 (the Normal colour profile, not log or HLG).
- Not every clip is a timelapse: 0024 (2,662 frames in 89 s) is ordinary video. The real gap
  between photos is not in the frame timing (always 29.97 fps). It is the recording time
  divided by the frame count: the clip's `creation_time` tag is the start (it matches the
  file name) and the file's modified time is the end. 0012: 8,368 s / 1,674 = 5.0 s;
  0021: 30,515 s / 3,814 = 8.0 s; 0024: 89 s / 2,662 = 1/30 s.

## Approaches
1. **Own stitching, fitted to the camera's preview (chosen).** Map each fisheye onto the
   sphere with a lens model, blend across the overlap. The lens values (centre, focal length,
   relative turn of the back lens, a small distortion term, and a gain per lens) are found
   once per clip by making the app's own low-resolution stitch match the camera's 1920×960
   preview over a few frames. That preview is DJI's own stitch, so this borrows DJI's
   calibration without reading their unpublished data.
2. Fit the lenses from the overlap alone (no preview). Works on any dual-fisheye camera, but
   the night sky gives little to match, so the seam drifts. **Not built now [my call]:** every
   clip has a preview; a clip without one gets a plain "this clip has no preview to line the
   lenses up with" message.
3. The built-in preview only, or DJI Studio. Rejected by the user.

## Design
Import, like a video import today:
- `.OSV` joins the video file picker, and the card scan lists `.OSV` clips with a thumbnail
  from the preview stream, their length and photo count. **[my call]**
- Opening one stitches it into a new photo folder (JPEG, quality 92), named and dated like a
  camera's, then opens it as a 360 timelapse. Progress and Stop as in video import; stopping
  leaves nothing behind; importing again makes a new folder.
- Output size 7680×3840. **[my call: the lenses give about 20 px per degree, about 7,300 px
  around; 7680 is the nearest common width.]** The long clip is about 1,674 × 6 MB ≈ 10 GB;
  the dialog shows the space needed before starting, and the free space.
- Keep one in N photos, as in video import.
- Photo times: photo k is dated start + k × interval, with start from `creation_time` and the
  interval from the recording time over the frame count. **[my call]** Intervals over 1 s are
  rounded to the nearest 0.5 s (camera intervals are whole or half seconds); shorter ones
  (ordinary video) are kept as they are.
- Colour: the stitch keeps the clip's look as recorded; the per-lens gain only evens the two
  lenses. **[my call: all clips are Normal profile; a log clip would stitch flat, for
  grading in the app.]** 10-bit is turned to 8-bit with the JPEG step, no tone change.

Engine:
- `osv.rs`: open the clip, read the two lens streams in step (Media Foundation, decoded to
  8-bit colour: the photos are 8-bit JPEGs, and resampling first changes nothing visible
  **[my call, amended while planning]**), and the preview stream.
- Photos carry their time in EXIF (`DateTimeOriginal` + `SubSecTimeOriginal`, camera local
  time from the clip's file name), model "Osmo 360 II" and size, exactly like a camera's, so
  the clock overlay and day/night read them unchanged.
- `stitch.rs` + `stitch.wgsl`: for each output pixel, its direction on the sphere → each
  lens's fisheye position (equidistant model with one distortion term) → colour, blended
  across the overlap by a feathered weight, gains applied. One render per photo.
- Lens fit: a coarse-to-fine search over the lens values, scored by the colour difference
  between our 480×240 stitch and the preview, over 4 frames spread through the clip. The
  values are saved next to the photos, so a second import is instant to start.
- The fisheye circle edge is found from the picture (it is black outside), which seeds the
  centre and size.

## Tests
- A synthetic world (sharp edges, a grid) projected into two fisheyes with known lens values:
  the stitch puts every grid line back within 1 px at 1920 wide.
- The fit, given the synthetic fisheyes and a preview made from the true values, recovers the
  values: centre within 2 px, turn within 0.2°.
- Gains: one lens 20% darker comes back even across the seam.
- Stop part way leaves no folder; import again gives a new folder.
- Times: a clip started at 20:06:39 UTC with 1,674 frames ending 8,368 s later gives photos
  5.0 s apart from 20:06:39; 2,662 frames over 89 s stay 1/30 s apart.
- Real clips (not committed; run only when the card is present): the 0015 clip stitches, its
  seam difference is close to the preview's, and a picture is saved for the user to look at.
- App: `.OSV` in the picker and the card list; the import dialog shows the space needed.

## Not now
- The `.OSV` export experiment and wireless import (separate, later).
- Gyro levelling from the clip's data streams (the app's own levelling already works).
- Android decoding (comes with the Android engine).

## Left to the builder
Blend band width, search steps, how the two streams are kept in step, and the exact
progress wording.
