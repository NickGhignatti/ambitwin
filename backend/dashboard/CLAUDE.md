# dashboard

Rust / Axum / MongoDB. Two jobs: serve the per-building column and card preferences the dashboard
UI renders, and filter the telemetry stream down to what a building actually subscribed to.
Route `/dashboard*`, gated at the edge.
Docs: `documentation/docs/architecture/dashboard-architecture.qd`,
`documentation/docs/design/tunneling.qd`.

## Layout

**Flat on purpose** — `api/`, `infra/`, `models.rs`, `state.rs`, `tunnel.rs`. No hexagon, no
fitness test. Don't restructure it into one; it has no domain logic worth the layers.

## Invariants

**The tunnel republishes the bytes it received.** `tunnel.rs` parses the raw envelope only
far enough to learn the building (and to drop non-ticks), then publishes to that building's
channel — it never re-serialises the readings. A tick for a building with no preferences is
dropped, and a tick never leaks into another building's channel.

**The metric catalog is one shared definition, not a local struct.** `MetricContract` comes
from `telemetry_schema`; telemetry's `/contracts` builds from the same crate. This is exactly
how `key`/`metricKey` and `kind`/`type` once diverged and emptied the catalog at runtime —
keep it a compile error.

**Metric sources are discovered from the environment**: `infra/discovery.rs` collects every
env var whose key ends in `_METRICS_URL`. Adding a source is a compose/k8s change, not a code
change. Duplicates across services are collapsed by `push_unique_metric`.

**Preferences are DashMap-first, Mongo-second.** `AppState.building_columns` is seeded
once at startup by `load_all`; a write updates the DashMap and returns 200, then upserts to
Mongo in a spawned task whose failure is only logged (`api/data.rs`). So the response does
not mean it was persisted, and a restart replays whatever Mongo actually holds. Deliberate,
and the reason the unit tests need no Mongo — but it is where a lost preference would come
from.

**Columns and cards share one document, saved apart.** Each save is a `$set` of its own field
(`infra/db.rs`), never a replace: a replace would wipe the other list. Cards live in their own
`DashMap` (`building_cards`), absent = nobody chose, so the client shows its default; the tunnel
reads only `building_columns`. `PUT .../cards` refuses a bad list (`api/cards.rs`) before
storing anything.

**Reading a building's columns or cards needs Cedar `Read`, saving needs `Edit`** (`infra/authz.rs`).
Only digital-twin knows a building's domains, so `require_read` / `require_edit` ask
`GET /domain/{id}` with the caller's raw claims on every call: `403` when denied or unknown, `503`
when twin cannot answer — never allow on doubt. No cached copy: it would go stale when a building
changes domain. The Cedar glue is the shared `libs/auth-policy-rust` crate, which replays the golden
cases; `infra/authz.rs` only adds the any-of-the-building's-domains rule.

**Initialising a building is idempotent and needs `Edit`**: a second init keeps the existing
columns; a new building gets exactly `room_name` and `room_max_occupancy`. Gated like a save,
because an entry turns on the tunnel for that building; twin calls it with the creator's claims.

**Catalog collection is failure-tolerant and time-bounded**: one `reqwest::Client` with a
2s per-request timeout, and any unreachable, slow or unparseable source yields an empty Vec
rather than failing the request. A hung service cannot stall the dashboard.

## Tests

```bash
just test dashboard               # unit only, in-module #[cfg(test)], no infra
just test dashboard-integration   # tests/*.rs against throwaway Mongo + Redis
```

`test` is pinned to `cargo test --lib` in `moon.yml` like every sibling — the inherited
`cargo test` would also run `tests/`, which needs infra, and `just test all` must go green
with nothing running. Unit tests build an `AppState` against a `Collection` handle without
connecting (the driver connects lazily, the write path is fire-and-forget).

`tests/db.rs` covers the Mongo adapter, `tests/tunnel.rs` the fan-out against a real Redis.
CI runs them via `scripts/rust-integration-tests.sh`, with Mongo and Redis started from
`needs_mongo`/`needs_redis` in `.github/services.json`.
