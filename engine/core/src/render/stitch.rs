//! The two fisheyes joined on the graphics card, with exactly the model of `crate::stitch`.

use super::{pass, pipeline, Gpu};
use crate::jpeg::Rgb;
use crate::stitch::Rig;
use anyhow::{bail, Result};
use bytemuck::{Pod, Zeroable};
use std::sync::Arc;

pub struct Stitcher {
    gpu: Arc<Gpu>,
    pipe: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    fish: [wgpu::Texture; 2],
    out: wgpu::Texture,
    params: wgpu::Buffer,
    smp: wgpu::Sampler,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct LensU {
    m: [[f32; 4]; 3],
    a: [f32; 4],
    b: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Params {
    l: [LensU; 2],
    out: [f32; 4],
}

impl Stitcher {
    /// For lens pictures of size `fish`, making pictures of size `out`. With `bgra` the lens
    /// pictures come as blue, green, red, unused (as video decoders give them); else red,
    /// green, blue, unused.
    pub fn new(gpu: Arc<Gpu>, fish: (u32, u32), out: (u32, u32), bgra: bool) -> Result<Stitcher> {
        let d = &gpu.device;
        let m = d.create_shader_module(wgpu::include_wgsl!("stitch.wgsl"));
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::FRAGMENT, ty, count: None };
        let tex = wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false };
        let layout = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                entry(0, wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }),
                entry(1, tex),
                entry(2, tex),
                entry(3, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)),
            ],
        });
        let pipe = pipeline(d, &layout, &m, "fs", wgpu::TextureFormat::Rgba8Unorm, None, &[]);
        let format = if bgra { wgpu::TextureFormat::Bgra8Unorm } else { wgpu::TextureFormat::Rgba8Unorm };
        let lens = || gpu.texture(fish.0, fish.1, format, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST);
        let out = gpu.texture(out.0, out.1, wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
        let params = d.create_buffer(&wgpu::BufferDescriptor { label: None, size: std::mem::size_of::<Params>() as u64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let smp = d.create_sampler(&wgpu::SamplerDescriptor { mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default() });
        let fish = [lens(), lens()];
        // Going on without the room for these would give black photos.
        if let Some(why) = gpu.trouble() {
            bail!(why);
        }
        Ok(Stitcher { fish, gpu, pipe, layout, out, params, smp })
    }

    /// One 360 picture from the two lens pictures (4 bytes a pixel, rows packed).
    pub fn run(&self, rig: &Rig, fish: [&[u8]; 2]) -> Result<Rgb> {
        let g = &self.gpu;
        let size = self.fish[0].size();
        anyhow::ensure!(fish.iter().all(|f| f.len() == (size.width * size.height * 4) as usize), "The lens pictures are not the expected size.");
        for (t, px) in self.fish.iter().zip(fish) {
            g.queue.write_texture(t.as_image_copy(), px, wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(size.width * 4), rows_per_image: None }, size);
        }
        let lens = |l: &crate::stitch::Lens| {
            let r = crate::rot::view(l.turn[0], l.turn[1], l.turn[2]);
            // Rows of the transpose are the columns of the turn.
            let col = |c: usize| [r[0][c], r[1][c], r[2][c], 0.0];
            LensU { m: [col(0), col(1), col(2)], a: [l.cx, l.cy, l.f, l.k], b: [l.gain, l.reach, size.width as f32, size.height as f32] }
        };
        let p = Params { l: [lens(&rig.lenses[0]), lens(&rig.lenses[1])], out: [self.out.width() as f32, self.out.height() as f32, rig.band, 0.0] };
        g.queue.write_buffer(&self.params, 0, bytemuck::bytes_of(&p));
        let view = |t: &wgpu::Texture| t.create_view(&Default::default());
        let (v0, v1) = (view(&self.fish[0]), view(&self.fish[1]));
        let b = g.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: self.params.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&v0) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&v1) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&self.smp) },
            ],
        });
        let mut e = g.device.create_command_encoder(&Default::default());
        {
            let out = view(&self.out);
            let mut r = pass(&mut e, &out, wgpu::LoadOp::Clear(wgpu::Color::BLACK));
            r.set_pipeline(&self.pipe);
            r.set_bind_group(0, &b, &[]);
            r.draw(0..3, 0..1);
        }
        g.queue.submit([e.finish()]);
        let b = g.read(&self.out, 4)?;
        if let Some(why) = g.trouble() {
            bail!(why);
        }
        Ok(Rgb { w: self.out.width() as usize, h: self.out.height() as usize, px: b.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rgba(p: &Rgb) -> Vec<u8> {
        p.px.chunks_exact(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect()
    }

    #[test]
    fn a_graphics_card_without_the_room_says_so_instead_of_giving_black_photos() {
        let gpu = Gpu::new().unwrap();
        gpu.stay_calm();
        let most = gpu.device.limits().max_texture_dimension_2d;
        let e = Stitcher::new(gpu.clone(), (64, 64), (most + 1, 64), false).err().unwrap().to_string();
        assert!(e.contains("graphics card"), "{e}");
        // And it can go on with something smaller.
        assert!(Stitcher::new(gpu, (64, 64), (128, 64), false).is_ok());
    }

    #[test]
    fn gpu_matches_cpu() {
        let _lock = crate::test_lock::heavy();
        let mut rig = crate::stitch::tests::true_rig();
        rig.lenses[1].gain = 1.1;
        let (fish, _) = crate::synth::fisheye_pair(&rig, 1024);
        let want = crate::stitch::stitch_cpu(&rig, [&fish[0], &fish[1]], 1920, 960);
        let gpu = Gpu::new().unwrap();
        let s = Stitcher::new(gpu.clone(), (1024, 1024), (1920, 960), false).unwrap();
        let got = s.run(&rig, [&rgba(&fish[0]), &rgba(&fish[1])]).unwrap();
        assert_eq!((got.w, got.h), (1920, 960));
        let diffs: Vec<u32> = got.px.iter().zip(&want.px).map(|(a, b)| (*a as i32 - *b as i32).unsigned_abs()).collect();
        let mean = diffs.iter().map(|d| *d as f64).sum::<f64>() / diffs.len() as f64;
        let max = *diffs.iter().max().unwrap();
        // Graphics drawn by the processor, as on a computer without a card, round more coarsely.
        let most = if gpu.name.contains("llvmpipe") { 16 } else { 8 };
        let far: Vec<_> = (0..diffs.len()).step_by(3).filter(|&i| diffs[i..i + 3].iter().any(|d| *d >= most)).map(|i| (i / 3 % 1920, i / 3 / 1920, &got.px[i..i + 3], &want.px[i..i + 3])).collect();
        assert!(mean < 1.0 && max < most, "mean {mean}, max {max}, {} pixels differ: {:?}", far.len(), &far[..far.len().min(12)]);
        // The same with lens pictures in blue-green-red order.
        let bgr = |p: &Rgb| p.px.chunks_exact(3).flat_map(|c| [c[2], c[1], c[0], 255]).collect::<Vec<u8>>();
        let s = Stitcher::new(gpu.clone(), (1024, 1024), (1920, 960), true).unwrap();
        let again = s.run(&rig, [&bgr(&fish[0]), &bgr(&fish[1])]).unwrap();
        assert_eq!(again.px, got.px);
        // Full size, timed.
        let big = Stitcher::new(gpu, (3840, 3840), (7680, 3840), true).unwrap();
        let k = 3840.0 / 1024.0;
        let mut r = rig;
        for l in &mut r.lenses {
            (l.cx, l.cy, l.f) = (l.cx * k, l.cy * k, l.f * k);
        }
        let px = vec![128u8; 3840 * 3840 * 4];
        let t = std::time::Instant::now();
        for _ in 0..3 {
            big.run(&r, [&px, &px]).unwrap();
        }
        println!("7680 x 3840 from 3840 fisheyes: {:.0} ms each", t.elapsed().as_secs_f64() * 1000.0 / 3.0);
    }
}
