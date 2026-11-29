//! Prometheus / OpenMetrics exposition.

use prometheus_client::encoding::EncodeLabelSet;
use prometheus_client::metrics::{
    counter::Counter, family::Family, gauge::Gauge, histogram::Histogram,
};
use prometheus_client::registry::Registry;
use talaan_core::{DirectoryEvent, EventKind, EventSink, Observer};

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub struct OpLabels {
    pub op: String,
    pub result: String,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub struct OpOnly {
    pub op: String,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub struct Outcome {
    pub outcome: String,
}

type Hist = Family<OpOnly, Histogram, fn() -> Histogram>;

pub struct Metrics {
    registry: Registry,
    pub ldap_ops: Family<OpLabels, Counter>,
    pub ldap_seconds: Hist,
    pub ldap_connections: Gauge,
    pub entries: Gauge,
    pub log_head: Gauge,
    pub events: Family<OpOnly, Counter>,
    pub webhooks: Family<Outcome, Counter>,
}

fn buckets() -> Histogram {
    Histogram::new(prometheus_client::metrics::histogram::exponential_buckets(
        0.0005, 2.0, 14,
    ))
}

impl Metrics {
    pub fn new() -> Self {
        let mut registry = Registry::with_prefix("talaan");
        let m = Self {
            ldap_ops: Family::default(),
            ldap_seconds: Family::new_with_constructor(buckets as fn() -> Histogram),
            ldap_connections: Gauge::default(),
            entries: Gauge::default(),
            log_head: Gauge::default(),
            events: Family::default(),
            webhooks: Family::default(),
            registry: Registry::default(),
        };
        registry.register(
            "ldap_operations",
            "LDAP operations by type and result code",
            m.ldap_ops.clone(),
        );
        registry.register(
            "ldap_operation_duration_seconds",
            "LDAP operation latency",
            m.ldap_seconds.clone(),
        );
        registry.register(
            "ldap_connections",
            "Open LDAP connections",
            m.ldap_connections.clone(),
        );
        registry.register(
            "directory_entries",
            "Entries in the directory",
            m.entries.clone(),
        );
        registry.register(
            "log_head_sequence",
            "Sequence number of the latest event",
            m.log_head.clone(),
        );
        registry.register(
            "directory_events",
            "Committed changes by kind",
            m.events.clone(),
        );
        registry.register(
            "webhook_deliveries",
            "Webhook deliveries by outcome",
            m.webhooks.clone(),
        );
        Self { registry, ..m }
    }

    pub fn encode(&self) -> String {
        let mut out = String::new();
        prometheus_client::encoding::text::encode(&mut out, &self.registry)
            .expect("writing to a String");
        out
    }
}

impl Default for Metrics {
    fn default() -> Self {
        Self::new()
    }
}

impl EventSink for Metrics {
    fn publish(&self, ev: &DirectoryEvent) {
        self.log_head.set(ev.seq as i64);
        self.events
            .get_or_create(&OpOnly {
                op: ev.kind.as_str().into(),
            })
            .inc();
        match ev.kind {
            EventKind::Added => {
                self.entries.inc();
            }
            EventKind::Deleted => {
                self.entries.dec();
            }
            EventKind::Modified => {}
        }
    }
}

impl Observer for Metrics {
    fn ldap_operation(&self, op: &str, result: &str, seconds: f64) {
        self.ldap_ops
            .get_or_create(&OpLabels {
                op: op.into(),
                result: result.into(),
            })
            .inc();
        self.ldap_seconds
            .get_or_create(&OpOnly { op: op.into() })
            .observe(seconds);
    }

    fn ldap_connection(&self, delta: i64) {
        self.ldap_connections.inc_by(delta);
    }

    fn webhook(&self, outcome: &str) {
        self.webhooks
            .get_or_create(&Outcome {
                outcome: outcome.into(),
            })
            .inc();
    }
}
