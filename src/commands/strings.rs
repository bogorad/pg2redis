use bytes::Bytes;
use pgrx::datum::DatumWithOid;
use pgrx::spi::{SpiClient, SpiResult};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::cache::L1Cache;
use crate::protocol::{format_score, RespValue};
use crate::storage::{
    PreparedPlans, SQL_STRING_GET, SQL_STRING_SET_KEEP_TTL, SQL_STRING_SET_NO_TTL,
    SQL_STRING_SET_WITH_MS,
};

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

fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[derive(Debug, Clone, Copy)]
enum SetExpiry {
    None,
    Millis(i64),
    KeepTtl,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SetCondition {
    Always,
    Nx,
    Xx,
}

pub fn get_from_db(
    client: &SpiClient,
    plans: Option<&PreparedPlans>,
    cache: Option<&L1Cache>,
    db: i16,
    key: &str,
) -> SpiResult<Option<Bytes>> {
    let started = Instant::now();
    let table = match plans {
        Some(p) => client.select(
            &p.string_get,
            None,
            &[DatumWithOid::from(db), DatumWithOid::from(key)],
        )?,
        None => client.select(
            SQL_STRING_GET,
            None,
            &[DatumWithOid::from(db), DatumWithOid::from(key)],
        )?,
    };

    if table.is_empty() {
        return Ok(None);
    }

    let row = table.first();
    let val_bytes: Option<Vec<u8>> = row.get(1)?;
    let ttl_secs: Option<f64> = row.get(2)?;

    match val_bytes {
        Some(raw) => {
            let bytes = Bytes::from(raw);
            if let Some(c) = cache {
                let elapsed = started.elapsed();
                let rem = ttl_secs.map(|s| {
                    if s > 0.0 && s.is_finite() {
                        Duration::try_from_secs_f64(s)
                            .unwrap_or(Duration::MAX)
                            .saturating_sub(elapsed)
                    } else {
                        Duration::ZERO
                    }
                });
                c.insert(db, key.to_string(), bytes.clone(), rem);
            }
            Ok(Some(bytes))
        }
        None => Ok(None),
    }
}

#[derive(Clone, Copy)]
enum BitOverflow {
    Wrap,
    Sat,
    Fail,
}

fn bitfield_type(raw: &Bytes) -> Option<u8> {
    let text = std::str::from_utf8(raw).ok()?;
    let width = text.strip_prefix('u')?.parse::<u8>().ok()?;
    (1..=64).contains(&width).then_some(width)
}

fn bitfield_offset(raw: &Bytes, width: u8) -> Option<usize> {
    let text = std::str::from_utf8(raw).ok()?;
    let (value, relative) = if let Some(value) = text.strip_prefix('#') {
        (value.parse::<usize>().ok()?, true)
    } else {
        (text.parse::<usize>().ok()?, false)
    };
    if relative {
        value.checked_mul(width as usize)
    } else {
        Some(value)
    }
}

fn bitfield_read(data: &[u8], offset: usize, width: u8) -> u64 {
    let mut value = 0u64;
    for bit in 0..width as usize {
        let position = offset + bit;
        let byte = position / 8;
        let shift = 7 - position % 8;
        value = (value << 1) | u64::from(data.get(byte).copied().unwrap_or(0) >> shift & 1);
    }
    value
}

fn bitfield_write(data: &mut Vec<u8>, offset: usize, width: u8, value: u64) {
    let end = offset.saturating_add(width as usize);
    data.resize(data.len().max(end.div_ceil(8)), 0);
    for bit in 0..width as usize {
        let position = offset + bit;
        let byte = position / 8;
        let shift = 7 - position % 8;
        let mask = 1u8 << shift;
        if value & (1u64 << (width as usize - bit - 1)) != 0 {
            data[byte] |= mask;
        } else {
            data[byte] &= !mask;
        }
    }
}

pub fn cmd_bitfield(
    client: &mut SpiClient,
    plans: Option<&PreparedPlans>,
    cache: Option<&L1Cache>,
    db: i16,
    args: &[Bytes],
    read_only: bool,
) -> SpiResult<RespValue> {
    if args.len() < 4 {
        return Ok(RespValue::wrong_arity(if read_only {
            "bitfield_ro"
        } else {
            "bitfield"
        }));
    }
    let key = as_str(&args[1]);
    let mut data = get_from_db(client, plans, None, db, &key)?
        .map(|value| value.to_vec())
        .unwrap_or_default();
    let mut overflow = BitOverflow::Wrap;
    let mut changed = false;
    let mut output = Vec::new();
    let mut index = 2;

    while index < args.len() {
        let operation = as_str(&args[index]).to_ascii_uppercase();
        match operation.as_str() {
            "OVERFLOW" => {
                if index + 1 >= args.len() {
                    return Ok(RespValue::syntax_err());
                }
                overflow = match as_str(&args[index + 1]).to_ascii_uppercase().as_str() {
                    "WRAP" => BitOverflow::Wrap,
                    "SAT" => BitOverflow::Sat,
                    "FAIL" => BitOverflow::Fail,
                    _ => return Ok(RespValue::syntax_err()),
                };
                index += 2;
            }
            "GET" | "SET" | "INCRBY" => {
                if read_only && operation != "GET" {
                    return Ok(RespValue::err("ERR BITFIELD_RO only supports GET"));
                }
                let extra_args = if operation == "GET" { 2 } else { 3 };
                if index + extra_args >= args.len() {
                    return Ok(RespValue::syntax_err());
                }
                let width = match bitfield_type(&args[index + 1]) {
                    Some(width) => width,
                    None => return Ok(RespValue::err("ERR Invalid BITFIELD type")),
                };
                let offset = match bitfield_offset(&args[index + 2], width) {
                    Some(offset) => offset,
                    None => return Ok(RespValue::err("ERR Invalid BITFIELD offset")),
                };
                if (offset as u64).saturating_add(width as u64) > (1u64 << 32) {
                    return Ok(RespValue::err("ERR bit offset is out of range"));
                }
                let current = bitfield_read(&data, offset, width);
                match operation.as_str() {
                    "GET" => {
                        output.push(RespValue::Integer(current as i64));
                        index += 3;
                    }
                    "SET" => {
                        let value = match std::str::from_utf8(&args[index + 3])
                            .ok()
                            .and_then(|value| value.parse::<i128>().ok())
                        {
                            Some(value) => value as u64,
                            None => return Ok(RespValue::not_integer_err()),
                        };
                        output.push(RespValue::Integer(current as i64));
                        bitfield_write(&mut data, offset, width, value);
                        changed = true;
                        index += 4;
                    }
                    "INCRBY" => {
                        if index + 3 >= args.len() {
                            return Ok(RespValue::syntax_err());
                        }
                        let increment = match std::str::from_utf8(&args[index + 3])
                            .ok()
                            .and_then(|value| value.parse::<i64>().ok())
                        {
                            Some(value) => value as i128,
                            None => return Ok(RespValue::not_integer_err()),
                        };
                        let max = if width == 64 {
                            u64::MAX
                        } else {
                            (1u64 << width) - 1
                        };
                        let candidate = current as i128 + increment;
                        let value = if candidate < 0 || candidate > max as i128 {
                            match overflow {
                                BitOverflow::Wrap => {
                                    if width == 64 {
                                        candidate as u64
                                    } else {
                                        candidate.rem_euclid(1i128 << width) as u64
                                    }
                                }
                                BitOverflow::Sat => candidate.clamp(0, max as i128) as u64,
                                BitOverflow::Fail => {
                                    output.push(RespValue::Null);
                                    index += 4;
                                    continue;
                                }
                            }
                        } else {
                            candidate as u64
                        };
                        bitfield_write(&mut data, offset, width, value);
                        changed = true;
                        output.push(RespValue::Integer(value as i64));
                        index += 4;
                    }
                    _ => unreachable!(),
                }
            }
            _ => return Ok(RespValue::syntax_err()),
        }
    }

    if changed {
        match plans {
            Some(plans) => {
                client.update(
                    &plans.string_set_keep_ttl,
                    None,
                    &[
                        DatumWithOid::from(db),
                        DatumWithOid::from(key.clone()),
                        DatumWithOid::from(data.clone()),
                    ],
                )?;
            }
            None => {
                client.update(
                    SQL_STRING_SET_KEEP_TTL,
                    None,
                    &[
                        DatumWithOid::from(db),
                        DatumWithOid::from(key.clone()),
                        DatumWithOid::from(data.clone()),
                    ],
                )?;
            }
        }
        if let Some(cache) = cache {
            cache.invalidate(db, &key);
        }
    }
    Ok(RespValue::Array(output))
}

pub fn cmd_get(
    client: &SpiClient,
    plans: Option<&PreparedPlans>,
    cache: Option<&L1Cache>,
    db: i16,
    args: &[Bytes],
) -> SpiResult<RespValue> {
    if args.len() != 2 {
        return Ok(RespValue::wrong_arity("get"));
    }
    let key = as_str(&args[1]);
    if let Some(c) = cache {
        if let Some(val) = c.get(db, &key) {
            return Ok(RespValue::BulkString(val));
        }
    }
    match get_from_db(client, plans, cache, db, &key)? {
        Some(b) => Ok(RespValue::BulkString(b)),
        None => Ok(RespValue::Null),
    }
}

pub fn cmd_set(
    client: &mut SpiClient,
    plans: Option<&PreparedPlans>,
    cache: Option<&L1Cache>,
    db: i16,
    args: &[Bytes],
) -> SpiResult<RespValue> {
    if args.len() < 3 {
        return Ok(RespValue::wrong_arity("set"));
    }
    let key = as_str(&args[1]);
    let value = args[2].clone();

    let mut expiry = SetExpiry::None;
    let mut expiry_set = false;
    let mut cond = SetCondition::Always;
    let mut return_old = false;

    let mut i = 3;
    while i < args.len() {
        let opt = as_str(&args[i]).to_uppercase();
        match opt.as_str() {
            "NX" => {
                if cond == SetCondition::Xx {
                    return Ok(RespValue::syntax_err());
                }
                cond = SetCondition::Nx;
                i += 1;
            }
            "XX" => {
                if cond == SetCondition::Nx {
                    return Ok(RespValue::syntax_err());
                }
                cond = SetCondition::Xx;
                i += 1;
            }
            "GET" => {
                return_old = true;
                i += 1;
            }
            "KEEPTTL" => {
                if expiry_set {
                    return Ok(RespValue::syntax_err());
                }
                expiry = SetExpiry::KeepTtl;
                expiry_set = true;
                i += 1;
            }
            "EX" => {
                if expiry_set || i + 1 >= args.len() {
                    return Ok(RespValue::syntax_err());
                }
                let Some(secs) = parse_i64(&args[i + 1]) else {
                    return Ok(RespValue::not_integer_err());
                };
                if secs <= 0 {
                    return Ok(RespValue::err("ERR invalid expire time in 'set' command"));
                }
                let Some(ms) = secs.checked_mul(1000) else {
                    return Ok(RespValue::err("ERR invalid expire time in 'set' command"));
                };
                expiry = SetExpiry::Millis(ms);
                expiry_set = true;
                i += 2;
            }
            "PX" => {
                if expiry_set || i + 1 >= args.len() {
                    return Ok(RespValue::syntax_err());
                }
                let Some(ms) = parse_i64(&args[i + 1]) else {
                    return Ok(RespValue::not_integer_err());
                };
                if ms <= 0 {
                    return Ok(RespValue::err("ERR invalid expire time in 'set' command"));
                }
                expiry = SetExpiry::Millis(ms);
                expiry_set = true;
                i += 2;
            }
            "EXAT" => {
                if expiry_set || i + 1 >= args.len() {
                    return Ok(RespValue::syntax_err());
                }
                let Some(ts_secs) = parse_i64(&args[i + 1]) else {
                    return Ok(RespValue::not_integer_err());
                };
                if ts_secs <= 0 {
                    return Ok(RespValue::err("ERR invalid expire time in 'set' command"));
                }
                let target_ms = ts_secs.saturating_mul(1000);
                expiry = SetExpiry::Millis(target_ms - now_unix_ms());
                expiry_set = true;
                i += 2;
            }
            "PXAT" => {
                if expiry_set || i + 1 >= args.len() {
                    return Ok(RespValue::syntax_err());
                }
                let Some(ts_ms) = parse_i64(&args[i + 1]) else {
                    return Ok(RespValue::not_integer_err());
                };
                if ts_ms <= 0 {
                    return Ok(RespValue::err("ERR invalid expire time in 'set' command"));
                }
                expiry = SetExpiry::Millis(ts_ms - now_unix_ms());
                expiry_set = true;
                i += 2;
            }
            _ => return Ok(RespValue::syntax_err()),
        }
    }

    let existing = if return_old || cond != SetCondition::Always {
        get_from_db(client, plans, None, db, &key)?
    } else {
        None
    };

    if cond == SetCondition::Nx && existing.is_some() {
        return Ok(if return_old {
            existing
                .map(RespValue::BulkString)
                .unwrap_or(RespValue::Null)
        } else {
            RespValue::Null
        });
    }

    if cond == SetCondition::Xx && existing.is_none() {
        return Ok(RespValue::Null);
    }

    // Handle EXAT/PXAT already in the past: delete immediately
    if let SetExpiry::Millis(ms) = expiry {
        if ms <= 0 {
            client.update(
                "DELETE FROM pg_redis_strings WHERE db = $1 AND key = $2",
                None,
                &[DatumWithOid::from(db), DatumWithOid::from(key.clone())],
            )?;
            if let Some(c) = cache {
                c.invalidate(db, &key);
            }
            return Ok(if return_old {
                existing
                    .map(RespValue::BulkString)
                    .unwrap_or(RespValue::Null)
            } else {
                RespValue::ok()
            });
        }
    }

    write_string(client, plans, cache, db, &key, &value, expiry)?;

    if return_old {
        Ok(existing
            .map(RespValue::BulkString)
            .unwrap_or(RespValue::Null))
    } else {
        Ok(RespValue::ok())
    }
}

fn write_string(
    client: &mut SpiClient,
    plans: Option<&PreparedPlans>,
    cache: Option<&L1Cache>,
    db: i16,
    key: &str,
    value: &Bytes,
    expiry: SetExpiry,
) -> SpiResult<()> {
    let val_slice: &[u8] = value.as_ref();
    match expiry {
        SetExpiry::None => {
            match plans {
                Some(p) => {
                    client.update(
                        &p.string_set_no_ttl,
                        None,
                        &[
                            DatumWithOid::from(db),
                            DatumWithOid::from(key),
                            DatumWithOid::from(val_slice),
                        ],
                    )?;
                }
                None => {
                    client.update(
                        SQL_STRING_SET_NO_TTL,
                        None,
                        &[
                            DatumWithOid::from(db),
                            DatumWithOid::from(key),
                            DatumWithOid::from(val_slice),
                        ],
                    )?;
                }
            }
            if let Some(c) = cache {
                c.insert(db, key.to_string(), value.clone(), None);
            }
        }
        SetExpiry::Millis(ms) => {
            let started = Instant::now();
            match plans {
                Some(p) => {
                    client.update(
                        &p.string_set_with_ms,
                        None,
                        &[
                            DatumWithOid::from(db),
                            DatumWithOid::from(key),
                            DatumWithOid::from(val_slice),
                            DatumWithOid::from(ms),
                        ],
                    )?;
                }
                None => {
                    client.update(
                        SQL_STRING_SET_WITH_MS,
                        None,
                        &[
                            DatumWithOid::from(db),
                            DatumWithOid::from(key),
                            DatumWithOid::from(val_slice),
                            DatumWithOid::from(ms),
                        ],
                    )?;
                }
            }
            if let Some(c) = cache {
                let rem = Duration::from_millis(ms as u64).saturating_sub(started.elapsed());
                c.insert(db, key.to_string(), value.clone(), Some(rem));
            }
        }
        SetExpiry::KeepTtl => {
            match plans {
                Some(p) => {
                    client.update(
                        &p.string_set_keep_ttl,
                        None,
                        &[
                            DatumWithOid::from(db),
                            DatumWithOid::from(key),
                            DatumWithOid::from(val_slice),
                        ],
                    )?;
                }
                None => {
                    client.update(
                        SQL_STRING_SET_KEEP_TTL,
                        None,
                        &[
                            DatumWithOid::from(db),
                            DatumWithOid::from(key),
                            DatumWithOid::from(val_slice),
                        ],
                    )?;
                }
            }
            if let Some(c) = cache {
                c.invalidate(db, key);
            }
        }
    }
    Ok(())
}

pub fn cmd_setex(
    client: &mut SpiClient,
    plans: Option<&PreparedPlans>,
    cache: Option<&L1Cache>,
    db: i16,
    args: &[Bytes],
    millis: bool,
) -> SpiResult<RespValue> {
    let name = if millis { "psetex" } else { "setex" };
    if args.len() != 4 {
        return Ok(RespValue::wrong_arity(name));
    }
    let key = as_str(&args[1]);
    let Some(ttl_raw) = parse_i64(&args[2]) else {
        return Ok(RespValue::not_integer_err());
    };
    if ttl_raw <= 0 {
        return Ok(RespValue::err(format!(
            "ERR invalid expire time in '{name}' command"
        )));
    }
    let ms = if millis {
        ttl_raw
    } else {
        match ttl_raw.checked_mul(1000) {
            Some(v) => v,
            None => {
                return Ok(RespValue::err(format!(
                    "ERR invalid expire time in '{name}' command"
                )))
            }
        }
    };
    write_string(
        client,
        plans,
        cache,
        db,
        &key,
        &args[3],
        SetExpiry::Millis(ms),
    )?;
    Ok(RespValue::ok())
}

pub fn cmd_setnx(
    client: &mut SpiClient,
    plans: Option<&PreparedPlans>,
    cache: Option<&L1Cache>,
    db: i16,
    args: &[Bytes],
) -> SpiResult<RespValue> {
    if args.len() != 3 {
        return Ok(RespValue::wrong_arity("setnx"));
    }
    let key = as_str(&args[1]);
    if get_from_db(client, plans, None, db, &key)?.is_some() {
        return Ok(RespValue::Integer(0));
    }
    write_string(client, plans, cache, db, &key, &args[2], SetExpiry::None)?;
    Ok(RespValue::Integer(1))
}

pub fn cmd_getset(
    client: &mut SpiClient,
    plans: Option<&PreparedPlans>,
    cache: Option<&L1Cache>,
    db: i16,
    args: &[Bytes],
) -> SpiResult<RespValue> {
    if args.len() != 3 {
        return Ok(RespValue::wrong_arity("getset"));
    }
    let key = as_str(&args[1]);
    let old = get_from_db(client, plans, None, db, &key)?;
    write_string(client, plans, cache, db, &key, &args[2], SetExpiry::None)?;
    Ok(old.map(RespValue::BulkString).unwrap_or(RespValue::Null))
}

pub fn cmd_getdel(
    client: &mut SpiClient,
    plans: Option<&PreparedPlans>,
    cache: Option<&L1Cache>,
    db: i16,
    args: &[Bytes],
) -> SpiResult<RespValue> {
    if args.len() != 2 {
        return Ok(RespValue::wrong_arity("getdel"));
    }
    let key = as_str(&args[1]);
    let old = get_from_db(client, plans, None, db, &key)?;
    if old.is_some() {
        client.update(
            "DELETE FROM pg_redis_strings WHERE db = $1 AND key = $2",
            None,
            &[DatumWithOid::from(db), DatumWithOid::from(key.clone())],
        )?;
    }
    if let Some(c) = cache {
        c.invalidate(db, &key);
    }
    Ok(old.map(RespValue::BulkString).unwrap_or(RespValue::Null))
}

/// `GETEX key [EX seconds | PX milliseconds | EXAT unix-time-seconds | PXAT unix-time-milliseconds | PERSIST]`
pub fn cmd_getex(
    client: &mut SpiClient,
    plans: Option<&PreparedPlans>,
    cache: Option<&L1Cache>,
    db: i16,
    args: &[Bytes],
) -> SpiResult<RespValue> {
    if args.len() < 2 {
        return Ok(RespValue::wrong_arity("getex"));
    }
    let key = as_str(&args[1]);

    enum GetExAction {
        None,
        Persist,
        Millis(i64),
    }

    let mut action = GetExAction::None;
    let mut opt_set = false;
    let mut i = 2;
    while i < args.len() {
        if opt_set {
            return Ok(RespValue::syntax_err());
        }
        let opt = as_str(&args[i]).to_uppercase();
        match opt.as_str() {
            "PERSIST" => {
                action = GetExAction::Persist;
                opt_set = true;
                i += 1;
            }
            "EX" => {
                if i + 1 >= args.len() {
                    return Ok(RespValue::syntax_err());
                }
                let Some(secs) = parse_i64(&args[i + 1]) else {
                    return Ok(RespValue::not_integer_err());
                };
                if secs <= 0 {
                    return Ok(RespValue::err("ERR invalid expire time in 'getex' command"));
                }
                let Some(ms) = secs.checked_mul(1000) else {
                    return Ok(RespValue::err("ERR invalid expire time in 'getex' command"));
                };
                action = GetExAction::Millis(ms);
                opt_set = true;
                i += 2;
            }
            "PX" => {
                if i + 1 >= args.len() {
                    return Ok(RespValue::syntax_err());
                }
                let Some(ms) = parse_i64(&args[i + 1]) else {
                    return Ok(RespValue::not_integer_err());
                };
                if ms <= 0 {
                    return Ok(RespValue::err("ERR invalid expire time in 'getex' command"));
                }
                action = GetExAction::Millis(ms);
                opt_set = true;
                i += 2;
            }
            "EXAT" => {
                if i + 1 >= args.len() {
                    return Ok(RespValue::syntax_err());
                }
                let Some(ts_secs) = parse_i64(&args[i + 1]) else {
                    return Ok(RespValue::not_integer_err());
                };
                if ts_secs <= 0 {
                    return Ok(RespValue::err("ERR invalid expire time in 'getex' command"));
                }
                let target_ms = ts_secs.saturating_mul(1000);
                action = GetExAction::Millis(target_ms - now_unix_ms());
                opt_set = true;
                i += 2;
            }
            "PXAT" => {
                if i + 1 >= args.len() {
                    return Ok(RespValue::syntax_err());
                }
                let Some(ts_ms) = parse_i64(&args[i + 1]) else {
                    return Ok(RespValue::not_integer_err());
                };
                if ts_ms <= 0 {
                    return Ok(RespValue::err("ERR invalid expire time in 'getex' command"));
                }
                action = GetExAction::Millis(ts_ms - now_unix_ms());
                opt_set = true;
                i += 2;
            }
            _ => return Ok(RespValue::syntax_err()),
        }
    }

    let Some(val) = get_from_db(client, plans, None, db, &key)? else {
        return Ok(RespValue::Null);
    };

    match action {
        GetExAction::None => {}
        GetExAction::Persist => {
            client.update(
                "UPDATE pg_redis_strings SET expires_at = NULL WHERE db = $1 AND key = $2",
                None,
                &[DatumWithOid::from(db), DatumWithOid::from(key.clone())],
            )?;
            if let Some(c) = cache {
                c.insert(db, key, val.clone(), None);
            }
        }
        GetExAction::Millis(ms) => {
            if ms <= 0 {
                client.update(
                    "DELETE FROM pg_redis_strings WHERE db = $1 AND key = $2",
                    None,
                    &[DatumWithOid::from(db), DatumWithOid::from(key.clone())],
                )?;
                if let Some(c) = cache {
                    c.invalidate(db, &key);
                }
            } else {
                let started = Instant::now();
                client.update(
                    "UPDATE pg_redis_strings \
                     SET expires_at = NOW() + ($3 * INTERVAL '1 millisecond') \
                     WHERE db = $1 AND key = $2",
                    None,
                    &[
                        DatumWithOid::from(db),
                        DatumWithOid::from(key.clone()),
                        DatumWithOid::from(ms),
                    ],
                )?;
                if let Some(c) = cache {
                    let rem = Duration::from_millis(ms as u64).saturating_sub(started.elapsed());
                    c.insert(db, key, val.clone(), Some(rem));
                }
            }
        }
    }

    Ok(RespValue::BulkString(val))
}

pub fn cmd_mget(
    client: &SpiClient,
    plans: Option<&PreparedPlans>,
    cache: Option<&L1Cache>,
    db: i16,
    args: &[Bytes],
) -> SpiResult<RespValue> {
    if args.len() < 2 {
        return Ok(RespValue::wrong_arity("mget"));
    }
    let mut results = Vec::with_capacity(args.len() - 1);
    for arg in &args[1..] {
        let key = as_str(arg);
        if let Some(c) = cache {
            if let Some(val) = c.get(db, &key) {
                results.push(RespValue::BulkString(val));
                continue;
            }
        }
        match get_from_db(client, plans, cache, db, &key)? {
            Some(b) => results.push(RespValue::BulkString(b)),
            None => results.push(RespValue::Null),
        }
    }
    Ok(RespValue::Array(results))
}

pub fn cmd_mset(
    client: &mut SpiClient,
    plans: Option<&PreparedPlans>,
    cache: Option<&L1Cache>,
    db: i16,
    args: &[Bytes],
) -> SpiResult<RespValue> {
    if args.len() < 3 || !(args.len() - 1).is_multiple_of(2) {
        return Ok(RespValue::wrong_arity("mset"));
    }
    for pair in args[1..].as_chunks::<2>().0 {
        let key = as_str(&pair[0]);
        write_string(client, plans, cache, db, &key, &pair[1], SetExpiry::None)?;
    }
    Ok(RespValue::ok())
}

pub fn cmd_incrby(
    client: &mut SpiClient,
    plans: Option<&PreparedPlans>,
    cache: Option<&L1Cache>,
    db: i16,
    args: &[Bytes],
    delta_override: Option<i64>,
    negate: bool,
) -> SpiResult<RespValue> {
    let delta = match delta_override {
        Some(d) => d,
        None => {
            if args.len() != 3 {
                return Ok(RespValue::wrong_arity(if negate {
                    "decrby"
                } else {
                    "incrby"
                }));
            }
            let Some(d) = parse_i64(&args[2]) else {
                return Ok(RespValue::not_integer_err());
            };
            if negate {
                match d.checked_neg() {
                    Some(v) => v,
                    None => return Ok(RespValue::not_integer_err()),
                }
            } else {
                d
            }
        }
    };

    if delta_override.is_some() && args.len() != 2 {
        return Ok(RespValue::wrong_arity(if delta < 0 {
            "decr"
        } else {
            "incr"
        }));
    }

    let key = as_str(&args[1]);
    let current = match get_from_db(client, plans, None, db, &key)? {
        Some(raw) => match parse_i64(&raw) {
            Some(n) => n,
            None => return Ok(RespValue::not_integer_err()),
        },
        None => 0,
    };

    let Some(next) = current.checked_add(delta) else {
        return Ok(RespValue::err("ERR increment or decrement would overflow"));
    };

    let next_bytes = Bytes::from(next.to_string());
    write_string(
        client,
        plans,
        cache,
        db,
        &key,
        &next_bytes,
        SetExpiry::KeepTtl,
    )?;
    Ok(RespValue::Integer(next))
}

pub fn cmd_incrbyfloat(
    client: &mut SpiClient,
    plans: Option<&PreparedPlans>,
    cache: Option<&L1Cache>,
    db: i16,
    args: &[Bytes],
) -> SpiResult<RespValue> {
    if args.len() != 3 {
        return Ok(RespValue::wrong_arity("incrbyfloat"));
    }
    let Some(delta) = parse_f64(&args[2]) else {
        return Ok(RespValue::not_float_err());
    };
    let key = as_str(&args[1]);
    let current = match get_from_db(client, plans, None, db, &key)? {
        Some(raw) => match parse_f64(&raw) {
            Some(v) => v,
            None => return Ok(RespValue::not_float_err()),
        },
        None => 0.0,
    };
    let next = current + delta;
    if next.is_nan() || next.is_infinite() {
        return Ok(RespValue::err(
            "ERR increment would produce NaN or Infinity",
        ));
    }
    let formatted = format_score(next);
    let next_bytes = Bytes::from(formatted);
    write_string(
        client,
        plans,
        cache,
        db,
        &key,
        &next_bytes,
        SetExpiry::KeepTtl,
    )?;
    Ok(RespValue::BulkString(next_bytes))
}

pub fn cmd_append(
    client: &mut SpiClient,
    plans: Option<&PreparedPlans>,
    cache: Option<&L1Cache>,
    db: i16,
    args: &[Bytes],
) -> SpiResult<RespValue> {
    if args.len() != 3 {
        return Ok(RespValue::wrong_arity("append"));
    }
    let key = as_str(&args[1]);
    let mut combined = match get_from_db(client, plans, None, db, &key)? {
        Some(existing) => existing.to_vec(),
        None => Vec::new(),
    };
    combined.extend_from_slice(&args[2]);
    let new_len = combined.len() as i64;
    write_string(
        client,
        plans,
        cache,
        db,
        &key,
        &Bytes::from(combined),
        SetExpiry::KeepTtl,
    )?;
    Ok(RespValue::Integer(new_len))
}

pub fn cmd_strlen(
    client: &SpiClient,
    plans: Option<&PreparedPlans>,
    cache: Option<&L1Cache>,
    db: i16,
    args: &[Bytes],
) -> SpiResult<RespValue> {
    if args.len() != 2 {
        return Ok(RespValue::wrong_arity("strlen"));
    }
    let key = as_str(&args[1]);
    if let Some(c) = cache {
        if let Some(val) = c.get(db, &key) {
            return Ok(RespValue::Integer(val.len() as i64));
        }
    }
    let len = get_from_db(client, plans, cache, db, &key)?
        .map(|b| b.len() as i64)
        .unwrap_or(0);
    Ok(RespValue::Integer(len))
}
