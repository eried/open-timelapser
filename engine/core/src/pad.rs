//! A game controller steers the view and drives the transport, like the phone does.
//!
//! Left stick turns, right stick aims finely, triggers zoom. A records, X plays, Y adds a
//! keyframe, B goes back to the move, Menu recentres. The shoulder buttons halve or double
//! the playback speed and the D-pad steps through photos.

use crate::timeline::Camera;

/// What the controller is doing right now. Sticks and triggers run from -1 to 1 and 0 to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Input {
    pub left: [f32; 2],
    pub right: [f32; 2],
    pub zoom_in: f32,
    pub zoom_out: f32,
    pub buttons: Buttons,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Buttons {
    pub a: bool,
    pub b: bool,
    pub x: bool,
    pub y: bool,
    pub lb: bool,
    pub rb: bool,
    pub menu: bool,
    pub left: bool,
    pub right: bool,
}

/// Something to do once, when a button goes down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Record,
    Play,
    Keyframe,
    BackToMove,
    Recentre,
    Slower,
    Faster,
    Back,
    Forward,
}

/// Turns controller input into view changes and presses.
#[derive(Default)]
pub struct Pad {
    last: Buttons,
}

/// Degrees per second at full tilt.
const TURN: f32 = 90.0;
const AIM: f32 = 25.0;
/// Field of view change per second, as a factor, at full pull.
const ZOOM: f32 = 1.8;
const DEAD: f32 = 0.14;

/// Small movements do nothing, and the rest grows gently, for calm slow pans.
fn shape(v: f32) -> f32 {
    let a = ((v.abs() - DEAD) / (1.0 - DEAD)).clamp(0.0, 1.0);
    a * a * v.signum()
}

impl Pad {
    /// The view after `dt` seconds of this input, or None when the sticks rest, and the presses.
    pub fn step(&mut self, i: &Input, dt: f32, cam: Camera) -> (Option<Camera>, Vec<Press>) {
        let (lx, ly, rx, ry) = (shape(i.left[0]), shape(i.left[1]), shape(i.right[0]), shape(i.right[1]));
        let zoom = shape(i.zoom_out) - shape(i.zoom_in);
        let moved = lx != 0.0 || ly != 0.0 || rx != 0.0 || ry != 0.0 || zoom != 0.0;
        let view = moved.then(|| {
            // Narrow views turn slower, so a zoomed-in picture does not race past.
            let k = (cam.fov / 80.0).clamp(0.02, 1.5) * dt;
            Camera {
                yaw: (cam.yaw + (lx * TURN + rx * AIM) * k * crate::rot::sideways(cam.pitch).signum() + 540.0).rem_euclid(360.0) - 180.0,
                pitch: crate::rot::tilt(cam.pitch + (ly * TURN + ry * AIM) * k),
                fov: (cam.fov * ZOOM.powf(zoom * dt)).clamp(2.0, 170.0),
                ..cam
            }
        });
        let (b, l) = (i.buttons, self.last);
        let down = |now: bool, before: bool| now && !before;
        let presses = [
            (down(b.a, l.a), Press::Record),
            (down(b.x, l.x), Press::Play),
            (down(b.y, l.y), Press::Keyframe),
            (down(b.b, l.b), Press::BackToMove),
            (down(b.menu, l.menu), Press::Recentre),
            (down(b.lb, l.lb), Press::Slower),
            (down(b.rb, l.rb), Press::Faster),
            (down(b.left, l.left), Press::Back),
            (down(b.right, l.right), Press::Forward),
        ]
        .into_iter()
        .filter_map(|(d, p)| d.then_some(p))
        .collect();
        self.last = b;
        (view, presses)
    }
}

/// The controller in the user's hands: the one that was used last, while it is connected.
#[cfg(not(target_os = "android"))]
fn in_hand<T: Copy + PartialEq>(connected: &[T], used: Option<T>) -> Option<T> {
    used.filter(|u| connected.contains(u)).or(connected.first().copied())
}

/// Reads the controller in use. None where controllers cannot be read.
#[cfg(not(target_os = "android"))]
pub struct Reader(gilrs::Gilrs, Option<gilrs::GamepadId>);

#[cfg(not(target_os = "android"))]
impl Reader {
    pub fn new() -> Option<Reader> {
        gilrs::Gilrs::new().ok().map(|g| Reader(g, None))
    }

    /// The controller's name and what it does now, or None when none is connected.
    pub fn read(&mut self) -> Option<(String, Input)> {
        use gilrs::{Axis, Button, EventType};
        while let Some(e) = self.0.next_event() {
            // One that lies on the table trembles a little, and must not take over.
            if matches!(e.event, EventType::ButtonPressed(..)) || matches!(e.event, EventType::AxisChanged(_, v, _) if v.abs() > 0.5) {
                self.1 = Some(e.id);
            }
        }
        let all: Vec<_> = self.0.gamepads().map(|(id, _)| id).collect();
        let g = self.0.gamepad(in_hand(&all, self.1)?);
        let ax = |a| g.value(a);
        let on = |b| g.is_pressed(b);
        let trig = |b| g.button_data(b).map_or(0.0, |d| d.value());
        Some((
            g.name().to_string(),
            Input {
                left: [ax(Axis::LeftStickX), ax(Axis::LeftStickY)],
                right: [ax(Axis::RightStickX), ax(Axis::RightStickY)],
                zoom_in: trig(Button::RightTrigger2),
                zoom_out: trig(Button::LeftTrigger2),
                buttons: Buttons {
                    a: on(Button::South),
                    b: on(Button::East),
                    x: on(Button::West),
                    y: on(Button::North),
                    lb: on(Button::LeftTrigger),
                    rb: on(Button::RightTrigger),
                    menu: on(Button::Start),
                    left: on(Button::DPadLeft),
                    right: on(Button::DPadRight),
                },
            },
        ))
    }
}

/// On a phone the window hears the controller, and tells us here.
#[cfg(target_os = "android")]
static HEARD: std::sync::Mutex<Option<(String, Input)>> = std::sync::Mutex::new(None);

/// What the controller does now, or None when it is gone.
#[cfg(target_os = "android")]
pub fn heard(now: Option<(String, Input)>) {
    *HEARD.lock().unwrap_or_else(|e| e.into_inner()) = now;
}

#[cfg(target_os = "android")]
pub struct Reader;

#[cfg(target_os = "android")]
impl Reader {
    pub fn new() -> Option<Reader> {
        Some(Reader)
    }
    pub fn read(&mut self) -> Option<(String, Input)> {
        HEARD.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cam() -> Camera {
        Camera { yaw: 0.0, pitch: 0.0, roll: 0.0, fov: 80.0, warmth: 0.0 }
    }

    #[test]
    fn resting_sticks_do_nothing() {
        let mut p = Pad::default();
        let i = Input { left: [0.1, -0.1], right: [0.05, 0.0], ..Default::default() };
        assert_eq!(p.step(&i, 0.016, cam()), (None, vec![]));
    }

    #[test]
    fn sticks_turn_and_triggers_zoom() {
        let mut p = Pad::default();
        let full = Input { left: [1.0, 0.0], ..Default::default() };
        let c = p.step(&full, 1.0, cam()).0.unwrap();
        assert!((c.yaw - TURN).abs() < 0.01, "{}", c.yaw);
        // Fine aim is slower, and half tilt much slower than half speed.
        let fine = p.step(&Input { right: [1.0, 0.0], ..Default::default() }, 1.0, cam()).0.unwrap();
        assert!((fine.yaw - AIM).abs() < 0.01);
        let half = p.step(&Input { left: [0.5, 0.0], ..Default::default() }, 1.0, cam()).0.unwrap();
        assert!(half.yaw < TURN * 0.25);
        let up = p.step(&Input { left: [0.0, 1.0], ..Default::default() }, 10.0, cam()).0.unwrap();
        // Past straight up it goes on, over the top.
        assert!(up.pitch > 180.0, "{}", up.pitch);
        let over = p.step(&Input { left: [1.0, 0.0], ..Default::default() }, 1.0, Camera { pitch: 150.0, ..cam() }).0.unwrap();
        assert!(over.yaw < 0.0);
        let z = p.step(&Input { zoom_in: 1.0, ..Default::default() }, 1.0, cam()).0.unwrap();
        assert!(z.fov < 50.0 && z.fov >= 2.0);
        // Turning wraps around.
        let w = p.step(&full, 1.0, Camera { yaw: 170.0, ..cam() }).0.unwrap();
        assert!((w.yaw - -100.0).abs() < 0.01, "{}", w.yaw);
    }

    /// A wheel, a flight stick or a forgotten second pad may come first in the system's list.
    #[cfg(not(target_os = "android"))]
    #[test]
    fn the_controller_that_is_used_is_the_one_heard() {
        assert_eq!(in_hand(&[3, 7], Some(7)), Some(7));
        assert_eq!(in_hand(&[3, 7], None), Some(3));
        // It was unplugged.
        assert_eq!(in_hand(&[3], Some(7)), Some(3));
        assert_eq!(in_hand(&[], Some(7)), None);
    }

    #[test]
    fn buttons_press_once() {
        let mut p = Pad::default();
        let a = Input { buttons: Buttons { a: true, rb: true, ..Default::default() }, ..Default::default() };
        assert_eq!(p.step(&a, 0.016, cam()).1, vec![Press::Record, Press::Faster]);
        assert_eq!(p.step(&a, 0.016, cam()).1, vec![]);
        p.step(&Input::default(), 0.016, cam());
        assert_eq!(p.step(&a, 0.016, cam()).1, vec![Press::Record, Press::Faster]);
    }
}

#[cfg(test)]
mod here {
    /// Lists controllers on this computer. Run by hand.
    #[test]
    #[ignore]
    fn list_controllers() {
        let mut r = super::Reader::new().expect("controllers can be read");
        std::thread::sleep(std::time::Duration::from_millis(500));
        eprintln!("controller: {:?}", r.read());
    }
}
