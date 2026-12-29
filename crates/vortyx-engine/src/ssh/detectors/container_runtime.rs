//! Provider for the Docker service.
//!
//! It detects Docker and Docker Compose and pulls out basic container metrics.

use async_trait::async_trait;

use super::{ServiceProbe, stat_int};
use crate::notices::DetectedKind;
use crate::ssh::scan::ScanOutput;

/// Provider for the Docker service.
#[derive(Debug)]
pub struct DockerProbe;

#[async_trait]
impl ServiceProbe for DockerProbe {
    fn service_kind(&self) -> DetectedKind {
        DetectedKind::Docker
    }

    fn is_present(&self, probe_output: &ScanOutput) -> bool {
        // See whether the Docker section has any content
        probe_output.contains("DOCKER")
    }

    /// Pulls basic metrics out of the Quick Scan docker ps output.
    /// That lets us display the container count right away.
    fn gather_stats(&self, probe_output: &ScanOutput) -> Vec<super::ServiceStat> {
        let mut metrics = Vec::new();

        if let Some(docker_output) = probe_output.section("DOCKER") {
            // Parsing of docker ps output: ID\tNames\tStatus\tImage
            let lines: Vec<&str> = docker_output.lines().collect();
            let total = lines.len() as i64;

            // Tally the running containers (Status holds "Up")
            let running = lines
                .iter()
                .filter(|line| {
                    let parts: Vec<&str> = line.split('\t').collect();
                    if parts.len() >= 3 {
                        parts[2].contains("Up")
                    } else {
                        false
                    }
                })
                .count() as i64;

            metrics.push(stat_int("containers_total", total));
            metrics.push(stat_int("containers_running", running));
        }

        metrics
    }
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_docker_detect_from_probe() {
        let probe_output = "===VTX:DOCKER===\nabc123\tnginx\tUp 2 hours\tnginx:latest\n";
        let parsed = ScanOutput::from_text(probe_output).expect("should parse");
        let provider = DockerProbe;
        assert!(provider.is_present(&parsed));
    }

    #[test]
    fn check_docker_not_detected_when_absent() {
        let probe_output = "===VTX:OS===\nUbuntu\n";
        let parsed = ScanOutput::from_text(probe_output).expect("should parse");
        let provider = DockerProbe;
        assert!(!provider.is_present(&parsed));
    }
}
