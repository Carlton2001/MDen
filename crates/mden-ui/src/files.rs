use std::{
    collections::{HashMap, HashSet, hash_map::Entry},
    fs, io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Default)]
pub(crate) struct FileIndex {
    pub paths: Vec<PathBuf>,
    folders: HashMap<PathBuf, Vec<FolderEntry>>,
}

#[derive(Clone)]
pub(crate) enum FolderEntry {
    Directory(PathBuf),
    File(usize),
}

impl FolderEntry {
    pub fn path<'a>(&'a self, paths: &'a [PathBuf]) -> &'a Path {
        match self {
            Self::Directory(path) => path,
            Self::File(index) => &paths[*index],
        }
    }

    pub fn is_directory(&self) -> bool {
        matches!(self, Self::Directory(_))
    }
}

pub(crate) struct FolderRow {
    pub entry: FolderEntry,
    pub depth: usize,
    pub expanded: bool,
}

impl FileIndex {
    /// Lists the Markdown files under `root`. Once `stop` is set, returns those found so far.
    pub fn scan(root: &Path, stop: &AtomicBool) -> io::Result<Self> {
        let mut directories = vec![fs::read_dir(root)?];
        let mut paths = Vec::new();
        while let Some(entries) = directories.pop()
            && !stop.load(Ordering::Relaxed)
        {
            for entry in entries.flatten() {
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                let path = entry.path();
                if kind.is_dir() && entry.file_name() != ".git" {
                    if let Ok(children) = fs::read_dir(&path) {
                        directories.push(children);
                    }
                } else if kind.is_file()
                    && is_markdown(&path)
                    && let Ok(relative) = path.strip_prefix(root)
                {
                    paths.push(relative.to_owned());
                }
            }
        }
        paths.sort_unstable();
        let mut folders = HashMap::<PathBuf, Vec<FolderEntry>>::new();
        for (index, path) in paths.iter().enumerate() {
            if !is_md(path) {
                continue;
            }
            let mut entry = FolderEntry::File(index);
            for parent in path.ancestors().skip(1) {
                match folders.entry(parent.to_owned()) {
                    Entry::Occupied(mut children) => {
                        children.get_mut().push(entry);
                        break;
                    }
                    Entry::Vacant(slot) => {
                        slot.insert(vec![entry]);
                        entry = FolderEntry::Directory(parent.to_owned());
                    }
                }
            }
        }
        for children in folders.values_mut() {
            children.sort_by_key(|entry| !entry.is_directory());
        }
        Ok(Self { paths, folders })
    }

    pub fn folder_rows(&self, expanded: &HashSet<PathBuf>) -> Vec<FolderRow> {
        let Some(root) = self.folders.get(Path::new("")) else {
            return Vec::new();
        };
        let mut rows = Vec::new();
        let mut stack = vec![root.iter()];
        while let Some(children) = stack.last_mut() {
            let Some(entry) = children.next() else {
                stack.pop();
                continue;
            };
            let children = match entry {
                FolderEntry::Directory(path) if expanded.contains(path) => {
                    Some(self.folders[path].iter())
                }
                _ => None,
            };
            rows.push(FolderRow {
                entry: entry.clone(),
                depth: stack.len() - 1,
                expanded: children.is_some(),
            });
            stack.extend(children);
        }
        rows
    }

    pub fn has_folder(&self, path: &Path) -> bool {
        self.folders.contains_key(path)
    }

    pub fn folder_file(&self, path: &Path) -> Option<usize> {
        if !is_md(path) {
            return None;
        }
        self.paths
            .binary_search_by(|indexed| indexed.as_path().cmp(path))
            .ok()
    }

    /// Whether `path` may be listed under `root`, contain listed files or replace `root`.
    pub fn concerns(root: &Path, path: &Path) -> bool {
        root.starts_with(path)
            || path
                .strip_prefix(root)
                .is_ok_and(|relative| !relative.components().any(|part| part.as_os_str() == ".git"))
    }

    /// Whether a change of `path`, now of the given kind or missing, may change the index.
    pub fn may_change(
        &self,
        root: &Path,
        path: &Path,
        kind: Option<fs::FileType>,
        scanning: bool,
    ) -> bool {
        if !Self::concerns(root, path) {
            return false;
        }
        let Ok(relative) = path.strip_prefix(root) else {
            return true;
        };
        if kind.is_some_and(|kind| kind.is_dir()) {
            return true;
        }
        // The current scan may have seen a file or subtree that just disappeared.
        if scanning && (kind.is_none() || is_markdown(path)) {
            return true;
        }
        let first = self
            .paths
            .partition_point(|entry| entry.as_path() < relative);
        let indexed = self.paths.get(first).map(PathBuf::as_path);
        indexed.is_some_and(|entry| entry != relative && entry.starts_with(relative))
            || (is_markdown(path)
                && ((indexed == Some(relative)) != kind.is_some_and(|kind| kind.is_file())))
    }

    pub fn search(&self, query: &str) -> Vec<usize> {
        let query = query.trim().to_lowercase().replace('\\', "/");
        if query.is_empty() {
            return (0..self.paths.len()).take(100).collect();
        }
        let mut ranked = Vec::new();
        for (index, path) in self.paths.iter().enumerate() {
            let relative = path.to_string_lossy().to_lowercase().replace('\\', "/");
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_lowercase();
            let name_score = fuzzy_score(&name, &query);
            let path_score = fuzzy_score(&relative, &query);
            if let Some(score) = name_score.map(|score| score + 50).or(path_score) {
                ranked.push((index, score));
            }
        }
        ranked.sort_unstable_by_key(|&(index, score)| (std::cmp::Reverse(score), index));
        ranked
            .into_iter()
            .take(100)
            .map(|(index, _)| index)
            .collect()
    }
}

/// The kind of the entry at `path` itself, unless it is missing.
pub(crate) fn kind(path: &Path) -> Option<fs::FileType> {
    fs::symlink_metadata(path)
        .ok()
        .map(|metadata| metadata.file_type())
}

fn is_md(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
}

pub(crate) fn is_markdown(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("markdown"))
}

pub(crate) fn fuzzy_score(text: &str, query: &str) -> Option<i32> {
    let mut remaining = query.chars();
    let mut wanted = remaining.next()?;
    let mut previous: Option<usize> = None;
    let mut score = 0;
    for (index, character) in text.chars().enumerate() {
        if character == wanted {
            score += match previous {
                None => 30 - (index.min(30) as i32),
                Some(last) => 12 - (index - last - 1).min(12) as i32,
            };
            previous = Some(index);
            if let Some(next) = remaining.next() {
                wanted = next;
            } else {
                return Some(score);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_and_ranks_workspace_files() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        fs::create_dir(directory.path().join("manual"))?;
        fs::write(directory.path().join("guide.md"), "intro")?;
        fs::write(directory.path().join("manual/setup.MD"), "setup")?;
        fs::write(directory.path().join("manual/User-Guide.MARKDOWN"), "intro")?;
        fs::write(directory.path().join("guide.txt"), "excluded")?;
        let index = FileIndex::scan(directory.path(), &AtomicBool::new(false))?;
        assert_eq!(index.paths.len(), 3);
        assert_eq!(index.paths[index.search("gde")[0]], Path::new("guide.md"));
        assert_eq!(
            index.paths[index.search("man/gde")[0]],
            Path::new("manual/User-Guide.MARKDOWN")
        );
        assert!(index.folder_file(Path::new("guide.md")).is_some());
        assert!(index.folder_file(Path::new("manual/setup.MD")).is_some());
        assert!(
            index
                .folder_file(Path::new("manual/User-Guide.MARKDOWN"))
                .is_none()
        );
        Ok(())
    }

    #[test]
    fn folder_tree_only_lists_md_ancestors_and_expanded_branches() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        fs::create_dir_all(root.join("manual/setup"))?;
        fs::create_dir(root.join("picker-only"))?;
        fs::write(root.join("a.md"), "intro")?;
        fs::write(root.join("manual/start.md"), "intro")?;
        fs::write(root.join("manual/setup/install.MD"), "setup")?;
        fs::write(root.join("picker-only/guide.markdown"), "intro")?;
        let index = FileIndex::scan(root, &AtomicBool::new(false))?;
        let visible = |expanded: &HashSet<PathBuf>| {
            index
                .folder_rows(expanded)
                .into_iter()
                .map(|row| {
                    (
                        row.entry.path(&index.paths).to_owned(),
                        row.depth,
                        row.expanded,
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            visible(&HashSet::new()),
            [("manual".into(), 0, false), ("a.md".into(), 0, false),]
        );
        assert_eq!(
            visible(&HashSet::from(["manual".into(), "manual/setup".into()])),
            [
                ("manual".into(), 0, true),
                ("manual/setup".into(), 1, true),
                ("manual/setup/install.MD".into(), 2, false),
                ("manual/start.md".into(), 1, false),
                ("a.md".into(), 0, false),
            ]
        );
        Ok(())
    }

    #[test]
    fn invalidates_the_index_for_directory_moves_and_changes_during_scans() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        let original = root.join("original");
        let moved = root.join("moved");
        fs::create_dir(&original)?;
        fs::write(original.join("guide.md"), "intro")?;
        fs::create_dir(root.join(".git"))?;
        let index = FileIndex::scan(root, &AtomicBool::new(false))?;
        let may_change = |path: &Path, scanning| index.may_change(root, path, kind(path), scanning);
        assert!(!may_change(&original.join("guide.md"), false));
        assert!(!may_change(&root.join(".git/note.md"), true));

        fs::rename(&original, &moved)?;
        assert!(may_change(&original, false));
        assert!(may_change(&moved, false));
        assert!(may_change(&root.join("deleted-during-scan"), true));
        Ok(())
    }

    #[test]
    fn a_stopped_scan_ends_at_once() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        fs::write(directory.path().join("guide.md"), "intro")?;
        let index = FileIndex::scan(directory.path(), &AtomicBool::new(true))?;
        assert!(index.paths.is_empty());
        Ok(())
    }
}
