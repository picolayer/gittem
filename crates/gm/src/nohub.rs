//! The error every command gives when no hub answers: what to do about it, and an exit code of its
//! own, so a script can tell "no hub" from "it failed".

/// The exit code of a command that found no hub.
pub const EXIT: u8 = 3;

#[derive(Debug)]
pub struct NoHub(String);

impl std::fmt::Display for NoHub {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "can't reach the hub at {}. Start it with `gm up`, or set GITTEM_HUB to one that runs.", self.0)
    }
}

impl std::error::Error for NoHub {}

/// What a request to the hub at `url` failed with: `NoHub` when nothing took the connection.
pub fn explain(url: &str, e: reqwest::Error) -> anyhow::Error {
    if e.is_connect() { NoHub(url.trim_end_matches('/').to_string()).into() } else { e.into() }
}

pub fn exit_code(e: &anyhow::Error) -> u8 {
    if e.downcast_ref::<NoHub>().is_some() { EXIT } else { 1 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn says_how_to_start_a_hub() {
        // A port just given back: nothing listens on it.
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let url = format!("http://127.0.0.1:{port}/");
        let e = explain(&url, reqwest::get(&url).await.unwrap_err());
        assert!(e.to_string().starts_with(&format!("can't reach the hub at http://127.0.0.1:{port}. Start it")));
        assert_eq!(exit_code(&e), EXIT);
        assert_eq!(exit_code(&anyhow::anyhow!("something else")), 1);
    }
}
