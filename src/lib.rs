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
pub struct Throttle {
    pub protocol: String,
    pub reason: String,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub struct Login {
    pub protocol: String,
    pub result: String,
    /// plain, starttls, ldaps or tls (talaan-core's `Transport`: a fixed set).
    pub transport: String,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub struct Reason {
    pub reason: String,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub struct Outcome {
    pub outcome: String,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub struct Kind {
    pub kind: String,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub struct Section {
    pub section: String,
}

type Hist<L = OpOnly> = Family<L, Histogram, fn() -> Histogram>;

/// Bucket edges (seconds) for the Raft timing histograms: 1 ms to 60 s. Copied from talaan-raft's
/// `LATENCY_BUCKETS_SECONDS`, which this crate does not depend on; keep the two equal.
const RAFT_LATENCY_BUCKETS_SECONDS: [f64; 14] = [
    0.001, 0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0, 60.0,
];

pub struct Metrics {
    registry: Registry,
    pub ldap_ops: Family<OpLabels, Counter>,
    pub ldap_seconds: Hist,
    pub ldap_connections: Gauge,
    pub entries: Gauge,
    pub log_head: Gauge,
    pub events: Family<OpOnly, Counter>,
    pub webhooks: Family<Outcome, Counter>,
    /// Writes a cluster follower forwarded to the leader, by outcome.
    pub forwarded_writes: Family<Outcome, Counter>,
    /// Hashes made with a weaker Argon2 cost, re-made at login, by outcome.
    pub password_upgrades: Family<Outcome, Counter>,
    /// Logins whose stored hash was never checked, by reason (over_budget).
    pub password_checks_skipped: Family<Reason, Counter>,
    pub throttled: Family<Throttle, Counter>,
    /// Logins, by protocol (ldap, http, password_change, http_token: wrong API tokens), result and transport.
    pub logins: Family<Login, Counter>,
    pub replication_applied: Gauge,
    pub replication_lag: Gauge,
    pub replication_last_success: Gauge,
    pub replication_errors: Counter,
    /// Password checks (Argon2id) running now, and the most that may run at once.
    pub password_checks_in_flight: Gauge,
    pub password_checks_max: Gauge,
    /// Checks that waited for a slot, gave up waiting ("busy"), or found the queue full.
    pub password_check_waits: Counter,
    pub password_check_timeouts: Counter,
    pub password_check_rejected: Counter,
    /// Raft apply critical section (wait included), by kind (events, compact).
    pub raft_apply_seconds: Hist<Kind>,
    /// Raft state machine lock wait, by op (apply, compact, build_final, install).
    pub raft_lock_wait_seconds: Hist,
    /// Raft state machine lock held, by section (compact, build_final, install_step).
    pub raft_lock_hold_seconds: Hist<Section>,
    /// A whole snapshot build, lock waits included.
    pub raft_snapshot_build_seconds: Histogram,
    /// Size of each snapshot body built.
    pub raft_snapshot_body_bytes: Histogram,
    /// One scrape at a time copies the gate's totals in (two at once would both add the gap).
    gate_read: std::sync::Mutex<()>,
}

fn buckets() -> Histogram {
    Histogram::new(prometheus_client::metrics::histogram::exponential_buckets(
        0.0005, 2.0, 14,
    ))
}

fn raft_seconds() -> Histogram {
    Histogram::new(RAFT_LATENCY_BUCKETS_SECONDS)
}

/// Snapshot bodies: 4 KiB up to 1 GiB, each edge 4 times the one before.
fn raft_bytes() -> Histogram {
    Histogram::new(prometheus_client::metrics::histogram::exponential_buckets(
        4096.0, 4.0, 10,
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
            forwarded_writes: Family::default(),
            password_upgrades: Family::default(),
            password_checks_skipped: Family::default(),
            throttled: Family::default(),
            logins: Family::default(),
            replication_applied: Gauge::default(),
            replication_lag: Gauge::default(),
            replication_last_success: Gauge::default(),
            replication_errors: Counter::default(),
            password_checks_in_flight: Gauge::default(),
            password_checks_max: Gauge::default(),
            password_check_waits: Counter::default(),
            password_check_timeouts: Counter::default(),
            password_check_rejected: Counter::default(),
            raft_apply_seconds: Family::new_with_constructor(raft_seconds as fn() -> Histogram),
            raft_lock_wait_seconds: Family::new_with_constructor(raft_seconds as fn() -> Histogram),
            raft_lock_hold_seconds: Family::new_with_constructor(raft_seconds as fn() -> Histogram),
            raft_snapshot_build_seconds: raft_seconds(),
            raft_snapshot_body_bytes: raft_bytes(),
            gate_read: std::sync::Mutex::new(()),
            registry: Registry::default(),
        };
        registry.register(
            "logins",
            "Logins, by protocol (ldap, http, password_change, http_token: wrong API tokens only), result (success, invalid_credentials, locked, busy, error) and transport (plain, starttls, ldaps, tls)",
            m.logins.clone(),
        );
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
        registry.register(
            "forwarded_writes",
            "Writes a cluster follower forwarded to the leader, by outcome (ok, stale, refused, unavailable)",
            m.forwarded_writes.clone(),
        );
        registry.register(
            "password_checks_skipped",
            "Logins whose stored hash was never checked, by reason (over_budget: too costly to check, i.e. more memory than the password checks are budgeted for, or over the caps); they fail like a wrong password",
            m.password_checks_skipped.clone(),
        );
        registry.register(
            "password_upgrades",
            "Weaker password hashes re-made at login, by outcome (upgraded, busy, changed_meanwhile, failed)",
            m.password_upgrades.clone(),
        );
        registry.register(
            "throttled",
            "Requests refused to protect the server, by protocol and reason",
            m.throttled.clone(),
        );
        registry.register(
            "password_checks_in_flight",
            "Password checks (Argon2id, 19 MiB each) running now",
            m.password_checks_in_flight.clone(),
        );
        registry.register(
            "password_checks_max",
            "Password checks that may run at once (limits.max_concurrent_hashes)",
            m.password_checks_max.clone(),
        );
        registry.register(
            "password_check_waits",
            "Password checks that waited for a free slot",
            m.password_check_waits.clone(),
        );
        registry.register(
            "password_check_timeouts",
            "Password checks refused as busy after waiting (LDAP 51, HTTP 429)",
            m.password_check_timeouts.clone(),
        );
        registry.register(
            "password_check_rejected",
            "Password checks refused as busy at once, with the queue full",
            m.password_check_rejected.clone(),
        );
        registry.register(
            "replication_applied_sequence",
            "Last primary log position applied by this replica",
            m.replication_applied.clone(),
        );
        registry.register(
            "replication_lag_events",
            "Events this replica is behind the primary",
            m.replication_lag.clone(),
        );
        registry.register(
            "replication_last_success_timestamp_seconds",
            "Unix time of the last successful poll of the primary",
            m.replication_last_success.clone(),
        );
        registry.register(
            "replication_errors",
            "Failed polls of the primary",
            m.replication_errors.clone(),
        );
        registry.register(
            "raft_apply_seconds",
            "Raft apply critical section, wait for the apply lock included, by kind (events, compact)",
            m.raft_apply_seconds.clone(),
        );
        registry.register(
            "raft_lock_wait_seconds",
            "Wait for the Raft state machine lock, by op (apply, compact, build_final, install)",
            m.raft_lock_wait_seconds.clone(),
        );
        registry.register(
            "raft_lock_hold_seconds",
            "Time the Raft state machine lock was held, by section (compact, build_final, install_step)",
            m.raft_lock_hold_seconds.clone(),
        );
        registry.register(
            "raft_snapshot_build_seconds",
            "Raft snapshot build, lock waits included",
            m.raft_snapshot_build_seconds.clone(),
        );
        registry.register(
            "raft_snapshot_body_bytes",
            "Size of each Raft snapshot body built",
            m.raft_snapshot_body_bytes.clone(),
        );
        let m = Self { registry, ..m };
        m.preinit();
        m
    }

    pub fn encode(&self) -> String {
        self.read_gate();
        let mut out = String::new();
        prometheus_client::encoding::text::encode(&mut out, &self.registry)
            .expect("writing to a String");
        out
    }
}

/// The label values each counter family is known to take (talaan-core, talaan-ldap and
/// talaan-webhook pass them as strings). Created at 0 on start, so a series exists before its
/// first event: `rate()` and `increase()` then see that event instead of the series appearing
/// with it. A value added upstream and missed here only appears on its first event, as before.
const LOGIN_RESULTS: [&str; 5] = ["success", "invalid_credentials", "locked", "busy", "error"];
/// Each login protocol with the transports and results it is counted with: only the LDAP
/// listener tells plain, StartTLS and LDAPS apart; every other path reports `Transport::of`
/// (plain or tls). A wrong API token is the only `http_token` login counted.
const LOGINS: [(&str, &[&str], &[&str]); 4] = [
    ("ldap", &["plain", "starttls", "ldaps"], &LOGIN_RESULTS),
    ("http", &["plain", "tls"], &LOGIN_RESULTS),
    ("password_change", &["plain", "tls"], &LOGIN_RESULTS),
    ("http_token", &["plain", "tls"], &["invalid_credentials"]),
];
const THROTTLES: [(&str, &str); 5] = [
    ("any", "rate"),
    ("bind", "ip_locked"),
    ("bind", "account_locked"),
    ("bind", "hash_busy"),
    ("ldap", "connections"),
];
const WEBHOOK_OUTCOMES: [&str; 3] = ["delivered", "failed", "dropped"];
const FORWARDED_OUTCOMES: [&str; 4] = ["ok", "stale", "refused", "unavailable"];
const UPGRADE_OUTCOMES: [&str; 4] = ["upgraded", "busy", "changed_meanwhile", "failed"];
const SKIP_REASONS: [&str; 1] = ["over_budget"];
const EVENT_KINDS: [&str; 4] = ["added", "modified", "deleted", "renamed"];
/// LDAP operations and the result each has when it works. Error results are open-ended (any
/// LDAP result code), so they still appear on their first occurrence.
const RAFT_APPLY_KINDS: [&str; 2] = ["events", "compact"];
const RAFT_LOCK_OPS: [&str; 4] = ["apply", "compact", "build_final", "install"];
const RAFT_LOCK_SECTIONS: [&str; 3] = ["compact", "build_final", "install_step"];
const LDAP_OPS: [(&str, &[&str]); 10] = [
    ("bind", &["Success"]),
    ("search", &["Success"]),
    ("add", &["Success"]),
    ("modify", &["Success"]),
    ("delete", &["Success"]),
    ("modrdn", &["Success"]),
    ("compare", &["CompareTrue", "CompareFalse"]),
    ("extended", &["Success"]),
    ("unbind", &["none"]),
    ("abandon", &["none"]),
];

impl Metrics {
    /// Every known label set at 0 (see [`LOGINS`] and the lists around it).
    fn preinit(&self) {
        for (protocol, transports, results) in LOGINS {
            for transport in transports {
                for result in results {
                    let _ = self.logins.get_or_create(&Login {
                        protocol: protocol.into(),
                        result: (*result).into(),
                        transport: (*transport).into(),
                    });
                }
            }
        }
        for (protocol, reason) in THROTTLES {
            let _ = self.throttled.get_or_create(&Throttle {
                protocol: protocol.into(),
                reason: reason.into(),
            });
        }
        for (family, values) in [
            (&self.webhooks, &WEBHOOK_OUTCOMES[..]),
            (&self.forwarded_writes, &FORWARDED_OUTCOMES[..]),
            (&self.password_upgrades, &UPGRADE_OUTCOMES[..]),
        ] {
            for outcome in values {
                let _ = family.get_or_create(&Outcome {
                    outcome: (*outcome).into(),
                });
            }
        }
        for reason in SKIP_REASONS {
            let _ = self.password_checks_skipped.get_or_create(&Reason {
                reason: reason.into(),
            });
        }
        for op in EVENT_KINDS {
            let _ = self.events.get_or_create(&OpOnly { op: op.into() });
        }
        for kind in RAFT_APPLY_KINDS {
            let _ = self
                .raft_apply_seconds
                .get_or_create(&Kind { kind: kind.into() });
        }
        for op in RAFT_LOCK_OPS {
            let _ = self
                .raft_lock_wait_seconds
                .get_or_create(&OpOnly { op: op.into() });
        }
        for section in RAFT_LOCK_SECTIONS {
            let _ = self.raft_lock_hold_seconds.get_or_create(&Section {
                section: section.into(),
            });
        }
        for (op, results) in LDAP_OPS {
            let _ = self.ldap_seconds.get_or_create(&OpOnly { op: op.into() });
            for result in results {
                let _ = self.ldap_ops.get_or_create(&OpLabels {
                    op: op.into(),
                    result: (*result).into(),
                });
            }
        }
    }
}

impl Metrics {
    /// The password-check gate keeps its own counters (talaan-core); copy them in at each scrape.
    fn read_gate(&self) {
        let _one = self.gate_read.lock().unwrap_or_else(|e| e.into_inner());
        let g = talaan_core::domain::password::gate_stats();
        let gauge = |v: usize| i64::try_from(v).unwrap_or(i64::MAX);
        self.password_checks_in_flight.set(gauge(g.in_flight));
        self.password_checks_max.set(gauge(g.max));
        // Only this method moves these counters (one call at a time), so they follow the gate's
        // totals exactly.
        for (c, total) in [
            (&self.password_check_waits, g.waited),
            (&self.password_check_timeouts, g.timed_out),
            (&self.password_check_rejected, g.rejected),
        ] {
            c.inc_by(total.saturating_sub(c.get()));
        }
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
            EventKind::Modified | EventKind::Renamed => {}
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

    fn throttled(&self, protocol: &str, reason: &str) {
        self.throttled
            .get_or_create(&Throttle {
                protocol: protocol.into(),
                reason: reason.into(),
            })
            .inc();
    }

    fn replication(&self, applied_seq: u64, lag: Option<u64>, ok: bool) {
        self.replication_applied.set(applied_seq as i64);
        if let Some(l) = lag {
            self.replication_lag.set(l as i64);
        }
        if ok {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            self.replication_last_success.set(now as i64);
        } else {
            self.replication_errors.inc();
        }
    }

    fn login_via(&self, protocol: &str, transport: &str, result: &str) {
        self.logins
            .get_or_create(&Login {
                protocol: protocol.into(),
                result: result.into(),
                transport: transport.into(),
            })
            .inc();
    }

    fn forwarded_write(&self, outcome: &str) {
        self.forwarded_writes
            .get_or_create(&Outcome {
                outcome: outcome.into(),
            })
            .inc();
    }

    fn password_check_skipped(&self, reason: &str) {
        self.password_checks_skipped
            .get_or_create(&Reason {
                reason: reason.into(),
            })
            .inc();
    }

    fn password_upgrade(&self, outcome: &str) {
        self.password_upgrades
            .get_or_create(&Outcome {
                outcome: outcome.into(),
            })
            .inc();
    }

    fn webhook(&self, outcome: &str) {
        self.webhooks
            .get_or_create(&Outcome {
                outcome: outcome.into(),
            })
            .inc();
    }
}

/// Raft timings, fed by talaan-raft's observer. Labels are the fixed values the preinit lists name.
impl Metrics {
    /// One apply's critical section. `kind`: `events` or `compact`.
    pub fn raft_apply(&self, kind: &str, seconds: f64) {
        self.raft_apply_seconds
            .get_or_create(&Kind { kind: kind.into() })
            .observe(seconds);
    }

    /// Wait for the state machine lock. `op`: `apply`, `compact`, `build_final` or `install`.
    pub fn raft_lock_wait(&self, op: &str, seconds: f64) {
        self.raft_lock_wait_seconds
            .get_or_create(&OpOnly { op: op.into() })
            .observe(seconds);
    }

    /// Time the state machine lock was held. `section`: `compact`, `build_final` or `install_step`.
    pub fn raft_lock_hold(&self, section: &str, seconds: f64) {
        self.raft_lock_hold_seconds
            .get_or_create(&Section {
                section: section.into(),
            })
            .observe(seconds);
    }

    /// A whole snapshot build, and the size of the body it made.
    pub fn raft_snapshot_build(&self, seconds: f64, body_bytes: usize) {
        self.raft_snapshot_build_seconds.observe(seconds);
        self.raft_snapshot_body_bytes.observe(body_bytes as f64);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raft_histograms_exist_at_zero_with_every_label_value() {
        let text = Metrics::default().encode();
        for line in [
            r#"talaan_raft_apply_seconds_count{kind="events"} 0"#,
            r#"talaan_raft_apply_seconds_count{kind="compact"} 0"#,
            r#"talaan_raft_lock_wait_seconds_count{op="apply"} 0"#,
            r#"talaan_raft_lock_wait_seconds_count{op="compact"} 0"#,
            r#"talaan_raft_lock_wait_seconds_count{op="build_final"} 0"#,
            r#"talaan_raft_lock_wait_seconds_count{op="install"} 0"#,
            r#"talaan_raft_lock_hold_seconds_count{section="compact"} 0"#,
            r#"talaan_raft_lock_hold_seconds_count{section="build_final"} 0"#,
            r#"talaan_raft_lock_hold_seconds_count{section="install_step"} 0"#,
            "talaan_raft_snapshot_build_seconds_count 0",
            "talaan_raft_snapshot_body_bytes_count 0",
        ] {
            assert!(
                text.contains(&format!("{line}\n")),
                "{line} missing in:\n{text}"
            );
        }
        for family in [
            "talaan_raft_apply_seconds",
            "talaan_raft_lock_wait_seconds",
            "talaan_raft_lock_hold_seconds",
            "talaan_raft_snapshot_build_seconds",
            "talaan_raft_snapshot_body_bytes",
        ] {
            assert!(
                text.contains(&format!("# TYPE {family} histogram")),
                "{family} missing"
            );
        }
        // The seconds edges used by the gate thresholds (1, 5 and 10 s), and the byte edges.
        for edge in [
            r#"le="1.0""#,
            r#"le="5.0""#,
            r#"le="10.0""#,
            r#"le="4096.0""#,
            r#"le="1073741824.0""#,
        ] {
            assert!(text.contains(edge), "{edge} missing in:\n{text}");
        }
    }

    #[test]
    fn raft_observations_are_counted_in_their_buckets() {
        let m = Metrics::default();
        m.raft_apply("compact", 2.0);
        m.raft_lock_wait("install", 0.3);
        m.raft_lock_hold("install_step", 0.3);
        m.raft_snapshot_build(7.0, 5000);
        let text = m.encode();
        for line in [
            r#"talaan_raft_apply_seconds_bucket{le="1.0",kind="compact"} 0"#,
            r#"talaan_raft_apply_seconds_bucket{le="2.5",kind="compact"} 1"#,
            r#"talaan_raft_apply_seconds_count{kind="compact"} 1"#,
            r#"talaan_raft_lock_wait_seconds_bucket{le="0.5",op="install"} 1"#,
            r#"talaan_raft_lock_hold_seconds_count{section="install_step"} 1"#,
            r#"talaan_raft_snapshot_build_seconds_bucket{le="5.0"} 0"#,
            r#"talaan_raft_snapshot_build_seconds_bucket{le="10.0"} 1"#,
            r#"talaan_raft_snapshot_body_bytes_bucket{le="4096.0"} 0"#,
            r#"talaan_raft_snapshot_body_bytes_bucket{le="16384.0"} 1"#,
            "talaan_raft_snapshot_body_bytes_count 1",
        ] {
            assert!(
                text.contains(&format!("{line}\n")),
                "{line} missing in:\n{text}"
            );
        }
        // Other label values stay at zero.
        assert!(text.contains(r#"talaan_raft_apply_seconds_count{kind="events"} 0"#));
    }

    #[test]
    fn logins_are_exported_by_protocol_result_and_transport() {
        let m = Metrics::default();
        m.login_via("http", "tls", "invalid_credentials");
        m.login_via("http", "tls", "invalid_credentials");
        m.login_via("ldap", "plain", "success");
        m.login_via("ldap", "ldaps", "success");
        let text = m.encode();
        for line in [
            r#"talaan_logins_total{protocol="http",result="invalid_credentials",transport="tls"} 2"#,
            r#"talaan_logins_total{protocol="ldap",result="success",transport="plain"} 1"#,
            r#"talaan_logins_total{protocol="ldap",result="success",transport="ldaps"} 1"#,
        ] {
            assert!(text.contains(line), "{line} missing in:\n{text}");
        }
    }

    #[test]
    fn the_password_check_gate_is_exported() {
        let m = Metrics::default();
        let text = m.encode();
        for name in [
            "talaan_password_checks_in_flight 0",
            "talaan_password_checks_max ",
            "talaan_password_check_waits_total",
            "talaan_password_check_timeouts_total",
            "talaan_password_check_rejected_total",
        ] {
            assert!(text.contains(name), "{name} missing in:\n{text}");
        }
        assert!(
            !text.contains("talaan_password_checks_max 0\n"),
            "the gate's size is known"
        );
        // Encoding twice doesn't double-count.
        let again = m.encode();
        let line = |t: &str| {
            t.lines()
                .find(|l| l.starts_with("talaan_password_check_waits_total"))
                .unwrap()
                .to_string()
        };
        assert_eq!(line(&text), line(&again));
    }

    #[test]
    fn skipped_password_checks_are_counted_by_reason() {
        let m = Metrics::default();
        m.password_check_skipped("over_budget");
        m.password_check_skipped("over_budget");
        let text = m.encode();
        let line = r#"talaan_password_checks_skipped_total{reason="over_budget"} 2"#;
        assert!(text.contains(line), "{line} missing in:\n{text}");
    }

    #[test]
    fn password_upgrades_are_counted_by_outcome() {
        let m = Metrics::default();
        m.password_upgrade("upgraded");
        m.password_upgrade("upgraded");
        m.password_upgrade("busy");
        let text = m.encode();
        for line in [
            r#"talaan_password_upgrades_total{outcome="upgraded"} 2"#,
            r#"talaan_password_upgrades_total{outcome="busy"} 1"#,
        ] {
            assert!(text.contains(line), "{line} missing in:\n{text}");
        }
    }

    #[test]
    fn a_fresh_registry_exports_every_known_series_at_zero() {
        let text = Metrics::default().encode();
        // Each series an alert in deploy/monitoring queries, before any event (talaan 0.6.2).
        for line in [
            r#"talaan_logins_total{protocol="ldap",result="success",transport="plain"} 0"#,
            r#"talaan_logins_total{protocol="ldap",result="invalid_credentials",transport="plain"} 0"#,
            r#"talaan_logins_total{protocol="http",result="invalid_credentials",transport="tls"} 0"#,
            r#"talaan_logins_total{protocol="http_token",result="invalid_credentials",transport="plain"} 0"#,
            r#"talaan_throttled_total{protocol="bind",reason="account_locked"} 0"#,
            r#"talaan_throttled_total{protocol="bind",reason="ip_locked"} 0"#,
            r#"talaan_throttled_total{protocol="bind",reason="hash_busy"} 0"#,
            r#"talaan_password_checks_skipped_total{reason="over_budget"} 0"#,
            r#"talaan_webhook_deliveries_total{outcome="failed"} 0"#,
            r#"talaan_webhook_deliveries_total{outcome="dropped"} 0"#,
            r#"talaan_forwarded_writes_total{outcome="unavailable"} 0"#,
            r#"talaan_ldap_operations_total{op="bind",result="Success"} 0"#,
            r#"talaan_ldap_operation_duration_seconds_count{op="search"} 0"#,
            r#"talaan_directory_events_total{op="added"} 0"#,
        ] {
            assert!(
                text.contains(&format!("{line}\n")),
                "{line} missing in:\n{text}"
            );
        }
        // Only label sets the server can report: no valid-token logins, no LDAP over "tls",
        // no StartTLS or LDAPS outside the LDAP listener.
        for absent in [
            r#"protocol="http_token",result="success""#,
            r#"protocol="ldap",result="success",transport="tls""#,
            r#"protocol="http",result="success",transport="ldaps""#,
        ] {
            assert!(!text.contains(absent), "{absent} made up in:\n{text}");
        }
        // ldap 5 × 3, http 5 × 2, password_change 5 × 2, http_token 1 × 2.
        assert_eq!(text.matches("talaan_logins_total{").count(), 37);
    }

    #[test]
    fn a_preinitialised_series_counts_each_event_once() {
        let m = Metrics::default();
        m.login_via("ldap", "plain", "success");
        m.throttled("bind", "account_locked");
        let text = m.encode();
        for line in [
            r#"talaan_logins_total{protocol="ldap",result="success",transport="plain"} 1"#,
            r#"talaan_throttled_total{protocol="bind",reason="account_locked"} 1"#,
        ] {
            assert!(
                text.contains(&format!("{line}\n")),
                "{line} missing in:\n{text}"
            );
        }
    }

    #[test]
    fn forwarded_writes_are_counted_by_outcome() {
        let m = Metrics::default();
        m.forwarded_write("ok");
        m.forwarded_write("ok");
        m.forwarded_write("stale");
        let text = m.encode();
        assert!(
            text.contains(r#"talaan_forwarded_writes_total{outcome="ok"} 2"#),
            "{text}"
        );
        assert!(
            text.contains(r#"talaan_forwarded_writes_total{outcome="stale"} 1"#),
            "{text}"
        );
    }
}
