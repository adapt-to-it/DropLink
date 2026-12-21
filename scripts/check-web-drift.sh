#!/usr/bin/env bash
# check-web-drift.sh — guardia anti-drift tra le due UI web di DropLink (WIN-06).
#
# web/            → UI LAN servita dal core (axum)
# web-server/web/ → UI del relay (share.droplnk.app)
#
# Le due UI sono separate by design ma condividono:
#   - i valori delle chiavi i18n COMUNI (le chiavi presenti su un solo lato
#     sono legittime, specifiche di pagina — non vengono confrontate)
#   - alcuni moduli JS copiati 1:1 (lista SHARED_JS qui sotto)
#
# NON confrontati (divergenti by design): i18n.js (bootstrap server-side sul
# relay vs fetch client-side su LAN), file-icons.js (path icone + mount API),
# style.css (path font + media query responsive relay-only).
#
# Uso:   scripts/check-web-drift.sh   (dalla root del repo)
# Exit:  0 = allineati (o checkout sparse senza entrambe le directory → skip)
#        1 = divergenze trovate (elenco su stdout)

set -euo pipefail
cd "$(dirname "$0")/.."

LAN_DIR="web"
REL_DIR="web-server/web"
LOCALES=(ar de el en es fr it ru zh)
SHARED_JS=(download-anim.js how-it-works.js name-marquee.js)

if [[ ! -d "$LAN_DIR" || ! -d "$REL_DIR" ]]; then
  echo "check-web-drift: skip ($LAN_DIR e/o $REL_DIR assenti — checkout sparse)"
  exit 0
fi

fail=0

# --- i18n: valori delle chiavi comuni ---
for loc in "${LOCALES[@]}"; do
  out=$(python3 - "$LAN_DIR/i18n/$loc.json" "$REL_DIR/i18n/$loc.json" <<'EOF'
import json, sys
lan = json.load(open(sys.argv[1]))
rel = json.load(open(sys.argv[2]))
for k in sorted(set(lan) & set(rel)):
    if lan[k] != rel[k]:
        print(f"  {k}\n    LAN:   {lan[k]}\n    RELAY: {rel[k]}")
EOF
  )
  if [[ -n "$out" ]]; then
    echo "DRIFT i18n/$loc.json:"
    echo "$out"
    fail=1
  fi
done

# --- JS condivisi: copie byte-identical ---
for js in "${SHARED_JS[@]}"; do
  lan_js="$LAN_DIR/js/$js"
  rel_js="$REL_DIR/static/js/$js"
  if [[ ! -f "$lan_js" && ! -f "$rel_js" ]]; then
    # non ancora presente su nessun lato (es. branch senza la feature): non è drift
    continue
  fi
  if [[ ! -f "$lan_js" || ! -f "$rel_js" ]]; then
    echo "DRIFT js: $js presente su un solo lato ($lan_js vs $rel_js)"
    fail=1
  elif ! cmp -s "$lan_js" "$rel_js"; then
    echo "DRIFT js: $lan_js != $rel_js"
    fail=1
  fi
done

if [[ $fail -eq 0 ]]; then
  echo "check-web-drift: OK — i18n e JS condivisi allineati"
fi
exit $fail
