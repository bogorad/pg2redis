#!/usr/bin/env bash
# Password, script time limit, number of clients and size of a request.
. "$(dirname "$0")/lib.sh"

export REDIS_PASS=test-password
start_server "pg_redis.requirepass = '$REDIS_PASS'" "pg_redis.lua_time_limit_ms = 300" \
  "pg_redis.max_clients = 4" "pg_redis.max_frame_bytes = 16384"
export REDISCLI_AUTH="$REDIS_PASS"
wait_ping
unset REDISCLI_AUTH
cd "${NODE_CLIENTS:?set NODE_CLIENTS}/pubsub" || exit 1
node test_security.mjs || fail "test_security.mjs"
echo "PASS: security"
