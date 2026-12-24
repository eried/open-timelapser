//! Keeps the computer from falling asleep by itself while something long is being made. The screen
//! may still go dark. On a phone a service of the app does this.

use std::marker::PhantomData;

/// The computer stays awake for as long as this is kept. Windows wants it given back on the same thread.
pub struct Awake {
    #[cfg(target_os = "macos")]
    _on: crate::mac::Activity,
    #[cfg(target_os = "linux")]
    on: Option<std::process::Child>,
    _here: PhantomData<*const ()>,
}

impl Awake {
    pub fn now() -> Awake {
        #[cfg(windows)]
        {
            use windows::Win32::System::Power::{SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED};
            unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
        }
        Awake {
            #[cfg(target_os = "macos")]
            _on: crate::mac::Activity::begin(),
            #[cfg(target_os = "linux")]
            on: hold(),
            _here: PhantomData,
        }
    }
}

/// Asks the system to stay awake until `cat` has nothing more to read, so also should the app die.
/// A system that knows no such request goes its own way.
#[cfg(target_os = "linux")]
fn hold() -> Option<std::process::Child> {
    use std::process::{Command, Stdio};
    let mut c = Command::new("systemd-inhibit");
    c.args(["--what=idle:sleep", "--who=Open Timelapser", "--why=Something long is being made", "cat"]);
    c.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok()
}

impl Drop for Awake {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            use windows::Win32::System::Power::{SetThreadExecutionState, ES_CONTINUOUS};
            SetThreadExecutionState(ES_CONTINUOUS);
        }
        #[cfg(target_os = "linux")]
        if let Some(c) = &mut self.on {
            drop(c.stdin.take());
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn the_computer_is_kept_awake_only_meanwhile() {
        use windows::Win32::System::Power::{SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED};
        // Setting it gives what was set before.
        let asked = || unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) }.contains(ES_SYSTEM_REQUIRED);
        let a = Awake::now();
        assert!(asked());
        drop(a);
        assert!(!asked());
        unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn nothing_is_left_running() {
        let a = Awake::now();
        // Not every system has it.
        let Some(id) = a.on.as_ref().map(|c| c.id()) else { return };
        assert!(std::path::Path::new(&format!("/proc/{id}")).exists());
        drop(a);
        assert!(!std::path::Path::new(&format!("/proc/{id}")).exists());
    }

    #[test]
    fn it_never_holds_up_the_work() {
        let t = std::time::Instant::now();
        drop(Awake::now());
        assert!(t.elapsed() < std::time::Duration::from_secs(5), "{:?}", t.elapsed());
    }
}
