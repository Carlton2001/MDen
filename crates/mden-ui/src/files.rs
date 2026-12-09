use std::{
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Default)]
pub(crate) struct FileIndex {
    pub paths: Vec<PathBuf>,
    md_indices: Vec<usize>,
}

impl FileIndex {
    pub fn scan(root: &Path) -> io::Result<Self> {
        let mut directories = vec![fs::read_dir(root)?];
        let mut paths = Vec::new();
        while let Some(entries) = directories.pop() {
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
        let md_indices = paths
            .iter()
            .enumerate()
            .filter(|(_, path)| {
                path.extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
            })
            .map(|(index, _)| index)
            .collect();
        Ok(Self { paths, md_indices })
    }

    pub fn md_paths(&self) -> impl ExactSizeIterator<Item = &Path> {
        self.md_indices
            .iter()
            .map(|&index| self.paths[index].as_path())
    }

    pub fn md_path_at(&self, index: usize) -> &Path {
        &self.paths[self.md_indices[index]]
    }

    pub fn may_change(&self, root: &Path, path: &Path, scanning: bool) -> bool {
        if root.starts_with(path) {
            return true;
        }
        let Ok(relative) = path.strip_prefix(root) else {
            return false;
        };
        if relative.components().any(|part| part.as_os_str() == ".git") {
            return false;
        }
        let kind = fs::symlink_metadata(path)
            .ok()
            .map(|metadata| metadata.file_type());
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
        let index = FileIndex::scan(directory.path())?;
        assert_eq!(index.paths.len(), 3);
        assert_eq!(index.paths[index.search("gde")[0]], Path::new("guide.md"));
        assert_eq!(
            index.paths[index.search("man/gde")[0]],
            Path::new("manual/User-Guide.MARKDOWN")
        );
        assert_eq!(
            index.md_paths().collect::<Vec<_>>(),
            [Path::new("guide.md"), Path::new("manual/setup.MD")]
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
        let index = FileIndex::scan(root)?;
        assert!(!index.may_change(root, &original.join("guide.md"), false));
        assert!(!index.may_change(root, &root.join(".git/note.md"), true));

        fs::rename(&original, &moved)?;
        assert!(index.may_change(root, &original, false));
        assert!(index.may_change(root, &moved, false));
        assert!(index.may_change(root, &root.join("deleted-during-scan"), true));
        Ok(())
    }
}
