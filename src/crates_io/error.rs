use thiserror::Error;

#[derive(Debug, Error)]
pub enum CratesIoError {
    #[error("request to {url} failed: {source}")]
    Request {
        url: String,
        #[source]
        source: ureq::Error,
    },
    #[error("{url} returned HTTP {status}")]
    Status { url: String, status: u16 },
    #[error("crates.io has no package named {name}")]
    NoPackage { name: String },
    #[error("unexpected line {line} in {url}: {source}")]
    InvalidIndex {
        url: String,
        line: usize,
        #[source]
        source: serde_json::Error,
    },
    #[error(
        "{tool} {version} was yanked on crates.io; pick another version (ckbup list {tool} --available)"
    )]
    Yanked { tool: String, version: String },
    #[error(
        "{tool} {version} is not on crates.io; pick another version (ckbup list {tool} --available)"
    )]
    UnknownVersion { tool: String, version: String },
    #[error("{tool} has no stable version on crates.io")]
    NoStableVersion { tool: String },
}
