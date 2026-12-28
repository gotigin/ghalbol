//! Process-wide rustls 0.23 crypto provider (required before TLS/WSS).

use std::sync::Once;

// aws-lc's own random source, the timing of the processor, calls abort() when a self-test fails.
// `.cargo/config.toml` turns it off; a build that misses that file must not pass.
const _: () = assert!(
    matches!(option_env!("AWS_LC_SYS_NO_JITTER_ENTROPY"), Some(v) if matches!(v.as_bytes(), b"1")),
    "build inside the repository: .cargo/config.toml sets AWS_LC_SYS_NO_JITTER_ENTROPY=1"
);

static INSTALL: Once = Once::new();

/// Install aws-lc-rs as the default rustls `CryptoProvider` once per process.
pub fn ensure_rustls_crypto_provider() {
    INSTALL.call_once(|| {
        // Already-installed (tests / double start) is fine — do not panic the process.
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    });
}

/// The start of a TLS client's settings, with the usual provider and protocol versions.
pub(crate) fn client_config() -> rustls::ConfigBuilder<rustls::ClientConfig, rustls::WantsVerifier> {
    rustls::ClientConfig::builder_with_provider(rustls::crypto::aws_lc_rs::default_provider().into())
        .with_safe_default_protocol_versions()
        .expect("aws-lc-rs has TLS 1.2 and 1.3")
}

#[cfg(test)]
mod tests {
    use super::ensure_rustls_crypto_provider;

    #[test]
    fn ensure_rustls_is_idempotent() {
        ensure_rustls_crypto_provider();
        ensure_rustls_crypto_provider();
    }

    /// Asks the library itself, in case it was built earlier without the setting.
    #[test]
    fn aws_lc_takes_random_numbers_from_the_system_only() {
        assert!(aws_lc_rs::try_fips_cpu_jitter_entropy().is_err());
    }
}
