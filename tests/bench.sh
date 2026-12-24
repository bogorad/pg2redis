#!/usr/bin/env bash
# The same benchmark for pg2redis and Valkey: 16 clients, 64-byte values.
cd "$(dirname "$0")/.." || exit 1
if [ -z "${PG_BIN:-}" ]; then
  PG_BIN="$(nix build --no-link --print-out-paths .#postgresql)/bin" || exit 1
fi
. tests/lib.sh
bench() { valkey-benchmark -h 127.0.0.1 -p "$REDIS_PORT" -n 40000 -c 16 -d 64 -r 100000 -t set,get,incr,hset,sadd -q; }

start_server
wait_ping
echo "pg2redis"
bench
pg stop -m fast

REDIS_PORT="$(free_port 36379)"
valkey-server --port "$REDIS_PORT" --bind 127.0.0.1 --save '' --appendonly no --dir "$WORK" > /dev/null &
valkey=$!
wait_ping
echo "Valkey"
bench
kill "$valkey"
