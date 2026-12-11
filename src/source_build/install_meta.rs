//! What cargo recorded about an install in `.crates2.json` in the install
//! root. cargo creates the file, empty, even when a build fails, so its
//! presence alone proves nothing.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde::Deserialize;

use super::BuildError;

const RECORD_FILE: &str = ".crates2.json";

/// The installed executables and where they came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallMeta {
    /// File names in `<root>/bin`; on Windows they end in `.exe`.
    pub bins: Vec<String>,
    /// The full commit of a git build.
    pub commit: Option<String>,
    /// The first line of `rustc -vV` of the compiler that built it.
    pub rustc: String,
}

#[derive(Deserialize)]
struct Crates2 {
    installs: BTreeMap<String, Install>,
}

#[derive(Deserialize)]
struct Install {
    bins: Vec<String>,
    #[serde(default)]
    rustc: String,
}

/// The install of `package` recorded in `root`.
pub fn read(root: &Path, package: &str) -> Result<InstallMeta, BuildError> {
    let path = root.join(RECORD_FILE);
    let missing = || BuildError::NoInstallRecord {
        package: package.to_string(),
        path: path.clone(),
    };
    let text = fs::read_to_string(&path).map_err(|_| missing())?;
    parse(&text, package).ok_or_else(missing)
}

/// The entry of `package` in the text of `.crates2.json`. Its key reads
/// `<package> <version> (<source>)`, and a git source ends in `#<commit>`.
pub fn parse(text: &str, package: &str) -> Option<InstallMeta> {
    let record: Crates2 = serde_json::from_str(text).ok()?;
    let (key, install) = record
        .installs
        .into_iter()
        .find(|(key, _)| key.split(' ').next() == Some(package))?;
    if install.bins.is_empty() {
        return None;
    }
    let commit = key
        .contains("(git+")
        .then(|| key.rsplit_once('#'))
        .flatten()
        .map(|(_, commit)| commit.trim_end_matches(')').to_string())
        .filter(|commit| !commit.is_empty());
    Some(InstallMeta {
        bins: install.bins,
        commit,
        rustc: install.rustc.lines().next().unwrap_or_default().to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIGHT_CLIENT: &str =
        include_str!("../../tests/data/ckb-light-client-v0.5.4-git.crates2.json");
    const MOLECULEC: &str = include_str!("../../tests/data/moleculec-0.9.2-crates-io.crates2.json");

    #[test]
    fn a_git_build_records_its_bins_and_full_commit() {
        assert_eq!(
            parse(LIGHT_CLIENT, "ckb-light-client"),
            Some(InstallMeta {
                bins: vec!["ckb-light-client".to_string()],
                commit: Some("778590aa3ad7f71ee80b2d4c54af02c42e2dfa25".to_string()),
                rustc: "rustc 1.92.0 (ded5c06cf 2025-12-08)".to_string(),
            })
        );
    }

    #[test]
    fn a_crates_io_build_records_its_bins_and_no_commit() {
        assert_eq!(
            parse(MOLECULEC, "moleculec"),
            Some(InstallMeta {
                bins: vec![
                    "moleculec".to_string(),
                    "moleculec-c".to_string(),
                    "moleculec-rust".to_string(),
                    "moleculec-rust-lazy-reader".to_string(),
                ],
                commit: None,
                rustc: "rustc 1.95.0 (59807616e 2026-04-14)".to_string(),
            })
        );
    }

    #[test]
    fn an_empty_or_unrelated_record_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".crates2.json");
        assert!(matches!(
            read(dir.path(), "moleculec"),
            Err(BuildError::NoInstallRecord { .. })
        ));
        fs::write(&path, "").unwrap();
        let err = read(dir.path(), "moleculec").unwrap_err();
        assert_eq!(
            err.to_string(),
            format!(
                "cargo reported success but recorded no install of moleculec in {}",
                path.display()
            )
        );
        fs::write(&path, "{\"installs\":{}}").unwrap();
        assert!(read(dir.path(), "moleculec").is_err());
        fs::write(&path, MOLECULEC).unwrap();
        assert!(read(dir.path(), "ckb-debugger").is_err());
        assert_eq!(read(dir.path(), "moleculec").unwrap().bins.len(), 4);
    }
}
