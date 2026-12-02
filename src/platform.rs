use std::{io, path::Path, process::Command};

#[cfg(windows)]
mod windows {
    use std::{ffi::OsStr, io, os::windows::ffi::OsStrExt, path::Path, ptr};

    use windows_sys::Win32::{
        Storage::FileSystem::{GetLogicalDrives, MoveFileExW},
        UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
    };

    fn wide(value: &OsStr) -> io::Result<Vec<u16>> {
        let mut data: Vec<u16> = value.encode_wide().collect();
        if data.contains(&0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Path contains a NUL",
            ));
        }
        data.push(0);
        Ok(data)
    }

    pub fn drives() -> Vec<String> {
        // GetLogicalDrives takes no pointers and returns one bit per drive letter.
        let mask = unsafe { GetLogicalDrives() };
        (0..26)
            .filter(|letter| mask & (1 << letter) != 0)
            .map(|letter| format!("{}:\\", char::from(b'A' + letter)))
            .collect()
    }

    pub fn open(path: &Path) -> io::Result<()> {
        let file = wide(path.as_os_str())?;
        let verb = wide(OsStr::new("open"))?;
        let directory = path.parent().map(|dir| wide(dir.as_os_str())).transpose()?;
        // The UTF-16 buffers are terminated and live for the duration of the call.
        let result = unsafe {
            ShellExecuteW(
                ptr::null_mut(),
                verb.as_ptr(),
                file.as_ptr(),
                ptr::null(),
                directory.as_ref().map_or(ptr::null(), |dir| dir.as_ptr()),
                SW_SHOWNORMAL,
            )
        } as isize;
        if result > 32 {
            Ok(())
        } else {
            Err(io::Error::other(format!(
                "Windows could not open this file (ShellExecute error {result})"
            )))
        }
    }

    pub fn rename_exclusive(from: &Path, to: &Path) -> io::Result<()> {
        fn full_name(path: &Path) -> io::Result<Vec<u16>> {
            let parent = path
                .parent()
                .ok_or_else(|| io::Error::other("Path has no parent"))?;
            let name = path
                .file_name()
                .ok_or_else(|| io::Error::other("Path has no name"))?;
            wide(parent.canonicalize()?.join(name).as_os_str())
        }

        let from = full_name(from)?;
        let to = full_name(to)?;
        // With flags zero Windows refuses an existing destination and a cross-volume rename.
        if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

#[cfg(windows)]
pub use windows::{drives, open, rename_exclusive};

#[cfg(not(windows))]
pub fn drives() -> Vec<String> {
    vec!["/".to_owned()]
}

#[cfg(not(windows))]
pub fn open(path: &Path) -> io::Result<()> {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    Command::new(opener).arg(path).spawn().map(|_| ())
}

#[cfg(target_os = "linux")]
pub fn rename_exclusive(from: &Path, to: &Path) -> io::Result<()> {
    rustix::fs::renameat_with(
        rustix::fs::CWD,
        from,
        rustix::fs::CWD,
        to,
        rustix::fs::RenameFlags::NOREPLACE,
    )?;
    Ok(())
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn rename_exclusive(_from: &Path, _to: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Exclusive rename is available on Windows and Linux",
    ))
}

pub fn shell(directory: &Path) -> io::Result<()> {
    let (variable, fallback) = if cfg!(windows) {
        ("COMSPEC", "cmd.exe")
    } else {
        ("SHELL", "/bin/sh")
    };
    Command::new(std::env::var_os(variable).unwrap_or_else(|| fallback.into()))
        .current_dir(directory)
        .status()?;
    Ok(())
}
