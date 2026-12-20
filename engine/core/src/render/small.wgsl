// Halving for mip levels, and the colour split video encoders want.
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var smp: sampler;
struct V { @builtin(position) pos: vec4f, @location(0) uv: vec2f }

@vertex fn vs(@builtin(vertex_index) i: u32) -> V {
  let p = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
  return V(vec4f(p * 2.0 - 1.0, 0.0, 1.0), vec2f(p.x, 1.0 - p.y));
}
@fragment fn copy(in: V) -> @location(0) vec4f { return textureSampleLevel(src, smp, in.uv, 0.0); }

// BT.709, limited range.
@fragment fn luma(in: V) -> @location(0) vec4f {
  let c = textureLoad(src, vec2i(in.pos.xy), 0).rgb;
  return vec4f((16.0 + 219.0 * dot(c, vec3f(0.2126, 0.7152, 0.0722))) / 255.0, 0.0, 0.0, 1.0);
}
@fragment fn chroma(in: V) -> @location(0) vec4f {
  let c = textureSampleLevel(src, smp, in.uv, 0.0).rgb;
  let y = dot(c, vec3f(0.2126, 0.7152, 0.0722));
  return vec4f((128.0 + 224.0 * (c.b - y) / 1.8556) / 255.0, (128.0 + 224.0 * (c.r - y) / 1.5748) / 255.0, 0.0, 1.0);
}
