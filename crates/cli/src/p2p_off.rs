//! Built without the `p2p` feature: no direct peer-to-peer invites. The
//! same functions as `p2p.rs`, so invites still work on this network, over
//! Tailscale and through the relay; an invite carrying a `p2p-` id says
//! plainly that this build can't dial it.

use crate::invite::{LinkRead, LinkWrite};

/// How an invite marks the host's peer-to-peer id among its addresses.
pub const PREFIX: &str = "p2p-";

const NOT_BUILT: &str = "peer-to-peer invites aren't in this build (built without the `p2p` feature): use `/invite lan` or the relay";

/// Never created: [`listen`] always fails in this build.
pub enum Endpoint {}

impl Endpoint {
    pub fn id(&self) -> EndpointId {
        match *self {}
    }

    pub async fn online(&self) {
        match *self {}
    }

    pub async fn close(&self) {
        match *self {}
    }
}

/// Never created: no peer-to-peer link is ever made in this build.
pub enum Connection {}

/// Like iroh's: dropping the connection closes the link.
impl Drop for Connection {
    fn drop(&mut self) {
        match *self {}
    }
}

/// Never created.
pub enum EndpointId {}

/// Whether an invite address is a peer-to-peer id (`p2p-<id>`), so a guest
/// gets a clear error instead of a failed lookup.
pub fn is_id(host: &str) -> bool {
    host.strip_prefix(PREFIX)
        .is_some_and(|id| id.len() == 52 && id.chars().all(|c| c.is_ascii_alphanumeric()))
}

/// Always off in this build.
pub fn enabled() -> bool {
    false
}

pub fn encode_id(id: &EndpointId) -> String {
    match *id {}
}

pub async fn listen() -> std::io::Result<Endpoint> {
    Err(std::io::Error::other(NOT_BUILT))
}

pub async fn accept(ep: &Endpoint) -> Option<std::io::Result<(LinkRead, LinkWrite, Connection)>> {
    match *ep {}
}

pub async fn dial(_host: &str) -> std::io::Result<(LinkRead, LinkWrite, Connection)> {
    Err(std::io::Error::other(NOT_BUILT))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn says_why_instead_of_failing_quietly() {
        assert!(!enabled());
        let id = format!("{PREFIX}{}", "a".repeat(52));
        assert!(is_id(&id));
        let err = dial(&id).await.err().unwrap().to_string();
        assert!(err.contains("p2p"), "{err}");
        assert!(listen().await.is_err());
    }
}
