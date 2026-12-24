# pg2redis: the Redis protocol inside PostgreSQL

[![License: MIT](https://img.shields.io/badge/License-MIT-0891b2.svg)](LICENSE)

`pg2redis` is a PostgreSQL extension in Rust. A background worker in PostgreSQL listens on a TCP port and speaks the Redis protocol (RESP2 and RESP3). Applications that need Redis for queues, cache, locks or Pub/Sub connect to it with their normal Redis client. The data is in PostgreSQL tables.

**Purpose:** a project that already has PostgreSQL does not need a second server only for its queue.

- Target: PostgreSQL 19. The code also has build features for PostgreSQL 15 to 18.
- Use: `UNLOGGED` tables. Redis data is temporary data, and it does not need the write-ahead log.
- Tested with BullMQ 6.7.12, ioredis 6.1.1, the Socket.IO Redis adapter 8.3.0 and Sidekiq 8.1.7, with Valkey 9.2.2 as the reference.
- It runs natively in PostgreSQL.

## Is it for you?

Use it when the work of a job takes longer than the queue step, and when one server less is worth more than raw speed. Do not use it as a fast cache for a busy site.

Measured on a MacBook Air M1 (2020) that runs Linux, not macOS: NixOS 26.11 with the [Aurora Silicon](https://github.com/aurora-silicon/nixos-aurora) kernel 7.3.0. PostgreSQL 19 with `UNLOGGED` tables, 16 clients, 64-byte values, 4 CPU cores, Valkey 9.2.2 on the same machine:

| Test | pg2redis | Valkey |
| --- | ---: | ---: |
| `SET` | 66,667/s | 191,388/s |
| `GET` | 112,045/s | 266,667/s |
| `HSET` | 35,682/s | 268,456/s |
| BullMQ, 2,000 jobs in 1 queue | 666 jobs/s | 17,711 jobs/s |
| BullMQ, 3,800 jobs in 19 queues | 824 jobs/s | 12,435 jobs/s |

`LPUSH` on long lists, and `ZADD` on a new table before PostgreSQL has statistics for it, are much slower.

## Install

**NixOS:** use the flake, see [Use on NixOS](#use-on-nixos).

**Other systems:** build the extension for your PostgreSQL with [cargo-pgrx](https://github.com/pgcentralfoundation/pgrx) 0.20.1, and copy the files to the PostgreSQL directories:

```bash
cargo pgrx package --pg-config "$(command -v pg_config)" --no-default-features --features pg19
```

Settings in `postgresql.conf`:

```ini
shared_preload_libraries = 'pg_redis_core'
pg_redis.bind_address = '127.0.0.1'
pg_redis.port = 6379
pg_redis.database = 'redis'
pg_redis.unlogged = on
```

Make the database, then restart PostgreSQL:

```sql
CREATE DATABASE redis;
```

The worker makes its tables itself. `CREATE EXTENSION pg_redis_core` in the same database is necessary only for the SQL functions, and you can run it at any time. Test it:

```bash
redis-cli -h 127.0.0.1 -p 6379 ping
```

Use an own database for `pg2redis`, separate from the data of your application. An update of the extension needs a restart of PostgreSQL.

## Use on NixOS

Add this repository as a flake input and import its module:

```nix
{
  inputs.pg2redis.url = "github:bogorad/pg2redis";

  outputs = { self, nixpkgs, pg2redis }: {
    nixosConfigurations.example = nixpkgs.lib.nixosSystem {
      system = "x86_64-linux";
      modules = [
        pg2redis.nixosModules.default
        ({ ... }: {
          services.pg2redis = {
            enable = true;
            database = "redis";
            port = 6379;
          };
        })
      ];
    };
  };
}
```

The module builds the extension for the PostgreSQL version of `services.postgresql.package`, makes the database, and adds `pg_redis_core` to `shared_preload_libraries`. Other extensions of the same server stay. It does not open the firewall. Your nixpkgs must have `cargo-pgrx_0_20_1`.

- More settings: `services.postgresql.settings."pg_redis.<name>"`, see [Settings](#settings).
- Only the package: `pg2redis.packages.<system>.pg2redis`, or the overlay with `pkgs.pg2redis`.
- Another PostgreSQL version: `pkgs.pg2redis.override { postgresql = pkgs.postgresql_18; }`.

## What happens to the data

| Event | `UNLOGGED` tables |
| --- | --- |
| Normal restart of PostgreSQL | The data stays |
| Crash of PostgreSQL, power failure, `kill -9` of the worker | All Redis tables are empty |

- The normal tables of your other databases are not affected by this.
- A crash of the worker ends **all** sessions of the PostgreSQL server, also those of other databases, because PostgreSQL then restarts all its processes.
- `synchronous_commit` made no difference to the speed with `UNLOGGED` tables.
- `DROP EXTENSION pg_redis_core` deletes the tables and all Redis data. Restart PostgreSQL after it.
- To keep the Redis data after a crash, set `pg_redis.unlogged = off`. Then each write goes to the write-ahead log, and `synchronous_commit = on` becomes very slow for single writes.
- The setting applies to new tables. To change tables that exist, call `SELECT pg_redis_set_unlogged(false);`. If `CREATE EXTENSION` makes the tables, they are always `UNLOGGED`.
- A stop of PostgreSQL waits for a running script. A forced stop has the effect of a crash.

## How it works

- **One worker, one thread.** All commands run one after the other, as in Redis. A long script stops all clients until it ends or reaches `pg_redis.lua_time_limit_ms`.
- **Pipelines and transactions.** The commands of one pipeline run in one PostgreSQL transaction. `MULTI`, `EXEC`, `DISCARD`, `WATCH` and `UNWATCH` work.
- **Lua 5.1 scripts** with `cjson`, `cmsgpack` and `bit`. Each script runs in a subtransaction. An error or a timeout rolls back only that script.
- **Blocking commands.** A write wakes a waiting client at once. The fallback poll is 5 s.
- **Pub/Sub** is in the memory of the worker, with patterns and binary payloads.
- **Expiry** works for all data types. A regular task deletes expired rows in small groups.
- **A small cache in memory** answers repeated `GET` commands.
- **TLS and a password** are available and off by default.

## Tables

| Table | Purpose | Primary Key |
| --- | --- | --- |
| `pg_redis_strings` | `GET`, `GETEX`, `SET`, `INCR`, `DECR`, `EXPIRE`, `TTL`, `DEL` | `(db, key)` |
| `pg_redis_hashes` | `HSET`, `HGET`, `HMGET`, `HGETALL`, `HDEL`, `HINCRBY`, `HSCAN` | `(db, key, field)` |
| `pg_redis_lists` | `LPUSH`, `RPUSH`, `LPOP`, `RPOP`, `LRANGE`, `LLEN`, `LINDEX`, `LSET`, `LREM`, `LTRIM`, `LPOS`, `LMOVE` | `(db, key, seq)` |
| `pg_redis_zsets` | `ZADD`, `ZRANGE`, `ZRANGEBYSCORE`, `ZREM`, `ZPOPMIN`, `BZPOPMIN`, `ZSCORE`, `ZRANK`, `ZSCAN` | none; unique index on `(db, key, md5(member))` |
| `pg_redis_sets` | `SADD`, `SREM`, `SMEMBERS`, `SISMEMBER`, `SCARD`, `SPOP`, `SSCAN` | none; unique index on `(db, key, md5(member))` |
| `pg_redis_streams` | `XADD`, `XTRIM`, `XREAD [BLOCK]`, `XRANGE`, `XREVRANGE`, `XLEN`, `XDEL` | `(db, key, ms, seq)` |
| `pg_redis_key_expiry` | Universal TTL expiration (`EXPIRE`/`PEXPIRE`/`TTL`/`PERSIST`) for non-string keys | `(db, key)` |

## Settings

| GUC | Default | Description |
| --- | --- | --- |
| `pg_redis.bind_address` | `127.0.0.1` | TCP bind address for RESP listener |
| `pg_redis.port` | `6379` | Plain TCP port for RESP listener (`0` disables plain TCP for TLS-only mode) |
| `pg_redis.tls_port` | `0` | Optional TLS (`rediss://`) TCP port (`0` disables TLS; strictly opt-in) |
| `pg_redis.tls_cert_file` | *(unset)* | PEM server certificate chain path (`SUPERUSER_ONLY`; required when `tls_port > 0`) |
| `pg_redis.tls_key_file` | *(unset)* | PEM server private key path (`SUPERUSER_ONLY`; required when `tls_port > 0`) |
| `pg_redis.tls_ca_cert_file` | *(unset)* | Optional PEM CA bundle path for mTLS client cert verification (`SUPERUSER_ONLY`) |
| `pg_redis.tls_auth_clients` | `no` | mTLS client certificate policy: `no`, `optional`, or `yes` (`SUPERUSER_ONLY`) |
| `pg_redis.database` | `postgres` | PostgreSQL database used by the background worker |
| `pg_redis.databases` | `16` | Number of logical Redis databases available via `SELECT` (`0`..`N-1`) |
| `pg_redis.unlogged` | `on` | Create auto-provisioned catalog tables as `UNLOGGED` |
| `pg_redis.cache_enabled` | `on` | Toggle in-process `moka` L1 hot-key cache |
| `pg_redis.cache_capacity` | `10000` | Maximum L1 cache entries |
| `pg_redis.cache_max_bytes` | `67108864` | Weighted L1 budget in bytes. Zero disables L1. Requires restart. |
| `pg_redis.eviction_max_batches` | `4` | Maximum passes per expiry burst. Use 1 for the original cadence. |
| `pg_redis.cache_ttl_ms` | `500` | Max L1 cache entry revalidation window (ms) |
| `pg_redis.eviction_interval_ms` | `5000` | Interval between `ctid`-batched TTL eviction runs (ms) |
| `pg_redis.disposable_db` | `0` | Reserve a nonzero logical DB for early eviction. Disabled by default. |
| `pg_redis.disposable_prefix` | *(unset)* | Literal prefix of disposable strings with a TTL. Required for early eviction. |
| `pg_redis.disposable_max_keys` | `0` | Soft quota for matching TTL strings. Zero disables early eviction. |
| `pg_redis.requirepass` | *(unset)* | Optional password enforced on `AUTH` / `HELLO ... AUTH` (`SUPERUSER_ONLY`) |
| `pg_redis.lua_time_limit_ms` | `300000` | Max execution time per Lua `EVAL`/`EVALSHA` script in ms (`0` disables); failed scripts roll back their writes |
| `pg_redis.max_clients` | `1000` | Max concurrent RESP TCP connections |
| `pg_redis.max_frame_bytes` | `67108864` | Max buffered RESP request bytes per connection (64 MiB) |
| `pg_redis.pubsub_queue_size` | `4096` | Bounded per-subscriber Pub/Sub message queue capacity |

Keep queues and locks outside a disposable namespace.

## SQL functions

- `redis_dispatcher(cmd TEXT, key TEXT, arg1 TEXT, arg2 TEXT) RETURNS TEXT` — Execute Redis commands directly from SQL and receive RESP2-encoded output.
- `pg_redis_evict_expired() RETURNS BIGINT` — Trigger one `ctid`-batched TTL eviction cycle across both `pg_redis_strings` and `pg_redis_key_expiry` (non-string data types).
- `pg_redis_set_unlogged(unlogged BOOLEAN) RETURNS BOOLEAN` — Toggle all seven catalog tables (`strings`, `key_expiry`, `hashes`, `lists`, `zsets`, `sets`, `streams`) between `UNLOGGED` and `LOGGED`.
- `pg_redis_ensure_schema(unlogged BOOLEAN) RETURNS BOOLEAN` — Provision all seven catalog tables and their indexes if absent.

## Our changes

This project started from [pg2redis 0.7.0](https://github.com/MegacoderKim/pg2redis). It now goes its own way. We changed:

**Platform**

- PostgreSQL 19 with `pgrx` 0.20.1 (before: 11 to 16 with `pgrx` 0.11.4). PostgreSQL 11 to 14 are removed.
- `Cargo.lock` is part of the repository.

**New commands**

- `WATCH` and `UNWATCH`. `EXEC` returns nil when a watched key changed or expired.
- `BITFIELD` and `BITFIELD_RO` for unsigned integers (`GET`, `SET`, `INCRBY`, `OVERFLOW`), as Sidekiq uses them for its metrics.

**Corrected behavior**

- **Lua:** a script sees the writes of earlier commands in the same pipeline or `MULTI`. An error or a timeout rolls back only that script, and the service continues. An endless loop inside `pcall` also stops at the time limit.
- **Scans:** `SCAN`, `HSCAN`, `SSCAN` and `ZSCAN` return all matches in one reply. Before, keys were missed when a client deleted keys during a scan.
- **Large members:** members of sets and sorted sets can be larger than 2.7 KB. The index uses a hash of the member.
- **`XREAD`:** the reply has the correct form in RESP2, RESP3 and Lua.
- **Invalid UTF-8:** a key, field or member that is not valid UTF-8 gives an error. Before, it was changed silently, and two keys could become one. String values, `PUBLISH` payloads and script arguments stay binary-safe. Commands inside a script are not checked.
- **Patterns:** the matcher for `KEYS` and `SCAN` does not need exponential time any more.
- **Blocking commands:** a write wakes a waiting client at once. The fallback poll is 5 s instead of 250 ms, so idle workers cost less.

**Operation**

- The background worker starts again after a normal stop or a failed start, for example when the port was in use. It ends when the PostgreSQL main process is gone, and it does not run during a binary upgrade.
- `CREATE EXTENSION` makes the same indexes as the worker. `ALTER EXTENSION pg_redis_core UPDATE` updates an older installation and keeps the mode of its tables.

## Known limits

- TCP only. There is no Unix socket.
- `SETBIT`, `SETRANGE` and signed `BITFIELD` types are not available.
- There is no `WRONGTYPE` error: one key can hold a string and a list at the same time.
- An error of PostgreSQL rolls back the full pipeline, not only one command.
- Lists count their rows for each push. In a queue with 100,000 waiting jobs, adding 1,000 jobs takes about 6 s, and other clients wait.

## Development

`nix develop` starts a shell with all tools: Rust, cargo-pgrx, PostgreSQL 19, Valkey, and the languages of the test clients. With [direnv](https://direnv.net/), the shell starts by itself.

```bash
just check       # flake checks: package, format, and a NixOS virtual machine
just build
just test        # all tests, or for example: just test bullmq
just fmt
just lint
just dev-server  # a temporary server until Ctrl-C
just bench       # pg2redis and Valkey
```

`cargoHash` in `nix/package.nix` needs an update after each change of `Cargo.lock`.

## Tests

`tests/run_all.sh` starts temporary PostgreSQL servers and removes them at the end. It tests:

- the server: start with a port in use, restart, crash, table modes, `CREATE EXTENSION`
- the cache in memory, expiry, password, limits and TLS
- clients: BullMQ, ioredis, Socket.IO, Sidekiq, redis-py, go-redis and Jedis

## Work of others

- **[Harrison Kimani](https://github.com/MegacoderKim)** wrote [pg2redis](https://github.com/MegacoderKim/pg2redis), the original project. The design and most of the code come from there.
- These libraries do much of the work:

| Project | Use | License |
| --- | --- | --- |
| [pgrx](https://github.com/pgcentralfoundation/pgrx) | PostgreSQL extensions in Rust | MIT |
| [tokio](https://github.com/tokio-rs/tokio), [bytes](https://github.com/tokio-rs/bytes) | Network and async runtime | MIT |
| [redis-protocol](https://github.com/aembke/redis-protocol.rs) | RESP2 and RESP3 | MIT |
| [mlua](https://github.com/mlua-rs/mlua) with [Lua 5.1](https://www.lua.org/) | Scripts | MIT |
| [moka](https://github.com/moka-rs/moka) | Cache in memory | MIT OR Apache-2.0, and Apache-2.0 |
| [rustls](https://github.com/rustls/rustls), [rustls-pemfile](https://github.com/rustls/pemfile) | TLS | Apache-2.0 OR ISC OR MIT |
| [tokio-rustls](https://github.com/rustls/tokio-rustls) | TLS | MIT OR Apache-2.0 |
| [serde_json](https://github.com/serde-rs/json), [sha1](https://github.com/RustCrypto/hashes) | JSON and script hashes | MIT OR Apache-2.0 |
| [rmpv](https://github.com/3Hren/msgpack-rust) | MessagePack | MIT |

- [Redis](https://redis.io/) and [Valkey](https://valkey.io/) define the protocol and the commands. This project contains no code from them and is not connected with them.

## License

[MIT](LICENSE). Copyright (c) 2026 Harrison Kimani for the original project. Our changes are under the same license.
