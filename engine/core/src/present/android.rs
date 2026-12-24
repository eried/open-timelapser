//! Draws straight into the surface that Flutter shows as a texture.

use crate::render::Gpu;
use crate::viewer::Output;
use anyhow::{Context, Result};
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::{Arc, Mutex, MutexGuard};

#[link(name = "android")]
extern "C" {
    fn ANativeWindow_release(w: *mut c_void);
}

struct Slot {
    /// Ours until it is replaced.
    window: *mut c_void,
    surface: Option<wgpu::Surface<'static>>,
    /// The size the surface was set up for.
    ready: (u32, u32),
}
unsafe impl Send for Slot {}

static SLOT: Mutex<Slot> = Mutex::new(Slot { window: std::ptr::null_mut(), surface: None, ready: (0, 0) });

fn slot() -> MutexGuard<'static, Slot> {
    SLOT.lock().unwrap_or_else(|e| e.into_inner())
}

/// The surface came, changed or (null) went away. Once this returns, nothing draws into the
/// old one any more.
///
/// # Safety
/// `window` must be null or an `ANativeWindow` that the caller hands over.
pub unsafe fn set_window(window: *mut c_void) {
    let mut s = slot();
    s.surface = None;
    s.ready = (0, 0);
    if !s.window.is_null() {
        ANativeWindow_release(s.window);
    }
    s.window = window;
}

pub struct Screen {
    gpu: Option<Arc<Gpu>>,
    size: (u32, u32),
}

impl Screen {
    pub fn new(gpu: Arc<Gpu>) -> Screen {
        Screen { gpu: Some(gpu), size: (0, 0) }
    }

    fn prepare(&self, gpu: &Gpu, s: &mut Slot) -> Result<()> {
        if s.surface.is_none() {
            let w = wgpu::rwh::AndroidNdkWindowHandle::new(NonNull::new(s.window).context("no window")?);
            let target = wgpu::SurfaceTargetUnsafe::RawHandle { raw_display_handle: Some(wgpu::rwh::AndroidDisplayHandle::new().into()), raw_window_handle: w.into() };
            s.surface = Some(unsafe { gpu.instance.create_surface_unsafe(target) }?);
            s.ready = (0, 0);
        }
        if s.ready != self.size {
            let f = s.surface.as_ref().unwrap();
            let caps = f.get_capabilities(&gpu.adapter);
            let mut c = f.get_default_config(&gpu.adapter, self.size.0, self.size.1).context("this phone can't show the preview")?;
            // Finished colours are written as they are, so nothing may convert them on the way.
            c.format = [wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureFormat::Bgra8Unorm].into_iter().find(|f| caps.formats.contains(f)).context("this phone can't show the preview")?;
            c.present_mode = if caps.present_modes.contains(&wgpu::PresentMode::Mailbox) { wgpu::PresentMode::Mailbox } else { wgpu::PresentMode::Fifo };
            f.configure(&gpu.device, &c);
            s.ready = self.size;
        }
        Ok(())
    }
}

impl Output for Screen {
    fn on(&mut self, gpu: Option<&Arc<Gpu>>) {
        // The old card's surface goes first, as only one may draw into the window.
        slot().surface = None;
        self.gpu = gpu.cloned();
    }

    fn resize(&mut self, w: u32, h: u32) -> Result<()> {
        self.size = (w, h);
        Ok(())
    }

    fn show(&mut self, draw: &mut dyn FnMut(&wgpu::Texture)) -> Result<()> {
        let mut s = slot();
        // Out of sight, there is nothing to draw on.
        let Some(gpu) = self.gpu.as_ref().filter(|_| !s.window.is_null() && self.size.0 > 0) else { return Ok(()) };
        for _ in 0..2 {
            self.prepare(gpu, &mut s)?;
            use wgpu::CurrentSurfaceTexture as T;
            match s.surface.as_ref().unwrap().get_current_texture() {
                T::Success(t) | T::Suboptimal(t) => {
                    draw(&t.texture);
                    gpu.queue.present(t);
                    // One picture at a time, so turning the view never lags behind the finger.
                    gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
                    return Ok(());
                }
                T::Timeout | T::Occluded => return Ok(()),
                T::Outdated => s.ready = (0, 0),
                _ => s.surface = None,
            }
        }
        Ok(())
    }
}
