//! Steering from a phone. The computer shows a QR code with its address and a one-time key.
//! The phone connects on the same network, sends how it is held and where the finger goes,
//! and gets a small live picture back. Nothing leaves the local network.

use crate::timeline::Camera;
use crate::viewer::Tap;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::net::{IpAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tungstenite::protocol::WebSocketConfig;
use tungstenite::{Message, WebSocket};

/// What the phone may send. Everything is optional, so one message can carry several.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Said {
    /// How the phone is held: a quaternion (x, y, z, w) from phone to earth.
    pub q: Option<[f32; 4]>,
    /// Finger movement in parts of the longer side of the picture.
    pub drag: Option<[f32; 2]>,
    /// Pinch. 2 makes things twice as big.
    pub zoom: Option<f32>,
    pub recentre: Option<bool>,
    /// Follow how the phone is held.
    pub aim: Option<bool>,
    pub record: Option<bool>,
    pub play: Option<bool>,
    pub rate: Option<f32>,
    /// The last picture has been shown, send the next one.
    pub got: Option<bool>,
}

/// What the phone is told.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Told {
    pub open: bool,
    pub playing: bool,
    pub recording: bool,
    pub aim: bool,
    pub rate: f32,
    pub t: f32,
    pub duration: f32,
}

/// The app side of the link.
pub trait Desk: Send + Sync {
    /// Does what the phone asks.
    fn said(&self, s: Said);
    fn told(&self) -> Told;
    fn linked(&self, on: bool);
}

fn wrap(d: f32) -> f32 {
    (d + 180.0).rem_euclid(360.0) - 180.0
}

/// Where the back of the phone points: yaw clockwise from north and pitch, in degrees.
fn heading([x, y, z, w]: [f32; 4]) -> Option<(f32, f32)> {
    let n = (x * x + y * y + z * z + w * w).sqrt();
    if !n.is_finite() || n < 0.5 {
        return None;
    }
    let (x, y, z, w) = (x / n, y / n, z / n, w / n);
    // The third column of the rotation is the direction the screen faces.
    let back = [-2.0 * (x * z + w * y), -2.0 * (y * z - w * x), -(1.0 - 2.0 * (x * x + y * y))];
    Some((back[0].atan2(back[1]).to_degrees(), back[2].clamp(-1.0, 1.0).asin().to_degrees()))
}

/// Turns phone movement into a view.
#[derive(Clone, Debug, Default)]
pub struct Steer {
    /// Heading of the phone that matches `base`.
    zero: Option<(f32, f32)>,
    base: Camera,
    pub cam: Camera,
    pub aim: bool,
}

impl Steer {
    /// Goes on from this view, whatever the phone did before.
    pub fn from(&mut self, c: Camera) {
        (self.zero, self.base, self.cam) = (None, c, c);
    }

    /// Returns whether the view changed.
    pub fn apply(&mut self, s: &Said) -> bool {
        let before = self.cam;
        if let Some(d) = s.drag.filter(|d| d.iter().all(|v| v.is_finite())) {
            // The spot under the finger stays there.
            let c = self.cam.pitch.to_radians().cos().max(0.25);
            let (x, y) = (-d[0] * self.cam.fov / c, d[1] * self.cam.fov);
            self.base.yaw += x;
            self.base.pitch += y;
            self.cam.yaw += x;
            self.cam.pitch = (self.cam.pitch + y).clamp(-90.0, 90.0);
        }
        if let Some(z) = s.zoom.filter(|z| z.is_finite() && *z > 0.01) {
            self.cam.fov = (self.cam.fov / z).clamp(15.0, 140.0);
            self.base.fov = self.cam.fov;
        }
        if let Some((yaw, pitch)) = s.q.filter(|_| self.aim).and_then(heading) {
            let zero = *self.zero.get_or_insert((yaw, pitch));
            self.cam.yaw = self.base.yaw + wrap(yaw - zero.0);
            self.cam.pitch = (self.base.pitch + pitch - zero.1).clamp(-90.0, 90.0);
        }
        self.cam.yaw = wrap(self.cam.yaw);
        self.cam != before
    }
}

pub struct Remote {
    pub url: String,
    quit: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

struct Server {
    key: String,
    desk: Arc<dyn Desk>,
    tap: Arc<Mutex<Tap>>,
    quit: Arc<AtomicBool>,
    /// Counts phones. Only the newest one steers.
    turn: AtomicU64,
}

impl Remote {
    pub fn start(desk: Arc<dyn Desk>, tap: Arc<Mutex<Tap>>) -> Result<Remote> {
        let mut raw = [0u8; 16];
        getrandom::fill(&mut raw).ok().context("no random numbers")?;
        let key: String = raw.iter().map(|b| format!("{b:02x}")).collect();
        // Tests stay on this computer, so no firewall asks about them.
        let l = TcpListener::bind((if cfg!(test) { "127.0.0.1" } else { "0.0.0.0" }, 0)).context("The connection for the phone could not be opened.")?;
        l.set_nonblocking(true)?;
        let url = format!("http://{}:{}/{key}", address(), l.local_addr()?.port());
        let quit = Arc::new(AtomicBool::new(false));
        let s = Arc::new(Server { key, desk, tap, quit: quit.clone(), turn: AtomicU64::new(0) });
        let thread = std::thread::Builder::new().name("phone".into()).spawn(move || {
            let busy = Arc::new(());
            while !s.quit.load(Ordering::Relaxed) {
                match l.accept() {
                    // A crowd of callers is not phones.
                    Ok((c, _)) if Arc::strong_count(&busy) < 16 => {
                        let (s, b) = (s.clone(), busy.clone());
                        std::thread::spawn(move || {
                            let _ = s.serve(c);
                            drop(b);
                        });
                    }
                    Ok(_) => {}
                    Err(_) => std::thread::sleep(Duration::from_millis(50)),
                }
            }
        })?;
        Ok(Remote { url, quit, thread: Some(thread) })
    }

    /// The address as a QR code: rows of dark (true) and light squares.
    pub fn qr(&self) -> Vec<Vec<bool>> {
        let q = qrcodegen::QrCode::encode_text(&self.url, qrcodegen::QrCodeEcc::Medium).expect("a short address");
        (0..q.size()).map(|y| (0..q.size()).map(|x| q.get_module(x, y)).collect()).collect()
    }
}

impl Drop for Remote {
    fn drop(&mut self) {
        self.quit.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// The address other devices on this network can reach. Nothing is sent to find it.
fn address() -> IpAddr {
    UdpSocket::bind(("0.0.0.0", 0))
        .and_then(|s| {
            s.connect(("192.0.2.1", 9))?;
            s.local_addr()
        })
        .map_or(IpAddr::from([127, 0, 0, 1]), |a| a.ip())
}

/// Compares without telling how many letters were right.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

impl Server {
    fn serve(&self, mut c: TcpStream) -> Result<()> {
        c.set_nonblocking(false)?;
        c.set_nodelay(true)?;
        c.set_read_timeout(Some(Duration::from_secs(3)))?;
        c.set_write_timeout(Some(Duration::from_secs(3)))?;
        // Looks at the request without taking it, because a phone link reads it again.
        let mut b = [0u8; 4096];
        let until = Instant::now() + Duration::from_secs(3);
        let head = loop {
            let n = c.peek(&mut b)?;
            let s = String::from_utf8_lossy(&b[..n]).into_owned();
            if s.contains("\r\n\r\n") {
                break s;
            }
            if n == 0 || n == b.len() || Instant::now() > until {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        let path = head.split(' ').nth(1).unwrap_or("").to_string();
        if head.to_ascii_lowercase().contains("upgrade: websocket") {
            #[allow(clippy::result_large_err)]
            let check = |r: &Request, ok: Response| -> std::result::Result<Response, ErrorResponse> {
                if r.uri().path().strip_prefix("/ws/").is_some_and(|k| same(k, &self.key)) {
                    Ok(ok)
                } else {
                    Err(Response::builder().status(403).body(None).unwrap())
                }
            };
            let limits = WebSocketConfig::default().max_message_size(Some(4096)).max_frame_size(Some(4096));
            return match tungstenite::accept_hdr_with_config(c, check, Some(limits)) {
                Ok(w) => self.phone(w),
                Err(_) => Ok(()),
            };
        }
        let _ = c.read(&mut b)?;
        let (code, body) = match path.strip_prefix('/').is_some_and(|k| same(k, &self.key)) {
            true => ("200 OK", include_str!("remote.html").replace("{KEY}", &self.key)),
            false => ("403 Forbidden", "This link is not valid any more. Scan the code again.".into()),
        };
        write!(
            c,
            "HTTP/1.1 {code}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )?;
        Ok(())
    }

    fn phone(&self, mut w: WebSocket<TcpStream>) -> Result<()> {
        let me = self.turn.fetch_add(1, Ordering::SeqCst) + 1;
        w.get_ref().set_read_timeout(Some(Duration::from_millis(12)))?;
        self.tap.lock().unwrap().want = true;
        self.desk.linked(true);
        let r = self.talk(&mut w, me);
        if self.turn.load(Ordering::SeqCst) == me {
            self.tap.lock().unwrap().want = false;
            self.desk.linked(false);
        }
        let _ = w.close(None);
        let _ = w.flush();
        r
    }

    fn talk(&self, w: &mut WebSocket<TcpStream>, me: u64) -> Result<()> {
        let mut last: Option<Told> = None;
        let mut sent = Instant::now();
        while !self.quit.load(Ordering::Relaxed) && self.turn.load(Ordering::SeqCst) == me {
            match w.read() {
                Ok(Message::Text(t)) => {
                    if let Ok(s) = serde_json::from_str::<Said>(&t) {
                        if s.got == Some(true) {
                            self.tap.lock().unwrap().want = true;
                        }
                        self.desk.said(s);
                    }
                }
                Ok(Message::Close(_)) => return Ok(()),
                Ok(_) => {}
                Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                Err(_) => return Ok(()),
            }
            let pic = self.tap.lock().unwrap().picture.take();
            if let Some(p) = pic {
                w.send(Message::Binary(crate::jpeg::encode(&p.px, p.w, p.h, 72)?.into()))?;
            }
            let now = self.desk.told();
            let moved = last.is_none_or(|l| Told { t: now.t, ..l } != now);
            if moved || (sent.elapsed() > Duration::from_millis(100) && last != Some(now)) || sent.elapsed() > Duration::from_secs(2) {
                w.send(Message::Text(serde_json::to_string(&now)?.into()))?;
                last = Some(now);
                sent = Instant::now();
            }
        }
        Ok(())
    }
}

/// Finds a QR code in a grey camera picture.
pub fn read_qr(px: &[u8], w: usize, h: usize, row: usize) -> Option<String> {
    if w == 0 || h == 0 || row < w || px.len() < row * (h - 1) + w {
        return None;
    }
    let mut p = rqrr::PreparedImage::prepare_from_greyscale(w, h, |x, y| px[y * row + x]);
    p.detect_grids().into_iter().find_map(|g| g.decode().ok().map(|d| d.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(axis: [f32; 3], deg: f32) -> [f32; 4] {
        let (s, c) = (deg.to_radians() / 2.0).sin_cos();
        [axis[0] * s, axis[1] * s, axis[2] * s, c]
    }
    fn mul(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
        [
            a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
            a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
            a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
            a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
        ]
    }
    /// A phone held upright, turned right by `yaw` and tilted up by `pitch`.
    fn held(yaw: f32, pitch: f32) -> [f32; 4] {
        mul(q([0.0, 0.0, 1.0], -yaw), q([1.0, 0.0, 0.0], 90.0 + pitch))
    }

    #[test]
    fn the_back_of_the_phone_is_the_view() {
        for (y, p) in [(0.0, 0.0), (90.0, 0.0), (-30.0, 20.0), (170.0, -45.0)] {
            let (a, b) = heading(held(y, p)).unwrap();
            assert!(wrap(a - y).abs() < 0.01 && (b - p).abs() < 0.01, "{y} {p}: {a} {b}");
        }
        assert_eq!(heading([0.0; 4]), None);
        assert_eq!(heading([f32::NAN, 0.0, 0.0, 1.0]), None);
    }

    #[test]
    fn orientation_drives_camera() {
        let mut s = Steer { aim: true, ..Default::default() };
        s.from(Camera { yaw: 170.0, pitch: 10.0, fov: 80.0, ..Default::default() });
        let hold = |y, p| Said { q: Some(held(y, p)), ..Default::default() };
        // The way it is held at first does not matter.
        s.apply(&hold(55.0, -20.0));
        assert!((s.cam.yaw - 170.0).abs() < 0.01);
        s.apply(&hold(75.0, -5.0));
        assert!((s.cam.yaw + 170.0).abs() < 0.01 && (s.cam.pitch - 25.0).abs() < 0.01, "{:?}", s.cam);
        // A finger adds to it and the two do not fight.
        s.apply(&Said { drag: Some([0.1, 0.0]), ..Default::default() });
        let y = s.cam.yaw;
        s.apply(&hold(75.0, -5.0));
        assert!(wrap(s.cam.yaw - y).abs() < 0.01);
        s.aim = false;
        assert!(!s.apply(&hold(0.0, 0.0)));
    }

    #[test]
    fn recentre_zeroes() {
        let home = Camera { yaw: 20.0, pitch: 5.0, fov: 80.0, ..Default::default() };
        let mut s = Steer { aim: true, ..Default::default() };
        s.from(home);
        s.apply(&Said { q: Some(held(0.0, 0.0)), ..Default::default() });
        s.apply(&Said { q: Some(held(60.0, 30.0)), ..Default::default() });
        s.from(home);
        s.apply(&Said { q: Some(held(60.0, 30.0)), ..Default::default() });
        assert!((s.cam.yaw - 20.0).abs() < 0.01 && (s.cam.pitch - 5.0).abs() < 0.01);
    }

    struct Pretend(Mutex<Vec<Said>>, AtomicU64);
    impl Desk for Pretend {
        fn said(&self, s: Said) {
            self.0.lock().unwrap().push(s);
        }
        fn told(&self) -> Told {
            Told { open: true, playing: false, recording: false, aim: true, rate: 0.5, t: 1.0, duration: 4.0 }
        }
        fn linked(&self, on: bool) {
            self.1.fetch_add(if on { 1 } else { 100 }, Ordering::SeqCst);
        }
    }

    fn local(url: &str) -> (String, String) {
        let (host, key) = url.strip_prefix("http://").unwrap().split_once('/').unwrap();
        (format!("127.0.0.1:{}", host.split_once(':').unwrap().1), key.to_string())
    }

    #[test]
    fn wrong_key_is_rejected() {
        let d = Arc::new(Pretend(Default::default(), AtomicU64::new(0)));
        let r = Remote::start(d.clone(), Default::default()).unwrap();
        let (host, key) = local(&r.url);
        assert_eq!(key.len(), 32);
        let wrong = format!("{}{}", &key[..31], if key.ends_with('0') { '1' } else { '0' });
        for k in [wrong.as_str(), "", &key[..31]] {
            let e = tungstenite::connect(format!("ws://{host}/ws/{k}")).unwrap_err();
            assert!(matches!(&e, tungstenite::Error::Http(r) if r.status() == 403), "{e}");
            let mut c = TcpStream::connect(&host).unwrap();
            write!(c, "GET /{k} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
            let mut s = String::new();
            c.read_to_string(&mut s).unwrap();
            assert!(s.starts_with("HTTP/1.1 403") && !s.contains(&key));
        }
        assert_eq!(d.1.load(Ordering::SeqCst), 0);
        assert!(d.0.lock().unwrap().is_empty());
    }

    #[test]
    fn the_right_phone_steers_and_sees() {
        let d = Arc::new(Pretend(Default::default(), AtomicU64::new(0)));
        let tap: Arc<Mutex<Tap>> = Default::default();
        let r = Remote::start(d.clone(), tap.clone()).unwrap();
        let (host, key) = local(&r.url);
        let (mut w, _) = tungstenite::connect(format!("ws://{host}/ws/{key}")).unwrap();
        w.send(Message::Text(r#"{"q":[0,0,0,1],"drag":[0.5,0],"nonsense":1}"#.into())).unwrap();
        w.send(Message::Text("not json".into())).unwrap();
        w.send(Message::Text(r#"{"record":true}"#.into())).unwrap();
        tap.lock().unwrap().picture = Some(crate::jpeg::Rgb { w: 32, h: 16, px: vec![90; 32 * 16 * 3] });
        let (mut told, mut pic) = (false, false);
        while !told || !pic {
            match w.read().unwrap() {
                Message::Text(t) => told = t.contains(r#""rate":0.5"#),
                Message::Binary(b) => pic = crate::jpeg::decode(&b).unwrap().w == 32,
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(100));
        let s = d.0.lock().unwrap().clone();
        assert_eq!((s.len(), s[0].drag, s[1].record), (2, Some([0.5, 0.0]), Some(true)));
        // A newer phone takes over, and closing the app ends the link.
        let (mut w2, _) = tungstenite::connect(format!("ws://{host}/ws/{key}")).unwrap();
        while w.read().is_ok() {}
        assert!(w2.read().is_ok());
        drop(r);
        while w2.read().is_ok() {}
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(d.1.load(Ordering::SeqCst), 102);
    }

    #[test]
    fn its_own_code_can_be_read_by_a_camera() {
        let r = Remote::start(Arc::new(Pretend(Default::default(), AtomicU64::new(0))), Default::default()).unwrap();
        let q = r.qr();
        let (k, edge) = (6, 4);
        let side = (q.len() + 2 * edge) * k;
        let px: Vec<u8> = (0..side * side)
            .map(|i| {
                let at = |v: usize| (v / k).checked_sub(edge);
                let dark = at(i % side).zip(at(i / side)).is_some_and(|(x, y)| q.get(y).and_then(|r| r.get(x)).copied().unwrap_or(false));
                if dark { 30 } else { 220 }
            })
            .collect();
        assert_eq!(read_qr(&px, side, side, side).as_deref(), Some(r.url.as_str()));
        assert_eq!(read_qr(&px[..100], side, side, side), None);
        assert_eq!(read_qr(&vec![128; 10_000], 100, 100, 100), None);
    }
}
