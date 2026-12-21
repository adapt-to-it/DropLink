#!/usr/bin/env bash
# Test end-to-end di lan-cert contro Pebble in locale.
set -euo pipefail
cd "$(dirname "$0")"
mkdir -p ca
docker rm -f lan-cert-pebble-ca >/dev/null 2>&1 || true
docker create --name lan-cert-pebble-ca ghcr.io/letsencrypt/pebble:latest >/dev/null
docker cp lan-cert-pebble-ca:/test/certs/pebble.minica.pem ca/ && docker rm lan-cert-pebble-ca >/dev/null
# Relay finto: la sua chiave firma il token di un'app ammessa, salvato come lo salva l'app.
export DROPLINK_DATA_DIR RELAY_NODE_ID
DROPLINK_DATA_DIR=$(mktemp -d)
pub() { openssl pkey -in "$1" -pubout -outform DER | tail -c 32 | xxd -p -c 64; }
openssl genpkey -algorithm ed25519 -out "$DROPLINK_DATA_DIR/relay.pem"
openssl genpkey -algorithm ed25519 -out "$DROPLINK_DATA_DIR/node.pem"
openssl pkey -in "$DROPLINK_DATA_DIR/node.pem" -outform DER | tail -c 32 > "$DROPLINK_DATA_DIR/secret_key"
RELAY_NODE_ID=$(pub "$DROPLINK_DATA_DIR/relay.pem")
printf 'droplink-remote/2 derp:%s:0' "$(pub "$DROPLINK_DATA_DIR/node.pem")" > "$DROPLINK_DATA_DIR/msg"
printf '0.%s' "$(openssl pkeyutl -sign -rawin -inkey "$DROPLINK_DATA_DIR/relay.pem" -in "$DROPLINK_DATA_DIR/msg" | xxd -p -c 128)" \
  > "$DROPLINK_DATA_DIR/relay_token_127.0.0.1_8090"
docker compose up -d --build
trap 'docker compose logs lan-cert | tail -20; docker compose down -v' EXIT
for _ in $(seq 30); do curl -s -o /dev/null http://127.0.0.1:8090/ && break; sleep 1; done
./test-cert.sh http://127.0.0.1:8090/api/cert 127.0.0.1 5300
# Hardening e stato persistente nel container.
docker compose exec -T lan-cert sh -c 'id -u; touch /probe 2>/dev/null && echo "rootfs scrivibile" || echo "rootfs in sola lettura"; ls -l /data; cat /data/audit.log'
