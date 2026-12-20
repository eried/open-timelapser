# OpenTimelapser Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A Windows and Android app that turns folders of 360 photos into clean, steady, freely framed timelapse videos.

**Architecture:** One Rust engine does all file, analysis, GPU and encoding work. A Flutter app talks to it through a small C interface with JSON messages. Preview and export call the same render function.

**Tech Stack:** Rust 1.93, wgpu 31, zune-jpeg, rayon, `windows` crate (Media Foundation, D3D11 sharing), Flutter 3.50, NDK 28.2.

**Spec:** `docs/superpowers/specs/2026-12-20-opentimelapser-design.md`

**Execution:** native, in this session. The user asked for everything to be implemented and tested without stopping at each milestone.

## Decisions that change the spec's "left to the builder" list

- **Interface:** C functions plus JSON through `dart:ffi`, not generated bindings. Same code on every platform, testable without Flutter.
- **Encoding:** Media Foundation on Windows and MediaCodec on Android, so no FFmpeg has to ship. 360 tags are written by our own MP4 patcher.
- **Frame cache:** photos live in a GPU texture array. The shader takes a list of (layer, rotation, gain, weight) and an operation: mean, median or max. Crossfade, gap filling, noise cleanup, people removal and star trails are all the same pass with different lists.
- **Colour:** blending happens in linear light.

## Global Constraints

- Nothing writes to the camera card. Only `catalog` opens files on it.
- Originals are never modified.
- The user's photos, file paths and locations are never committed. Samples are at `D:\timelapse-samples`.
- Licence Apache-2.0. No GPL code copied in.
- Works offline. No telemetry.
- Full 360 output is 5888 x 2944 HEVC. Vertical is 1080 x 1920 H.264. All outputs are 30 fps.
- Frames waiting for review stay in. Gaps longer than 3 frames are closed.
- Commits stay local. Nothing is pushed without asking.

## Review Focus

1. Folder with mixed content (videos, other photos, a 1-photo set): timelapses found, the rest ignored without an error. Task 1.
2. Photo cut off mid-file after an unplug: excluded and named, never a crash. Task 1 and 2.
3. Every frame excluded, or a section with a single frame: export refuses with a clear message. Task 3.
4. Camera direction crossing the 180 degree seam during a take: smoothing and easing take the short way round. Task 3.
5. Export cancelled or disk full: no half-written video left under the final name. Task 5.

## Files

```
engine/Cargo.toml                 workspace
engine/core/src/catalog.rs        find sets, dates, copying
engine/core/src/jpeg.rs           decode, resize, encode
engine/core/src/analyze.rs        brightness, outliers, gains, gap test
engine/core/src/align.rs          rotation estimate per frame
engine/core/src/flow.rs           motion estimate between two frames
engine/core/src/project.rs        edit model, JSON, undo
engine/core/src/timeline.rs       slots, speed, camera path, sampling
engine/core/src/render/           wgpu device, texture cache, shader
engine/core/src/export.rs         export loop
engine/core/src/mp4tags.rs        360 boxes
engine/core/src/encode/           windows.rs, android.rs
engine/core/src/tools.rs          sky strip, time slice, beats, aurora path
engine/core/src/remote.rs         phone link
engine/core/src/synth.rs          generated test frames
engine/cli/                       headless scan, analyse, export
engine/ffi/                       C interface, texture hand-off
app/                              Flutter app
tool/build_windows.ps1, tool/build_android.ps1
```

## Tasks

Each task: write the named tests, see them fail, implement, see them pass, commit.

### Task 1: Find and copy timelapses

**Produces:** `scan(roots:&[PathBuf]) -> Vec<SetInfo>`; `SetInfo{ id, camera, stamp, files:Vec<FileInfo>, interval_s, is_360 }`; `copy_set(&SetInfo, dest, progress) -> Result<CopyReport>`.

- [ ] `joins_counter_wrap_across_folders`: files `..._00_998`, `999` in folder A and `001`, `002` in folder B with one stamp give one set in the order 998, 999, 001, 002.
- [ ] `splits_on_stamp`: two stamps give two sets.
- [ ] `ignores_other_files`: `.insv`, `.lrv`, `.OSV`, a single photo: no set, no error.
- [ ] `unknown_names_group_by_interval`: `DSC0001.jpg` files 5 s apart group, and a 10 minute gap splits.
- [ ] `copy_resumes_and_verifies`: a partial target file is replaced, and the source is unchanged.
- [ ] Real check: CLI `scan D:\timelapse-samples` prints 1,232, 128 and 57 frame sets.

### Task 2: Analyse frames

**Produces:** `FrameStats{ luma, ground, sky, black, unreadable }`; `outliers(&[FrameStats], threshold) -> Vec<Verdict>`; `gains(&[FrameStats], LightPreset, strength) -> Vec<[f32;3]>`; `align_set(frames, Anchor) -> Vec<Pose{yaw,pitch,roll,conf}>` in degrees; `gap_method(...) -> Blend|Motion`.

- [ ] `recovers_known_rotation`: generated frames turned by up to 3 degrees in yaw and 0.5 in pitch and roll are recovered within 0.03 degrees.
- [ ] `moving_lights_do_not_pull_alignment`: same with bright moving blobs over 10% of the ground.
- [ ] `last_black_frame_excluded`, `first_black_frame_excluded`.
- [ ] `jump_goes_to_review_not_out`.
- [ ] `slow_rise_is_kept`: a 2x rise over 20 frames changes by less than 10% after gains.
- [ ] `single_frame_flash_is_corrected` to within 3%.
- [ ] `cut_off_jpeg_is_unreadable_not_panic`.
- [ ] Real checks: 12 March drift at most 2 px at full size in 95% of good frames. 10 March sky rise within 10%.

### Task 3: Edit model and time

**Produces:** `Project` (serde, `version:1`), `Slots::build(&Project)`, `Timeline::{duration_s, source_at(t), camera_at(s)}`, `Take{samples, range, smoothing, active}`, `Key{s, yaw, pitch, roll, fov}`, `SpeedTrack{points, enabled}`, `History` undo and redo.

- [ ] `gap_of_three_is_filled_gap_of_four_is_closed`.
- [ ] `length_and_rate_follow_each_other`: 450 frames at 30 per second is 15 s.
- [ ] `recorded_speed_is_off_by_default`, and enabling it at 0.5x doubles the length.
- [ ] `seam_crossing_takes_short_way`: 179 to -179 passes through 180.
- [ ] `camera_holds_outside_takes` and `keys_offset_takes`.
- [ ] `no_frames_is_an_error_not_a_panic`.
- [ ] `json_round_trip`, `undo_restores_exactly`.

### Task 4: Render

**Produces:** `Renderer::new()`, `render(&RenderJob) -> Texture`, `Projection::{Flat, Wide, Planet, Equirect}`.

- [ ] `equirect_identity`: an unrotated frame comes back within 2 levels.
- [ ] `flat_view_matches_cpu_reference` at five directions.
- [ ] `crossfade_midpoint_is_linear_mean`, `median_removes_one_frame_object`, `max_keeps_stars`.
- [ ] `pose_correction_cancels_rotation`.
- [ ] `preview_equals_export` at the same size.

### Task 5: Export

**Produces:** `export(project, preset, path, progress, cancel) -> Result<ExportReport>`.

- [ ] `vertical_file_is_h264_1080x1920_30fps_15s`, checked with ffprobe.
- [ ] `full_360_has_spherical_tags` in both the `sv3d` box and the XMP `uuid` box.
- [ ] `cancel_leaves_no_final_file`, `write_error_is_reported`.
- [ ] Real check: 15 s vertical from April faster than real time.

### Task 6: Window hand-off and app shell (milestone 0)

**Produces:** C functions `otl_create, otl_call(json)->json, otl_poll_event, otl_frame, otl_free`; a Windows runner plugin that registers the shared texture; the Flutter shell.

- [ ] Preview at 1920 x 1080 with 99% of frames within 16.7 ms, measured by a built-in benchmark.
- [ ] Device loss and window resize recover.

### Task 7: App: open, review, frame, export

- [ ] Widget tests for the set list, review list, lanes, take list and export sheet with a fake engine.
- [ ] Driven run on the real app: open samples, record a move, export a vertical clip.

### Task 8: Phone as controller

- [ ] `wrong_key_is_rejected`, `orientation_drives_camera`, `recentre_zeroes`.
- [ ] QR pairing from the HTC, recording a take by moving the phone.

### Task 9: Motion editor, anchors, light presets, comparison tools

- [ ] Speed curve editing and presets, anchors (ground, car, outside, drawn area), five light presets.
- [ ] Sky strip, wipe, difference, time slice and graphs, each with a reference test.

### Task 10: Effects

- [ ] Optical flow blending. RIFE or FILM compared on real footage, shipped only if better.
- [ ] Ten extras from section 8 of the spec, each with a test on generated frames and a look at real ones.

### Task 11: Osmo 360 II

- [ ] Read `.OSV` metadata, stitch, open as a timelapse.
- [ ] Wireless import experiment. `.OSV` export experiment, after the DJI Studio check.

### Task 12: Android on its own

- [ ] Import, edit and export on the HTC.

### Task 13: Package and verify

- [ ] Installer, run in Windows Sandbox. README and licences. Independent review of the whole branch, fixes, full test run.

### Task 14: Mac and iPhone

- [ ] Needs access to the Mac mini.
