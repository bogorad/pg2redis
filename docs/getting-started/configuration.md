# Configuration and SQL API

`pg_redis_core` uses PostgreSQL GUC parameters. Set them in `postgresql.conf`, with `ALTER SYSTEM`, or with `postgres -c` options. The NixOS module has options for the most important settings. Set the others in `services.postgresql.settings`.

## Start the worker

Add the extension to `shared_preload_libraries`, then create its extension in the worker database.

```ini
shared_preload_libraries = 'pg_redis_core'
pg_redis.bind_address = '127.0.0.1'
pg_redis.port = 6379
pg_redis.database = 'redis'
pg_redis.databases = 16
pg_redis.unlogged = on
pg_redis.lua_time_limit_ms = 300000
```

```sql
CREATE DATABASE redis;
\c redis
CREATE EXTENSION pg_redis_core;
```

The worker creates the seven catalog tables when they do not exist. New tables are UNLOGGED by default. Set `pg_redis.unlogged = off` or call `pg_redis_set_unlogged(false)` for logged tables. `CREATE TABLE IF NOT EXISTS` keeps the persistence mode of tables that already exist.

`pg_redis.bind_address` defaults to `127.0.0.1`. Set it to another address only when the listener must accept remote connections. The service does not open a firewall port automatically.

## GUC reference

| Parameter | Default | Description |
| --- | --- | --- |
| `pg_redis.bind_address` | `127.0.0.1` | Address for the RESP listener. |
| `pg_redis.port` | `6379` | Plain RESP port. `0` disables it. |
| `pg_redis.tls_port` | `0` | Optional TLS RESP port. |
| `pg_redis.tls_cert_file` | unset | PEM certificate chain for TLS. |
| `pg_redis.tls_key_file` | unset | PEM private key for TLS. |
| `pg_redis.tls_ca_cert_file` | unset | CA bundle for client certificates. |
| `pg_redis.tls_auth_clients` | `no` | Client certificate policy `no`, `optional`, or `yes`. |
| `pg_redis.database` | `postgres` | Database used by the worker. |
| `pg_redis.databases` | `16` | Number of logical Redis databases. |
| `pg_redis.unlogged` | `on` | Persistence mode for tables created by the worker. |
| `pg_redis.cache_enabled` | `on` | Enable the in-process hot-key cache. |
| `pg_redis.cache_capacity` | `10000` | Maximum cache entries. |
| `pg_redis.cache_max_bytes` | `67108864` | Weighted cache budget in bytes. |
| `pg_redis.cache_ttl_ms` | `500` | Cache revalidation window. |
| `pg_redis.eviction_max_batches` | `4` | Expiry passes per maintenance burst. |
| `pg_redis.eviction_interval_ms` | `5000` | Expiry maintenance interval. |
| `pg_redis.disposable_db` | `0` | Logical database for optional early eviction. |
| `pg_redis.disposable_prefix` | unset | Prefix for disposable strings. |
| `pg_redis.disposable_max_keys` | `0` | Quota for disposable strings. |
| `pg_redis.requirepass` | unset | Password for RESP clients. |
| `pg_redis.lua_time_limit_ms` | `300000` | Lua execution limit in milliseconds. |
| `pg_redis.max_clients` | `1000` | Maximum RESP connections. |
| `pg_redis.max_frame_bytes` | `67108864` | Maximum request frame size. |
| `pg_redis.pubsub_queue_size` | `4096` | Per-subscriber message queue size. |

Postmaster settings need a PostgreSQL restart. Reload SIGHUP settings with:

```sql
ALTER SYSTEM SET pg_redis.cache_ttl_ms = 2000;
SELECT pg_reload_conf();
```

## SQL functions

`redis_dispatcher(cmd, key, arg1, arg2)` executes a Redis command in SQL and returns RESP2 text.

```sql
SELECT redis_dispatcher('PING', NULL, NULL, NULL);
SELECT redis_dispatcher('SET', 'promo:code', 'SAVE20', NULL);
SELECT redis_dispatcher('GET', 'promo:code', NULL, NULL);
```

`pg_redis_set_unlogged(unlogged BOOLEAN)` changes all seven catalog tables between UNLOGGED and LOGGED mode.

```sql
SELECT pg_redis_set_unlogged(false);
SELECT pg_redis_set_unlogged(true);
```

`pg_redis_ensure_schema(unlogged BOOLEAN)` creates missing tables and indexes. It does not change persistence mode on tables that already exist.

`pg_redis_evict_expired()` runs one expiry cleanup batch and returns the number of removed keys.
