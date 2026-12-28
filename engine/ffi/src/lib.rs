//! The C interface used by the app. Strings are UTF-8 and end in zero. Strings from here
//! go back through `otl_free`.

use otl_core::render::Gpu;
use otl_core::studio::{Emit, Studio};
use otl_core::viewer::{Memory, Output};
use std::ffi::{c_char, c_void, CStr, CString};
use std::sync::{Arc, Mutex, RwLock};

static STUDIO: RwLock<Option<Studio>> = RwLock::new(None);

/// Where news go. Nowhere before the start and after the end, however late they are.
static EVENT: RwLock<Option<extern "C" fn(*mut c_char)>> = RwLock::new(None);

fn tell(news: String) {
    // Held during the call, so the end waits for it.
    if let Some(f) = *EVENT.read().unwrap_or_else(|e| e.into_inner()) {
        f(give(news));
    }
}
fn listen(f: Option<extern "C" fn(*mut c_char)>) {
    *EVENT.write().unwrap_or_else(|e| e.into_inner()) = f;
}

/// Told about every new picture: a shared texture handle, or pixels when `handle` is 0.
type OnPicture = extern "C" fn(user: *mut c_void, handle: usize, w: u32, h: u32, pixels: *const u8);

#[derive(Clone, Copy)]
struct Screen {
    call: OnPicture,
    user: usize,
    /// Which graphics card the window uses. 0 when unknown.
    card: i64,
}
static SCREEN: Mutex<Option<Screen>> = Mutex::new(None);

#[repr(C)]
#[derive(Default)]
pub struct OtlStatus {
    pub t: f64,
    pub duration: f64,
    pub photo: f32,
    pub rate: f32,
    pub yaw: f32,
    pub pitch: f32,
    pub roll: f32,
    pub fov: f32,
    /// 1 playing, 2 recording, 4 looking around, 8 sharp, 16 waiting for the song.
    pub flags: u32,
    pub drawn: u32,
}

unsafe fn text(p: *const c_char) -> String {
    if p.is_null() { String::new() } else { CStr::from_ptr(p).to_string_lossy().into_owned() }
}
fn give(s: String) -> *mut c_char {
    CString::new(s.replace('\0', " ")).unwrap().into_raw()
}

/// Set by the window before `otl_start`. A null `call` takes it away again.
///
/// # Safety
/// `user` must stay valid until the screen is taken away.
#[no_mangle]
pub unsafe extern "C" fn otl_screen(call: Option<OnPicture>, user: *mut c_void, card: i64) {
    *SCREEN.lock().unwrap() = call.map(|call| Screen { call, user: user as usize, card });
}

fn show(handle: usize, w: u32, h: u32, px: *const u8) {
    // Held during the call, so the window can't go away in the middle of it.
    if let Some(s) = *SCREEN.lock().unwrap() {
        (s.call)(s.user as *mut c_void, handle, w, h, px);
    }
}

/// Starts the engine. Returns null, or a message when it could not start.
///
/// # Safety
/// `root` must be a valid string and `event` must stay callable from any thread until `otl_stop`
/// has returned.
#[no_mangle]
pub unsafe extern "C" fn otl_start(root: *const c_char, photo_w: u32, room: u32, event: extern "C" fn(*mut c_char)) -> *mut c_char {
    let root = text(root);
    otl_core::log::begin(root.as_ref());
    listen(Some(event));
    let card = SCREEN.lock().unwrap().map_or(0, |s| s.card);
    let r = std::panic::catch_unwind(|| -> Result<Studio, String> {
        let best = Gpu::new().map_err(|e| format!("{e:#}"))?;
        // The window may sit on another card than the fastest one. Textures can only be
        // shared on the same card, so the preview goes where the window is.
        let near = if card == 0 || best.card() == card { best.clone() } else { Gpu::on(Some(card)).map_err(|e| format!("{e:#}"))? };
        // Windows and phones take the finished picture in different orders.
        near.warm(cfg!(windows) && card != 0);
        otl_core::log::note(&format!("Started on {} ({:?}), {} {}", near.name, near.backend, std::env::consts::OS, std::env::consts::ARCH));
        let emit: Emit = Arc::new(|v| {
            otl_core::log::event(&v);
            tell(v.to_string());
        });
        Ok(Studio::new(root.into(), near.clone(), best, output(near, card != 0), (photo_w, photo_w / 2), room, emit))
    });
    let why = match r {
        Ok(Ok(s)) => {
            *STUDIO.write().unwrap_or_else(|e| e.into_inner()) = Some(s);
            return std::ptr::null_mut();
        }
        Ok(Err(e)) => e,
        Err(_) => "The engine stopped while starting.".into(),
    };
    listen(None);
    otl_core::log::note(&format!("Could not start: {why}"));
    give(why)
}

fn output(gpu: Arc<Gpu>, shared: bool) -> Box<dyn Output> {
    #[cfg(windows)]
    if shared {
        return Box::new(otl_core::viewer::Shared::new(gpu, |h, w, hh| show(h, w, hh, std::ptr::null())));
    }
    #[cfg(target_os = "android")]
    if !shared {
        return Box::new(otl_core::present::Screen::new(gpu));
    }
    let _ = shared;
    Box::new(Memory::new(gpu, |w, h, px| show(0, w, h, px.as_ptr())))
}

/// The surface the preview is drawn on, or null when it goes away.
///
/// # Safety
/// Called by Java, which keeps `surface` valid during the call.
#[cfg(target_os = "android")]
#[no_mangle]
pub unsafe extern "C" fn Java_org_opentimelapser_opentimelapser_Native_surface(env: *mut c_void, _class: *mut c_void, surface: *mut c_void) {
    #[link(name = "android")]
    extern "C" {
        fn ANativeWindow_fromSurface(env: *mut c_void, surface: *mut c_void) -> *mut c_void;
    }
    otl_core::present::set_window(if surface.is_null() { surface } else { ANativeWindow_fromSurface(env, surface) });
    // Something new to draw on: show the picture again.
    if let Ok(g) = STUDIO.try_read() {
        if let Some(s) = g.as_ref() {
            s.viewer().again();
        }
    }
}

/// Runs a command and returns its answer, both JSON.
///
/// # Safety
/// `cmd` must be a valid string.
#[no_mangle]
pub unsafe extern "C" fn otl_call(cmd: *const c_char) -> *mut c_char {
    let cmd = text(cmd);
    let r = std::panic::catch_unwind(|| STUDIO.read().unwrap_or_else(|e| e.into_inner()).as_ref().map(|s| s.call(&cmd)));
    give(match r {
        Ok(Some(s)) => s,
        Ok(None) => r#"{"error":"The engine is not running."}"#.into(),
        Err(_) => r#"{"error":"Something went wrong inside the engine."}"#.into(),
    })
}

/// # Safety
/// `s` must come from this library and be given back once.
#[no_mangle]
pub unsafe extern "C" fn otl_free(s: *mut c_char) {
    if !s.is_null() {
        drop(CString::from_raw(s));
    }
}

#[no_mangle]
pub extern "C" fn otl_tick() {
    if let Ok(g) = STUDIO.try_read() {
        if let Some(s) = g.as_ref() {
            s.viewer().tick();
        }
    }
}

/// Turns the view. Cheaper than a command, for use at every mouse move.
#[no_mangle]
pub extern "C" fn otl_look(yaw: f32, pitch: f32, roll: f32, fov: f32) {
    if let Ok(g) = STUDIO.try_read() {
        if let Some(s) = g.as_ref() {
            s.viewer().look(Some(otl_core::timeline::Camera { yaw, pitch, roll, fov, warmth: 0.0 }));
        }
    }
}

/// # Safety
/// `out` must point to an `OtlStatus`.
#[no_mangle]
pub unsafe extern "C" fn otl_status(out: *mut OtlStatus) {
    let Ok(g) = STUDIO.try_read() else { return };
    let Some(s) = g.as_ref() else { return };
    let n = s.viewer().status();
    *out = OtlStatus {
        t: n.t,
        duration: n.duration,
        photo: n.photo,
        rate: n.rate,
        yaw: n.cam.yaw,
        pitch: n.cam.pitch,
        roll: n.cam.roll,
        fov: n.cam.fov,
        flags: n.playing as u32 | (n.recording as u32) << 1 | (n.looking as u32) << 2 | (n.sharp as u32) << 3 | (n.waiting as u32) << 4,
        drawn: n.drawn as u32,
    };
}

/// What a game controller on a phone does now. A null `name` means it is gone. `axes` holds the
/// left stick, the right stick, zoom in and zoom out; `held` the buttons A, B, X, Y, left and
/// right shoulder, menu, left and right as bits from the lowest up.
///
/// # Safety
/// `name` must be null or a valid string, `axes` must point to six numbers.
#[cfg(target_os = "android")]
#[no_mangle]
pub unsafe extern "C" fn otl_pad(name: *const c_char, axes: *const f32, held: u32) {
    use otl_core::pad::{heard, Buttons, Input};
    if name.is_null() {
        return heard(None);
    }
    let a = std::slice::from_raw_parts(axes, 6);
    let on = |bit: u32| held >> bit & 1 != 0;
    let buttons = Buttons { a: on(0), b: on(1), x: on(2), y: on(3), lb: on(4), rb: on(5), menu: on(6), left: on(7), right: on(8) };
    heard(Some((text(name), Input { left: [a[0], a[1]], right: [a[2], a[3]], zoom_in: a[4], zoom_out: a[5], buttons })));
}

/// Ends everything. Once this returns, nothing is told any more.
#[no_mangle]
pub extern "C" fn otl_stop() {
    // A command that takes long holds the engine, so it is asked to end before this waits for it.
    if let Some(s) = STUDIO.read().unwrap_or_else(|e| e.into_inner()).as_ref() {
        s.hush();
    }
    let s = STUDIO.write().unwrap_or_else(|e| e.into_inner()).take();
    drop(s);
    listen(None);
}
