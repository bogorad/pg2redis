use pgrx::guc::{GucContext, GucFlags, GucRegistry, GucSetting};
use std::ffi::CString;

pub static BIND_ADDRESS: GucSetting<Option<CString>> =
    GucSetting::<Option<CString>>::new(Some(c"127.0.0.1"));

pub static PORT: GucSetting<i32> = GucSetting::<i32>::new(6379);

pub static DATABASE: GucSetting<Option<CString>> =
    GucSetting::<Option<CString>>::new(Some(c"postgres"));

pub static UNLOGGED: GucSetting<bool> = GucSetting::<bool>::new(true);

pub static CACHE_ENABLED: GucSetting<bool> = GucSetting::<bool>::new(true);

pub static CACHE_CAPACITY: GucSetting<i32> = GucSetting::<i32>::new(10_000);

pub static CACHE_MAX_BYTES: GucSetting<i32> = GucSetting::<i32>::new(67_108_864);
pub static EVICTION_MAX_BATCHES: GucSetting<i32> = GucSetting::<i32>::new(4);
static DISPOSABLE_DB: GucSetting<i32> = GucSetting::<i32>::new(0);
static DISPOSABLE_MAX_KEYS: GucSetting<i32> = GucSetting::<i32>::new(0);
static DISPOSABLE_PREFIX: GucSetting<Option<CString>> = GucSetting::<Option<CString>>::new(None);
pub static CACHE_TTL_MS: GucSetting<i32> = GucSetting::<i32>::new(500);

pub static EVICTION_INTERVAL_MS: GucSetting<i32> = GucSetting::<i32>::new(5_000);

pub static REQUIREPASS: GucSetting<Option<CString>> = GucSetting::<Option<CString>>::new(None);

pub static LUA_TIME_LIMIT_MS: GucSetting<i32> = GucSetting::<i32>::new(300_000);

pub static MAX_CLIENTS: GucSetting<i32> = GucSetting::<i32>::new(1_000);

pub static MAX_FRAME_BYTES: GucSetting<i32> = GucSetting::<i32>::new(67_108_864);

pub static PUBSUB_QUEUE_SIZE: GucSetting<i32> = GucSetting::<i32>::new(4_096);

pub static TLS_PORT: GucSetting<i32> = GucSetting::<i32>::new(0);

pub static TLS_CERT_FILE: GucSetting<Option<CString>> = GucSetting::<Option<CString>>::new(None);

pub static TLS_KEY_FILE: GucSetting<Option<CString>> = GucSetting::<Option<CString>>::new(None);

pub static TLS_CA_CERT_FILE: GucSetting<Option<CString>> = GucSetting::<Option<CString>>::new(None);

pub static TLS_AUTH_CLIENTS: GucSetting<Option<CString>> =
    GucSetting::<Option<CString>>::new(Some(c"no"));

pub static DATABASES: GucSetting<i32> = GucSetting::<i32>::new(16);

pub fn register_gucs(in_shared_preload: bool) {
    // PostgreSQL forbids defining PGC_POSTMASTER GUCs after server startup (e.g., when
    // `CREATE EXTENSION pg_redis_core` is run without `shared_preload_libraries`).
    let startup_ctx = || {
        if in_shared_preload {
            GucContext::Postmaster
        } else {
            GucContext::Sighup
        }
    };

    GucRegistry::define_string_guc(
        c"pg_redis.bind_address",
        c"Network interface address for the embedded RESP TCP listener.",
        c"Defaults to 127.0.0.1 for local connections.",
        &BIND_ADDRESS,
        startup_ctx(),
        GucFlags::default(),
    );

    GucRegistry::define_int_guc(
        c"pg_redis.port",
        c"TCP port for the embedded plain RESP listener (0 disables plain TCP).",
        c"Defaults to the standard Redis port 6379. Set to 0 with pg_redis.tls_port > 0 for TLS-only mode.",
        &PORT,
        0,
        65535,
        startup_ctx(),
        GucFlags::default(),
    );

    GucRegistry::define_string_guc(
        c"pg_redis.database",
        c"PostgreSQL database used by the pg_redis_core background worker.",
        c"Defaults to 'postgres'.",
        &DATABASE,
        startup_ctx(),
        GucFlags::default(),
    );

    GucRegistry::define_bool_guc(
        c"pg_redis.unlogged",
        c"Create pg_redis catalog tables as UNLOGGED to bypass WAL for pure caching workloads.",
        c"Defaults to on for temporary Redis data without WAL overhead.",
        &UNLOGGED,
        GucContext::Sighup,
        GucFlags::default(),
    );

    GucRegistry::define_bool_guc(
        c"pg_redis.cache_enabled",
        c"Enable the in-process L1 hot-key LRU cache in the background worker.",
        c"Defaults to on.",
        &CACHE_ENABLED,
        GucContext::Sighup,
        GucFlags::default(),
    );

    GucRegistry::define_int_guc(
        c"pg_redis.cache_capacity",
        c"Maximum number of entries in the in-process L1 hot-key cache.",
        c"Defaults to 10000.",
        &CACHE_CAPACITY,
        0,
        10_000_000,
        startup_ctx(),
        GucFlags::default(),
    );

    GucRegistry::define_int_guc(
        c"pg_redis.cache_max_bytes",
        c"L1 weighted capacity in bytes. Zero disables L1.",
        c"Defaults to 64 MiB. Includes a minimum entry charge to honor cache_capacity.",
        &CACHE_MAX_BYTES,
        0,
        i32::MAX,
        startup_ctx(),
        GucFlags::default(),
    );

    GucRegistry::define_int_guc(
        c"pg_redis.eviction_max_batches",
        c"Maximum separate TTL transactions in one maintenance burst.",
        c"Defaults to four. Set to one to disable catch-up passes.",
        &EVICTION_MAX_BATCHES,
        1,
        16,
        GucContext::Sighup,
        GucFlags::default(),
    );

    // These three settings take effect together on restart. Never opt in DB 0.
    GucRegistry::define_int_guc(
        c"pg_redis.disposable_db",
        c"Reserved logical DB for disposable expiring strings. Zero disables trimming.",
        c"Keep all queues and locks outside this namespace.",
        &DISPOSABLE_DB,
        0,
        1023,
        startup_ctx(),
        GucFlags::default(),
    );
    GucRegistry::define_string_guc(
        c"pg_redis.disposable_prefix",
        c"Literal prefix of disposable keys. An empty prefix disables trimming.",
        c"The prefix is case sensitive. Wildcards are literal.",
        &DISPOSABLE_PREFIX,
        startup_ctx(),
        GucFlags::default(),
    );
    GucRegistry::define_int_guc(
        c"pg_redis.disposable_max_keys",
        c"Soft quota for live matching TTL strings. Zero disables trimming.",
        c"Discard strings with the shortest remaining lifetime first.",
        &DISPOSABLE_MAX_KEYS,
        0,
        10_000_000,
        startup_ctx(),
        GucFlags::default(),
    );

    GucRegistry::define_int_guc(
        c"pg_redis.cache_ttl_ms",
        c"Maximum time in milliseconds an entry remains valid in the L1 hot-key cache before revalidation.",
        c"Defaults to 500ms.",
        &CACHE_TTL_MS,
        0,
        3_600_000,
        GucContext::Sighup,
        GucFlags::default(),
    );

    GucRegistry::define_int_guc(
        c"pg_redis.eviction_interval_ms",
        c"Interval in milliseconds between automated TTL eviction batches.",
        c"Defaults to 5000 ms.",
        &EVICTION_INTERVAL_MS,
        100,
        3_600_000,
        GucContext::Sighup,
        GucFlags::default(),
    );

    GucRegistry::define_string_guc(
        c"pg_redis.requirepass",
        c"Password required from RESP clients via AUTH or HELLO ... AUTH.",
        c"Unset or empty disables authentication.",
        &REQUIREPASS,
        GucContext::Sighup,
        GucFlags::SUPERUSER_ONLY,
    );

    GucRegistry::define_int_guc(
        c"pg_redis.lua_time_limit_ms",
        c"Maximum execution time in milliseconds for a single Lua EVAL/EVALSHA script (0 disables).",
        c"Defaults to 300000 ms.",
        &LUA_TIME_LIMIT_MS,
        0,
        600_000,
        GucContext::Sighup,
        GucFlags::default(),
    );

    GucRegistry::define_int_guc(
        c"pg_redis.max_clients",
        c"Maximum concurrent RESP TCP connections accepted by the background worker.",
        c"Defaults to 1000.",
        &MAX_CLIENTS,
        1,
        100_000,
        GucContext::Sighup,
        GucFlags::default(),
    );

    GucRegistry::define_int_guc(
        c"pg_redis.max_frame_bytes",
        c"Maximum buffered RESP request bytes allowed per client connection.",
        c"Defaults to 64 MiB (67108864 bytes).",
        &MAX_FRAME_BYTES,
        4_096,
        536_870_912,
        GucContext::Sighup,
        GucFlags::default(),
    );

    GucRegistry::define_int_guc(
        c"pg_redis.pubsub_queue_size",
        c"Maximum queued Pub/Sub messages per subscriber before evicting a slow consumer.",
        c"Defaults to 4096 messages.",
        &PUBSUB_QUEUE_SIZE,
        16,
        1_000_000,
        GucContext::Sighup,
        GucFlags::default(),
    );

    GucRegistry::define_int_guc(
        c"pg_redis.tls_port",
        c"Optional TLS TCP port for encrypted rediss:// RESP connections (0 disables TLS).",
        c"Disabled by default (0). Set to e.g. 6380 along with tls_cert_file and tls_key_file to enable TLS.",
        &TLS_PORT,
        0,
        65535,
        startup_ctx(),
        GucFlags::default(),
    );

    GucRegistry::define_string_guc(
        c"pg_redis.tls_cert_file",
        c"Path to the PEM-encoded server certificate chain for the optional TLS listener.",
        c"Required when pg_redis.tls_port > 0.",
        &TLS_CERT_FILE,
        GucContext::Sighup,
        GucFlags::SUPERUSER_ONLY,
    );

    GucRegistry::define_string_guc(
        c"pg_redis.tls_key_file",
        c"Path to the PEM-encoded server private key for the optional TLS listener.",
        c"Required when pg_redis.tls_port > 0.",
        &TLS_KEY_FILE,
        GucContext::Sighup,
        GucFlags::SUPERUSER_ONLY,
    );

    GucRegistry::define_string_guc(
        c"pg_redis.tls_ca_cert_file",
        c"Optional path to PEM-encoded CA certificates for mTLS client certificate verification.",
        c"Required when pg_redis.tls_auth_clients is 'yes' or 'optional'.",
        &TLS_CA_CERT_FILE,
        GucContext::Sighup,
        GucFlags::SUPERUSER_ONLY,
    );

    GucRegistry::define_string_guc(
        c"pg_redis.tls_auth_clients",
        c"Client certificate verification mode for the optional TLS listener ('no', 'optional', or 'yes').",
        c"Defaults to 'no' (server TLS without client certificate requirement).",
        &TLS_AUTH_CLIENTS,
        GucContext::Sighup,
        GucFlags::SUPERUSER_ONLY,
    );

    GucRegistry::define_int_guc(
        c"pg_redis.databases",
        c"Number of logical Redis databases available via SELECT (0 .. databases-1).",
        c"Defaults to 16 (matching standard Redis).",
        &DATABASES,
        1,
        1024,
        GucContext::Sighup,
        GucFlags::default(),
    );
}

pub fn bind_address() -> String {
    BIND_ADDRESS
        .get()
        .as_deref()
        .and_then(|c| c.to_str().ok())
        .map(|s| s.to_string())
        .unwrap_or_else(|| "127.0.0.1".to_string())
}

pub fn port() -> u16 {
    PORT.get().clamp(0, 65535) as u16
}

pub fn database() -> String {
    DATABASE
        .get()
        .as_deref()
        .and_then(|c| c.to_str().ok())
        .map(|s| s.to_string())
        .unwrap_or_else(|| "postgres".to_string())
}

pub fn unlogged() -> bool {
    UNLOGGED.get()
}

pub fn cache_enabled() -> bool {
    CACHE_ENABLED.get() && cache_capacity() > 0 && cache_max_bytes() > 0 && cache_ttl_ms() > 0
}

pub fn cache_max_bytes() -> u64 {
    CACHE_MAX_BYTES.get().max(0) as u64
}

pub fn eviction_max_batches() -> u32 {
    EVICTION_MAX_BATCHES.get().clamp(1, 16) as u32
}

pub fn disposable() -> Option<crate::maintenance::Disposable> {
    crate::maintenance::Disposable::new(
        DISPOSABLE_DB.get(),
        databases(),
        DISPOSABLE_PREFIX.get().as_deref()?.to_str().ok()?,
        DISPOSABLE_MAX_KEYS.get(),
    )
}

pub fn cache_capacity() -> u64 {
    CACHE_CAPACITY.get().max(0) as u64
}

pub fn cache_ttl_ms() -> u64 {
    CACHE_TTL_MS.get().max(0) as u64
}

pub fn eviction_interval_ms() -> u64 {
    EVICTION_INTERVAL_MS.get().max(100) as u64
}

pub fn requirepass() -> Option<String> {
    REQUIREPASS
        .get()
        .as_deref()
        .and_then(|c| c.to_str().ok())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let len_diff = a.len() ^ b.len();
    let max_len = a.len().max(b.len());
    let mut diff: u8 = 0;
    for i in 0..max_len {
        let ab = *a.get(i).unwrap_or(&0);
        let bb = *b.get(i).unwrap_or(&0);
        diff |= ab ^ bb;
    }
    len_diff == 0 && diff == 0
}

pub fn lua_time_limit_ms() -> u64 {
    LUA_TIME_LIMIT_MS.get().max(0) as u64
}

pub fn max_clients() -> usize {
    MAX_CLIENTS.get().max(1) as usize
}

pub fn max_frame_bytes() -> usize {
    MAX_FRAME_BYTES.get().max(4_096) as usize
}

pub fn pubsub_queue_size() -> usize {
    PUBSUB_QUEUE_SIZE.get().max(16) as usize
}

pub fn tls_port() -> u16 {
    TLS_PORT.get().clamp(0, 65535) as u16
}

pub fn tls_cert_file() -> Option<String> {
    TLS_CERT_FILE
        .get()
        .as_deref()
        .and_then(|c| c.to_str().ok())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
}

pub fn tls_key_file() -> Option<String> {
    TLS_KEY_FILE
        .get()
        .as_deref()
        .and_then(|c| c.to_str().ok())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
}

pub fn tls_ca_cert_file() -> Option<String> {
    TLS_CA_CERT_FILE
        .get()
        .as_deref()
        .and_then(|c| c.to_str().ok())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
}

pub fn tls_auth_clients() -> String {
    TLS_AUTH_CLIENTS
        .get()
        .as_deref()
        .and_then(|c| c.to_str().ok())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_else(|| "no".to_string())
}

pub fn databases() -> i64 {
    DATABASES.get().clamp(1, 1024) as i64
}
