//! Provider for the PostgreSQL service.
//!
//! PostgreSQL is detected from the probe output.

use async_trait::async_trait;

use super::ServiceProbe;
use crate::notices::DetectedKind;
use crate::ssh::scan::ScanOutput;

/// Provider for the PostgreSQL service.
#[derive(Debug)]
pub struct PostgresProbe;

#[async_trait]
impl ServiceProbe for PostgresProbe {
    fn service_kind(&self) -> DetectedKind {
        DetectedKind::PostgreSQL
    }

    fn is_present(&self, probe_output: &ScanOutput) -> bool {
        // Look for the postgresql service in systemd OR for port 5432 among the listening ports
        if let Some(services) = probe_output.section("SERVICES")
            && services.contains("postgresql")
        {
            return true;
        }
        if let Some(listen) = probe_output.section("LISTEN")
            && (listen.contains(":5432") || listen.contains("5432"))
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
    fn check_pg_detect_from_systemd() {
        let probe = "===VTX:SERVICES===\npostgresql.service\nsshd.service\n";
        let parsed = ScanOutput::from_text(probe).expect("should parse");
        assert!(PostgresProbe.is_present(&parsed));
    }

    #[test]
    fn check_pg_detect_from_port() {
        let probe = "===VTX:LISTEN===\n0.0.0.0:5432\tLISTEN\n";
        let parsed = ScanOutput::from_text(probe).expect("should parse");
        assert!(PostgresProbe.is_present(&parsed));
    }
}
