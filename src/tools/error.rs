use std::io;
use std::path::PathBuf;
use std::process::ExitStatus;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum ToolError {
    #[error("unknown tool `{name}`; supported tools: {supported}")]
    Unknown { name: String, supported: String },
    #[error("no official {tool} binary for {os}/{arch}")]
    NoOfficialBinary {
        tool: &'static str,
        os: &'static str,
        arch: &'static str,
    },
    #[error(
        "{tool} {tag} has no release archive for {os}/{arch}; archives in this release:\n{archives}"
    )]
    NoMatchingAsset {
        tool: &'static str,
        tag: String,
        os: &'static str,
        arch: &'static str,
        archives: String,
    },
    #[error(
        "This Windows on Arm can't run x64 programs; ckbup needs Windows 11 to install {tool}."
    )]
    NoX64Emulation { tool: &'static str },
    #[error("cannot run {path} --version: {source}")]
    VersionProbe {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("{path} --version failed ({status})")]
    VersionFailed { path: PathBuf, status: ExitStatus },
}
