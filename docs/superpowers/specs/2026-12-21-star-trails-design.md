# Star trails with settings

## Why
The app already has a simple star trail: Effects → Stars, one dial ("Star trails building
up", N photos), where everything bright above the horizon is stacked with a lighten blend over
the last N photos. On the 3 April night none of the four fixed looks tried (comet or growing,
points only or everything) looked like what the user saw, because the aurora piles up. The
user wants settings so they can tune it: a brightness range, a size limit, and the length.

## Decided by the user (2026-12-21)
- Comet (tails fade) **and** Growing (trails keep building), as a choice.
- Which lights trail is set by sliders, not a fixed switch: a **brightness range** and a
  **size limit** from small points to anything (anything = the aurora too).
- **Sky only / Everything** as a choice.
- Lives in the **Effects panel**, Stars section. **Whole video only**, no time range.
- Growing builds over at most **500 photos**, then holds. The number is the **Length** dial,
  so it is configurable (the user asked for that).
- "Add more": a **trail brightness** boost and a gentle **fade in** at the start.

## Approaches
1. **Extend the existing trail (chosen).** It already loads photos, caches 16-photo blocks
   and stacks them on the GPU with a max blend. Comet fading is exact with blocks because an
   exponential fade factorises: a block is laid with the fade inside it relative to its newest
   photo, then the whole block is scaled by the fade of its age (max commutes with scaling).
2. A picture built up frame by frame (accumulate and fade). Cheapest per frame, but scrubbing
   backwards must rebuild from the start, and preview and export would differ. Rejected.
3. Per-pixel stack on the CPU. Too slow at 2560×1280 × hundreds of photos. Rejected.

## Design
Project, `Effects` (all with defaults; old projects keep their look except the comet fade):
- `star_trails: u32` (exists): Length in photos, 0 = off, at most 500.
- `trail_growing: bool` = false (Comet).
- `trail_bright: [f32; 2]` = [0, 1]: lights whose brightness is inside trail; soft edges.
- `trail_size: f32` = 1: 1 = anything; below that, only lights smaller than about
  1 + 15 × size pixels (of the 2560-wide trail picture) trail. Measured by comparing a light
  with the ring around it.
- `trail_sky: bool` = true: only above the horizon (as now); false = everywhere.
- `trail_boost: f32` = 1 (0.5 to 3): trail brightness.
- `trail_ease: u32` = 0: photos over which the trail fades in at the start of the video.

Rendering:
- Comet: photo i at age `end - i` is laid with weight `d^age`, `d = 0.03^(1/Length)`, so the
  tail end is at 3%. Growing: photos from the section start up to Length photos, weight 1;
  after that it holds.
- The filter runs where photos are laid onto the trail picture (`fs_trail`), so blocks cache
  filtered photos; the block key includes the filter and fade settings.
- Sky only, boost and fade-in apply where the trail joins the picture (`fs`), via one new
  uniform `fx3`.

Panel (Stars), buttons as wide as their words:
- Star trails: Off / Comet / Growing.
- Length (photos), Brightness range (two thumbs), Size ("Small points" … "Anything"),
  Where: Sky only / Everything, Trail brightness, Fade in. Shown only when on.

## Tests
- Comet: an older star is dimmer than a newer one, and the oldest is near dark; laid from
  cached blocks and loose photos gives the same picture as laid one by one.
- Growing: every star from the start stays; after Length photos nothing new is added.
- Size: a 4 px star trails, a 120 px glow does not; with Anything both do.
- Brightness range: a light below the range does not trail.
- Sky only vs Everything: a star below the horizon trails only with Everything.
- Old project JSON opens with the same trail settings as before (sky only, anything, full range).
- App: the Stars controls appear when on and send the right edits.

## Left to the builder
Exact soft-edge widths, ring sample count, and dial steps.
