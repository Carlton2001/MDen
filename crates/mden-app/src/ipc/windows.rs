use std::{
    ffi::{OsStr, OsString},
    fs::File,
    io::{self, Read, Write},
    mem::{size_of, size_of_val},
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    ptr::{null, null_mut},
    thread,
    time::Instant,
};

use async_channel::Sender;
use windows_sys::Win32::{
    Foundation::{
        ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_NO_DATA, ERROR_PIPE_BUSY,
        ERROR_PIPE_CONNECTED, GENERIC_READ, INVALID_HANDLE_VALUE, LocalFree,
    },
    Security::{
        Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            SDDL_REVISION_1,
        },
        GetTokenInformation, SECURITY_ATTRIBUTES, TOKEN_GROUPS, TOKEN_QUERY, TokenLogonSid,
    },
    Storage::FileSystem::{
        CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_WRITE_DATA, OPEN_EXISTING,
        PIPE_ACCESS_DUPLEX, SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT,
    },
    System::{
        Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
            PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT, PeekNamedPipe,
        },
        StationsAndDesktops::{GetThreadDesktop, GetUserObjectInformationW, UOI_NAME},
        Threading::{GetCurrentProcess, GetCurrentThreadId, OpenProcessToken},
    },
};

use super::{MAX_PATH, MAX_TOKEN, NativePath, RETRY, Request, TIMEOUT, receive};

pub struct Endpoint {
    name: Vec<u16>,
    logon_sid: String,
}

impl Endpoint {
    #[cfg(test)]
    pub fn for_test(path: &std::path::Path) -> io::Result<Self> {
        let mut endpoint = Self::current()?;
        let id = path.file_name().unwrap_or_default().to_string_lossy();
        endpoint.name = wide(&format!(r"\\.\pipe\mden-{}-{id}", endpoint.logon_sid));
        Ok(endpoint)
    }

    pub fn current() -> io::Result<Self> {
        let logon_sid = logon_sid()?;
        // Windows assigns a distinct SID to each logon session, which may have several desktops:
        // scripts/headless.ps1 runs on its own.
        let name = wide(&format!(r"\\.\pipe\mden-{logon_sid}-{}", desktop_name()?));
        Ok(Self { name, logon_sid })
    }

    pub fn claim(&self) -> io::Result<Option<Primary>> {
        let sddl = wide(&format!("D:P(A;;GA;;;{})", self.logon_sid));
        let mut descriptor = null_mut();
        // The pipe DACL allows the current logon session only; no handle is inherited.
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                null_mut(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let handle = unsafe {
            CreateNamedPipeW(
                self.name.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                16,
                (MAX_PATH + MAX_TOKEN + 16) as u32,
                0,
                &attributes,
            )
        };
        let result = if handle != INVALID_HANDLE_VALUE {
            // This persistent server handle is also the atomic ownership claim.
            Ok(Some(Primary(unsafe { File::from_raw_handle(handle) })))
        } else {
            let error = io::Error::last_os_error();
            if matches!(
                error.raw_os_error().map(|code| code as u32),
                Some(ERROR_ACCESS_DENIED | ERROR_PIPE_BUSY)
            ) {
                Ok(None)
            } else {
                Err(error)
            }
        };
        unsafe { LocalFree(descriptor) };
        result
    }

    pub fn connect(&self) -> io::Result<Option<Stream>> {
        let handle = unsafe {
            CreateFileW(
                self.name.as_ptr(),
                GENERIC_READ | FILE_WRITE_DATA,
                0,
                null(),
                OPEN_EXISTING,
                SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                null_mut(),
            )
        };
        if handle != INVALID_HANDLE_VALUE {
            return Ok(Some(Stream::new(unsafe { File::from_raw_handle(handle) })));
        }
        let error = io::Error::last_os_error();
        match error.raw_os_error().map(|code| code as u32) {
            Some(ERROR_FILE_NOT_FOUND | ERROR_PIPE_BUSY) => Ok(None),
            _ => Err(error),
        }
    }
}

pub struct Primary(File);
pub type Lifetime = ();

impl Primary {
    pub fn serve(self, sender: Sender<Request>) -> io::Result<Lifetime> {
        thread::Builder::new()
            .name("mden-ipc".into())
            .spawn(move || {
                let pipe = self.0;
                let handle = pipe.as_raw_handle();
                loop {
                    if unsafe { ConnectNamedPipe(handle, null_mut()) } == 0 {
                        let error = io::Error::last_os_error();
                        match error.raw_os_error().map(|code| code as u32) {
                            Some(ERROR_PIPE_CONNECTED) => {}
                            Some(ERROR_NO_DATA) => {
                                unsafe { DisconnectNamedPipe(handle) };
                                continue;
                            }
                            _ => {
                                eprintln!("MDen IPC: {error}");
                                break;
                            }
                        }
                    }
                    if let Ok(stream) = pipe.try_clone() {
                        receive(Stream::new(stream), &sender).ok();
                    }
                    unsafe { DisconnectNamedPipe(handle) };
                }
            })?;
        Ok(())
    }
}

pub struct Stream {
    pipe: File,
    deadline: Instant,
}

impl Stream {
    fn new(pipe: File) -> Self {
        Self {
            pipe,
            deadline: Instant::now() + TIMEOUT,
        }
    }
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            let mut available = 0;
            let result = unsafe {
                PeekNamedPipe(
                    self.pipe.as_raw_handle(),
                    null_mut(),
                    0,
                    null_mut(),
                    &mut available,
                    null_mut(),
                )
            };
            if result == 0 {
                return Err(io::Error::last_os_error());
            }
            if available > 0 {
                let count = buf.len().min(available as usize);
                return self.pipe.read(&mut buf[..count]);
            }
            if Instant::now() >= self.deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "MDen IPC read timed out",
                ));
            }
            thread::sleep(RETRY);
        }
    }
}

impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.pipe.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.pipe.flush()
    }
}

fn logon_sid() -> io::Result<String> {
    let mut raw = null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let token = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut length = 0;
    unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenLogonSid,
            null_mut(),
            0,
            &mut length,
        )
    };
    if length < size_of::<TOKEN_GROUPS>() as u32 {
        return Err(io::Error::last_os_error());
    }
    // Align the output storage for TOKEN_GROUPS and keep it alive while using its SID.
    let mut buffer = vec![0usize; (length as usize).div_ceil(size_of::<usize>())];
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenLogonSid,
            buffer.as_mut_ptr().cast(),
            size_of_val(buffer.as_slice()) as u32,
            &mut length,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let groups = unsafe { &*buffer.as_ptr().cast::<TOKEN_GROUPS>() };
    if groups.GroupCount == 0 {
        return Err(io::Error::other("The process has no Windows logon SID"));
    }
    let mut sid = null_mut();
    if unsafe { ConvertSidToStringSidW(groups.Groups[0].Sid, &mut sid) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let len = (0..)
        .take_while(|&index| unsafe { *sid.add(index) } != 0)
        .count();
    let value = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(sid, len) });
    unsafe { LocalFree(sid.cast()) };
    Ok(value)
}

/// The name of the desktop that shows the windows of this process, usually `Default`.
fn desktop_name() -> io::Result<String> {
    // Longer names are refused below.
    let mut name = [0u16; 128];
    let mut size = 0;
    // SAFETY: the desktop of the current thread stays open, and the size is that of `name`.
    if unsafe {
        GetUserObjectInformationW(
            GetThreadDesktop(GetCurrentThreadId()),
            UOI_NAME,
            name.as_mut_ptr().cast(),
            size_of_val(&name) as u32,
            &mut size,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let length = name
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(name.len());
    // A pipe name cannot contain a backslash.
    Ok(String::from_utf16_lossy(&name[..length]).replace('\\', "-"))
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

pub fn encode(path: &OsStr) -> Vec<u8> {
    path.encode_wide().flat_map(u16::to_le_bytes).collect()
}

pub fn decode(bytes: Vec<u8>) -> NativePath {
    let (pairs, remainder) = bytes.as_chunks::<2>();
    if !remainder.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid UTF-16 path payload",
        ));
    }
    let wide: Vec<_> = pairs.iter().copied().map(u16::from_le_bytes).collect();
    Ok(OsString::from_wide(&wide))
}
