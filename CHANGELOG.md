# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/); versions follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.4.6] - 2026-12-14

### Added
- Raft timing histograms, fed through `Metrics::raft_apply`, `raft_lock_wait`, `raft_lock_hold` and
  `raft_snapshot_build`: `talaan_raft_apply_seconds{kind}`, `talaan_raft_lock_wait_seconds{op}`,
  `talaan_raft_lock_hold_seconds{section}`, `talaan_raft_snapshot_build_seconds` and
  `talaan_raft_snapshot_body_bytes`. Seconds use 1 ms to 60 s buckets; body sizes use 4 KiB to 1 GiB in powers of 4.
  Every label value is created at 0 on start.

## [0.4.5] - 2026-12-04

### Fixed
- **Counters exist from the start, at 0**, for every label set the server is known to use: `talaan_logins_total`
  (each protocol, result and transport), `talaan_throttled_total`, `talaan_webhook_deliveries_total`,
  `talaan_forwarded_writes_total`, `talaan_password_upgrades_total`, `talaan_password_checks_skipped_total`,
  `talaan_directory_events_total`, and `talaan_ldap_operations_total` (each operation's result when it works) with its
  duration histogram. Up to 0.4.4 a series appeared only with its first event, so an alert built on `rate()` or
  `increase()` (failed logins, lockouts, skipped password checks, webhook failures, forwarded writes) didn't see
  that first event after a restart, and dashboard panels stayed empty until then. LDAP error results are
  open-ended, so each still appears on its first occurrence.

## [0.4.4] - 2026-12-04

### Added
- `talaan_password_checks_skipped_total{reason}`: logins whose stored hash was never checked (talaan-core 0.4.14
  `Observer::password_check_skipped`). `reason`: `over_budget`, a hash too costly to check (more memory than the
  password checks are budgeted for, or over the caps: 1 GiB, t=10, p=16); such logins fail like a wrong password,
  and the server log names the account. Any increase means a user can't log in: the Helm chart's
  `TalaanPasswordChecksSkipped` alert fires on it.

### Changed
- talaan-core 0.4.14.
- crates.io metadata: homepage and categories; the README's install line says `0.4`, so it can't go stale.

## [0.4.3] - 2026-12-04

### Added
- `talaan_logins_total{protocol, result, transport}`: every login with a password, counted once (talaan-core 0.4.12
  `Observer::login_via`), so failed logins over HTTP are visible too, not only LDAP binds. `protocol`: `ldap`,
  `http`, `password_change` or `http_token` (wrong API tokens only); `result`: `success`, `invalid_credentials`,
  `locked`, `busy` or `error` (found by Patrick); `transport`: `plain`, `starttls`, `ldaps` or `tls` (a fixed set).
  `sum(increase(talaan_logins_total{protocol="ldap",transport="plain",result="success"}[1h]))` shows the clients
  still binding in clear text, the evidence before you set `require_tls_for_bind`.
- `talaan_password_upgrades_total{outcome}`: a stored hash re-made at the user's next login (a legacy scheme, or an
  Argon2 cost other than the configured one) (talaan-core 0.4.10 `Observer::password_upgrade`). `outcome`:
  `upgraded`, `busy` (the password-check queue was full; tried again next time), `changed_meanwhile` or `failed`.

### Changed
- talaan-core 0.4.12.

## [0.4.2] - 2026-12-01

### Added
- The password-check gate (talaan-core 0.4.4), read at each scrape: `talaan_password_checks_in_flight`,
  `talaan_password_checks_max`, `talaan_password_check_waits_total`, `talaan_password_check_timeouts_total` and
  `talaan_password_check_rejected_total`. Refusals also count in `talaan_throttled_total{reason="hash_busy"}`.

### Changed
- talaan-core 0.4.4 from crates.io (was a git tag), like the server.

## [0.4.1] - 2026-11-30

### Added
- `talaan_forwarded_writes_total{outcome}`: writes a cluster follower forwarded to the leader. Outcomes: `ok`;
  `stale` (committed, but the follower had not caught up within 2 s, so a read there right after may not show it);
  `refused` (the leader said no); `unavailable` (no leader, or no answer). Needs talaan-core 0.4.3.
- A first unit test.

## [0.4.0] - 2026-11-30

### Changed
- Follow talaan-core 0.4.0 (subschema, computed operational attributes, nested groups, migrated password hashes).

## [0.3.0] - 2026-11-30

### Changed
- Follow talaan-core 0.3.0; rust-version 1.90.

## [0.2.0] - 2026-11-29

### Changes
- `talaan_throttled_total{protocol,reason}` and `talaan_replication_*` metrics.

## [0.1.1] - 2026-11-29

### Changed
- Follow talaan-core 0.1.1.

## [0.1.0] - 2026-11-29

### Added
- First release, split out of the Talaan workspace.
