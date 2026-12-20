//! Hands finished pictures to the window without copying them through main memory.

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::Screen;
