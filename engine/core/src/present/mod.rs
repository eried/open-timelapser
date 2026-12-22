//! Hands finished pictures to the window without copying them through main memory.

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::Screen;
#[cfg(target_os = "android")]
mod android;
#[cfg(target_os = "android")]
pub use android::{set_window, Screen};
