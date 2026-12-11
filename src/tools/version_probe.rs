//! Runs an installed tool's main binary with `--version`.

use std::path::Path;
use std::process::{Command, Stdio};

use super::ToolError;

/// Runs `binary --version` from an empty temporary folder, with `CKB_CLI_HOME`
/// pointed at that folder so that ckb-cli creates nothing in the user's home,
/// and returns what it printed on both streams.
pub fn version_output(binary: &Path) -> Result<String, ToolError> {
    let probe_error = |source| ToolError::VersionProbe {
        path: binary.to_path_buf(),
        source,
    };
    let dir = tempfile::tempdir().map_err(probe_error)?;
    let output = Command::new(binary)
        .arg("--version")
        .current_dir(dir.path())
        .env("CKB_CLI_HOME", dir.path())
        .stdin(Stdio::null())
        .output()
        .map_err(probe_error)?;
    if !output.status.success() {
        return Err(ToolError::VersionFailed {
            path: binary.to_path_buf(),
            status: output.status,
        });
    }
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_binary_is_an_error_that_names_it() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("no-such-tool");
        let err = version_output(&missing).unwrap_err().to_string();
        assert!(
            err.starts_with(&format!("cannot run {} --version: ", missing.display())),
            "{err}"
        );
    }

    #[test]
    fn returns_what_the_binary_prints() {
        let output = version_output(Path::new(env!("CARGO"))).unwrap();
        assert!(output.starts_with("cargo "), "{output}");
    }
}
