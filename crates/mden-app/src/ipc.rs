use std::{
    ffi::OsString,
    io::{self, Read, Write},
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

use async_channel::{Receiver, Sender};

#[cfg(target_os = "linux")]
#[path = "ipc/linux.rs"]
mod platform;
#[cfg(windows)]
#[path = "ipc/windows.rs"]
mod platform;

pub use platform::Lifetime;

#[cfg(test)]
mod tests;

const TIMEOUT: Duration = Duration::from_secs(5);
const RETRY: Duration = Duration::from_millis(25);
const MAX_PATH: usize = 64 * 1024;
const MAX_TOKEN: usize = 16 * 1024;
const ACK: u8 = 1;

#[derive(Debug, PartialEq, Eq)]
pub struct Request {
    pub path: Option<PathBuf>,
    pub token: Option<String>,
}

pub fn start(request: &Request) -> io::Result<Option<(Lifetime, Receiver<Request>)>> {
    let endpoint = platform::Endpoint::current()?;
    start_at(&endpoint, request)
}

fn start_at(
    endpoint: &platform::Endpoint,
    request: &Request,
) -> io::Result<Option<(Lifetime, Receiver<Request>)>> {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        if let Some(primary) = endpoint.claim()? {
            let (sender, receiver) = async_channel::bounded(256);
            return Ok(Some((primary.serve(sender)?, receiver)));
        }
        if let Some(mut stream) = endpoint.connect()? {
            request.write(&mut stream)?;
            let mut ack = [0];
            stream.read_exact(&mut ack)?;
            stream.write_all(&[ACK]).ok();
            if ack != [ACK] {
                return Err(io::Error::other(
                    "The running instance could not accept the request",
                ));
            }
            return Ok(None);
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "The running MDen instance did not respond",
            ));
        }
        thread::sleep(RETRY);
    }
}

fn receive(mut stream: impl Read + Write, sender: &Sender<Request>) -> io::Result<()> {
    let request = Request::read(&mut stream)?;
    let status = if sender.try_send(request).is_ok() {
        ACK
    } else {
        0
    };
    stream.write_all(&[status])?;
    // Keep the connection open until the client has read the reply.
    stream.read_exact(&mut [0]).ok();
    Ok(())
}

impl Request {
    pub fn new(path: Option<PathBuf>, token: Option<String>) -> io::Result<Self> {
        Ok(Self {
            path: path.map(std::path::absolute).transpose()?,
            token,
        })
    }

    fn write(&self, mut writer: impl Write) -> io::Result<()> {
        let path = self
            .path
            .as_deref()
            .map(|path| platform::encode(path.as_os_str()));
        let path = path.as_deref().unwrap_or_default();
        let token = self.token.as_deref().unwrap_or_default().as_bytes();
        if path.len() > MAX_PATH || token.len() > MAX_TOKEN {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Launch request is too large",
            ));
        }
        writer.write_all(b"MDN1")?;
        writer.write_all(&(path.len() as u32).to_le_bytes())?;
        writer.write_all(&(token.len() as u32).to_le_bytes())?;
        writer.write_all(path)?;
        writer.write_all(token)
    }

    fn read(mut reader: impl Read) -> io::Result<Self> {
        let mut signature = [0; 4];
        reader.read_exact(&mut signature)?;
        if &signature != b"MDN1" {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Unknown MDen IPC protocol",
            ));
        }
        let path_len = read_length(&mut reader, MAX_PATH)?;
        let token_len = read_length(&mut reader, MAX_TOKEN)?;
        let mut path = vec![0; path_len];
        let mut token = vec![0; token_len];
        reader.read_exact(&mut path)?;
        reader.read_exact(&mut token)?;
        let path = (!path.is_empty())
            .then(|| platform::decode(path).map(PathBuf::from))
            .transpose()?;
        if path.as_ref().is_some_and(|path| !path.is_absolute()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Expected an absolute path",
            ));
        }
        let token = (!token.is_empty())
            .then(|| String::from_utf8(token))
            .transpose()
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        Ok(Self { path, token })
    }
}

fn read_length(reader: &mut impl Read, max: usize) -> io::Result<usize> {
    let mut length = [0; 4];
    reader.read_exact(&mut length)?;
    let length = u32::from_le_bytes(length) as usize;
    if length <= max {
        Ok(length)
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Launch request is too large",
        ))
    }
}

type NativePath = io::Result<OsString>;
