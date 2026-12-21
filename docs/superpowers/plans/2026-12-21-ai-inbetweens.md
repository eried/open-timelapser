# AI in-betweens Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** RIFE-made in-between pictures for missing photos and for chosen slow ranges, a gap explorer to compare Fade, Motion and AI, and importing a video as a photo set.

**Architecture:** A bundled `rife-ncnn-vulkan.exe` makes in-betweens as JPEGs in the project cache. They enter the timeline as "made photos": frame ids with a high bit set that encode (a, b, t), so the renderer, pools and loaders treat them like photos; their pose and light are interpolated from a and b. A background maker in the studio makes what the timeline wants and rebuilds it; export makes missing ones first.

**Tech Stack:** Rust (otl-core, wgpu, windows Media Foundation), Flutter app, rife-ncnn-vulkan 20221029 with model rife-v4.6 (MIT).

**Spec:** `docs/superpowers/specs/2026-12-21-ai-inbetweens-design.md`

## Global Constraints

- Buttons as wide as their words, on the phone too. Plain words in the UI; no jargon such as "interpolation" or "RIFE" in labels ("AI" is fine).
- All AI work shows progress and can be stopped. Until a made picture exists, Motion is shown.
- In-betweens follow the same steadying, light and colour as real photos.
- RIFE is Windows only for now. Without the tool, AI choices are not offered.
- Never commit photos, user paths or the RIFE binaries. Commit locally; push only when asked.
- Engine tests: `cd engine && cargo test --release`. App: `cd app && flutter analyze && flutter test`.

## Review Focus

1. RIFE missing, or failing (no Vulkan device, crash, bad output): AI is not offered or falls back to Motion, with one plain message; nothing hangs. Test in Task 4.
2. Made pictures deleted from the cache, or photos re-decided while making: the maker re-reads what is wanted after each picture and makes them again. Test in Task 4.
3. A long gap chosen as AI (20 missing photos): 20 pictures, progress counts them, Stop works. Test in Task 4.
4. Export started while pictures are still missing: export makes them first, then renders; Cancel stops both. Test in Task 4.
5. A video that is not 2:1, or has a variable frame rate: frames still become a set, times follow the video's own timestamps. Test in Task 9.

---

### Task 1: The RIFE tool and made-photo ids

**Files:**
- Create: `engine/core/src/ai.rs` (registered in `engine/core/src/lib.rs`)
- Test: in `ai.rs`

**Interfaces:**
- Produces:
  - `pub const MADE: usize = 1 << 62;`
  - `pub fn made_id(a: usize, b: usize, t: f32) -> usize` packs `MADE | a << 30 | (b - a) << 16 | round(t * 10000)` (b - a < 16384, t in 0..1).
  - `pub fn made_of(i: usize) -> Option<(usize, usize, f32)>`; `pub fn is_made(i: usize) -> bool`.
  - `pub fn file(cache: &Path, i: usize, full: bool) -> PathBuf` → `cache/ai/{a}-{b}-{t4}.jpg`, full size with `.full.jpg`; `t4` is the rounded t as 4 digits.
  - `pub fn tool() -> Option<PathBuf>`: `OTL_RIFE` env, else `rife/rife-ncnn-vulkan.exe` next to the running exe, else `%LOCALAPPDATA%/OpenTimelapser/tools/rife/rife-ncnn-vulkan.exe`; cached in a `OnceLock`.
  - `pub type Maker = Arc<dyn Fn(&Path, &Path, f32, &Path) -> Result<()> + Send + Sync>`; `pub fn rife(tool: PathBuf) -> Maker` runs `tool -0 a -1 b -o out -m <tool dir>/rife-v4.6 -s t`, no window, and fails with "The AI in-between could not be made." when the output is missing.
  - `pub fn make(maker: &Maker, cache: &Path, set: &SetInfo, i: usize) -> Result<()>`: full picture from the two photos, then the 2560x1280 preview from it with `jpeg::preview` and `jpeg::encode`.

- [ ] **Step 1: Write the failing tests** `made_ids_round_trip` (ids for (0,1,0.5), (100000,100003,0.25), (7,8,0.9999) decode back within 1e-4; `is_made(5)` is false) and `make_writes_full_and_preview` (a fake `Maker` that averages two synthetic 64x32 JPEGs; both files exist and the preview decodes).
- [ ] **Step 2: Run** `cargo test --release -p otl-core ai::` — expect failures (module missing).
- [ ] **Step 3: Implement** `ai.rs` as above.
- [ ] **Step 4: Run** the same — expect PASS. Also `real_rife_makes_a_picture`, which runs only when `tool()` is Some, on two synthetic 256x128 JPEGs.
- [ ] **Step 5: Commit** "AI in-betweens: the RIFE tool and made-photo ids".

### Task 2: AI gaps in the timeline

**Files:**
- Modify: `engine/core/src/project.rs` (`GapChoice::Ai`), `engine/core/src/ingest.rs` (`GapMethod::Ai`), `engine/core/src/timeline.rs`
- Test: `engine/core/src/timeline.rs` tests

**Interfaces:**
- Consumes: Task 1 ids and `file`.
- Produces:
  - `Timeline::build_with(p, a, made: &dyn Fn(usize) -> bool)`; `Timeline::build(p, a)` is `build_with(p, a, &|_| false)`. The studio and export call `build_with` with `|id| ai::file(cache, id, false).exists()`.
  - `Timeline::wanted_ai(&self) -> Vec<usize>`: made ids the timeline would use that are not made yet, in order of position.
  - `Timeline::turn(&self, i: usize) -> M3` and `Timeline::gain(&self, i: usize) -> [f32; 3]`: real photos as now; made ids slerp the poses (`rot`) and mix the gains of a and b by t.
  - A gap filled by AI uses `Layer { frame: made_id(a, b, t), weight, warp: None }` when made, else the Motion layers of today.
  - Default for gaps: `p.gap.or(if ai::tool().is_some() { Some(GapMethod::Ai) } else { a.gap })`.

- [ ] **Step 1: Write the failing tests** `an_ai_gap_uses_made_pictures_once_they_exist` (gap of 2 at photos 10..11 with `GapChoice::Ai`; with `made` false: layers carry warps and `wanted_ai()` has 2 ids at t = 1/3, 2/3; with `made` true: one layer with a made id, no warp, and `wanted_ai()` is empty) and `made_pictures_sit_between_their_photos` (pose yaw of photos 9 and 12 are 0 and 30; `turn(made_id(9,12,1/3))` turns 10 degrees; gain mixes by t).
- [ ] **Step 2: Run** `cargo test --release -p otl-core timeline::` — expect FAIL.
- [ ] **Step 3: Implement** in `timeline.rs`; `render/shot.rs` uses `tl.turn(i)` and `tl.gain(i)` instead of indexing `poses` and `gains`.
- [ ] **Step 4: Run** all engine tests — expect PASS.
- [ ] **Step 5: Commit** "AI in-betweens: gaps use made pictures".

### Task 3: Loading made pictures for the screen and export

**Files:**
- Modify: `engine/core/src/viewer.rs` (preview and full loaders), `engine/core/src/export.rs` (`full`, `preview_image`, the `get` closure)

**Interfaces:**
- Consumes: `ai::file`, `ai::is_made`.
- Produces: `pub fn source(set: &SetInfo, cache: &Path, i: usize, full: bool) -> PathBuf` in `export.rs`: the photo or its preview for real ids, `ai::file` for made ids. Every loader goes through it.

- [ ] **Step 1: Write the failing test** `exports_with_an_ai_gap` in `export.rs` tests: the fixture with photo 4 left out and `GapChoice::Ai`; write a made full and preview picture for (3,5,0.5) by averaging; export Vertical succeeds and reports the right frame count.
- [ ] **Step 2: Run** `cargo test --release -p otl-core export::` — expect FAIL (file not found for a made id).
- [ ] **Step 3: Implement** `source` and use it in all loaders.
- [ ] **Step 4: Run** all engine tests — expect PASS.
- [ ] **Step 5: Commit** "AI in-betweens: the screen and export load made pictures".

### Task 4: The background maker, progress and export preparing

**Files:**
- Modify: `engine/core/src/studio.rs`, `engine/core/src/studio/tests.rs`

**Interfaces:**
- Consumes: `Timeline::wanted_ai`, `ai::make`, `ai::Maker`.
- Produces:
  - `Studio` holds `maker: Option<Maker>` (from `ai::tool()`; tests inject one with `Studio::with_maker`).
  - Events: `{"event":"ai","state":"running","done":n,"total":m}`, `{"state":"idle"}`, `{"state":"failed","message":...}`.
  - Op `"ai_stop"`. After each picture the timeline is rebuilt and what is wanted is read again.
  - Model gets `"ai": true|false` (tool present).
  - Export: before rendering, makes everything wanted, reporting `{"event":"export","state":"preparing","done","total"}`.

- [ ] **Step 1: Write the failing tests** with a fake maker: `ai_gaps_are_made_in_the_background` (choose Ai for a gap of 2; events count to 2, then the frames use made ids); `a_failing_maker_falls_back_to_motion` (maker errors: one "failed" event, frames keep warps, nothing hangs); `stop_ends_making` (a 20-photo gap, `ai_stop` after the first; state idle and fewer than 20 made); `export_makes_missing_pictures_first` (export with an Ai gap: a "preparing" event, then done, and the made files exist); `deleted_pictures_are_made_again` (delete the cache `ai` folder, reopen: they are made again).
- [ ] **Step 2: Run** `cargo test --release -p otl-core studio::` — expect FAIL.
- [ ] **Step 3: Implement** the maker thread, events, stop and export preparing.
- [ ] **Step 4: Run** all engine tests — expect PASS.
- [ ] **Step 5: Commit** "AI in-betweens: made in the background, and before export".

### Task 5: Bundle RIFE with the Windows app

**Files:**
- Create: `tool/get_rife.ps1` (downloads the official 20221029 Windows zip once, keeps `rife-ncnn-vulkan.exe`, `rife-v4.6/` and `LICENSE` in `third_party/rife/`)
- Modify: `.gitignore` (`third_party/rife/`), `app/windows/CMakeLists.txt` (install `third_party/rife` to `rife/` next to the exe when present), `THIRD_PARTY.md` or the licences list (rife-ncnn-vulkan, MIT)

- [ ] **Step 1:** Run `tool/get_rife.ps1` using the zip already downloaded in the scratch folder (it takes a `-Zip` path), check `third_party/rife` holds the three items (about 18 MB).
- [ ] **Step 2:** Build the Windows app; check `build/windows/x64/runner/Release/rife/rife-ncnn-vulkan.exe` exists and the app's model reports `"ai": true`.
- [ ] **Step 3: Commit** "Bundle the RIFE in-betweener with the Windows app".

### Task 6: AI in the app: gap choices and progress

**Files:**
- Modify: `app/lib/panels.dart` (Missing photos: `Auto (AI)`, Blend, Motion, AI when `m.raw['ai']`), `app/lib/manager.dart` (per gap: AI added), `app/lib/session.dart` (`ai` events into a `ValueNotifier<AiState>`; a quiet progress line with Stop in the Photos panel and the manager's gap list), `app/lib/export_sheet.dart` ("Making AI in-betweens 3 of 8" while preparing)
- Test: `app/test/app_test.dart`

- [ ] **Step 1: Write the failing tests** `missing photos offer AI when the engine has it` (with `ai: false` no AI choice; with `ai: true` the choice exists and sends `{'gap': 'ai'}`); `AI progress shows and can be stopped` (emit running 1 of 4: "Making AI in-betweens, 1 of 4" and Stop sends `ai_stop`); `export shows preparing`.
- [ ] **Step 2: Run** `flutter test` — expect FAIL.
- [ ] **Step 3: Implement.** The fake engine gains `'ai': true` in its model when asked.
- [ ] **Step 4: Run** `flutter analyze && flutter test` — expect PASS.
- [ ] **Step 5: Commit** "AI in-betweens in the app: gap choices and progress".

### Task 7: The gap explorer

**Files:**
- Modify: `engine/core/src/export.rs` (`pub fn still(gpu, p, a, cache, f: f32, w, h) -> Result<Rgb>`: one framed picture at photo position `f`, previews only), `engine/core/src/studio.rs` (op `"gap_look"` `{at, k, w, h}` → `{"files": {"blend": path, "motion": path, "ai": path?}}`, rendering the gap at position `at - 1 + k * (missing + 1)` with each choice on a cloned project; AI only when made, else it asks the maker for that one picture first)
- Create: `app/lib/gap_explorer.dart` (dialog: three pictures with their names, a slider across the gap, "Use this" under each, as wide as its words)
- Modify: `app/lib/manager.dart` (each gap row gets "Compare", opening the explorer)
- Test: `engine/core/src/studio/tests.rs`, `app/test/app_test.dart`

- [ ] **Step 1: Write the failing tests** `gap_look_renders_each_choice` (three files, blend and motion differ by more than a small amount over the moving test scene); app `the gap explorer shows three and picks one` (fake files, tap "Use this" under AI sends `{'gaps': {'11': 'ai'}}`).
- [ ] **Step 2: Run** both suites — expect FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** both suites — expect PASS.
- [ ] **Step 5: Commit** "Gap explorer: Fade, Motion and AI side by side".

### Task 8: Smooth with AI for chosen ranges

**Files:**
- Modify: `engine/core/src/project.rs` (`pub smooth: Vec<Smooth>`; `Smooth { from: u32, to: u32, per: u32 }`, per in {1, 3, 7}, tidied), `engine/core/src/timeline.rs` (between two used neighbouring photos inside a range, a fractional position uses the two nearest of `a, made(a,b,j/(per+1)).., b` crossfaded; only made ones, else today's blend; `wanted_ai` includes them), `app/lib/manager.dart` (with photos selected: "Smooth with AI" menu with 1, 3 or 7 per photo, and "Remove smoothing"; ranges show a thin AI mark on the photos)
- Test: timeline tests and app tests

- [ ] **Step 1: Write the failing tests** `smoothing_uses_the_nearest_made_pictures` (range 10..20 per 3; at position 10.5 with all made: layers are made ids for t 0.25 and 0.5 weighted by distance; outside the range: today's layers; `wanted_ai` counts 3 per pair = 30); app `smooth with AI on a selection` sends `{'smooth': [{'from': 10, 'to': 20, 'per': 3}]}`.
- [ ] **Step 2: Run** — expect FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** all suites — expect PASS.
- [ ] **Step 5: Commit** "Smooth with AI for chosen ranges".

### Task 9: Video to photos

**Files:**
- Create: `engine/core/src/video_in.rs` (Windows: Media Foundation source reader to RGB frames; `pub fn to_photos(video: &Path, every: u32, out: &Path, stop: &AtomicBool, progress: &mut dyn FnMut(u64, u64)) -> Result<PathBuf>` writes `IMG_<stamp>_00_<nnnnn>.jpg` with the file time set to the video's start plus the frame time, so the scanner sees one set)
- Modify: `engine/core/src/studio.rs` (op `"import_video"` `{path, every}` with progress events `{"event":"import_video",...}`, then the set is scanned and listed), `app/lib/home.dart` ("Open a video" next to Open folder; a small dialog: keep one frame every N, with the result count and length)
- Test: `video_in.rs` tests make a short synthetic video with the app's own encoder (30 frames, 2:1 and 16:9), import every 3rd, check 10 JPEGs, increasing times and size; app test for the dialog.

- [ ] **Step 1: Write the failing tests** `a_video_becomes_a_photo_set` (both shapes; the 16:9 one is a set with `is_360` false) and app `open a video asks how many frames to keep`.
- [ ] **Step 2: Run** — expect FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** all suites — expect PASS.
- [ ] **Step 5: Commit** "Video to photos: import a video as a photo set".

### Task 10: Real app check and the changes page

- [ ] **Step 1:** Extend `app/integration_test/changes_test.dart`: on the library copy, choose AI for a gap, wait for "ai" idle, snap the Photos panel and the gap explorer; smooth a 20-photo range with 3 per photo and snap; export 9:16 at 720p and check with ffprobe.
- [ ] **Step 2:** Import a short clip made from the exported video as a set and snap the start screen.
- [ ] **Step 3:** Update the changes page artifact with the pictures, what was tested and what is not.
- [ ] **Step 4: Commit** the walkthrough changes.
