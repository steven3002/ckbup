//! Release lookups through each tool's release source. `install`, `update` and
//! `list --available` all find releases here, so they share one meaning of
//! "latest stable".
//!
//! A crates.io version stands in for a release: its tag is `v<version>`, its
//! date is when it was published, and it has no assets.

use crate::crates_io::{CrateIndex, CrateVersion, CratesIoError, IndexClient};
use crate::github::{self, GithubClient, GithubError, Release};
use crate::tools::{ReleaseSource, ToolSpec, newest_first};

/// The stable releases of `tool`, newest first: on GitHub, those of the first
/// page that are not drafts, not flagged as prereleases and have no `-` in
/// the tag; on crates.io, every version that is not yanked and has no `-`.
pub fn stable_releases(
    client: &GithubClient,
    tool: &ToolSpec,
) -> Result<Vec<Release>, GithubError> {
    match tool.source {
        ReleaseSource::Github { owner, repo } => {
            Ok(newest_stable(github::list_releases(client, owner, repo)?))
        }
        ReleaseSource::CratesIo { name } => Ok(stable_versions(&fetch_index(name)?)),
    }
}

/// The newest stable release of `tool` by version order.
///
/// GitHub's own "latest release" follows publication instead, so a fix
/// published later for an older line, or a release candidate without the
/// prerelease flag, would take its place.
pub fn latest_stable(client: &GithubClient, tool: &ToolSpec) -> Result<Release, GithubError> {
    match tool.source {
        ReleaseSource::Github { owner, repo } => {
            pick_latest(tool, github::list_releases(client, owner, repo)?)
        }
        ReleaseSource::CratesIo { name } => Ok(latest_version(tool, &fetch_index(name)?)?),
    }
}

/// The release of `tool` with the exact tag `tag`. On crates.io the tag may
/// leave out the `v`, and a yanked or unknown version is refused.
pub fn release(client: &GithubClient, tool: &ToolSpec, tag: &str) -> Result<Release, GithubError> {
    match tool.source {
        ReleaseSource::Github { owner, repo } => github::fetch_release(client, owner, repo, tag),
        ReleaseSource::CratesIo { name } => Ok(named_version(tool, &fetch_index(name)?, tag)?),
    }
}

/// One request for the crates.io index file of `name`. It goes through the
/// crates.io client, which never carries `GITHUB_TOKEN`.
fn fetch_index(name: &str) -> Result<CrateIndex, CratesIoError> {
    IndexClient::from_env().fetch(name)
}

fn stable_versions(index: &CrateIndex) -> Vec<Release> {
    index.stable().into_iter().map(as_release).collect()
}

fn latest_version(tool: &ToolSpec, index: &CrateIndex) -> Result<Release, CratesIoError> {
    index
        .stable()
        .first()
        .map(|version| as_release(version))
        .ok_or_else(|| CratesIoError::NoStableVersion {
            tool: tool.name.to_string(),
        })
}

fn named_version(tool: &ToolSpec, index: &CrateIndex, tag: &str) -> Result<Release, CratesIoError> {
    let vers = tag.strip_prefix('v').unwrap_or(tag);
    index.version(tool.name, vers).map(as_release)
}

fn as_release(version: &CrateVersion) -> Release {
    Release {
        tag_name: format!("v{}", version.vers),
        draft: false,
        prerelease: false,
        published_at: version.pubtime.clone(),
        assets: Vec::new(),
    }
}

/// Keeps the stable releases of one page and sorts them newest first.
pub fn newest_stable(releases: Vec<Release>) -> Vec<Release> {
    let mut stable: Vec<Release> = releases.into_iter().filter(Release::is_stable).collect();
    stable.sort_by(|a, b| newest_first(&a.tag_name, &b.tag_name));
    stable
}

fn pick_latest(tool: &ToolSpec, releases: Vec<Release>) -> Result<Release, GithubError> {
    let example = releases
        .iter()
        .filter(|release| !release.draft)
        .map(|release| release.tag_name.as_str())
        .min_by(|a, b| newest_first(a, b))
        .unwrap_or("<tag>")
        .to_string();
    newest_stable(releases)
        .into_iter()
        .next()
        .ok_or_else(|| GithubError::NoStableRelease {
            source_name: tool.source.to_string(),
            tool: tool.name.to_string(),
            example,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::find_tool;

    fn moleculec_index() -> CrateIndex {
        CrateIndex::parse(
            "index",
            include_str!("../../tests/data/moleculec-index.ndjson"),
        )
        .unwrap()
    }

    #[test]
    fn crates_io_versions_become_stable_releases_newest_first() {
        let releases = stable_versions(&moleculec_index());
        assert_eq!(releases.len(), 28);
        assert_eq!(releases[0].tag_name, "v0.9.2");
        assert_eq!(releases[0].published_date(), Some("2025-11-21"));
        assert!(releases.iter().all(|release| release.is_stable()));
        assert!(releases.iter().all(|release| release.assets.is_empty()));
        for yanked in ["v0.7.4", "v0.2.1"] {
            assert!(releases.iter().all(|release| release.tag_name != yanked));
        }
    }

    #[test]
    fn the_latest_crates_io_version_skips_yanked_and_pre_release_ones() {
        let moleculec = find_tool("moleculec").unwrap();
        assert_eq!(
            latest_version(moleculec, &moleculec_index())
                .unwrap()
                .tag_name,
            "v0.9.2"
        );
        let index = CrateIndex::parse(
            "index",
            "{\"vers\":\"0.9.0\"}
{\"vers\":\"0.9.1\",\"yanked\":true}
{\"vers\":\"1.0.0-rc1\"}
",
        )
        .unwrap();
        assert_eq!(
            latest_version(moleculec, &index).unwrap().tag_name,
            "v0.9.0"
        );
        let none = CrateIndex::parse(
            "index",
            "{\"vers\":\"0.9.1\",\"yanked\":true}
",
        )
        .unwrap();
        assert_eq!(
            latest_version(moleculec, &none).unwrap_err().to_string(),
            "moleculec has no stable version on crates.io"
        );
    }

    #[test]
    fn a_named_crates_io_version_resolves_with_or_without_the_v() {
        let moleculec = find_tool("moleculec").unwrap();
        let index = moleculec_index();
        for tag in ["v0.9.2", "0.9.2"] {
            let release = named_version(moleculec, &index, tag).unwrap();
            assert_eq!(release.tag_name, "v0.9.2");
            assert_eq!(
                release.published_at.as_deref(),
                Some("2025-11-21T06:35:02Z")
            );
        }
        assert_eq!(
            named_version(moleculec, &index, "v0.7.4")
                .unwrap_err()
                .to_string(),
            "moleculec 0.7.4 was yanked on crates.io; pick another version (ckbup list moleculec --available)"
        );
    }

    fn page(json: &str) -> Vec<Release> {
        serde_json::from_str(json).unwrap()
    }

    fn tags(releases: &[Release]) -> Vec<&str> {
        releases
            .iter()
            .map(|release| release.tag_name.as_str())
            .collect()
    }

    #[test]
    fn keeps_stable_releases_newest_first() {
        let releases = page(
            r#"[
            {"tag_name": "v0.9.1", "assets": []},
            {"tag_name": "v1.2.0-rc1", "draft": false, "prerelease": false, "assets": []},
            {"tag_name": "v1.3.0-rc1", "draft": false, "prerelease": true, "assets": []},
            {"tag_name": "v1.4.0", "draft": true, "prerelease": false, "assets": []},
            {"tag_name": "v0.31.0", "draft": false, "prerelease": true, "assets": []},
            {"tag_name": "v0.10.1", "assets": []}
        ]"#,
        );

        assert_eq!(tags(&newest_stable(releases)), ["v0.10.1", "v0.9.1"]);
    }

    #[test]
    fn a_later_fix_on_an_older_line_is_not_the_latest() {
        let ckb = find_tool("ckb").unwrap();
        let releases = page(
            r#"[
            {"tag_name": "v0.209.1", "published_at": "2026-10-20T00:00:00Z", "assets": []},
            {"tag_name": "v0.210.0", "published_at": "2026-09-17T00:00:00Z", "assets": []},
            {"tag_name": "v0.211.0-rc1", "published_at": "2026-10-25T00:00:00Z", "assets": []}
        ]"#,
        );

        assert_eq!(pick_latest(ckb, releases).unwrap().tag_name, "v0.210.0");
    }

    #[test]
    fn a_page_without_a_stable_release_names_a_version_to_try() {
        let fnn = find_tool("fnn").unwrap();
        let releases = page(
            r#"[
            {"tag_name": "v0.11.0-rc1", "prerelease": true, "assets": []},
            {"tag_name": "v0.11.0-rc2", "prerelease": true, "assets": []},
            {"tag_name": "v0.12.0", "draft": true, "assets": []}
        ]"#,
        );

        assert_eq!(
            pick_latest(fnn, releases).unwrap_err().to_string(),
            "nervosnetwork/fiber has no stable release on its first page; name a version, for example ckbup install fnn@v0.11.0-rc2"
        );
        assert_eq!(
            pick_latest(fnn, Vec::new()).unwrap_err().to_string(),
            "nervosnetwork/fiber has no stable release on its first page; name a version, for example ckbup install fnn@<tag>"
        );
    }
}
