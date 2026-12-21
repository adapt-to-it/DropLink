#!/usr/bin/env bash
# Richiede un certificato LAN con una CSR generata qui e verifica il DNS.
# Uso: test-cert.sh <url /api/cert> <server DNS> <porta DNS>
# Esempio LE staging: test-cert.sh https://share.droplnk.app/api/cert ns1.droplnk.net 53
# Si presenta come l'app di DROPLINK_DATA_DIR (default ~/.droplink): ne usa chiave e token del
# relay. Richiede OpenSSL 3.
set -euo pipefail
URL=$1 DNS=$2 PORT=$3
DIR=$(mktemp -d)
cd "$DIR"

# Prova di ammissione (docs/certificati-lan-via-relay.md).
DATA=${DROPLINK_DATA_DIR:-$HOME/.droplink}
HOST=$(sed -E 's#^https?://([^/]+).*#\1#' <<<"$URL" | tr -c 'A-Za-z0-9.\n-' _)
# `secret_key` è il seme ed25519 da 32 byte: gli serve l'intestazione PKCS#8.
{ printf '302e020100300506032b657004220420' | xxd -r -p; cat "$DATA/secret_key"; } | openssl pkey -inform DER -out node.pem
NODE=$(openssl pkey -in node.pem -pubout -outform DER | tail -c 32 | xxd -p -c 64)
auth() {  # <file chiave del certificato> → intestazione Authorization
  local fp; fp=$(openssl pkey -in "$1" -pubout -outform DER | openssl dgst -sha256 -r | cut -d' ' -f1)
  printf 'droplink-remote/2 lan-cert:%s' "$fp" > msg.tmp
  echo "authorization: DropLink $NODE $(cat "$DATA/relay_token_$HOST") $(openssl pkeyutl -sign -rawin -inkey node.pem -in msg.tmp | xxd -p -c 128)"
}

# Handshake: zona e slot arrivano dal relay, legati alla chiave.
handshake() {  # <file chiave> → stampa "zona slot"
  local spki; spki=$(openssl pkey -in "$1" -pubout -outform DER | base64 | tr -d '\n')
  curl -sSf -H "$(auth "$1")" -H 'content-type: application/json' --data "{\"spki\":\"$spki\"}" "$URL/handshake" \
    | python3 -c 'import sys,json;r=json.load(sys.stdin);print(r["zone"],r["slot"])'
}
csr() {  # <file chiave> <san> <file json>
  openssl req -new -key "$1" -subj "/" -addext "subjectAltName=DNS:$2" -out csr.tmp 2>/dev/null
  python3 -c 'import json,sys;print(json.dumps({"csr":open("csr.tmp").read()}))' > "$3"
}
openssl ecparam -name prime256v1 -genkey -noout -out key.pem
openssl ecparam -name prime256v1 -genkey -noout -out other.pem
CODE=$(curl -s -o /dev/null -w '%{http_code}' -H "$(auth other.pem)" -H 'content-type: application/json' \
  --data "{\"spki\":\"$(openssl pkey -in key.pem -pubout -outform DER | base64 | tr -d '\n')\"}" "$URL/handshake")
[ "$CODE" = 401 ] || { echo "prova per un'altra chiave: HTTP $CODE"; exit 1; }
echo "prova per un'altra chiave: 401 ok"
read -r ZONE SLOT < <(handshake key.pem)
read -r _ SLOT2 < <(handshake key.pem)
echo "zone: $ZONE slot: $SLOT"; [ "$SLOT" = "$SLOT2" ] && echo "handshake idempotente: ok"
read -r _ OTHER < <(handshake other.pem)
[ "$OTHER" != "$SLOT" ] && echo "altra chiave, altro slot: $OTHER"

# Un'altra chiave chiede il nostro slot: 409 con il suo slot. Zona diversa: 409 con la zona giusta.
expect409() {  # <file json> <slot atteso> <file chiave>
  local code; code=$(curl -sS -o r409.json -w '%{http_code}' -H "$(auth "$3")" -H 'content-type: application/json' --data @"$1" "$URL")
  python3 -c "import json;r=json.load(open('r409.json'));assert '$code'=='409' and r=={'zone':'$ZONE','slot':'$2'},('$code',r)"
}
csr other.pem "*.$SLOT.$ZONE" steal.json; expect409 steal.json "$OTHER" other.pem; echo "slot di un'altra chiave: 409 ok"
csr key.pem "*.$SLOT.old.invalid" old.json; expect409 old.json "$SLOT" key.pem; echo "zona diversa: 409 ok"

csr key.pem "*.$SLOT.$ZONE" body.json
ID=$SLOT
curl -sS -o resp.json -w '%{http_code}\n' -H "$(auth key.pem)" -H 'content-type: application/json' --data @body.json "$URL" | tee code
[ "$(cat code)" = 200 ] || { cat resp.json; exit 1; }
python3 -c 'import json;r=json.load(open("resp.json"));print("not_after:",r["not_after"],"zone:",r["zone"]);open("chain.pem","w").write(r["chain_pem"])'
openssl x509 -in chain.pem -noout -subject -issuer -ext subjectAltName

dig() { command dig +short -p "$PORT" @"$DNS" "$@"; }
A=$(dig A "192-168-1-49.$ID.$ZONE")
echo "A 192-168-1-49 → $A"; [ "$A" = 192.168.1.49 ]
RC=$(command dig -p "$PORT" @"$DNS" A "8-8-8-8.$ID.$ZONE" | grep -o 'status: [A-Z]*')
echo "A 8-8-8-8 → $RC"; [ "$RC" = "status: NXDOMAIN" ]
CAA=$(dig CAA "$ZONE")
echo "CAA $ZONE → $CAA"; grep -q 'validationmethods=dns-01' <<<"$CAA"

# Seconda richiesta con la stessa CSR: con più di un terzo della durata torna il certificato in cache.
curl -sS -H "$(auth key.pem)" -H 'content-type: application/json' --data @body.json "$URL" > resp2.json
python3 - <<'PY'
import json, datetime as d
r1, r2 = json.load(open("resp.json")), json.load(open("resp2.json"))
left = d.datetime.fromisoformat(r1["not_after"].replace("Z", "+00:00")) - d.datetime.now(d.timezone.utc)
assert r1["chain_pem"] == r2["chain_pem"], "cache non riusata"
print(f"cache: riusata (validità residua {left.total_seconds() / 86400:.1f} giorni)")
PY
echo "OK ($DIR)"
