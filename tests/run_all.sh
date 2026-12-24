#!/usr/bin/env bash
# All tests against temporary PostgreSQL servers. Start it with "just test" in the dev shell.
# run_all.sh [word ...]: only the steps with one of these words in the name.
cd "$(dirname "$0")/.." || exit 1
root=$PWD

RUN="$(mktemp -d "${TMPDIR:-/tmp}/pg2redis-run.XXXXXX")"
trap 'chmod -R u+w "$RUN" && rm -rf "$RUN"' EXIT
if [ -z "${PG_BIN:-}" ]; then
  nix build .#postgresql -o "$RUN/postgresql" || exit 1
  PG_BIN="$RUN/postgresql/bin"
fi
export PG_BIN

# The clients write into their folders, so they get a copy.
cp -R tests/clients "$RUN/clients"
export NODE_CLIENTS="$RUN/clients" npm_config_fund=false npm_config_audit=false
export GEM_HOME="$RUN/gems" GOPATH="$RUN/go" GRADLE_USER_HOME="$RUN/gradle"

words=("$@")
failed=()
passed=0

selected() {
  local word
  [ "${#words[@]}" -eq 0 ] && return 0
  for word in "${words[@]}"; do
    [[ "$1" == *"$word"* ]] && return 0
  done
  return 1
}

step() {
  local name=$1
  shift
  selected "$name" || return 0
  echo "==> $name"
  if "$@"; then
    passed=$((passed + 1))
  else
    failed+=("$name")
    echo "FAIL: $name" >&2
  fi
}

# with_server <directory in tests/clients> <command ...>: one client against a new server
with_server() (
  . "$root/tests/lib.sh"
  start_server
  wait_ping
  sql "CREATE EXTENSION pg_redis_core" 2> /dev/null || fail "CREATE EXTENSION"
  export REDIS_ADDR="127.0.0.1:$REDIS_PORT"
  cd "$NODE_CLIENTS/$1" || exit 1
  shift
  "$@"
)

quiet() {
  "$@" > "$RUN/quiet.log" 2>&1 && return 0
  tail -n 20 "$RUN/quiet.log" >&2
  return 1
}

sidekiq() {
  quiet gem install --no-document sidekiq:8.1.7 sidekiq-cron:2.4.0 sidekiq-limit_fetch:4.4.1 redis:4.8.1 || return 1
  ruby kiq.rb "$REDIS_PORT"
}

step "server" bash tests/test_server.sh
step "cache" bash tests/test_cache.sh
step "raw protocol" with_server . bash "$root/tests/raw_resp_test.sh"
if selected "node security tls pubsub databases bullmq audit"; then
  for client in bullmq pubsub; do
    quiet npm ci --ignore-scripts --prefix "$NODE_CLIENTS/$client" || failed+=("npm ci $client")
  done
fi
step "node security" bash tests/test_security.sh
step "node tls" bash tests/test_tls.sh
step "node pubsub" with_server pubsub node test_pubsub.mjs
step "node databases" with_server pubsub node test_multidb.mjs
step "node bullmq" with_server bullmq node test_bullmq.mjs
step "node audit" with_server bullmq env REJECT_UTF8=1 node test_audit.mjs
step "ruby sidekiq" with_server sidekiq sidekiq
step "python" with_server python python -m pytest -q
step "go" with_server go go run .
step "kotlin" with_server kotlin gradle --no-daemon -q run

echo
if [ "${#failed[@]}" -gt 0 ]; then
  printf 'FAILED: %s\n' "${failed[@]}" >&2
  exit 1
fi
if [ "$passed" -eq 0 ]; then
  echo "no step has one of these words: ${words[*]}" >&2
  exit 1
fi
echo "ALL $passed STEPS PASSED"
