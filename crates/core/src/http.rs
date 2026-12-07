//! The one place HTTP clients are made. reqwest uses rustls without a
//! built-in crypto provider, so ring (the same one iroh uses) is installed
//! once, before the first client: a client built any other way panics.
//! `clippy.toml` refuses `reqwest::Client::new()` and friends elsewhere.

#![allow(clippy::disallowed_methods)]

use std::sync::Once;

/// Install ring as the process's rustls provider (once; harmless after).
pub fn install_tls() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // Already installed by someone else is fine too.
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

/// `reqwest::Client::new()`.
pub fn client() -> reqwest::Client {
    install_tls();
    reqwest::Client::new()
}

/// `reqwest::Client::builder()`.
pub fn builder() -> reqwest::ClientBuilder {
    install_tls();
    reqwest::Client::builder()
}

/// `reqwest::blocking::Client::new()`.
pub fn blocking_client() -> reqwest::blocking::Client {
    install_tls();
    reqwest::blocking::Client::new()
}

/// `reqwest::blocking::Client::builder()`.
pub fn blocking_builder() -> reqwest::blocking::ClientBuilder {
    install_tls();
    reqwest::blocking::Client::builder()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_client_builds_without_a_provider_installed_first() {
        // Would panic inside reqwest if the provider weren't installed.
        let _ = super::builder().build().unwrap();
        let _ = super::client();
    }
}
