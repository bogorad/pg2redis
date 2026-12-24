#!/usr/bin/env bash
# Functions for the tests: a temporary PostgreSQL with pg2redis on free ports.
# PG_BIN is the bin directory of a PostgreSQL that has the extension.

PG_BIN="${PG_BIN:?set PG_BIN, or start the tests with just test}"
WORK="$(mktemp -d "${TMPDIR:-/tmp}/pg2redis.XXXXXX")"
export PGHOST="$WORK" PGUSER=postgres PGDATABASE=postgres PGPORT REDIS_PORT
export REDIS_HOST=127.0.0.1

free_port() {
  local port=$1
  while nc -z 127.0.0.1 "$port" 2> /dev/null; do
    port=$((port + 1))
  done
  echo "$port"
}

PGPORT="$(free_port 35432)"
REDIS_PORT="$(free_port 36379)"

fail() {
  echo "FAIL: $*" >&2
  [ -f "$WORK/log" ] && tail -n 20 "$WORK/log" >&2
  exit 1
}

expect() {
  [ "$1" = "$2" ] || fail "line ${BASH_LINENO[0]}: expected <$2>, got <$1>"
}

redis() { valkey-cli -h 127.0.0.1 -p "$REDIS_PORT" --raw "$@"; }
sql() { "$PG_BIN/psql" -XqAt -v ON_ERROR_STOP=1 -c "$1"; }
metric() { redis INFO | tr -d '\r' | awk -F: -v k="$1" '$1 == k { print $2 }'; }
worker_pid() { sql "SELECT pid FROM pg_stat_activity WHERE backend_type LIKE '%RESP%'" 2> /dev/null; }
pg() { "$PG_BIN/pg_ctl" -D "$WORK/data" -l "$WORK/log" -w "$@" > /dev/null; }

wait_ping() {
  local _
  for _ in $(seq 100); do
    [ "$(redis PING 2> /dev/null)" = PONG ] && return 0
    sleep 0.1
  done
  fail "no answer to PING on port $REDIS_PORT"
}

# init_server [line for postgresql.conf ...]: make a new cluster, do not start it
init_server() {
  [ -f "$WORK/data/postmaster.pid" ] && pg stop -m immediate
  rm -rf "$WORK/data"
  "$PG_BIN/initdb" -D "$WORK/data" -U postgres -A trust --locale=C.UTF-8 > /dev/null || fail initdb
  {
    echo "listen_addresses = ''"
    echo "unix_socket_directories = '$WORK'"
    echo "port = $PGPORT"
    echo "shared_preload_libraries = 'pg_redis_core'"
    echo "pg_redis.port = $REDIS_PORT"
    printf '%s\n' "$@"
  } >> "$WORK/data/postgresql.conf"
}

start_server() {
  init_server "$@"
  pg start || fail "PostgreSQL does not start"
}

cleanup() {
  [ -f "$WORK/data/postmaster.pid" ] && pg stop -m immediate
  rm -rf "$WORK"
}
trap cleanup EXIT
trap 'exit 130' INT TERM HUP
