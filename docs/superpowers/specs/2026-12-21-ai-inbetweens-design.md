# AI in-betweens (RIFE), the gap explorer, and video to photos

Date: 2026-12-21. Status: waiting for approval.

## Why

Missing photos are filled today by Fade (a crossfade) or Motion (the app's own optical
flow). Both smear things that move a lot, such as aurora, clouds and cars. RIFE, a small
neural network for frame interpolation, makes believable in-between pictures. The user
wants to use it where photos are missing, to make slow parts smoother, to see the
difference before choosing, and to turn a video into a photo set.

## Goals

1. **AI for missing photos.** A new choice "AI" next to Fade, Motion and Hold, per gap and as
   the default for gaps when RIFE is there.
2. **Gap explorer.** In the photo manager's gap list, each gap opens an explorer: the
   in-between as Fade, Motion and AI side by side, a slider across the gap, and a click on one
   picks it for that gap.
3. **AI between photos for slow parts.** In the photo manager, pick a range of photos and
   choose "Smooth with AI": 1, 3 or 7 in-betweens per pair of photos. Where the video moves
   slower than one photo per frame, it shows those in-betweens instead of crossfading. This
   is the in-between "editor": the user decides where, and how many.
4. **Video to photos.** On the start screen, opening a video file offers an import: pick
   one frame every N (or N frames a second), and the frames become a photo set, as if from a
   camera card.
5. **Bundled.** The RIFE program (rife-ncnn-vulkan, MIT) and one model (rife-v4.6, about
   18 MB together, licence included) ship with the Windows app.

## Non-goals

- RIFE on Android. The phone app stays a controller for now.
- AI for every photo of a night automatically: it is too slow (1 to 3 s each at full size).
- Training or choosing between RIFE models in the app.

## Anti-goals

- A render that waits minutes without saying why. All AI work shows progress and can be stopped.
- In-betweens that drift from the steady direction: they must follow the same steadying,
  light and colour as real photos.

## Approaches considered

1. **RIFE as a separate program, results cached as pictures (chosen).** The engine runs
   rife-ncnn-vulkan for a pair at a time position, at full size for export and at preview
   size for the screen, and keeps the JPEGs in the project's cache. Pro: proven, uses the
   GPU through Vulkan, no new libraries in the engine. Con: a separate program to ship;
   a few seconds per in-between.
2. **RIFE inside the engine through ONNX.** Pro: one program. Con: a new ML runtime (large),
   model conversion, much more work and risk.
3. **Better own optical flow instead.** Pro: nothing to ship. Con: will not reach RIFE's
   quality on aurora and clouds.

## How it works (decided)

- **In-between pictures** are "made photos": an id beyond the real photos, mapped to
  (photo a, photo b, t). The renderer treats them as photos; their steady direction and light
  are taken between those of a and b. Files: `cache/ai/a-b-t.jpg` (full) and a preview copy.
- **When they are made:** the first time they are needed, in the background, with a progress
  note ("Making 4 AI in-betweens"). Until then, Motion is shown. Export makes any missing ones
  first, as part of its progress.
- **Gaps:** `GapChoice::Ai`. The default for gaps becomes AI when RIFE is present, else as today.
- **Slow parts:** a list of ranges with a count per pair (1, 3 or 7). Within a range, a position
  between two photos uses the nearest made in-betweens, crossfading between them.
- **Explorer:** an engine op renders one small picture of a gap at a position with a given
  method, without changing the project. The dialog shows three of them and a slider.
- **Video to photos:** Media Foundation reads the video; frames are written as JPEGs into the
  library with times taken from the video, then opened as a set.

## Left to the builder

- Exact names and where controls sit, following the current panels.
- How many in-betweens are made at once.
- Test videos and pairs are synthetic.

## Order of work

1. RIFE core and AI for gaps, with tests. 2. Gap explorer. 3. Smooth with AI for ranges.
4. Video to photos. Then: open the raw 360 in DJI Studio, and the other open items.
