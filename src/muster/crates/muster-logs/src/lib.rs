//! muster-logs: automatic log upload from desktops (ADR 0022).
//!
//! Once an hour musterd sends what its log files gained since the last
//! acknowledged upload ([`collect`]), redacted on the device ([`redact`])
//! and signed with the device key ([`wire`], [`upload`]), to the collector
//! behind Cloudflare (ADR 0022). The collector
//! (`server` feature,
//! `muster-logs serve`) verifies each upload, drops ranges it already holds,
//! and keeps the logs grouped by network, then device, then day.

pub mod collect;
pub mod redact;
pub mod report;
#[cfg(feature = "server")]
pub mod server;
pub mod upload;
pub mod wire;

fn collector_url(host: &str, path: &str) -> Option<String> {
    (!host.is_empty()).then(|| format!("https://{host}{path}"))
}

#[cfg(test)]
mod host_tests {
    #[test]
    fn missing_collector_never_uploads_and_configured_routes_keep_their_paths() {
        for (path, expected) in [
            (crate::wire::PATH, "/v1/logs"),
            (crate::report::PATH, "/v1/reports"),
        ] {
            assert_eq!(super::collector_url("", path), None);
            assert_eq!(
                super::collector_url("logs.example.org", path),
                Some(format!("https://logs.example.org{expected}"))
            );
        }
    }
}
