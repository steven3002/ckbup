//! One file of a repository at a tag, from raw.githubusercontent.com. It is
//! not a GitHub API request, and the token is never sent with it.

use std::io::{self, Write};

use super::{GithubClient, GithubError};

const RAW_ROOT: &str = "https://raw.githubusercontent.com";
/// The most a fetched file may hold; toolchain files are a few lines.
const MAX_BYTES: usize = 64 * 1024;

/// The text of `path` in `<owner>/<repo>` at `tag`.
pub fn fetch_raw_file(
    client: &GithubClient,
    owner: &str,
    repo: &str,
    tag: &str,
    path: &str,
) -> Result<String, GithubError> {
    fetch_text(client, &format!("{RAW_ROOT}/{owner}/{repo}/{tag}/{path}"))
}

fn fetch_text(client: &GithubClient, url: &str) -> Result<String, GithubError> {
    let mut body = SmallBody::default();
    client.download(url, &mut body)?;
    Ok(String::from_utf8_lossy(&body.0).into_owned())
}

/// A buffer that refuses to grow past `MAX_BYTES`.
#[derive(Default)]
struct SmallBody(Vec<u8>);

impl Write for SmallBody {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.0.len() + bytes.len() > MAX_BYTES {
            return Err(io::Error::other(format!(
                "the file is larger than {MAX_BYTES} bytes"
            )));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::github::test_server::{Reply, TestServer};

    #[test]
    fn fetches_the_file_without_the_token() {
        let server = TestServer::start(vec![Reply::full(b"1.92.0\n", &[])]);
        let client = GithubClient::for_test_server_with_token("secret-token");

        let text = fetch_text(&client, &server.url("/o/r/v1.0.0/rust-toolchain")).unwrap();

        assert_eq!(text, "1.92.0\n");
        let requests = server.requests();
        assert_eq!(requests[0].path, "/o/r/v1.0.0/rust-toolchain");
        assert_eq!(requests[0].header("authorization"), None);
    }

    #[test]
    fn a_missing_file_is_not_found() {
        let server = TestServer::start(vec![Reply::new(
            "404 Not Found",
            &[("Content-Length", "0".to_string())],
            b"",
        )]);
        let url = server.url("/o/r/v0.1.0/rust-toolchain");
        let err = fetch_text(&GithubClient::for_test_server(), &url).unwrap_err();
        assert_eq!(err.to_string(), format!("not found: {url}"));
    }

    #[test]
    fn a_large_file_is_refused() {
        let big = vec![b'x'; MAX_BYTES + 1];
        let server = TestServer::start(vec![Reply::full(&big, &[])]);
        let err = fetch_text(&GithubClient::for_test_server(), &server.url("/big"))
            .unwrap_err()
            .to_string();
        assert!(err.contains("larger than 65536 bytes"), "{err}");
    }
}
