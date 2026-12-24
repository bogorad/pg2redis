# Storage schema

Redis data is stored in seven PostgreSQL tables. `CREATE EXTENSION pg_redis_core` creates them as UNLOGGED tables by default. The worker uses `CREATE TABLE IF NOT EXISTS`, so an existing table keeps its current persistence mode during startup and extension updates.

All tables use `fillfactor = 80`. Primary keys include the logical Redis database number.

| Table | Data |
| --- | --- |
| `pg_redis_strings` | Binary-safe string values and their expiry timestamps. |
| `pg_redis_hashes` | Hash fields and values. |
| `pg_redis_lists` | List elements with a signed sequence number. |
| `pg_redis_zsets` | Sorted-set members and scores. |
| `pg_redis_sets` | Set members. |
| `pg_redis_streams` | Stream entries and fields. |
| `pg_redis_key_expiry` | Expiry timestamps for non-string keys. |

The extension also creates indexes for expiry scans, key lookups, stream order, and sorted-set scores. Sorted-set and set member uniqueness uses an MD5 expression index because a PostgreSQL btree entry cannot hold every supported member size.

## Persistence mode

UNLOGGED tables bypass WAL. Their rows stay after a normal PostgreSQL restart and are cleared after crash recovery. Set `pg_redis.unlogged = off` before new tables are created for logged storage, or change all seven existing tables explicitly:

```sql
SELECT pg_redis_set_unlogged(false); -- LOGGED
SELECT pg_redis_set_unlogged(true);  -- UNLOGGED
```

The schema provisioner never changes an existing table mode. This permits an installation with logged tables to keep that choice after a worker restart or extension update.

## Upgrade scripts

SQL migrations in `sql/` add columns, indexes, and extension versions. The `0.7.1` to `0.8.0` migration is a marker. The new defaults apply to new tables. Existing persistence modes stay unchanged. Data tables are not registered with `pg_extension_config_dump`, so extension dumps do not preserve Redis data.
