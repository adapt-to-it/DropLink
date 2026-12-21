#!/usr/bin/env bash
# find-cert-path.sh — ispeziona il volume npm-letsencrypt alla ricerca del cert
# di ${DOMAIN:-share.droplnk.app} e stampa il path fullchain/privkey da usare
# nel mount del container droplink-relay.
#
# Uso: DOMAIN=share.droplnk.app bash deploy/find-cert-path.sh
# Richiede che docker-compose del relay stia girando o almeno che il volume
# `web-server_npm-letsencrypt` esista.

set -euo pipefail

DOMAIN="${DOMAIN:-share.droplnk.app}"
VOLUME="${VOLUME:-web-server_npm-letsencrypt}"

echo "== Ispezione volume $VOLUME per dominio $DOMAIN =="

if ! docker volume inspect "$VOLUME" >/dev/null 2>&1; then
  echo "ERR: volume '$VOLUME' non trovato. Prova VOLUME=<altro_nome> bash $0"
  docker volume ls | grep -i letsencrypt || true
  exit 1
fi

# Lancia alpine effimero per ispezionare il volume senza entrare in NPM.
docker run --rm -v "$VOLUME:/v:ro" alpine:3.20 sh -c '
  set -e
  echo "--- struttura top-level ---"
  ls -la /v | head -30
  echo
  echo "--- ricerca fullchain.pem ---"
  find /v -name "fullchain.pem" 2>/dev/null | head -20
  echo
  echo "--- ricerca *.pem con CN='"$DOMAIN"' ---"
  for pem in $(find /v -name "*.pem" 2>/dev/null); do
    if openssl x509 -in "$pem" -noout -subject 2>/dev/null | grep -q "'"$DOMAIN"'"; then
      echo "MATCH: $pem"
      openssl x509 -in "$pem" -noout -subject -issuer -dates 2>/dev/null | sed "s/^/  /"
    fi
  done
' 2>&1 || echo "(openssl non presente in alpine base — installiamolo)"

echo
echo "Se nessun match sopra, riesegui con openssl installato:"
echo "  docker run --rm -v $VOLUME:/v:ro alpine:3.20 sh -c 'apk add -q openssl && sh' # poi il loop"
echo
echo "== Attesi (certbot standard): /v/live/$DOMAIN/{fullchain,privkey}.pem =="
echo "== NPM talvolta usa: /v/npm-<N>.pem — in quel caso servono simlink nel sidecar =="
