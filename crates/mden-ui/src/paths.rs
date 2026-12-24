//! Paths without the `\\?\` prefix that Windows adds to canonical ones.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

/// The absolute path of an existing file, without links.
pub(crate) fn canonicalize(path: &Path) -> io::Result<PathBuf> {
    fs::canonicalize(path).map(|path| simplified(&path))
}

/// Removes the `\\?\` prefix, also from the long and network paths on which `dunce` keeps it.
/// The standard library adds it back to the long ones.
#[cfg(windows)]
pub(crate) fn simplified(path: &Path) -> PathBuf {
    use std::path::{Component, Prefix};

    let mut components = path.components();
    let mut simple = match components.next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::VerbatimDisk(letter) => PathBuf::from(format!("{}:", char::from(letter))),
            Prefix::VerbatimUNC(server, share) => {
                let mut root = std::ffi::OsString::from(r"\\");
                root.push(server);
                root.push(r"\");
                root.push(share);
                root.into()
            }
            _ => return path.to_owned(),
        },
        _ => return path.to_owned(),
    };
    for component in components {
        if let Component::Normal(name) = component {
            // Some names, such as `aux` or `a.`, only exist with the prefix.
            let alone = Path::new(r"\\?\C:\").join(name);
            if dunce::simplified(&alone) == alone {
                return path.to_owned();
            }
        }
        simple.push(component);
    }
    simple
}

#[cfg(not(windows))]
pub(crate) fn simplified(path: &Path) -> PathBuf {
    path.to_owned()
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn long_and_network_paths_lose_the_verbatim_prefix() {
        let long = format!(
            r"C:\{}\note.md",
            ["d"; 6].map(|name| name.repeat(45)).join(r"\")
        );
        assert!(long.len() > 260);
        for (path, expected) in [
            (r"\\?\C:\notes\note.md", r"C:\notes\note.md"),
            (&format!(r"\\?\{long}"), &long),
            (r"\\?\UNC\server\share\note.md", r"\\server\share\note.md"),
            (r"\\?\C:\aux\note.md", r"\\?\C:\aux\note.md"),
            (r"C:\notes\note.md", r"C:\notes\note.md"),
        ] {
            assert_eq!(simplified(Path::new(path)).as_os_str(), expected);
        }
    }

    #[test]
    fn a_long_file_belongs_to_its_folder() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let root = canonicalize(directory.path())?;
        let folder = root.join(["d"; 6].map(|name| name.repeat(45)).join(r"\"));
        fs::create_dir_all(&folder)?;
        let path = folder.join("note.md");
        fs::write(&path, "text")?;
        let found = canonicalize(&path)?;
        assert!(found.starts_with(&root));
        assert_eq!(fs::read_to_string(found)?, "text");
        Ok(())
    }
}
