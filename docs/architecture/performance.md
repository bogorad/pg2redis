# Performance

The worker uses a single PostgreSQL background-worker thread with a current-thread Tokio runtime. SPI calls stay on that thread and each pipeline is executed in one PostgreSQL transaction.

## Main costs and optimizations

- The in-process `moka` cache serves repeated string `GET` commands without SPI. Writes update the cache at once. An error of the transaction clears the cache.
- Common statements are prepared once and kept with `SPI_keepplan`.
- Complete RESP frames already in a socket buffer run as one batch.
- Tables use `fillfactor = 80` to leave space for HOT updates.
- Expiry cleanup deletes at most 1,000 strings and 1,000 collection keys per pass. `pg_redis.eviction_max_batches` permits short catch-up bursts.
- Pub/Sub and blocking commands use worker-memory notifications. They do not use PostgreSQL `LISTEN` payloads.

## UNLOGGED and LOGGED tables

UNLOGGED tables avoid WAL and are the default for new installations. They keep rows after a normal restart. Crash recovery clears them. LOGGED tables keep rows through crash recovery and can be selected with:

```sql
SELECT pg_redis_set_unlogged(false);
```

The setting `pg_redis.unlogged = off` also makes worker-created tables logged. Existing tables keep their mode until `pg_redis_set_unlogged` changes it explicitly.

## Measure a local server

`just bench` starts a temporary PostgreSQL and a Valkey on free ports and runs `valkey-benchmark` against both.

Inspect these counters with `valkey-cli INFO`:

- `l1_cache_hits` and `l1_cache_misses`
- `l1_cache_weighted_bytes` and `l1_cache_budget_bytes`
- `ttl_sweeps` and `ttl_sweep_errors`
- `ttl_expired_strings` and `ttl_expired_collections`
