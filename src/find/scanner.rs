use super::{wide_path, Hit, Output};
use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::Path};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{
            FindClose, FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW, FindNextFileW,
            FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FIND_FIRST_EX_FLAGS,
            FIND_FIRST_EX_LARGE_FETCH, WIN32_FIND_DATAW,
        },
    },
};

struct Directory {
    handle: HANDLE,
    // Keep the first entry until it has been consumed.
    first: Option<WIN32_FIND_DATAW>,
}

impl Drop for Directory {
    fn drop(&mut self) {
        unsafe {
            let _ = FindClose(self.handle);
        }
    }
}

impl Directory {
    unsafe fn open(path: &Path) -> Option<Self> {
        let pattern = wide_path(&path.join("*"));
        let mut entry = WIN32_FIND_DATAW::default();
        let mut open = |flags| {
            FindFirstFileExW(
                PCWSTR(pattern.as_ptr()),
                FindExInfoBasic,
                &mut entry as *mut _ as _,
                FindExSearchNameMatch,
                None,
                flags,
            )
        };
        // Some providers do not support LARGE_FETCH. Basic info avoids fetching
        // DOS short names and supplies all attributes needed below.
        let handle = open(FIND_FIRST_EX_LARGE_FETCH)
            .or_else(|_| open(FIND_FIRST_EX_FLAGS(0)))
            .ok()?;
        Some(Self {
            handle,
            first: Some(entry),
        })
    }

    unsafe fn next(&mut self) -> Option<WIN32_FIND_DATAW> {
        if let Some(entry) = self.first.take() {
            return Some(entry);
        }
        let mut entry = WIN32_FIND_DATAW::default();
        FindNextFileW(self.handle, &mut entry).ok()?;
        Some(entry)
    }
}

pub(super) fn search(root: &Path, needle: &str, output: &Output) {
    unsafe {
        let Some(first) = Directory::open(root) else {
            return;
        };
        let mut path = root.to_path_buf();
        // A DFS stack of handles, not a growing list of all discovered paths.
        // Retained memory is proportional to depth plus the bounded channel.
        let mut stack = vec![first];
        while !output.cancelled() {
            let Some(dir) = stack.last_mut() else {
                return;
            };
            let Some(entry) = dir.next() else {
                stack.pop();
                path.pop();
                continue;
            };
            let attr = entry.dwFileAttributes;
            if !output.settings.accepts(attr) {
                continue;
            }
            let len = entry
                .cFileName
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.cFileName.len());
            let name = OsString::from_wide(&entry.cFileName[..len]);
            if name == "." || name == ".." {
                continue;
            }
            let child = path.join(&name);
            let name = name.to_string_lossy();
            if name.to_lowercase().contains(needle) {
                let hit = Hit {
                    path: child.clone(),
                    label: name.to_string(),
                    name: name.into_owned(),
                    is_dir: attr & FILE_ATTRIBUTE_DIRECTORY.0 != 0,
                    attributes: attr,
                    size: (u64::from(entry.nFileSizeHigh) << 32) | u64::from(entry.nFileSizeLow),
                    modified: (u64::from(entry.ftLastWriteTime.dwHighDateTime) << 32)
                        | u64::from(entry.ftLastWriteTime.dwLowDateTime),
                };
                if !output.send(hit) {
                    return;
                }
            }
            if attr & FILE_ATTRIBUTE_DIRECTORY.0 != 0
                && attr & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0
                && output.settings.search_descends(attr)
                && !output.cancelled()
            {
                if let Some(dir) = Directory::open(&child) {
                    path = child;
                    stack.push(dir);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        collections::BTreeSet,
        os::windows::process::CommandExt,
        path::PathBuf,
        process::Command,
        sync::{
            atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering},
            mpsc::sync_channel,
            Arc,
        },
        time::{Duration, SystemTime, UNIX_EPOCH},
    };
    use windows::Win32::Storage::FileSystem::{
        SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_SYSTEM,
        FILE_FLAGS_AND_ATTRIBUTES,
    };

    struct Fixture {
        root: PathBuf,
        marked: Vec<PathBuf>,
        junctions: Vec<PathBuf>,
    }

    impl Fixture {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let root = std::env::temp_dir().join("opencode").join(format!(
                "rustexplorer-scanner-{}-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                NEXT.fetch_add(1, Ordering::Relaxed),
            ));
            std::fs::create_dir_all(&root).unwrap();
            Self {
                root,
                marked: Vec::new(),
                junctions: Vec::new(),
            }
        }

        fn file(&self, relative: &str) -> PathBuf {
            let path = self.root.join(relative);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, b"scanner fixture").unwrap();
            path
        }

        fn mark(&mut self, relative: &str, attributes: FILE_FLAGS_AND_ATTRIBUTES) {
            let path = self.root.join(relative);
            self.marked.push(path.clone());
            unsafe {
                SetFileAttributesW(PCWSTR(wide_path(&path).as_ptr()), attributes).unwrap();
            }
        }

        fn junction(&mut self, relative: &str, target: &Path) {
            let path = self.root.join(relative);
            // NTFS directory junctions need no elevation or developer mode.
            // These paths are generated fixture paths, never user-supplied.
            let result = Command::new("cmd.exe")
                .args(["/D", "/C"])
                .raw_arg(format!(
                    "mklink /J \"{}\" \"{}\"",
                    path.display(),
                    target.display()
                ))
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "fixture junction: {} {}",
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            );
            self.junctions.push(path);
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            for path in &self.marked {
                unsafe {
                    let _ =
                        SetFileAttributesW(PCWSTR(wide_path(path).as_ptr()), FILE_ATTRIBUTE_NORMAL);
                }
            }
            // Remove links explicitly before deleting the fixture tree.
            for path in &self.junctions {
                let _ = std::fs::remove_dir(path);
            }
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn collect_hits(root: &Path, needle: &str) -> Vec<Hit> {
        let (tx, rx) = sync_channel(2);
        let output = Output::new(
            tx,
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicU8::new(0)),
            super::super::test_settings(),
        );
        let worker_root = root.to_path_buf();
        let needle = needle.to_owned();
        let worker = std::thread::spawn(move || search(&worker_root, &needle, &output));
        let mut found = Vec::new();
        loop {
            match rx.recv_timeout(Duration::from_secs(5)) {
                Ok(hit) => {
                    worker.thread().unpark();
                    found.push(hit);
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                Err(error) => panic!("scanner did not finish fixture: {error}"),
            }
        }
        worker.join().unwrap();
        found
    }

    fn collect(root: &Path, needle: &str) -> BTreeSet<PathBuf> {
        collect_hits(root, needle)
            .into_iter()
            .map(|hit| hit.path.strip_prefix(root).unwrap().to_path_buf())
            .collect()
    }

    fn paths(names: &[&str]) -> BTreeSet<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn fresh_search_observes_create_rename_delete_and_literal_unicode_names() {
        let fixture = Fixture::new();
        fixture.file("branch/first-match.txt");
        fixture.file("sibling/second-match.txt");
        fixture.file("sibling/ТЕСТ [x]+.txt");
        // Legal operator punctuation distinguishes literal matching from a
        // regex query language without using Windows-forbidden characters.
        assert_eq!(
            collect(&fixture.root, "match"),
            paths(&["branch/first-match.txt", "sibling/second-match.txt"])
        );
        fixture.file("created-match.txt");
        assert!(collect(&fixture.root, "match").contains(&PathBuf::from("created-match.txt")));
        std::fs::rename(
            fixture.root.join("branch/first-match.txt"),
            fixture.root.join("branch/renamed.txt"),
        )
        .unwrap();
        assert_eq!(
            collect(&fixture.root, "match"),
            paths(&["created-match.txt", "sibling/second-match.txt"])
        );
        std::fs::remove_file(fixture.root.join("created-match.txt")).unwrap();
        assert_eq!(
            collect(&fixture.root, "match"),
            paths(&["sibling/second-match.txt"])
        );
        assert_eq!(
            collect(&fixture.root, "renamed"),
            paths(&["branch/renamed.txt"])
        );
        assert_eq!(
            collect(&fixture.root, "тест [x]+"),
            paths(&["sibling/ТЕСТ [x]+.txt"])
        );
    }

    #[test]
    fn fallback_materializes_unicode_names_and_enumerated_metadata() {
        let fixture = Fixture::new();
        let path = fixture.file("ТЕСТ 東京 🦀.txt");
        let metadata = std::fs::symlink_metadata(&path).unwrap();
        let expected = Hit::from_metadata(path, &metadata);
        assert_eq!(collect_hits(&fixture.root, "тест 東京 🦀"), [expected]);
        let directory = fixture.root.join("Каталог 東京");
        std::fs::create_dir(&directory).unwrap();
        let metadata = std::fs::symlink_metadata(&directory).unwrap();
        assert_eq!(
            collect_hits(&fixture.root, "каталог"),
            [Hit::from_metadata(directory, &metadata)]
        );
    }

    #[test]
    fn hidden_subtrees_are_pruned_system_only_is_visible_and_explicit_hidden_root_is_searched() {
        let mut fixture = Fixture::new();
        fixture.file("visible-match.txt");
        fixture.file("hidden-file-match.txt");
        fixture.file("system-file-match.txt");
        fixture.file("hidden-dir/match.txt");
        fixture.file("system-dir/match.txt");
        fixture.mark("hidden-file-match.txt", FILE_ATTRIBUTE_HIDDEN);
        fixture.mark("system-file-match.txt", FILE_ATTRIBUTE_SYSTEM);
        fixture.mark("hidden-dir", FILE_ATTRIBUTE_HIDDEN);
        fixture.mark("system-dir", FILE_ATTRIBUTE_SYSTEM);
        assert_eq!(
            collect(&fixture.root, "match"),
            paths(&[
                "visible-match.txt",
                "system-file-match.txt",
                "system-dir/match.txt"
            ])
        );
        assert_eq!(
            collect(&fixture.root.join("hidden-dir"), "match"),
            paths(&["match.txt"])
        );
        assert_eq!(
            collect(&fixture.root.join("system-dir"), "match"),
            paths(&["match.txt"])
        );
    }

    #[test]
    fn reparse_descendants_are_not_followed_and_scope_does_not_leak_to_siblings() {
        let mut fixture = Fixture::new();
        fixture.file("scope/local-match.txt");
        fixture.file("scope-extra/outside-match.txt");
        let scope = fixture.root.join("scope");
        let target = fixture.root.join("scope-extra");
        fixture.junction("scope/link-match", &target);
        fixture.junction("scope/loop-match", &scope);
        assert_eq!(
            collect(&scope, "match"),
            paths(&["local-match.txt", "link-match", "loop-match"])
        );
        // An explicitly selected junction root still enumerates that scope,
        // matching the previous scanner behavior while never following children.
        assert_eq!(
            collect(&scope.join("link-match"), "match"),
            paths(&["outside-match.txt"])
        );
        // Opening and dropping multiple searches closes all enumeration handles;
        // remove/rename of the scope must not be blocked by retained handles.
        assert_eq!(collect(&scope, "outside"), BTreeSet::new());
    }

    #[test]
    fn scanner_cancels_while_bounded_queue_is_full_and_releases_handles() {
        let fixture = Fixture::new();
        for i in 0..32 {
            fixture.file(&format!("nested/{i}-match.txt"));
        }
        let (tx, rx) = sync_channel(1);
        let stop = Arc::new(AtomicBool::new(false));
        let output = Output::new(
            tx,
            stop.clone(),
            Arc::new(AtomicU8::new(0)),
            super::super::test_settings(),
        );
        let root = fixture.root.clone();
        let (finished_tx, finished_rx) = sync_channel(1);
        let worker = std::thread::spawn(move || {
            search(&root, "match", &output);
            finished_tx.send(()).unwrap();
        });
        // Wait until enumeration started; leave the queue undrained thereafter.
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
        stop.store(true, Ordering::Relaxed);
        worker.thread().unpark();
        finished_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        worker.join().unwrap();
        std::fs::rename(fixture.root.join("nested"), fixture.root.join("renamed")).unwrap();
    }
}
