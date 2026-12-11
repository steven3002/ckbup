//! What a source build needs besides its crates, checked before anything is
//! downloaded, and the command that installs each missing item.
//!
//! libclang and the MSVC tools are not checked beforehand, because clang-sys
//! and cc-rs search for them by their own rules; a failed build names them
//! through its hints instead.

use std::env;
use std::ffi::OsStr;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

use super::BuildError;
use crate::platform::{Host, Os};
use crate::tools::{BuildNeed, BuildRecipe};

const RUSTUP_COMMAND: &str = "curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh";

/// Something a build needs that can be missing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    /// cargo.
    Rust,
    /// rustup, which installs the Rust version a recipe pins.
    Rustup,
    /// `cc`, `c++` and `make`.
    BuildTools,
    Perl,
    /// git, which the light client's build script runs to record the commit.
    Git,
    Protoc,
    /// libclang, which bindgen loads; named only by a failure hint.
    Libclang,
    /// A MinGW `gcc` on Windows.
    Gcc,
}

/// Whose install commands apply: the OS, and on Linux the distribution family.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Debian,
    Fedora,
    Macos,
    Windows,
    /// Any other Linux distribution: the package names, without a command.
    Other,
}

impl Family {
    /// The family of `os`; on Linux, from `/etc/os-release`, or
    /// `/usr/lib/os-release` when that is missing.
    pub fn detect(os: Os) -> Self {
        match os {
            Os::Macos => Family::Macos,
            Os::Windows => Family::Windows,
            Os::Linux => {
                let text = fs::read_to_string("/etc/os-release")
                    .or_else(|_| fs::read_to_string("/usr/lib/os-release"))
                    .unwrap_or_default();
                Family::from_os_release(&text)
            }
            Os::Other(_) => Family::Other,
        }
    }

    /// The family of the distribution an os-release file describes: its `ID`
    /// first, then each entry of `ID_LIKE` in order.
    pub fn from_os_release(text: &str) -> Self {
        let mut id = None;
        let mut like = Vec::new();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim().trim_matches(|c| c == '"' || c == '\'');
            match key.trim() {
                "ID" => id = Some(value.to_string()),
                "ID_LIKE" => like = value.split_whitespace().map(str::to_string).collect(),
                _ => {}
            }
        }
        id.into_iter()
            .chain(like)
            .find_map(|name| match name.as_str() {
                "debian" | "ubuntu" => Some(Family::Debian),
                "fedora" => Some(Family::Fedora),
                _ => None,
            })
            .unwrap_or(Family::Other)
    }
}

/// Checks what `recipe` needs on `host`, in order, and fails with every
/// missing item. The commands run from an empty temporary folder, so that no
/// toolchain file in the current folder applies.
pub fn check(tool: &str, recipe: &BuildRecipe, host: Host) -> Result<(), BuildError> {
    let missing = find_missing(recipe, host)?;
    if missing.is_empty() {
        return Ok(());
    }
    Err(BuildError::MissingPrerequisites {
        report: report(tool, &missing, Family::detect(host.os)),
    })
}

fn find_missing(recipe: &BuildRecipe, host: Host) -> Result<Vec<Item>, BuildError> {
    let dir = tempfile::tempdir().map_err(|source| BuildError::Run {
        program: "cargo".to_string(),
        source,
    })?;
    let mut missing = Vec::new();
    if !runs(dir.path(), "cargo") {
        missing.push(Item::Rust);
    } else if recipe.pin.is_some() && !runs(dir.path(), "rustup") {
        missing.push(Item::Rustup);
    }
    for need in recipe.needs {
        match (need, host.os) {
            (BuildNeed::Protoc, _) => {
                let named = env::var_os("PROTOC").is_some_and(|path| Path::new(&path).is_file());
                if !named && !on_path("protoc", host.os) {
                    missing.push(Item::Protoc);
                }
            }
            (BuildNeed::UnixBuildTools, Os::Linux | Os::Macos) => {
                if ["cc", "c++", "make"]
                    .iter()
                    .any(|program| !on_path(program, host.os))
                {
                    missing.push(Item::BuildTools);
                }
                if !on_path("perl", host.os) {
                    missing.push(Item::Perl);
                }
            }
            (BuildNeed::Git, _) => {
                if !on_path("git", host.os) {
                    missing.push(Item::Git);
                }
            }
            (BuildNeed::WindowsGcc, Os::Windows) if !on_path("gcc", host.os) => {
                missing.push(Item::Gcc);
            }
            _ => {}
        }
    }
    Ok(missing)
}

/// Whether `program --version` runs and succeeds from `dir`.
fn runs(dir: &Path, program: &str) -> bool {
    Command::new(program)
        .arg("--version")
        .current_dir(dir)
        .env("RUSTUP_AUTO_INSTALL", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

fn on_path(program: &str, os: Os) -> bool {
    in_folders(env::var_os("PATH").as_deref(), program, os)
}

/// Whether a folder of the PATH value `path` holds `program` (`program.exe`
/// on Windows), as an executable file on Linux and macOS.
fn in_folders(path: Option<&OsStr>, program: &str, os: Os) -> bool {
    let name = match os {
        Os::Windows => format!("{program}.exe"),
        _ => program.to_string(),
    };
    let Some(path) = path else {
        return false;
    };
    env::split_paths(path)
        .filter(|dir| !dir.as_os_str().is_empty())
        .any(|dir| is_executable(&dir.join(&name)))
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

/// The message for every missing item.
pub fn report(tool: &str, missing: &[Item], family: Family) -> String {
    let blocks: Vec<String> = missing.iter().map(|item| block(*item, family)).collect();
    format!(
        "cannot build {tool} from source; it needs these, which are missing:\n\n{}\n\nInstall them and run the same command again. Nothing was downloaded.",
        blocks.join("\n\n")
    )
}

/// Two lines or more: what `item` is, then how to install it on `family`.
pub fn block(item: Item, family: Family) -> String {
    let (what, how) = match item {
        Item::Rust => ("Rust (cargo)", rust_install(family)),
        Item::Rustup => (
            "rustup, which installs the Rust version the build pins",
            rust_install(family),
        ),
        Item::BuildTools => (
            "a C and C++ compiler and make (cc, c++, make)",
            match family {
                Family::Debian => "sudo apt install build-essential".to_string(),
                Family::Fedora => "Fedora packages: gcc, gcc-c++, make".to_string(),
                Family::Macos => "xcode-select --install".to_string(),
                Family::Windows => "winget install --id Microsoft.VisualStudio.2022.Community --source winget --force --override \"--add Microsoft.VisualStudio.Component.VC.Tools.x86.x64 --add Microsoft.VisualStudio.Component.VC.Tools.ARM64 --add Microsoft.VisualStudio.Component.Windows11SDK.22621 --addProductLang En-us\"".to_string(),
                Family::Other => {
                    "packages: build-essential on Debian and Ubuntu; gcc, gcc-c++ and make on Fedora"
                        .to_string()
                }
            },
        ),
        Item::Perl => (
            "perl",
            match family {
                Family::Debian => "sudo apt install perl".to_string(),
                Family::Fedora => "Fedora package: perl".to_string(),
                Family::Macos => "macOS normally includes perl".to_string(),
                Family::Windows | Family::Other => {
                    "package: perl on Debian, Ubuntu and Fedora".to_string()
                }
            },
        ),
        Item::Git => (
            "git, which the build runs to record the commit",
            match family {
                Family::Debian => "sudo apt install git".to_string(),
                Family::Fedora => "Fedora package: git".to_string(),
                Family::Macos => "xcode-select --install".to_string(),
                Family::Windows => "winget install --id Git.Git -e --source winget".to_string(),
                Family::Other => "package: git on Debian, Ubuntu and Fedora".to_string(),
            },
        ),
        Item::Protoc => (
            "protoc, the Protocol Buffers compiler (or PROTOC set to its path)",
            match family {
                Family::Debian => "sudo apt install -y protobuf-compiler".to_string(),
                Family::Fedora => "Fedora package: protobuf-compiler".to_string(),
                Family::Macos => "brew install protobuf".to_string(),
                Family::Windows => "winget install protobuf".to_string(),
                Family::Other => {
                    "package: protobuf-compiler on Debian, Ubuntu and Fedora".to_string()
                }
            },
        ),
        Item::Libclang => (
            "libclang, which bindgen loads",
            match family {
                Family::Debian => "sudo apt install libclang-dev".to_string(),
                Family::Fedora => "sudo dnf install clang-devel".to_string(),
                Family::Macos => "xcode-select --install, or brew install llvm".to_string(),
                Family::Windows => "winget install LLVM.LLVM".to_string(),
                Family::Other => {
                    "packages: libclang-dev on Debian and Ubuntu; clang-devel on Fedora".to_string()
                }
            },
        ),
        Item::Gcc => (
            "gcc on PATH, for ckb-vm's assembly",
            "winget install StrawberryPerl.StrawberryPerl (it includes gcc)".to_string(),
        ),
    };
    format!("  {what}\n    {how}")
}

fn rust_install(family: Family) -> String {
    match family {
        Family::Windows => {
            "rustup-init.exe (x64 or ARM64) from https://www.rust-lang.org/tools/install"
                .to_string()
        }
        _ => RUSTUP_COMMAND.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UBUNTU: &str =
        "PRETTY_NAME=\"Ubuntu 26.04.1 LTS\"\nNAME=\"Ubuntu\"\nID=ubuntu\nID_LIKE=debian\n";

    #[test]
    fn reads_the_distribution_family_from_os_release() {
        assert_eq!(Family::from_os_release(UBUNTU), Family::Debian);
        assert_eq!(Family::from_os_release("ID=debian\n"), Family::Debian);
        assert_eq!(
            Family::from_os_release("ID=linuxmint\nID_LIKE=\"ubuntu debian\"\n"),
            Family::Debian
        );
        assert_eq!(Family::from_os_release("ID=fedora\n"), Family::Fedora);
        assert_eq!(
            Family::from_os_release("ID=\"centos\"\nID_LIKE=\"rhel fedora\"\n"),
            Family::Fedora
        );
        assert_eq!(Family::from_os_release("ID=arch\n"), Family::Other);
        assert_eq!(Family::from_os_release(""), Family::Other);
        assert_eq!(Family::detect(Os::Macos), Family::Macos);
        assert_eq!(Family::detect(Os::Windows), Family::Windows);
    }

    #[test]
    fn each_item_has_its_block_for_each_family() {
        let cases: &[(Item, Family, &str)] = &[
            (
                Item::Rust,
                Family::Debian,
                "  Rust (cargo)\n    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh",
            ),
            (
                Item::Rust,
                Family::Macos,
                "  Rust (cargo)\n    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh",
            ),
            (
                Item::Rust,
                Family::Windows,
                "  Rust (cargo)\n    rustup-init.exe (x64 or ARM64) from https://www.rust-lang.org/tools/install",
            ),
            (
                Item::Rustup,
                Family::Fedora,
                "  rustup, which installs the Rust version the build pins\n    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh",
            ),
            (
                Item::BuildTools,
                Family::Debian,
                "  a C and C++ compiler and make (cc, c++, make)\n    sudo apt install build-essential",
            ),
            (
                Item::BuildTools,
                Family::Fedora,
                "  a C and C++ compiler and make (cc, c++, make)\n    Fedora packages: gcc, gcc-c++, make",
            ),
            (
                Item::BuildTools,
                Family::Macos,
                "  a C and C++ compiler and make (cc, c++, make)\n    xcode-select --install",
            ),
            (
                Item::BuildTools,
                Family::Other,
                "  a C and C++ compiler and make (cc, c++, make)\n    packages: build-essential on Debian and Ubuntu; gcc, gcc-c++ and make on Fedora",
            ),
            (
                Item::BuildTools,
                Family::Windows,
                "  a C and C++ compiler and make (cc, c++, make)\n    winget install --id Microsoft.VisualStudio.2022.Community --source winget --force --override \"--add Microsoft.VisualStudio.Component.VC.Tools.x86.x64 --add Microsoft.VisualStudio.Component.VC.Tools.ARM64 --add Microsoft.VisualStudio.Component.Windows11SDK.22621 --addProductLang En-us\"",
            ),
            (
                Item::Perl,
                Family::Other,
                "  perl\n    package: perl on Debian, Ubuntu and Fedora",
            ),
            (
                Item::Protoc,
                Family::Other,
                "  protoc, the Protocol Buffers compiler (or PROTOC set to its path)\n    package: protobuf-compiler on Debian, Ubuntu and Fedora",
            ),
            (
                Item::Libclang,
                Family::Other,
                "  libclang, which bindgen loads\n    packages: libclang-dev on Debian and Ubuntu; clang-devel on Fedora",
            ),
            (
                Item::Rust,
                Family::Other,
                "  Rust (cargo)\n    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh",
            ),
            (
                Item::Perl,
                Family::Debian,
                "  perl\n    sudo apt install perl",
            ),
            (
                Item::Perl,
                Family::Fedora,
                "  perl\n    Fedora package: perl",
            ),
            (
                Item::Perl,
                Family::Macos,
                "  perl\n    macOS normally includes perl",
            ),
            (
                Item::Protoc,
                Family::Debian,
                "  protoc, the Protocol Buffers compiler (or PROTOC set to its path)\n    sudo apt install -y protobuf-compiler",
            ),
            (
                Item::Protoc,
                Family::Fedora,
                "  protoc, the Protocol Buffers compiler (or PROTOC set to its path)\n    Fedora package: protobuf-compiler",
            ),
            (
                Item::Protoc,
                Family::Macos,
                "  protoc, the Protocol Buffers compiler (or PROTOC set to its path)\n    brew install protobuf",
            ),
            (
                Item::Protoc,
                Family::Windows,
                "  protoc, the Protocol Buffers compiler (or PROTOC set to its path)\n    winget install protobuf",
            ),
            (
                Item::Libclang,
                Family::Debian,
                "  libclang, which bindgen loads\n    sudo apt install libclang-dev",
            ),
            (
                Item::Libclang,
                Family::Fedora,
                "  libclang, which bindgen loads\n    sudo dnf install clang-devel",
            ),
            (
                Item::Libclang,
                Family::Macos,
                "  libclang, which bindgen loads\n    xcode-select --install, or brew install llvm",
            ),
            (
                Item::Libclang,
                Family::Windows,
                "  libclang, which bindgen loads\n    winget install LLVM.LLVM",
            ),
            (
                Item::Git,
                Family::Debian,
                "  git, which the build runs to record the commit\n    sudo apt install git",
            ),
            (
                Item::Git,
                Family::Fedora,
                "  git, which the build runs to record the commit\n    Fedora package: git",
            ),
            (
                Item::Git,
                Family::Macos,
                "  git, which the build runs to record the commit\n    xcode-select --install",
            ),
            (
                Item::Git,
                Family::Windows,
                "  git, which the build runs to record the commit\n    winget install --id Git.Git -e --source winget",
            ),
            (
                Item::Git,
                Family::Other,
                "  git, which the build runs to record the commit\n    package: git on Debian, Ubuntu and Fedora",
            ),
            (
                Item::Gcc,
                Family::Windows,
                "  gcc on PATH, for ckb-vm's assembly\n    winget install StrawberryPerl.StrawberryPerl (it includes gcc)",
            ),
        ];
        for (item, family, expected) in cases {
            assert_eq!(block(*item, *family), *expected, "{item:?} {family:?}");
        }
    }

    #[test]
    fn one_message_lists_every_missing_item() {
        assert_eq!(
            report(
                "ckb-light-client",
                &[Item::Rust, Item::BuildTools, Item::Perl, Item::Git],
                Family::Debian
            ),
            "\
cannot build ckb-light-client from source; it needs these, which are missing:

  Rust (cargo)
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh

  a C and C++ compiler and make (cc, c++, make)
    sudo apt install build-essential

  perl
    sudo apt install perl

  git, which the build runs to record the commit
    sudo apt install git

Install them and run the same command again. Nothing was downloaded."
        );
    }

    #[test]
    fn finds_a_program_in_any_folder_of_the_path() {
        let empty = tempfile::tempdir().unwrap();
        let tools = tempfile::tempdir().unwrap();
        let os = Host::detect().os;
        let file = tools.path().join(match os {
            Os::Windows => "protoc.exe",
            _ => "protoc",
        });
        fs::write(&file, b"").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let path = env::join_paths([empty.path(), tools.path()]).unwrap();

        assert!(in_folders(Some(&path), "protoc", os));
        assert!(!in_folders(Some(&path), "gcc", os));
        assert!(!in_folders(None, "protoc", os));
        assert!(!in_folders(Some(OsStr::new("")), "protoc", os));
    }

    #[cfg(unix)]
    #[test]
    fn a_file_without_an_execute_bit_is_not_a_program() {
        let tools = tempfile::tempdir().unwrap();
        fs::write(tools.path().join("make"), b"").unwrap();
        assert!(!in_folders(
            Some(tools.path().as_os_str()),
            "make",
            Os::Linux
        ));
    }
}
