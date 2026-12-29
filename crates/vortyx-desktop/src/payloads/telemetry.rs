//! Connection state, metrics, and the services that were discovered.

use serde::{Deserialize, Serialize};

use vortyx_engine::notices::{
    DetectedKind, FoundService, HostSample, Reading, ServiceStat, TopProcess,
};
use vortyx_engine::ssh::entry::LinkState;

/// Current connection state of a host. It is internally tagged, so the
/// frontend receives a discriminated union keyed on `service_kind`.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum LinkStatePayload {
    Unknown,
    Connecting,
    Connected,
    Failed { message: String },
}

/// One process shown in the "top processes" panel.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct TopProcessPayload {
    pub name: String,
    pub cpu_percent: f64,
    pub mem_percent: f64,
}

/// A snapshot of the metrics of a host. The `Instant` from the core is
/// reduced to `ageSeconds` (seconds elapsed since the sample) so that it can be serialised.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct HostSamplePayload {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu_percent: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ram_percent: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disk_percent: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uptime: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub load_avg: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub os_info: Option<String>,
    pub top_processes: Vec<TopProcessPayload>,
    pub age_seconds: u64,
}

/// A kind of service detected on a host; it mirrors `vortyx_engine::notices::ServiceKind`.
/// The wire names are lowercase (`docker`, `nginx`, `postgresql`, `redis`, `nodejs`);
/// should the core add a kind, extend this enum so that it is never dropped without notice.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "lowercase")]
pub enum ServiceTypePayload {
    Docker,
    Nginx,
    PostgreSQL,
    Redis,
    NodeJS,
}

/// A single quick-scan metric of a detected service. At present `Reading`
/// holds only integers; widen this if the core adds a variant that is not integral.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ServiceStatPayload {
    pub name: String,
    pub value: i64,
}

/// A service found on a host, together with its quick-scan metrics.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct FoundServicePayload {
    pub kind: ServiceTypePayload,
    pub metrics: Vec<ServiceStatPayload>,
}

impl From<&LinkState> for LinkStatePayload {
    fn from(status: &LinkState) -> Self {
        match status {
            LinkState::Untested => Self::Unknown,
            LinkState::Dialing => Self::Connecting,
            LinkState::Online => Self::Connected,
            LinkState::Down(message) => Self::Failed {
                message: message.clone(),
            },
        }
    }
}

impl From<&TopProcess> for TopProcessPayload {
    fn from(process: &TopProcess) -> Self {
        Self {
            name: process.name.clone(),
            cpu_percent: process.cpu_percent,
            mem_percent: process.mem_percent,
        }
    }
}

impl From<&HostSample> for HostSamplePayload {
    fn from(metrics: &HostSample) -> Self {
        Self {
            cpu_percent: metrics.cpu_percent,
            ram_percent: metrics.ram_percent,
            disk_percent: metrics.disk_percent,
            uptime: metrics.uptime.clone(),
            load_avg: metrics.load_avg.clone(),
            os_info: metrics.os_info.clone(),
            top_processes: metrics
                .top_processes
                .as_deref()
                .unwrap_or_default()
                .iter()
                .map(TopProcessPayload::from)
                .collect(),
            age_seconds: metrics.last_updated.elapsed().as_secs(),
        }
    }
}

impl From<&DetectedKind> for ServiceTypePayload {
    fn from(kind: &DetectedKind) -> Self {
        match kind {
            DetectedKind::Docker => Self::Docker,
            DetectedKind::Nginx => Self::Nginx,
            DetectedKind::PostgreSQL => Self::PostgreSQL,
            DetectedKind::Redis => Self::Redis,
            DetectedKind::NodeJS => Self::NodeJS,
        }
    }
}

impl From<&ServiceStat> for ServiceStatPayload {
    fn from(metric: &ServiceStat) -> Self {
        let Reading::Integer(value) = metric.value;
        Self {
            name: metric.name.clone(),
            value,
        }
    }
}

impl From<&FoundService> for FoundServicePayload {
    fn from(service: &FoundService) -> Self {
        Self {
            kind: (&service.kind).into(),
            metrics: service
                .metrics
                .iter()
                .map(ServiceStatPayload::from)
                .collect(),
        }
    }
}
