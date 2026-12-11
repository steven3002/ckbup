use crate::platform::{Arch, Host, Os};

use super::ToolError;

/// How a tool's release archives are packaged on a given OS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Packaging {
    /// `.tar.gz` on every platform.
    TarGzEverywhere,
    /// `.zip` on macOS and Windows, `.tar.gz` on Linux.
    ZipOnMacAndWindows,
}

/// How a release asset name describes the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Naming {
    /// `<tool>_<tag>_<triple><variant>.<ext>`
    Triple,
    /// `<tool>_<tag>-<arch>-<os><variant>.<ext>`
    ArchOs,
}

/// Build variant of a release archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    Standard,
    /// Built with RocksDB's `portable` feature and published with a `-portable` suffix.
    Portable,
}

impl Variant {
    pub fn suffix(self) -> &'static str {
        match self {
            Variant::Standard => "",
            Variant::Portable => "-portable",
        }
    }
}

/// The variant a tool tries first when the user states no preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VariantOrder {
    StandardFirst,
    PortableFirst,
}

impl VariantOrder {
    /// Variants in the order they are tried; `prefer_portable` puts portable first.
    pub fn variants(self, prefer_portable: bool) -> [Variant; 2] {
        match (self, prefer_portable) {
            (VariantOrder::StandardFirst, false) => [Variant::Standard, Variant::Portable],
            _ => [Variant::Portable, Variant::Standard],
        }
    }
}

/// Where a tool's official releases are published.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReleaseSource {
    /// The releases of the GitHub repository `<owner>/<repo>`.
    Github {
        owner: &'static str,
        repo: &'static str,
    },
    /// The versions of the crates.io package `name`, which publish source only.
    CratesIo { name: &'static str },
}

impl ReleaseSource {
    /// The page that lists every release, including those `list --available`
    /// leaves out.
    pub fn releases_page(&self) -> String {
        match self {
            ReleaseSource::Github { owner, repo } => {
                format!("https://github.com/{owner}/{repo}/releases")
            }
            ReleaseSource::CratesIo { name } => format!("https://crates.io/crates/{name}"),
        }
    }

    /// Where to report a problem with the published builds of a GitHub source.
    pub fn issues_page(&self) -> Option<String> {
        match self {
            ReleaseSource::Github { owner, repo } => {
                Some(format!("https://github.com/{owner}/{repo}/issues"))
            }
            ReleaseSource::CratesIo { .. } => None,
        }
    }
}

impl std::fmt::Display for ReleaseSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReleaseSource::Github { owner, repo } => write!(f, "{owner}/{repo}"),
            ReleaseSource::CratesIo { name } => write!(f, "crates.io/crates/{name}"),
        }
    }
}

/// Where a source build takes a tool's code from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildOrigin {
    /// The crates.io package at the release's version.
    CratesIo,
    /// The release's tag in the git repository at `url`.
    GitTag { url: &'static str },
}

/// The Rust toolchain file of a tool's GitHub repository, read at the release's tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PinFile {
    pub owner: &'static str,
    pub repo: &'static str,
    pub path: &'static str,
}

/// What a build needs besides Rust, checked before anything is downloaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildNeed {
    /// `protoc`, named by `PROTOC` or found on PATH.
    Protoc,
    /// `cc`, `c++`, `make` and `perl` on Linux and macOS.
    UnixBuildTools,
    /// `git` on PATH, which the build script runs to record the commit.
    Git,
    /// A MinGW `gcc` on PATH on Windows, for ckb-vm's assembly.
    WindowsGcc,
}

/// How ckbup builds a tool from source with cargo.
#[derive(Debug)]
pub struct BuildRecipe {
    pub origin: BuildOrigin,
    /// The cargo package to install.
    pub package: &'static str,
    /// The toolchain file that pins the Rust version; `None` builds with the
    /// user's default toolchain.
    pub pin: Option<PinFile>,
    /// Hosts that ckbup builds for when a release has no archive for them.
    pub hosts: &'static [(Os, Arch)],
    pub needs: &'static [BuildNeed],
    /// Time and free disk space of a first build, measured on 2 CPUs.
    pub minutes: u32,
    pub disk_gb: f32,
    /// Takes `config/` from the release archive for x86_64 on the same OS.
    pub configs_from_archive: bool,
    /// Appends `-include cstdint` to `CXXFLAGS` on Linux, which RocksDB 8.5
    /// needs with GCC 15's C++ library.
    pub cstdint_on_linux: bool,
}

/// Static description of an installable tool and its official releases.
#[derive(Debug)]
pub struct ToolSpec {
    /// Tool name, also the prefix of its release asset names.
    pub name: &'static str,
    pub source: ReleaseSource,
    pub binary: &'static str,
    /// Further binaries from the package that are put on PATH with `binary`.
    pub companions: &'static [&'static str],
    pub naming: Naming,
    pub packaging: Packaging,
    pub variant_order: VariantOrder,
    /// Whether releases publish a `<archive stem>-sha256.txt` next to each archive.
    pub sums_file: bool,
    /// Hosts for which at least one release has published an official binary.
    pub platforms: &'static [(Os, Arch)],
    pub build: Option<BuildRecipe>,
}

impl ToolSpec {
    /// Whether ckbup can install the tool on `host`: a release has had a
    /// binary for it, the build recipe lists it, or it is Windows on Arm and
    /// the tool has an x64 Windows build.
    pub fn supports(&self, host: Host) -> bool {
        self.platforms.contains(&(host.os, host.arch))
            || self.builds_for(host)
            || self.takes_x64_build_on(host)
    }

    /// Whether the build recipe covers `host` when a release has no archive for it.
    pub fn builds_for(&self, host: Host) -> bool {
        self.build
            .as_ref()
            .is_some_and(|recipe| recipe.hosts.contains(&(host.os, host.arch)))
    }

    /// Whether `host` is Windows on Arm and installs the tool's x64 Windows
    /// build, which Windows 11 runs under emulation.
    pub fn takes_x64_build_on(&self, host: Host) -> bool {
        (host.os, host.arch) == (Os::Windows, Arch::Aarch64)
            && self.platforms.contains(&(Os::Windows, Arch::X86_64))
    }

    /// Whether every release is built from source, because none has archives.
    pub fn always_builds(&self) -> bool {
        matches!(self.source, ReleaseSource::CratesIo { .. })
    }

    /// File names placed on PATH for `host`: the main binary, then its companions.
    pub fn executables(&self, host: Host) -> Vec<String> {
        std::iter::once(self.binary)
            .chain(self.companions.iter().copied())
            .map(|binary| host.executable_name(binary))
            .collect()
    }
}

const ALL_HOSTS: &[(Os, Arch)] = &[
    (Os::Linux, Arch::X86_64),
    (Os::Linux, Arch::Aarch64),
    (Os::Macos, Arch::X86_64),
    (Os::Macos, Arch::Aarch64),
    (Os::Windows, Arch::X86_64),
];

/// Every host cargo builds natively on, Windows on Arm included.
const EVERY_BUILD_HOST: &[(Os, Arch)] = &[
    (Os::Linux, Arch::X86_64),
    (Os::Linux, Arch::Aarch64),
    (Os::Macos, Arch::X86_64),
    (Os::Macos, Arch::Aarch64),
    (Os::Windows, Arch::X86_64),
    (Os::Windows, Arch::Aarch64),
];

const CKB: ToolSpec = ToolSpec {
    name: "ckb",
    source: ReleaseSource::Github {
        owner: "nervosnetwork",
        repo: "ckb",
    },
    binary: "ckb",
    companions: &[],
    naming: Naming::Triple,
    packaging: Packaging::ZipOnMacAndWindows,
    variant_order: VariantOrder::StandardFirst,
    sums_file: false,
    platforms: ALL_HOSTS,
    build: None,
};

const CKB_CLI: ToolSpec = ToolSpec {
    name: "ckb-cli",
    source: ReleaseSource::Github {
        owner: "nervosnetwork",
        repo: "ckb-cli",
    },
    binary: "ckb-cli",
    companions: &[],
    naming: Naming::Triple,
    packaging: Packaging::ZipOnMacAndWindows,
    variant_order: VariantOrder::StandardFirst,
    sums_file: false,
    platforms: ALL_HOSTS,
    build: None,
};

const CKB_DEBUGGER: ToolSpec = ToolSpec {
    name: "ckb-debugger",
    source: ReleaseSource::Github {
        owner: "nervosnetwork",
        repo: "ckb-standalone-debugger",
    },
    binary: "ckb-debugger",
    companions: &[],
    naming: Naming::Triple,
    packaging: Packaging::TarGzEverywhere,
    variant_order: VariantOrder::StandardFirst,
    sums_file: true,
    platforms: &[
        (Os::Linux, Arch::X86_64),
        (Os::Linux, Arch::Aarch64),
        (Os::Macos, Arch::Aarch64),
        (Os::Windows, Arch::X86_64),
    ],
    build: Some(BuildRecipe {
        origin: BuildOrigin::CratesIo,
        package: "ckb-debugger",
        pin: Some(PinFile {
            owner: "nervosnetwork",
            repo: "ckb-standalone-debugger",
            path: "rust-toolchain.toml",
        }),
        hosts: &[(Os::Macos, Arch::X86_64)],
        needs: &[BuildNeed::Protoc, BuildNeed::WindowsGcc],
        minutes: 10,
        disk_gb: 2.3,
        configs_from_archive: false,
        cstdint_on_linux: false,
    }),
};

const FNN: ToolSpec = ToolSpec {
    name: "fnn",
    source: ReleaseSource::Github {
        owner: "nervosnetwork",
        repo: "fiber",
    },
    binary: "fnn",
    companions: &["fnn-cli"],
    naming: Naming::ArchOs,
    packaging: Packaging::TarGzEverywhere,
    variant_order: VariantOrder::PortableFirst,
    sums_file: false,
    platforms: ALL_HOSTS,
    build: None,
};

const CKB_LIGHT_CLIENT: ToolSpec = ToolSpec {
    name: "ckb-light-client",
    source: ReleaseSource::Github {
        owner: "nervosnetwork",
        repo: "ckb-light-client",
    },
    binary: "ckb-light-client",
    companions: &[],
    naming: Naming::ArchOs,
    packaging: Packaging::TarGzEverywhere,
    variant_order: VariantOrder::PortableFirst,
    sums_file: false,
    platforms: ALL_HOSTS,
    build: Some(BuildRecipe {
        origin: BuildOrigin::GitTag {
            url: "https://github.com/nervosnetwork/ckb-light-client",
        },
        package: "ckb-light-client",
        pin: Some(PinFile {
            owner: "nervosnetwork",
            repo: "ckb-light-client",
            path: "rust-toolchain",
        }),
        hosts: &[(Os::Linux, Arch::Aarch64), (Os::Macos, Arch::Aarch64)],
        needs: &[
            BuildNeed::UnixBuildTools,
            BuildNeed::Git,
            BuildNeed::WindowsGcc,
        ],
        minutes: 25,
        disk_gb: 2.5,
        configs_from_archive: true,
        cstdint_on_linux: true,
    }),
};

/// moleculec publishes source only, so it has no archives, and `naming`,
/// `packaging` and `variant_order` are never used.
const MOLECULEC: ToolSpec = ToolSpec {
    name: "moleculec",
    source: ReleaseSource::CratesIo { name: "moleculec" },
    binary: "moleculec",
    companions: &[
        "moleculec-c",
        "moleculec-rust",
        "moleculec-rust-lazy-reader",
    ],
    naming: Naming::ArchOs,
    packaging: Packaging::TarGzEverywhere,
    variant_order: VariantOrder::StandardFirst,
    sums_file: false,
    platforms: &[],
    build: Some(BuildRecipe {
        origin: BuildOrigin::CratesIo,
        package: "moleculec",
        pin: None,
        hosts: EVERY_BUILD_HOST,
        needs: &[],
        minutes: 2,
        disk_gb: 0.4,
        configs_from_archive: false,
        cstdint_on_linux: false,
    }),
};

const TOOLS: &[ToolSpec] = &[CKB, CKB_CLI, CKB_DEBUGGER, FNN, CKB_LIGHT_CLIENT, MOLECULEC];

/// Every supported tool, in the order ckbup lists them.
pub fn all_tools() -> &'static [ToolSpec] {
    TOOLS
}

pub fn find_tool(name: &str) -> Result<&'static ToolSpec, ToolError> {
    TOOLS
        .iter()
        .find(|tool| tool.name == name)
        .ok_or_else(|| ToolError::Unknown {
            name: name.to_string(),
            supported: TOOLS
                .iter()
                .map(|tool| tool.name)
                .collect::<Vec<_>>()
                .join(", "),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn github(repo: &'static str) -> ReleaseSource {
        ReleaseSource::Github {
            owner: "nervosnetwork",
            repo,
        }
    }

    #[test]
    fn finds_known_tools_and_rejects_others() {
        assert_eq!(find_tool("ckb-cli").unwrap().source, github("ckb-cli"));
        assert_eq!(
            find_tool("ckb-debugger").unwrap().source,
            github("ckb-standalone-debugger")
        );
        assert_eq!(find_tool("fnn").unwrap().source, github("fiber"));
        assert_eq!(
            find_tool("moleculec").unwrap().source,
            ReleaseSource::CratesIo { name: "moleculec" }
        );
        let err = find_tool("ckb-foo").unwrap_err().to_string();
        assert!(err.contains("ckb, ckb-cli, ckb-debugger, fnn, ckb-light-client, moleculec"));
    }

    #[test]
    fn lists_every_tool_in_registry_order() {
        let names: Vec<&str> = all_tools().iter().map(|tool| tool.name).collect();
        assert_eq!(
            names,
            [
                "ckb",
                "ckb-cli",
                "ckb-debugger",
                "fnn",
                "ckb-light-client",
                "moleculec"
            ]
        );
    }

    #[test]
    fn names_each_source_and_its_releases_page() {
        let fiber = github("fiber");
        assert_eq!(fiber.to_string(), "nervosnetwork/fiber");
        assert_eq!(
            fiber.releases_page(),
            "https://github.com/nervosnetwork/fiber/releases"
        );
        let moleculec = find_tool("moleculec").unwrap().source;
        assert_eq!(moleculec.to_string(), "crates.io/crates/moleculec");
        assert_eq!(
            moleculec.releases_page(),
            "https://crates.io/crates/moleculec"
        );
    }

    fn host(os: Os, arch: Arch) -> Host {
        Host { os, arch }
    }

    #[test]
    fn recipes_cover_the_gaps_and_moleculec_everywhere() {
        let debugger = find_tool("ckb-debugger").unwrap();
        assert!(debugger.builds_for(host(Os::Macos, Arch::X86_64)));
        assert!(!debugger.builds_for(host(Os::Linux, Arch::X86_64)));
        let light_client = find_tool("ckb-light-client").unwrap();
        assert!(light_client.builds_for(host(Os::Linux, Arch::Aarch64)));
        assert!(light_client.builds_for(host(Os::Macos, Arch::Aarch64)));
        assert!(!light_client.builds_for(host(Os::Windows, Arch::X86_64)));
        for tool in ["ckb", "ckb-cli", "fnn"] {
            assert!(find_tool(tool).unwrap().build.is_none(), "{tool}");
        }

        let moleculec = find_tool("moleculec").unwrap();
        assert!(moleculec.always_builds());
        assert_eq!(
            moleculec.executables(host(Os::Linux, Arch::X86_64)),
            [
                "moleculec",
                "moleculec-c",
                "moleculec-rust",
                "moleculec-rust-lazy-reader"
            ]
        );
        for (os, arch) in EVERY_BUILD_HOST {
            assert!(moleculec.supports(host(*os, *arch)), "{os:?} {arch:?}");
            assert!(moleculec.builds_for(host(*os, *arch)), "{os:?} {arch:?}");
        }
        assert!(!debugger.always_builds());
    }

    #[test]
    fn windows_on_arm_takes_the_x64_build_of_every_tool_with_one() {
        let windows_arm = host(Os::Windows, Arch::Aarch64);
        for tool in ["ckb", "ckb-cli", "ckb-debugger", "fnn", "ckb-light-client"] {
            let spec = find_tool(tool).unwrap();
            assert!(spec.takes_x64_build_on(windows_arm), "{tool}");
            assert!(spec.supports(windows_arm), "{tool}");
            assert!(!spec.takes_x64_build_on(host(Os::Windows, Arch::X86_64)));
        }
        assert!(
            !find_tool("moleculec")
                .unwrap()
                .takes_x64_build_on(windows_arm)
        );
    }

    #[test]
    fn a_host_without_binary_or_recipe_is_unsupported() {
        let freebsd = host(Os::Other("freebsd"), Arch::X86_64);
        for tool in all_tools() {
            assert!(!tool.supports(freebsd), "{}", tool.name);
        }
        assert!(
            !find_tool("ckb-debugger")
                .unwrap()
                .supports(host(Os::Linux, Arch::Other("riscv64")))
        );
    }

    #[test]
    fn variant_order_and_portable_preference() {
        use Variant::{Portable, Standard};
        assert_eq!(
            VariantOrder::StandardFirst.variants(false),
            [Standard, Portable]
        );
        assert_eq!(
            VariantOrder::StandardFirst.variants(true),
            [Portable, Standard]
        );
        assert_eq!(
            VariantOrder::PortableFirst.variants(false),
            [Portable, Standard]
        );
        assert_eq!(
            VariantOrder::PortableFirst.variants(true),
            [Portable, Standard]
        );
    }

    #[test]
    fn fnn_puts_fnn_cli_on_path_and_ckb_only_itself() {
        let windows = Host {
            os: Os::Windows,
            arch: Arch::X86_64,
        };
        assert_eq!(
            find_tool("fnn").unwrap().executables(windows),
            ["fnn.exe", "fnn-cli.exe"]
        );
        assert_eq!(find_tool("ckb").unwrap().executables(windows), ["ckb.exe"]);
    }
}
