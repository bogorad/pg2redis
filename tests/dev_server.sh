#!/usr/bin/env bash
# A temporary server until Ctrl-C.
cd "$(dirname "$0")/.." || exit 1
if [ -z "${PG_BIN:-}" ]; then
  PG_BIN="$(nix build --no-link --print-out-paths .#postgresql)/bin" || exit 1
fi
. tests/lib.sh
start_server
wait_ping
echo "Redis:      valkey-cli -p $REDIS_PORT"
echo "PostgreSQL: $PG_BIN/psql -h $WORK -p $PGPORT -U postgres"
tail -f --pid=$$ "$WORK/log" &
wait $!
