//! The crates.io sparse index: every published version of a package, from one
//! GET of its index file. It is not a GitHub request, and `GITHUB_TOKEN` is
//! never sent with it.

use std::time::Duration;

use serde::Deserialize;
use ureq::{Agent, Proxy};

use super::CratesIoError;
use crate::tools::newest_first;

const USER_AGENT: &str = concat!("ckbup/", env!("CARGO_PKG_VERSION"));
const INDEX_ROOT: &str = "https://index.crates.io";

/// One line of a package's index file.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct CrateVersion {
    pub vers: String,
    #[serde(default)]
    pub yanked: bool,
    /// `YYYY-MM-DDTHH:MM:SSZ`; missing on versions older than the field.
    #[serde(default)]
    pub pubtime: Option<String>,
}

impl CrateVersion {
    /// Not yanked, and no `-` pre-release suffix.
    pub fn is_stable(&self) -> bool {
        !self.yanked && !self.vers.contains('-')
    }
}

/// Every version of one package, in the order of its index file.
#[derive(Debug)]
pub struct CrateIndex {
    versions: Vec<CrateVersion>,
}

impl CrateIndex {
    /// Reads an index file, one JSON object per line; `url` names it in errors.
    pub fn parse(url: &str, body: &str) -> Result<Self, CratesIoError> {
        let versions = body
            .lines()
            .enumerate()
            .filter(|(_, line)| !line.trim().is_empty())
            .map(|(index, line)| {
                serde_json::from_str(line).map_err(|source| CratesIoError::InvalidIndex {
                    url: url.to_string(),
                    line: index + 1,
                    source,
                })
            })
            .collect::<Result<Vec<CrateVersion>, _>>()?;
        Ok(CrateIndex { versions })
    }

    /// The stable versions, newest first.
    pub fn stable(&self) -> Vec<&CrateVersion> {
        let mut stable: Vec<&CrateVersion> = self
            .versions
            .iter()
            .filter(|version| version.is_stable())
            .collect();
        stable.sort_by(|a, b| newest_first(&a.vers, &b.vers));
        stable
    }

    /// The version `vers` of the package that `tool` installs, refused when it
    /// was yanked or was never published.
    pub fn version(&self, tool: &str, vers: &str) -> Result<&CrateVersion, CratesIoError> {
        let found = self.versions.iter().find(|version| version.vers == vers);
        match found {
            Some(version) if !version.yanked => Ok(version),
            Some(_) => Err(CratesIoError::Yanked {
                tool: tool.to_string(),
                version: vers.to_string(),
            }),
            None => Err(CratesIoError::UnknownVersion {
                tool: tool.to_string(),
                version: vers.to_string(),
            }),
        }
    }
}

/// Reads index files from the sparse index, through the proxy named by the
/// usual environment variables.
pub struct IndexClient {
    agent: Agent,
    root: String,
}

impl IndexClient {
    pub fn from_env() -> Self {
        Self::new(INDEX_ROOT, Proxy::try_from_env())
    }

    /// A client for the local test server at `root`, with no proxy between.
    #[cfg(test)]
    pub fn for_test_server(root: &str) -> Self {
        Self::new(root, None)
    }

    fn new(root: &str, proxy: Option<Proxy>) -> Self {
        let config = Agent::config_builder()
            .user_agent(USER_AGENT)
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(120)))
            .proxy(proxy)
            .build();
        IndexClient {
            agent: Agent::new_with_config(config),
            root: root.to_string(),
        }
    }

    /// One GET of the index file of the package `name`.
    pub fn fetch(&self, name: &str) -> Result<CrateIndex, CratesIoError> {
        let url = format!("{}/{}", self.root, index_path(name));
        let request_error = |source| CratesIoError::Request {
            url: url.clone(),
            source,
        };
        let mut response = self.agent.get(&url).call().map_err(request_error)?;
        let status = response.status().as_u16();
        if status == 404 {
            return Err(CratesIoError::NoPackage {
                name: name.to_string(),
            });
        }
        if !response.status().is_success() {
            return Err(CratesIoError::Status {
                url: url.clone(),
                status,
            });
        }
        let body = response
            .body_mut()
            .read_to_string()
            .map_err(request_error)?;
        CrateIndex::parse(&url, &body)
    }
}

/// Where the index keeps the file of `name`: `1/<name>` and `2/<name>` for
/// short names, `3/<first letter>/<name>`, and `<first two>/<next two>/<name>`
/// for the rest, all in lowercase.
fn index_path(name: &str) -> String {
    let name = name.to_ascii_lowercase();
    match name.len() {
        1 => format!("1/{name}"),
        2 => format!("2/{name}"),
        3 => format!("3/{}/{name}", &name[..1]),
        _ => format!("{}/{}/{name}", &name[..2], &name[2..4]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::github::test_server::{Reply, TestServer};

    const MOLECULEC_INDEX: &str = include_str!("../../tests/data/moleculec-index.ndjson");

    fn moleculec() -> CrateIndex {
        CrateIndex::parse("index", MOLECULEC_INDEX).unwrap()
    }

    #[test]
    fn keeps_the_index_layout_of_the_cargo_book() {
        assert_eq!(index_path("moleculec"), "mo/le/moleculec");
        assert_eq!(index_path("cargo"), "ca/rg/cargo");
        assert_eq!(index_path("Serde"), "se/rd/serde");
        assert_eq!(index_path("syn"), "3/s/syn");
        assert_eq!(index_path("cc"), "2/cc");
        assert_eq!(index_path("a"), "1/a");
    }

    #[test]
    fn the_saved_moleculec_index_has_28_stable_versions() {
        let index = moleculec();
        assert_eq!(index.versions.len(), 30);
        let stable = index.stable();
        assert_eq!(stable.len(), 28);
        assert_eq!(stable[0].vers, "0.9.2");
        assert_eq!(stable[0].pubtime.as_deref(), Some("2025-11-21T06:35:02Z"));
        assert!(stable.iter().all(|version| !version.yanked));
        assert_eq!(stable.last().unwrap().vers, "0.0.1");
    }

    #[test]
    fn refuses_yanked_and_unknown_versions_by_name() {
        let index = moleculec();
        assert_eq!(index.version("moleculec", "0.9.1").unwrap().vers, "0.9.1");
        assert_eq!(
            index.version("moleculec", "0.7.4").unwrap_err().to_string(),
            "moleculec 0.7.4 was yanked on crates.io; pick another version (ckbup list moleculec --available)"
        );
        assert_eq!(
            index.version("moleculec", "0.2.1").unwrap_err().to_string(),
            "moleculec 0.2.1 was yanked on crates.io; pick another version (ckbup list moleculec --available)"
        );
        assert_eq!(
            index.version("moleculec", "0.7.9").unwrap_err().to_string(),
            "moleculec 0.7.9 is not on crates.io; pick another version (ckbup list moleculec --available)"
        );
    }

    #[test]
    fn pre_release_versions_are_not_stable() {
        let index = CrateIndex::parse(
            "index",
            "{\"vers\":\"1.0.0\",\"yanked\":false}\n\n{\"vers\":\"1.1.0-rc1\",\"yanked\":false}\n",
        )
        .unwrap();
        let stable: Vec<&str> = index.stable().iter().map(|v| v.vers.as_str()).collect();
        assert_eq!(stable, ["1.0.0"]);
        assert_eq!(index.version("x", "1.1.0-rc1").unwrap().vers, "1.1.0-rc1");
    }

    #[test]
    fn a_broken_line_is_reported_with_its_number() {
        let err = CrateIndex::parse(
            "https://index.example/x",
            "{\"vers\":\"1.0.0\"}\nnot json\n",
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.starts_with("unexpected line 2 in https://index.example/x: "),
            "{err}"
        );
    }

    #[test]
    fn fetches_one_index_file_without_a_token() {
        let server = TestServer::start(vec![Reply::full(MOLECULEC_INDEX.as_bytes(), &[])]);
        let client = IndexClient::for_test_server(&server.url(""));

        let index = client.fetch("moleculec").unwrap();

        assert_eq!(index.stable().len(), 28);
        let requests = server.requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].path, "/mo/le/moleculec");
        assert_eq!(requests[0].header("authorization"), None);
        assert_eq!(
            requests[0].header("user-agent"),
            Some(concat!("ckbup/", env!("CARGO_PKG_VERSION")))
        );
    }

    #[test]
    fn a_missing_package_is_named() {
        let server = TestServer::start(vec![Reply::new(
            "404 Not Found",
            &[("Content-Length", "0".to_string())],
            b"",
        )]);
        let client = IndexClient::for_test_server(&server.url(""));
        assert_eq!(
            client.fetch("no-such-crate").unwrap_err().to_string(),
            "crates.io has no package named no-such-crate"
        );
    }
}
