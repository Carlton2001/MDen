use std::{collections::HashSet, path::PathBuf, time::Duration};

use notify_debouncer_mini::{
    DebounceEventResult, Debouncer, new_debouncer,
    notify::{RecommendedWatcher, RecursiveMode},
};

pub type FileEvents = Result<Vec<PathBuf>, String>;

pub struct FileWatch {
    debouncer: Debouncer<RecommendedWatcher>,
    directories: HashSet<PathBuf>,
}

impl FileWatch {
    pub fn new(
        sender: async_channel::Sender<FileEvents>,
    ) -> notify_debouncer_mini::notify::Result<Self> {
        let debouncer = new_debouncer(
            Duration::from_millis(300),
            move |events: DebounceEventResult| {
                let _ = sender.try_send(
                    events
                        .map(|events| events.into_iter().map(|event| event.path).collect())
                        .map_err(|error| error.to_string()),
                );
            },
        )?;
        Ok(Self {
            debouncer,
            directories: HashSet::new(),
        })
    }

    /// Watch parent directories so replacing a file atomically preserves its subscription.
    pub fn set_paths(&mut self, paths: Vec<PathBuf>) -> Result<(), String> {
        let desired: HashSet<_> = paths
            .iter()
            .filter_map(|path| path.parent().map(ToOwned::to_owned))
            .collect();
        let watcher = self.debouncer.watcher();
        for directory in self.directories.difference(&desired) {
            let _ = watcher.unwatch(directory);
        }
        self.directories
            .retain(|directory| desired.contains(directory));

        let mut failure = None;
        for directory in desired {
            if self.directories.contains(&directory) {
                continue;
            }
            match watcher.watch(&directory, RecursiveMode::NonRecursive) {
                Ok(()) => {
                    self.directories.insert(directory);
                }
                Err(error) => failure = Some(format!("{}: {error}", directory.display())),
            }
        }
        failure.map_or(Ok(()), Err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parent_watch_survives_atomic_replacement() -> Result<(), Box<dyn std::error::Error>> {
        use std::{fs, io::Write as _, time::Instant};

        let directory = tempfile::tempdir()?;
        let path = directory.path().join("note.md");
        fs::write(&path, "old")?;
        let (sender, events) = async_channel::unbounded();
        let mut watcher = FileWatch::new(sender)?;
        watcher.set_paths(vec![path.clone()])?;

        let mut next = tempfile::NamedTempFile::new_in(directory.path())?;
        next.write_all(b"replaced")?;
        next.persist(&path)?;
        assert!(wait_for_file(&events, &path, Instant::now()));

        fs::write(&path, "changed again")?;
        assert!(wait_for_file(&events, &path, Instant::now()));
        Ok(())
    }

    fn wait_for_file(
        events: &async_channel::Receiver<FileEvents>,
        path: &std::path::Path,
        start: std::time::Instant,
    ) -> bool {
        while start.elapsed() < Duration::from_secs(5) {
            if let Ok(Ok(paths)) = events.try_recv()
                && paths.iter().any(|event| event == path)
            {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }
}
