//! Steering from a phone. The computer shows a QR code with its address and a one-time key.
//! The phone connects on the same network, sends how it is held and where the finger goes,
//! and gets a small live picture back. Nothing leaves the local network.

use crate::timeline::Camera;
use crate::viewer::Tap;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tungstenite::protocol::{CloseFrame, WebSocketConfig};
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
    /// Width over height of the picture the phone gets. 0 before the first one.
    pub aspect: f32,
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

/// The edges of a phone that can be up: its top, and then turned to the right each time.
const EDGES: [[f32; 2]; 4] = [[0.0, 1.0], [1.0, 0.0], [0.0, -1.0], [-1.0, 0.0]];

/// Where the right side, the top and the screen of the phone point, as east, north and up.
fn sides([x, y, z, w]: [f32; 4]) -> Option<[[f32; 3]; 3]> {
    let n = (x * x + y * y + z * z + w * w).sqrt();
    if !n.is_finite() || n < 0.5 {
        return None;
    }
    let (x, y, z, w) = (x / n, y / n, z / n, w / n);
    Some([
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y + w * z), 2.0 * (x * z - w * y)],
        [2.0 * (x * y - w * z), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z + w * x)],
        [2.0 * (x * z + w * y), 2.0 * (y * z - w * x), 1.0 - 2.0 * (x * x + y * y)],
    ])
}

/// Where the back of a phone with this edge up points: yaw clockwise from north and pitch, in
/// degrees. Past straight up the pitch goes on beyond 90 and the yaw stays, as for the view.
fn heading([side, top, screen]: &[[f32; 3]; 3], [a, b]: [f32; 2]) -> (f32, f32) {
    // The edge to the right of the upper one stays level while the phone is tilted, so it says
    // which way is ahead where the back itself points nowhere, straight up and down.
    let right = [0, 1].map(|i| b * side[i] - a * top[i]);
    let n = right[0].hypot(right[1]).max(1e-6);
    let (r, back) = (right.map(|v| v / n), screen.map(|v| -v));
    let (ahead, beside) = (back[1] * r[0] - back[0] * r[1], back[0] * r[0] + back[1] * r[1]);
    // A phone held a little crooked points beside that way. This counts less towards the top.
    let lean = (beside * ahead).atan2(ahead * ahead + 0.05);
    ((-r[1]).atan2(r[0]).to_degrees() + lean.to_degrees(), back[2].atan2(ahead).to_degrees())
}

/// Turns phone movement into a view.
#[derive(Clone, Debug, Default)]
pub struct Steer {
    /// Heading of the phone that matches `base`.
    zero: Option<(f32, f32)>,
    /// Which of its edges is up.
    up: usize,
    base: Camera,
    pub cam: Camera,
    pub aim: bool,
}

impl Steer {
    /// Goes on from this view, whatever the phone did before.
    pub fn from(&mut self, c: Camera) {
        (self.zero, self.base, self.cam) = (None, c, c);
    }

    /// The view went only this far, as a flat photo has sides. The next finger starts from there.
    pub fn ends_at(&mut self, c: Camera) {
        self.base.yaw += c.yaw - self.cam.yaw;
        self.base.pitch += c.pitch - self.cam.pitch;
        (self.base.fov, self.cam) = (c.fov, c);
    }

    /// Notes which edge of the phone is up. Turned a quarter, it steers on from the same view.
    fn hold(&mut self, sides: &[[f32; 3]; 3]) {
        let up = |k: usize| EDGES[k][0] * sides[0][2] + EDGES[k][1] * sides[1][2];
        let best = (0..4).max_by(|a, b| up(*a).total_cmp(&up(*b))).unwrap_or(0);
        // Flat on a table or over the head no edge is clearly up. Upside down it came over the top.
        let new = up(best) > up(self.up).max(0.0) + 0.5 && (self.zero.is_none() || best % 2 != self.up % 2);
        if new {
            self.up = best;
            self.from(self.cam);
        }
    }

    /// Returns whether the view changed.
    pub fn apply(&mut self, s: &Said) -> bool {
        // Or rounding alone would count as a change.
        self.cam.yaw = wrap(self.cam.yaw);
        let before = self.cam;
        if let Some(d) = s.drag.filter(|d| d.iter().all(|v| v.is_finite())) {
            // The spot under the finger stays there.
            let c = crate::rot::sideways(self.cam.pitch);
            let (x, y) = (-d[0] * self.cam.fov / c, d[1] * self.cam.fov);
            self.base.yaw += x;
            self.base.pitch += y;
            self.cam.yaw += x;
            self.cam.pitch = crate::rot::tilt(self.cam.pitch + y);
        }
        if let Some(z) = s.zoom.filter(|z| z.is_finite() && *z > 0.01) {
            self.cam.fov = (self.cam.fov / z).clamp(2.0, 170.0);
            self.base.fov = self.cam.fov;
        }
        if let Some(m) = s.q.filter(|_| self.aim).and_then(sides) {
            self.hold(&m);
            let (yaw, pitch) = heading(&m, EDGES[self.up]);
            let zero = *self.zero.get_or_insert((yaw, pitch));
            self.cam.yaw = self.base.yaw + wrap(yaw - zero.0);
            let pitch = self.base.pitch + wrap(pitch - zero.1);
            // All the way round is the same place, reached from where it was last.
            self.cam.pitch = crate::rot::tilt(pitch + ((before.pitch - pitch) / 360.0).round() * 360.0);
        }
        self.cam.yaw = wrap(self.cam.yaw);
        self.cam != before
    }
}

/// One way for a phone to this computer: the network it goes over, its address, and that as a QR
/// code: rows of dark (true) and light squares.
#[derive(Clone, Debug, Serialize)]
pub struct Way {
    pub name: String,
    pub url: String,
    pub qr: Vec<Vec<bool>>,
}

pub struct Remote {
    port: u16,
    key: String,
    quit: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

struct Server {
    key: String,
    desk: Arc<dyn Desk>,
    tap: Arc<Mutex<Tap>>,
    quit: Arc<AtomicBool>,
    /// Counts phones. Only the newest one steers.
    turn: Mutex<u64>,
}

/// What a phone hears when its link ends because another one took over.
const TAKEN: u16 = 4000;
/// A phone that says nothing for this long is gone, however the link looks.
const SILENT: Duration = Duration::from_secs(8);

impl Remote {
    pub fn start(desk: Arc<dyn Desk>, tap: Arc<Mutex<Tap>>) -> Result<Remote> {
        let mut raw = [0u8; 16];
        getrandom::fill(&mut raw).ok().context("no random numbers")?;
        let key: String = raw.iter().map(|b| format!("{b:02x}")).collect();
        // Tests stay on this computer, so no firewall asks about them.
        let l = TcpListener::bind((if cfg!(test) { "127.0.0.1" } else { "0.0.0.0" }, 0)).context("The connection for the phone could not be opened.")?;
        l.set_nonblocking(true)?;
        let port = l.local_addr()?.port();
        let quit = Arc::new(AtomicBool::new(false));
        let s = Arc::new(Server { key: key.clone(), desk, tap, quit: quit.clone(), turn: Mutex::new(0) });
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
        Ok(Remote { port, key, quit, thread: Some(thread) })
    }

    /// The ways a phone can get here now, the likeliest first. None without a network.
    pub fn ways(&self) -> Vec<Way> {
        let here = Card { name: "This computer".into(), kind: Kind::Cable, ip: Ipv4Addr::LOCALHOST };
        let all = if cfg!(test) { vec![here] } else { reachable(cards(), usual()) };
        all.into_iter()
            .map(|c| {
                let url = format!("http://{}:{}/{}", c.ip, self.port, self.key);
                let q = qrcodegen::QrCode::encode_text(&url, qrcodegen::QrCodeEcc::Medium).expect("a short address");
                Way { name: c.name, qr: (0..q.size()).map(|y| (0..q.size()).map(|x| q.get_module(x, y)).collect()).collect(), url }
            })
            .collect()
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

#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(target_os = "android", allow(dead_code))]
enum Kind {
    Wifi,
    Cable,
    /// Made up by a program, for example for virtual computers.
    Made,
    /// Leads out of here through a VPN. No phone is on it.
    Tunnel,
}

/// A network this computer is on.
#[derive(Clone, Debug, PartialEq)]
struct Card {
    name: String,
    kind: Kind,
    ip: Ipv4Addr,
}

/// The networks a phone can be on too, the likeliest first. `usual` is the address this computer
/// sends from.
fn reachable(cards: Vec<Card>, usual: Option<Ipv4Addr>) -> Vec<Card> {
    let own = |c: &Card| Some(c.ip) == usual;
    let mut v: Vec<Card> = cards
        .into_iter()
        .filter(|c| c.kind != Kind::Tunnel && (c.kind != Kind::Made || own(c)))
        .filter(|c| !(c.ip.is_loopback() || c.ip.is_link_local() || c.ip.is_unspecified()))
        .collect();
    v.sort_by_key(|c| (!c.ip.is_private(), !own(c), c.kind != Kind::Wifi));
    v
}

/// The address this computer sends from. Nothing is sent to find it.
fn usual() -> Option<Ipv4Addr> {
    let s = UdpSocket::bind(("0.0.0.0", 0)).ok()?;
    s.connect(("192.0.2.1", 9)).ok()?;
    match s.local_addr().ok()?.ip() {
        IpAddr::V4(a) => Some(a),
        _ => None,
    }
}

/// Whether a network card with this name belongs to a VPN.
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn is_tunnel(name: &str) -> bool {
    let n = name.to_lowercase();
    ["tun", "tap", "wg", "ppp", "ipsec", "utun", "zt"].iter().any(|k| n.strip_prefix(k).is_some_and(|r| r.is_empty() || r.starts_with(|c: char| c.is_ascii_digit() || c == '-')))
        || ["vpn", "wireguard", "wintun", "tailscale", "zerotier", "nordlynx", "anyconnect", "fortinet", "wan miniport"].iter().any(|k| n.contains(k))
}

#[cfg(windows)]
fn cards() -> Vec<Card> {
    use windows::Win32::NetworkManagement::IpHelper::*;
    use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};
    let mut v = vec![];
    // Room for the usual number of cards. When it is too little, the call says how much it takes.
    let mut room = vec![0u64; 4096];
    unsafe {
        for _ in 0..3 {
            let mut n = room.len() as u32 * 8;
            let how = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
            match GetAdaptersAddresses(AF_INET.0 as u32, how, None, Some(room.as_mut_ptr().cast()), &mut n) {
                0 => break,
                // The buffer is too small.
                111 => room = vec![0; n as usize / 8 + 512],
                _ => return v,
            }
        }
        let mut p: *const IP_ADAPTER_ADDRESSES_LH = room.as_ptr().cast();
        while let Some(a) = p.as_ref() {
            p = a.Next;
            if a.OperStatus != IfOperStatusUp || a.FriendlyName.is_null() {
                continue;
            }
            let (name, what) = (a.FriendlyName.to_string().unwrap_or_default(), if a.Description.is_null() { String::new() } else { a.Description.to_string().unwrap_or_default() });
            // One that leads on to other networks is no toy, whatever it is called.
            let made = a.FirstGatewayAddress.is_null() && ["vEthernet", "Hyper-V", "VMware", "VirtualBox"].iter().any(|k| name.contains(k) || what.contains(k));
            let kind = match a.IfType {
                IF_TYPE_SOFTWARE_LOOPBACK => continue,
                _ if is_tunnel(&name) || is_tunnel(&what) => Kind::Tunnel,
                IF_TYPE_IEEE80211 if !made => Kind::Wifi,
                IF_TYPE_ETHERNET_CSMACD if !made => Kind::Cable,
                IF_TYPE_IEEE80211 | IF_TYPE_ETHERNET_CSMACD => Kind::Made,
                _ => Kind::Tunnel,
            };
            let mut u = a.FirstUnicastAddress;
            while let Some(x) = u.as_ref() {
                u = x.Next;
                if let Some(s) = (x.Address.lpSockaddr as *const SOCKADDR_IN).as_ref().filter(|s| s.sin_family == AF_INET) {
                    v.push(Card { name: name.clone(), kind, ip: u32::from_be(s.sin_addr.S_un.S_addr).into() });
                }
            }
        }
    }
    v
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn cards() -> Vec<Card> {
    let mut v = vec![];
    unsafe {
        let mut all = std::ptr::null_mut();
        if libc::getifaddrs(&mut all) != 0 {
            return v;
        }
        let mut p = all as *const libc::ifaddrs;
        while let Some(a) = p.as_ref() {
            p = a.ifa_next;
            let on = |f: libc::c_int| a.ifa_flags as libc::c_int & f != 0;
            if a.ifa_addr.is_null() || (*a.ifa_addr).sa_family as libc::c_int != libc::AF_INET || !on(libc::IFF_UP) || on(libc::IFF_LOOPBACK) {
                continue;
            }
            let id = std::ffi::CStr::from_ptr(a.ifa_name).to_string_lossy().into_owned();
            // Linux tells what a card is in its folder. A Mac calls real ones en0 and so on.
            let of = std::path::Path::new("/sys/class/net").join(&id);
            let (name, kind) = match () {
                _ if on(libc::IFF_POINTOPOINT) || is_tunnel(&id) => ("VPN", Kind::Tunnel),
                _ if ["wireless", "phy80211"].iter().any(|k| of.join(k).exists()) => ("Wi-Fi", Kind::Wifi),
                _ if of.join("device").exists() => ("Cable", Kind::Cable),
                _ if cfg!(target_os = "macos") && id.starts_with("en") => ("Network", Kind::Cable),
                _ => ("Network", Kind::Made),
            };
            let s = &*(a.ifa_addr as *const libc::sockaddr_in);
            v.push(Card { name: name.into(), kind, ip: u32::from_be(s.sin_addr.s_addr).into() });
        }
        libc::freeifaddrs(all);
    }
    v
}

/// A phone does not lead other phones to itself, so the address it uses is enough.
#[cfg(target_os = "android")]
fn cards() -> Vec<Card> {
    usual().map(|ip| Card { name: "Wi-Fi".into(), kind: Kind::Wifi, ip }).into_iter().collect()
}

/// Nothing came in time, which is no trouble.
fn waits(e: &tungstenite::Error) -> bool {
    matches!(e, tungstenite::Error::Io(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut))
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
        w.get_ref().set_read_timeout(Some(Duration::from_millis(12)))?;
        // Coming and going are told in the order they happen, or a phone that is here could be
        // taken for gone.
        let me = {
            let mut t = self.turn.lock().unwrap();
            *t += 1;
            self.tap.lock().unwrap().want = true;
            self.desk.linked(true);
            *t
        };
        let r = self.talk(&mut w, me);
        let newest = {
            let t = self.turn.lock().unwrap();
            if *t == me {
                self.tap.lock().unwrap().want = false;
                self.desk.linked(false);
            }
            *t == me
        };
        // The older one hears why, or both would come back by turns and throw each other out.
        let _ = w.close((!newest).then(|| CloseFrame { code: TAKEN.into(), reason: "".into() }));
        // Read to the end: with words of the phone left unread, it may never get the reason.
        let end = Instant::now() + Duration::from_secs(1);
        while Instant::now() < end && w.read().map_or_else(|e| waits(&e), |_| true) {}
        r
    }

    fn talk(&self, w: &mut WebSocket<TcpStream>, me: u64) -> Result<()> {
        let mut last: Option<Told> = None;
        let mut sent = Instant::now();
        let (mut heard, mut asked) = (sent, sent);
        let mut aspect = 0.0;
        while !self.quit.load(Ordering::Relaxed) && *self.turn.lock().unwrap() == me {
            match w.read() {
                Ok(Message::Close(_)) => return Ok(()),
                Ok(m) => {
                    heard = Instant::now();
                    if let Some(s) = m.to_text().ok().filter(|_| m.is_text()).and_then(|t| serde_json::from_str::<Said>(t).ok()) {
                        if s.got == Some(true) {
                            self.tap.lock().unwrap().want = true;
                        }
                        self.desk.said(s);
                    }
                }
                Err(e) if waits(&e) && heard.elapsed() < SILENT => {}
                Err(_) => return Ok(()),
            }
            // A phone whose battery died says no goodbye. One that lives answers this by itself.
            if asked.elapsed() > Duration::from_secs(2) {
                asked = Instant::now();
                w.send(Message::Ping(Default::default()))?;
            }
            let pic = self.tap.lock().unwrap().picture.take();
            if let Some(p) = pic {
                aspect = p.w as f32 / p.h.max(1) as f32;
                w.send(Message::Binary(crate::jpeg::encode(&p.px, p.w, p.h, 72)?.into()))?;
            }
            let now = Told { aspect, ..self.desk.told() };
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
    use std::sync::atomic::AtomicU64;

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
            let (a, b) = heading(&sides(held(y, p)).unwrap(), EDGES[0]);
            assert!(wrap(a - y).abs() < 0.01 && (b - p).abs() < 0.01, "{y} {p}: {a} {b}");
        }
        assert_eq!(sides([0.0; 4]), None);
        assert_eq!(sides([f32::NAN, 0.0, 0.0, 1.0]), None);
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
    fn a_phone_turned_past_straight_up_goes_over_the_top() {
        // Held upright and sideways, right through the highest point and a little beside it.
        for (roll, beside) in [(0.0, 0.0), (0.0, 4.0), (0.0, -8.0), (90.0, 0.0), (90.0, 5.0), (-90.0, 0.0)] {
            let mut s = Steer { aim: true, ..Default::default() };
            s.from(Camera { yaw: 30.0, pitch: 20.0, fov: 80.0, ..Default::default() });
            let mut last = s.cam;
            for p in (20..=150).step_by(2) {
                let q = mul(q([0.0, 1.0, 0.0], beside), mul(held(0.0, p as f32), q([0.0, 0.0, 1.0], roll)));
                s.apply(&Said { q: Some(q), ..Default::default() });
                let c = s.cam;
                assert!(wrap(c.yaw - last.yaw).abs() < 6.0 && (c.pitch - last.pitch).abs() < 6.0, "{roll} {beside} at {p}: {last:?} {c:?}");
                last = c;
            }
            assert!((last.pitch - 150.0).abs() < 10.0 && wrap(last.yaw - 30.0).abs() < 20.0, "{roll} {beside}: {last:?}");
        }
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
            Told { open: true, playing: false, recording: false, aim: true, rate: 0.5, t: 1.0, duration: 4.0, aspect: 0.0 }
        }
        fn linked(&self, on: bool) {
            self.1.fetch_add(if on { 1 } else { 100 }, Ordering::SeqCst);
        }
    }

    fn local(r: &Remote) -> (String, String) {
        let url = r.ways().remove(0).url;
        let (host, key) = url.strip_prefix("http://").unwrap().split_once('/').unwrap();
        (format!("127.0.0.1:{}", host.split_once(':').unwrap().1), key.to_string())
    }

    #[test]
    fn wrong_key_is_rejected() {
        let d = Arc::new(Pretend(Default::default(), AtomicU64::new(0)));
        let r = Remote::start(d.clone(), Default::default()).unwrap();
        let (host, key) = local(&r);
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
        let (host, key) = local(&r);
        let (mut w, _) = tungstenite::connect(format!("ws://{host}/ws/{key}")).unwrap();
        w.send(Message::Text(r#"{"q":[0,0,0,1],"drag":[0.5,0],"nonsense":1}"#.into())).unwrap();
        w.send(Message::Text("not json".into())).unwrap();
        w.send(Message::Text(r#"{"record":true}"#.into())).unwrap();
        tap.lock().unwrap().picture = Some(crate::jpeg::Rgb { w: 32, h: 16, px: vec![90; 32 * 16 * 3] });
        let (mut told, mut pic) = (false, false);
        while !told || !pic {
            match w.read().unwrap() {
                // The picture's shape comes with it, so a finger can move exactly as much.
                Message::Text(t) => told = t.contains(r#""rate":0.5"#) && (!pic || t.contains(r#""aspect":2.0"#)),
                Message::Binary(b) => pic = crate::jpeg::decode(&b).unwrap().w == 32,
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(100));
        let s = d.0.lock().unwrap().clone();
        assert_eq!((s.len(), s[0].drag, s[1].record), (2, Some([0.5, 0.0]), Some(true)));
        // A newer phone takes over, and closing the app ends the link.
        let (mut w2, _) = tungstenite::connect(format!("ws://{host}/ws/{key}")).unwrap();
        // The older one hears why, so it does not come back by itself and throw the newer one out.
        let why = std::iter::from_fn(|| w.read().ok()).find_map(|m| if let Message::Close(c) = m { c } else { None });
        assert_eq!(why.map(|c| u16::from(c.code)), Some(4000));
        assert!(w2.read().is_ok());
        drop(r);
        while w2.read().is_ok() {}
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(d.1.load(Ordering::SeqCst), 102);
    }

    #[test]
    fn the_code_leads_to_a_network_the_phone_can_be_on() {
        let card = |name: &str, kind, ip: [u8; 4]| Card { name: name.into(), kind, ip: ip.into() };
        let wifi = card("Wi-Fi", Kind::Wifi, [192, 168, 1, 20]);
        let vpn = card("tun0", Kind::Tunnel, [10, 8, 0, 2]);
        let made = card("vEthernet (WSL)", Kind::Made, [172, 20, 0, 1]);
        let cable = card("Ethernet", Kind::Cable, [10, 0, 0, 7]);
        // The VPN takes everything this computer sends, but no phone is on it.
        assert_eq!(reachable(vec![made.clone(), vpn.clone(), wifi.clone()], Some(vpn.ip)), [wifi.clone()]);
        // The one it uses itself comes first, and the others can still be chosen.
        assert_eq!(reachable(vec![wifi.clone(), cable.clone()], Some(cable.ip)), [cable.clone(), wifi.clone()]);
        assert_eq!(reachable(vec![cable.clone(), wifi.clone()], None), [wifi, cable]);
        // On a computer that runs others, its own card can be a made one.
        assert_eq!(reachable(vec![made.clone()], Some(made.ip)), [made.clone()]);
        // No network, or none that gave it an address.
        let alone = [card("Loopback", Kind::Cable, [127, 0, 0, 1]), card("Wi-Fi", Kind::Wifi, [169, 254, 3, 4]), made];
        assert_eq!(reachable(alone.to_vec(), None), []);
        assert_eq!(reachable(vec![], None), []);
    }

    /// Whatever this computer is connected to, listing it works.
    #[cfg(not(target_os = "android"))]
    #[test]
    fn the_networks_of_this_computer_can_be_listed() {
        let all = cards();
        eprintln!("{all:?}, usually {:?}: {:?}", usual(), reachable(all.clone(), usual()));
        assert!(all.iter().all(|c| !c.name.is_empty() && !c.ip.is_loopback()));
        assert!(is_tunnel("tun0") && is_tunnel("utun3") && is_tunnel("TAP-Windows Adapter V9") && is_tunnel("NordLynx") && is_tunnel("ProtonVPN"));
        assert!(!is_tunnel("Wi-Fi") && !is_tunnel("eth0") && !is_tunnel("Ethernet 2") && !is_tunnel("wlp2s0") && !is_tunnel("en0"));
    }

    #[test]
    fn a_phone_that_does_not_answer_is_let_go() {
        let start = || {
            let d = Arc::new(Pretend(Default::default(), AtomicU64::new(0)));
            let r = Remote::start(d.clone(), Default::default()).unwrap();
            let (host, key) = local(&r);
            (d, tungstenite::connect(format!("ws://{host}/ws/{key}")).unwrap().0, r)
        };
        // One lost its battery. The other is well, but its user does nothing.
        let ((dead, w, _r), (well, mut quiet, _q)) = (start(), start());
        if let tungstenite::stream::MaybeTlsStream::Plain(s) = quiet.get_ref() {
            s.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
        }
        let begun = Instant::now();
        while dead.1.load(Ordering::SeqCst) < 100 {
            assert!(begun.elapsed() < Duration::from_secs(11), "still counted as linked");
            let _ = quiet.read();
        }
        assert_eq!(well.1.load(Ordering::SeqCst), 1);
        drop(w);
    }

    #[test]
    fn the_page_says_when_the_app_is_not_there() {
        let page = include_str!("remote.html");
        let back = page.split("S.browser_fallback_url=").nth(1).unwrap().split(';').next().unwrap();
        assert!(back.contains("#noapp"), "{back}");
    }

    #[test]
    fn its_own_code_can_be_read_by_a_camera() {
        let r = Remote::start(Arc::new(Pretend(Default::default(), AtomicU64::new(0))), Default::default()).unwrap();
        let way = r.ways().remove(0);
        let q = way.qr;
        let (k, edge) = (6, 4);
        let side = (q.len() + 2 * edge) * k;
        let px: Vec<u8> = (0..side * side)
            .map(|i| {
                let at = |v: usize| (v / k).checked_sub(edge);
                let dark = at(i % side).zip(at(i / side)).is_some_and(|(x, y)| q.get(y).and_then(|r| r.get(x)).copied().unwrap_or(false));
                if dark { 30 } else { 220 }
            })
            .collect();
        assert_eq!(read_qr(&px, side, side, side).as_deref(), Some(way.url.as_str()));
        assert_eq!(read_qr(&px[..100], side, side, side), None);
        assert_eq!(read_qr(&vec![128; 10_000], 100, 100, 100), None);
    }
}
