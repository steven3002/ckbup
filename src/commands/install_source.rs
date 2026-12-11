//! The source-build install: every moleculec version, a release that has no
//! archive for the host when a build recipe covers it, and forced builds.
//!
//! It says what is about to happen, checks what the build needs, prepares the
//! toolchain and the build folder, runs cargo, checks what cargo built, and
//! places it like a release package, with its install record.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use super::install::{self, InstallOptions};
use crate::archive;
use crate::error::Error;
use crate::github::{self, GithubClient, Release};
use crate::platform::{Arch, Host};
use crate::source_build::{self, BuildError, BuildTarget, CargoFailure, Family};
use crate::store::{self, BuildDir, InstallRecord, Layout, SourceOrigin, SourceRecord, StoreError};
use crate::tools::{self, BuildOrigin, BuildRecipe, PinFile, ToolSpec};

/// Why an install builds from source, which its first line says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// The release has no archive for the host.
    NoArchive,
    /// The tool publishes source only, or the build was forced.
    Always,
}

/// Fails with every missing prerequisite of building `tool` on `host`. It
/// sends no request and writes nothing.
pub fn check_prerequisites(tool: &ToolSpec, host: Host) -> Result<(), Error> {
    Ok(source_build::check_prerequisites(
        tool.name,
        recipe_of(tool),
        host,
    )?)
}

/// Builds `release` of `tool` from source, places it as a new version and
/// returns its folder. The version must not be installed yet.
pub fn install_from_source(
    client: &GithubClient,
    layout: &Layout,
    tool: &ToolSpec,
    host: Host,
    release: &Release,
    reason: Reason,
    options: InstallOptions,
) -> Result<PathBuf, Error> {
    let recipe = recipe_of(tool);
    let tag = release.tag_name.as_str();
    println!("{}", first_line(tool, recipe, tag, host, reason));
    check_prerequisites(tool, host)?;
    let build = BuildDir::open(layout, tool.name, tag)?;

    let pin = match &recipe.pin {
        Some(file) => Some(read_pin(client, file, tag)?),
        None => None,
    };
    let installed_toolchain = match &pin {
        Some(pin) => source_build::ensure_toolchain(pin, host, build.path())?,
        None => false,
    };

    let job = Job {
        client,
        layout,
        tool,
        recipe,
        host,
        release,
        toolchain: pin.as_deref(),
        options,
    };
    let placed = build_and_place(&job, build);
    // A toolchain installed for this build stays, whether the build worked or not.
    if let Some(pin) = pin.filter(|_| installed_toolchain) {
        println!("{}", source_build::uninstall_hint(&pin));
    }
    placed
}

/// A source build whose folder is locked and whose toolchain is ready.
struct Job<'a> {
    client: &'a GithubClient,
    layout: &'a Layout,
    tool: &'a ToolSpec,
    recipe: &'a BuildRecipe,
    host: Host,
    release: &'a Release,
    /// The pinned toolchain; `None` for the user's default.
    toolchain: Option<&'a str>,
    options: InstallOptions,
}

/// Fetches the light client's configs, runs cargo, checks what it built and
/// places the version. The build folder is deleted only after success.
fn build_and_place(job: &Job, build: BuildDir) -> Result<PathBuf, Error> {
    let Job {
        client,
        layout,
        tool,
        recipe,
        host,
        release,
        toolchain,
        options,
    } = *job;
    let tag = release.tag_name.as_str();
    let work = tempfile::tempdir_in(layout.downloads_dir())
        .map_err(StoreError::io("cannot create", &layout.downloads_dir()))?;
    // The configs come first, so a release without any archive stops the
    // install before cargo runs.
    let configs = if recipe.configs_from_archive {
        Some(fetch_configs(
            client,
            layout,
            tool,
            host,
            release,
            options,
            work.path(),
        )?)
    } else {
        None
    };

    let root = build.root_dir();
    let command = source_build::cargo_command(
        BuildTarget {
            recipe,
            tag,
            toolchain,
            root: &root,
            target_dir: &build.target_dir(),
            os: host.os,
        },
        env::var_os("CXXFLAGS").as_deref(),
    );
    println!("Running {}", source_build::command_line(&command));
    let status = source_build::run_cargo(&command, build.path(), &build.log_file())?;
    if !status.success() {
        let log = fs::read(build.log_file()).unwrap_or_default();
        return Err(BuildError::CargoFailed(Box::new(CargoFailure {
            tool: tool.name.to_string(),
            version: tag.to_string(),
            status: status.to_string(),
            hints: source_build::hints(&String::from_utf8_lossy(&log), Family::detect(host.os)),
            folder: build.path().to_path_buf(),
            size: build.size(),
        }))
        .into());
    }

    let meta = source_build::read_install_meta(&root, recipe.package)?;
    let executables = built_executables(tool, host, &meta.bins, &root.join("bin"))?;
    let origin = match recipe.origin {
        BuildOrigin::CratesIo => SourceOrigin::CratesIo,
        BuildOrigin::GitTag { url } => SourceOrigin::Git {
            url: url.to_string(),
            commit: meta.commit.ok_or_else(|| BuildError::NoInstallRecord {
                package: recipe.package.to_string(),
                path: root.join(".crates2.json"),
            })?,
        },
    };
    let short_commit = match &origin {
        SourceOrigin::Git { commit, .. } => commit.get(..7),
        SourceOrigin::CratesIo => None,
    };
    check_version(&root.join("bin").join(&executables[0]), tag, short_commit)?;

    let package = work.path().join("package");
    fs::create_dir_all(&package).map_err(StoreError::io("cannot create", &package))?;
    for name in &executables {
        let from = root.join("bin").join(name);
        fs::copy(&from, package.join(name)).map_err(StoreError::io("cannot copy", &from))?;
    }
    if let Some(configs) = &configs {
        let target = package.join("config");
        fs::rename(&configs.folder, &target).map_err(StoreError::io(
            "cannot move the config templates to",
            &target,
        ))?;
    }
    let record = InstallRecord::Source(SourceRecord {
        package: recipe.package.to_string(),
        origin,
        toolchain: toolchain.unwrap_or("default").to_string(),
        rustc: meta.rustc,
        configs: configs.map(|configs| configs.archive),
    });
    let version_dir =
        store::place_package(layout, tool.name, tag, &package, &executables, &record)?;

    let folder = build.path().to_path_buf();
    if let Err(err) = build.remove() {
        println!(
            "The build folder {} was not deleted ({err}); the next install deletes it after 7 days, or delete it by hand",
            folder.display()
        );
    }
    println!("Installed {} {tag} to {}", tool.name, version_dir.display());
    install::print_package_folders(&version_dir);
    Ok(version_dir)
}

/// The config templates of a source-built version, extracted from an official
/// release archive.
struct Configs {
    /// The archive they came from.
    archive: String,
    /// Their `config/` folder, extracted into the work folder.
    folder: PathBuf,
}

/// `config/` from the release archive for x86_64 on the same OS, the first
/// in the tool's variant order. The archive goes through the same cache,
/// download and checksum steps as any release install.
fn fetch_configs(
    client: &GithubClient,
    layout: &Layout,
    tool: &ToolSpec,
    host: Host,
    release: &Release,
    options: InstallOptions,
    work_dir: &Path,
) -> Result<Configs, Error> {
    let x86_64 = Host {
        os: host.os,
        arch: Arch::X86_64,
    };
    let options = InstallOptions {
        prefer_portable: false,
        ..options
    };
    let (candidate, archive) =
        install::verified_archive(client, layout, tool, x86_64, release, options, work_dir)?;
    let extracted = work_dir.join("configs");
    candidate.format.extract(&archive, &extracted)?;
    let root = archive::package_root(&extracted, &[x86_64.executable_name(tool.binary)])?;
    Ok(Configs {
        archive: candidate.archive,
        folder: root.join("config"),
    })
}

/// The Rust version `file` pins at `tag`, read from raw.githubusercontent.com.
fn read_pin(client: &GithubClient, file: &PinFile, tag: &str) -> Result<String, Error> {
    let text = github::fetch_raw_file(client, file.owner, file.repo, tag, file.path)?;
    source_build::parse_pin(&text).ok_or_else(|| {
        BuildError::PinUnreadable {
            file: format!("{}/{}/{tag}/{}", file.owner, file.repo, file.path),
        }
        .into()
    })
}

/// The main binary and the companions this version has, each checked in
/// `bin_dir`. `bins` is what cargo recorded.
fn built_executables(
    tool: &ToolSpec,
    host: Host,
    bins: &[String],
    bin_dir: &Path,
) -> Result<Vec<String>, BuildError> {
    let main = host.executable_name(tool.binary);
    let companions = tool
        .companions
        .iter()
        .map(|companion| host.executable_name(companion))
        .filter(|name| bins.contains(name));
    let executables: Vec<String> = std::iter::once(main).chain(companions).collect();
    for name in &executables {
        let path = bin_dir.join(name);
        if !path.is_file() {
            return Err(BuildError::BinaryMissing { path });
        }
    }
    Ok(executables)
}

/// Fails unless `binary --version` prints the version of `tag` and, for a
/// git build, its short commit. The whole line is never compared, because
/// some tools add their build time.
fn check_version(binary: &Path, tag: &str, short_commit: Option<&str>) -> Result<(), Error> {
    let output = tools::version_output(binary)?;
    let version = tag.strip_prefix('v').unwrap_or(tag);
    if let Some(missing) = std::iter::once(version)
        .chain(short_commit)
        .find(|part| !output.contains(part))
    {
        return Err(BuildError::VersionMismatch {
            binary: binary.to_path_buf(),
            expected: missing.to_string(),
            output: output.trim().to_string(),
        }
        .into());
    }
    Ok(())
}

fn first_line(
    tool: &ToolSpec,
    recipe: &BuildRecipe,
    tag: &str,
    host: Host,
    reason: Reason,
) -> String {
    let what = match reason {
        Reason::NoArchive => format!(
            "No official {} {tag} build for {}/{}; building it from source with cargo.",
            tool.name,
            host.os.as_str(),
            host.arch.as_str()
        ),
        Reason::Always => format!("Building {} {tag} from source with cargo.", tool.name),
    };
    format!(
        "{what} This can take {} minutes or more and needs about {:.1} GB of free disk space.",
        recipe.minutes, recipe.disk_gb
    )
}

/// The recipe of a tool that reaches the build path; only tools with one do.
fn recipe_of(tool: &ToolSpec) -> &BuildRecipe {
    tool.build
        .as_ref()
        .expect("only tools with a build recipe are built from source")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::Os;
    use crate::tools::find_tool;

    #[test]
    fn the_first_line_gives_the_reason_time_and_disk() {
        let light_client = find_tool("ckb-light-client").unwrap();
        let linux_arm = Host {
            os: Os::Linux,
            arch: Arch::Aarch64,
        };
        assert_eq!(
            first_line(
                light_client,
                recipe_of(light_client),
                "v0.5.4",
                linux_arm,
                Reason::NoArchive
            ),
            "No official ckb-light-client v0.5.4 build for linux/aarch64; building it from source with cargo. This can take 25 minutes or more and needs about 2.5 GB of free disk space."
        );
        let moleculec = find_tool("moleculec").unwrap();
        assert_eq!(
            first_line(
                moleculec,
                recipe_of(moleculec),
                "v0.9.2",
                Host::detect(),
                Reason::Always
            ),
            "Building moleculec v0.9.2 from source with cargo. This can take 2 minutes or more and needs about 0.4 GB of free disk space."
        );
        let debugger = find_tool("ckb-debugger").unwrap();
        assert!(
            first_line(
                debugger,
                recipe_of(debugger),
                "v1.1.2",
                Host::detect(),
                Reason::Always
            )
            .ends_with("10 minutes or more and needs about 2.3 GB of free disk space.")
        );
    }

    #[test]
    fn takes_the_companions_this_version_has() {
        let dir = tempfile::tempdir().unwrap();
        let linux = Host {
            os: Os::Linux,
            arch: Arch::X86_64,
        };
        for name in ["moleculec", "moleculec-c", "moleculec-rust"] {
            fs::write(dir.path().join(name), b"").unwrap();
        }
        let moleculec = find_tool("moleculec").unwrap();
        let bins: Vec<String> = ["moleculec", "moleculec-c", "moleculec-rust"]
            .map(String::from)
            .to_vec();

        assert_eq!(
            built_executables(moleculec, linux, &bins, dir.path()).unwrap(),
            ["moleculec", "moleculec-c", "moleculec-rust"]
        );

        fs::remove_file(dir.path().join("moleculec-c")).unwrap();
        let err = built_executables(moleculec, linux, &bins, dir.path()).unwrap_err();
        assert_eq!(
            err.to_string(),
            format!(
                "cargo reported success but {} is missing",
                dir.path().join("moleculec-c").display()
            )
        );
    }
}
