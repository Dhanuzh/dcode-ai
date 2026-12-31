//! The one place HTTP clients are made. reqwest uses rustls without a
//! built-in crypto provider, so ring (the same one iroh uses) is installed
//! once, before the first client: a client built any other way panics.
//! `clippy.toml` refuses `reqwest::Client::new()` and friends elsewhere.

#![allow(clippy::disallowed_methods)]

use std::path::{Path, PathBuf};
use std::sync::{Once, OnceLock};

/// Install ring as the process's rustls provider (once; harmless after).
pub fn install_tls() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // Already installed by someone else is fine too.
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

/// Certificates trusted besides the system's (`[network] ca_bundle`).
static EXTRA: OnceLock<Extra> = OnceLock::new();

struct Extra {
    path: PathBuf,
    certs: Vec<reqwest::Certificate>,
}

fn read_bundle(path: &Path) -> Result<Vec<reqwest::Certificate>, String> {
    install_tls();
    if !path.is_absolute() {
        // Relative, the project folder could supply the file.
        return Err(format!("{}: give the full path", path.display()));
    }
    let pem = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let certs = reqwest::Certificate::from_pem_bundle(&pem)
        .map_err(|e| format!("{}: {}", path.display(), explain(&e)))?;
    if certs.is_empty() {
        return Err(format!(
            "{}: no certificates found (it must be a PEM file, with `-----BEGIN CERTIFICATE-----`)",
            path.display()
        ));
    }
    // The verifier reads them only when a client is made: find out now.
    reqwest::Client::builder()
        .tls_certs_merge(certs.clone())
        .build()
        .map_err(|e| format!("{}: {}", path.display(), explain(&e)))?;
    Ok(certs)
}

/// Trust the certificates in the PEM file `path` too, in every client made
/// from now on. Call it once, before the first request. Returns how many.
pub fn trust(path: &Path) -> Result<usize, String> {
    let certs = read_bundle(path)?;
    let n = certs.len();
    let _ = EXTRA.set(Extra {
        path: path.to_path_buf(),
        certs,
    });
    Ok(n)
}

/// TLS for a websocket client, when extra certificates are trusted: the
/// usual public roots plus those. `None`: the library's own default.
pub fn websocket_tls() -> Option<std::sync::Arc<rustls::ClientConfig>> {
    use rustls::pki_types::{CertificateDer, pem::PemObject};
    let extra = EXTRA.get()?;
    let mut roots = rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    let pem = std::fs::read(&extra.path).ok()?;
    roots.add_parsable_certificates(CertificateDer::pem_slice_iter(&pem).flatten());
    Some(std::sync::Arc::new(
        rustls::ClientConfig::builder()
            .with_root_certificates(roots)
            .with_no_client_auth(),
    ))
}

/// The file given to [`trust`]: for programs that make their own requests.
pub fn trusted_file() -> Option<&'static Path> {
    EXTRA.get().map(|e| e.path.as_path())
}

/// `err` with its causes, and what to do when a company proxy is behind it.
pub fn explain(err: &reqwest::Error) -> String {
    use std::error::Error;
    let mut msg = err.to_string();
    let mut src = err.source();
    while let Some(s) = src {
        msg.push_str(": ");
        msg.push_str(&s.to_string());
        src = s.source();
    }
    if is_certificate_error(&msg) {
        msg.push_str(". ");
        msg.push_str(CERTIFICATE_HINT);
    }
    msg
}

/// Whether `msg` says that a server's certificate wasn't accepted.
pub fn is_certificate_error(msg: &str) -> bool {
    msg.contains("invalid peer certificate")
}

const CERTIFICATE_HINT: &str = "If your company checks HTTPS traffic with its own \
certificate, ask IT for it as a PEM file and set `ca_bundle = \"/full/path.pem\"` under \
`[network]` in ~/.dcode-ai/config.toml";

/// `reqwest::Client::new()`.
pub fn client() -> reqwest::Client {
    builder().build().expect("HTTP client")
}

/// `reqwest::Client::builder()`.
pub fn builder() -> reqwest::ClientBuilder {
    install_tls();
    let b = reqwest::Client::builder();
    match EXTRA.get() {
        Some(e) => b.tls_certs_merge(e.certs.clone()),
        None => b,
    }
}

/// `reqwest::blocking::Client::new()`.
pub fn blocking_client() -> reqwest::blocking::Client {
    blocking_builder().build().expect("HTTP client")
}

/// `reqwest::blocking::Client::builder()`.
pub fn blocking_builder() -> reqwest::blocking::ClientBuilder {
    install_tls();
    let b = reqwest::blocking::Client::builder();
    match EXTRA.get() {
        Some(e) => b.tls_certs_merge(e.certs.clone()),
        None => b,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_client_builds_without_a_provider_installed_first() {
        // Would panic inside reqwest if the provider weren't installed.
        let _ = super::builder().build().unwrap();
        let _ = super::client();
    }

    /// Self-signed, made for this test.
    const PEM: &str = "\
-----BEGIN CERTIFICATE-----\n\
MIIBYjCCAQigAwIBAgIUFLYykmuZlnEqmk1dIV9B2BRh9WgwCgYIKoZIzj0EAwIw\n\
FzEVMBMGA1UEAwwMVGVzdCBDb3JwIENBMB4XDTI2MTIzMTE4MDcxOVoXDTM2MTIy\n\
ODE4MDcxOVowFzEVMBMGA1UEAwwMVGVzdCBDb3JwIENBMFkwEwYHKoZIzj0CAQYI\n\
KoZIzj0DAQcDQgAEQNzTob84LTe0jz1SuF5oZ8Vl5JIkBwMrQP5DXniQkmK5pRC7\n\
Qfc9CC+RX3iGJGLJkYZa6jbd73/MNICoytGDO6MyMDAwHQYDVR0OBBYEFFTTiku2\n\
hkxUV60pSVyxcEZXEfLvMA8GA1UdEwEB/wQFMAMBAf8wCgYIKoZIzj0EAwIDSAAw\n\
RQIgTAhFu16bcoA+nFgU1L9ySrtFkows5asdw2h/yv7t6doCIQCuZya6oPmRIV6D\n\
6GrVe6SHpkWiepiwR/p86i94hac8QQ==\n\
-----END CERTIFICATE-----\n";

    #[test]
    fn a_certificate_file_is_checked_before_it_is_trusted() {
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str, text: &str| {
            let p = dir.path().join(name);
            std::fs::write(&p, text).unwrap();
            p
        };
        let two = file("two.pem", &format!("# Corp\n{PEM}{PEM}"));
        assert_eq!(super::read_bundle(&two).unwrap().len(), 2);
        let err = |p: &std::path::Path| super::read_bundle(p).unwrap_err();
        assert!(err(&dir.path().join("none.pem")).contains("none.pem"));
        assert!(err(&file("empty.pem", "hello")).contains("BEGIN CERTIFICATE"));
        assert!(err("corp.pem".as_ref()).contains("full path"));
    }

    #[test]
    fn a_certificate_error_names_the_setting() {
        assert!(super::is_certificate_error(
            "error sending request: invalid peer certificate: UnknownIssuer"
        ));
        assert!(!super::is_certificate_error("connection reset by peer"));
    }
}
