//! A fixed number of equally sized pictures on the GPU, reused oldest first.

use super::{pass, small_bind, Gpu};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};

/// How to keep whole photos: how large, and how many. Pictures are made of `need` of them, and
/// some more are kept, up to `most`, so going back a photo is quick. They are made smaller when
/// one side is longer than the card takes (`longest`) or those needed don't fit into `bytes`.
pub fn fitting(longest: u32, photo: (u32, u32), need: u32, most: u32, bytes: u64) -> ((u32, u32), u32) {
    // Four bytes for each pixel, and a third more for the smaller copies.
    let one = |s: (u32, u32)| s.0 as u64 * s.1 as u64 * 16 / 3;
    let need = need.max(1);
    let k = (longest as f64 / photo.0.max(photo.1) as f64).min((bytes as f64 / (need as u64 * one(photo)).max(1) as f64).sqrt());
    let side = |v: u32| ((v as f64 * k) as u32).max(1);
    let size = if k < 1.0 { (side(photo.0), side(photo.1)) } else { photo };
    (size, ((bytes / one(size).max(1)) as u32).clamp(need, most.max(need)))
}

/// One picture as RGBA bytes.
pub struct Image {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u8>,
}

/// A picture already in memory the GPU can read, so handing it over takes no time.
/// Made on a background thread.
pub struct Upload {
    pub w: u32,
    pub h: u32,
    buf: wgpu::Buffer,
    row: u32,
    home: Weak<Uploads>,
}

/// Buffers that go round between the decoders and the GPU. Making a new 70 MB buffer for
/// every photo would hold up everything else.
#[derive(Default)]
pub struct Uploads(Mutex<Vec<wgpu::Buffer>>);

impl Uploads {
    pub fn fill(self: &Arc<Self>, g: &Gpu, i: &Image) -> anyhow::Result<Upload> {
        let row = (i.w * 4).next_multiple_of(256);
        let size = (row * i.h) as u64;
        let old = {
            let mut v = self.0.lock().unwrap();
            v.iter().position(|b| b.size() == size).map(|k| v.swap_remove(k))
        };
        let buf = old.unwrap_or_else(|| {
            g.device.create_buffer(&wgpu::BufferDescriptor { label: None, size, usage: wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::MAP_WRITE, mapped_at_creation: true })
        });
        {
            let mut m = match buf.get_mapped_range_mut(..) {
                Ok(m) => m,
                Err(e) => anyhow::bail!(g.trouble().unwrap_or(e.to_string())),
            };
            for (y, line) in i.px.chunks_exact(i.w as usize * 4).enumerate() {
                let at = y * row as usize;
                m.slice(at..at + line.len()).copy_from_slice(line);
            }
        }
        buf.unmap();
        Ok(Upload { w: i.w, h: i.h, buf, row, home: Arc::downgrade(self) })
    }
}

impl Drop for Upload {
    /// Goes back into the round as soon as the GPU is done reading, if there is still one.
    fn drop(&mut self) {
        if self.home.strong_count() == 0 {
            return;
        }
        let (b, home) = (self.buf.clone(), self.home.clone());
        self.buf.map_async(wgpu::MapMode::Write, .., move |r| {
            if let (Ok(()), Some(home)) = (r, home.upgrade()) {
                home.0.lock().unwrap().push(b);
            }
        });
    }
}

/// Copies share the pictures, and count on their own which are here.
#[derive(Clone)]
pub struct Pool {
    tex: wgpu::Texture,
    view: wgpu::TextureView,
    /// Key to layer and last use.
    map: HashMap<u64, (u32, u64)>,
    clock: u64,
}

impl Pool {
    pub fn new(g: &Gpu, size: (u32, u32), room: u32, format: wgpu::TextureFormat, mipped: bool) -> Pool {
        let d = &g.device;
        let levels = if mipped { size.1.ilog2().saturating_sub(5).clamp(1, 7) } else { 1 };
        let tex = d.create_texture(&wgpu::TextureDescriptor {
            label: Some("photos"),
            size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: room.max(1) },
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default() });
        Pool { tex, view, map: HashMap::new(), clock: 0 }
    }

    pub fn size(&self) -> (u32, u32) {
        (self.tex.width(), self.tex.height())
    }
    pub fn room(&self) -> u32 {
        self.tex.depth_or_array_layers()
    }
    pub fn view(&self) -> &wgpu::TextureView {
        &self.view
    }
    pub fn has(&self, key: u64) -> bool {
        self.map.contains_key(&key)
    }
    pub fn clear(&mut self) {
        self.map.clear();
    }
    pub fn layer(&self, key: u64) -> Option<u32> {
        self.map.get(&key).map(|v| v.0)
    }
    /// Marks pictures as just used, so they are replaced last.
    pub fn touch(&mut self, keys: impl IntoIterator<Item = u64>) {
        self.clock += 1;
        for k in keys {
            if let Some(v) = self.map.get_mut(&k) {
                v.1 = self.clock;
            }
        }
    }

    /// Finds a place for a picture: a free one, or the one unused for longest that is
    /// not in `keep`.
    pub fn claim(&mut self, key: u64, keep: &[u32]) -> u32 {
        self.clock += 1;
        let l = match self.map.get(&key) {
            Some(v) => v.0,
            None if (self.map.len() as u32) < self.room() => {
                let used: std::collections::HashSet<u32> = self.map.values().map(|v| v.0).collect();
                (0..self.room()).find(|l| !used.contains(l)).unwrap()
            }
            None => {
                let pick = |strict: bool| self.map.iter().filter(|(_, v)| !strict || !keep.contains(&v.0)).min_by_key(|(_, v)| v.1).map(|(k, _)| *k);
                let old = pick(true).or_else(|| pick(false)).unwrap();
                self.map.remove(&old).unwrap().0
            }
        };
        self.map.insert(key, (l, self.clock));
        l
    }

    pub fn layer_view(&self, l: u32) -> wgpu::TextureView {
        self.level(l, 0)
    }
    fn level(&self, l: u32, mip: u32) -> wgpu::TextureView {
        self.tex.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2),
            base_array_layer: l,
            array_layer_count: Some(1),
            base_mip_level: mip,
            mip_level_count: Some(1),
            ..Default::default()
        })
    }

    /// Uploads a picture. All pool formats used here have four bytes per pixel.
    pub fn put(&mut self, g: &Gpu, key: u64, bytes: &[u8], keep: &[u32]) -> u32 {
        let l = self.claim(key, keep);
        let (w, h) = self.size();
        assert_eq!(bytes.len(), (w * h * 4) as usize, "picture does not fit the store");
        let mut at = self.tex.as_image_copy();
        at.origin.z = l;
        g.queue.write_texture(
            at,
            bytes,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: None },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        let mut e = g.device.create_command_encoder(&Default::default());
        self.shrink(g, &mut e, l);
        g.queue.submit([e.finish()]);
        l
    }

    pub fn put_upload(&mut self, g: &Gpu, key: u64, u: &Upload, keep: &[u32]) -> u32 {
        assert_eq!((u.w, u.h), self.size(), "picture does not fit the store");
        let l = self.claim(key, keep);
        let mut at = self.tex.as_image_copy();
        at.origin.z = l;
        let mut e = g.device.create_command_encoder(&Default::default());
        e.copy_buffer_to_texture(
            wgpu::TexelCopyBufferInfo { buffer: &u.buf, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(u.row), rows_per_image: None } },
            at,
            wgpu::Extent3d { width: u.w, height: u.h, depth_or_array_layers: 1 },
        );
        self.shrink(g, &mut e, l);
        g.queue.submit([e.finish()]);
        l
    }

    /// Fills the smaller copies used when a picture is shown small.
    fn shrink(&self, g: &Gpu, e: &mut wgpu::CommandEncoder, l: u32) {
        let p = g.pipes();
        for m in 1..self.tex.mip_level_count() {
            let b = small_bind(g, &p.small_layout, &self.level(l, m - 1), &p.clamp);
            let to = self.level(l, m);
            let mut r = pass(e, &to, wgpu::LoadOp::Clear(wgpu::Color::BLACK));
            r.set_pipeline(&p.shrink);
            r.set_bind_group(0, &b, &[]);
            r.draw(0..3, 0..1);
        }
    }

    /// Makes sure photos are here, loading the missing ones.
    pub fn load(&mut self, g: &Gpu, ids: &[usize], get: &(dyn Fn(&[usize]) -> Vec<(usize, Image)> + Sync)) {
        self.touch(ids.iter().map(|i| *i as u64));
        let missing: Vec<usize> = ids.iter().copied().filter(|i| !self.has(*i as u64)).collect();
        if missing.is_empty() {
            return;
        }
        for (i, img) in get(&missing) {
            if (img.w, img.h) == self.size() {
                let keep: Vec<u32> = ids.iter().filter_map(|i| self.layer(*i as u64)).collect();
                self.put(g, i as u64, &img.px, &keep);
            }
        }
    }
}
