use std::{
    collections::{BTreeMap, HashSet},
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Default)]
pub(crate) struct FileIndex {
    tree: Folder,
    pub paths: Vec<PathBuf>,
}

#[derive(Default)]
struct Folder {
    folders: BTreeMap<OsString, Folder>,
    files: Vec<usize>,
}

pub(crate) struct FileRow {
    pub relative: PathBuf,
    pub depth: usize,
    pub folder: bool,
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
        let mut tree = Folder::default();
        for (index, path) in paths.iter().enumerate() {
            let mut folder = &mut tree;
            if let Some(parent) = path.parent() {
                for component in parent.components() {
                    folder = folder
                        .folders
                        .entry(component.as_os_str().to_owned())
                        .or_default();
                }
            }
            folder.files.push(index);
        }
        Ok(Self { paths, tree })
    }

    pub fn rows(&self, collapsed: &HashSet<PathBuf>) -> Vec<FileRow> {
        let mut rows = Vec::new();
        self.add_rows(&self.tree, Path::new(""), 0, collapsed, &mut rows);
        rows
    }

    fn add_rows(
        &self,
        folder: &Folder,
        parent: &Path,
        depth: usize,
        collapsed: &HashSet<PathBuf>,
        rows: &mut Vec<FileRow>,
    ) {
        for (name, children) in &folder.folders {
            let path = parent.join(name);
            rows.push(FileRow {
                relative: path.clone(),
                depth,
                folder: true,
            });
            if !collapsed.contains(&path) {
                self.add_rows(children, &path, depth + 1, collapsed, rows);
            }
        }
        rows.extend(folder.files.iter().map(|&index| FileRow {
            relative: self.paths[index].clone(),
            depth,
            folder: false,
        }));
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

fn is_markdown(path: &Path) -> bool {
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
        fs::write(directory.path().join("manual/User-Guide.MARKDOWN"), "intro")?;
        fs::write(directory.path().join("guide.txt"), "excluded")?;
        let index = FileIndex::scan(directory.path())?;
        assert_eq!(index.paths.len(), 2);
        assert_eq!(index.paths[index.search("gde")[0]], Path::new("guide.md"));
        assert_eq!(
            index.paths[index.search("man/gde")[0]],
            Path::new("manual/User-Guide.MARKDOWN")
        );
        assert_eq!(
            index.rows(&HashSet::from([PathBuf::from("manual")])).len(),
            2
        );
        Ok(())
    }
}
