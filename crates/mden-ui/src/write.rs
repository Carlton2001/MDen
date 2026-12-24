//! Files written beside their destination, then moved over it in one step, so that an interrupted
//! write leaves the previous content whole.

use std::{fs, io, path::Path, thread, time::Duration};

use tempfile::NamedTempFile;

/// The attempts to replace a file that another program, such as an antivirus or a backup tool,
/// may hold for a moment. They take up to 750 ms.
pub(crate) const ATTEMPTS: u32 = 5;

/// Creates a file to fill, then move to `target` with [`persist`].
pub(crate) fn create(target: &Path) -> io::Result<NamedTempFile> {
    let directory = target
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if let Ok(metadata) = fs::metadata(target) {
        #[cfg(unix)]
        {
            // Private until it takes the permissions of the file it replaces.
            let file = NamedTempFile::new_in(directory)?;
            file.as_file().set_permissions(metadata.permissions())?;
            return Ok(file);
        }
        #[cfg(windows)]
        if metadata.permissions().readonly() {
            return Err(io::Error::from_raw_os_error(
                windows::Win32::Foundation::ERROR_ACCESS_DENIED.0 as i32,
            ));
        }
    }
    create_in(directory)
}

/// Creates a file to fill, then give its final name in `directory`.
pub(crate) fn create_in(directory: &Path) -> io::Result<NamedTempFile> {
    // `NamedTempFile::new_in` would leave the new file private on Linux, and hidden from
    // synchronization tools by its temporary attribute on Windows.
    tempfile::Builder::new().make_in(directory, |path| fs::File::create_new(path))
}

/// Moves `file` over `target`, trying again up to `attempts` times while Windows refuses it.
///
/// On Windows, `target` loses its own access rights, attributes and named streams. ReplaceFileW
/// would keep them, but leaves no file at `target` for about a millisecond.
pub(crate) fn persist(mut file: NamedTempFile, target: &Path, attempts: u32) -> io::Result<()> {
    let mut attempt = 0;
    loop {
        attempt += 1;
        match file.persist(target) {
            Ok(_) => return Ok(()),
            Err(error)
                if cfg!(windows)
                    && attempt < attempts
                    && error.error.kind() == io::ErrorKind::PermissionDenied =>
            {
                file = error.file;
                thread::sleep(Duration::from_millis(25 << attempt));
            }
            Err(error) => return Err(error.error),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    fn write(target: &Path, text: &str, attempts: u32) -> io::Result<()> {
        let mut file = create(target)?;
        file.write_all(text.as_bytes())?;
        persist(file, target, attempts)
    }

    #[cfg(unix)]
    #[test]
    fn new_files_follow_the_umask_and_existing_ones_keep_their_mode() -> io::Result<()> {
        use std::os::unix::fs::PermissionsExt;

        let mode = |path: &Path| fs::metadata(path).map(|data| data.permissions().mode() & 0o777);
        let directory = tempfile::tempdir()?;
        let usual = directory.path().join("usual");
        fs::write(&usual, "")?;
        let created = directory.path().join("created");
        write(&created, "new", 1)?;
        assert_eq!(mode(&created)?, mode(&usual)?);
        fs::set_permissions(&created, fs::Permissions::from_mode(0o640))?;
        write(&created, "newer", 1)?;
        assert_eq!(mode(&created)?, 0o640);
        assert_eq!(fs::read_to_string(&created)?, "newer");
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn waits_for_a_file_held_for_a_moment() -> io::Result<()> {
        use std::os::windows::fs::OpenOptionsExt;

        // The other program shares reading and writing, not deletion.
        let hold = |path: &Path| fs::OpenOptions::new().read(true).share_mode(3).open(path);
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("note.md");
        fs::write(&path, "old")?;
        let held = hold(&path)?;
        assert!(write(&path, "refused", 1).is_err());
        assert_eq!(fs::read_to_string(&path)?, "old");

        let release = thread::spawn(move || {
            thread::sleep(Duration::from_millis(120));
            drop(held);
        });
        write(&path, "new", ATTEMPTS)?;
        assert!(release.join().is_ok());
        assert_eq!(fs::read_to_string(&path)?, "new");

        let mut permissions = fs::metadata(&path)?.permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&path, permissions)?;
        assert!(write(&path, "refused", ATTEMPTS).is_err());
        assert_eq!(fs::read_to_string(&path)?, "new");
        assert_eq!(fs::read_dir(directory.path())?.count(), 1);
        Ok(())
    }
}
