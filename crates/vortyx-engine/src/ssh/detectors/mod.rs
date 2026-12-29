//! Registry of service providers together with the trait definitions.
//!
//! Every service (Docker, PostgreSQL, Nginx, etc.) provides an implementation of the
//! [`ServiceProbe`] trait. From the probe output, the registry works out which providers
//! are relevant for a given server.

use async_trait::async_trait;

use crate::notices::{DetectedKind, ServiceStat};
use crate::ssh::scan::ScanOutput;

// Modules for each service provider
pub mod container_runtime;
pub mod js_runtime;
pub mod kv_store;
pub mod sql_server;
pub mod web_proxy;

/// Trait for detecting a specific service from probe output.
///
/// Every provider supplies:
/// 1. Fast detection based on the probe output
/// 2. Extraction of basic metrics from Quick Scan output
#[async_trait]
pub trait ServiceProbe: Send + Sync + std::fmt::Debug {
    /// Gives back the kind of service this provider is responsible for.
    fn service_kind(&self) -> DetectedKind;

    /// Quick check: does the server have this service?
    ///
    /// Invoked during Quick Scan with the already-parsed probe output.
    /// It must be fast — verify presence only, without gathering detailed metrics.
    fn is_present(&self, probe_output: &ScanOutput) -> bool;

    /// Pulls basic metrics out of the Quick Scan probe output.
    ///
    /// Called right away during Quick Scan so that basic service
    /// information is available. The default implementation yields no metrics.
    fn gather_stats(&self, _probe_output: &ScanOutput) -> Vec<ServiceStat> {
        Vec::new()
    }
}

/// Registry of services that handles every available provider.
#[derive(Debug)]
pub struct ProbeRegistry {
    providers: Vec<Box<dyn ServiceProbe>>,
}

impl ProbeRegistry {
    /// Builds a new registry containing every built-in provider.
    /// Support covers only 5 core services: Docker, Nginx, PostgreSQL, Redis, Node.js.
    pub fn new() -> Self {
        let providers: Vec<Box<dyn ServiceProbe>> = vec![
            Box::new(container_runtime::DockerProbe),
            Box::new(web_proxy::NginxProbe),
            Box::new(sql_server::PostgresProbe),
            Box::new(kv_store::RedisProbe),
            Box::new(js_runtime::NodeProbe),
        ];

        Self { providers }
    }

    /// Determines from the probe output which services are present.
    ///
    /// Yields the list of service kinds found.
    pub fn run_detection(&self, probe_output: &ScanOutput) -> Vec<DetectedKind> {
        self.providers
            .iter()
            .filter(|p| p.is_present(probe_output))
            .map(|p| p.service_kind())
            .collect()
    }

    /// Looks up a provider through its service kind.
    pub fn probe_for(&self, kind: &DetectedKind) -> Option<&dyn ServiceProbe> {
        self.providers
            .iter()
            .find(|p| &p.service_kind() == kind)
            .map(|boxed| &**boxed)
    }
}

impl Default for ProbeRegistry {
    fn default() -> Self {
        Self::new()
    }
}

/// Helper that builds a simple service metric.
pub fn stat_int(name: impl Into<String>, value: i64) -> ServiceStat {
    ServiceStat {
        name: name.into(),
        value: crate::notices::Reading::Integer(value),
    }
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_registry_creation() {
        let registry = ProbeRegistry::new();
        assert_eq!(registry.providers.len(), 5); // Docker, Nginx, PostgreSQL, Redis and Node.js
    }

    #[test]
    fn check_registry_get_provider() {
        let registry = ProbeRegistry::new();
        assert!(registry.probe_for(&DetectedKind::Docker).is_some());
        assert!(registry.probe_for(&DetectedKind::Nginx).is_some());
        assert!(registry.probe_for(&DetectedKind::PostgreSQL).is_some());
        assert!(registry.probe_for(&DetectedKind::Redis).is_some());
        assert!(registry.probe_for(&DetectedKind::NodeJS).is_some());
    }
}
