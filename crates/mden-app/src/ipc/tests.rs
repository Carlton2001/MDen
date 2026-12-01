use std::{
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use super::{Request, platform::Endpoint, start_at};

const ENDPOINT: &str = "MDEN_TEST_ENDPOINT";
const INPUT: &str = "MDEN_TEST_INPUT";
const WAIT: Duration = Duration::from_secs(8);

#[test]
fn ipc_child() -> io::Result<()> {
    let Some(directory) = env::var_os(ENDPOINT).map(PathBuf::from) else {
        return Ok(());
    };
    let endpoint = Endpoint::for_test(&directory)?;
    let request = Request::new(
        env::var_os(INPUT).map(PathBuf::from),
        Some("launch-token".into()),
    )?;
    if let Some((_lifetime, events)) = start_at(&endpoint, &request)? {
        let mut log = fs::File::create(directory.join(std::process::id().to_string()))?;
        report(&mut log, &request)?;
        while let Ok(request) = events.recv_blocking() {
            report(&mut log, &request)?;
        }
    }
    Ok(())
}

fn report(output: &mut fs::File, request: &Request) -> io::Result<()> {
    if let Some(path) = &request.path {
        writeln!(
            output,
            "{}|{}",
            path.display(),
            request.token.as_deref().unwrap_or_default()
        )?;
    }
    Ok(())
}

#[test]
fn forwards_concurrent_relative_paths_and_recovers_after_a_crash() -> io::Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let sender = root.join("sender");
    fs::create_dir(&sender)?;
    let names = ["élan.md", "第二.md", "with spaces.md"];
    let mut processes = Vec::new();
    for name in names {
        processes.push(launch(root, &sender, name)?);
    }
    let primary = wait_for(|| {
        let mut primary = None;
        for (index, process) in processes.iter_mut().enumerate() {
            if let Some(status) = process.0.try_wait()? {
                assert!(status.success(), "secondary failed: {status}");
            } else if primary.replace(index).is_some() {
                return Ok(None);
            }
        }
        Ok(primary)
    })?;
    let log_path = root.join(processes[primary].0.id().to_string());
    wait_for(|| {
        let log = read_log(&log_path)?;
        Ok(names
            .iter()
            .all(|name| {
                log.lines()
                    .any(|entry| entry == format!("{}|launch-token", sender.join(name).display()))
            })
            .then_some(()))
    })?;
    processes[primary].0.kill()?;
    processes[primary].0.wait()?;

    let mut restarted = launch(root, &sender, "restarted.md")?;
    let log_path = root.join(restarted.0.id().to_string());
    wait_for(|| {
        let log = read_log(&log_path)?;
        Ok(log.contains("restarted.md|launch-token").then_some(()))
    })?;
    let mut forwarded = launch(root, &sender, "after crash.md")?;
    wait_for(|| forwarded.0.try_wait()).map(|status| assert!(status.success()))?;
    assert!(read_log(&log_path)?.contains("after crash.md|launch-token"));
    restarted.0.kill()?;
    restarted.0.wait()?;
    Ok(())
}

#[test]
fn preserves_native_paths_that_are_not_unicode() -> io::Result<()> {
    #[cfg(windows)]
    let name = {
        use std::{ffi::OsString, os::windows::ffi::OsStringExt};
        OsString::from_wide(&[0xD800, b'x' as u16])
    };
    #[cfg(target_os = "linux")]
    let name = {
        use std::{ffi::OsString, os::unix::ffi::OsStringExt};
        OsString::from_vec(vec![0xff, b'x'])
    };
    let request = Request::new(Some(PathBuf::from(name)), None)?;
    let mut payload = Vec::new();
    request.write(&mut payload)?;
    assert_eq!(request, Request::read(payload.as_slice())?);
    Ok(())
}

struct TestProcess(Child);

impl Drop for TestProcess {
    fn drop(&mut self) {
        self.0.kill().ok();
        self.0.wait().ok();
    }
}

fn launch(endpoint: &Path, directory: &Path, name: &str) -> io::Result<TestProcess> {
    Command::new(env::current_exe()?)
        .args(["--exact", "ipc::tests::ipc_child", "--nocapture"])
        .env(ENDPOINT, endpoint)
        .env(INPUT, name)
        .current_dir(directory)
        .stdout(Stdio::null())
        .spawn()
        .map(TestProcess)
}

fn read_log(path: &Path) -> io::Result<String> {
    match fs::read_to_string(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        result => result,
    }
}

fn wait_for<T>(mut condition: impl FnMut() -> io::Result<Option<T>>) -> io::Result<T> {
    let deadline = Instant::now() + WAIT;
    loop {
        if let Some(result) = condition()? {
            return Ok(result);
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "IPC test timed out",
            ));
        }
        thread::sleep(Duration::from_millis(20));
    }
}
