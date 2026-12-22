# Osmo 360 .OSV Stitching Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Turn an Osmo 360 II `.OSV` clip into a folder of 7680×3840 360 photos stitched by the app, then open it like any timelapse.

**Architecture:** `osv.rs` reads the clip (MP4 headers by seeking, frames via Media Foundation). `stitch.rs` holds the lens model, a CPU stitcher (used for the fit and as the test reference), the fit against the camera's preview, and a GPU stitcher (`stitch.wgsl`) for the full-size photos. Import goes through the existing `import_video`/`video_info` ops and the existing VideoImport dialog; the card scan also lists clips.

**Tech Stack:** Rust (wgpu 31, windows 0.62 Media Foundation, jpeg-encoder 0.6, rayon), Flutter.

**Spec:** `docs/superpowers/specs/2026-12-22-osv-stitching-design.md`

## Global Constraints

- Output 7680×3840 JPEG, quality 92. Keep one in N photos (N from the dialog: 1, 2, 5, 10, 30).
- The camera card is only read. Never write, move or delete anything under the clip's folder.
- Never commit `.OSV` files, pictures from the card, serial numbers or the user's paths. Real-card tests run only when `OTL_OSV` names a clip, and write only to a temp folder.
- Photo k time = start + k × interval. Start: camera local time from the file name `CAM_YYYYMMDDhhmmss_…`; fallback `creation_time` (UTC). Interval = (file modified time − `creation_time`) / frames, rounded to the nearest 0.5 s when over 1 s.
- EXIF in each photo: `DateTimeOriginal`, `SubSecTimeOriginal` (3 digits), `Model` = "Osmo 360 II", `PixelXDimension`/`PixelYDimension`.
- Stop leaves no folder; importing again makes a new folder (same rules as `video_in::to_photos`).
- A clip without a preview stream fails with: "This clip has no preview to line the lenses up with."
- Lens fit values are saved to `<root>/lenses/<clip file name>-<size>.json` and reused.
- Space estimate: 6,000,000 bytes per photo until a real measurement replaces it (Task 7).
- Buttons as wide as their words. All words plain, no jargon in the app.

## Review Focus

1. A night clip whose 4 fit frames are nearly black: the fit must not drift. Fit frames are the 4 brightest of 8 evenly spaced candidates (Task 4 test `fit_ignores_dark_frames`).
2. A 1- or 2-frame clip (the card has several): import still works or says plainly why not; never a panic (Task 6 test `tiny_clips_import_or_say_why`).
3. A 0-byte `.OSV` (the card has these, from interrupted recordings): skipped by the scan, a clear error when picked (Task 1 test `empty_clip_is_an_error`).
4. The seam where the lenses meet at the top and bottom of the picture (zenith/nadir): no hole and no black wedge (Task 3 test `poles_have_no_holes`).
5. Running out of disk mid-import: stops with the OS error in words and leaves no half folder (Task 6 test `a_write_error_leaves_nothing`).

---

### Task 1: Clip facts from the MP4 headers

**Files:**
- Create: `engine/core/src/osv.rs` (add `pub mod osv;` to `lib.rs`)

**Interfaces:**
- Produces:
  - `pub struct Clip { pub path: PathBuf, pub frames: u64, pub lens: (u32, u32), pub has_preview: bool, pub start_utc: i64 /* s */, pub start_local: Option<i64> /* s, naive local */, pub interval_s: f64, pub bytes: u64 }`
  - `pub fn read(path: &Path) -> Result<Clip>` — seeks box headers only (never loads the file): `moov/mvhd` creation time (1904 epoch, v0 and v1), each `trak` handler + `stsd` codec (`hvc1`/`hev1` lens tracks, `jpeg`/`mjpa`/`mjpg` or a 1920×960 video track = preview), first lens track's `stsz` sample count.
  - `pub fn interval(start_utc: i64, end_utc: i64, frames: u64) -> f64`
  - `pub fn local_stamp(name: &str) -> Option<i64>` — parses `CAM_20260924220639_0012_D` to naive seconds.

- [ ] **Step 1: Write the failing tests** (in `osv.rs` `mod tests`; build a minimal MP4 in the test from `ftyp`+`moov{mvhd,trak×3}` with hand-written boxes)

```rust
#[test] fn headers_give_frames_and_start() {
    // two hvc1 tracks 3840x3840 with 1674 samples, one jpeg track 1920x960, mvhd v0 creation 2026-09-24T20:06:39Z
    let c = read(&write_fake(&dir, "CAM_20260924220639_0012_D.OSV", 1674, true)).unwrap();
    assert_eq!((c.frames, c.lens, c.has_preview), (1674, (3840, 3840), true));
    assert_eq!(c.start_utc, utc(2026, 9, 24, 20, 6, 39));
    assert_eq!(c.start_local, Some(naive(2026, 9, 24, 22, 6, 39)));
}
#[test] fn intervals_are_recording_time_over_frames() {
    assert_eq!(interval(0, 8368, 1674), 5.0);
    assert_eq!(interval(0, 30515, 3814), 8.0);
    assert!((interval(0, 89, 2662) - 89.0 / 2662.0).abs() < 1e-9);
}
#[test] fn empty_clip_is_an_error() { /* 0-byte file: Err containing "empty" */ }
#[test] fn version_1_mvhd_is_read() { /* 64-bit creation time */ }
```

- [ ] **Step 2: Run** `cargo test --release -p otl-core --lib osv::` — Expected: FAIL (module missing).
- [ ] **Step 3: Implement** `read`, `interval`, `local_stamp`. `interval_s` uses the file's modified time as the end.
- [ ] **Step 4: Run** the same command — Expected: 4 passed. Then, with `OTL_OSV` set to a real clip, run the ignored test `real_clip_headers` (prints frames, interval) — Expected for 0012: 1674 frames, 5.0 s.
- [ ] **Step 5: Commit** `OSV: read a clip's frame count, start and interval from its headers`

### Task 2: Photos carry camera EXIF

**Files:**
- Modify: `engine/core/src/jpeg.rs`

**Interfaces:**
- Produces: `pub struct Stamp { pub local_ms: i64, pub model: String, pub w: u32, pub h: u32 }` and `pub fn encode_stamped(rgb: &[u8], w: usize, h: usize, quality: u8, s: &Stamp) -> Result<Vec<u8>>` — APP1 `Exif\0\0` little-endian TIFF: IFD0 {Model, ExifIFD pointer}, Exif IFD {DateTimeOriginal, SubSecTimeOriginal, PixelXDimension, PixelYDimension}; via `Encoder::add_app_segment(1, …)`.

- [ ] **Step 1: Failing test** `stamped_photos_read_back_like_a_cameras` in `catalog.rs` tests: write `encode_stamped` with local_ms of 2026-09-24 22:06:44.033 into a temp folder ×3 (5 s apart), `scan` → one set, `camera == "Osmo 360 II"`, `files[0].time_ms` exact, `interval_s == 5.0`, width 7680 read from EXIF on a 64×32 picture (proves EXIF size is used).
- [ ] **Step 2: Run** `cargo test --release -p otl-core --lib stamped_photos` — Expected: FAIL.
- [ ] **Step 3: Implement** `Stamp`, `encode_stamped`.
- [ ] **Step 4: Run** — Expected: PASS.
- [ ] **Step 5: Commit** `JPEG: photos written with camera EXIF (time, sub-second, model, size)`

### Task 3: Lens model and CPU stitch

**Files:**
- Create: `engine/core/src/stitch.rs` (add `pub mod stitch;`)
- Modify: `engine/core/src/synth.rs` (test helper `fisheye_pair`)

**Interfaces:**
- Produces:
  - `#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)] pub struct Lens { pub cx: f32, pub cy: f32, pub f: f32 /* px per radian */, pub k: f32, pub turn: [f32; 3] /* yaw, pitch, roll, degrees */, pub gain: f32, pub reach: f32 /* max angle from axis, degrees */ }`
  - `pub struct Rig { pub lenses: [Lens; 2], pub band: f32 /* blend width, degrees */ }`
  - Model: lens axis = +z turned by `turn`; for a direction at angle θ from the axis and φ around it, image radius `r = f·θ·(1 + k·θ²)`, position `(cx + r cos φ, cy + r sin φ)`. Weight `clamp((reach − θ)/band, 0, 1)`, normalised over both lenses; a pixel neither lens sees takes the nearer lens.
  - `pub fn to_lens(l: &Lens, dir: [f32; 3]) -> Option<([f32; 2], f32 /* θ deg */)>`
  - `pub fn stitch_cpu(rig: &Rig, fish: [&Rgb; 2], w: usize, h: usize) -> Rgb` (bilinear, rayon rows)
  - `pub fn find_circle(fish: &Rgb) -> (f32, f32, f32)` — centre and radius of the bright disc (black outside).
  - `pub fn seed(fish: [&Rgb; 2]) -> Rig` — centres/radii from `find_circle`, `reach` 97.5°, `f = radius / reach (rad)`, k 0, lens 1 turned 180° yaw, band 3°.
  - `synth::fisheye_pair(rig: &Rig, size: usize) -> ([Rgb; 2], Rgb /* true equirect 1920×960 */)` — renders a sharp grid world (lines every 15°) through the rig.

- [ ] **Step 1: Failing tests**
  - `grid_comes_back_within_a_pixel`: true rig (cx/cy offset by 7 px, k 0.02, lens 1 turned 181° yaw, 0.8° roll), stitch at 1920×960 from `fisheye_pair` at 1024 px; every grid-line pixel of the truth is within 1 px of a line in the stitch (compare edge maps).
  - `poles_have_no_holes`: no pure-black pixel in the top and bottom 5 rows.
  - `circle_is_found`: `find_circle` within 1 px of the true centre and radius.
- [ ] **Step 2: Run** `cargo test --release -p otl-core --lib stitch::` — Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** — Expected: 3 passed.
- [ ] **Step 5: Commit** `Stitch: lens model, CPU stitch and circle seed`

### Task 4: Fit the lenses to the camera's preview

**Files:**
- Modify: `engine/core/src/stitch.rs`

**Interfaces:**
- Consumes: Task 3.
- Produces: `pub fn fit(seed: Rig, frames: &[([Rgb; 2], Rgb)]) -> Rig` and `pub fn pick_fit_frames(brightness: &[f32], n: usize) -> Vec<usize>`.
  - Score: mean absolute colour difference between `stitch_cpu` at 480×240 (from fisheyes downscaled to 960) and the preview downscaled to 480×240, over all frames.
  - Coarse first: lens 0 yaw in 8 × 45°, roll in {0, 90, 180, 270}; lens 1 roll in {0, 90, 180, 270} (lens 1 yaw = lens 0 + 180°). Then coordinate descent over cx, cy, f, k, turn (both lenses) and gain (lens 1 relative to lens 0), steps halving from (8 px, 8 px, 2%, 0.02, 2°, 10%) to 1/64 of that.
  - `pick_fit_frames`: 4 brightest of 8 evenly spaced candidates, returned in clip order.

- [ ] **Step 1: Failing tests**
  - `fit_recovers_the_lenses`: from `seed` of `fisheye_pair` pictures and the true equirect as the preview (2 frames): centre within 2 px (at 1024 px fisheyes, scaled to 3840 that is the spec's 2 px at the fit scale), each turn within 0.2°.
  - `fit_evens_the_gain`: lens 1 rendered 20% darker; fitted gain within 3% of 1.25 and the seam band's mean difference under 2 levels.
  - `fit_finds_a_quarter_turned_lens`: true lens 0 roll 90°: fit finds it.
  - `fit_ignores_dark_frames`: `pick_fit_frames(&[0.01, 0.4, 0.02, 0.5, 0.3, 0.01, 0.6, 0.2], 4) == [1, 3, 4, 6]`.
- [ ] **Step 2: Run** `cargo test --release -p otl-core --lib stitch::fit` — Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** — Expected: 4 passed; the whole fit test runs in under 10 s.
- [ ] **Step 5: Commit** `Stitch: lenses fitted to the camera's own preview`

### Task 5: GPU stitch at full size

**Files:**
- Create: `engine/core/src/render/stitch.wgsl`, `engine/core/src/stitch_gpu.rs` (or a `gpu` submodule in `stitch.rs`)

**Interfaces:**
- Consumes: `Gpu` (`render::Gpu::new`, `texture`), `Rig`.
- Produces: `pub struct Stitcher` with `pub fn new(gpu: Arc<Gpu>, fish: (u32, u32), out: (u32, u32)) -> Result<Stitcher>` and `pub fn run(&self, rig: &Rig, fish: [&[u8]; 2] /* RGBA */) -> Result<Rgb>`. Same model and weights as `stitch_cpu`, one full-screen pass into Rgba8 7680×3840, read back.

- [ ] **Step 1: Failing test** `gpu_matches_cpu`: 1920×960 from 1024 px synthetic fisheyes; mean absolute difference to `stitch_cpu` under 1 level, max under 8.
- [ ] **Step 2: Run** `cargo test --release -p otl-core --lib gpu_matches_cpu` — Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** — Expected: PASS. Also time 7680×3840 from 3840 fisheyes in the test output (no assertion).
- [ ] **Step 5: Commit** `Stitch: on the graphics card at full size`

### Task 6: Clip to photos

**Files:**
- Modify: `engine/core/src/osv.rs`

**Interfaces:**
- Consumes: Tasks 1–5.
- Produces:
  - `pub trait Source { fn clip(&self) -> &Clip; fn lenses(&mut self, every: u64, f: &mut dyn FnMut(u64, [Rgb; 2]) -> Result<()>) -> Result<()>; fn at(&mut self, k: u64) -> Result<([Rgb; 2], Rgb)>; fn brightness(&mut self, ks: &[u64]) -> Result<Vec<f32>>; }`
  - `pub struct MfSource` (Windows): Media Foundation source reader, both HEVC streams selected and decoded to RGB32, paired by sample order; preview stream read compressed (native MJPEG) and decoded with `jpeg::decode`; `at` seeks with `SetCurrentPosition`. Non-Windows: `open` returns "Reading .OSV clips is not available on this system yet."
  - `pub fn to_photos(src: &mut dyn Source, every: u32, out: &Path, lenses_dir: &Path, gpu: Arc<Gpu>, stop: &AtomicBool, progress: &mut dyn FnMut(u64, u64)) -> Result<PathBuf>` — folder `<clip stem> <stamp>` (as `video_in`), photos `IMG_<stamp>_00_<k:05>.jpg` via `encode_stamped`; fit loaded from or saved to `lenses_dir`; decode, GPU stitch and JPEG encode overlap (bounded queue of 3).
  - `pub fn thumb(path: &Path, out: &Path) -> Result<()>` — first preview frame, 480×240 JPEG.

- [ ] **Step 1: Failing tests** with a `FakeSource` built from `synth::fisheye_pair` (12 frames, interval 5 s, start 2026-09-24 22:06:39):
  - `a_clip_becomes_stamped_photos`: every 2 → 6 photos 7680×3840, `scan` gives one 360 set, `interval_s == 10.0`, first time 22:06:39.000, camera "Osmo 360 II".
  - `stopping_leaves_nothing` and `importing_again_makes_a_new_folder` (as in `video_in`).
  - `the_fit_is_saved_and_reused`: second import does not call `at` (counter in FakeSource).
  - `a_clip_without_preview_says_so`: error text exactly the Global Constraints line.
  - `tiny_clips_import_or_say_why`: 1-frame and 2-frame fakes import (fit uses what there is).
  - `a_write_error_leaves_nothing`: `out` inside a read-only temp folder → Err, nothing left.
  - Ignored, `OTL_OSV`: `real_clip_stitches` — imports every 30th photo of the named clip into a temp folder, writes `seam.jpg` (a 1920×960 downscale) and prints seconds per photo and bytes per photo.
- [ ] **Step 2: Run** `cargo test --release -p otl-core --lib osv::` — Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** — Expected: all pass. Then the real test on clip 0017 (128 frames); look at `seam.jpg` next to the clip's own preview.
- [ ] **Step 5: Commit** `OSV: a clip becomes a folder of stitched 360 photos`

### Task 7: Studio ops and the card scan

**Files:**
- Modify: `engine/core/src/studio.rs`, `engine/core/src/studio/tests.rs`, `engine/core/src/catalog.rs`, `engine/core/src/tools.rs`

**Interfaces:**
- Consumes: Task 6.
- Produces:
  - `import_video` on a path ending `.osv` (any case) runs `osv::to_photos` with `MfSource`, same events (`import_video` running/done/cancelled/failed) and same `sets` event after.
  - `video_info` on `.osv`: `{"kind": "osv", "frames", "fps": 1/interval, "w": 7680, "h": 3840, "interval_s", "start": "YYYY-MM-DD hh:mm", "bytes_per_photo": 6000000, "free": <bytes or null>}`; on other videos it adds `"kind": "video"` and `"free"`.
  - `tools::free_bytes(dir: &Path) -> Option<u64>` (`GetDiskFreeSpaceExW` on Windows, None elsewhere).
  - `catalog::clips(roots: &[PathBuf]) -> Vec<PathBuf>`: non-empty `.OSV` files found by the same walk as `scan`.
  - `scan` op: the `sets` event gains `"clips": [{"path", "name", "frames", "interval_s", "start", "thumb"}]`, thumbs cached in `<root>/strips/osv/<stem>.jpg`.
  - `bytes_per_photo` set from the Task 6 real measurement, rounded up to the next 0.5 MB.

- [ ] **Step 1: Failing studio tests** (fake `.OSV` files from Task 1's `write_fake`; no frames needed): `osv_info_has_space_and_times`, `scan_lists_clips_but_not_empty_ones`.
- [ ] **Step 2: Run** `cargo test --release -p otl-core --lib studio::tests::osv` — Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the full engine suite `cargo test --release -p otl-core --lib` — Expected: all pass (was 149 passed, 1 ignored).
- [ ] **Step 5: Commit** `Studio: .OSV clips listed by the scan and imported through import_video`

### Task 8: App

**Files:**
- Modify: `app/lib/home.dart`, `app/lib/session.dart`, `app/test/fake.dart`, a test in `app/test/`

**Interfaces:**
- Consumes: Task 7's events and `video_info` fields.
- Produces:
  - Video picker accepts `osv`.
  - VideoImport: for `kind == 'osv'` the title is "Osmo clip to 360 photos", the line reads "<name>: <frames> photos, one every <interval> s, from <start>." and the progress reads "Joining the two lenses, <done> of <total>". For every video: "Needs about <X> GB, <Y> GB free." under the photo count; when needed > free, the line is in the warning colour and Make photos stays enabled.
  - Home: after the found sets, a "Camera clips" heading and one row per clip (thumbnail, name, length, photo count, a "Make photos" button as wide as its words) opening VideoImport.
  - `Session.clips` from the `sets` event.

- [ ] **Step 1: Failing widget tests**: `osv clips are listed and open the import`, `import shows the space needed`.
- [ ] **Step 2: Run** `flutter test` — Expected: the two new tests FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `flutter analyze` (clean) and `flutter test` — Expected: all pass (was 58 passed, 1 skipped).
- [ ] **Step 5: Commit** `App: Osmo clips listed on the start screen and imported as 360 photos`

### Task 9: Real-app check

- [ ] Rebuild the Windows app (`pwsh -NoProfile -File tool\build_windows.ps1` from the repo root), with `OTL_LIBRARY` pointed at a library copy, scan `E:\DCIM\CAM_001` (read only), import clip 0017 every 1, open it, and save a screenshot of the start screen list and of the opened project to the scratchpad. Compare the seam against the camera's preview; send both to the user. No commit unless a fix is needed.
