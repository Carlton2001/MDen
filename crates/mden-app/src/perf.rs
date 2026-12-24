//! Measurements for `mden --perf*`, run by `scripts/perf.ps1`: startup and memory, typing
//! latency and scrolling frame times. Each input is dispatched at the start of a frame, and its
//! time runs until that frame is presented: it covers MDen's work, not the system's input
//! delivery nor the compositor.

use std::{
    io::Write,
    time::{Duration, Instant, SystemTime},
};

use gpui::{
    AnyWindowHandle, App, AsyncApp, Keystroke, PlatformInput, ScrollDelta, ScrollEvent, WeakEntity,
    Window, point, px,
};
use mden_ui::Workspace;

/// Delay after the first frame, so that background loading counts in the peak memory.
const SETTLE: Duration = Duration::from_secs(1);
/// Keystrokes or scroll steps before the measured ones, to warm caches.
const WARM_UP: usize = 10;
const KEYSTROKES: usize = 100;
/// A steady typist's pace, which lets background analyses run between keystrokes.
const TYPING_INTERVAL: Duration = Duration::from_millis(100);
/// Where to type: a row of a table in the fixtures. The time varies with the block edited, so
/// that the baseline only holds for this one.
const LINE: usize = 1250;
const SCROLL_FRAMES: usize = 300;
/// A trackpad's scroll per frame.
const SCROLL_STEP: f32 = 40.;

#[derive(Clone, Copy)]
pub enum Scenario {
    /// Time to the first frame and peak memory.
    Startup,
    /// Latency of keystrokes typed in Source.
    Typing,
    /// Frame times while scrolling the Reader.
    Scroll,
}

/// Measures `scenario` once the first frame is presented, prints the results and exits.
pub fn run(scenario: Scenario, window: &Window, workspace: WeakEntity<Workspace>) {
    window.on_next_frame(move |window, cx: &mut App| {
        let handle = window.window_handle();
        // Foreground tasks run after the frame callback, so once this frame is presented.
        cx.spawn(async move |cx| {
            let startup = process_start().and_then(|start| start.elapsed().ok());
            let result = match scenario {
                Scenario::Startup => {
                    cx.background_executor().timer(SETTLE).await;
                    Ok(vec![
                        ("startup_ms", startup.map(milliseconds)),
                        (
                            "peak_memory_mb",
                            peak_memory().map(|peak| peak as f64 / 1e6),
                        ),
                    ])
                }
                Scenario::Typing => typing(handle, &workspace, cx).await,
                Scenario::Scroll => scroll(handle, &workspace, cx).await,
            };
            let mut output = std::io::stdout().lock();
            let code = match result {
                Ok(values) => {
                    for (key, value) in values {
                        if let Some(value) = value {
                            let _ = writeln!(output, "{key} = {value:.2}");
                        }
                    }
                    0
                }
                Err(error) => {
                    let _ = writeln!(std::io::stderr(), "mden --perf: {error}");
                    1
                }
            };
            let _ = output.flush();
            std::process::exit(code);
        })
        .detach();
    });
}

type Values = Vec<(&'static str, Option<f64>)>;

async fn typing(
    handle: AnyWindowHandle,
    workspace: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
) -> Result<Values, String> {
    frame(handle, cx, keystroke("ctrl-1")).await?;
    let editor = workspace.clone();
    frame(handle, cx, move |window, cx| {
        let _ = editor.update(cx, |workspace, cx| workspace.edit_line(LINE, window, cx));
    })
    .await?;
    let before = workspace
        .read_with(cx, |workspace, cx| workspace.active_revision(cx))
        .map_err(|error| error.to_string())?;
    let mut samples = Vec::with_capacity(KEYSTROKES);
    for index in 0..WARM_UP + KEYSTROKES {
        cx.background_executor().timer(TYPING_INTERVAL).await;
        let latency = frame(handle, cx, keystroke("x")).await?;
        if index >= WARM_UP {
            samples.push(latency);
        }
    }
    let after = workspace
        .read_with(cx, |workspace, cx| workspace.active_revision(cx))
        .map_err(|error| error.to_string())?;
    if after < before + (WARM_UP + KEYSTROKES) as u64 {
        return Err(format!(
            "the keystrokes did not edit the document ({before} to {after})"
        ));
    }
    Ok(summary("typing", samples))
}

async fn scroll(
    handle: AnyWindowHandle,
    workspace: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
) -> Result<Values, String> {
    let top = |cx: &mut AsyncApp| {
        workspace
            .read_with(cx, |workspace, _| workspace.reader_top_block())
            .map_err(|error| error.to_string())
    };
    let before = top(cx)?;
    let mut samples = Vec::with_capacity(SCROLL_FRAMES);
    for index in 0..WARM_UP + SCROLL_FRAMES {
        let time = frame(handle, cx, |window: &mut Window, cx: &mut App| {
            let size = window.viewport_size();
            window.dispatch_event(
                PlatformInput::Scroll(ScrollEvent {
                    position: point(size.width / 2., size.height / 2.),
                    delta: ScrollDelta::Pixels(point(px(0.), px(-SCROLL_STEP))),
                    ..Default::default()
                }),
                cx,
            );
        })
        .await?;
        if index >= WARM_UP {
            samples.push(time);
        }
    }
    let after = top(cx)?;
    if after <= before {
        return Err(format!(
            "the Reader did not scroll (block {before} to {after})"
        ));
    }
    Ok(summary("scroll", samples))
}

fn keystroke(text: &'static str) -> impl FnOnce(&mut Window, &mut App) + 'static {
    move |window, cx| {
        if let Ok(keystroke) = Keystroke::parse(text) {
            window.dispatch_keystroke(keystroke, cx);
        }
    }
}

/// Runs `input` at the start of the next frame and returns the time until that frame is presented.
async fn frame(
    handle: AnyWindowHandle,
    cx: &mut AsyncApp,
    input: impl FnOnce(&mut Window, &mut App) + 'static,
) -> Result<Duration, String> {
    let (sender, receiver) = async_channel::bounded(1);
    handle
        .update(cx, |_, window, _| {
            window.on_next_frame(move |window, cx| {
                let start = Instant::now();
                input(window, cx);
                cx.spawn(async move |_| sender.send(start.elapsed()).await)
                    .detach();
            });
        })
        .map_err(|error| error.to_string())?;
    receiver.recv().await.map_err(|error| error.to_string())
}

fn summary(name: &'static str, mut samples: Vec<Duration>) -> Values {
    samples.sort_unstable();
    let at = |rank: usize| samples.get((samples.len() * rank).div_ceil(100).saturating_sub(1));
    let (median, p95) = (at(50).copied(), at(95).copied());
    let key = |suffix| -> &'static str { Box::leak(format!("{name}_{suffix}").into_boxed_str()) };
    vec![
        (key("median_ms"), median.map(milliseconds)),
        (key("p95_ms"), p95.map(milliseconds)),
    ]
}

fn milliseconds(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1e3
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
