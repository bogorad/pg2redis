#!/usr/bin/env bash
# Start, stop, crash and the mode of the tables.
. "$(dirname "$0")/lib.sh"

unlogged="SELECT count(*) FROM pg_class WHERE relname LIKE 'pg_redis%' AND relkind = 'r' AND relpersistence = 'u'"

echo "The port is in use at the start"
nc -l 127.0.0.1 "$REDIS_PORT" > /dev/null &
blocker=$!
sleep 0.3
start_server
sleep 7
grep -q "failed to bind" "$WORK/log" || fail "the port was not in use"
expect "$(sql 'SELECT 1')" 1
kill "$blocker" 2> /dev/null
wait "$blocker" 2> /dev/null
wait_ping

echo "Defaults"
expect "$(sql "$unlogged")" 7
expect "$(sql 'SHOW pg_redis.bind_address')" 127.0.0.1
expect "$(sql 'SHOW pg_redis.lua_time_limit_ms')" 300000

echo "A normal restart keeps the data"
expect "$(redis SET key value)" OK
pg restart -m fast || fail restart
wait_ping
expect "$(redis GET key)" value

echo "SIGTERM of the worker keeps the data"
kill "$(worker_pid)"
sleep 1
wait_ping
expect "$(redis GET key)" value

echo "A crash of the worker empties the tables and the service comes back"
kill -9 "$(worker_pid)"
sleep 1
wait_ping
expect "$(redis DBSIZE)" 0
expect "$(redis SET key again)" OK

echo "The worker ends when the postmaster is gone"
worker="$(worker_pid)"
kill -9 "$(head -n 1 "$WORK/data/postmaster.pid")"
sleep 2
kill -0 "$worker" 2> /dev/null && fail "the worker still runs"
pg start || fail "start after the crash"
wait_ping

echo "Logged tables stay logged when the setting changes"
start_server "pg_redis.unlogged = off"
wait_ping
expect "$(sql "$unlogged")" 0
expect "$(redis SET kept value)" OK
echo "pg_redis.unlogged = on" >> "$WORK/data/postgresql.conf"
pg restart -m fast || fail restart
wait_ping
expect "$(sql "$unlogged")" 0
kill -9 "$(worker_pid)"
sleep 1
wait_ping
expect "$(redis GET kept)" value

echo "Port 0 disables the listener"
start_server "pg_redis.port = 0"
sleep 1
expect "$(worker_pid)" ""
expect "$(sql 'SELECT 1')" 1

echo "CREATE EXTENSION and the SQL function"
start_server "pg_redis.port = 0"
sql "CREATE EXTENSION pg_redis_core" || fail "CREATE EXTENSION"
expect "$(sql "$unlogged")" 7
expect "$(sql "SELECT redis_dispatcher('ZADD', 'z', '1', 'member')" | tr -d '\r')" ":1"
expect "$(sql "SELECT redis_dispatcher('SADD', 's', 'member', NULL)" | tr -d '\r')" ":1"
indexes="SELECT string_agg(indexdef, E'\n' ORDER BY indexdef) FROM pg_indexes WHERE tablename LIKE 'pg_redis%'"
from_extension="$(sql "$indexes")"
start_server
wait_ping
expect "$(sql "$indexes")" "$from_extension"

echo "CREATE EXTENSION after the worker made its tables"
expect "$(redis SET adopted value)" OK
sql "CREATE EXTENSION pg_redis_core" || fail "CREATE EXTENSION with existing tables"
expect "$(redis GET adopted)" value
expect "$(sql 'SELECT pg_redis_set_unlogged(false)')" t
expect "$(sql "$unlogged")" 0
expect "$(redis GET adopted)" value

echo "PASS: server"
