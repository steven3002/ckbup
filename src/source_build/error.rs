use std::fmt;
use std::io;
use std::path::PathBuf;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum BuildError {
    /// Every missing prerequisite with the command that installs it.
    #[error("{report}")]
    MissingPrerequisites { report: String },
    #[error("cannot run {program}: {source}")]
    Run {
        program: String,
        #[source]
        source: io::Error,
    },
    #[error("cannot read the Rust version from {file}; expected `[toolchain] channel` or one line")]
    PinUnreadable { file: String },
    #[error("rustup could not install Rust {pin}: `cargo +{pin} --version` still fails")]
    ToolchainInstall { pin: String },
    #[error("cannot write the build log {path}: {source}")]
    Log {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("{0}")]
    CargoFailed(Box<CargoFailure>),
    #[error("cargo reported success but recorded no install of {package} in {path}")]
    NoInstallRecord { package: String, path: PathBuf },
    #[error("cargo reported success but {path} is missing")]
    BinaryMissing { path: PathBuf },
    #[error("{binary} --version printed {output:?}, without {expected}")]
    VersionMismatch {
        binary: PathBuf,
        expected: String,
        output: String,
    },
}

/// A cargo run that failed, the hints its log matched, and the build folder
/// it leaves for the next run.
#[derive(Debug)]
pub struct CargoFailure {
    pub tool: String,
    pub version: String,
    /// The exit status as the OS describes it.
    pub status: String,
    pub hints: Vec<String>,
    pub folder: PathBuf,
    /// The folder's size in bytes.
    pub size: u64,
}

impl fmt::Display for CargoFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "cargo could not build {} {} ({})",
            self.tool, self.version, self.status
        )?;
        for hint in &self.hints {
            write!(f, "\n{hint}")?;
        }
        write!(
            f,
            "\nThe build folder stays for the next run: {} ({:.1} MB); running the same command again reuses what cargo compiled",
            self.folder.display(),
            self.size as f64 / 1_000_000.0
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_build_names_its_status_hints_and_folder() {
        let err = BuildError::CargoFailed(Box::new(CargoFailure {
            tool: "ckb-debugger".to_string(),
            version: "v1.1.2".to_string(),
            status: "exit code: 101".to_string(),
            hints: vec!["first hint".to_string(), "second hint".to_string()],
            folder: PathBuf::from("/h/downloads/ckb-debugger-v1.1.2.build"),
            size: 865_128_122,
        }));
        assert_eq!(
            err.to_string(),
            format!(
                "cargo could not build ckb-debugger v1.1.2 (exit code: 101)\nfirst hint\nsecond hint\nThe build folder stays for the next run: {} (865.1 MB); running the same command again reuses what cargo compiled",
                PathBuf::from("/h/downloads/ckb-debugger-v1.1.2.build").display()
            )
        );
    }
}
