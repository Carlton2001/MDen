//! Startup and memory measurement for `mden --perf <file.md>`, run by `scripts/perf.ps1`.

use std::{
    io::Write,
    time::{Duration, SystemTime},
};

use gpui::{App, Window};

/// Delay after the first frame, so that background loading counts in the peak memory.
const SETTLE: Duration = Duration::from_secs(1);

/// Prints the time from process creation to the end of the next frame, then the peak memory
/// after `SETTLE`, and exits.
pub fn measure_next_frame(window: &Window) {
    window.on_next_frame(|_, cx: &mut App| {
        // Foreground tasks run after the frame callback, so once this frame is presented.
        cx.spawn(async move |cx| {
            let startup = process_start().and_then(|start| start.elapsed().ok());
            cx.background_executor().timer(SETTLE).await;
            let mut output = std::io::stdout().lock();
            if let Some(startup) = startup {
                let _ = writeln!(output, "startup_ms = {:.1}", startup.as_secs_f64() * 1e3);
            }
            if let Some(peak) = peak_memory() {
                let _ = writeln!(output, "peak_memory_mb = {:.1}", peak as f64 / 1e6);
            }
            let _ = output.flush();
            std::process::exit(0);
        })
        .detach();
    });
}

#[cfg(windows)]
fn process_start() -> Option<SystemTime> {
    use windows_sys::Win32::{
        Foundation::FILETIME,
        System::Threading::{GetCurrentProcess, GetProcessTimes},
    };
    // FILETIME counts 100 ns intervals since 1601-01-01.
    const UNIX_EPOCH_SECONDS: u64 = 11_644_473_600;
    let mut times = [FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    }; 4];
    let [creation, exit, kernel, user] = &mut times;
    // SAFETY: the pseudo handle is always valid and the pointers refer to live FILETIMEs.
    if unsafe { GetProcessTimes(GetCurrentProcess(), creation, exit, kernel, user) } == 0 {
        return None;
    }
    let ticks = (u64::from(creation.dwHighDateTime) << 32) | u64::from(creation.dwLowDateTime);
    let since_unix =
        Duration::from_nanos(ticks * 100).checked_sub(Duration::from_secs(UNIX_EPOCH_SECONDS))?;
    Some(SystemTime::UNIX_EPOCH + since_unix)
}

#[cfg(windows)]
fn peak_memory() -> Option<u64> {
    use windows_sys::Win32::System::{
        ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        Threading::GetCurrentProcess,
    };
    // SAFETY: PROCESS_MEMORY_COUNTERS is plain data, valid when zeroed.
    let mut counters: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
    let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    counters.cb = size;
    // SAFETY: the pseudo handle is always valid and `counters` is `size` bytes long.
    (unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size) } != 0)
        .then_some(counters.PeakWorkingSetSize as u64)
}

/// Linux records the start in clock ticks since boot, so the measure is precise to 10 ms.
#[cfg(target_os = "linux")]
fn process_start() -> Option<SystemTime> {
    // USER_HZ, fixed at 100 on the architectures MDen supports.
    const TICKS_PER_SECOND: u64 = 100;
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    // The command name may contain spaces: the fields resume after its closing parenthesis.
    let start_ticks: u64 = stat
        .rsplit_once(')')?
        .1
        .split_whitespace()
        .nth(19)?
        .parse()
        .ok()?;
    let uptime = std::fs::read_to_string("/proc/uptime").ok()?;
    let uptime: f64 = uptime.split_whitespace().next()?.parse().ok()?;
    let age = Duration::from_secs_f64(uptime)
        .checked_sub(Duration::from_millis(start_ticks * 1000 / TICKS_PER_SECOND))?;
    SystemTime::now().checked_sub(age)
}

#[cfg(target_os = "linux")]
fn peak_memory() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let kilobytes = status
        .lines()
        .find_map(|line| line.strip_prefix("VmHWM:"))?
        .trim()
        .strip_suffix("kB")?
        .trim()
        .parse::<u64>()
        .ok()?;
    Some(kilobytes * 1024)
}
