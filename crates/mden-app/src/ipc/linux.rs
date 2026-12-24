use std::{
    env,
    ffi::{OsStr, OsString},
    fs::{self, File, OpenOptions, TryLockError},
    io,
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::{FileTypeExt, OpenOptionsExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    path::PathBuf,
    thread,
};

use async_channel::Sender;
use sha2::{Digest, Sha256};

use super::{NativePath, Request, TIMEOUT, receive};

pub struct Endpoint(PathBuf);

impl Endpoint {
    #[cfg(test)]
    pub fn for_test(path: &std::path::Path) -> io::Result<Self> {
        Ok(Self(path.with_extension("sock")))
    }

    pub fn current() -> io::Result<Self> {
        let runtime = env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "XDG_RUNTIME_DIR is not set"))?;
        let display =
            runtime.join(env::var_os("WAYLAND_DISPLAY").unwrap_or_else(|| "wayland-0".into()));
        let display = fs::canonicalize(&display).unwrap_or(display);
        let hash = Sha256::digest(display.as_os_str().as_bytes());
        let session: String = hash[..12]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        Ok(Self(runtime.join(format!("mden-{session}.sock"))))
    }

    pub fn claim(&self) -> io::Result<Option<Primary>> {
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .mode(0o600)
            .read(true)
            .write(true)
            .open(self.0.with_extension("lock"))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Ok(None),
            Err(TryLockError::Error(error)) => return Err(error),
        }
        match fs::symlink_metadata(&self.0) {
            Ok(meta) if meta.file_type().is_socket() => fs::remove_file(&self.0)?,
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "IPC path is not a socket",
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let listener = UnixListener::bind(&self.0)?;
        let lifetime = Lifetime {
            socket: self.0.clone(),
            _lock: lock,
        };
        fs::set_permissions(&self.0, fs::Permissions::from_mode(0o600))?;
        Ok(Some(Primary { listener, lifetime }))
    }

    pub fn connect(&self) -> io::Result<Option<UnixStream>> {
        match UnixStream::connect(&self.0) {
            Ok(stream) => Ok(Some(configure(stream)?)),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                ) =>
            {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }
}

fn configure(stream: UnixStream) -> io::Result<UnixStream> {
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    Ok(stream)
}

pub struct Primary {
    listener: UnixListener,
    lifetime: Lifetime,
}

impl Primary {
    pub fn serve(self, sender: Sender<Request>) -> io::Result<Lifetime> {
        let Self { listener, lifetime } = self;
        thread::Builder::new()
            .name("mden-ipc".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    match stream {
                        Ok(stream) => {
                            configure(stream)
                                .and_then(|stream| receive(stream, &sender))
                                .ok();
                        }
                        Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                        Err(error) => {
                            eprintln!("MDen IPC: {error}");
                            break;
                        }
                    }
                }
            })?;
        Ok(lifetime)
    }
}

pub struct Lifetime {
    socket: PathBuf,
    _lock: File,
}

impl Drop for Lifetime {
    fn drop(&mut self) {
        fs::remove_file(&self.socket).ok();
    }
}

pub fn encode(path: &OsStr) -> Vec<u8> {
    path.as_bytes().to_vec()
}

pub fn decode(bytes: Vec<u8>) -> NativePath {
    Ok(OsString::from_vec(bytes))
}
