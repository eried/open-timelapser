//! Direct3D 11 textures that both our Direct3D 12 renderer and Flutter can open.
//! Flutter only takes blue-first pictures this way.

use crate::render::Gpu;
use anyhow::{Context, Result};
use std::sync::Arc;
use windows::core::Interface;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Direct3D12::ID3D12Resource;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{IDXGIAdapter, IDXGIResource};

/// Three pictures taking turns, so the window never reads the one being drawn.
pub struct Screen {
    gpu: Arc<Gpu>,
    _device: ID3D11Device,
    ring: Vec<(wgpu::Texture, usize)>,
    next: usize,
}

// Only used behind the preview thread; the handles are plain numbers.
unsafe impl Send for Screen {}

impl Screen {
    pub fn new(gpu: Arc<Gpu>, w: u32, h: u32) -> Result<Screen> {
        unsafe {
            let hal = gpu.device.as_hal::<wgpu::hal::api::Dx12>().context("the preview needs Direct3D 12")?;
            let d12 = hal.raw_device().clone();
            let factory: windows::Win32::Graphics::Dxgi::IDXGIFactory4 = windows::Win32::Graphics::Dxgi::CreateDXGIFactory1()?;
            let adapter: IDXGIAdapter = factory.EnumAdapterByLuid(d12.GetAdapterLuid())?;
            let mut d11 = None;
            D3D11CreateDevice(&adapter, D3D_DRIVER_TYPE_UNKNOWN, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut d11), None, None)?;
            let d11 = d11.context("no Direct3D 11")?;
            drop(hal);
            let ring = (0..3).map(|_| picture(&gpu, &d11, &d12, w, h)).collect::<Result<_>>()?;
            Ok(Screen { gpu, _device: d11, ring, next: 0 })
        }
    }

    /// Draws with `f` into the next picture, waits until it is done and returns its handle.
    pub fn show(&mut self, f: impl FnOnce(&wgpu::Texture)) -> Result<usize> {
        let (t, handle) = &self.ring[self.next];
        f(t);
        self.gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
        self.next = (self.next + 1) % self.ring.len();
        Ok(*handle)
    }
}

unsafe fn picture(gpu: &Gpu, d11: &ID3D11Device, d12: &windows::Win32::Graphics::Direct3D12::ID3D12Device, w: u32, h: u32) -> Result<(wgpu::Texture, usize)> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
        CPUAccessFlags: 0,
        MiscFlags: D3D11_RESOURCE_MISC_SHARED.0 as u32,
    };
    let mut t = None;
    d11.CreateTexture2D(&desc, None, Some(&mut t))?;
    let t = t.context("no texture")?;
    let handle = t.cast::<IDXGIResource>()?.GetSharedHandle()?;
    let mut r: Option<ID3D12Resource> = None;
    d12.OpenSharedHandle(handle, &mut r)?;
    let size = wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 };
    let (format, dimension) = (wgpu::TextureFormat::Bgra8Unorm, wgpu::TextureDimension::D2);
    // The D3D11 texture lives as long as its D3D12 twin does.
    let keep: wgpu::hal::DropCallback = Box::new(move || drop(t));
    let hal = wgpu::hal::dx12::Device::texture_from_raw(r.context("no shared texture")?, format, dimension, size, 1, 1, Some(keep));
    let tex = gpu.device.create_texture_from_hal::<wgpu::hal::api::Dx12>(
        hal,
        &wgpu::TextureDescriptor {
            label: Some("screen"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        },
        wgpu::TextureUses::UNINITIALIZED,
        false,
    );
    Ok((tex, handle.0 as usize))
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::HANDLE;

    /// Opens the handle on an unrelated device, the way Flutter does, and reads one pixel.
    unsafe fn outside(gpu: &Gpu, handle: usize) -> [u8; 4] {
        let hal = gpu.device.as_hal::<wgpu::hal::api::Dx12>().unwrap();
        let factory: windows::Win32::Graphics::Dxgi::IDXGIFactory4 = windows::Win32::Graphics::Dxgi::CreateDXGIFactory1().unwrap();
        let adapter: IDXGIAdapter = factory.EnumAdapterByLuid(hal.raw_device().GetAdapterLuid()).unwrap();
        let (mut d, mut c) = (None, None);
        D3D11CreateDevice(&adapter, D3D_DRIVER_TYPE_UNKNOWN, HMODULE::default(), Default::default(), None, D3D11_SDK_VERSION, Some(&mut d), None, Some(&mut c)).unwrap();
        let (d, c) = (d.unwrap(), c.unwrap());
        let mut t: Option<ID3D11Texture2D> = None;
        d.OpenSharedResource(HANDLE(handle as *mut _), &mut t).unwrap();
        let t = t.unwrap();
        let mut desc = Default::default();
        t.GetDesc(&mut desc);
        desc.Usage = D3D11_USAGE_STAGING;
        desc.BindFlags = 0;
        desc.MiscFlags = 0;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        let mut s = None;
        d.CreateTexture2D(&desc, None, Some(&mut s)).unwrap();
        let s = s.unwrap();
        c.CopyResource(&s, &t);
        let mut m = Default::default();
        c.Map(&s, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
        *(m.pData as *const [u8; 4])
    }

    #[test]
    fn pictures_reach_another_device_without_a_copy() {
        let gpu = Gpu::new().unwrap();
        let mut s = Screen::new(gpu.clone(), 640, 360).unwrap();
        for i in 0..7u32 {
            let c = wgpu::Color { r: i as f64 / 10.0, g: 0.5, b: 1.0, a: 1.0 };
            let h = s
                .show(|t| {
                    let v = t.create_view(&Default::default());
                    let mut e = gpu.device.create_command_encoder(&Default::default());
                    drop(e.begin_render_pass(&wgpu::RenderPassDescriptor {
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &v,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations { load: wgpu::LoadOp::Clear(c), store: wgpu::StoreOp::Store },
                        })],
                        ..Default::default()
                    }));
                    gpu.queue.submit([e.finish()]);
                })
                .unwrap();
            let p = unsafe { outside(&gpu, h) };
            assert!((p[2] as i32 - (i as f32 * 25.5) as i32).abs() <= 1 && p[0] == 255, "picture {i}: {p:?}");
        }
    }
}
