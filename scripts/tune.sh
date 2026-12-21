#!/usr/bin/env bash
# Tuning e benchmark di rete tra due core con la feature dev-tuning.
#
#   tune.sh get [host]                 parametri correnti (default: Mac)
#   tune.sh set '<json>' [host...]     modifica parziale (default: Mac e Windows)
#   tune.sh reset [host...]            torna ai default
#   tune.sh bench <ricevente> <mittente> quic|http <MB> [null|disk] [streams] [MB/s max]
#   tune.sh sendstats <mittente>         statistiche QUIC dell'ultima connessione accettata
#   tune.sh matrix [MB] [null|disk]    QUIC e HTTP nei due versi, in tabella
#
# Token: DL_TOKEN, uguale a DROPLINK_DEV_TOKEN dei due core (obbligatorio).
# Host: DL_MAC (default IP di en0) e DL_WIN (obbligatorio), porta 7878.
set -euo pipefail

MAC="${DL_MAC:-$(ipconfig getifaddr en0 2>/dev/null || echo 127.0.0.1)}"
WIN="${DL_WIN:?imposta DL_WIN}"
PORT=7878
hosts() { if [ $# -gt 0 ]; then echo "$@"; else echo "$MAC $WIN"; fi; }
TOKEN="${DL_TOKEN:?imposta DL_TOKEN}"
api() { curl -sS --max-time "${3:-600}" -H 'Content-Type: application/json' -H "X-Dev-Token: $TOKEN" "${@:4}" "http://$1:$PORT/api/dev/$2"; }

bench() {
  api "$1" bench 600 -X POST -d "{\"peer_ip\":\"$2\",\"mode\":\"$3\",\"size_mb\":$4,\"sink\":\"${5:-null}\",\"streams\":${6:-1},\"rate_mbps\":${7:-0}}"
}

case "${1:-}" in
  get)   api "${2:-$MAC}" tuning 10 ;;
  set)   json="$2"; shift 2; for h in $(hosts "$@"); do echo "== $h"; api "$h" tuning 10 -X PUT -d "$json"; echo; done ;;
  reset) shift; for h in $(hosts "$@"); do
           defaults=$(api "$h" tuning 10 | python3 -c 'import json,sys; print(json.dumps({k: None for k in json.load(sys.stdin)}))')
           echo "== $h"; api "$h" tuning 10 -X PUT -d "$defaults"; echo; done ;;
  bench) bench "$2" "$3" "$4" "$5" "${6:-null}" "${7:-1}" "${8:-0}"; echo ;;
  sendstats) api "$2" send-stats 10; echo ;;
  matrix)
    mb="${2:-500}"; sink="${3:-null}"
    printf '%-12s %-5s %8s %8s %8s %6s %5s  %s\n' verso modo MB/s rtt_ms cwnd_KB persi cong errore
    for dir in "$WIN>$MAC" "$MAC>$WIN"; do
      src="${dir%>*}"; dst="${dir#*>}"; label=$([ "$src" = "$WIN" ] && echo "Win→Mac" || echo "Mac→Win")
      for mode in quic http; do
        bench "$dst" "$src" "$mode" "$mb" "$sink" | python3 -c '
import json,sys
r=json.load(sys.stdin); f=lambda k,d="-": d if r.get(k) is None else r[k]
print("%-12s %-5s %8.1f %8s %8s %6s %5s  %s" % (sys.argv[1], sys.argv[2], r["mbps"], f("rtt_ms"), f("cwnd_kb"), f("lost_packets"), f("congestion_events"), f("error","")))' "$label" "$mode"
      done
    done ;;
  *) sed -n '2,10p' "$0"; exit 1 ;;
esac
