//! Provider for the Redis service.
//!
//! It spots Redis servers using the probe output.

use async_trait::async_trait;

use super::ServiceProbe;
use crate::notices::DetectedKind;
use crate::ssh::scan::ScanOutput;

/// Provider for the Redis service.
#[derive(Debug)]
pub struct RedisProbe;

#[async_trait]
impl ServiceProbe for RedisProbe {
    fn service_kind(&self) -> DetectedKind {
        DetectedKind::Redis
    }

    fn is_present(&self, probe_output: &ScanOutput) -> bool {
        // Look for Redis on port 6379 among the listening ports OR for a redis process
        if let Some(listen) = probe_output.section("LISTEN")
            && (listen.contains(":6379") || listen.contains("6379"))
        {
            return true;
        }
        if let Some(processes) = probe_output.section("PROCESS")
            && (processes.contains("redis-server") || processes.contains("redis"))
        {
            return true;
        }
        false
    }
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_redis_detect_from_port() {
        let probe = "===VTX:LISTEN===\n0.0.0.0:6379\tLISTEN\n";
        let parsed = ScanOutput::from_text(probe).expect("should parse");
        assert!(RedisProbe.is_present(&parsed));
    }

    #[test]
    fn check_redis_detect_from_process() {
        let probe = "===VTX:PROCESS===\nredis 1234 redis-server\n";
        let parsed = ScanOutput::from_text(probe).expect("should parse");
        assert!(RedisProbe.is_present(&parsed));
    }

    #[test]
    fn check_redis_not_detected() {
        let probe = "===VTX:SERVICES===\nsshd.service\n";
        let parsed = ScanOutput::from_text(probe).expect("should parse");
        assert!(!RedisProbe.is_present(&parsed));
    }
}
