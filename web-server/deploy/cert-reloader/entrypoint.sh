#!/bin/sh
# cert-reloader — watcha il cert Let's Encrypt e chiama l'endpoint interno
# /_internal/reload-cert del relay quando cambia. Debounce 10s per evitare
# tempeste di reload durante un rinnovo (NPM scrive più file in sequenza).
#
# Env:
#   WATCH_PATH          percorso al fullchain (follow-symlink se necessario)
#   RELOAD_URL          http://droplink-relay:8081/_internal/reload-cert
#   RELOAD_CERT_TOKEN   shared secret — deve coincidere con quello del relay
#   DEBOUNCE_SECS       default 10

set -eu

: "${WATCH_PATH:?WATCH_PATH required}"
: "${RELOAD_URL:?RELOAD_URL required}"
: "${RELOAD_CERT_TOKEN:?RELOAD_CERT_TOKEN required}"
DEBOUNCE_SECS="${DEBOUNCE_SECS:-10}"

echo "[cert-reloader] watching $WATCH_PATH, will call $RELOAD_URL with debounce ${DEBOUNCE_SECS}s"

trigger_reload() {
  # Segue symlink (Let's Encrypt archive/live pattern).
  sleep "$DEBOUNCE_SECS"
  echo "[cert-reloader] triggering reload"
  http_code=$(curl -s -o /tmp/resp -w "%{http_code}" \
    -X POST \
    -H "Authorization: Bearer ${RELOAD_CERT_TOKEN}" \
    --connect-timeout 5 --max-time 15 \
    "$RELOAD_URL" || echo "000")
  body=$(cat /tmp/resp 2>/dev/null || echo "")
  if [ "$http_code" = "200" ]; then
    echo "[cert-reloader] OK (200): $body"
  else
    echo "[cert-reloader] FAILED ($http_code): $body" >&2
  fi
}

# Attende che il file esista (utile al primo boot se NPM non ha ancora emesso il cert)
while [ ! -e "$WATCH_PATH" ] && [ ! -L "$WATCH_PATH" ]; do
  echo "[cert-reloader] $WATCH_PATH not present yet, retry in 30s"
  sleep 30
done

# Watch della directory: Let's Encrypt rinomina i file (move), inotify sul file
# diretto perderebbe il watch dopo il rename. Watchiamo la dir parent e filtriamo.
WATCH_DIR=$(dirname "$WATCH_PATH")
WATCH_BASE=$(basename "$WATCH_PATH")

# Una reload iniziale al boot per allineare stato (il relay ha già caricato al boot,
# ma questo copre il caso di riavvio a cert scaduto e rinnovato nel frattempo).
trigger_reload || true

inotifywait -m -e close_write -e moved_to -e create --format '%f' "$WATCH_DIR" | \
while read -r fname; do
  case "$fname" in
    "$WATCH_BASE"|fullchain.pem|privkey.pem|cert.pem|chain.pem)
      echo "[cert-reloader] change detected: $WATCH_DIR/$fname"
      trigger_reload &
      ;;
  esac
done
