//! Orchestrator for service discovery.
//!
//! Performs a Quick Scan in order to find services on remote servers.
//!
//! Architecture:
//! - A Quick Scan happens once for each connection and finds which services exist
//! - Every operation is async and reuses the SSH session already open
//! - Results go to the main loop through CoreEvent

use anyhow::Result;
use tokio::sync::mpsc;

use crate::notices::{EngineEvent, FoundService};
use crate::ssh::detectors::ProbeRegistry;
use crate::ssh::remote::RemoteSession;
use crate::ssh::scan::{ScanOutput, build_scan_script};

/// Runs a Quick Scan over the SSH session provided.
///
/// Quick Scan:
/// 1. Runs the probe script (one single SSH command)
/// 2. Splits the output into sections
/// 3. Uses the service registry to detect which services are there
/// 4. Emits a DiscoveryQuickScanDone event carrying minimal service info
///
/// It is quick (~2-3 seconds) and meant to run on the first connection.
///
/// # Errors
/// An error is returned when the SSH command fails or times out.
/// Parsing errors are dealt with gracefully.
pub async fn scan_services(
    session: &RemoteSession,
    host_id: String,
    tx: mpsc::Sender<EngineEvent>,
) -> Result<()> {
    tracing::debug!(host = %host_id, "starting quick scan");

    // Run the probe script
    let probe_script = build_scan_script();
    let output = session.run_line(probe_script).await?;

    // Parse the output
    let probe_output = ScanOutput::from_text(&output)?;

    // Detect the services through the registry
    let registry = ProbeRegistry::new();
    let detected_kinds = registry.run_detection(&probe_output);

    tracing::debug!(
        host = %host_id,
        services = ?detected_kinds,
        "quick scan detected {} services",
        detected_kinds.len()
    );

    // Build the service info together with basic quick metrics
    let mut services = Vec::new();
    for kind in detected_kinds {
        // Attempt to pull quick metrics out of the probe output
        let quick_metrics = if let Some(provider) = registry.probe_for(&kind) {
            provider.gather_stats(&probe_output)
        } else {
            Vec::new()
        };

        services.push(FoundService {
            kind,
            metrics: quick_metrics,
        });
    }

    // Pull out the OS information and send it through MetricsUpdate
    if let Some(os_info) = probe_output.os_summary() {
        use crate::notices::HostSample;

        // Send a partial metrics update carrying only OS info; the other fields are
        // kept by the merge logic in the main loop.
        let metrics = HostSample {
            os_info: Some(os_info),
            ..HostSample::default()
        };

        tx.send(EngineEvent::MetricsSampled(host_id.clone(), metrics))
            .await
            .ok(); // Discovery must not fail just because the OS info could not be sent
    }

    // Hand the event to the main loop
    tx.send(EngineEvent::ServiceScanDone(host_id, services))
        .await
        .map_err(|_| anyhow::anyhow!("event channel closed"))?;

    Ok(())
}

// Note: pool.rs calls Quick Scan directly
// There it runs inside a spawned tokio task, so the metrics loop is not blocked

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_quick_scan_script_generation() {
        let script = build_scan_script();
        assert!(script.contains("===VTX:OS==="));
        assert!(script.contains("===VTX:DOCKER==="));
        assert!(script.contains("===VTX:SERVICES==="));
    }

    // Integration tests using a mock SSH would be placed here
    // At the moment the unit tests of the probe and the service provider cover this
}
