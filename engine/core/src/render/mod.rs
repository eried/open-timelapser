//! Turns a `Shot` into a picture on the GPU. Preview and export both come through here.

mod pool;
pub mod shot;
pub mod stitch;

pub use pool::{fitting, Image, Pool, Upload, Uploads};
pub use shot::{layers, shot, Compare, Kind, Shot, Trail};

use crate::jpeg::Rgb;
use crate::overlay::Drawn;
use crate::project::Projection;
use crate::rot::{apply, Span, M3, V3};
use anyhow::{bail, Context, Result};
use bytemuck::{Pod, Zeroable};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::ThreadId;

pub struct Gpu {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub name: String,
    pub backend: wgpu::Backend,
    /// Compiled once, because compiling takes long enough to notice.
    pipes: OnceLock<Pipes>,
    trouble: Arc<Trouble>,
}

/// What the graphics card refused. Left alone, the first refusal would end the thread it came to.
#[derive(Default)]
struct Trouble {
    /// By the thread it came to: preview and export share the card, and neither may take what
    /// the other has to hear.
    first: Mutex<HashMap<ThreadId, String>>,
    /// The driver was stopped or started again.
    lost: AtomicBool,
    /// Tests want to know at once, unless they provoke it.
    calm: AtomicBool,
}

impl Trouble {
    fn tell(&self, why: String) {
        if cfg!(test) && !self.calm.load(Ordering::Relaxed) {
            panic!("the graphics card refused: {why}");
        }
        self.first.lock().unwrap_or_else(|e| e.into_inner()).entry(std::thread::current().id()).or_insert(why);
    }
}

/// The graphics card, opened again when it was lost.
pub struct Graphics {
    /// See [`Gpu::card`].
    card: i64,
    pub name: String,
    pub backend: wgpu::Backend,
    now: Mutex<Option<Arc<Gpu>>>,
}

impl Graphics {
    pub fn of(g: Arc<Gpu>) -> Arc<Graphics> {
        Arc::new(Graphics { card: g.card(), name: g.name.clone(), backend: g.backend, now: Mutex::new(Some(g)) })
    }

    /// One that works. A lost card can be opened again only when its driver runs and everybody
    /// has let go of what was made on it, so this tries for some seconds, as long as `go_on`.
    pub fn get(&self, go_on: &dyn Fn() -> bool) -> Result<Arc<Gpu>> {
        let mut now = self.now.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(g) = now.as_ref().filter(|g| !g.lost()) {
            return Ok(g.clone());
        }
        *now = None;
        for k in 0..30 {
            if !go_on() {
                break;
            }
            // In the end another card is better than none.
            let any = k > 25;
            let g = Gpu::on((self.card != 0).then_some(self.card)).or_else(|e| if any { Gpu::new() } else { Err(e) });
            if let Some(g) = g.ok().filter(|g| any || g.name == self.name) {
                *now = Some(g.clone());
                return Ok(g);
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        bail!(STOPPED)
    }
}

const STOPPED: &str = "The graphics card stopped. Try again.";

/// What is asked of a graphics card: what everything here was made for, and never more than it has.
fn limits(have: &wgpu::Limits) -> wgpu::Limits {
    let mut l = wgpu::Limits::default();
    l.max_texture_dimension_2d = have.max_texture_dimension_2d.min(16384);
    l.max_buffer_size = have.max_buffer_size.min(1 << 30);
    l.or_worse_values_from(have)
}

impl Gpu {
    /// The fastest one.
    pub fn new() -> Result<Arc<Gpu>> {
        Self::on(None)
    }

    /// Names the graphics card, so the window and the engine can tell if they share one.
    pub fn card(&self) -> i64 {
        #[cfg(windows)]
        if let Some(d) = unsafe { self.device.as_hal::<wgpu::hal::api::Dx12>() } {
            let l = unsafe { d.raw_device().GetAdapterLuid() };
            return (l.HighPart as i64) << 32 | l.LowPart as i64;
        }
        0
    }

    pub fn on(card: Option<i64>) -> Result<Arc<Gpu>> {
        let backends = if cfg!(windows) { wgpu::Backends::DX12 } else { wgpu::Backends::PRIMARY };
        let mut d = wgpu::InstanceDescriptor::new_without_display_handle();
        d.backends = backends;
        let instance = wgpu::Instance::new(d);
        let adapter = match card {
            None => pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                ..Default::default()
            }))
            .ok(),
            Some(c) => pollster::block_on(instance.enumerate_adapters(backends)).into_iter().find(|a| card_of(a) == c),
        }
        .context("No usable graphics processor was found.")?;
        let info = adapter.get_info();
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor { required_limits: limits(&adapter.limits()), ..Default::default() }))?;
        let trouble: Arc<Trouble> = Default::default();
        let t = trouble.clone();
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            t.tell(match e {
                wgpu::Error::OutOfMemory { .. } => "The graphics card has too little memory for this.".into(),
                e => format!("The graphics card could not do this. ({})", e.to_string().lines().next().unwrap_or_default()),
            })
        }));
        let t = trouble.clone();
        device.set_device_lost_callback(move |_, _| t.lost.store(true, Ordering::Relaxed));
        Ok(Arc::new(Gpu { instance, adapter, device, queue, name: info.name, backend: info.backend, pipes: OnceLock::new(), trouble }))
    }

    /// The first thing the graphics card refused this thread since it last asked, in plain words.
    pub fn trouble(&self) -> Option<String> {
        let first = self.trouble.first.lock().unwrap_or_else(|e| e.into_inner()).remove(&std::thread::current().id());
        if self.trouble.lost.load(Ordering::Relaxed) { Some(STOPPED.into()) } else { first }
    }

    /// Whether its driver was stopped or started again. Everything made on it is gone then, and
    /// [`Graphics::get`] opens it anew.
    pub fn lost(&self) -> bool {
        // A card that is gone is only noticed when something is asked of it.
        if !self.trouble.lost.load(Ordering::Relaxed) {
            let _ = self.device.create_buffer(&wgpu::BufferDescriptor { label: None, size: 16, usage: wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        }
        self.trouble.lost.load(Ordering::Relaxed)
    }

    /// Does something long on the card. Should that be lost meanwhile, it breaks in many ways, and
    /// this says why.
    pub fn during<T>(&self, work: impl FnOnce() -> Result<T>) -> Result<T> {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
        match r {
            Ok(Ok(v)) => Ok(v),
            _ if self.lost() => bail!(STOPPED),
            Ok(e) => e,
            Err(p) => std::panic::resume_unwind(p),
        }
    }

    /// As if its driver had been stopped.
    #[cfg(test)]
    pub fn lose(&self) {
        self.stay_calm();
        // It is refused while another thread writes into a buffer.
        while std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.device.destroy())).is_err() {}
        self.trouble.lost.store(true, Ordering::Relaxed);
    }

    /// From now on refusals are only noted, as they are outside tests.
    #[cfg(test)]
    pub fn stay_calm(&self) {
        self.trouble.calm.store(true, Ordering::Relaxed);
    }

    /// Gets the programs that draw the preview ready in the background, so the first picture
    /// doesn't have to wait for them.
    pub fn warm(self: &Arc<Self>, bgra: bool) {
        for k in 0..5 {
            let me = self.clone();
            std::thread::spawn(move || {
                let p = me.pipes();
                match k {
                    0 => p.main(bgra, 0),
                    1 => p.lay(),
                    2 => p.main(bgra, SOFT),
                    3 => p.main(bgra, COMPARE),
                    _ => p.main(bgra, CLEAN | PASSING),
                };
            });
        }
    }

    /// Makes one in the background, once.
    fn make(self: &Arc<Self>, bgra: bool, extras: usize) {
        use std::sync::atomic::Ordering::SeqCst;
        if self.pipes().making[bgra as usize].fetch_or(1 << extras, SeqCst) >> extras & 1 == 0 {
            let me = self.clone();
            std::thread::spawn(move || {
                me.pipes().main(bgra, extras);
            });
        }
    }

    fn pipes(&self) -> &Pipes {
        self.pipes.get_or_init(|| Pipes::new(&self.device))
    }

    /// A plain 2D texture without mip levels.
    pub fn texture(&self, w: u32, h: u32, format: wgpu::TextureFormat, usage: wgpu::TextureUsages) -> wgpu::Texture {
        self.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
    }

    /// Reads a texture back as tightly packed bytes.
    pub fn read(&self, t: &wgpu::Texture, bytes_per_pixel: u32) -> Result<Vec<u8>> {
        let (w, h) = (t.width(), t.height());
        let row = (w * bytes_per_pixel).next_multiple_of(256);
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (row * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut e = self.device.create_command_encoder(&Default::default());
        self.copy_out(&mut e, t, &buf, row);
        self.queue.submit([e.finish()]);
        self.map(&buf, row, w * bytes_per_pixel, h, None)
    }

    pub fn copy_out(&self, e: &mut wgpu::CommandEncoder, t: &wgpu::Texture, buf: &wgpu::Buffer, row: u32) {
        e.copy_texture_to_buffer(
            t.as_image_copy(),
            wgpu::TexelCopyBufferInfo { buffer: buf, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None } },
            t.size(),
        );
    }

    /// Waits for `after`, or for everything, and returns the bytes without row padding.
    pub fn map(&self, buf: &wgpu::Buffer, row: u32, used: u32, h: u32, after: Option<wgpu::SubmissionIndex>) -> Result<Vec<u8>> {
        let s = buf.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        s.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        self.device.poll(wgpu::PollType::Wait { submission_index: after, timeout: None })?;
        rx.recv()??;
        let m = s.get_mapped_range()?;
        let mut out = Vec::with_capacity((used * h) as usize);
        for y in 0..h as usize {
            out.extend_from_slice(&m[y * row as usize..][..used as usize]);
        }
        drop(m);
        buf.unmap();
        Ok(out)
    }
}

fn card_of(a: &wgpu::Adapter) -> i64 {
    #[cfg(windows)]
    if let Some(d) = unsafe { a.as_hal::<wgpu::hal::api::Dx12>() } {
        if let Ok(i) = unsafe { d.as_raw().GetDesc1() } {
            return (i.AdapterLuid.HighPart as i64) << 32 | i.AdapterLuid.LowPart as i64;
        }
    }
    let _ = a;
    0
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Params {
    view: [[f32; 4]; 3],
    level: [[f32; 4]; 3],
    size: [f32; 4],
    mode: [u32; 4],
    look0: [f32; 4],
    look1: [f32; 4],
    fx0: [f32; 4],
    fx1: [f32; 4],
    fx2: [f32; 4],
    fx3: [f32; 4],
    fx4: [f32; 4],
    /// Corners of a drawn outline, then their count and middle.
    fx5: [f32; 4],
    /// Plain photos: half their width and height, then the middle of the view. Zeros: 360.
    span: [f32; 4],
    rim: [[f32; 4]; 12],
    /// 24 spots just outside the covered area, on the ground seen from above, two to each.
    edge: [[f32; 4]; 12],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuLayer {
    r: [[f32; 4]; 3],
    gain: [f32; 4],
    info: [u32; 4],
}

const NONE: u32 = u32::MAX;
/// Photos joined into one star trail block.
const BLOCK: usize = 16;
const TRAIL_SIZE: (u32, u32) = (2560, 1280);
/// Motions kept between photos: those of a second ahead, and some more.
const FLOWS: u32 = 40;

fn span_of(s: Span, slide: [f32; 2]) -> [f32; 4] {
    match s {
        Span::Sphere => [0.0; 4],
        Span::Window { x, y } => [x, y, slide[0], slide[1]],
    }
}

fn rows(m: &M3, w: V3) -> [[f32; 4]; 3] {
    [0, 1, 2].map(|i| [m[i][0], m[i][1], m[i][2], w[i]])
}

/// 24 spots around the covered area, 1.12 times as far out as its edge, on the ground seen
/// from above. The soft fill mixes the colours there; worked out here so the shader stays quick
/// to build.
fn edge_spots(s: &Shot, angle: f32) -> [[f32; 2]; 24] {
    let outline = s.outline_ground();
    std::array::from_fn(|i| {
        let th = i as f32 * std::f32::consts::TAU / 24.0;
        let dir = [th.cos(), th.sin()];
        if let Some((g, mid, _)) = &outline {
            let r = hit(g, *mid, dir) * 1.12;
            return [mid[0] + dir[0] * r, mid[1] + dir[1] * r];
        }
        let turn = s.cover_shape[1].to_radians();
        let along = dir[0] * turn.sin() + dir[1] * turn.cos();
        let across = dir[0] * turn.cos() - dir[1] * turn.sin();
        let k = s.cover_shape[0].max(1.0);
        let reach = (1.0 / ((along / (angle * k)).powi(2) + (across / angle).powi(2)).sqrt()).min(std::f32::consts::PI * 0.6);
        let r = (0.5 * (reach * 1.12).min(2.8)).tan();
        [dir[0] * r, dir[1] * r]
    })
}

/// There is no edge that way.
const FAR: f32 = 1e6;

/// The 48 directions in which the shader knows how far an outline reaches.
fn ways() -> impl Iterator<Item = [f32; 2]> {
    (0..48).map(|i| i as f32 * std::f32::consts::TAU / 48.0).map(|th| [th.cos(), th.sin()])
}

/// How far from `o` along `dir` the outline `g` is first crossed.
fn hit(g: &[[f32; 2]], o: [f32; 2], dir: [f32; 2]) -> f32 {
    let mut best = FAR;
    for i in 0..g.len() {
        let a = g[i];
        let b = g[(i + 1) % g.len()];
        let e = [b[0] - a[0], b[1] - a[1]];
        let den = dir[0] * e[1] - dir[1] * e[0];
        if den.abs() < 1e-9 {
            continue;
        }
        let w = [a[0] - o[0], a[1] - o[1]];
        let t = (w[0] * e[1] - w[1] * e[0]) / den;
        let u = (w[0] * dir[1] - w[1] * dir[0]) / den;
        if t > 0.0 && (0.0..=1.0).contains(&u) {
            best = best.min(t);
        }
    }
    best
}

/// Half extents of the image plane for a field of view along the longer side.
pub fn extents(p: Projection, fov: f32, aspect: f32) -> [f32; 2] {
    let half = fov.to_radians() * 0.5;
    let long = match p {
        Projection::Flat => half.min(1.5).tan(),
        _ => (half * 0.5).min(1.5).tan(),
    };
    if aspect >= 1.0 { [long, long / aspect] } else { [long * aspect, long] }
}

/// The drawing programs and what they share.
/// The programs that draw. Windows takes seconds to translate the big ones, so each is made
/// when it is first needed, or ahead of that by [`Gpu::warm`].
struct Pipes {
    /// Draws the finished picture. By whether blue comes first, as windows want it, and which
    /// of the slow extras it can do.
    main: [[OnceLock<wgpu::RenderPipeline>; KINDS]; 2],
    /// Those being made in the background, as bits.
    making: [std::sync::atomic::AtomicU32; 2],
    lay: OnceLock<wgpu::RenderPipeline>,
    shader: wgpu::ShaderModule,
    device: wgpu::Device,
    luma: wgpu::RenderPipeline,
    chroma: wgpu::RenderPipeline,
    small_layout: wgpu::BindGroupLayout,
    layout: wgpu::BindGroupLayout,
    wrap: wgpu::Sampler,
    clamp: wgpu::Sampler,
    /// Halves a picture.
    shrink: wgpu::RenderPipeline,
}

/// Extras of the picture that take long to translate, as bits.
const SMART: usize = 1;
const SOFT: usize = 2;
const PASSING: usize = 4;
const CLEAN: usize = 8;
const COMPARE: usize = 16;
const KINDS: usize = 32;

impl Pipes {
    /// One that is ready and can do at least these extras.
    fn ready(&self, bgra: bool, extras: usize) -> Option<&wgpu::RenderPipeline> {
        (0..KINDS).filter(|k| k & extras == extras).find_map(|k| self.main[bgra as usize][k].get())
    }

    fn main(&self, bgra: bool, extras: usize) -> &wgpu::RenderPipeline {
        self.main[bgra as usize][extras].get_or_init(|| {
            let f = if bgra { wgpu::TextureFormat::Bgra8Unorm } else { wgpu::TextureFormat::Rgba8Unorm };
            pipeline(&self.device, &self.layout, &self.shader, "fs", f, None, &[("SMART", (extras & SMART) as f64), ("SOFT", (extras & SOFT) as f64), ("PASSING", (extras & PASSING) as f64), ("CLEAN", (extras & CLEAN) as f64), ("COMPARE", (extras & COMPARE) as f64)])
        })
    }

    /// Lays photos over each other, for star trails.
    fn lay(&self) -> &wgpu::RenderPipeline {
        self.lay.get_or_init(|| {
            let max = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Max };
            pipeline(&self.device, &self.layout, &self.shader, "fs_trail", wgpu::TextureFormat::Rgba8UnormSrgb, Some(wgpu::BlendState { color: max, alpha: max }), &[])
        })
    }

    fn new(d: &wgpu::Device) -> Pipes {
        let shader = d.create_shader_module(wgpu::include_wgsl!("frame.wgsl"));
        let small = d.create_shader_module(wgpu::include_wgsl!("small.wgsl"));
        let tex = |binding, view_dimension| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension, multisampled: false },
            count: None,
        };
        let buf = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer { ty, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        let smp = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        };
        use wgpu::TextureViewDimension as Dim;
        let layout = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                buf(0, wgpu::BufferBindingType::Uniform),
                buf(1, wgpu::BufferBindingType::Storage { read_only: true }),
                tex(2, Dim::D2Array),
                tex(3, Dim::D2Array),
                smp(4),
                tex(5, Dim::D2),
                tex(6, Dim::D3),
                tex(7, Dim::D2),
                smp(8),
                tex(9, Dim::D2),
            ],
        });
        let small_layout = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &[tex(0, Dim::D2), smp(1)] });
        let pipe = |f: &str, format| pipeline(d, &small_layout, &small, f, format, None, &[]);
        let sampler = |u, aniso| {
            d.create_sampler(&wgpu::SamplerDescriptor {
                address_mode_u: u,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                anisotropy_clamp: aniso,
                ..Default::default()
            })
        };
        use wgpu::TextureFormat as F;
        Pipes {
            main: Default::default(),
            making: Default::default(),
            lay: Default::default(),
            device: d.clone(),
            shader,
            luma: pipe("luma", F::R8Unorm),
            chroma: pipe("chroma", F::Rg8Unorm),
            shrink: pipe("copy", F::Rgba8UnormSrgb),
            small_layout,
            layout,
            wrap: sampler(wgpu::AddressMode::Repeat, 8),
            clamp: sampler(wgpu::AddressMode::ClampToEdge, 1),
        }
    }
}

pub struct Renderer {
    pub gpu: Arc<Gpu>,
    pub photos: Pool,
    flows: Pool,
    /// Small photos for building trails when the main pool holds big ones.
    blocks: Pool,
    trail: wgpu::Texture,
    trail_key: u64,
    /// Shows a picture without its slow extras while those are still being made ready.
    pub eager: bool,
    /// The last picture went without them.
    pub plain: bool,
    /// Trails may be drawn smaller where speed matters more. Set before the first one.
    pub trail_size: (u32, u32),
    /// Which colour file, its colours, and whether it could be read.
    lut: (Option<String>, wgpu::Texture, bool),
    /// What is on it, the picture, and the parts of it that are not clear: left, top, width and height.
    overlay: (u64, wgpu::Texture, Vec<[u32; 4]>),
    /// The picture of a mount patch: which file, and its width over height (0: none).
    patch: (Option<std::path::PathBuf>, wgpu::Texture, f32),
    empty: wgpu::Texture,
}

/// Which slow extras a picture needs.
fn extras_of(s: &Shot) -> usize {
    let filled = s.cover > 0.0 || s.outline_ground().is_some();
    let fill = s.cover_shape[2];
    let mut e = 0;
    if filled && fill == crate::project::Fill::Smart as u32 as f32 {
        e |= SMART;
    }
    if filled && [0.0, 1.0, 3.0].contains(&fill) {
        e |= SOFT;
    }
    if s.passing > 0.0 {
        e |= PASSING;
    }
    if s.cleanup > 0.0 {
        e |= CLEAN;
    }
    if s.compare.mode() != 0 {
        e |= COMPARE;
    }
    e
}

impl Renderer {
    /// Waits until everything this picture needs can be drawn.
    pub fn prepare(&self, s: &Shot, bgra: bool) {
        let (p, e) = (self.gpu.pipes(), extras_of(s));
        if p.ready(bgra, e).is_none() {
            p.main(bgra, e);
        }
    }

    /// `size` and `room` describe the photo store: preview uses many small photos,
    /// export a few big ones.
    pub fn new(gpu: Arc<Gpu>, size: (u32, u32), room: u32) -> Renderer {
        use wgpu::TextureUsages as U;
        let target = |w, h, format| gpu.texture(w, h, format, U::TEXTURE_BINDING | U::RENDER_ATTACHMENT | U::COPY_DST);
        use wgpu::TextureFormat as F;
        Renderer {
            photos: Pool::new(&gpu, size, room, F::Rgba8UnormSrgb, true),
            flows: Pool::new(&gpu, (crate::flow::FLOW_W as u32, crate::flow::FLOW_H as u32), FLOWS, F::Rg16Float, false),
            blocks: Pool::new(&gpu, (1, 1), 1, F::Rgba8UnormSrgb, false),
            trail: target(1, 1, F::Rgba8UnormSrgb),
            trail_key: 0,
            trail_size: TRAIL_SIZE,
            eager: false,
            plain: false,
            lut: (None, lut_texture(&gpu, 2, &[0.0; 32]), false),
            overlay: (0, target(1, 1, F::Rgba8Unorm), vec![]),
            patch: (None, target(1, 1, F::Rgba8UnormSrgb), 0.0),
            empty: target(1, 1, F::Rgba8UnormSrgb),
            gpu,
        }
    }

    pub fn target(&self, w: u32, h: u32) -> wgpu::Texture {
        use wgpu::TextureUsages as U;
        self.gpu.texture(w, h, wgpu::TextureFormat::Rgba8Unorm, U::RENDER_ATTACHMENT | U::COPY_SRC | U::TEXTURE_BINDING)
    }

    /// Adds motion between two photos, in pixels of the flow grid.
    pub fn put_flow(&mut self, key: (usize, usize), f: &crate::flow::Flow) {
        let b: Vec<u8> = f.v.iter().flat_map(|v| [half(v[0]), half(v[1])]).flat_map(u16::to_le_bytes).collect();
        self.flows.put(&self.gpu, flow_key(key), &b, &[]);
    }
    pub fn has_flow(&self, key: (usize, usize)) -> bool {
        self.flows.has(flow_key(key))
    }
    pub fn clear_flows(&mut self) {
        self.flows.clear();
    }
    /// Motions that are about to be used are the last to be replaced.
    pub fn touch_flows(&mut self, keys: &[(usize, usize)]) {
        self.flows.touch(keys.iter().map(|k| flow_key(*k)));
    }

    /// Uses the star trail and the motions another one has worked out.
    pub fn share(&mut self, from: &Renderer) {
        (self.trail, self.trail_key, self.flows) = (from.trail.clone(), from.trail_key, from.flows.clone());
    }

    /// Lets go of the star trail and the parts kept of it. They belong to no other timelapse, and
    /// take half a gigabyte.
    pub fn forget_trail(&mut self) {
        if self.trail.width() > 1 {
            self.trail = self.empty.clone();
            self.trail_key = 0;
            self.blocks = Pool::new(&self.gpu, (1, 1), 1, wgpu::TextureFormat::Rgba8UnormSrgb, false);
        }
    }

    /// Uses this colour file from now on. One that can't be read leaves the colours as they are.
    pub fn set_lut(&mut self, path: Option<&str>) -> Result<()> {
        if self.lut.0.as_deref() == path {
            return Ok(());
        }
        let read = |p: &str| {
            let b = std::fs::read(p).with_context(|| format!("The colour file {p} could not be read."))?;
            // Names in it may have letters from before UTF-8. The numbers don't.
            crate::lut::parse(&String::from_utf8_lossy(&b))
        };
        let (t, r) = match path.map(read) {
            Some(Ok((n, v))) => (lut_texture(&self.gpu, n, &v), Ok(true)),
            Some(Err(e)) => (lut_texture(&self.gpu, 2, &[0.0; 32]), Err(e)),
            None => (lut_texture(&self.gpu, 2, &[0.0; 32]), Ok(false)),
        };
        self.lut = (path.map(str::to_string), t, matches!(r, Ok(true)));
        r.map(|_| ())
    }

    /// Width over height of the patch picture, loading it when it changed. 0 when there is none
    /// or it cannot be read.
    fn patch_aspect(&mut self, p: &shot::Patch) -> f32 {
        if self.patch.0 != p.picture {
            self.patch.0 = p.picture.clone();
            self.patch.2 = 0.0;
            if let Some((w, h, px)) = p.picture.as_deref().and_then(|f| crate::jpeg::picture(f).ok()) {
                self.patch.1 = self.gpu.texture(w, h, wgpu::TextureFormat::Rgba8UnormSrgb, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST);
                self.gpu.queue.write_texture(self.patch.1.as_image_copy(), &px, wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: None }, self.patch.1.size());
                self.patch.2 = w as f32 / h as f32;
            }
        }
        self.patch.2
    }

    /// Text and other drawings on top. `key` names them, so they are made only when they change.
    pub fn set_overlay<D: Into<Drawn>>(&mut self, key: u64, make: impl FnOnce() -> D) {
        if self.overlay.0 == key {
            return;
        }
        let d: Drawn = if key == 0 { (1, 1, vec![0; 4]).into() } else { make().into() };
        if self.overlay.1.width() != d.w || self.overlay.1.height() != d.h {
            self.overlay.1 = self.gpu.texture(d.w, d.h, wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST);
            self.overlay.2.clear();
        }
        let write = |at: [u32; 4], px: &[u8]| {
            let mut to = self.overlay.1.as_image_copy();
            to.origin = wgpu::Origin3d { x: at[0], y: at[1], z: 0 };
            let size = wgpu::Extent3d { width: at[2], height: at[3], depth_or_array_layers: 1 };
            self.gpu.queue.write_texture(to, px, wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(at[2] * 4), rows_per_image: None }, size);
        };
        let parts: Vec<[u32; 4]> = d.pieces.iter().map(|p| [p.x, p.y, p.w, p.h]).collect();
        // What was there before goes, unless the same place is drawn on anyway.
        for old in self.overlay.2.iter().filter(|o| !parts.contains(o)) {
            write(*old, &vec![0; (old[2] * old[3] * 4) as usize]);
        }
        for (at, p) in parts.iter().zip(&d.pieces) {
            write(*at, &p.px);
        }
        (self.overlay.0, self.overlay.2) = (key, parts);
    }

    /// Photos this trail still has to be drawn from.
    pub fn trail_needs(&self, t: &Trail) -> Vec<usize> {
        if self.trail_key == t.key {
            return vec![];
        }
        let done = |c: &[shot::TrailFrame]| c.len() >= t.block_len(c[0].index / BLOCK) && self.blocks.has(t.block_key(c));
        t.frames.chunk_by(|a, b| a.index / BLOCK == b.index / BLOCK).filter(|c| !done(c)).flatten().map(|f| f.index).collect()
    }

    /// Builds the star trail from photos that are already here. Without all of them, the
    /// last one stays.
    pub fn draw_trail_from_here(&mut self, t: &Trail) {
        if self.trail_needs(t).iter().all(|i| self.photos.has(*i as u64)) {
            // Stands in while the pool is lent out.
            let none = Pool::new(&self.gpu, (1, 1), 1, wgpu::TextureFormat::Rgba8UnormSrgb, false);
            let mut photos = std::mem::replace(&mut self.photos, none);
            self.draw_trail(t, &mut photos, &|_| vec![]);
            self.photos = photos;
        }
    }

    /// Builds the star trail picture. `get` loads photos that are not in `small` yet.
    pub fn draw_trail(&mut self, t: &Trail, small: &mut Pool, get: &(dyn Fn(&[usize]) -> Vec<(usize, Image)> + Sync)) {
        if t.frames.is_empty() || self.trail_key == t.key {
            return;
        }
        if self.trail.width() == 1 {
            self.trail = self.gpu.texture(self.trail_size.0, self.trail_size.1, wgpu::TextureFormat::Rgba8UnormSrgb, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT);
        }
        // The blocks of this trail and a few to come. More room only saves work going back.
        let room = if cfg!(target_os = "android") { (t.frames.len() / BLOCK + 3).min(40) as u32 } else { 40 };
        if self.blocks.room() < room {
            self.blocks = Pool::new(&self.gpu, self.trail_size, room, wgpu::TextureFormat::Rgba8UnormSrgb, false);
        }
        // Whole blocks are kept between pictures, so moving on by one photo is cheap.
        let mut loose: Vec<usize> = vec![];
        let mut whole: Vec<(u32, f32)> = vec![];
        for c in t.frames.chunk_by(|a, b| a.index / BLOCK == b.index / BLOCK) {
            if c.len() < t.block_len(c[0].index / BLOCK) {
                loose.extend(c.iter().map(|f| f.index));
                continue;
            }
            // A block holds its photos faded as seen from its newest one, so it is kept while the
            // trail moves on; laying it fades it further by its age. Fading by powers lets this add up exactly.
            let newest = c.last().unwrap().index;
            let key = t.block_key(c);
            if !self.blocks.has(key) {
                let ids: Vec<usize> = c.iter().map(|f| f.index).collect();
                small.load(&self.gpu, &ids, get);
                let l = self.blocks.claim(key, &whole.iter().map(|w| w.0).collect::<Vec<_>>());
                let v = self.blocks.layer_view(l);
                self.lay(&v, t, &ids, newest, small, true);
            }
            whole.push((self.blocks.layer(key).unwrap(), t.fade.powi((t.end - newest) as i32)));
        }
        let v = self.trail.create_view(&Default::default());
        let mut clear = true;
        for ids in loose.chunks((small.room() as usize / 2).max(1)) {
            small.load(&self.gpu, ids, get);
            self.lay(&v, t, ids, t.end, small, clear);
            clear = false;
        }
        if !whole.is_empty() {
            let l: Vec<GpuLayer> = whole.iter().map(|&(i, w)| GpuLayer { r: rows(&crate::rot::IDENT, [1.0, 0.0, 0.0]), gain: [1.0, 1.0, 1.0, w], info: [i, NONE, 0, 0] }).collect();
            self.lay_on(&v, &l, &self.blocks, None, t.span, clear);
        }
        self.trail_key = t.key;
    }

    /// Lays photos, each faded by its age as seen from photo `seen`, keeping only the lights that trail.
    fn lay(&self, to: &wgpu::TextureView, t: &Trail, ids: &[usize], seen: usize, from: &Pool, clear: bool) {
        let l: Vec<GpuLayer> = t
            .frames
            .iter()
            .filter(|f| ids.contains(&f.index))
            .filter_map(|f| {
                let w = t.fade.powi(seen.saturating_sub(f.index) as i32);
                Some(GpuLayer { r: rows(&f.turn, [1.0, 0.0, 0.0]), gain: [f.gain[0], f.gain[1], f.gain[2], w], info: [from.layer(f.index as u64)?, NONE, 0, 0] })
            })
            .collect();
        self.lay_on(to, &l, from, Some(t.filter), t.span, clear);
    }

    /// `filter`: which lights are kept (see [`Trail::filter`]); None keeps all, for trail pictures laid together.
    fn lay_on(&self, to: &wgpu::TextureView, l: &[GpuLayer], from: &Pool, filter: Option<[f32; 3]>, span: Span, clear: bool) {
        let mut p = Params::zeroed();
        p.size = [self.trail_size.0 as f32, self.trail_size.1 as f32, 1.0, 1.0];
        // The ring is measured on a trail picture of the usual size.
        let ring = self.trail_size.0 as f32 / TRAIL_SIZE.0 as f32;
        p.fx0 = filter.map_or([0.0; 4], |f| [f[0], f[1], f[2] * ring, 1.0]);
        p.mode[1] = l.len() as u32;
        p.span = span_of(span, [0.0; 2]);
        // The trail picture is the target here, so a blank stands in for it.
        let b = self.bind(&p, l, from, &self.empty);
        let mut e = self.gpu.device.create_command_encoder(&Default::default());
        {
            let load = if clear { wgpu::LoadOp::Clear(wgpu::Color::BLACK) } else { wgpu::LoadOp::Load };
            let mut r = pass(&mut e, to, load);
            r.set_pipeline(self.gpu.pipes().lay());
            r.set_bind_group(0, &b, &[]);
            r.draw(0..3, 0..l.len() as u32);
        }
        self.gpu.queue.submit([e.finish()]);
    }

    fn bind(&self, p: &Params, l: &[GpuLayer], photos: &Pool, trail: &wgpu::Texture) -> wgpu::BindGroup {
        use wgpu::util::DeviceExt;
        let d = &self.gpu.device;
        let pb = d.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::bytes_of(p), usage: wgpu::BufferUsages::UNIFORM });
        let blank = [GpuLayer::zeroed()];
        let lb = d.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::cast_slice(if l.is_empty() { &blank } else { l }),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let v = |t: &wgpu::Texture| t.create_view(&Default::default());
        let (tv, lv, ov, pv) = (v(trail), v(&self.lut.1), v(&self.overlay.1), v(&self.patch.1));
        let e = |binding, resource| wgpu::BindGroupEntry { binding, resource };
        use wgpu::BindingResource::{Sampler, TextureView};
        d.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.gpu.pipes().layout,
            entries: &[
                e(0, pb.as_entire_binding()),
                e(1, lb.as_entire_binding()),
                e(2, TextureView(photos.view())),
                e(3, TextureView(self.flows.view())),
                e(4, Sampler(&self.gpu.pipes().wrap)),
                e(5, TextureView(&tv)),
                e(6, TextureView(&lv)),
                e(7, TextureView(&ov)),
                e(8, Sampler(&self.gpu.pipes().clamp)),
                e(9, TextureView(&pv)),
            ],
        })
    }

    /// Draws the shot. Photos that are not in the store are skipped, and the rest fill in
    /// for them, so the preview never waits. Returns false when something was missing.
    pub fn draw(&mut self, s: &Shot, to: &wgpu::Texture) -> bool {
        let mut missing = false;
        let mut l = Vec::with_capacity(s.layers.len());
        let mut sum = [0.0f32; 4];
        for x in &s.layers {
            let Some(photo) = self.photos.layer(x.frame as u64) else {
                missing = true;
                continue;
            };
            let flow = x.warp.and_then(|w| {
                let f = self.flows.layer(flow_key((w.a, w.b)));
                missing |= f.is_none();
                f.map(|f| (f, w.k))
            });
            let kind = x.kind as usize;
            sum[kind] += x.weight;
            l.push(GpuLayer {
                r: rows(&x.turn, [x.weight, flow.map_or(0.0, |f| f.1), 0.0]),
                gain: [x.gain[0], x.gain[1], x.gain[2], 1.0],
                info: [photo, flow.map_or(NONE, |f| f.0), kind as u32, 0],
            });
        }
        for x in &mut l {
            x.r[0][3] /= sum[x.info[2] as usize].max(1e-6);
        }
        if sum[0] <= 0.0 {
            return false;
        }
        let (w, h) = (to.width(), to.height());
        let ext = extents(s.projection, s.fov, w as f32 / h as f32);
        let lut_size = self.lut.1.width() as f32;
        let p = Params {
            view: rows(&s.view, [0.0; 3]),
            level: rows(&s.level, [0.0; 3]),
            size: [w as f32, h as f32, ext[0], ext[1]],
            mode: [s.projection as u32, l.len() as u32, s.compare.mode(), 0],
            look0: [s.look.exposure, s.look.contrast, s.look.saturation, s.look.shadows],
            look1: [s.look.warmth, s.look.tint, if self.lut.2 { s.look.lut_amount } else { 0.0 }, lut_size],
            fx0: [s.cover.to_radians(), (s.trail.is_some() && self.trail_key != 0) as u32 as f32, s.cleanup, s.passing],
            fx1: { let mut v = s.compare.values(); v[3] = s.cover_shape[0]; v },
            fx2: [s.cover_shape[1].to_radians(), s.cover_shape[2], s.cover_shape[3].to_radians(), s.cover_shape[4].to_radians()],
            fx3: s.trail.as_ref().map_or([1.0, 1.0, s.horizon, 0.0], |t| [t.sky as u32 as f32, t.strength, s.horizon, 0.0]),
            fx4: [s.patch.colour[0], s.patch.colour[1], s.patch.colour[2], self.patch_aspect(&s.patch)],
            fx5: [0.0; 4],
            span: span_of(s.span, s.slide),
            rim: [[0.0; 4]; 12],
            edge: [[0.0; 4]; 12],
        };
        let mut p = p;
        if let Some((g, mid, side)) = s.outline_ground() {
            for (i, d) in ways().enumerate() {
                p.rim[i / 4][i % 4] = hit(&g, mid, d);
            }
            p.fx5 = [g.len() as f32, mid[0], mid[1], 0.0];
            // The settings' shape is set aside: round, as wide as fits, not tipped.
            p.fx0[0] = 2.0 * side.atan();
            p.fx1[3] = 1.0;
            p.fx2[2] = 0.0;
            p.fx2[3] = 0.0;
        }
        for (i, e) in edge_spots(s, p.fx0[0]).iter().enumerate() {
            p.edge[i / 2][(i % 2) * 2] = e[0];
            p.edge[i / 2][(i % 2) * 2 + 1] = e[1];
        }
        let b = self.bind(&p, &l, &self.photos, &self.trail);
        let v = to.create_view(&Default::default());
        let mut e = self.gpu.device.create_command_encoder(&Default::default());
        {
            let mut r = pass(&mut e, &v, wgpu::LoadOp::Clear(wgpu::Color::BLACK));
            let all = self.gpu.pipes();
            let extras = extras_of(s);
            let bgra = to.format() == wgpu::TextureFormat::Bgra8Unorm;
            let found = all.ready(bgra, extras);
            self.plain = found.is_none() && self.eager;
            r.set_pipeline(match found {
                Some(p) => p,
                None if self.eager => {
                    self.gpu.make(bgra, extras);
                    all.ready(bgra, 0).unwrap_or_else(|| all.main(bgra, 0))
                }
                None => all.main(bgra, extras),
            });
            r.set_bind_group(0, &b, &[]);
            r.draw(0..3, 0..1);
        }
        self.gpu.queue.submit([e.finish()]);
        !missing
    }

    /// Splits a finished picture into the two planes of NV12.
    pub fn split(&self, e: &mut wgpu::CommandEncoder, from: &wgpu::Texture, y: &wgpu::Texture, uv: &wgpu::Texture) {
        let b = small_bind(&self.gpu, &self.gpu.pipes().small_layout, &from.create_view(&Default::default()), &self.gpu.pipes().clamp);
        for (t, p) in [(y, &self.gpu.pipes().luma), (uv, &self.gpu.pipes().chroma)] {
            let v = t.create_view(&Default::default());
            let mut r = pass(e, &v, wgpu::LoadOp::Clear(wgpu::Color::BLACK));
            r.set_pipeline(p);
            r.set_bind_group(0, &b, &[]);
            r.draw(0..3, 0..1);
        }
    }

    pub fn read_rgb(&self, t: &wgpu::Texture) -> Result<Rgb> {
        let b = self.gpu.read(t, 4)?;
        Ok(Rgb { w: t.width() as usize, h: t.height() as usize, px: b.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect() })
    }
}

fn flow_key(k: (usize, usize)) -> u64 {
    (k.0 as u64) << 32 | k.1 as u64
}

fn pass<'a>(e: &'a mut wgpu::CommandEncoder, v: &'a wgpu::TextureView, load: wgpu::LoadOp<wgpu::Color>) -> wgpu::RenderPass<'a> {
    e.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: None,
        color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: v, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load, store: wgpu::StoreOp::Store } })],
        ..Default::default()
    })
}

fn small_bind(g: &Gpu, l: &wgpu::BindGroupLayout, v: &wgpu::TextureView, s: &wgpu::Sampler) -> wgpu::BindGroup {
    g.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: l,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(v) },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(s) },
        ],
    })
}

fn pipeline(d: &wgpu::Device, l: &wgpu::BindGroupLayout, m: &wgpu::ShaderModule, f: &str, format: wgpu::TextureFormat, blend: Option<wgpu::BlendState>, constants: &[(&str, f64)]) -> wgpu::RenderPipeline {
    let layout = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[Some(l)], immediate_size: 0 });
    d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(f),
        layout: Some(&layout),
        vertex: wgpu::VertexState { module: m, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: m,
            entry_point: Some(f),
            compilation_options: wgpu::PipelineCompilationOptions { constants, ..Default::default() },
            targets: &[Some(wgpu::ColorTargetState { format, blend, write_mask: wgpu::ColorWrites::ALL })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn lut_texture(g: &Gpu, n: u32, rgba: &[f32]) -> wgpu::Texture {
    use wgpu::util::DeviceExt;
    let b: Vec<u8> = rgba.iter().flat_map(|v| half(*v).to_le_bytes()).collect();
    g.device.create_texture_with_data(
        &g.queue,
        &wgpu::TextureDescriptor {
            label: Some("lut"),
            size: wgpu::Extent3d { width: n, height: n, depth_or_array_layers: n },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        &b,
    )
}

/// Half-precision bits. Good for the values used here; tiny ones become zero.
pub(crate) fn half(v: f32) -> u16 {
    let b = v.to_bits();
    let s = (b >> 16 & 0x8000) as u16;
    let e = (b >> 23 & 0xFF) as i32 - 112;
    if e <= 0 {
        return s;
    }
    if e >= 31 {
        return s | 0x7BFF;
    }
    let r = ((e as u32) << 10 | (b >> 13 & 0x3FF)) + (b >> 12 & 1);
    s | r.min(0x7BFF) as u16
}

/// What a direction in the level world looks like in a photo, on the CPU, for tests.
pub fn photo_pixel(turn: &M3, d: V3, w: usize, h: usize) -> (f32, f32) {
    crate::rot::pixel_of(apply(turn, d), w, h)
}

#[cfg(test)]
mod tests;
