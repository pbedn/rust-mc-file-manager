use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use unicode_width::UnicodeWidthStr;

use crate::fs_ops;

const LIMIT: usize = 1024 * 1024;
const BOM: &[u8] = &[0xef, 0xbb, 0xbf];

fn read_preview(path: &Path) -> io::Result<(Vec<u8>, bool)> {
    if !path.metadata()?.is_file() {
        return Err(io::Error::other("Choose a regular file."));
    }
    let mut bytes = Vec::new();
    File::open(path)?
        .take((LIMIT + 1) as u64)
        .read_to_end(&mut bytes)?;
    let truncated = bytes.len() > LIMIT;
    bytes.truncate(LIMIT);
    Ok((bytes, truncated))
}

fn as_text(bytes: &[u8], truncated: bool) -> Option<&str> {
    let bytes = bytes.strip_prefix(BOM).unwrap_or(bytes);
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) if truncated && error.error_len().is_none() => {
            std::str::from_utf8(&bytes[..error.valid_up_to()]).ok()?
        }
        Err(_) => return None,
    };
    (!text
        .bytes()
        .any(|byte| matches!(byte, 0..=8 | 11..=12 | 14..=31)))
    .then_some(text)
}

pub struct Viewer {
    pub path: PathBuf,
    pub truncated: bool,
    pub hex: bool,
    pub top: usize,
    pub left: usize,
    bytes: Vec<u8>,
    lines: Option<Vec<String>>,
}

impl Viewer {
    pub fn open(path: PathBuf) -> io::Result<Self> {
        let (bytes, truncated) = read_preview(&path)?;
        let lines =
            as_text(&bytes, truncated).map(|text| text.lines().map(text_for_display).collect());
        Ok(Self {
            path,
            truncated,
            hex: lines.is_none(),
            top: 0,
            left: 0,
            bytes,
            lines,
        })
    }

    pub fn rows(&self) -> usize {
        if self.hex {
            self.bytes.len().div_ceil(16)
        } else {
            self.lines.as_ref().map_or(0, Vec::len)
        }
    }

    pub fn line(&self, index: usize) -> Option<String> {
        if self.hex {
            let start = index * 16;
            let bytes = self.bytes.get(start..(start + 16).min(self.bytes.len()))?;
            let hex = bytes
                .iter()
                .map(|byte| format!("{byte:02X} "))
                .collect::<String>();
            let ascii = bytes
                .iter()
                .map(|&byte| {
                    if byte.is_ascii_graphic() || byte == b' ' {
                        char::from(byte)
                    } else {
                        '.'
                    }
                })
                .collect::<String>();
            Some(format!("{start:08X}  {hex:48}  {ascii}"))
        } else {
            self.lines.as_ref()?.get(index).cloned()
        }
    }

    pub fn key(&mut self, code: KeyCode, page: usize) {
        match code {
            KeyCode::F(3) if self.lines.is_some() => {
                self.hex = !self.hex;
                self.top = 0;
                self.left = 0;
            }
            KeyCode::Up => self.top = self.top.saturating_sub(1),
            KeyCode::Down => self.top += 1,
            KeyCode::PageUp => self.top = self.top.saturating_sub(page),
            KeyCode::PageDown => self.top += page,
            KeyCode::Home => {
                self.top = 0;
                self.left = 0;
            }
            KeyCode::End => self.top = self.rows(),
            KeyCode::Left => self.left = self.left.saturating_sub(4),
            KeyCode::Right => self.left += 4,
            _ => {}
        }
        self.top = self.top.min(self.rows().saturating_sub(page));
    }
}

struct EditLine {
    text: String,
    ending: &'static str,
}

pub struct Editor {
    pub path: PathBuf,
    pub row: usize,
    column: usize,
    pub top: usize,
    pub left: usize,
    pub dirty: bool,
    lines: Vec<EditLine>,
    original: Option<Vec<u8>>,
    default_ending: &'static str,
}

impl Editor {
    pub fn open(path: PathBuf) -> io::Result<Self> {
        let metadata = fs::symlink_metadata(&path)?;
        if fs_ops::is_link(&metadata) || metadata.permissions().readonly() {
            return Err(io::Error::other(
                "Choose a writable file that is not a link.",
            ));
        }
        let (original, truncated) = read_preview(&path)?;
        if truncated {
            return Err(io::Error::other(
                "The editor supports UTF-8 text files up to 1 MiB.",
            ));
        }
        Self::from_bytes(path, Some(original))
    }

    pub fn new_file(path: PathBuf) -> io::Result<Self> {
        if !path.parent().is_some_and(Path::is_dir) {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "Choose an existing parent directory.",
            ));
        }
        match fs::symlink_metadata(&path) {
            Ok(_) => Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "A file or directory already exists at that path.",
            )),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Self::from_bytes(path, None),
            Err(error) => Err(error),
        }
    }

    fn from_bytes(path: PathBuf, original: Option<Vec<u8>>) -> io::Result<Self> {
        let text = as_text(original.as_deref().unwrap_or_default(), false)
            .ok_or_else(|| io::Error::other("The editor supports UTF-8 text files up to 1 MiB."))?;
        let mut lines: Vec<_> = text
            .split_inclusive('\n')
            .map(|line| {
                if let Some(text) = line.strip_suffix("\r\n") {
                    EditLine {
                        text: text.into(),
                        ending: "\r\n",
                    }
                } else if let Some(text) = line.strip_suffix('\n') {
                    EditLine {
                        text: text.into(),
                        ending: "\n",
                    }
                } else {
                    EditLine {
                        text: line.into(),
                        ending: "",
                    }
                }
            })
            .collect();
        if text.is_empty() || text.ends_with('\n') {
            lines.push(EditLine {
                text: String::new(),
                ending: "",
            });
        }
        let default_ending = lines
            .iter()
            .find(|line| !line.ending.is_empty())
            .map_or(if cfg!(windows) { "\r\n" } else { "\n" }, |line| {
                line.ending
            });
        Ok(Self {
            path,
            row: 0,
            column: 0,
            top: 0,
            left: 0,
            dirty: original.is_none(),
            lines,
            original,
            default_ending,
        })
    }

    pub fn save(&mut self) -> io::Result<()> {
        if !self.dirty {
            return Ok(());
        }
        let mut bytes = Vec::new();
        if self
            .original
            .as_ref()
            .is_some_and(|original| original.starts_with(BOM))
        {
            bytes.extend_from_slice(BOM);
        }
        for line in &self.lines {
            bytes.extend_from_slice(line.text.as_bytes());
            bytes.extend_from_slice(line.ending.as_bytes());
        }
        if bytes.len() > LIMIT {
            return Err(io::Error::other("The edited text exceeds the 1 MiB limit."));
        }
        let parent = self
            .path
            .parent()
            .ok_or_else(|| io::Error::other("The file has no parent folder."))?;
        let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
        temporary.write_all(&bytes)?;
        temporary.as_file().sync_all()?;
        if let Some(original) = &self.original {
            let metadata = fs::symlink_metadata(&self.path)?;
            if fs_ops::is_link(&metadata)
                || metadata.permissions().readonly()
                || !metadata.is_file()
                || metadata.len() != original.len() as u64
                || !matches!(read_preview(&self.path)?, (current, false) if current == *original)
            {
                return Err(io::Error::other(
                    "The file changed on disk. Your edits are still open.",
                ));
            }
            temporary
                .as_file()
                .set_permissions(metadata.permissions())?;
            temporary.persist(&self.path)?;
        } else {
            temporary.persist_noclobber(&self.path)?;
        }
        self.original = Some(bytes);
        self.dirty = false;
        Ok(())
    }

    pub fn line(&self, index: usize) -> Option<String> {
        self.lines
            .get(index)
            .map(|line| text_for_display(&line.text))
    }

    pub fn visual_column(&self) -> usize {
        text_for_display(&self.lines[self.row].text[..self.column]).width()
    }

    pub fn scroll_to_cursor(&mut self, width: usize, height: usize) {
        let column = self.visual_column();
        self.top = self
            .top
            .min(self.row)
            .max((self.row + 1).saturating_sub(height));
        self.left = self
            .left
            .min(column)
            .max((column + 1).saturating_sub(width));
    }

    pub fn key(&mut self, event: KeyEvent, page: usize) {
        match event.code {
            KeyCode::Up => self.change_row(self.row.saturating_sub(1)),
            KeyCode::Down => self.change_row(self.row + 1),
            KeyCode::PageUp => self.change_row(self.row.saturating_sub(page)),
            KeyCode::PageDown => self.change_row(self.row + page),
            KeyCode::Home => self.column = 0,
            KeyCode::End => self.column = self.lines[self.row].text.len(),
            KeyCode::Left if self.column > 0 => {
                self.column = previous(&self.lines[self.row].text, self.column);
            }
            KeyCode::Left if self.row > 0 => {
                self.row -= 1;
                self.column = self.lines[self.row].text.len();
            }
            KeyCode::Right if self.column < self.lines[self.row].text.len() => {
                self.column = next(&self.lines[self.row].text, self.column);
            }
            KeyCode::Right if self.row + 1 < self.lines.len() => {
                self.row += 1;
                self.column = 0;
            }
            KeyCode::Enter => {
                let line = &mut self.lines[self.row];
                let text = line.text.split_off(self.column);
                let ending = std::mem::replace(&mut line.ending, self.default_ending);
                self.row += 1;
                self.column = 0;
                self.lines.insert(self.row, EditLine { text, ending });
                self.dirty = true;
            }
            KeyCode::Tab => self.insert('\t'),
            KeyCode::Backspace if self.column > 0 => {
                let line = &mut self.lines[self.row].text;
                let start = previous(line, self.column);
                line.drain(start..self.column);
                self.column = start;
                self.dirty = true;
            }
            KeyCode::Backspace if self.row > 0 => {
                self.row -= 1;
                self.column = self.lines[self.row].text.len();
                self.join_next();
            }
            KeyCode::Delete if self.column < self.lines[self.row].text.len() => {
                self.lines[self.row].text.remove(self.column);
                self.dirty = true;
            }
            KeyCode::Delete if self.row + 1 < self.lines.len() => self.join_next(),
            KeyCode::Char(character) if text_key(event) => self.insert(character),
            _ => {}
        }
    }

    fn change_row(&mut self, row: usize) {
        self.row = row.min(self.lines.len() - 1);
        let text = &self.lines[self.row].text;
        self.column = text.floor_char_boundary(self.column.min(text.len()));
    }

    fn insert(&mut self, character: char) {
        self.lines[self.row].text.insert(self.column, character);
        self.column += character.len_utf8();
        self.dirty = true;
    }

    fn join_next(&mut self) {
        let next = self.lines.remove(self.row + 1);
        self.lines[self.row].text.push_str(&next.text);
        self.lines[self.row].ending = next.ending;
        self.dirty = true;
    }
}

pub fn previous(text: &str, position: usize) -> usize {
    text[..position]
        .char_indices()
        .next_back()
        .map_or(0, |(index, _)| index)
}

pub fn next(text: &str, position: usize) -> usize {
    text[position..]
        .chars()
        .next()
        .map_or(position, |character| position + character.len_utf8())
}

pub fn text_key(event: KeyEvent) -> bool {
    let KeyCode::Char(character) = event.code else {
        return false;
    };
    let command =
        event.modifiers & (KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER);
    // Windows reports AltGr characters with both Control and Alt set.
    !character.is_control()
        && (command.is_empty()
            || (cfg!(windows)
                && !character.is_ascii()
                && command == KeyModifiers::CONTROL | KeyModifiers::ALT))
}

pub fn text_for_display(text: &str) -> String {
    let mut output = String::new();
    for character in text.chars() {
        match character {
            '\t' => output.push_str("    "),
            character if character.is_control() => output.push('�'),
            character => output.push(character),
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_preserves_bom_and_existing_line_endings() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("sample.txt");
        fs::write(&path, b"\xef\xbb\xbfFirst\r\nSecond\nThird")?;
        let mut editor = Editor::open(path.clone())?;
        editor.key(KeyEvent::new(KeyCode::Char('!'), KeyModifiers::NONE), 10);
        editor.save()?;
        assert_eq!(fs::read(&path)?, b"\xef\xbb\xbf!First\r\nSecond\nThird");
        Ok(())
    }

    #[test]
    fn editor_keeps_unsaved_changes_when_the_file_changes_externally() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("sample.txt");
        fs::write(&path, b"original")?;
        let mut editor = Editor::open(path.clone())?;
        editor.key(KeyEvent::new(KeyCode::Char('!'), KeyModifiers::NONE), 10);
        fs::write(&path, b"external")?;
        assert!(editor.save().is_err());
        assert_eq!(fs::read(&path)?, b"external");
        assert!(editor.dirty);
        assert_eq!(editor.line(0).as_deref(), Some("!original"));
        Ok(())
    }

    #[test]
    fn new_file_cannot_overwrite_a_file_created_after_opening() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("new.txt");
        let mut editor = Editor::new_file(path.clone())?;
        fs::write(&path, "other file")?;
        assert!(editor.save().is_err());
        assert_eq!(fs::read_to_string(&path)?, "other file");
        assert!(editor.dirty);
        fs::remove_file(&path)?;
        editor.save()?;
        assert!(path.is_file());
        assert_eq!(fs::metadata(&path)?.len(), 0);
        Ok(())
    }
}
