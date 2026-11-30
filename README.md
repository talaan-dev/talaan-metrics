# talaan-metrics

Prometheus / OpenMetrics exposition for Talaan.

Part of [Talaan](https://github.com/talaan-dev/talaan), a lightweight LDAPv3 + SCIM directory server with a full
change history. Prometheus / OpenMetrics metrics for Talaan: LDAP operations and latency, connections, entries, log position, webhook deliveries.

Prometheus metrics at `/metrics` (operations, lockouts, replication lag, log head).

Docs: https://talaan-dev.github.io/docs/

```toml
[dependencies]
talaan-metrics = "0.4.2"
```

License: Apache-2.0
