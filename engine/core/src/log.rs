//! What went wrong, written to `log.txt` in the library, for anybody who asks for help and wants
//! to send it along. The app sends it nowhere, and it does not say who they are.

use serde_json::Value;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, Once, TryLockError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

static AT: Mutex<Option<PathBuf>> = Mutex::new(None);

/// The longest it gets. Then its older half goes.
const MOST: u64 = 1 << 20;

/// From now on crashes are written down, in this folder.
pub fn begin(folder: &Path) {
    *AT.lock().unwrap_or_else(|e| e.into_inner()) = Some(folder.join("log.txt"));
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |p| {
            let t = std::thread::current();
            note(&format!("Crash in {}: {p}\n{}", t.name().unwrap_or("background work"), std::backtrace::Backtrace::force_capture()));
            before(p);
        }));
    });
}

/// Writes down news of something that went wrong.
pub fn event(v: &Value) {
    if v["event"] == "trouble" || v["state"] == "failed" {
        let said = |k: &str| v[k].as_str().unwrap_or_default();
        note(format!("{}: {} {}", said("event"), said("message"), said("detail")).trim_end());
    }
}

/// Adds something, with the time on this computer's clock.
pub fn note(text: &str) {
    let mine = |_| match AT.try_lock() {
        Ok(g) => Some(g),
        Err(TryLockError::Poisoned(e)) => Some(e.into_inner()),
        Err(_) => {
            std::thread::sleep(Duration::from_millis(5));
            None
        }
    };
    // A crash in the middle of this comes here again, and must not wait for itself.
    let Some(g) = (0..20).find_map(mine) else { return };
    let Some(at) = g.as_ref() else { return };
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
    let text: String = nameless(text).chars().take(MOST as usize / 8).collect();
    let line = format!("{}  {text}\n", crate::overlay::format("yyyy-MM-dd HH:mm:ss", crate::catalog::on_the_wall(now)));
    if std::fs::metadata(at).is_ok_and(|m| m.len() + line.len() as u64 > MOST) {
        let old = std::fs::read(at).unwrap_or_default();
        let half = old.len() / 2;
        let from = old[half..].iter().position(|c| *c == b'\n').map_or(old.len(), |k| half + k + 1);
        let _ = std::fs::write(at, &old[from..]);
    }
    let _ = at.parent().map(std::fs::create_dir_all);
    if let Ok(mut f) = std::fs::File::options().create(true).append(true).open(at) {
        let _ = f.write_all(line.as_bytes());
    }
}

/// Without the name of whoever uses this computer, which is in the path of nearly every photo.
fn nameless(text: &str) -> String {
    let homes = ["USERPROFILE", "HOME"].into_iter().filter_map(|k| std::env::var(k).ok());
    homes.fold(text.to_string(), |t, home| hide(&t, &home))
}

/// Writes the folder `home` as ~, however its slashes are written.
fn hide(text: &str, home: &str) -> String {
    let home = home.trim_end_matches(['/', '\\']);
    let Some(name) = home.rsplit(['/', '\\']).next().filter(|n| n.len() < home.len() && !n.is_empty()) else { return text.into() };
    let mut out = text.to_string();
    // Drives that are plugged in carry the name too, on Linux.
    let drives = format!("/media/{name}/");
    for (what, with) in [(home, "~"), (&home.replace('\\', "\\\\"), "~"), (&home.replace('\\', "/"), "~"), (&drives, "/media/~/")] {
        let low = what.to_ascii_lowercase();
        let mut from = 0;
        while let Some(k) = out[from..].to_ascii_lowercase().find(&low) {
            let end = from + k + what.len();
            // Longer, it is somebody else's.
            if !what.ends_with('/') && out[end..].starts_with(|c: char| c.is_alphanumeric() || "-_".contains(c)) {
                from = end;
                continue;
            }
            out.replace_range(from + k..end, with);
            from += k + with.len();
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn crashes_and_trouble_are_written_down() {
        let d = tempfile::tempdir().unwrap();
        let lib = d.path().join("library");
        begin(&lib);
        std::thread::Builder::new().name("somewhere".into()).spawn(|| panic!("made up, number {}", 40 + 2)).unwrap().join().unwrap_err();
        event(&json!({"event": "trouble", "message": "The drive is full."}));
        event(&json!({"event": "export", "state": "failed", "message": "The disk was taken out."}));
        event(&json!({"event": "export", "state": "done", "message": "nothing to see"}));
        let read = || std::fs::read_to_string(lib.join("log.txt")).unwrap();
        let t = read();
        for part in ["Crash in somewhere", "made up, number 42", "log.rs", "trouble: The drive is full.", "export: The disk was taken out."] {
            assert!(t.contains(part), "{part} is missing in {t}");
        }
        assert!(!t.contains("nothing to see"));
        // The time comes first.
        assert!(t.len() > 19 && t[..4].parse::<u32>().is_ok_and(|y| y > 2024) && t.as_bytes()[13] == b':', "{}", &t[..30]);
        // It never grows past a megabyte, and what is new stays.
        for k in 0..40 {
            note(&format!("entry {k} {}", "x".repeat(60_000)));
        }
        assert!(read().len() <= MOST as usize && read().contains("entry 39 "));
        // Other tests crash on purpose.
        *AT.lock().unwrap() = None;
    }

    #[test]
    fn nobody_is_named() {
        let t = r#"C:\Users\Ada L\Pictures\a.jpg "c:\\users\\ada l\\b" C:/Users/Ada L/c /run/media/Ada L/card/d D:\e"#;
        assert_eq!(hide(t, r"C:\Users\Ada L"), r#"~\Pictures\a.jpg "~\\b" ~/c /run/media/~/card/d D:\e"#);
        assert_eq!(hide("/home/ada/x /home/adam/y /home/ada", "/home/ada/"), "~/x /home/adam/y ~");
        // A home that is no folder of its own hides nothing.
        for h in ["/", "", "C:\\"] {
            assert_eq!(hide("/a/b C:\\c", h), "/a/b C:\\c");
        }
    }
}
