#!/usr/bin/env python3
"""Tuning automatico del direct share: una variabile alla volta (coordinate descent).

Uso: DL_TOKEN=... tune_auto.py --receiver IP --sender IP (--file-id ID | --share-path P) --file-size BYTE
     [--repeats 3] [--out risultati.jsonl] [--keys k1,k2]
"""

import argparse
import json
import os
import statistics
import time
import urllib.request
from urllib.error import HTTPError

# Chiave di Tuning -> valori candidati, nell'ordine in cui si provano.
SPACE = {
    "quic_congestion": ["bbr", "cubic", "newreno"],
    "quic_ack_eliciting_threshold": [1, 2, 5, 10, 20],
    "quic_max_ack_delay_ms": [1, 2, 5, 10, 25],
    "quic_stream_receive_window_mb": [8, 16, 32, 64, 128],
    "quic_receive_window_mb": [16, 32, 64, 128],
    "quic_send_window_mb": [8, 16, 32, 64, 128],
    "quic_initial_window_kb": [64, 256, 1024, 4096],
    "pull_accumulate_kb": [512, 1024, 4096, 8192],
    "pull_writer_buf_kb": [1024, 4096, 8192],
    "pull_channel_depth": [4, 16, 64],
    "pull_read_chunk_max_kb": [1024, 8192],
}


def _score(r):
    """Punteggio di una misura: una misura con errore vale 0."""
    if r.get("error") is not None:
        return 0.0
    return float(r["mbps"])


def coordinate_descent(space, start, measure, repeats=3, min_gain=0.03, passes=2, on_record=None):
    """Ritorna (config migliore, lista dei record di misura).

    on_record, se dato, riceve ogni record appena prodotto.
    """
    best = dict(start)
    records = []

    def score(config, pass_no, key, value):
        runs = []
        for run in range(1, repeats + 1):
            r = measure(config)
            rec = {"pass": pass_no, "key": key, "value": value, "run": run, **r}
            records.append(rec)
            if on_record is not None:
                on_record(rec)
            runs.append(_score(r))
        return statistics.median(runs)

    for pass_no in range(1, passes + 1):
        changed = False
        for key, values in space.items():
            cur = score(best, pass_no, key, best[key])
            # Punteggi già noti per questa chiave: il valore attuale riusa la baseline.
            known = {best[key]: cur}
            for value in values:
                config = dict(best)
                config[key] = value
                if value in known:
                    s = known[value]
                else:
                    s = score(config, pass_no, key, value)
                    known[value] = s
                if s > cur * (1 + min_gain):
                    best = config
                    cur = s
                    changed = True
        if not changed:
            break
    return best, records


def api(host, path, method="GET", body=None, timeout=900):
    """Chiamata a http://host:7878/api/dev/<path> con X-Dev-Token; ritorna il JSON."""
    url = f"http://{host}:7878/api/dev/{path}"
    headers = {"X-Dev-Token": os.environ["DL_TOKEN"]}
    data = None
    if body is not None:
        data = json.dumps(body).encode("utf-8")
        headers["Content-Type"] = "application/json"
    req = urllib.request.Request(url, data=data, method=method, headers=headers)
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            raw = resp.read()
    except HTTPError as e:
        detail = e.read().decode("utf-8", "replace")[:300]
        raise RuntimeError(f"{method} {url}: HTTP {e.code} {detail}") from e
    return json.loads(raw) if raw else None


def main(argv=None):
    p = argparse.ArgumentParser(description="Tuning automatico del direct share.")
    p.add_argument("--receiver", required=True)
    p.add_argument("--sender", required=True)
    p.add_argument("--file-id", help="file già condiviso sul sender")
    p.add_argument("--share-path", help="percorso sul sender da condividere via /api/dev/share")
    p.add_argument("--max-secs", type=int, default=60, help="misura annullata oltre questo tempo")
    p.add_argument("--file-size", type=int, required=True)
    p.add_argument("--repeats", type=int, default=3)
    p.add_argument("--out")
    p.add_argument("--keys", help="chiavi di SPACE da provare, separate da virgole")
    args = p.parse_args(argv)

    if args.keys:
        wanted = [k.strip() for k in args.keys.split(",") if k.strip()]
        unknown = [k for k in wanted if k not in SPACE]
        if unknown:
            p.error("chiavi sconosciute: " + ", ".join(unknown))
        space = {k: v for k, v in SPACE.items() if k in wanted}
    else:
        space = dict(SPACE)

    if not os.environ.get("DL_TOKEN"):
        p.error("DL_TOKEN non impostato")

    out = args.out or time.strftime("tune-%Y%m%d-%H%M%S.jsonl")

    def put(host, config):
        api(host, "tuning", "PUT", {k: config[k] for k in SPACE if k in config})

    def measure(config):
        try:
            put(args.receiver, config)
            put(args.sender, config)
            r = api(args.receiver, "bench", "POST", {
                "peer_ip": args.sender,
                "mode": "pull",
                "size_mb": 0,
                "file_id": args.file_id,
                "file_size": args.file_size,
                "max_secs": args.max_secs,
            })
            if "mbps" not in r:
                return {"mbps": 0, "error": "risposta del bench senza mbps"}
            stats = api(args.sender, "send-stats")
            for k, v in stats.items():
                r["tx_" + k] = v
            return r
        except Exception as e:
            return {"mbps": 0, "error": str(e)}

    def log(rec):
        with open(out, "a", encoding="utf-8") as f:
            f.write(json.dumps(rec, ensure_ascii=False) + "\n")
        line = (f"{rec['key']}={rec['value']} run {rec['run']}: "
                f"{rec['mbps']:.2f} MB/s, tx_lost_pct={rec.get('tx_lost_pct')}")
        if rec.get("error") is not None:
            line += f", errore={rec['error']}"
        print(line, flush=True)
        if len(open(out, encoding="utf-8").readlines()) == 1 and rec.get("error") is not None:
            raise SystemExit("prima misura fallita, interrompo: " + rec["error"])

    if args.share_path:
        args.file_id = api(args.sender, "share", "POST", {"path": args.share_path})["file_id"]
    if not args.file_id:
        p.error("serve --file-id oppure --share-path")
    start = api(args.receiver, "tuning")
    best, records = coordinate_descent(space, start, measure,
                                       repeats=args.repeats, on_record=log)

    print("\nchiave                           valore   mediana MB/s  misure")
    groups = {}
    for rec in records:
        groups.setdefault((rec["key"], rec["value"]), []).append(_score(rec))
    for (key, value), scores in groups.items():
        print(f"{key:<32} {str(value):>8} {statistics.median(scores):>12.2f} {len(scores):>7}")

    print("\nconfig migliore:")
    print(json.dumps({k: best[k] for k in SPACE if k in best}, indent=2, ensure_ascii=False))

    put(args.receiver, best)
    put(args.sender, best)
    print(f"applicata a {args.receiver} e {args.sender}; record in {out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
