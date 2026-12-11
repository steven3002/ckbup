//! The cargo command of a source build, and running it in the build folder
//! with its output shown as it comes and copied to `build.log`.
//!
//! cargo runs with the user's environment and `CARGO_HOME`, so their mirrors
//! and proxies apply, and with cargo's own job count.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;

use super::BuildError;
use crate::platform::Os;
use crate::tools::{BuildOrigin, BuildRecipe};

/// What RocksDB 8.5 needs with GCC 15's C++ library.
const CSTDINT_FLAG: &str = "-include cstdint";

/// The arguments and the environment changes of one `cargo install`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CargoCommand {
    pub args: Vec<OsString>,
    pub env: Vec<(OsString, OsString)>,
}

/// What a build needs to know to form its cargo command.
#[derive(Debug, Clone, Copy)]
pub struct BuildTarget<'a> {
    pub recipe: &'a BuildRecipe,
    /// The release tag, `v<version>`.
    pub tag: &'a str,
    /// The pinned toolchain; `None` for the user's default.
    pub toolchain: Option<&'a str>,
    pub root: &'a Path,
    pub target_dir: &'a Path,
    pub os: Os,
}

/// The `cargo install` of `build`. `user_cxxflags` is the user's `CXXFLAGS`,
/// which the light client's Linux build extends and never replaces.
pub fn cargo_command(build: BuildTarget, user_cxxflags: Option<&OsStr>) -> CargoCommand {
    let recipe = build.recipe;
    let mut args: Vec<OsString> = Vec::new();
    if let Some(pin) = build.toolchain {
        args.push(format!("+{pin}").into());
    }
    args.push("install".into());
    match recipe.origin {
        BuildOrigin::CratesIo => {
            let version = build.tag.strip_prefix('v').unwrap_or(build.tag);
            args.extend([recipe.package.into(), "--version".into(), version.into()]);
        }
        BuildOrigin::GitTag { url } => {
            args.extend(["--git".into(), url.into(), "--tag".into(), build.tag.into()]);
        }
    }
    args.extend([
        "--locked".into(),
        "--root".into(),
        build.root.as_os_str().to_owned(),
    ]);
    if let BuildOrigin::GitTag { .. } = recipe.origin {
        args.push(recipe.package.into());
    }

    let mut env: Vec<(OsString, OsString)> = vec![
        (
            "CARGO_TARGET_DIR".into(),
            build.target_dir.as_os_str().to_owned(),
        ),
        ("RUSTUP_AUTO_INSTALL".into(), "0".into()),
    ];
    if recipe.cstdint_on_linux && build.os == Os::Linux {
        let flags = match user_cxxflags.filter(|flags| !flags.is_empty()) {
            Some(flags) => {
                let mut flags = flags.to_owned();
                flags.push(" ");
                flags.push(CSTDINT_FLAG);
                flags
            }
            None => CSTDINT_FLAG.into(),
        };
        env.push(("CXXFLAGS".into(), flags));
    }
    CargoCommand { args, env }
}

/// The command as one line, for the terminal and the log.
pub fn command_line(command: &CargoCommand) -> String {
    std::iter::once("cargo".to_string())
        .chain(
            command
                .args
                .iter()
                .map(|arg| arg.to_string_lossy().into_owned()),
        )
        .collect::<Vec<_>>()
        .join(" ")
}

/// Runs `command` in `dir`, shows cargo's output as it comes, and writes it
/// to `log`, which starts with the command line.
pub fn run_cargo(command: &CargoCommand, dir: &Path, log: &Path) -> Result<ExitStatus, BuildError> {
    let log_error = |source| BuildError::Log {
        path: log.to_path_buf(),
        source,
    };
    let mut file = File::create(log).map_err(log_error)?;
    writeln!(file, "{}", command_line(command)).map_err(log_error)?;
    let log_file = Arc::new(Mutex::new(file));

    let mut child = Command::new("cargo")
        .args(&command.args)
        .envs(command.env.iter().map(|(key, value)| (key, value)))
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|source| BuildError::Run {
            program: "cargo".to_string(),
            source,
        })?;
    let stdout = child.stdout.take().expect("stdout is piped");
    let stderr = child.stderr.take().expect("stderr is piped");
    let out_log = Arc::clone(&log_file);
    let out_thread = thread::spawn(move || copy_lines(stdout, io::stdout(), &out_log));
    let err_thread = thread::spawn(move || copy_lines(stderr, io::stderr(), &log_file));
    let status = child.wait().map_err(|source| BuildError::Run {
        program: "cargo".to_string(),
        source,
    })?;
    let _ = out_thread.join();
    let _ = err_thread.join();
    Ok(status)
}

/// Copies each line from `from` to `to` and to the log as it arrives.
fn copy_lines(from: impl Read, mut to: impl Write, log: &Mutex<File>) {
    let mut reader = BufReader::new(from);
    let mut line = Vec::new();
    while reader
        .read_until(b'\n', &mut line)
        .is_ok_and(|read| read > 0)
    {
        let _ = to.write_all(&line);
        let _ = to.flush();
        if let Ok(mut file) = log.lock() {
            let _ = file.write_all(&line);
        }
        line.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::find_tool;
    use std::path::PathBuf;

    fn strings(values: &[OsString]) -> Vec<String> {
        values
            .iter()
            .map(|value| value.to_string_lossy().into_owned())
            .collect()
    }

    fn env_of(command: &CargoCommand) -> Vec<(String, String)> {
        command
            .env
            .iter()
            .map(|(key, value)| {
                (
                    key.to_string_lossy().into_owned(),
                    value.to_string_lossy().into_owned(),
                )
            })
            .collect()
    }

    struct Paths {
        root: PathBuf,
        target: PathBuf,
    }

    fn paths() -> Paths {
        let build = PathBuf::from("home").join("downloads").join("x.build");
        Paths {
            root: build.join("root"),
            target: build.join("target"),
        }
    }

    fn command(
        tool: &str,
        tag: &str,
        toolchain: Option<&str>,
        os: Os,
        cxxflags: Option<&str>,
    ) -> CargoCommand {
        let paths = paths();
        cargo_command(
            BuildTarget {
                recipe: find_tool(tool).unwrap().build.as_ref().unwrap(),
                tag,
                toolchain,
                root: &paths.root,
                target_dir: &paths.target,
                os,
            },
            cxxflags.map(OsStr::new),
        )
    }

    #[test]
    fn moleculec_installs_its_crates_io_version_with_the_default_toolchain() {
        let paths = paths();
        let command = command("moleculec", "v0.9.2", None, Os::Linux, Some("-O2"));
        assert_eq!(
            strings(&command.args),
            [
                "install",
                "moleculec",
                "--version",
                "0.9.2",
                "--locked",
                "--root",
                &paths.root.to_string_lossy(),
            ]
        );
        assert_eq!(
            env_of(&command),
            [
                (
                    "CARGO_TARGET_DIR".to_string(),
                    paths.target.to_string_lossy().into_owned()
                ),
                ("RUSTUP_AUTO_INSTALL".to_string(), "0".to_string()),
            ]
        );
    }

    #[test]
    fn the_debugger_installs_its_crates_io_version_with_the_pin() {
        let paths = paths();
        let command = command("ckb-debugger", "v1.1.2", Some("1.95.0"), Os::Macos, None);
        assert_eq!(
            strings(&command.args),
            [
                "+1.95.0",
                "install",
                "ckb-debugger",
                "--version",
                "1.1.2",
                "--locked",
                "--root",
                &paths.root.to_string_lossy(),
            ]
        );
        assert_eq!(
            env_of(&command),
            [
                (
                    "CARGO_TARGET_DIR".to_string(),
                    paths.target.to_string_lossy().into_owned()
                ),
                ("RUSTUP_AUTO_INSTALL".to_string(), "0".to_string()),
            ]
        );
    }

    #[test]
    fn the_light_client_installs_its_git_tag_with_the_pin() {
        let paths = paths();
        let command = command(
            "ckb-light-client",
            "v0.5.4",
            Some("1.92.0"),
            Os::Macos,
            None,
        );
        assert_eq!(
            strings(&command.args),
            [
                "+1.92.0",
                "install",
                "--git",
                "https://github.com/nervosnetwork/ckb-light-client",
                "--tag",
                "v0.5.4",
                "--locked",
                "--root",
                &paths.root.to_string_lossy(),
                "ckb-light-client",
            ]
        );
        assert!(
            command
                .args
                .iter()
                .all(|arg| !arg.to_string_lossy().starts_with("-j"))
        );
        assert!(env_of(&command).iter().all(|(key, _)| key != "CXXFLAGS"));
    }

    #[test]
    fn the_light_client_on_linux_appends_to_cxxflags_or_sets_them() {
        let cxxflags = |user| {
            env_of(&command(
                "ckb-light-client",
                "v0.5.4",
                Some("1.92.0"),
                Os::Linux,
                user,
            ))
            .into_iter()
            .find(|(key, _)| key == "CXXFLAGS")
            .map(|(_, value)| value)
        };
        assert_eq!(
            cxxflags(Some("-O2 -g")).as_deref(),
            Some("-O2 -g -include cstdint")
        );
        assert_eq!(cxxflags(None).as_deref(), Some("-include cstdint"));
        assert_eq!(cxxflags(Some("")).as_deref(), Some("-include cstdint"));
        let debugger = command(
            "ckb-debugger",
            "v1.1.2",
            Some("1.95.0"),
            Os::Linux,
            Some("-O2"),
        );
        assert!(env_of(&debugger).iter().all(|(key, _)| key != "CXXFLAGS"));
    }

    #[test]
    fn the_command_line_is_shown_as_typed() {
        let command = command("moleculec", "v0.9.2", None, Os::Windows, None);
        assert_eq!(
            command_line(&command),
            format!(
                "cargo install moleculec --version 0.9.2 --locked --root {}",
                paths().root.display()
            )
        );
    }

    #[test]
    fn copies_each_line_to_the_terminal_and_the_log() {
        let dir = tempfile::tempdir().unwrap();
        let log_path = dir.path().join("build.log");
        let log = Mutex::new(File::create(&log_path).unwrap());
        let mut shown = Vec::new();

        copy_lines(
            &b"   Compiling a v1.0.0\nerror: no tail"[..],
            &mut shown,
            &log,
        );

        assert_eq!(shown, b"   Compiling a v1.0.0\nerror: no tail");
        drop(log);
        assert_eq!(
            std::fs::read(&log_path).unwrap(),
            b"   Compiling a v1.0.0\nerror: no tail"
        );
    }
}
