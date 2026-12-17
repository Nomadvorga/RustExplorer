//! Undo records for operations initiated by the native file view. Completion
//! callbacks supply the actual resulting path, including collision renames.
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
};
use windows::{
    core::*,
    Win32::{Foundation::*, Storage::FileSystem::*, UI::Shell::*},
};

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateFileW(
        path: *const u16,
        access: u32,
        share: u32,
        security: *const u8,
        disposition: u32,
        flags: u32,
        template: isize,
    ) -> isize;
}

#[derive(Clone, PartialEq, Eq)]
struct Identity {
    volume: u32,
    file: u64,
    created: u64,
}
#[derive(Clone)]
struct Stamp {
    identity: Identity,
    written: u64,
    bytes: u64,
    directory: bool,
}
fn ticks(time: FILETIME) -> u64 {
    (time.dwHighDateTime as u64) << 32 | time.dwLowDateTime as u64
}
fn stamp(path: &Path) -> Result<Stamp> {
    unsafe {
        let wide = super::model::wide_path(path);
        let raw = CreateFileW(
            wide.as_ptr(),
            0,
            (FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0,
            std::ptr::null(),
            OPEN_EXISTING.0,
            FILE_FLAG_BACKUP_SEMANTICS.0,
            0,
        );
        if raw == -1 {
            return Err(Error::from_win32());
        }
        let handle = HANDLE(raw as _);
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        let result = GetFileInformationByHandle(handle, &mut info);
        let _ = CloseHandle(handle);
        result?;
        Ok(Stamp {
            identity: Identity {
                volume: info.dwVolumeSerialNumber,
                file: (info.nFileIndexHigh as u64) << 32 | info.nFileIndexLow as u64,
                created: ticks(info.ftCreationTime),
            },
            written: ticks(info.ftLastWriteTime),
            bytes: (info.nFileSizeHigh as u64) << 32 | info.nFileSizeLow as u64,
            directory: info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0,
        })
    }
}
enum Record {
    Created(PathBuf, Stamp),
    Renamed(PathBuf, PathBuf, Identity),
}
thread_local! { static RECORDS: RefCell<Vec<Record>> = const { RefCell::new(Vec::new()) }; }
fn push(record: Record) {
    RECORDS.with(|records| {
        let mut r = records.borrow_mut();
        if r.len() == 64 {
            r.remove(0);
        }
        r.push(record);
    });
}
fn changed() -> Error {
    Error::new(
        E_FAIL,
        "Элемент изменён или заменён после операции; отмена не выполнена.",
    )
}
fn apply(record: &Record) -> Result<()> {
    match record {
        Record::Created(path, original) => {
            let current = stamp(path)?;
            if current.identity != original.identity
                || (!original.directory
                    && (current.written != original.written || current.bytes != original.bytes))
            {
                return Err(changed());
            }
            // remove_dir deliberately refuses a nonempty folder. Undo never
            // recursively removes files added after its creation.
            if original.directory {
                std::fs::remove_dir(path)?;
            } else {
                std::fs::remove_file(path)?;
            }
        }
        Record::Renamed(before, after, identity) => {
            if stamp(after)?.identity != *identity {
                return Err(changed());
            }
            // MoveFileW atomically refuses an occupied destination. Rust's
            // fs::rename uses replacement semantics on Windows.
            let from = super::model::wide_path(after);
            let to = super::model::wide_path(before);
            unsafe {
                MoveFileW(PCWSTR(from.as_ptr()), PCWSTR(to.as_ptr()))?;
            }
        }
    }
    Ok(())
}
pub fn undo() -> Result<bool> {
    RECORDS.with(|records| {
        let mut records = records.borrow_mut();
        let Some(last) = records.last() else {
            return Ok(false);
        };
        apply(last)?;
        records.pop();
        Ok(true)
    })
}

#[implement(IFileOperationProgressSink)]
struct Tracker {
    original: RefCell<Option<PathBuf>>,
}
pub fn tracker() -> IFileOperationProgressSink {
    Tracker {
        original: RefCell::new(None),
    }
    .into()
}
unsafe fn path(item: Ref<'_, IShellItem>) -> Option<PathBuf> {
    item.as_ref()
        .and_then(|item| crate::location::name(item, SIGDN_FILESYSPATH))
        .map(PathBuf::from)
}
#[allow(non_snake_case)]
impl IFileOperationProgressSink_Impl for Tracker_Impl {
    fn StartOperations(&self) -> Result<()> {
        Ok(())
    }
    fn FinishOperations(&self, _: HRESULT) -> Result<()> {
        Ok(())
    }
    fn PreRenameItem(&self, _: u32, item: Ref<'_, IShellItem>, _: &PCWSTR) -> Result<()> {
        *self.original.borrow_mut() = unsafe { path(item) };
        Ok(())
    }
    fn PostRenameItem(
        &self,
        _: u32,
        _: Ref<'_, IShellItem>,
        _: &PCWSTR,
        result: HRESULT,
        new: Ref<'_, IShellItem>,
    ) -> Result<()> {
        if result.is_ok() {
            if let (Some(before), Some(after)) =
                (self.original.borrow_mut().take(), unsafe { path(new) })
            {
                if let Ok(info) = stamp(&after) {
                    push(Record::Renamed(before, after, info.identity));
                }
            }
        }
        Ok(())
    }
    fn PreMoveItem(
        &self,
        _: u32,
        _: Ref<'_, IShellItem>,
        _: Ref<'_, IShellItem>,
        _: &PCWSTR,
    ) -> Result<()> {
        Ok(())
    }
    fn PostMoveItem(
        &self,
        _: u32,
        _: Ref<'_, IShellItem>,
        _: Ref<'_, IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<'_, IShellItem>,
    ) -> Result<()> {
        Ok(())
    }
    fn PreCopyItem(
        &self,
        _: u32,
        _: Ref<'_, IShellItem>,
        _: Ref<'_, IShellItem>,
        _: &PCWSTR,
    ) -> Result<()> {
        Ok(())
    }
    fn PostCopyItem(
        &self,
        _: u32,
        _: Ref<'_, IShellItem>,
        _: Ref<'_, IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<'_, IShellItem>,
    ) -> Result<()> {
        Ok(())
    }
    fn PreDeleteItem(&self, _: u32, _: Ref<'_, IShellItem>) -> Result<()> {
        Ok(())
    }
    fn PostDeleteItem(
        &self,
        _: u32,
        _: Ref<'_, IShellItem>,
        _: HRESULT,
        _: Ref<'_, IShellItem>,
    ) -> Result<()> {
        Ok(())
    }
    fn PreNewItem(&self, _: u32, _: Ref<'_, IShellItem>, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn PostNewItem(
        &self,
        _: u32,
        _: Ref<'_, IShellItem>,
        _: &PCWSTR,
        _: &PCWSTR,
        _: u32,
        result: HRESULT,
        new: Ref<'_, IShellItem>,
    ) -> Result<()> {
        if result.is_ok() {
            if let Some(path) = unsafe { path(new) } {
                if let Ok(info) = stamp(&path) {
                    push(Record::Created(path, info));
                }
            }
        }
        Ok(())
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> Result<()> {
        Ok(())
    }
    fn ResetTimer(&self) -> Result<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> Result<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn undo_refuses_changed_files_nonempty_folders_and_rename_conflicts() {
        let root = std::env::temp_dir().join(format!(
            "native-undo-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let file = root.join("created.txt");
        std::fs::write(&file, "original").unwrap();
        let creation = Record::Created(file.clone(), stamp(&file).unwrap());
        std::fs::write(&file, "user added data").unwrap();
        assert!(apply(&creation).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "user added data");
        let dir = root.join("created");
        std::fs::create_dir(&dir).unwrap();
        let creation = Record::Created(dir.clone(), stamp(&dir).unwrap());
        std::fs::write(dir.join("kept.txt"), "keep").unwrap();
        assert!(apply(&creation).is_err());
        let moved = root.join("renamed.txt");
        std::fs::rename(&file, &moved).unwrap();
        let rename = Record::Renamed(file.clone(), moved.clone(), stamp(&moved).unwrap().identity);
        std::fs::write(&file, "new occupant").unwrap();
        assert!(apply(&rename).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "new occupant");
        std::fs::remove_file(&file).unwrap();
        apply(&rename).unwrap();
        assert!(!moved.exists());
        std::fs::remove_dir_all(root).unwrap();
    }
}
