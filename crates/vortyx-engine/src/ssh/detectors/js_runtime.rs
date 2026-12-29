//! Service provider for Node.js.
//!
//! Finds Node.js processes and PM2-managed applications in the probe output.

use async_trait::async_trait;

use super::ServiceProbe;
use crate::notices::DetectedKind;
use crate::ssh::scan::ScanOutput;

/// Service provider for Node.js.
#[derive(Debug)]
pub struct NodeProbe;

#[async_trait]
impl ServiceProbe for NodeProbe {
    fn service_kind(&self) -> DetectedKind {
        DetectedKind::NodeJS
    }

    fn is_present(&self, probe_output: &ScanOutput) -> bool {
        // Look for node processes in the PROCESS section
        if let Some(processes) = probe_output.section("PROCESS")
            && (processes.contains("node ") || processes.contains("/node"))
        {
            return true;
        }
        false
    }
}

// ---------------------------------------------------------------------------
// Tests suite
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_nodejs_detect_from_process() {
        let probe = "===VTX:PROCESS===\nuser 1234 /usr/bin/node server.js\n";
        let parsed = ScanOutput::from_text(probe).expect("should parse");
        assert!(NodeProbe.is_present(&parsed));
    }

    #[test]
    fn check_nodejs_not_detected() {
        let probe = "===VTX:SERVICES===\nsshd.service\n";
        let parsed = ScanOutput::from_text(probe).expect("should parse");
        assert!(!NodeProbe.is_present(&parsed));
    }
}
