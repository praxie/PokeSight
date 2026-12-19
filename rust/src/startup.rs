//! How long the start took, shown in Settings so a slow start can be told apart: Windows loading the exe (and its
//! virus scanner checking it) happens before `main`; PokeSight's own part runs from `main` to the first frame.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

static MAIN: OnceLock<(Instant, Option<Duration>)> = OnceLock::new();
static SHOWN: OnceLock<StartupTimes> = OnceLock::new();

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StartupTimes {
    /// From the process's creation to `main`: loading the exe and its libraries (Windows only).
    pub before_main: Option<Duration>,
    /// From `main` to the first frame on screen.
    pub app: Duration,
}

/// Call first thing in `main`.
pub fn mark_main() {
    MAIN.get_or_init(|| (Instant::now(), since_process_start()));
}

/// Call on every frame; only the first one counts.
pub fn mark_shown() {
    if SHOWN.get().is_none()
        && let Some((main, before_main)) = MAIN.get()
    {
        let times = StartupTimes { before_main: *before_main, app: main.elapsed() };
        log::info!("Started: {times:?}");
        let _ = SHOWN.set(times);
    }
}

pub fn times() -> Option<StartupTimes> {
    SHOWN.get().copied()
}

#[cfg(windows)]
fn since_process_start() -> Option<Duration> {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut created, mut exited, mut kernel, mut user, mut now) = (zero, zero, zero, zero, zero);
    // SAFETY: the pseudo handle of the own process needs no closing; all pointers are to live locals.
    unsafe {
        if GetProcessTimes(GetCurrentProcess(), &mut created, &mut exited, &mut kernel, &mut user) == 0 {
            return None;
        }
        GetSystemTimeAsFileTime(&mut now);
    }
    let ticks = |f: FILETIME| ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64; // 100 ns each
    ticks(now).checked_sub(ticks(created)).map(|t| Duration::from_nanos(t * 100))
}

#[cfg(not(windows))]
fn since_process_start() -> Option<Duration> {
    None
}
