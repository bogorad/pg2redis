use bytes::Bytes;
use pgrx::datum::DatumWithOid;
use pgrx::spi::{SpiClient, SpiResult};

use crate::commands::keys;
use crate::protocol::{format_score, RespValue};
use crate::storage::{PreparedPlans, SQL_HASH_GET, SQL_HASH_GETALL, SQL_HASH_UPSERT};

fn as_str(b: &Bytes) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn parse_i64(b: &Bytes) -> Option<i64> {
    std::str::from_utf8(b).ok()?.parse::<i64>().ok()
}

fn parse_f64(b: &Bytes) -> Option<f64> {
    let v = std::str::from_utf8(b).ok()?.parse::<f64>().ok()?;
    if v.is_nan() || v.is_infinite() {
        None
    } else {
        Some(v)
    }
}

pub fn cmd_hset(
    client: &mut SpiClient,
    plans: Option<&PreparedPlans>,
    db: i16,
    args: &[Bytes],
    hmset: bool,
) -> SpiResult<RespValue> {
    let name = if hmset { "hmset" } else { "hset" };
    if args.len() < 4 || !(args.len() - 2).is_multiple_of(2) {
        return Ok(RespValue::wrong_arity(name));
    }

    let key = as_str(&args[1]);
    keys::purge_if_expired_non_string(client, db, &key)?;
    let mut added: i64 = 0;

    for pair in args[2..].as_chunks::<2>().0 {
        let field = as_str(&pair[0]);
        let value = as_str(&pair[1]);

        let table = match plans {
            Some(p) => client.update(
                &p.hash_upsert,
                None,
                &[
                    DatumWithOid::from(db),
                    DatumWithOid::from(key.clone()),
                    DatumWithOid::from(field),
                    DatumWithOid::from(value),
                ],
            )?,
            None => client.update(
                SQL_HASH_UPSERT,
                None,
                &[
                    DatumWithOid::from(db),
                    DatumWithOid::from(key.clone()),
                    DatumWithOid::from(field),
                    DatumWithOid::from(value),
                ],
            )?,
        };

        let is_new = table.first().get_one::<bool>()?.unwrap_or(false);
        if is_new {
            added += 1;
        }
    }

    if hmset {
        Ok(RespValue::ok())
    } else {
        Ok(RespValue::Integer(added))
    }
}

pub fn cmd_hsetnx(client: &mut SpiClient, db: i16, args: &[Bytes]) -> SpiResult<RespValue> {
    if args.len() != 4 {
        return Ok(RespValue::wrong_arity("hsetnx"));
    }
    let key = as_str(&args[1]);
    keys::purge_if_expired_non_string(client, db, &key)?;
    let field = as_str(&args[2]);
    let value = as_str(&args[3]);
    let res = client.update(
        "INSERT INTO pg_redis_hashes (db, key, field, value) \
         VALUES ($1, $2, $3, $4) \
         ON CONFLICT (db, key, field) DO NOTHING",
        None,
        &[
            DatumWithOid::from(db),
            DatumWithOid::from(key),
            DatumWithOid::from(field),
            DatumWithOid::from(value),
        ],
    )?;
    Ok(RespValue::Integer(if !res.is_empty() { 1 } else { 0 }))
}

pub fn cmd_hget(
    client: &SpiClient,
    plans: Option<&PreparedPlans>,
    db: i16,
    args: &[Bytes],
) -> SpiResult<RespValue> {
    if args.len() != 3 {
        return Ok(RespValue::wrong_arity("hget"));
    }
    let key = as_str(&args[1]);
    let field = as_str(&args[2]);
    if keys::is_non_string_expired(client, db, &key)? {
        return Ok(RespValue::Null);
    }

    let table = match plans {
        Some(p) => client.select(
            &p.hash_get,
            None,
            &[
                DatumWithOid::from(db),
                DatumWithOid::from(key),
                DatumWithOid::from(field),
            ],
        )?,
        None => client.select(
            SQL_HASH_GET,
            None,
            &[
                DatumWithOid::from(db),
                DatumWithOid::from(key),
                DatumWithOid::from(field),
            ],
        )?,
    };

    if table.is_empty() {
        return Ok(RespValue::Null);
    }
    match table.first().get_one::<String>()? {
        Some(v) => Ok(RespValue::bulk(v)),
        None => Ok(RespValue::Null),
    }
}

pub fn cmd_hmget(
    client: &SpiClient,
    plans: Option<&PreparedPlans>,
    db: i16,
    args: &[Bytes],
) -> SpiResult<RespValue> {
    if args.len() < 3 {
        return Ok(RespValue::wrong_arity("hmget"));
    }
    let key = as_str(&args[1]);
    if keys::is_non_string_expired(client, db, &key)? {
        return Ok(RespValue::Array(vec![RespValue::Null; args.len() - 2]));
    }
    let mut out = Vec::with_capacity(args.len() - 2);

    for raw_field in &args[2..] {
        let field = as_str(raw_field);
        let table = match plans {
            Some(p) => client.select(
                &p.hash_get,
                None,
                &[
                    DatumWithOid::from(db),
                    DatumWithOid::from(key.clone()),
                    DatumWithOid::from(field),
                ],
            )?,
            None => client.select(
                SQL_HASH_GET,
                None,
                &[
                    DatumWithOid::from(db),
                    DatumWithOid::from(key.clone()),
                    DatumWithOid::from(field),
                ],
            )?,
        };
        if table.is_empty() {
            out.push(RespValue::Null);
        } else {
            match table.first().get_one::<String>()? {
                Some(v) => out.push(RespValue::bulk(v)),
                None => out.push(RespValue::Null),
            }
        }
    }

    Ok(RespValue::Array(out))
}

pub fn cmd_hgetall(
    client: &SpiClient,
    plans: Option<&PreparedPlans>,
    db: i16,
    args: &[Bytes],
) -> SpiResult<RespValue> {
    if args.len() != 2 {
        return Ok(RespValue::wrong_arity("hgetall"));
    }
    let key = as_str(&args[1]);
    if keys::is_non_string_expired(client, db, &key)? {
        return Ok(RespValue::Map(Vec::new()));
    }
    let table = match plans {
        Some(p) => client.select(
            &p.hash_getall,
            None,
            &[DatumWithOid::from(db), DatumWithOid::from(key)],
        )?,
        None => client.select(
            SQL_HASH_GETALL,
            None,
            &[DatumWithOid::from(db), DatumWithOid::from(key)],
        )?,
    };

    let mut pairs = Vec::with_capacity(table.len());
    for row in table {
        let field: String = row.get(1)?.unwrap_or_default();
        let value: String = row.get(2)?.unwrap_or_default();
        pairs.push((RespValue::bulk(field), RespValue::bulk(value)));
    }
    Ok(RespValue::Map(pairs))
}

pub fn cmd_hdel(client: &mut SpiClient, db: i16, args: &[Bytes]) -> SpiResult<RespValue> {
    if args.len() < 3 {
        return Ok(RespValue::wrong_arity("hdel"));
    }
    let key = as_str(&args[1]);
    if keys::purge_if_expired_non_string(client, db, &key)? {
        return Ok(RespValue::Integer(0));
    }
    let mut deleted: i64 = 0;

    for raw_field in &args[2..] {
        let field = as_str(raw_field);
        let res = client.update(
            "DELETE FROM pg_redis_hashes WHERE db = $1 AND key = $2 AND field = $3",
            None,
            &[
                DatumWithOid::from(db),
                DatumWithOid::from(key.clone()),
                DatumWithOid::from(field),
            ],
        )?;
        deleted += res.len() as i64;
    }

    if deleted > 0 {
        keys::cleanup_expiry_if_empty(client, "pg_redis_hashes", db, &key)?;
    }

    Ok(RespValue::Integer(deleted))
}

pub fn cmd_hexists(client: &SpiClient, db: i16, args: &[Bytes]) -> SpiResult<RespValue> {
    if args.len() != 3 {
        return Ok(RespValue::wrong_arity("hexists"));
    }
    let key = as_str(&args[1]);
    let field = as_str(&args[2]);
    if keys::is_non_string_expired(client, db, &key)? {
        return Ok(RespValue::Integer(0));
    }
    let exists = client
        .select(
            "SELECT EXISTS(SELECT 1 FROM pg_redis_hashes WHERE db = $1 AND key = $2 AND field = $3)",
            None,
            &[DatumWithOid::from(db), DatumWithOid::from(key), DatumWithOid::from(field)],
        )?
        .first()
        .get_one::<bool>()?
        .unwrap_or(false);
    Ok(RespValue::Integer(if exists { 1 } else { 0 }))
}

pub fn cmd_hlen(client: &SpiClient, db: i16, args: &[Bytes]) -> SpiResult<RespValue> {
    if args.len() != 2 {
        return Ok(RespValue::wrong_arity("hlen"));
    }
    let key = as_str(&args[1]);
    if keys::is_non_string_expired(client, db, &key)? {
        return Ok(RespValue::Integer(0));
    }
    let count = client
        .select(
            "SELECT COUNT(*)::BIGINT FROM pg_redis_hashes WHERE db = $1 AND key = $2",
            None,
            &[DatumWithOid::from(db), DatumWithOid::from(key)],
        )?
        .first()
        .get_one::<i64>()?
        .unwrap_or(0);
    Ok(RespValue::Integer(count))
}

pub fn cmd_hkeys(client: &SpiClient, db: i16, args: &[Bytes]) -> SpiResult<RespValue> {
    if args.len() != 2 {
        return Ok(RespValue::wrong_arity("hkeys"));
    }
    let key = as_str(&args[1]);
    if keys::is_non_string_expired(client, db, &key)? {
        return Ok(RespValue::Array(Vec::new()));
    }
    let table = client.select(
        "SELECT field FROM pg_redis_hashes WHERE db = $1 AND key = $2 ORDER BY field ASC",
        None,
        &[DatumWithOid::from(db), DatumWithOid::from(key)],
    )?;
    let mut keys_out = Vec::with_capacity(table.len());
    for row in table {
        if let Some(f) = row.get::<String>(1)? {
            keys_out.push(RespValue::bulk(f));
        }
    }
    Ok(RespValue::Array(keys_out))
}

pub fn cmd_hvals(client: &SpiClient, db: i16, args: &[Bytes]) -> SpiResult<RespValue> {
    if args.len() != 2 {
        return Ok(RespValue::wrong_arity("hvals"));
    }
    let key = as_str(&args[1]);
    if keys::is_non_string_expired(client, db, &key)? {
        return Ok(RespValue::Array(Vec::new()));
    }
    let table = client.select(
        "SELECT value FROM pg_redis_hashes WHERE db = $1 AND key = $2 ORDER BY field ASC",
        None,
        &[DatumWithOid::from(db), DatumWithOid::from(key)],
    )?;
    let mut vals = Vec::with_capacity(table.len());
    for row in table {
        if let Some(v) = row.get::<String>(1)? {
            vals.push(RespValue::bulk(v));
        }
    }
    Ok(RespValue::Array(vals))
}

pub fn cmd_hincrby(
    client: &mut SpiClient,
    plans: Option<&PreparedPlans>,
    db: i16,
    args: &[Bytes],
) -> SpiResult<RespValue> {
    if args.len() != 4 {
        return Ok(RespValue::wrong_arity("hincrby"));
    }
    let key = as_str(&args[1]);
    let field = as_str(&args[2]);
    let Some(delta) = parse_i64(&args[3]) else {
        return Ok(RespValue::not_integer_err());
    };
    keys::purge_if_expired_non_string(client, db, &key)?;

    let current = {
        let table = match plans {
            Some(p) => client.select(
                &p.hash_get,
                None,
                &[
                    DatumWithOid::from(db),
                    DatumWithOid::from(key.clone()),
                    DatumWithOid::from(field.clone()),
                ],
            )?,
            None => client.select(
                SQL_HASH_GET,
                None,
                &[
                    DatumWithOid::from(db),
                    DatumWithOid::from(key.clone()),
                    DatumWithOid::from(field.clone()),
                ],
            )?,
        };
        if table.is_empty() {
            0i64
        } else {
            let raw = table.first().get_one::<String>()?.unwrap_or_default();
            match raw.parse::<i64>() {
                Ok(n) => n,
                Err(_) => return Ok(RespValue::err("ERR hash value is not an integer")),
            }
        }
    };

    let Some(next) = current.checked_add(delta) else {
        return Ok(RespValue::err("ERR increment or decrement would overflow"));
    };

    let next_str = next.to_string();
    match plans {
        Some(p) => {
            client.update(
                &p.hash_upsert,
                None,
                &[
                    DatumWithOid::from(db),
                    DatumWithOid::from(key),
                    DatumWithOid::from(field),
                    DatumWithOid::from(next_str),
                ],
            )?;
        }
        None => {
            client.update(
                SQL_HASH_UPSERT,
                None,
                &[
                    DatumWithOid::from(db),
                    DatumWithOid::from(key),
                    DatumWithOid::from(field),
                    DatumWithOid::from(next_str),
                ],
            )?;
        }
    }

    Ok(RespValue::Integer(next))
}

pub fn cmd_hincrbyfloat(
    client: &mut SpiClient,
    plans: Option<&PreparedPlans>,
    db: i16,
    args: &[Bytes],
) -> SpiResult<RespValue> {
    if args.len() != 4 {
        return Ok(RespValue::wrong_arity("hincrbyfloat"));
    }
    let key = as_str(&args[1]);
    let field = as_str(&args[2]);
    let Some(delta) = parse_f64(&args[3]) else {
        return Ok(RespValue::not_float_err());
    };
    keys::purge_if_expired_non_string(client, db, &key)?;

    let current = {
        let table = match plans {
            Some(p) => client.select(
                &p.hash_get,
                None,
                &[
                    DatumWithOid::from(db),
                    DatumWithOid::from(key.clone()),
                    DatumWithOid::from(field.clone()),
                ],
            )?,
            None => client.select(
                SQL_HASH_GET,
                None,
                &[
                    DatumWithOid::from(db),
                    DatumWithOid::from(key.clone()),
                    DatumWithOid::from(field.clone()),
                ],
            )?,
        };
        if table.is_empty() {
            0.0f64
        } else {
            let raw = table.first().get_one::<String>()?.unwrap_or_default();
            match raw.parse::<f64>() {
                Ok(v) if !v.is_nan() && !v.is_infinite() => v,
                _ => return Ok(RespValue::err("ERR hash value is not a float")),
            }
        }
    };

    let next = current + delta;
    if next.is_nan() || next.is_infinite() {
        return Ok(RespValue::err(
            "ERR increment would produce NaN or Infinity",
        ));
    }

    let formatted = format_score(next);
    match plans {
        Some(p) => {
            client.update(
                &p.hash_upsert,
                None,
                &[
                    DatumWithOid::from(db),
                    DatumWithOid::from(key),
                    DatumWithOid::from(field),
                    DatumWithOid::from(formatted.clone()),
                ],
            )?;
        }
        None => {
            client.update(
                SQL_HASH_UPSERT,
                None,
                &[
                    DatumWithOid::from(db),
                    DatumWithOid::from(key),
                    DatumWithOid::from(field),
                    DatumWithOid::from(formatted.clone()),
                ],
            )?;
        }
    }

    Ok(RespValue::bulk(formatted))
}

/// `HSCAN key cursor [MATCH pattern] [COUNT count] [NOVALUES]`
pub fn cmd_hscan(client: &SpiClient, db: i16, args: &[Bytes]) -> SpiResult<RespValue> {
    if args.len() < 3 {
        return Ok(RespValue::wrong_arity("hscan"));
    }
    let key = as_str(&args[1]);
    let Some(cursor) = parse_i64(&args[2]) else {
        return Ok(RespValue::err("ERR invalid cursor"));
    };
    if cursor < 0 {
        return Ok(RespValue::err("ERR invalid cursor"));
    }

    let mut pattern: Option<String> = None;
    let mut novalues = false;

    let mut i = 3;
    while i < args.len() {
        let opt = as_str(&args[i]).to_uppercase();
        match opt.as_str() {
            "MATCH" => {
                if i + 1 >= args.len() {
                    return Ok(RespValue::syntax_err());
                }
                pattern = Some(as_str(&args[i + 1]));
                i += 2;
            }
            "COUNT" => {
                if i + 1 >= args.len() {
                    return Ok(RespValue::syntax_err());
                }
                let Some(c) = parse_i64(&args[i + 1]) else {
                    return Ok(RespValue::not_integer_err());
                };
                if c <= 0 {
                    return Ok(RespValue::syntax_err());
                }
                i += 2;
            }
            "NOVALUES" => {
                novalues = true;
                i += 1;
            }
            _ => return Ok(RespValue::syntax_err()),
        }
    }

    if keys::is_non_string_expired(client, db, &key)? {
        return Ok(RespValue::Array(vec![
            RespValue::bulk("0"),
            RespValue::Array(Vec::new()),
        ]));
    }

    let table = client.select(
        "SELECT field, value FROM pg_redis_hashes WHERE db = $1 AND key = $2 ORDER BY field ASC",
        None,
        &[DatumWithOid::from(db), DatumWithOid::from(key)],
    )?;

    let mut entries: Vec<(String, String)> = Vec::with_capacity(table.len());
    for row in table {
        let f: String = row.get(1)?.unwrap_or_default();
        let v: String = row.get(2)?.unwrap_or_default();
        entries.push((f, v));
    }

    let mut batch = Vec::new();
    for (f, v) in &entries {
        if let Some(ref pat) = pattern {
            if !keys::glob_match(pat, f) {
                continue;
            }
        }
        batch.push(RespValue::bulk(f.clone()));
        if !novalues {
            batch.push(RespValue::bulk(v.clone()));
        }
    }

    Ok(RespValue::Array(vec![
        RespValue::bulk("0"),
        RespValue::Array(batch),
    ]))
}
