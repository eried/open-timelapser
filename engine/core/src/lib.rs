//! OpenTimelapser engine.
pub mod ai;
pub mod align;
pub mod analyze;
pub mod audio;
pub mod awake;
pub mod catalog;
pub mod colour;
pub mod encode;
pub mod export;
pub mod flow;
pub mod ingest;
pub mod jpeg;
pub mod lut;
pub mod mp4tags;
mod opus;
pub mod osv;
#[cfg(target_os = "linux")]
pub mod ffmpeg;
#[cfg(target_os = "macos")]
pub mod mac;
#[cfg(target_os = "android")]
pub mod ndk;
pub mod overlay;
pub mod pad;
pub mod present;
pub mod project;
pub mod remote;
pub mod render;
pub mod rot;
pub mod sky;
mod speaker;
pub mod studio;
pub mod stitch;
pub mod synth;
pub mod timeline;
pub mod tools;
pub mod video_in;
pub mod viewer;

/// Tests that time the preview never run beside tests that keep every core busy.
#[cfg(test)]
pub(crate) mod test_lock {
    use std::sync::{RwLock, RwLockReadGuard, RwLockWriteGuard};
    static L: RwLock<()> = RwLock::new(());
    /// Many heavy tests may run together.
    pub fn heavy() -> RwLockReadGuard<'static, ()> {
        L.read().unwrap_or_else(|e| e.into_inner())
    }
    /// A timing test runs alone among the heavy ones.
    pub fn timing() -> RwLockWriteGuard<'static, ()> {
        L.write().unwrap_or_else(|e| e.into_inner())
    }
}
