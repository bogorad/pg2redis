-- Replace member btree keys with compact hash indexes.
ALTER TABLE pg_redis_zsets DROP CONSTRAINT IF EXISTS pg_redis_zsets_pkey;
ALTER TABLE pg_redis_sets DROP CONSTRAINT IF EXISTS pg_redis_sets_pkey;

CREATE UNIQUE INDEX IF NOT EXISTS idx_redis_zsets_member_hash
ON pg_redis_zsets(db, key, md5(member));

CREATE UNIQUE INDEX IF NOT EXISTS idx_redis_sets_member_hash
ON pg_redis_sets(db, key, md5(member));
