use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

use mden_ui::WatchRequest;
use notify::{
    Config, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher,
    event::{AccessKind, AccessMode},
};

pub enum FileEvent {
    Changed(Vec<PathBuf>),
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
            let _ = watcher.unwatch(&folder);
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
                    let _ = watcher.unwatch(directory);
                    return false;
                }
                true
            });
            match watcher.watch(folder, RecursiveMode::Recursive) {
                Ok(()) => {
                    self.folder = Some(folder.clone());
                    added = true;
                }
                Err(error) => {
                    let _ = watcher.unwatch(folder);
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
                let _ = watcher.unwatch(directory);
                return false;
            }
            true
        });

        for directory in desired {
            if self.directories.contains(&directory) || !directory.is_dir() {
                continue;
            }
            match watcher.watch(&directory, RecursiveMode::NonRecursive) {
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

fn is_change(kind: EventKind) -> bool {
    !kind.is_access() || kind == EventKind::Access(AccessKind::Close(AccessMode::Write))
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        time::{Duration, Instant},
    };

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

    fn wait_for_file(
        events: &async_channel::Receiver<FileEvent>,
        path: &Path,
        start: Instant,
    ) -> bool {
        while start.elapsed() < Duration::from_secs(5) {
            match events.try_recv() {
                Ok(FileEvent::Changed(paths)) if paths.iter().any(|event| event == path) => {
                    return true;
                }
                Ok(_) => {}
                Err(_) => std::thread::sleep(Duration::from_millis(20)),
            }
        }
        false
    }
}
