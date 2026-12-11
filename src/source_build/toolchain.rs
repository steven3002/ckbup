//! The Rust toolchain of a pinned build: the version in the tool's toolchain
//! file, and a minimal-profile install of a version rustup lacks.
//!
//! Every command runs with `RUSTUP_AUTO_INSTALL=0`, so that rustup never
//! installs a toolchain with its default profile on its own, and the install
//! passes `--no-self-update`, so that it never updates rustup.

use std::path::Path;
use std::process::{Command, Stdio};

use super::BuildError;
use crate::platform::{Arch, Host, Os};

/// The Rust version a toolchain file pins: `channel` under `[toolchain]`, or
/// the whole file in the legacy one-line form.
pub fn parse_pin(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    if !trimmed.contains('\n') && !trimmed.contains(['=', '[']) {
        return Some(trimmed.to_string());
    }
    let table: toml::Table = toml::from_str(text).ok()?;
    table
        .get("toolchain")?
        .get("channel")?
        .as_str()
        .map(str::trim)
        .filter(|channel| !channel.is_empty())
        .map(str::to_string)
}

/// Makes sure rustup has the toolchain `pin`, and says whether it installed it
/// now. Success is decided by `cargo +<pin> --version`, because rustup exits 1
/// after a successful install when `CARGO_HOME` isn't its own.
pub fn ensure_toolchain(pin: &str, host: Host, work_dir: &Path) -> Result<bool, BuildError> {
    let list = rustup(work_dir)
        .args(["toolchain", "list"])
        .stderr(Stdio::null())
        .output()
        .map_err(run_error("rustup"))?;
    if lists_toolchain(&String::from_utf8_lossy(&list.stdout), pin) {
        return Ok(false);
    }
    println!(
        "Installing Rust {pin} with rustup (minimal profile, about {} MB to download, 0.6 GB on disk)",
        download_megabytes(host)
    );
    install_command(pin, work_dir)
        .status()
        .map_err(run_error("rustup"))?;
    if !cargo_runs(pin, work_dir) {
        return Err(BuildError::ToolchainInstall {
            pin: pin.to_string(),
        });
    }
    Ok(true)
}

/// The line that says how to remove a toolchain ckbup installed.
pub fn uninstall_hint(pin: &str) -> String {
    format!(
        "Rust {pin} stays installed for later builds. Remove it with: rustup toolchain uninstall {pin}"
    )
}

/// `rustup toolchain install` for `pin` with the minimal profile. rustup would
/// otherwise also update itself, which is not ckbup's to do.
fn install_command(pin: &str, work_dir: &Path) -> Command {
    let mut command = rustup(work_dir);
    command.args([
        "toolchain",
        "install",
        pin,
        "--profile",
        "minimal",
        "--no-self-update",
    ]);
    command
}

fn rustup(work_dir: &Path) -> Command {
    let mut command = Command::new("rustup");
    command
        .current_dir(work_dir)
        .env("RUSTUP_AUTO_INSTALL", "0")
        .stdin(Stdio::null());
    command
}

fn cargo_runs(pin: &str, work_dir: &Path) -> bool {
    Command::new("cargo")
        .arg(format!("+{pin}"))
        .arg("--version")
        .current_dir(work_dir)
        .env("RUSTUP_AUTO_INSTALL", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

fn run_error(program: &'static str) -> impl Fn(std::io::Error) -> BuildError {
    move |source| BuildError::Run {
        program: program.to_string(),
        source,
    }
}

/// Whether `rustup toolchain list` output names the toolchain `pin` for some host.
fn lists_toolchain(list: &str, pin: &str) -> bool {
    let prefix = format!("{pin}-");
    list.lines()
        .filter_map(|line| line.split_whitespace().next())
        .any(|name| name == pin || name.starts_with(&prefix))
}

/// The download size of rustup's minimal profile for `host`, in MB, rounded
/// from the sizes of Rust 1.92.0 and 1.95.0.
fn download_megabytes(host: Host) -> u32 {
    match (host.os, host.arch) {
        (Os::Linux | Os::Macos, Arch::X86_64) => 120,
        (Os::Windows, Arch::Aarch64) => 90,
        _ => 100,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_both_forms_of_the_toolchain_file() {
        assert_eq!(
            parse_pin("[toolchain]\nchannel = \"1.95.0\"\n").as_deref(),
            Some("1.95.0")
        );
        assert_eq!(parse_pin("1.92.0").as_deref(), Some("1.92.0"));
        assert_eq!(parse_pin("1.92.0\n").as_deref(), Some("1.92.0"));
        assert_eq!(
            parse_pin(
                "[toolchain]\nchannel = \"1.95.0\"\ncomponents = [\"rustfmt\", \"clippy\"]\ntargets = [\"riscv64imac-unknown-none-elf\"]\nprofile = \"minimal\"\n"
            )
            .as_deref(),
            Some("1.95.0")
        );
    }

    #[test]
    fn an_empty_or_unreadable_file_has_no_pin() {
        assert_eq!(parse_pin(""), None);
        assert_eq!(parse_pin("\n  \n"), None);
        assert_eq!(parse_pin("[toolchain]\ncomponents = [\"rustfmt\"]\n"), None);
        assert_eq!(parse_pin("channel = \"1.95.0\"\n"), None);
        assert_eq!(parse_pin("[toolchain\n"), None);
    }

    #[test]
    fn finds_the_pin_in_the_toolchain_list() {
        let list = "stable-x86_64-unknown-linux-gnu (active, default)\n1.92.0-x86_64-unknown-linux-gnu\nnightly-x86_64-unknown-linux-gnu\n";
        assert!(lists_toolchain(list, "1.92.0"));
        assert!(lists_toolchain(list, "stable"));
        assert!(!lists_toolchain(list, "1.95.0"));
        assert!(!lists_toolchain(list, "1.92"));
        assert!(!lists_toolchain("", "1.92.0"));
    }

    #[test]
    fn installs_the_minimal_profile_without_updating_rustup() {
        let dir = tempfile::tempdir().unwrap();
        let command = install_command("1.95.0", dir.path());

        assert_eq!(command.get_program(), "rustup");
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            [
                "toolchain",
                "install",
                "1.95.0",
                "--profile",
                "minimal",
                "--no-self-update"
            ]
        );
        assert_eq!(
            command.get_envs().collect::<Vec<_>>(),
            [(
                std::ffi::OsStr::new("RUSTUP_AUTO_INSTALL"),
                Some(std::ffi::OsStr::new("0"))
            )]
        );
        assert_eq!(command.get_current_dir(), Some(dir.path()));
    }

    #[test]
    fn names_the_download_size_and_the_uninstall_command() {
        let host = |os, arch| Host { os, arch };
        assert_eq!(download_megabytes(host(Os::Linux, Arch::X86_64)), 120);
        assert_eq!(download_megabytes(host(Os::Linux, Arch::Aarch64)), 100);
        assert_eq!(download_megabytes(host(Os::Macos, Arch::Aarch64)), 100);
        assert_eq!(download_megabytes(host(Os::Windows, Arch::Aarch64)), 90);
        assert_eq!(
            uninstall_hint("1.92.0"),
            "Rust 1.92.0 stays installed for later builds. Remove it with: rustup toolchain uninstall 1.92.0"
        );
    }
}
