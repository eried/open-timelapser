// Draws one output picture from a list of photos. Light is added up in linear space.

struct Params {
  view: array<vec4f, 3>,   // output camera to level world
  level: array<vec4f, 3>,  // level world to reference world
  size: vec4f,             // width, height, half extents of the image plane
  mode: vec4u,             // projection, layer count, compare mode (1: two photos, 2: difference, 3: before and after), unused
  look0: vec4f,            // exposure, contrast, saturation, shadows
  look1: vec4f,            // warmth, tint, LUT amount, LUT size
  fx0: vec4f,              // covered angle below, trail on, cleanup width, smallest passing change (0: off)
  fx1: vec4f,              // split position, difference boost, split across (1) or above and below (0), cover length
  fx2: vec4f,              // cover direction, cover fill: ground, blur, dark, blurred dark, smart; cover tipped forward, sideways
  fx3: vec4f,              // trail only above the horizon (1), trail brightness, height of the horizon on a plain photo
  fx4: vec4f,              // mount patch colour, patch picture width over height (0: none)
  fx5: vec4f,              // drawn outline: corner count (under 3: none), middle on the ground
  span: vec4f,             // plain photos: half width and height at distance 1, middle of the view; zeros: 360
  rim: array<vec4f, 12>,   // drawn outline: distance from its middle to its edge, 48 ways round
  edge: array<vec4f, 12>,  // 24 spots just outside the covered area, on the ground, two to each
}
struct Layer {
  r: array<vec4f, 3>,      // reference world to photo; w: weight, motion factor, unused
  gain: vec4f,
  info: vec4u,             // photo layer, motion layer or NONE, kind
}
const PI = 3.14159265359;
// These are slow to translate on Windows, so only pictures that use them carry them.
override SMART: bool = false;
override SOFT: bool = false;
override PASSING: bool = false;
override CLEAN: bool = false;
override COMPARE: bool = false;
const NONE = 0xffffffffu;

@group(0) @binding(0) var<uniform> P: Params;
@group(0) @binding(1) var<storage, read> L: array<Layer>;
@group(0) @binding(2) var photos: texture_2d_array<f32>;
@group(0) @binding(3) var flows: texture_2d_array<f32>;
@group(0) @binding(4) var smp: sampler;
@group(0) @binding(5) var trail: texture_2d<f32>;
@group(0) @binding(6) var lut: texture_3d<f32>;
@group(0) @binding(7) var overlay: texture_2d<f32>;
@group(0) @binding(8) var clampy: sampler;
@group(0) @binding(9) var patch_pic: texture_2d<f32>;

struct V { @builtin(position) pos: vec4f, @location(0) @interpolate(flat) inst: u32 }

@vertex fn vs(@builtin(vertex_index) i: u32, @builtin(instance_index) n: u32) -> V {
  let p = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
  return V(vec4f(p * 2.0 - 1.0, 0.0, 1.0), n);
}

fn turn(m: array<vec4f, 3>, v: vec3f) -> vec3f {
  return vec3f(dot(m[0].xyz, v), dot(m[1].xyz, v), dot(m[2].xyz, v));
}
fn untrn(m: array<vec4f, 3>, v: vec3f) -> vec3f {
  return m[0].xyz * v.x + m[1].xyz * v.y + m[2].xyz * v.z;
}

// The mount is fixed to the camera, so it is covered in the first photo's own directions.
// The mount may sit a little off straight down: fx2.z tips the cover forward, fx2.w sideways.
fn tip(v: vec3f, back: f32) -> vec3f {
  let a = P.fx2.z * back;
  let b = P.fx2.w * back;
  var u = vec3f(v.x, v.y * cos(a) - v.z * sin(a), v.y * sin(a) + v.z * cos(a));
  if (back > 0.0) {
    return vec3f(u.x * cos(b) - u.y * sin(b), u.x * sin(b) + u.y * cos(b), u.z);
  }
  u = vec3f(v.x * cos(b) - v.y * sin(b), v.x * sin(b) + v.y * cos(b), v.z);
  return vec3f(u.x, u.y * cos(a) - u.z * sin(a), u.y * sin(a) + u.z * cos(a));
}
fn to_camera(c: vec3f) -> vec3f { return tip(turn(L[0].r, turn(P.level, c)), 1.0); }
fn from_camera(p: vec3f) -> vec3f { return untrn(L[0].r, tip(p, -1.0)); }

fn plain() -> bool { return P.span.x > 0.0; }
// How far a direction is above the horizon. That of a plain photo is straightened with it.
fn above(d: vec3f) -> f32 {
  let u = select(d, untrn(P.level, d), plain());
  return u.y - P.fx3.z * u.z;
}

fn to_uv(d: vec3f) -> vec2f {
  if (plain()) { return vec2f(0.5) + vec2f(0.5, -0.5) * d.xy / max(d.z, 1e-3) / P.span.xy; }
  let n = normalize(d);
  return vec2f(atan2(n.x, n.z) / (2.0 * PI) + 0.5, 0.5 - asin(clamp(n.y, -1.0, 1.0)) / PI);
}
fn from_uv(uv: vec2f) -> vec3f {
  if (plain()) { return normalize(vec3f((uv * 2.0 - 1.0) * vec2f(1.0, -1.0) * P.span.xy, 1.0)); }
  let lon = (uv.x - 0.5) * 2.0 * PI;
  let lat = (0.5 - uv.y) * PI;
  return vec3f(cos(lat) * sin(lon), sin(lat), cos(lat) * cos(lon));
}

// Where an output pixel looks, in the level world.
fn ray(px: vec2f) -> vec3f {
  let uv = px / P.size.xy;
  if (P.mode.x == 3u) { return turn(P.view, from_uv(uv)); }
  let p = vec2f(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0) * P.size.zw;
  // A plain photo is panned over like a print.
  if (plain()) { return normalize(turn(P.view, vec3f(p, 1.0)) + vec3f(P.span.zw, 0.0)); }
  var d: vec3f;
  if (P.mode.x == 0u) {
    d = normalize(vec3f(p, 1.0));
  } else {
    let r = dot(p, p);
    d = vec3f(2.0 * p, 1.0 - r) / (1.0 + r);
  }
  return turn(P.view, d);
}

// Covers the tripod by folding the surrounding ground inwards.
// How far the covered area reaches from straight down, in the direction of `d`.
// Round for a tripod, an ellipse along the car for a car.
// A drawn outline, on the ground seen from above (see ground_xy).
fn drawn() -> bool { return P.fx5.x >= 3.0; }
fn middle() -> vec2f { return P.fx5.yz; }
fn rim_at(i: u32) -> f32 {
  let j = i % 48u;
  return dot(P.rim[j / 4u], vec4f(vec4u(j % 4u) == vec4u(0u, 1u, 2u, 3u)));
}
// How far from the middle along `dir` the outline is. Worked out ahead for 48 ways round, so
// the shader has no loop over the corners and stays quick to build.
fn outline_hit(o: vec2f, dir: vec2f) -> f32 {
  let a = fract(atan2(dir.y, dir.x) / (2.0 * PI) + 1.0) * 48.0;
  let i = u32(floor(a)) % 48u;
  return mix(rim_at(i), rim_at(i + 1u), fract(a));
}

// With a drawn outline, the round shape as wide as fits inside it (only Smart fill asks).
fn cover_reach(d: vec3f) -> f32 {
  let a = P.fx0.x;
  let h = d.xz / max(length(d.xz), 1e-5);
  let along = h.x * sin(P.fx2.x) + h.y * cos(P.fx2.x);
  let across = h.x * cos(P.fx2.x) - h.y * sin(P.fx2.x);
  let k = max(P.fx1.w, 1.0);
  return min(1.0 / sqrt(pow(along / (a * k), 2.0) + pow(across / a, 2.0)), PI * 0.6);
}

// Where `d` is against the covered area: its own distance from the middle, the edge's in the
// same direction, the middle and that direction on the ground. Round or a car's ellipse: angles
// from straight down. A drawn outline: distances on the ground. One path for both, so the
// shader stays quick to build.
struct Place { l: f32, r: f32, o: vec2f, dir: vec2f }
fn place(d: vec3f) -> Place {
  let dr = drawn();
  let o = select(vec2f(0.0), middle(), dr);
  let v = ground_xy(d) - o;
  let len = length(v);
  let dir = v / max(len, 1e-6);
  let l = select(acos(clamp(-d.y, -1.0, 1.0)), len, dr);
  let r = select(cover_reach(d), outline_hit(o, dir), dr);
  return Place(l, r, o, dir);
}

fn cover(d: vec3f) -> vec3f {
  if (P.fx0.x <= 0.0) { return d; }
  let p = place(d);
  if (p.l >= p.r) { return d; }
  let s = 2.0 * p.r - p.l;
  let far = select(tan(0.5 * min(s, PI * 0.999)), min(s, 30.0), drawn());
  return from_ground(p.o + p.dir * far);
}

// 0 at straight down, 1 at the edge of the covered area.
fn covered(d: vec3f) -> f32 {
  if (P.fx0.x <= 0.0) { return 2.0; }
  let p = place(d);
  return p.l / p.r;
}

struct Spot { d: vec3f, dx: vec3f, dy: vec3f, bias: f32 }

fn hash3(p: vec2f) -> vec3f {
  // Whole numbers only: the sine of a large number is different on every graphics chip, and the
  // same timelapse should look the same on all of them.
  var v = vec3u(bitcast<vec2u>(vec2i(p)), 7u) * 1664525u + 1013904223u;
  v.x += v.y * v.z; v.y += v.z * v.x; v.z += v.x * v.y;
  v ^= v >> vec3u(16u);
  v.x += v.y * v.z; v.y += v.z * v.x; v.z += v.x * v.y;
  return vec3f(v >> vec3u(8u)) / 16777216.0;
}

// Smart fill: each cell of the hole takes a turned patch of the ground from a random place
// around it. Seen from above, so the patches keep their size.
fn ground_xy(d: vec3f) -> vec2f { return d.xz / max(1.0 - d.y, 1e-4); }
fn patch_cell() -> f32 { return tan(0.5 * P.fx0.x) * 0.45; }
fn from_ground(g: vec2f) -> vec3f {
  let r2 = dot(g, g);
  return vec3f(2.0 * g.x, r2 - 1.0, 2.0 * g.y) / (r2 + 1.0);
}
// The covered area filled smoothly from its edge: each point mixes the colours just outside
// the edge, the nearer ones counting more, so nothing is mirrored and the middle has no point.
fn soft_fill(k: vec3f) -> vec3f {
  let p = ground_xy(k);
  var acc = vec3f(0.0);
  var sum = 0.0;
  for (var i = 0u; i < 24u; i++) {
    let v = P.edge[i / 2u];
    let b = select(v.xy, v.zw, (i & 1u) == 1u);
    let st = 0.03 * (1.0 + length(b));
    let sp = Spot(from_camera(from_ground(b)), from_camera(from_ground(b + vec2f(st, 0.0))), from_camera(from_ground(b + vec2f(0.0, st))), 1.5);
    let e = p - b;
    let w = 1.0 / (dot(e, e) + 1e-4);
    acc += w * mixed(sp, 0u);
    sum += w;
  }
  return acc / sum;
}

// The user's patch: a picture laid flat under the camera, turned with the mount, over a colour.
fn own_patch(k: vec3f) -> vec3f {
  let g = ground_xy(k) - select(vec2f(0.0), middle(), drawn());
  let along = g.x * sin(P.fx2.x) + g.y * cos(P.fx2.x);
  let across = g.x * cos(P.fx2.x) - g.y * sin(P.fx2.x);
  if (P.fx4.w <= 0.0) { return P.fx4.rgb; }
  // As large as fits inside the covered shape.
  let wide = tan(0.5 * P.fx0.x) * 2.0 * 0.66;
  let long = tan(0.5 * min(P.fx0.x * max(P.fx1.w, 1.0), 2.6)) * 2.0 * 0.66;
  var size = vec2f(wide, wide / P.fx4.w);
  if (size.y > long) { size = vec2f(long * P.fx4.w, long); }
  let uv = vec2f(across / size.x + 0.5, 0.5 - along / size.y);
  if (any(uv < vec2f(0.0)) || any(uv > vec2f(1.0))) { return P.fx4.rgb; }
  let t = textureSampleLevel(patch_pic, clampy, uv, 0.0);
  return mix(P.fx4.rgb, t.rgb, t.a);
}

fn patch_source(d: vec3f, cell: vec2f) -> vec3f {
  let h = hash3(cell);
  let th = h.x * 6.2831853;
  let dir = vec2f(cos(th), sin(th));
  let reach = cover_reach(vec3f(dir.x, -1.0, dir.y));
  let rr = tan(0.5 * min(reach, 2.6)) * (1.2 + 0.35 * h.y);
  let c = patch_cell();
  let off = ground_xy(d) - (cell + 0.5) * c;
  let a = h.z * 6.2831853;
  let turned = vec2f(off.x * cos(a) - off.y * sin(a), off.x * sin(a) + off.y * cos(a));
  return from_ground(dir * rr + turned);
}

fn wrap(v: vec2f) -> vec2f {
  if (plain()) { return v; }
  return vec2f(v.x - round(v.x), v.y);
}

fn tap(i: u32, s: Spot, bias: f32) -> vec3f {
  let l = L[i];
  var d = s.d;
  var dx = s.dx;
  var dy = s.dy;
  if (l.info.y != NONE) {
    let uv = to_uv(d);
    let size = vec2f(textureDimensions(flows).xy);
    let f = select(textureSampleLevel(flows, smp, uv, l.info.y, 0.0).xy, textureSampleLevel(flows, clampy, uv, l.info.y, 0.0).xy, plain());
    let m = from_uv(uv + f * l.r[1].w / size) - d;
    d += m; dx += m; dy += m;
  }
  let uv = to_uv(turn(l.r, d));
  let k = exp2(s.bias + bias);
  let gx = wrap(to_uv(turn(l.r, dx)) - uv) * k;
  let gy = wrap(to_uv(turn(l.r, dy)) - uv) * k;
  // Past the side of a plain photo its edge goes on, instead of the other side.
  if (plain()) { return textureSampleGrad(photos, clampy, uv, l.info.x, gx, gy).rgb * l.gain.rgb; }
  // Near straight up and down a 360 photo is stretched sideways, more than the 8 to 1 the sampler
  // can follow. It would take a smaller copy, which is as coarse up and down. Neighbours sideways
  // show the same bit of sky there, so nothing is lost by looking at fewer.
  let along = max(abs(gx.y), abs(gy.y));
  let far = max(abs(gx.x), abs(gy.x)) > 4.0 * along;
  let hx = select(gx, vec2f(4.0 * along, 0.0), far);
  let hy = select(gy, vec2f(0.0, along), far);
  return textureSampleGrad(photos, smp, uv, l.info.x, hx, hy).rgb * l.gain.rgb;
}

fn luma(c: vec3f) -> f32 { return dot(c, vec3f(0.2126, 0.7152, 0.0722)); }
fn encode(c: vec3f) -> vec3f {
  let x = clamp(c, vec3f(0.0), vec3f(1.0));
  return select(1.055 * pow(x, vec3f(1.0 / 2.4)) - 0.055, x * 12.92, x <= vec3f(0.0031308));
}

fn mixed(s: Spot, kind: u32) -> vec3f {
  var c = vec3f(0.0);
  for (var i = 0u; i < P.mode.y; i++) {
    if (L[i].info.z == kind) { c += tap(i, s, 0.0) * L[i].r[0].w; }
  }
  return c;
}

// Averages neighbours that show the same thing. Moving things keep their own pixels.
fn cleaned(s: Spot, base: vec3f) -> vec3f {
  if (!CLEAN || P.fx0.z <= 0.0) { return base; }
  // As wide in the picture whatever its size, so the preview shows what the video will be.
  let blur = 2.5 + log2(max(P.size.x, P.size.y) / 1920.0);
  var soft = vec3f(0.0);
  for (var i = 0u; i < P.mode.y; i++) {
    if (L[i].info.z == 0u) { soft += tap(i, s, blur) * L[i].r[0].w; }
  }
  var sum = base;
  var n = 1.0;
  let width = P.fx0.z * (luma(soft) + 0.004);
  for (var i = 0u; i < P.mode.y; i++) {
    if (L[i].info.z != 1u) { continue; }
    let here = tap(i, s, 0.0);
    let e = (tap(i, s, blur) - soft) / width;
    let own = (here - base) / (width * 4.0);
    let w = exp(-dot(e, e) - dot(own, own));
    sum += here * w;
    n += w;
  }
  return sum / n;
}

// People and cars are gone from most neighbouring photos, so the middle value is the ground.
fn without_passing(s: Spot, base: vec3f) -> vec3f {
  let ground = 1.0 - smoothstep(-0.02, 0.05, above(s.d));
  if (!PASSING || P.fx0.w <= 0.0 || ground <= 0.0) { return base; }
  var v: array<vec3f, 15>;
  var n = 0u;
  for (var i = 0u; i < P.mode.y && n < 15u; i++) {
    if (L[i].info.z != 2u) { continue; }
    v[n] = tap(i, s, 0.0);
    n++;
  }
  if (n < 3u) { return base; }
  // Sorted by brightness, each colour on its own.
  for (var a = 1u; a < n; a++) {
    for (var b = a; b > 0u; b--) {
      let lo = min(v[b - 1u], v[b]);
      let hi = max(v[b - 1u], v[b]);
      v[b - 1u] = lo;
      v[b] = hi;
    }
  }
  let m = v[n / 2u];
  let d = abs(encode(base) - encode(m));
  let lo = P.fx0.w;
  let k = smoothstep(lo, lo * 3.0, max(d.r, max(d.g, d.b)));
  return mix(base, m, k * ground);
}

fn look(linear: vec3f) -> vec3f {
  let w = P.look1.x * 0.25;
  var c = linear * exp2(P.look0.x) * exp(vec3f(w, -P.look1.y * 0.2, -w));
  c = encode(c);
  let k = P.look0.y;
  c = select(mix(c, vec3f(0.4), -k * 0.6), mix(c, c * c * (3.0 - 2.0 * c), k), k >= 0.0);
  let i = 1.0 - c;
  c += P.look0.w * c * i * i * i * 1.5;
  c = mix(vec3f(dot(c, vec3f(0.299, 0.587, 0.114))), c, 1.0 + P.look0.z);
  c = clamp(c, vec3f(0.0), vec3f(1.0));
  if (P.look1.z > 0.0) {
    let n = P.look1.w;
    c = mix(c, textureSampleLevel(lut, clampy, (c * (n - 1.0) + 0.5) / n, 0.0).rgb, P.look1.z);
  }
  return c;
}

@fragment fn fs(in: V) -> @location(0) vec4f {
  let px = in.pos.xy;
  let l = P.level;
  // Steps towards the middle, so a full 360 picture never steps over a pole.
  let down = select(1.0, -1.0, px.y > P.size.y * 0.5);
  let raw = Spot(ray(px), ray(px + vec2f(1.0, 0.0)), ray(px + vec2f(0.0, down)), 0.0);
  let k0 = to_camera(raw.d);
  let k1 = to_camera(raw.dx);
  let k2 = to_camera(raw.dy);
  var s = Spot(turn(l, raw.d), turn(l, raw.dx), turn(l, raw.dy), 0.0);
  let q = covered(k0);
  if (q < 1.0) {
    s = Spot(from_camera(cover(k0)), from_camera(cover(k1)), from_camera(cover(k2)), 0.0);
  }
  if (q < 1.0) {
    s.bias = select(5.0 * (1.0 - smoothstep(0.0, 1.0, q)), 9.0 * (1.0 - smoothstep(0.75, 1.0, q)), P.fx2.y == 1.0 || P.fx2.y == 3.0);
  }
  var c = without_passing(s, mixed(s, 0u));
  // Ground keeps its mirrored ground towards the edge; Soft and Soft dark are smooth throughout.
  if (SOFT && q < 1.0 && (P.fx2.y == 0.0 || P.fx2.y == 1.0 || P.fx2.y == 3.0)) {
    let keep = select(smoothstep(0.88, 1.0, q), smoothstep(0.35, 0.85, q), P.fx2.y == 0.0);
    c = mix(soft_fill(k0), c, keep);
  }
  if (q < 1.0 && P.fx2.y == 5.0) {
    c = mix(own_patch(k0), c, smoothstep(0.9, 0.97, q));
  }
  if (SMART && P.fx2.y == 4.0 && q < 1.0) {
    let u = ground_xy(k0) / patch_cell() - 0.5;
    let b = floor(u);
    let f = smoothstep(vec2f(0.0), vec2f(1.0), fract(u));
    var acc = vec3f(0.0);
    for (var k = 0u; k < 4u; k++) {
      let o = vec2f(f32(k & 1u), f32(k >> 1u));
      let w = mix(1.0 - f.x, f.x, o.x) * mix(1.0 - f.y, f.y, o.y);
      let cell = b + o;
      let sp = Spot(from_camera(patch_source(k0, cell)), from_camera(patch_source(k1, cell)), from_camera(patch_source(k2, cell)), 0.5);
      acc += w * mixed(sp, 0u);
    }
    c = mix(acc, c, smoothstep(0.9, 1.0, q));
  }
  c = cleaned(s, c);
  if (P.fx0.y > 0.0) {
    let t = textureSampleLevel(trail, smp, to_uv(s.d), 0.0).rgb * P.fx3.y;
    let here = select(1.0, smoothstep(0.0, 0.05, above(s.d)), P.fx3.x > 0.5);
    c = mix(c, max(c, t), here);
  }
  var o = look(c);
  if (P.fx2.y == 2.0 && q < 1.0) {
    o = mix(vec3f(0.012), o, smoothstep(0.93, 1.0, q));
  }
  if (P.fx2.y == 3.0 && q < 1.0) {
    o = mix(o * 0.12, o, smoothstep(0.5, 1.0, q));
  }
  var t = textureSampleLevel(overlay, clampy, px / P.size.xy, 0.0);
  if (COMPARE && P.mode.z != 0u) {
    // Before is the photo as the camera took it: not steadied, straightened, coloured or written on.
    let before = P.mode.z == 3u;
    let c = mixed(Spot(select(s.d, raw.d, before), select(s.dx, raw.dx, before), select(s.dy, raw.dy, before), select(s.bias, 0.0, before)), 3u);
    let other = select(look(c), encode(c), before);
    let x = select(px.x - P.fx1.x * P.size.x, px.y - P.fx1.x * P.size.y, P.fx1.z > 0.5);
    if (P.mode.z == 2u) {
      o = clamp(abs(o - other) * P.fx1.y, vec3f(0.0), vec3f(1.0));
    } else if (x > 0.0) {
      o = other;
      t *= select(1.0, 0.0, before);
    }
    // Shown whole there is nothing to divide.
    if (P.mode.z != 2u && P.fx1.x > 0.0 && P.fx1.x < 1.0 && abs(x) < max(1.0, max(P.size.x, P.size.y) / 900.0)) { o = vec3f(1.0); }
  }
  o = o * (1.0 - t.a) + t.rgb;
  // A fixed fine pattern hides bands in dark skies.
  let n = fract(52.9829189 * fract(dot(px, vec2f(0.06711056, 0.00583715)))) - 0.5;
  return vec4f(o + n / 255.0, 1.0);
}

fn trail_spot(px: vec2f) -> Spot {
  let down = select(1.0, -1.0, px.y > P.size.y * 0.5);
  return Spot(from_uv(px / P.size.xy), from_uv((px + vec2f(1.0, 0.0)) / P.size.xy), from_uv((px + vec2f(0.0, down)) / P.size.xy), 0.0);
}

// Lays one photo onto the star trail picture, faded by gain.w. The blend state keeps the
// brighter value. With fx0.w on, only lights with a brightness between fx0.x and fx0.y are
// kept, and with fx0.z above 0 only those brighter than the ring that far around them.
@fragment fn fs_trail(in: V) -> @location(0) vec4f {
  let px = in.pos.xy;
  let c = tap(in.inst, trail_spot(px), 0.0);
  var keep = 1.0;
  if (P.fx0.w > 0.5) {
    let b = luma(encode(c));
    if (P.fx0.x > 0.0) { keep *= smoothstep(P.fx0.x - 0.04, P.fx0.x + 0.04, b); }
    if (P.fx0.y < 1.0) { keep *= 1.0 - smoothstep(P.fx0.y - 0.04, P.fx0.y + 0.04, b); }
    if (P.fx0.z > 0.0 && keep > 0.0) {
      var ring = 0.0;
      for (var k = 0; k < 8; k++) {
        let a = f32(k) * PI * 0.25;
        ring += luma(encode(tap(in.inst, trail_spot(px + vec2f(cos(a), sin(a)) * P.fx0.z), 0.0)));
      }
      keep *= smoothstep(0.04, 0.12, b - ring / 8.0);
    }
  }
  return vec4f(c * keep * L[in.inst].gain.w, 1.0);
}
