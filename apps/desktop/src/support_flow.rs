use std::{
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
};

#[derive(Default)]
pub(super) enum Review<T> {
    #[default]
    Empty,
    Inspected(T),
    Confirmed(T),
}

impl<T> Review<T> {
    pub(super) fn cancel(&mut self) {
        *self = Self::Empty;
    }

    pub(super) fn confirm(&mut self) -> bool {
        match std::mem::take(self) {
            Self::Inspected(summary) => {
                *self = Self::Confirmed(summary);
                true
            }
            other => {
                *self = other;
                false
            }
        }
    }

    pub(super) fn take_confirmed(&mut self, password: &str, confirmation: &str) -> Option<T> {
        if password != confirmation
            || password.chars().count() < 8
            || !matches!(self, Self::Confirmed(_))
        {
            return None;
        }
        match std::mem::take(self) {
            Self::Confirmed(summary) => Some(summary),
            _ => None,
        }
    }
}

pub(super) fn import(path: &Path, limit: usize) -> Result<Vec<u8>, ()> {
    let file = File::open(path).map_err(|_| ())?;
    if !file.metadata().map_err(|_| ())?.is_file() {
        return Err(());
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ())?;
    if bytes.len() > limit || bytes.is_empty() {
        return Err(());
    }
    Ok(bytes)
}

// Reserve a new destination before storage creates a pending request.
pub(super) fn export(path: &Path, create: impl FnOnce() -> Result<Vec<u8>, ()>) -> Result<(), ()> {
    let mut file = File::create_new(path).map_err(|_| ())?;
    let result = create().and_then(|bytes| {
        file.write_all(&bytes)
            .and_then(|()| file.sync_all())
            .map_err(|_| ())
    });
    drop(file);
    if result.is_err() {
        let _ = std::fs::remove_file(path);
    }
    result
}

#[cfg(windows)]
#[allow(unsafe_code)]
pub(super) fn choose(save: bool, title: &str) -> Result<Option<PathBuf>, ()> {
    use std::os::windows::ffi::OsStringExt as _;
    use windows_sys::Win32::UI::Controls::Dialogs::{
        CommDlgExtendedError, GetOpenFileNameW, GetSaveFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST,
        OFN_NOCHANGEDIR, OFN_NOTESTFILECREATE, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };
    let mut path = vec![0_u16; 32768];
    let title: Vec<_> = title.encode_utf16().chain([0]).collect();
    let filter: Vec<_> = "DzyBills JSON (*.json)\0*.json\0*.*\0*.*\0\0"
        .encode_utf16()
        .collect();
    let extension: Vec<_> = "json\0".encode_utf16().collect();
    // SAFETY: All fields are integer or nullable pointer values valid at zero.
    let mut dialog: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    dialog.lStructSize = u32::try_from(std::mem::size_of::<OPENFILENAMEW>()).map_err(|_| ())?;
    dialog.lpstrTitle = title.as_ptr();
    dialog.lpstrFilter = filter.as_ptr();
    dialog.nFilterIndex = 1;
    dialog.lpstrDefExt = extension.as_ptr();
    dialog.lpstrFile = path.as_mut_ptr();
    dialog.nMaxFile = u32::try_from(path.len()).map_err(|_| ())?;
    dialog.Flags = OFN_EXPLORER
        | OFN_PATHMUSTEXIST
        | OFN_NOCHANGEDIR
        | if save {
            OFN_NOTESTFILECREATE
        } else {
            OFN_FILEMUSTEXIST
        };
    // SAFETY: NUL-terminated buffers and writable path remain alive for the modal call.
    unsafe {
        let ok = if save {
            GetSaveFileNameW(&mut dialog)
        } else {
            GetOpenFileNameW(&mut dialog)
        };
        if ok == 0 {
            return if CommDlgExtendedError() == 0 {
                Ok(None)
            } else {
                Err(())
            };
        }
    }
    let end = path.iter().position(|&unit| unit == 0).ok_or(())?;
    Ok(Some(std::ffi::OsString::from_wide(&path[..end]).into()))
}

#[cfg(not(windows))]
pub(super) fn choose(_: bool, _: &str) -> Result<Option<PathBuf>, ()> {
    Err(())
}
