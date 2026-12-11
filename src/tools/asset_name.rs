use crate::archive::ArchiveFormat;
use crate::platform::{Arch, Host, Os};

use super::ToolError;
use super::registry::{Naming, Packaging, ToolSpec, Variant};

/// A release archive that would serve the host, with its checksum file name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub archive: String,
    pub format: ArchiveFormat,
    pub sums_file: Option<String>,
    pub variant: Variant,
}

/// Fails for hosts that no release of the tool has ever had a binary for and
/// that no build recipe covers, so the check needs no network request.
pub fn ensure_supported(tool: &ToolSpec, host: Host) -> Result<(), ToolError> {
    if tool.supports(host) {
        Ok(())
    } else {
        Err(no_official_binary(tool, host))
    }
}

/// Fails on Windows on Arm when the tool would install its x64 build and
/// `runs_x64` says this Windows can't run x64 programs. `runs_x64` is asked
/// only in that case.
pub fn ensure_runs_x64(
    tool: &ToolSpec,
    host: Host,
    runs_x64: impl FnOnce() -> bool,
) -> Result<(), ToolError> {
    if tool.takes_x64_build_on(host) && !runs_x64() {
        return Err(ToolError::NoX64Emulation { tool: tool.name });
    }
    Ok(())
}

/// The line an install prints when `host` takes the x64 Windows build.
pub fn emulation_note(tool: &ToolSpec, tag: &str, host: Host) -> Option<String> {
    tool.takes_x64_build_on(host).then(|| {
        format!(
            "No Windows Arm64 build of {} {tag}; installing the x64 build, which Windows runs under emulation.",
            tool.name
        )
    })
}

/// Archive names that would serve `host` for `tag`, most preferred first.
/// Windows on Arm takes the names of the x64 Windows build.
pub fn candidates(
    tool: &ToolSpec,
    tag: &str,
    host: Host,
    prefer_portable: bool,
) -> Result<Vec<Candidate>, ToolError> {
    ensure_supported(tool, host)?;
    let host = archive_host(tool, host);
    let host_part = host_part(tool, host)?;
    let format = match (tool.packaging, host.os) {
        (Packaging::ZipOnMacAndWindows, Os::Macos | Os::Windows) => ArchiveFormat::Zip,
        _ => ArchiveFormat::TarGz,
    };
    let candidates = tool
        .variant_order
        .variants(prefer_portable)
        .into_iter()
        .map(|variant| {
            let stem = format!("{}_{tag}{host_part}{}", tool.name, variant.suffix());
            Candidate {
                archive: format!("{stem}.{}", format.extension()),
                format,
                sums_file: tool.sums_file.then(|| format!("{stem}-sha256.txt")),
                variant,
            }
        })
        .collect();
    Ok(candidates)
}

/// The host whose archives serve `host`: the x64 Windows build on Windows on Arm.
fn archive_host(tool: &ToolSpec, host: Host) -> Host {
    if tool.takes_x64_build_on(host) {
        Host {
            os: Os::Windows,
            arch: Arch::X86_64,
        }
    } else {
        host
    }
}

/// The host part of an asset name, including its leading separator.
fn host_part(tool: &ToolSpec, host: Host) -> Result<String, ToolError> {
    let part = match tool.naming {
        Naming::Triple => host.target_triple().map(|triple| format!("_{triple}")),
        Naming::ArchOs => host.arch_os().map(|pair| format!("-{pair}")),
    };
    part.ok_or_else(|| no_official_binary(tool, host))
}

fn no_official_binary(tool: &ToolSpec, host: Host) -> ToolError {
    ToolError::NoOfficialBinary {
        tool: tool.name,
        os: host.os.as_str(),
        arch: host.arch.as_str(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::Arch;
    use crate::tools::find_tool;

    const LINUX_X64: Host = Host {
        os: Os::Linux,
        arch: Arch::X86_64,
    };
    const LINUX_ARM: Host = Host {
        os: Os::Linux,
        arch: Arch::Aarch64,
    };
    const MAC_X64: Host = Host {
        os: Os::Macos,
        arch: Arch::X86_64,
    };
    const MAC_ARM: Host = Host {
        os: Os::Macos,
        arch: Arch::Aarch64,
    };
    const WINDOWS_X64: Host = Host {
        os: Os::Windows,
        arch: Arch::X86_64,
    };
    const WINDOWS_ARM: Host = Host {
        os: Os::Windows,
        arch: Arch::Aarch64,
    };

    fn names(tool: &str, tag: &str, host: Host, prefer_portable: bool) -> Vec<String> {
        candidates(find_tool(tool).unwrap(), tag, host, prefer_portable)
            .unwrap()
            .into_iter()
            .map(|candidate| candidate.archive)
            .collect()
    }

    /// (tool, tag, host, default order, order with `--portable`)
    type Case = (
        &'static str,
        &'static str,
        Host,
        [&'static str; 2],
        [&'static str; 2],
    );

    #[test]
    fn candidate_names_for_every_tool_and_host() {
        let cases: &[Case] = &[
            (
                "ckb",
                "v0.210.0",
                LINUX_X64,
                [
                    "ckb_v0.210.0_x86_64-unknown-linux-gnu.tar.gz",
                    "ckb_v0.210.0_x86_64-unknown-linux-gnu-portable.tar.gz",
                ],
                [
                    "ckb_v0.210.0_x86_64-unknown-linux-gnu-portable.tar.gz",
                    "ckb_v0.210.0_x86_64-unknown-linux-gnu.tar.gz",
                ],
            ),
            (
                "ckb",
                "v0.210.0",
                LINUX_ARM,
                [
                    "ckb_v0.210.0_aarch64-unknown-linux-gnu.tar.gz",
                    "ckb_v0.210.0_aarch64-unknown-linux-gnu-portable.tar.gz",
                ],
                [
                    "ckb_v0.210.0_aarch64-unknown-linux-gnu-portable.tar.gz",
                    "ckb_v0.210.0_aarch64-unknown-linux-gnu.tar.gz",
                ],
            ),
            (
                "ckb",
                "v0.210.0",
                MAC_X64,
                [
                    "ckb_v0.210.0_x86_64-apple-darwin.zip",
                    "ckb_v0.210.0_x86_64-apple-darwin-portable.zip",
                ],
                [
                    "ckb_v0.210.0_x86_64-apple-darwin-portable.zip",
                    "ckb_v0.210.0_x86_64-apple-darwin.zip",
                ],
            ),
            (
                "ckb",
                "v0.210.0",
                MAC_ARM,
                [
                    "ckb_v0.210.0_aarch64-apple-darwin.zip",
                    "ckb_v0.210.0_aarch64-apple-darwin-portable.zip",
                ],
                [
                    "ckb_v0.210.0_aarch64-apple-darwin-portable.zip",
                    "ckb_v0.210.0_aarch64-apple-darwin.zip",
                ],
            ),
            (
                "ckb",
                "v0.210.0",
                WINDOWS_X64,
                [
                    "ckb_v0.210.0_x86_64-pc-windows-msvc.zip",
                    "ckb_v0.210.0_x86_64-pc-windows-msvc-portable.zip",
                ],
                [
                    "ckb_v0.210.0_x86_64-pc-windows-msvc-portable.zip",
                    "ckb_v0.210.0_x86_64-pc-windows-msvc.zip",
                ],
            ),
            (
                "ckb-cli",
                "v2.0.0",
                LINUX_X64,
                [
                    "ckb-cli_v2.0.0_x86_64-unknown-linux-gnu.tar.gz",
                    "ckb-cli_v2.0.0_x86_64-unknown-linux-gnu-portable.tar.gz",
                ],
                [
                    "ckb-cli_v2.0.0_x86_64-unknown-linux-gnu-portable.tar.gz",
                    "ckb-cli_v2.0.0_x86_64-unknown-linux-gnu.tar.gz",
                ],
            ),
            (
                "ckb-cli",
                "v2.0.0",
                LINUX_ARM,
                [
                    "ckb-cli_v2.0.0_aarch64-unknown-linux-gnu.tar.gz",
                    "ckb-cli_v2.0.0_aarch64-unknown-linux-gnu-portable.tar.gz",
                ],
                [
                    "ckb-cli_v2.0.0_aarch64-unknown-linux-gnu-portable.tar.gz",
                    "ckb-cli_v2.0.0_aarch64-unknown-linux-gnu.tar.gz",
                ],
            ),
            (
                "ckb-cli",
                "v2.0.0",
                MAC_X64,
                [
                    "ckb-cli_v2.0.0_x86_64-apple-darwin.zip",
                    "ckb-cli_v2.0.0_x86_64-apple-darwin-portable.zip",
                ],
                [
                    "ckb-cli_v2.0.0_x86_64-apple-darwin-portable.zip",
                    "ckb-cli_v2.0.0_x86_64-apple-darwin.zip",
                ],
            ),
            (
                "ckb-cli",
                "v2.0.0",
                MAC_ARM,
                [
                    "ckb-cli_v2.0.0_aarch64-apple-darwin.zip",
                    "ckb-cli_v2.0.0_aarch64-apple-darwin-portable.zip",
                ],
                [
                    "ckb-cli_v2.0.0_aarch64-apple-darwin-portable.zip",
                    "ckb-cli_v2.0.0_aarch64-apple-darwin.zip",
                ],
            ),
            (
                "ckb-cli",
                "v2.0.0",
                WINDOWS_X64,
                [
                    "ckb-cli_v2.0.0_x86_64-pc-windows-msvc.zip",
                    "ckb-cli_v2.0.0_x86_64-pc-windows-msvc-portable.zip",
                ],
                [
                    "ckb-cli_v2.0.0_x86_64-pc-windows-msvc-portable.zip",
                    "ckb-cli_v2.0.0_x86_64-pc-windows-msvc.zip",
                ],
            ),
            (
                "ckb-debugger",
                "v1.1.1",
                LINUX_X64,
                [
                    "ckb-debugger_v1.1.1_x86_64-unknown-linux-gnu.tar.gz",
                    "ckb-debugger_v1.1.1_x86_64-unknown-linux-gnu-portable.tar.gz",
                ],
                [
                    "ckb-debugger_v1.1.1_x86_64-unknown-linux-gnu-portable.tar.gz",
                    "ckb-debugger_v1.1.1_x86_64-unknown-linux-gnu.tar.gz",
                ],
            ),
            (
                "ckb-debugger",
                "v1.1.1",
                LINUX_ARM,
                [
                    "ckb-debugger_v1.1.1_aarch64-unknown-linux-gnu.tar.gz",
                    "ckb-debugger_v1.1.1_aarch64-unknown-linux-gnu-portable.tar.gz",
                ],
                [
                    "ckb-debugger_v1.1.1_aarch64-unknown-linux-gnu-portable.tar.gz",
                    "ckb-debugger_v1.1.1_aarch64-unknown-linux-gnu.tar.gz",
                ],
            ),
            (
                "ckb-debugger",
                "v1.1.1",
                MAC_ARM,
                [
                    "ckb-debugger_v1.1.1_aarch64-apple-darwin.tar.gz",
                    "ckb-debugger_v1.1.1_aarch64-apple-darwin-portable.tar.gz",
                ],
                [
                    "ckb-debugger_v1.1.1_aarch64-apple-darwin-portable.tar.gz",
                    "ckb-debugger_v1.1.1_aarch64-apple-darwin.tar.gz",
                ],
            ),
            (
                "ckb-debugger",
                "v1.1.1",
                WINDOWS_X64,
                [
                    "ckb-debugger_v1.1.1_x86_64-pc-windows-msvc.tar.gz",
                    "ckb-debugger_v1.1.1_x86_64-pc-windows-msvc-portable.tar.gz",
                ],
                [
                    "ckb-debugger_v1.1.1_x86_64-pc-windows-msvc-portable.tar.gz",
                    "ckb-debugger_v1.1.1_x86_64-pc-windows-msvc.tar.gz",
                ],
            ),
            (
                "fnn",
                "v0.9.1",
                LINUX_X64,
                [
                    "fnn_v0.9.1-x86_64-linux-portable.tar.gz",
                    "fnn_v0.9.1-x86_64-linux.tar.gz",
                ],
                [
                    "fnn_v0.9.1-x86_64-linux-portable.tar.gz",
                    "fnn_v0.9.1-x86_64-linux.tar.gz",
                ],
            ),
            (
                "fnn",
                "v0.9.1",
                LINUX_ARM,
                [
                    "fnn_v0.9.1-aarch64-linux-portable.tar.gz",
                    "fnn_v0.9.1-aarch64-linux.tar.gz",
                ],
                [
                    "fnn_v0.9.1-aarch64-linux-portable.tar.gz",
                    "fnn_v0.9.1-aarch64-linux.tar.gz",
                ],
            ),
            (
                "fnn",
                "v0.9.1",
                MAC_X64,
                [
                    "fnn_v0.9.1-x86_64-darwin-portable.tar.gz",
                    "fnn_v0.9.1-x86_64-darwin.tar.gz",
                ],
                [
                    "fnn_v0.9.1-x86_64-darwin-portable.tar.gz",
                    "fnn_v0.9.1-x86_64-darwin.tar.gz",
                ],
            ),
            (
                "fnn",
                "v0.9.1",
                MAC_ARM,
                [
                    "fnn_v0.9.1-aarch64-darwin-portable.tar.gz",
                    "fnn_v0.9.1-aarch64-darwin.tar.gz",
                ],
                [
                    "fnn_v0.9.1-aarch64-darwin-portable.tar.gz",
                    "fnn_v0.9.1-aarch64-darwin.tar.gz",
                ],
            ),
            (
                "fnn",
                "v0.9.1",
                WINDOWS_X64,
                [
                    "fnn_v0.9.1-x86_64-windows-portable.tar.gz",
                    "fnn_v0.9.1-x86_64-windows.tar.gz",
                ],
                [
                    "fnn_v0.9.1-x86_64-windows-portable.tar.gz",
                    "fnn_v0.9.1-x86_64-windows.tar.gz",
                ],
            ),
            (
                "ckb-light-client",
                "v0.5.4",
                LINUX_X64,
                [
                    "ckb-light-client_v0.5.4-x86_64-linux-portable.tar.gz",
                    "ckb-light-client_v0.5.4-x86_64-linux.tar.gz",
                ],
                [
                    "ckb-light-client_v0.5.4-x86_64-linux-portable.tar.gz",
                    "ckb-light-client_v0.5.4-x86_64-linux.tar.gz",
                ],
            ),
            (
                "ckb-light-client",
                "v0.5.5-rc1",
                LINUX_ARM,
                [
                    "ckb-light-client_v0.5.5-rc1-aarch64-linux-portable.tar.gz",
                    "ckb-light-client_v0.5.5-rc1-aarch64-linux.tar.gz",
                ],
                [
                    "ckb-light-client_v0.5.5-rc1-aarch64-linux-portable.tar.gz",
                    "ckb-light-client_v0.5.5-rc1-aarch64-linux.tar.gz",
                ],
            ),
            (
                "ckb-light-client",
                "v0.5.4",
                MAC_X64,
                [
                    "ckb-light-client_v0.5.4-x86_64-darwin-portable.tar.gz",
                    "ckb-light-client_v0.5.4-x86_64-darwin.tar.gz",
                ],
                [
                    "ckb-light-client_v0.5.4-x86_64-darwin-portable.tar.gz",
                    "ckb-light-client_v0.5.4-x86_64-darwin.tar.gz",
                ],
            ),
            (
                "ckb-light-client",
                "v0.5.5-rc1",
                MAC_ARM,
                [
                    "ckb-light-client_v0.5.5-rc1-aarch64-darwin-portable.tar.gz",
                    "ckb-light-client_v0.5.5-rc1-aarch64-darwin.tar.gz",
                ],
                [
                    "ckb-light-client_v0.5.5-rc1-aarch64-darwin-portable.tar.gz",
                    "ckb-light-client_v0.5.5-rc1-aarch64-darwin.tar.gz",
                ],
            ),
            (
                "ckb-light-client",
                "v0.5.4",
                WINDOWS_X64,
                [
                    "ckb-light-client_v0.5.4-x86_64-windows-portable.tar.gz",
                    "ckb-light-client_v0.5.4-x86_64-windows.tar.gz",
                ],
                [
                    "ckb-light-client_v0.5.4-x86_64-windows-portable.tar.gz",
                    "ckb-light-client_v0.5.4-x86_64-windows.tar.gz",
                ],
            ),
        ];
        for (tool, tag, host, default, portable) in cases {
            assert_eq!(names(tool, tag, *host, false), default, "{tool} {host:?}");
            assert_eq!(names(tool, tag, *host, true), portable, "{tool} {host:?}");
        }
    }

    #[test]
    fn only_ckb_debugger_has_checksum_files() {
        let debugger = candidates(
            find_tool("ckb-debugger").unwrap(),
            "v1.1.1",
            WINDOWS_X64,
            false,
        )
        .unwrap();
        assert_eq!(debugger[0].format, ArchiveFormat::TarGz);
        assert_eq!(
            debugger[0].sums_file.as_deref(),
            Some("ckb-debugger_v1.1.1_x86_64-pc-windows-msvc-sha256.txt")
        );
        for tool in ["ckb", "ckb-cli", "fnn", "ckb-light-client"] {
            let list = candidates(find_tool(tool).unwrap(), "v1.0.0", LINUX_X64, false).unwrap();
            assert!(list.iter().all(|candidate| candidate.sums_file.is_none()));
        }
    }

    #[test]
    fn never_names_centos_builds() {
        for tool in ["ckb", "ckb-cli", "ckb-debugger", "fnn", "ckb-light-client"] {
            for prefer_portable in [false, true] {
                let list = names(tool, "v1.0.0", LINUX_X64, prefer_portable);
                assert!(list.iter().all(|name| !name.contains("centos")));
            }
        }
    }

    #[test]
    fn unsupported_hosts_fail_without_names() {
        let freebsd = Host {
            os: Os::Other("freebsd"),
            arch: Arch::X86_64,
        };
        let err = ensure_supported(find_tool("ckb-debugger").unwrap(), freebsd).unwrap_err();
        assert_eq!(
            err.to_string(),
            "no official ckb-debugger binary for freebsd/x86_64"
        );
        for tool in TOOLS_WITH_ARCHIVES {
            let spec = find_tool(tool).unwrap();
            assert!(ensure_supported(spec, freebsd).is_err());
            assert!(candidates(spec, "v1.0.0", freebsd, false).is_err());
        }
    }

    const TOOLS_WITH_ARCHIVES: [&str; 5] =
        ["ckb", "ckb-cli", "ckb-debugger", "fnn", "ckb-light-client"];

    #[test]
    fn a_recipe_host_without_a_binary_is_supported() {
        ensure_supported(find_tool("ckb-debugger").unwrap(), MAC_X64).unwrap();
        assert_eq!(
            names("ckb-debugger", "v1.1.2", MAC_X64, false),
            [
                "ckb-debugger_v1.1.2_x86_64-apple-darwin.tar.gz",
                "ckb-debugger_v1.1.2_x86_64-apple-darwin-portable.tar.gz",
            ]
        );
    }

    #[test]
    fn windows_on_arm_takes_the_x64_candidates_and_prints_the_note() {
        for tool in TOOLS_WITH_ARCHIVES {
            let spec = find_tool(tool).unwrap();
            ensure_supported(spec, WINDOWS_ARM).unwrap();
            ensure_runs_x64(spec, WINDOWS_ARM, || true).unwrap();
            for prefer_portable in [false, true] {
                assert_eq!(
                    candidates(spec, "v1.0.0", WINDOWS_ARM, prefer_portable).unwrap(),
                    candidates(spec, "v1.0.0", WINDOWS_X64, prefer_portable).unwrap(),
                    "{tool}"
                );
            }
            assert_eq!(
                emulation_note(spec, "v1.0.0", WINDOWS_ARM).unwrap(),
                format!(
                    "No Windows Arm64 build of {tool} v1.0.0; installing the x64 build, which Windows runs under emulation."
                )
            );
        }
    }

    #[test]
    fn windows_on_arm_without_x64_support_is_refused_before_any_request() {
        let fnn = find_tool("fnn").unwrap();
        let err = ensure_runs_x64(fnn, WINDOWS_ARM, || false).unwrap_err();
        assert_eq!(
            err.to_string(),
            "This Windows on Arm can't run x64 programs; ckbup needs Windows 11 to install fnn."
        );
        let moleculec = find_tool("moleculec").unwrap();
        ensure_runs_x64(moleculec, WINDOWS_ARM, || {
            panic!("moleculec builds natively")
        })
        .unwrap();
        assert_eq!(emulation_note(moleculec, "v0.9.2", WINDOWS_ARM), None);
    }

    #[test]
    fn native_x86_64_windows_is_unchanged() {
        for tool in TOOLS_WITH_ARCHIVES {
            let spec = find_tool(tool).unwrap();
            ensure_runs_x64(spec, WINDOWS_X64, || panic!("asked only on Arm")).unwrap();
            assert_eq!(emulation_note(spec, "v1.0.0", WINDOWS_X64), None);
            for host in [LINUX_X64, LINUX_ARM, MAC_X64, MAC_ARM] {
                ensure_runs_x64(spec, host, || panic!("asked only on Arm")).unwrap();
            }
        }
    }
}
