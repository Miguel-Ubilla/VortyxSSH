//! Provider for the Nginx service.
//!
//! Spots the Nginx web server using the probe output.

use async_trait::async_trait;

use super::ServiceProbe;
use crate::notices::DetectedKind;
use crate::ssh::scan::ScanOutput;

/// Provider for the Nginx service.
#[derive(Debug)]
pub struct NginxProbe;

#[async_trait]
impl ServiceProbe for NginxProbe {
    fn service_kind(&self) -> DetectedKind {
        DetectedKind::Nginx
    }

    fn is_present(&self, probe_output: &ScanOutput) -> bool {
        // Look for nginx among the systemd services OR as a running nginx process
        if let Some(services) = probe_output.section("SERVICES")
            && services.contains("nginx")
        {
            return true;
        }
        if let Some(processes) = probe_output.section("PROCESS")
            && processes.contains("nginx")
        {
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_nginx_detect_from_process() {
        let probe = "===VTX:PROCESS===\nroot 1234 nginx: master process\n";
        let parsed = ScanOutput::from_text(probe).expect("should parse");
        assert!(NginxProbe.is_present(&parsed));
    }
}
