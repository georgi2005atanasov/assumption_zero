//! PostgreSQL connection-string parsing and TLS configuration.

use anyhow::{Context, Result};
use std::sync::Arc;

pub const DEFAULT_PG_CONNECTION: &str = "Host=172.17.0.3;Database=assumption_zero;Username=postgres;Password=mysecretpassword;Trust Server Certificate=true;";

pub fn pg_config(s: &str) -> Result<tokio_postgres::Config> {
    Ok(pg_settings(s)?.0)
}

pub(super) fn pg_settings(s: &str) -> Result<(tokio_postgres::Config, bool)> {
    if !s.contains(';') {
        return Ok((s.parse()?, false));
    }
    let mut c = tokio_postgres::Config::new();
    let mut trust_certificate = false;
    // Npgsql-style local connection strings. Quoted values support semicolons.
    let mut fields = Vec::new();
    let (mut part, mut quote) = (String::new(), None);
    let mut chars = s.chars().peekable();
    while let Some(ch) = chars.next() {
        if let Some(q) = quote {
            if ch == q {
                if chars.peek() == Some(&q) {
                    part.push(ch);
                    chars.next();
                } else {
                    quote = None;
                }
            } else {
                part.push(ch);
            }
        } else if ch == '\'' || ch == '"' {
            quote = Some(ch);
        } else if ch == ';' {
            fields.push(std::mem::take(&mut part));
        } else {
            part.push(ch);
        }
    }
    anyhow::ensure!(quote.is_none(), "unterminated connection-string quote");
    fields.push(part);
    for field in fields {
        if field.trim().is_empty() {
            continue;
        }
        let (k, v) = field
            .split_once('=')
            .context("invalid PG_CONNECTION field")?;
        let v = v.trim();
        match k.trim().to_lowercase().as_str() {
            "host" | "server" => {
                c.host(v);
            }
            "database" => {
                c.dbname(v);
            }
            "username" | "user id" | "user" => {
                c.user(v);
            }
            "password" => {
                c.password(v);
            }
            "port" => {
                c.port(v.parse()?);
            }
            "timeout" | "connection timeout" => {
                c.connect_timeout(std::time::Duration::from_secs(v.parse()?));
            }
            "ssl mode" => {
                c.ssl_mode(match v.to_lowercase().as_str() {
                    "disable" => tokio_postgres::config::SslMode::Disable,
                    "prefer" => tokio_postgres::config::SslMode::Prefer,
                    "require" | "verifyfull" | "verify-full" => {
                        tokio_postgres::config::SslMode::Require
                    }
                    _ => anyhow::bail!("unsupported PostgreSQL SSL mode"),
                });
            }
            "search path" => {
                c.options(format!("-csearch_path={v}"));
            }
            "trust server certificate" => {
                trust_certificate =
                    v.parse::<bool>()
                        .or_else(|_| match v.to_lowercase().as_str() {
                            "true" => Ok(true),
                            "false" => Ok(false),
                            _ => Err(anyhow::anyhow!("invalid Trust Server Certificate")),
                        })?;
            }
            "pooling" => (),
            _ => anyhow::bail!("unsupported PostgreSQL option {k}"),
        }
    }
    Ok((c, trust_certificate))
}

#[derive(Debug)]
struct ExplicitlyTrustedCertificate;
impl rustls::client::danger::ServerCertVerifier for ExplicitlyTrustedCertificate {
    fn verify_server_cert(
        &self,
        _end: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _name: &rustls::pki_types::ServerName<'_>,
        _ocsp: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> std::result::Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> std::result::Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &rustls::crypto::ring::default_provider().signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> std::result::Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &rustls::crypto::ring::default_provider().signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        rustls::crypto::ring::default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

pub(super) fn pg_tls(trust_certificate: bool) -> Result<tokio_postgres_rustls::MakeRustlsConnect> {
    let mut roots = rustls::RootCertStore::empty();
    for certificate in rustls_native_certs::load_native_certs().certs {
        roots.add(certificate)?;
    }
    let mut config = rustls::ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    // Only the user's explicit connection-string setting bypasses certificate trust.
    if trust_certificate {
        config
            .dangerous()
            .set_certificate_verifier(Arc::new(ExplicitlyTrustedCertificate));
    }
    Ok(tokio_postgres_rustls::MakeRustlsConnect::new(config))
}
