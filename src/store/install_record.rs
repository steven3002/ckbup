//! The install record `.ckbup.toml` in a version folder: the release archive
//! the version came from and its build variant, so that `update` keeps a
//! portable build portable; or, for a version built from source, what cargo
//! built it from and with which Rust.
//!
//! It is written only into the staged folder of a new install. Version folders
//! from before records existed have none and are never rewritten.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::StoreError;
use crate::tools::Variant;

const RECORD_FILE: &str = ".ckbup.toml";
/// The `source` value of a version built from source.
const CARGO_SOURCE: &str = "cargo";
/// The `registry` value of a crates.io build.
const CRATES_IO: &str = "crates.io";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallRecord {
    /// Unpacked from the release archive `archive`.
    Release { archive: String, variant: Variant },
    /// Built from source with `cargo install`.
    Source(SourceRecord),
}

/// What a source build installed, and what it was built with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceRecord {
    /// The cargo package.
    pub package: String,
    pub origin: SourceOrigin,
    /// The pinned Rust version, or `default` for the user's default toolchain.
    pub toolchain: String,
    /// The first line of `rustc -vV` of the toolchain that built it.
    pub rustc: String,
    /// The release archive its `config/` came from.
    pub configs: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceOrigin {
    /// The crates.io package at the same version.
    CratesIo,
    /// The git repository `url`, at the full commit cargo built.
    Git { url: String, commit: String },
}

/// The file's fields; which ones are present depends on the kind of record.
#[derive(Default, Serialize, Deserialize)]
struct RecordFile {
    #[serde(skip_serializing_if = "Option::is_none")]
    archive: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    variant: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    package: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    registry: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    git: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    commit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    toolchain: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rustc: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    configs: Option<String>,
}

impl InstallRecord {
    /// Writes the record into `dir`, the staged folder of a new version.
    pub fn write_to(&self, dir: &Path) -> Result<(), StoreError> {
        let text = toml::to_string(&self.to_file()).expect("strings always serialize to TOML");
        let path = dir.join(RECORD_FILE);
        fs::write(&path, text).map_err(StoreError::io("cannot write", &path))
    }

    /// The record of the version folder `dir`. `None` when it has none, as
    /// with versions installed before records existed, or when the record
    /// cannot be read.
    pub fn read_from(dir: &Path) -> Option<Self> {
        let text = fs::read_to_string(dir.join(RECORD_FILE)).ok()?;
        Self::from_file(toml::from_str(&text).ok()?)
    }

    pub fn is_source_build(&self) -> bool {
        matches!(self, InstallRecord::Source(_))
    }

    fn to_file(&self) -> RecordFile {
        match self {
            InstallRecord::Release { archive, variant } => RecordFile {
                archive: Some(archive.clone()),
                variant: Some(variant_name(*variant).to_string()),
                ..RecordFile::default()
            },
            InstallRecord::Source(record) => {
                let (registry, git, commit) = match &record.origin {
                    SourceOrigin::CratesIo => (Some(CRATES_IO.to_string()), None, None),
                    SourceOrigin::Git { url, commit } => {
                        (None, Some(url.clone()), Some(commit.clone()))
                    }
                };
                RecordFile {
                    source: Some(CARGO_SOURCE.to_string()),
                    package: Some(record.package.clone()),
                    registry,
                    git,
                    commit,
                    toolchain: Some(record.toolchain.clone()),
                    rustc: Some(record.rustc.clone()),
                    configs: record.configs.clone(),
                    ..RecordFile::default()
                }
            }
        }
    }

    fn from_file(file: RecordFile) -> Option<Self> {
        if file.source.as_deref() != Some(CARGO_SOURCE) {
            return Some(InstallRecord::Release {
                archive: file.archive?,
                variant: variant_from_name(file.variant.as_deref()?)?,
            });
        }
        let origin = match (file.registry.as_deref(), file.git, file.commit) {
            (Some(CRATES_IO), None, None) => SourceOrigin::CratesIo,
            (None, Some(url), Some(commit)) => SourceOrigin::Git { url, commit },
            _ => return None,
        };
        Some(InstallRecord::Source(SourceRecord {
            package: file.package?,
            origin,
            toolchain: file.toolchain?,
            rustc: file.rustc?,
            configs: file.configs,
        }))
    }
}

fn variant_name(variant: Variant) -> &'static str {
    match variant {
        Variant::Standard => "standard",
        Variant::Portable => "portable",
    }
}

fn variant_from_name(name: &str) -> Option<Variant> {
    match name {
        "standard" => Some(Variant::Standard),
        "portable" => Some(Variant::Portable),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_and_reads_the_archive_and_variant() {
        let dir = tempfile::tempdir().unwrap();
        let record = InstallRecord::Release {
            archive: "fnn_v0.10.1-x86_64-linux-portable.tar.gz".to_string(),
            variant: Variant::Portable,
        };

        record.write_to(dir.path()).unwrap();

        assert_eq!(
            fs::read_to_string(dir.path().join(".ckbup.toml")).unwrap(),
            "archive = \"fnn_v0.10.1-x86_64-linux-portable.tar.gz\"\nvariant = \"portable\"\n"
        );
        assert_eq!(InstallRecord::read_from(dir.path()), Some(record));
    }

    #[test]
    fn a_git_source_build_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let record = InstallRecord::Source(SourceRecord {
            package: "ckb-light-client".to_string(),
            origin: SourceOrigin::Git {
                url: "https://github.com/nervosnetwork/ckb-light-client".to_string(),
                commit: "778590aa3ad7f71ee80b2d4c54af02c42e2dfa25".to_string(),
            },
            toolchain: "1.92.0".to_string(),
            rustc: "rustc 1.92.0 (ded5c06cf 2025-12-08)".to_string(),
            configs: Some("ckb-light-client_v0.5.4-x86_64-linux-portable.tar.gz".to_string()),
        });

        record.write_to(dir.path()).unwrap();

        assert_eq!(
            fs::read_to_string(dir.path().join(".ckbup.toml")).unwrap(),
            "\
source = \"cargo\"
package = \"ckb-light-client\"
git = \"https://github.com/nervosnetwork/ckb-light-client\"
commit = \"778590aa3ad7f71ee80b2d4c54af02c42e2dfa25\"
toolchain = \"1.92.0\"
rustc = \"rustc 1.92.0 (ded5c06cf 2025-12-08)\"
configs = \"ckb-light-client_v0.5.4-x86_64-linux-portable.tar.gz\"
"
        );
        let read = InstallRecord::read_from(dir.path()).unwrap();
        assert!(read.is_source_build());
        assert_eq!(read, record);
    }

    #[test]
    fn a_crates_io_build_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let record = InstallRecord::Source(SourceRecord {
            package: "moleculec".to_string(),
            origin: SourceOrigin::CratesIo,
            toolchain: "default".to_string(),
            rustc: "rustc 1.97.1 (8bab26f4f 2026-07-14)".to_string(),
            configs: None,
        });

        record.write_to(dir.path()).unwrap();

        assert_eq!(
            fs::read_to_string(dir.path().join(".ckbup.toml")).unwrap(),
            "\
source = \"cargo\"
package = \"moleculec\"
registry = \"crates.io\"
toolchain = \"default\"
rustc = \"rustc 1.97.1 (8bab26f4f 2026-07-14)\"
"
        );
        assert_eq!(InstallRecord::read_from(dir.path()), Some(record));
    }

    #[test]
    fn a_folder_without_a_readable_record_has_none() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(InstallRecord::read_from(dir.path()), None);

        for text in [
            "archive = \"a.tar.gz\"\nvariant = \"fast\"\n",
            "source = \"cargo\"\npackage = \"x\"\ntoolchain = \"default\"\nrustc = \"rustc\"\n",
            "source = \"cargo\"\npackage = \"x\"\ngit = \"u\"\ntoolchain = \"1.0.0\"\nrustc = \"rustc\"\n",
        ] {
            fs::write(dir.path().join(".ckbup.toml"), text).unwrap();
            assert_eq!(InstallRecord::read_from(dir.path()), None, "{text}");
        }
    }
}
