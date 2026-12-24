//! A video file being made on a thread of its own, so drawing never waits for the disk, and nobody
//! waits for ever for an encoder that hangs.

use super::{fitting, Breaker, Opener, Spec};
use anyhow::{anyhow, bail, Context, Result};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{channel, sync_channel, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A finished picture as NV12, and the sound that is handed over with it.
pub type Piece = (Vec<u8>, Vec<i16>);

/// An encoder that takes no picture for this long has hung.
const HUNG: Duration = Duration::from_secs(120);
/// What an encoder gets to put its file away when the video is not wanted any more.
const PATIENCE: Duration = Duration::from_millis(1500);

pub struct Making<'a> {
    to: Option<SyncSender<Piece>>,
    opened: Receiver<(Spec, Option<Breaker>)>,
    breaker: Option<Breaker>,
    /// The seconds the encoder worked, or why it failed.
    end: Receiver<Result<f64>>,
    done: Arc<AtomicU64>,
    total: u64,
    quit: Arc<AtomicBool>,
    cancel: &'a AtomicBool,
}

impl<'a> Making<'a> {
    /// Begins with the first of `tries` that works, for `total` pictures. The sound comes `lead`
    /// pictures ahead. `last` is what remains to be done with the complete file.
    pub fn begin(tries: Vec<Spec>, path: PathBuf, open: Opener, total: u64, lead: u64, last: impl FnOnce(&Path, &AtomicBool) -> Result<()> + Send + 'static, cancel: &'a AtomicBool) -> Making<'a> {
        let (to, from) = sync_channel::<Piece>(3);
        let (tell, opened) = channel();
        let (ended, end) = channel();
        let (done, quit): (Arc<AtomicU64>, Arc<AtomicBool>) = Default::default();
        let (d, q) = (done.clone(), quit.clone());
        std::thread::spawn(move || {
            let work = || -> Result<f64> {
                let (spec, mut e) = fitting(&tries, &path, open, &q)?;
                let _ = tell.send((spec, e.breaker()));
                let (mut n, mut spent) = (0, Duration::ZERO);
                for (picture, sound) in from {
                    if q.load(Relaxed) {
                        bail!("cancelled");
                    }
                    let t = Instant::now();
                    e.picture(&picture, n)?;
                    spent += t.elapsed();
                    if !sound.is_empty() {
                        e.sound(&sound)?;
                    }
                    if n + lead + 1 == total.max(lead + 1) {
                        e.sound_ends()?;
                    }
                    n += 1;
                    d.store(n, Relaxed);
                }
                // Cut short, so it is not worth finishing.
                if n < total || q.load(Relaxed) {
                    bail!("cancelled");
                }
                let t = Instant::now();
                e.finish()?;
                last(&path, &q)?;
                Ok((spent + t.elapsed()).as_secs_f64())
            };
            let r = catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|_| Err(anyhow!("The encoder stopped unexpectedly.")));
            // By now everybody else may long have given up on it.
            if r.is_err() || q.load(Relaxed) {
                let _ = std::fs::remove_file(&path);
            }
            let _ = ended.send(r);
        });
        Making { to: Some(to), opened, breaker: None, end, done, total, quit, cancel }
    }

    /// Pictures coded so far.
    pub fn done(&self) -> u64 {
        self.done.load(Relaxed)
    }

    /// The size and kind of the file, once it is open.
    pub fn spec(&mut self) -> Result<Spec> {
        let r = self.until(|| match self.opened.try_recv() {
            Ok(v) => Some(Ok(v)),
            Err(_) => self.end.try_recv().ok().map(|r| Err(why(r))),
        });
        let (spec, breaker) = r??;
        self.breaker = breaker;
        Ok(spec)
    }

    /// Hands over the next picture. Waits while three are on their way.
    pub fn send(&self, piece: Piece) -> Result<()> {
        let to = self.to.as_ref().context("the video has already ended")?;
        let mut piece = Some(piece);
        let gone = self.until(|| match to.try_send(piece.take().unwrap()) {
            Ok(()) => Some(false),
            Err(TrySendError::Disconnected(_)) => Some(true),
            Err(TrySendError::Full(p)) => {
                piece = Some(p);
                None
            }
        })?;
        if gone {
            return Err(why(self.until(|| self.end.try_recv().ok())?));
        }
        Ok(())
    }

    /// After the last picture: waits until the file is complete. `each` hears how many are coded.
    /// Gives the seconds the encoder worked.
    pub fn finish(mut self, each: &mut dyn FnMut(u64)) -> Result<f64> {
        self.to = None;
        self.until(|| {
            each(self.done());
            self.end.try_recv().ok()
        })?
    }

    /// Waits for what `f` is after, unless the user cancels or the encoder has hung.
    fn until<T>(&self, mut f: impl FnMut() -> Option<T>) -> Result<T> {
        let (mut since, mut seen) = (Instant::now(), self.done());
        loop {
            if let Some(v) = f() {
                return Ok(v);
            }
            if self.cancel.load(Relaxed) {
                bail!("cancelled");
            }
            let done = self.done();
            if done != seen {
                (since, seen) = (Instant::now(), done);
            }
            // With all pictures in, putting a long video in order may take its time.
            if done < self.total && since.elapsed() > HUNG {
                bail!("The video encoder stopped answering. Starting the computer again may help.");
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

fn why(r: Result<f64>) -> anyhow::Error {
    r.err().unwrap_or_else(|| anyhow!("The encoder stopped early."))
}

impl Drop for Making<'_> {
    /// Waits a moment for the encoder to close its file. One that hangs is left behind, and takes
    /// the file away should it ever come back.
    fn drop(&mut self) {
        self.quit.store(true, Relaxed);
        self.to = None;
        if matches!(self.end.recv_timeout(PATIENCE), Err(RecvTimeoutError::Timeout)) {
            if let Some(stop) = self.breaker.take().or_else(|| self.opened.try_recv().ok()?.1) {
                stop();
                let _ = self.end.recv_timeout(PATIENCE);
            }
        }
    }
}
