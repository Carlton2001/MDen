use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
};

use mden_ui::WatchRequest;
use notify::{
    Config, ErrorKind, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher,
    event::{AccessKind, AccessMode, ModifyKind},
};

pub enum FileEvent {
    Changed(Vec<PathBuf>),
    /// Contents changed, on Windows. A folder is also reported here whenever one of its entries
    /// changes, along with that entry.
    Modified(Vec<PathBuf>),
    Recheck,
    Error(String),
}

pub struct FileWatch {
    watcher: RecommendedWatcher,
    folder: Option<PathBuf>,
    directories: HashSet<PathBuf>,
}

impl FileWatch {
    pub fn new(sender: async_channel::Sender<FileEvent>) -> notify::Result<Self> {
        let watcher = RecommendedWatcher::new(
            move |event: notify::Result<Event>| {
                let event = match event {
                    Ok(event) if event.need_rescan() => FileEvent::Recheck,
                    Ok(event) if event.kind == EventKind::Modify(ModifyKind::Any) => {
                        FileEvent::Modified(event.paths)
                    }
                    Ok(event) if is_change(event.kind) => FileEvent::Changed(event.paths),
                    Ok(_) => return,
                    Err(error) => FileEvent::Error(error.to_string()),
                };
                let _ = sender.try_send(event);
            },
            Config::default().with_follow_symlinks(false),
        )?;
        Ok(Self {
            watcher,
            folder: None,
            directories: HashSet::new(),
        })
    }

    pub fn set_paths(&mut self, request: WatchRequest) -> Result<bool, String> {
        let invalidated = |path: &Path| {
            request
                .changed_ancestors
                .iter()
                .any(|parent| path.starts_with(parent))
        };
        let watcher = &mut self.watcher;
        if self.folder.as_ref().is_some_and(|folder| {
            Some(folder) != request.folder.as_ref() || invalidated(folder) || !folder.is_dir()
        }) && let Some(folder) = self.folder.take()
        {
            let _ = watcher.unwatch(&native(&folder));
        }

        let mut failure = None;
        let mut added = false;
        if self.folder.is_none()
            && let Some(folder) = &request.folder
            && folder.is_dir()
        {
            // Some backends share registrations for overlapping watches.
            self.directories.retain(|directory| {
                if directory.starts_with(folder) {
                    let _ = watcher.unwatch(&native(directory));
                    return false;
                }
                true
            });
            match watch_tree(watcher, &native(folder)) {
                Ok(()) => {
                    self.folder = Some(folder.clone());
                    added = true;
                }
                Err(error) => {
                    let _ = watcher.unwatch(&native(folder));
                    failure = Some(format!("{}: {error}", folder.display()));
                }
            }
        }

        // Watch parent directories to survive atomic replacement of a file or of the root.
        let desired: HashSet<_> = request
            .files
            .iter()
            .chain(&request.folder)
            .filter_map(|path| path.parent())
            .filter(|parent| {
                !self
                    .folder
                    .as_ref()
                    .is_some_and(|root| parent.starts_with(root))
            })
            .map(Path::to_owned)
            .collect();
        self.directories.retain(|directory| {
            if !desired.contains(directory) || invalidated(directory) || !directory.is_dir() {
                let _ = watcher.unwatch(&native(directory));
                return false;
            }
            true
        });

        for directory in desired {
            if self.directories.contains(&directory) || !directory.is_dir() {
                continue;
            }
            match watcher.watch(&native(&directory), RecursiveMode::NonRecursive) {
                Ok(()) => {
                    self.directories.insert(directory);
                    added = true;
                }
                Err(error) => failure = Some(format!("{}: {error}", directory.display())),
            }
        }
        failure.map_or(Ok(added), Err)
    }
}

/// The form of `path` that Windows accepts whatever its length. Events use the same form.
fn native(path: &Path) -> PathBuf {
    // CreateFileW refuses longer folders without the prefix.
    #[cfg(windows)]
    if path.as_os_str().len() >= 248
        && let Some(text) = path.to_str()
        && !text.starts_with(r"\\?\")
    {
        return match text.strip_prefix(r"\\") {
            Some(share) => format!(r"\\?\UNC\{share}"),
            None => format!(r"\\?\{text}"),
        }
        .into();
    }
    path.to_owned()
}

/// The paths of a batch of events, without the folders reported only because of an entry.
pub fn changed_paths(mut changed: Vec<PathBuf>, modified: HashSet<PathBuf>) -> Vec<PathBuf> {
    changed.extend(modified.into_iter().filter(|path| !path.is_dir()));
    changed
}

/// Watches `folder` and its subfolders, except those the user cannot read.
fn watch_tree(watcher: &mut RecommendedWatcher, folder: &Path) -> notify::Result<()> {
    match watcher.watch(folder, RecursiveMode::Recursive) {
        Ok(()) => return Ok(()),
        Err(error) if !is_inaccessible(&error) || error.paths.iter().any(|path| path == folder) => {
            return Err(error);
        }
        // inotify needs a watch per subfolder, and `notify` stops at the first one refused.
        // `folder` is watched by then: add each of its subfolders separately.
        Err(_) => {}
    }
    for entry in fs::read_dir(folder)?.flatten() {
        if entry.file_type().is_ok_and(|kind| kind.is_dir())
            && let Err(error) = watch_tree(watcher, &entry.path())
            && !is_inaccessible(&error)
        {
            return Err(error);
        }
    }
    Ok(())
}

/// Whether a folder is refused to the user, or was removed while its parent was being read.
fn is_inaccessible(error: &notify::Error) -> bool {
    match &error.kind {
        ErrorKind::Io(error) => error.kind() == io::ErrorKind::PermissionDenied,
        ErrorKind::PathNotFound => true,
        _ => false,
    }
}

fn is_change(kind: EventKind) -> bool {
    !kind.is_access() || kind == EventKind::Access(AccessKind::Close(AccessMode::Write))
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    #[test]
    fn parent_watch_survives_atomic_replacement() -> Result<(), Box<dyn std::error::Error>> {
        use std::io::Write as _;

        let directory = tempfile::tempdir()?;
        let path = directory.path().join("note.md");
        fs::write(&path, "old")?;
        let (sender, events) = async_channel::unbounded();
        let mut watcher = FileWatch::new(sender)?;
        watcher.set_paths(WatchRequest {
            folder: None,
            files: vec![path.clone()],
            changed_ancestors: vec![],
        })?;

        let mut next = tempfile::NamedTempFile::new_in(directory.path())?;
        next.write_all(b"replaced")?;
        next.persist(&path)?;
        assert!(wait_for_file(&events, &path, Instant::now()));

        fs::write(&path, "changed again")?;
        assert!(wait_for_file(&events, &path, Instant::now()));
        Ok(())
    }

    #[test]
    fn watches_nested_notes_in_a_folder_without_open_files()
    -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let root = directory.path().join("notes");
        let nested = root.join("nested");
        fs::create_dir_all(&nested)?;
        let (sender, events) = async_channel::unbounded();
        let mut watcher = FileWatch::new(sender)?;
        let watch_root = |changed_ancestors| WatchRequest {
            folder: Some(root.clone()),
            files: vec![],
            changed_ancestors,
        };
        assert!(watcher.set_paths(watch_root(vec![]))?);

        let path = nested.join("note.md");
        fs::write(&path, "created externally")?;
        assert!(wait_for_file(&events, &path, Instant::now()));
        let renamed = nested.join("renamed.md");
        fs::rename(&path, &renamed)?;
        assert!(wait_for_file(&events, &renamed, Instant::now()));

        fs::rename(&root, directory.path().join("archived"))?;
        fs::create_dir_all(&nested)?;
        assert!(watcher.set_paths(watch_root(vec![root.clone()]))?);
        let replacement = nested.join("replacement.md");
        fs::write(&replacement, "created in the replacement folder")?;
        assert!(wait_for_file(&events, &replacement, Instant::now()));
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn watches_a_folder_with_a_long_path() -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let folder = directory
            .path()
            .join(["d"; 6].map(|name| name.repeat(45)).join(r"\"));
        fs::create_dir_all(&folder)?;
        let (sender, events) = async_channel::unbounded();
        let mut watcher = FileWatch::new(sender)?;
        let request = |folder| WatchRequest {
            folder,
            files: vec![],
            changed_ancestors: vec![],
        };
        assert!(watcher.set_paths(request(Some(folder.clone())))?);
        fs::write(folder.join("note.md"), "created externally")?;
        let path = native(&folder).join("note.md");
        assert!(wait_for_file(&events, &path, Instant::now()));
        assert!(!watcher.set_paths(request(None))?);
        Ok(())
    }

    #[test]
    fn saving_a_file_does_not_report_its_folder() -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let root = dunce::canonicalize(directory.path())?.join("notes");
        let nested = root.join("nested");
        fs::create_dir_all(&nested)?;
        let path = nested.join("note.md");
        fs::write(&path, "old")?;
        let (sender, events) = async_channel::unbounded();
        let mut watcher = FileWatch::new(sender)?;
        watcher.set_paths(WatchRequest {
            folder: Some(root.clone()),
            files: vec![],
            changed_ancestors: vec![],
        })?;

        let mut next = tempfile::NamedTempFile::new_in(&nested)?;
        std::io::Write::write_all(&mut next, b"new")?;
        next.persist(&path)?;
        std::thread::sleep(Duration::from_millis(500));
        let (mut changed, mut modified) = (Vec::new(), HashSet::new());
        while let Ok(event) = events.try_recv() {
            match event {
                FileEvent::Changed(paths) => changed.extend(paths),
                FileEvent::Modified(paths) => modified.extend(paths),
                _ => {}
            }
        }
        let paths = changed_paths(changed, modified);
        assert!(paths.contains(&path));
        assert!(
            !paths.contains(&nested) && !paths.contains(&root),
            "{paths:?}"
        );
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn watches_the_rest_of_a_folder_with_refused_subfolders()
    -> Result<(), Box<dyn std::error::Error>> {
        use std::os::unix::fs::PermissionsExt as _;

        let directory = tempfile::tempdir()?;
        let root = directory.path().join("notes");
        // Whatever the order of the entries, some folders come after a refused one.
        let mut readable = vec![root.clone()];
        let mut refused = Vec::new();
        for parent in ["", "a", "b"].map(|name| root.join(name)) {
            for index in 0..4 {
                readable.push(parent.join(format!("readable-{index}")));
                refused.push(parent.join(format!("refused-{index}")));
            }
        }
        for path in readable.iter().chain(&refused) {
            fs::create_dir_all(path)?;
        }
        let set_mode = |mode| {
            refused
                .iter()
                .try_for_each(|path| fs::set_permissions(path, fs::Permissions::from_mode(mode)))
        };
        set_mode(0o000)?;
        if fs::read_dir(&refused[0]).is_ok() {
            return Ok(()); // Nothing is refused to root.
        }

        let (sender, events) = async_channel::unbounded();
        let mut watcher = FileWatch::new(sender)?;
        let added = watcher.set_paths(WatchRequest {
            folder: Some(root.clone()),
            files: vec![],
            changed_ancestors: vec![],
        });
        let mut missed = Vec::new();
        for folder in &readable {
            let path = folder.join("note.md");
            fs::write(&path, "created externally")?;
            if !wait_for_file(&events, &path, Instant::now()) {
                missed.push(path);
            }
        }
        // Lets the temporary folder be removed.
        set_mode(0o700)?;
        assert_eq!(added, Ok(true));
        assert!(missed.is_empty(), "no event for {missed:?}");
        Ok(())
    }

    fn wait_for_file(
        events: &async_channel::Receiver<FileEvent>,
        path: &Path,
        start: Instant,
    ) -> bool {
        while start.elapsed() < Duration::from_secs(5) {
            match events.try_recv() {
                Ok(FileEvent::Changed(paths) | FileEvent::Modified(paths))
                    if paths.iter().any(|event| event == path) =>
                {
                    return true;
                }
                Ok(_) => {}
                Err(_) => std::thread::sleep(Duration::from_millis(20)),
            }
        }
        false
    }
}
