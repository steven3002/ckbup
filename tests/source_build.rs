//! Source builds through the real binary, each in a temporary `CKBUP_HOME`.
//!
//! The offline tests send every request to a proxy on a closed local port,
//! so they show that a missing prerequisite stops an install before any
//! request. The ignored ones build real versions with the cargo and rustup on
//! PATH and need the network: `cargo test -- --ignored`. The forced
//! ckb-debugger build also needs protoc, on PATH or in `PROTOC`.

use std::collections::BTreeMap;
use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const SWITCH: &str = "CKBUP_FORCE_SOURCE_BUILD";

/// The proxy variables ureq reads.
const PROXY_VARIABLES: [&str; 6] = [
    "ALL_PROXY",
    "all_proxy",
    "HTTPS_PROXY",
    "https_proxy",
    "HTTP_PROXY",
    "http_proxy",
];

const INSTALL_THEM: &str =
    "\n\nInstall them and run the same command again. Nothing was downloaded.\n";

/// The start of the message that lists what a build of `tool` lacks.
fn missing(tool: &str) -> String {
    format!("error: cannot build {tool} from source; it needs these, which are missing:\n\n")
}

fn command(home: &Path, args: &[&str], env: &[(&str, &str)]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ckbup"));
    command
        .args(args)
        .env("CKBUP_HOME", home)
        .env_remove(SWITCH);
    for (name, value) in env {
        command.env(name, value);
    }
    command
}

fn run_ckbup(home: &Path, args: &[&str], env: &[(&str, &str)]) -> Output {
    command(home, args, env)
        .output()
        .expect("failed to run ckbup")
}

/// Runs ckbup with `path` as its PATH, without `PROTOC`, and with every
/// request sent to a proxy on a closed local port, so any request fails.
fn run_offline(home: &Path, args: &[&str], path: &Path, env: &[(&str, &str)]) -> Output {
    let closed = TcpListener::bind("127.0.0.1:0").unwrap();
    let proxy = format!("http://{}", closed.local_addr().unwrap());
    drop(closed);
    let mut command = command(home, args, env);
    for name in PROXY_VARIABLES
        .iter()
        .chain(&["NO_PROXY", "no_proxy", "GITHUB_TOKEN", "PROTOC"])
    {
        command.env_remove(name);
    }
    command.env("HTTPS_PROXY", proxy).env("PATH", path);
    command.output().expect("failed to run ckbup")
}

/// Expects success and returns standard output.
fn ckbup(home: &Path, args: &[&str], env: &[(&str, &str)]) -> String {
    let output = run_ckbup(home, args, env);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(
        output.status.success(),
        "ckbup {args:?} failed\nstdout:\n{stdout}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    stdout
}

/// Expects exit code 1 and nothing on standard output, and returns standard
/// error.
fn failed(args: &[&str], output: Output) -> String {
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(
        output.status.code(),
        Some(1),
        "ckbup {args:?}\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert_eq!(stdout, "", "ckbup {args:?}\nstderr:\n{stderr}");
    stderr
}

fn exe(binary: &str) -> String {
    format!("{binary}{}", std::env::consts::EXE_SUFFIX)
}

fn names(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// A folder with copies of ckbup named after each of `programs`. Each copy
/// succeeds on `--version`, like the program it stands in for.
fn programs_that_answer(programs: &[&str]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for program in programs {
        fs::copy(env!("CARGO_BIN_EXE_ckbup"), dir.path().join(exe(program))).unwrap();
    }
    dir
}

fn rust_block() -> &'static str {
    if cfg!(windows) {
        "  Rust (cargo)\n    rustup-init.exe (x64 or ARM64) from https://www.rust-lang.org/tools/install"
    } else {
        "  Rust (cargo)\n    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh"
    }
}

#[test]
fn moleculec_without_cargo_stops_before_any_request() {
    let empty = tempfile::tempdir().unwrap();
    let control_home = tempfile::tempdir().unwrap();
    let control = ["list", "--available", "moleculec"];
    let err = failed(
        &control,
        run_offline(control_home.path(), &control, empty.path(), &[]),
    );
    assert!(
        err.starts_with("error: request to https://index.crates.io/mo/le/moleculec failed"),
        "a request through the closed proxy should fail: {err}"
    );

    let home = tempfile::tempdir().unwrap();
    let args = ["install", "moleculec"];
    let err = failed(&args, run_offline(home.path(), &args, empty.path(), &[]));

    assert_eq!(
        err,
        format!("{}{}{INSTALL_THEM}", missing("moleculec"), rust_block())
    );
    assert_eq!(names(home.path()), Vec::<String>::new());
}

#[test]
fn a_forced_debugger_build_without_protoc_stops_before_any_request() {
    let tools = programs_that_answer(&["cargo", "rustup"]);
    let control_home = tempfile::tempdir().unwrap();
    let control = ["list", "--available", "ckb-debugger"];
    let err = failed(
        &control,
        run_offline(control_home.path(), &control, tools.path(), &[]),
    );
    assert!(
        err.starts_with("error: request to https://api.github.com/"),
        "a request through the closed proxy should fail: {err}"
    );

    let home = tempfile::tempdir().unwrap();
    let args = ["install", "ckb-debugger"];
    let err = failed(
        &args,
        run_offline(home.path(), &args, tools.path(), &[(SWITCH, "1")]),
    );

    let protoc = format!(
        "{}  protoc, the Protocol Buffers compiler (or PROTOC set to its path)\n    ",
        missing("ckb-debugger")
    );
    assert!(err.starts_with(&protoc), "{err}");
    let gcc = "\n\n  gcc on PATH, for ckb-vm's assembly\n    winget install StrawberryPerl.StrawberryPerl (it includes gcc)\n\n";
    assert_eq!(err.contains(gcc), cfg!(windows), "{err}");
    assert!(err.ends_with(INSTALL_THEM), "{err}");
    assert!(!err.contains("Rust (cargo)"), "{err}");
    assert!(!err.contains("rustup,"), "{err}");
    assert_eq!(names(home.path()), Vec::<String>::new());
}

#[test]
fn a_forced_light_client_build_without_git_stops_before_any_request() {
    // Everything the light client's build needs on this OS except git.
    let present: &[&str] = if cfg!(windows) {
        &["cargo", "rustup", "gcc"]
    } else {
        &["cargo", "rustup", "cc", "c++", "make", "perl"]
    };
    let tools = programs_that_answer(present);
    let control_home = tempfile::tempdir().unwrap();
    let control = ["list", "--available", "ckb-light-client"];
    let err = failed(
        &control,
        run_offline(control_home.path(), &control, tools.path(), &[]),
    );
    assert!(
        err.starts_with("error: request to https://api.github.com/"),
        "a request through the closed proxy should fail: {err}"
    );

    let home = tempfile::tempdir().unwrap();
    let args = ["install", "ckb-light-client"];
    let err = failed(
        &args,
        run_offline(home.path(), &args, tools.path(), &[(SWITCH, "1")]),
    );

    // git is the only block; its install line depends on the distribution.
    let git = format!(
        "{}  git, which the build runs to record the commit\n    ",
        missing("ckb-light-client")
    );
    assert!(err.starts_with(&git), "{err}");
    assert!(err.ends_with(INSTALL_THEM), "{err}");
    assert_eq!(err.matches("\n\n  ").count(), 1, "{err}");
    if cfg!(windows) {
        assert_eq!(
            err,
            format!("{git}winget install --id Git.Git -e --source winget{INSTALL_THEM}")
        );
    }
    assert_eq!(names(home.path()), Vec::<String>::new());
}

fn version_dir(home: &Path, tool: &str, version: &str) -> PathBuf {
    home.join("toolchains").join(tool).join(version)
}

fn install_record(home: &Path, tool: &str, version: &str) -> String {
    fs::read_to_string(version_dir(home, tool, version).join(".ckbup.toml")).unwrap()
}

/// Every file in `<home>/bin` with its bytes.
fn bin_files(home: &Path) -> BTreeMap<String, Vec<u8>> {
    names(&home.join("bin"))
        .into_iter()
        .map(|name| {
            let bytes = fs::read(home.join("bin").join(&name)).unwrap();
            (name, bytes)
        })
        .collect()
}

/// Runs `<home>/bin/<binary> --version` and returns its standard output.
fn installed_version(home: &Path, binary: &str) -> String {
    let output = Command::new(home.join("bin").join(exe(binary)))
        .arg("--version")
        .output()
        .expect("installed binary did not start");
    assert!(output.status.success(), "{binary} --version failed");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn assert_no_downloads_left(home: &Path) {
    assert_eq!(
        names(&home.join("downloads")),
        Vec::<String>::new(),
        "the build left files in downloads/"
    );
}

#[test]
#[ignore = "builds moleculec 0.9.1 and 0.9.2 from crates.io with cargo"]
fn moleculec_builds_updates_switches_and_removes() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    // Sorted like `bin_files`; `.exe` changes the order on Windows.
    let mut executables: Vec<String> = [
        "moleculec",
        "moleculec-c",
        "moleculec-rust",
        "moleculec-rust-lazy-reader",
    ]
    .iter()
    .map(|name| exe(name))
    .collect();
    executables.sort();

    let out = ckbup(home, &["install", "moleculec@0.9.1"], &[]);
    assert!(
        out.starts_with(
            "Building moleculec v0.9.1 from source with cargo. This can take 2 minutes or more and needs about 0.4 GB of free disk space.\n"
        ),
        "{out}"
    );
    let record = install_record(home, "moleculec", "v0.9.1");
    assert!(
        record.starts_with(
            "source = \"cargo\"\npackage = \"moleculec\"\nregistry = \"crates.io\"\ntoolchain = \"default\"\nrustc = \"rustc "
        ),
        "{record}"
    );
    assert!(!record.contains("configs"), "{record}");
    let first = bin_files(home);
    assert_eq!(first.keys().cloned().collect::<Vec<_>>(), executables);
    assert!(installed_version(home, "moleculec").contains("0.9.1"));
    assert_no_downloads_left(home);

    let available = ckbup(home, &["list", "--available", "moleculec"], &[]);
    assert!(
        available
            .starts_with("moleculec (crates.io/crates/moleculec), newest stable releases for "),
        "{available}"
    );
    assert!(
        available.contains("  v0.9.2  2025-11-21  builds from source (needs cargo)\n"),
        "{available}"
    );
    assert!(
        available
            .contains("  v0.9.1  2025-07-25  active, held, builds from source (needs cargo)\n"),
        "{available}"
    );
    assert!(
        available.ends_with("Older releases: https://crates.io/crates/moleculec\n"),
        "{available}"
    );

    let out = ckbup(home, &["update", "moleculec"], &[]);
    assert!(
        out.starts_with("Building moleculec v0.9.2 from source with cargo."),
        "{out}"
    );
    let second = bin_files(home);
    for name in &executables {
        assert_ne!(first[name], second[name], "{name} did not change");
    }

    ckbup(home, &["use", "moleculec@0.9.1"], &[]);
    assert_eq!(bin_files(home), first);
    let view = ckbup(home, &["list", "moleculec"], &[]);
    // `use` with a version holds the tool, so the state column is as wide as
    // "active, held, built from source".
    assert!(
        view.contains("v0.9.1  active, held, built from source  "),
        "{view}"
    );
    assert!(
        view.contains(&format!("v0.9.2  {:<31}  ", "built from source")),
        "{view}"
    );

    ckbup(home, &["remove", "moleculec@0.9.2"], &[]);
    assert!(!version_dir(home, "moleculec", "v0.9.2").exists());

    let args = ["install", "moleculec@0.7.4"];
    let err = failed(&args, run_ckbup(home, &args, &[]));
    assert_eq!(
        err,
        "error: moleculec 0.7.4 was yanked on crates.io; pick another version (ckbup list moleculec --available)\n"
    );
    assert_no_downloads_left(home);
}

#[test]
#[ignore = "builds ckb-debugger v1.1.2 from crates.io with cargo and Rust 1.95.0; needs protoc"]
fn a_forced_build_installs_ckb_debugger_from_crates_io() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();

    let out = ckbup(home, &["install", "ckb-debugger@v1.1.2"], &[(SWITCH, "1")]);

    assert!(
        out.starts_with(
            "Building ckb-debugger v1.1.2 from source with cargo. This can take 10 minutes or more and needs about 2.3 GB of free disk space.\n"
        ),
        "{out}"
    );
    let record = install_record(home, "ckb-debugger", "v1.1.2");
    assert!(
        record.starts_with(
            "source = \"cargo\"\npackage = \"ckb-debugger\"\nregistry = \"crates.io\"\ntoolchain = \"1.95.0\"\nrustc = \"rustc 1.95.0 "
        ),
        "{record}"
    );
    let version = installed_version(home, "ckb-debugger");
    assert!(version.contains("ckb-debugger 1.1.2"), "{version}");
    assert_no_downloads_left(home);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "builds ckb-light-client v0.5.4 from its git tag with cargo and Rust 1.92.0"]
fn a_forced_build_installs_ckb_light_client_from_its_git_tag() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();

    let out = ckbup(
        home,
        &["install", "ckb-light-client@v0.5.4"],
        &[(SWITCH, "1")],
    );

    assert!(
        out.starts_with(
            "Building ckb-light-client v0.5.4 from source with cargo. This can take 25 minutes or more and needs about 2.5 GB of free disk space.\n"
        ),
        "{out}"
    );
    let record = install_record(home, "ckb-light-client", "v0.5.4");
    assert!(
        record.starts_with(
            "source = \"cargo\"\npackage = \"ckb-light-client\"\ngit = \"https://github.com/nervosnetwork/ckb-light-client\"\ncommit = \"778590aa3ad7f71ee80b2d4c54af02c42e2dfa25\"\ntoolchain = \"1.92.0\"\nrustc = \"rustc 1.92.0 "
        ),
        "{record}"
    );
    assert!(
        record.ends_with("configs = \"ckb-light-client_v0.5.4-x86_64-linux-portable.tar.gz\"\n"),
        "{record}"
    );
    let config = version_dir(home, "ckb-light-client", "v0.5.4").join("config");
    assert_eq!(names(&config), ["mainnet.toml", "testnet.toml"]);
    // The archives' copies are compared as the tag's files, without CR.
    for (file, expected) in [
        (
            "mainnet.toml",
            "6c79f754a8f54d5056b33fa774ce78a52b7a1fef0d130616f000794de4c49c33",
        ),
        (
            "testnet.toml",
            "1d0f7a7357046184d9772f88a03d41302822253578874e33248697799e50d71a",
        ),
    ] {
        let bytes = fs::read(config.join(file)).unwrap();
        eprintln!("{file}: {} bytes, sha256 {}", bytes.len(), sha256(&bytes));
        let without_cr: Vec<u8> = bytes.into_iter().filter(|byte| *byte != b'\r').collect();
        assert_eq!(sha256(&without_cr), expected, "{file}");
    }
    let version = installed_version(home, "ckb-light-client");
    assert!(version.contains("0.5.4 (778590a"), "{version}");
    assert_no_downloads_left(home);
}

#[cfg(target_os = "linux")]
fn sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
