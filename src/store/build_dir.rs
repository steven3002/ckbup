//! The folder of one source build, `downloads/<tool>-<version>.build/`, and
//! its lock file `<tool>-<version>.build.lock`.
//!
//! The folder holds cargo's `target/`, the install root `root/` and
//! `build.log`. It is kept after a failed or interrupted build, so running the
//! command again reuses what cargo compiled, and deleted after a successful
//! install. The downloads sweep deletes one that is unlocked and has not
//! changed for 7 days.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::downloads::{DownloadLock, is_stale, try_lock};
use super::{Layout, StoreError};

const FOLDER_SUFFIX: &str = ".build";
const LOCK_SUFFIX: &str = ".build.lock";
const LOG_FILE: &str = "build.log";

/// A build folder whose lock this run holds. Dropping it releases the lock
/// and keeps the folder.
#[derive(Debug)]
pub struct BuildDir {
    path: PathBuf,
    _lock: DownloadLock,
}

impl BuildDir {
    /// Takes the lock of the build of `tool` at `version` and creates its
    /// folder, or finds the folder an earlier build left. It never waits:
    /// while another run holds the lock, it fails.
    pub fn open(layout: &Layout, tool: &str, version: &str) -> Result<Self, StoreError> {
        open_in(&layout.downloads_dir(), tool, version)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// cargo's target folder.
    pub fn target_dir(&self) -> PathBuf {
        self.path.join("target")
    }

    /// The install root, where cargo puts `bin/` and its records.
    pub fn root_dir(&self) -> PathBuf {
        self.path.join("root")
    }

    /// The copy of cargo's output.
    pub fn log_file(&self) -> PathBuf {
        self.path.join(LOG_FILE)
    }

    /// The bytes of every file in the folder.
    pub fn size(&self) -> u64 {
        folder_size(&self.path)
    }

    /// Deletes the folder after a successful install, then releases the lock.
    pub fn remove(self) -> Result<(), StoreError> {
        fs::remove_dir_all(&self.path).map_err(StoreError::io("cannot remove", &self.path))
    }
}

fn open_in(downloads: &Path, tool: &str, version: &str) -> Result<BuildDir, StoreError> {
    let stem = format!("{tool}-{version}");
    let path = downloads.join(format!("{stem}{FOLDER_SUFFIX}"));
    let lock_path = downloads.join(format!("{stem}{LOCK_SUFFIX}"));
    fs::create_dir_all(downloads).map_err(StoreError::io("cannot create", downloads))?;
    let lock = match try_lock(&lock_path) {
        Ok(Some(lock)) => lock,
        Ok(None) => {
            return Err(StoreError::BuildBusy {
                tool: tool.to_string(),
                version: version.to_string(),
                lock: lock_path,
            });
        }
        Err(err) => return Err(StoreError::io("cannot lock", &lock_path)(err)),
    };
    fs::create_dir_all(&path).map_err(StoreError::io("cannot create", &path))?;
    Ok(BuildDir { path, _lock: lock })
}

/// `<tool>-<version>` when `name` is a build folder or its lock file.
pub(super) fn build_name(name: &str) -> Option<&str> {
    name.strip_suffix(LOCK_SUFFIX)
        .or_else(|| name.strip_suffix(FOLDER_SUFFIX))
        .filter(|stem| !stem.is_empty() && !stem.starts_with('.'))
}

/// Deletes each build folder in `downloads` whose lock is free and whose
/// newest time (the folder's own, `build.log`'s and the lock file's) lies
/// more than 7 days before `now`, with its lock file. Every failure is ignored.
pub(super) fn sweep_builds_at(downloads: &Path, now: SystemTime) {
    let Ok(entries) = fs::read_dir(downloads) else {
        return;
    };
    let stems: BTreeSet<String> = entries
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter_map(|name| build_name(&name).map(str::to_string))
        .collect();
    for stem in stems {
        let folder = downloads.join(format!("{stem}{FOLDER_SUFFIX}"));
        let lock_path = downloads.join(format!("{stem}{LOCK_SUFFIX}"));
        let newest = [folder.clone(), folder.join(LOG_FILE), lock_path.clone()]
            .iter()
            .filter_map(|path| fs::metadata(path).and_then(|meta| meta.modified()).ok())
            .max();
        if !is_stale(newest, now) {
            continue;
        }
        if let Ok(Some(lock)) = try_lock(&lock_path) {
            let _ = fs::remove_dir_all(&folder);
            drop(lock);
        }
    }
}

fn folder_size(dir: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() => folder_size(&entry.path()),
            Ok(_) => entry.metadata().map(|meta| meta.len()).unwrap_or(0),
            Err(_) => 0,
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::fake_home;
    use std::fs::OpenOptions;
    use std::time::Duration;

    const DAY: Duration = Duration::from_secs(24 * 60 * 60);

    fn set_modified(path: &Path, time: SystemTime) {
        OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(time)
            .unwrap();
    }

    #[test]
    fn names_the_folder_its_parts_and_its_lock() {
        let dir = tempfile::tempdir().unwrap();
        let downloads = dir.path().join("downloads");
        let build = open_in(&downloads, "ckb-light-client", "v0.5.4").unwrap();

        let folder = downloads.join("ckb-light-client-v0.5.4.build");
        assert_eq!(build.path(), folder);
        assert_eq!(build.target_dir(), folder.join("target"));
        assert_eq!(build.root_dir(), folder.join("root"));
        assert_eq!(build.log_file(), folder.join("build.log"));
        assert_eq!(
            fake_home::names(&downloads),
            [
                "ckb-light-client-v0.5.4.build",
                "ckb-light-client-v0.5.4.build.lock"
            ]
        );
    }

    #[test]
    fn a_busy_lock_stops_the_second_build_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let first = open_in(dir.path(), "moleculec", "v0.9.2").unwrap();

        let err = open_in(dir.path(), "moleculec", "v0.9.2").unwrap_err();

        assert_eq!(
            err.to_string(),
            format!(
                "another ckbup is building moleculec v0.9.2 ({}); run the command again when it finishes",
                dir.path().join("moleculec-v0.9.2.build.lock").display()
            )
        );
        drop(first);
        open_in(dir.path(), "moleculec", "v0.9.2").unwrap();
    }

    #[test]
    fn a_failed_build_keeps_its_folder_for_the_next_run() {
        let dir = tempfile::tempdir().unwrap();
        let build = open_in(dir.path(), "moleculec", "v0.9.2").unwrap();
        fs::create_dir_all(build.target_dir().join("release")).unwrap();
        fs::write(build.log_file(), b"error: could not compile").unwrap();
        drop(build);

        let again = open_in(dir.path(), "moleculec", "v0.9.2").unwrap();

        assert!(again.target_dir().join("release").is_dir());
        assert_eq!(again.size(), 24);
    }

    #[test]
    fn a_successful_build_removes_its_folder_and_lock() {
        let dir = tempfile::tempdir().unwrap();
        let build = open_in(dir.path(), "moleculec", "v0.9.2").unwrap();
        fs::create_dir_all(build.root_dir().join("bin")).unwrap();

        build.remove().unwrap();

        assert!(fake_home::names(dir.path()).is_empty());
    }

    #[test]
    fn the_sweep_removes_only_old_unlocked_build_folders() {
        let dir = tempfile::tempdir().unwrap();
        let downloads = dir.path();
        let now = SystemTime::now();
        drop(open_in(downloads, "old", "v1.0.0").unwrap());
        drop(open_in(downloads, "recent", "v1.0.0").unwrap());
        let recent_log = downloads.join("recent-v1.0.0.build").join("build.log");
        fs::write(&recent_log, b"").unwrap();
        set_modified(&recent_log, now + 7 * DAY);
        let held = open_in(downloads, "held", "v1.0.0").unwrap();
        fs::write(downloads.join("notes.build.txt"), b"not ckbup's").unwrap();

        sweep_builds_at(downloads, now + 8 * DAY);

        assert_eq!(
            fake_home::names(downloads),
            [
                "held-v1.0.0.build",
                "held-v1.0.0.build.lock",
                "notes.build.txt",
                "recent-v1.0.0.build",
            ]
        );
        drop(held);
    }

    #[test]
    fn only_build_folders_and_their_locks_have_a_build_name() {
        assert_eq!(build_name("fnn-v0.10.1.build"), Some("fnn-v0.10.1"));
        assert_eq!(build_name("fnn-v0.10.1.build.lock"), Some("fnn-v0.10.1"));
        for name in [
            ".build",
            ".tmp1.build",
            "fnn.tar.gz.lock",
            "notes.build.txt",
        ] {
            assert_eq!(build_name(name), None, "{name}");
        }
    }
}
