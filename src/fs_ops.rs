use std::{
    fs, io,
    path::{Component, Path, PathBuf},
};

use crate::platform;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Copy,
    Move,
    Delete,
}

impl Operation {
    pub fn label(self) -> &'static str {
        match self {
            Self::Copy => "Copy",
            Self::Move => "Move",
            Self::Delete => "Delete",
        }
    }
}

pub struct Job {
    pub operation: Operation,
    pub sources: Vec<PathBuf>,
    pub target: Option<PathBuf>,
    pub exact_target: bool,
}

impl Job {
    pub fn run(
        self,
        mut progress: impl FnMut(usize),
        cancelled: impl Fn() -> bool,
    ) -> Result<usize, String> {
        let into_directory =
            !self.exact_target && self.target.as_ref().is_some_and(|path| path.is_dir());
        if self.target.is_some() && self.sources.len() > 1 && !into_directory {
            return Err("Choose an existing destination folder for multiple items.".into());
        }

        for (index, source) in self.sources.iter().enumerate() {
            if cancelled() {
                return Err(cancel_message(index, self.sources.len()));
            }
            let result = match &self.target {
                Some(target) => {
                    let destination = if into_directory {
                        target.join(source.file_name().expect("selected entry has a name"))
                    } else {
                        target.clone()
                    };
                    transfer(source, &destination, self.operation, &cancelled)
                }
                None => remove(source),
            };
            if let Err(error) = result {
                if error.kind() == io::ErrorKind::Interrupted && cancelled() {
                    return Err(cancel_message(index, self.sources.len()));
                }
                return Err(format!(
                    "{} failed after {index} of {} completed. {error} (Source: {})",
                    self.operation.label(),
                    self.sources.len(),
                    display_path(source)
                ));
            }
            progress(index + 1);
        }
        Ok(self.sources.len())
    }
}

fn cancel_message(completed: usize, total: usize) -> String {
    format!("Cancelled after {completed} of {total} completed.")
}

fn check_cancelled(cancelled: &impl Fn() -> bool) -> io::Result<()> {
    if cancelled() {
        Err(io::Error::from(io::ErrorKind::Interrupted))
    } else {
        Ok(())
    }
}

pub fn is_link(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // This includes junctions, which must not be traversed during a copy.
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

fn transfer(
    from: &Path,
    to: &Path,
    operation: Operation,
    cancelled: &impl Fn() -> bool,
) -> io::Result<()> {
    let metadata = fs::symlink_metadata(from)?;
    let parent = to
        .parent()
        .ok_or_else(|| io::Error::other("Destination has no parent"))?;
    let real_parent = parent.canonicalize()?;
    if metadata.is_dir() && !is_link(&metadata) && real_parent.starts_with(from.canonicalize()?) {
        return Err(io::Error::other(
            "A directory cannot be moved or copied into itself.",
        ));
    }
    if operation == Operation::Move {
        match platform::rename_exclusive(from, to) {
            Ok(()) => return Ok(()),
            Err(error) if crosses_devices(&error) => {}
            Err(error) => return Err(error),
        }
    }
    match fs::symlink_metadata(to) {
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "Destination already exists.",
            ));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    // Stage under the destination so even a failed recursive copy leaves no published item.
    let staging = tempfile::Builder::new()
        .prefix(concat!(".", env!("CARGO_PKG_NAME"), "-"))
        .tempdir_in(real_parent)?;
    let payload = staging.path().join("payload");
    let result = copy_tree(from, &payload, cancelled).and_then(|()| {
        check_cancelled(cancelled)?;
        platform::rename_exclusive(&payload, to)
    });
    if let Err(error) = result {
        #[cfg(windows)]
        clear_staging_readonly(&payload);
        return Err(error);
    }
    if operation == Operation::Move {
        remove(from).map_err(|error| {
            io::Error::other(format!(
                "The copy was completed, but removing the source failed: {error}"
            ))
        })?;
    }
    Ok(())
}

fn crosses_devices(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::CrossesDevices
        || (cfg!(windows) && error.raw_os_error() == Some(17))
}

fn copy_tree(from: &Path, to: &Path, cancelled: &impl Fn() -> bool) -> io::Result<()> {
    check_cancelled(cancelled)?;
    let metadata = fs::symlink_metadata(from)?;
    if is_link(&metadata) {
        return Err(io::Error::other(format!(
            "Copying links or reparse points is unsupported: {}",
            display_path(from)
        )));
    }
    if metadata.is_dir() {
        fs::create_dir(to)?;
        for child in fs::read_dir(from)? {
            let child = child?;
            copy_tree(&child.path(), &to.join(child.file_name()), cancelled)?;
        }
    } else if metadata.is_file() {
        fs::copy(from, to)?;
        let times = fs::FileTimes::new();
        if let Ok(modified) = metadata.modified() {
            // Some filesystems disallow updating timestamps on a read-only copy.
            if let Ok(file) = fs::File::options().write(true).open(to) {
                let _ = file.set_times(times.set_modified(modified));
            }
        }
    } else {
        return Err(io::Error::other(format!(
            "Unsupported file type: {}",
            display_path(from)
        )));
    }
    Ok(())
}

#[cfg(windows)]
#[allow(
    clippy::permissions_set_readonly_false,
    reason = "This code only clears the Windows read-only attribute on private staging files."
)]
fn clear_staging_readonly(path: &Path) {
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return;
    };
    if is_link(&metadata) {
        return;
    }
    if metadata.is_dir() {
        if let Ok(children) = fs::read_dir(path) {
            for child in children.flatten() {
                clear_staging_readonly(&child.path());
            }
        }
    } else if metadata.permissions().readonly() {
        let mut permissions = metadata.permissions();
        permissions.set_readonly(false);
        let _ = fs::set_permissions(path, permissions);
    }
}

pub fn remove(path: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if is_link(&metadata) {
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if metadata.file_attributes() & 0x10 != 0 {
                return fs::remove_dir(path);
            }
        }
        return fs::remove_file(path);
    }
    if metadata.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

pub fn resolve(directory: &Path, value: &str) -> io::Result<PathBuf> {
    let value = value
        .strip_prefix('"')
        .and_then(|part| part.strip_suffix('"'))
        .unwrap_or(value);
    if value.is_empty() || value.contains('\0') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Enter a valid path.",
        ));
    }
    let path = Path::new(value);
    if let Some(Component::Prefix(prefix)) = path.components().next() {
        use std::path::Prefix;
        match prefix.kind() {
            Prefix::Disk(_) if prefix.as_os_str() == path.as_os_str() => {
                return Ok(PathBuf::from(format!("{value}\\")));
            }
            Prefix::Disk(_) if !path.has_root() => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Use a full drive path, such as D:\\folder.",
                ));
            }
            Prefix::DeviceNS(_) | Prefix::Verbatim(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Use a file or directory path.",
                ));
            }
            _ => {}
        }
    }
    std::path::absolute(directory.join(path))
}

pub fn display_path(path: &Path) -> String {
    let path = path.to_string_lossy();
    #[cfg(windows)]
    {
        if let Some(unc) = path.strip_prefix(r"\\?\UNC\") {
            return format!(r"\\{unc}");
        }
        if let Some(path) = path.strip_prefix(r"\\?\") {
            return path.to_owned();
        }
    }
    path.into_owned()
}

#[cfg(all(test, any(windows, target_os = "linux")))]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn existing_destination_survives_copy_and_move() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let from = directory.path().join("from.txt");
        let to = directory.path().join("to.txt");
        fs::write(&from, "source")?;
        fs::write(&to, "destination")?;
        for operation in [Operation::Copy, Operation::Move] {
            assert!(transfer(&from, &to, operation, &|| false).is_err());
            assert_eq!(fs::read_to_string(&from)?, "source");
            assert_eq!(fs::read_to_string(&to)?, "destination");
        }
        Ok(())
    }

    #[test]
    fn copying_a_directory_into_itself_is_rejected() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let from = directory.path().join("source");
        fs::create_dir(&from)?;
        let to = from.join("inside");
        let error = transfer(&from, &to, Operation::Copy, &|| false).unwrap_err();
        assert!(error.to_string().contains("into itself"));
        assert!(!to.exists());
        Ok(())
    }

    #[test]
    fn cancelled_tree_copy_leaves_no_partial_destination() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let from = directory.path().join("source");
        let to = directory.path().join("destination");
        fs::create_dir(&from)?;
        fs::write(from.join("first.txt"), "first file")?;
        fs::write(from.join("second.txt"), "second file")?;
        let checks = Cell::new(0);
        let cancelled = || {
            checks.set(checks.get() + 1);
            checks.get() == 3
        };
        let error = transfer(&from, &to, Operation::Copy, &cancelled).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Interrupted);
        assert!(from.join("first.txt").is_file() && from.join("second.txt").is_file());
        assert!(!to.exists());
        assert_eq!(fs::read_dir(directory.path())?.count(), 1);
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn rename_can_change_only_the_case_on_windows() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let from = directory.path().join("Archive.txt");
        let to = directory.path().join("archive.txt");
        fs::write(&from, "data")?;
        transfer(&from, &to, Operation::Move, &|| false)?;
        let entry = fs::read_dir(directory.path())?.next().unwrap()?;
        assert_eq!(entry.file_name(), "archive.txt");
        Ok(())
    }
}
