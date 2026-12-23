// Two fisheyes joined into one 360 picture; the model is crate::stitch's, line for line.
struct Lens {
  // Rows of the lens's turn, transposed: world to lens.
  m0: vec4f, m1: vec4f, m2: vec4f,
  // cx, cy, f, k
  a: vec4f,
  // gain, reach (degrees), picture width, height
  b: vec4f,
}
struct P { l0: Lens, l1: Lens, out: vec4f }
@group(0) @binding(0) var<uniform> u: P;
@group(0) @binding(1) var f0: texture_2d<f32>;
@group(0) @binding(2) var f1: texture_2d<f32>;
@group(0) @binding(3) var smp: sampler;

struct V { @builtin(position) pos: vec4f }
@vertex fn vs(@builtin(vertex_index) i: u32) -> V {
  let p = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
  return V(vec4f(p * 2.0 - 1.0, 0.0, 1.0));
}

const PI = 3.14159265358979;

// Point on the lens picture, and the angle from its axis in degrees.
fn to_lens(l: Lens, d: vec3f) -> vec3f {
  let v = vec3f(dot(l.m0.xyz, d), dot(l.m1.xyz, d), dot(l.m2.xyz, d));
  let s = length(v.xy);
  // acos would be coarse near the middle of the lens, more so on some graphics cards.
  let a = atan2(s, v.z);
  let r = l.a.z * a * (1.0 + l.a.w * a * a);
  var p = l.a.xy;
  if (s >= 1e-9) { p = l.a.xy + r * vec2f(v.x, -v.y) / s; }
  return vec3f(p, degrees(a));
}

fn weight(l: Lens, q: vec3f) -> f32 {
  let inside = q.x >= 0.0 && q.y >= 0.0 && q.x <= l.b.z && q.y <= l.b.w;
  return select(0.0, clamp((l.b.y - q.z) / max(u.out.z, 0.01), 0.0, 1.0), inside);
}

@fragment fn fs(in: V) -> @location(0) vec4f {
  let lon = (in.pos.x / u.out.x - 0.5) * 2.0 * PI;
  let lat = (0.5 - in.pos.y / u.out.y) * PI;
  let d = vec3f(cos(lat) * sin(lon), sin(lat), cos(lat) * cos(lon));
  let q0 = to_lens(u.l0, d);
  let q1 = to_lens(u.l1, d);
  let w0 = weight(u.l0, q0);
  let w1 = weight(u.l1, q1);
  let c0 = textureSampleLevel(f0, smp, q0.xy / u.l0.b.zw, 0.0).rgb * u.l0.b.x;
  let c1 = textureSampleLevel(f1, smp, q1.xy / u.l1.b.zw, 0.0).rgb * u.l1.b.x;
  var c: vec3f;
  if (w0 + w1 > 0.0) {
    c = (c0 * w0 + c1 * w1) / (w0 + w1);
  } else {
    c = select(c1, c0, q0.z <= q1.z);
  }
  return vec4f(c, 1.0);
}
