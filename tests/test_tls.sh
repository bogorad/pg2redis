#!/usr/bin/env bash
# TLS: next to the plain port, alone with client certificates, and a new certificate without a restart.
. "$(dirname "$0")/lib.sh"

export CERT_DIR="$WORK/certs" REDIS_PASS=test-password REDISCLI_AUTH=test-password
export REDIS_HOST=localhost REDIS_PLAIN_PORT="$REDIS_PORT" REDIS_TLS_PORT
REDIS_TLS_PORT="$(free_port 36443)"
mkdir -p "$CERT_DIR"
cd "$CERT_DIR" || exit 1

# cert <file> <serial> <usage>
cert() {
  printf '%s\n' "basicConstraints=CA:FALSE" "keyUsage=digitalSignature,keyEncipherment" \
    "extendedKeyUsage=$3" "subjectAltName=DNS:localhost,IP:127.0.0.1" > "$1.ext"
  openssl req -newkey rsa:2048 -nodes -subj "/CN=$1" -keyout "$1.key" -out "$1.csr" 2> /dev/null &&
    openssl x509 -req -in "$1.csr" -CA ca.crt -CAkey ca.key -set_serial "$2" -days 2 \
      -extfile "$1.ext" -out "$1.crt" 2> /dev/null || fail "certificate $1"
}
openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj "/CN=test-ca" -keyout ca.key -out ca.crt 2> /dev/null ||
  fail "certificate of the CA"
cert server 0x1001 serverAuth
cert server_v2 0x2002 serverAuth
cert client 0x3003 clientAuth

tls=("pg_redis.tls_port = $REDIS_TLS_PORT" "pg_redis.tls_cert_file = '$CERT_DIR/server.crt'"
  "pg_redis.tls_key_file = '$CERT_DIR/server.key'" "pg_redis.requirepass = '$REDIS_PASS'")

wait_tls() {
  local _
  for _ in $(seq 100); do
    [ "$(valkey-cli --tls --cacert ca.crt "$@" -h localhost -p "$REDIS_TLS_PORT" PING 2> /dev/null)" = PONG ] && return 0
    sleep 0.1
  done
  fail "no answer on the TLS port"
}
run() { (cd "${NODE_CLIENTS:?set NODE_CLIENTS}/pubsub" && TLS_TEST_MODE="$1" node test_tls.mjs) || fail "test_tls.mjs $1"; }
serial() { run serial | awk -F= '/^SERVER_CERT_SERIAL=/ {print $2}'; }

start_server "${tls[@]}"
wait_tls
run dual

start_server "${tls[@]}" "pg_redis.port = 0" "pg_redis.tls_ca_cert_file = '$CERT_DIR/ca.crt'" \
  "pg_redis.tls_auth_clients = 'yes'"
wait_tls --cert client.crt --key client.key
run mtls

before="$(serial)"
cp server_v2.crt server.crt
cp server_v2.key server.key
expect "$(sql 'SELECT pg_reload_conf()')" t
sleep 1
after="$(serial)"
[ -n "$before" ] && [ -n "$after" ] && [ "$before" != "$after" ] || fail "the certificate did not change: $before, $after"
echo "PASS: TLS"
