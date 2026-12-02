use std::{
    collections::HashSet,
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
    time::SystemTime,
};

use crate::fs_ops;

pub struct Entry {
    pub name: OsString,
    pub display: String,
    lower_name: String,
    extension: String,
    pub directory: bool,
    pub link: bool,
    pub size: Option<u64>,
    pub modified: Option<SystemTime>,
    parent: bool,
    hidden: bool,
}

impl Entry {
    fn parent() -> Self {
        Self {
            name: "..".into(),
            display: "..".into(),
            lower_name: String::new(),
            extension: String::new(),
            directory: true,
            link: false,
            size: None,
            modified: None,
            parent: true,
            hidden: false,
        }
    }

    fn from_dir_entry(entry: fs::DirEntry) -> io::Result<Self> {
        let metadata = entry.metadata();
        let file_type = entry.file_type().or_else(|_| {
            metadata
                .as_ref()
                .map(fs::Metadata::file_type)
                .map_err(|error| io::Error::new(error.kind(), error.to_string()))
        })?;
        let metadata = metadata.ok();
        let name = entry.file_name();
        let text = name.to_string_lossy();
        let link = metadata
            .as_ref()
            .map_or_else(|| file_type.is_symlink(), fs_ops::is_link);
        let directory = if link {
            entry.path().is_dir()
        } else {
            file_type.is_dir()
        };
        let hidden = text.starts_with('.');
        #[cfg(windows)]
        let hidden = {
            use std::os::windows::fs::MetadataExt;
            hidden
                || metadata
                    .as_ref()
                    .is_some_and(|meta| meta.file_attributes() & 0x2 != 0)
        };
        Ok(Self {
            display: printable(&text),
            lower_name: text.to_lowercase(),
            extension: Path::new(&name)
                .extension()
                .unwrap_or_default()
                .to_string_lossy()
                .to_lowercase(),
            name,
            directory,
            link,
            size: metadata
                .as_ref()
                .filter(|meta| meta.is_file())
                .map(fs::Metadata::len),
            modified: metadata.as_ref().and_then(|meta| meta.modified().ok()),
            parent: false,
            hidden,
        })
    }
}

#[derive(Clone, Copy, Default)]
pub enum Sort {
    #[default]
    Name,
    Extension,
    Size,
    Modified,
}

impl Sort {
    pub const ALL: [Self; 4] = [Self::Name, Self::Extension, Self::Size, Self::Modified];

    pub fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Extension => "Extension",
            Self::Size => "Size",
            Self::Modified => "Modified",
        }
    }
}

pub struct Panel {
    pub directory: PathBuf,
    entries: Vec<Entry>,
    visible: Vec<usize>,
    marked: HashSet<OsString>,
    pub selected: usize,
    pub top: usize,
    pub filter: String,
    pub sort: Sort,
    pub show_hidden: bool,
    pub unreadable: usize,
}

impl Panel {
    pub fn new(path: PathBuf) -> io::Result<Self> {
        let mut panel = Self {
            directory: path,
            entries: Vec::new(),
            visible: Vec::new(),
            marked: HashSet::new(),
            selected: 0,
            top: 0,
            filter: String::new(),
            sort: Sort::Name,
            show_hidden: false,
            unreadable: 0,
        };
        panel.reload()?;
        Ok(panel)
    }

    pub fn go_to(&mut self, path: PathBuf, highlight: Option<OsString>) -> io::Result<()> {
        let path = std::path::absolute(path)?;
        let (entries, unreadable) = list(&path)?;
        self.directory = path;
        self.entries = entries;
        self.unreadable = unreadable;
        self.marked.clear();
        self.filter.clear();
        self.selected = 0;
        self.top = 0;
        self.rebuild(highlight);
        Ok(())
    }

    pub fn up(&mut self) -> io::Result<()> {
        if let Some(parent) = self.directory.parent() {
            self.go_to(
                parent.to_owned(),
                self.directory.file_name().map(OsString::from),
            )?;
        }
        Ok(())
    }

    pub fn reload(&mut self) -> io::Result<()> {
        let highlight = self.current().map(|entry| entry.name.clone());
        let (entries, unreadable) = list(&self.directory)?;
        let names: HashSet<_> = entries.iter().map(|entry| &entry.name).collect();
        self.marked.retain(|name| names.contains(name));
        self.entries = entries;
        self.unreadable = unreadable;
        self.rebuild(highlight);
        Ok(())
    }

    pub fn apply_options(&mut self) {
        self.rebuild(self.current().map(|entry| entry.name.clone()));
    }

    fn rebuild(&mut self, highlight: Option<OsString>) {
        self.entries.sort_unstable_by(|a, b| {
            b.parent
                .cmp(&a.parent)
                .then_with(|| b.directory.cmp(&a.directory))
                .then_with(|| match self.sort {
                    Sort::Extension if !a.directory => a.extension.cmp(&b.extension),
                    Sort::Size if !a.directory => b.size.cmp(&a.size),
                    Sort::Modified => b.modified.cmp(&a.modified),
                    _ => std::cmp::Ordering::Equal,
                })
                .then_with(|| a.lower_name.cmp(&b.lower_name))
                .then_with(|| a.name.cmp(&b.name))
        });
        let query = self.filter.to_lowercase();
        self.visible = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                entry.parent
                    || ((self.show_hidden || !entry.hidden) && entry.lower_name.contains(&query))
            })
            .map(|(index, _)| index)
            .collect();
        let selected = highlight
            .and_then(|name| {
                self.visible
                    .iter()
                    .position(|&index| self.entries[index].name == name)
            })
            .unwrap_or(self.selected);
        self.select(selected);
    }

    pub fn len(&self) -> usize {
        self.visible.len()
    }

    pub fn rows(&self) -> impl Iterator<Item = &Entry> {
        self.visible
            .iter()
            .skip(self.top)
            .map(|&index| &self.entries[index])
    }

    pub fn current(&self) -> Option<&Entry> {
        self.visible
            .get(self.selected)
            .map(|&index| &self.entries[index])
    }

    pub fn current_path(&self) -> Option<PathBuf> {
        self.current()
            .filter(|entry| !entry.parent)
            .map(|entry| self.directory.join(&entry.name))
    }

    pub fn highlight(&mut self, name: Option<&std::ffi::OsStr>) {
        if let Some(index) = self
            .visible
            .iter()
            .position(|&index| Some(self.entries[index].name.as_os_str()) == name)
        {
            self.select(index);
        }
    }

    pub fn select(&mut self, index: usize) {
        self.selected = index.min(self.len().saturating_sub(1));
    }

    pub fn scroll_to_selection(&mut self, height: usize) {
        if height > 0 {
            self.top = self
                .top
                .min(self.selected)
                .min(self.len().saturating_sub(height))
                .max((self.selected + 1).saturating_sub(height));
        }
    }

    pub fn toggle_mark(&mut self) {
        if let Some(entry) = self.current().filter(|entry| !entry.parent) {
            let name = entry.name.clone();
            if !self.marked.remove(&name) {
                self.marked.insert(name);
            }
        }
        self.select(self.selected + 1);
    }

    pub fn is_marked(&self, entry: &Entry) -> bool {
        self.marked.contains(&entry.name)
    }

    pub fn mark_count(&self) -> usize {
        self.marked.len()
    }

    pub fn clear_marks(&mut self) {
        self.marked.clear();
    }

    pub fn unmark(&mut self, name: &std::ffi::OsStr) {
        self.marked.remove(name);
    }

    pub fn sources(&self) -> Vec<PathBuf> {
        if self.marked.is_empty() {
            return self.current_path().into_iter().collect();
        }
        self.entries
            .iter()
            .filter(|entry| self.is_marked(entry))
            .map(|entry| self.directory.join(&entry.name))
            .collect()
    }

    pub fn find_prefix(&mut self, prefix: &str) -> bool {
        let prefix = prefix.to_lowercase();
        if let Some(index) = self
            .visible
            .iter()
            .position(|&index| self.entries[index].lower_name.starts_with(&prefix))
        {
            self.select(index);
            return true;
        }
        false
    }
}

fn list(path: &Path) -> io::Result<(Vec<Entry>, usize)> {
    let mut entries = Vec::new();
    let mut unreadable = 0;
    if path.parent().is_some() {
        entries.push(Entry::parent());
    }
    for entry in fs::read_dir(path)? {
        match entry.and_then(Entry::from_dir_entry) {
            Ok(entry) => entries.push(entry),
            Err(_) => unreadable += 1,
        }
    }
    Ok((entries, unreadable))
}

pub fn printable(value: &str) -> String {
    value
        .chars()
        .map(|character| {
            if character.is_control() {
                '�'
            } else {
                character
            }
        })
        .collect()
}

pub fn size_label(size: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = size as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{size} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}
