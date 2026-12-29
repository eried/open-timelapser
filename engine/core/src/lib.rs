//! OpenTimelapser engine.
pub mod ai;
pub mod align;
pub mod analyze;
pub mod audio;
pub mod aurora;
pub mod awake;
pub mod catalog;
pub mod colour;
pub mod encode;
pub mod export;
pub mod flow;
pub mod ingest;
pub mod jpeg;
pub mod log;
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
pub mod yuv;

#[cfg(test)]
mod older_edits;

/// For tests of what this computer may not have. Where OTL_NEEDS names it, as in `ffmpeg,rife`,
/// it has to be there.
#[cfg(test)]
pub(crate) fn missing(what: &str) {
    let needs = std::env::var("OTL_NEEDS").unwrap_or_default();
    assert!(!needs.split(',').any(|n| n == what), "there is no {what} here, and OTL_NEEDS asks for it");
    eprintln!("nothing was tested: there is no {what} here");
}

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
