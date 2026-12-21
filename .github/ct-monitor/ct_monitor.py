"""Monitor CT dei certificati LAN: legge Cert Spotter e verifica le regole sugli slot.

Vedi docs/ct-monitor.md.
"""
import json, os, re, subprocess, urllib.error, urllib.request
from datetime import datetime, timedelta, timezone

API = "https://api.certspotter.com/v1/issuances"
GAP = timedelta(days=7)
FMT = "%Y-%m-%dT%H:%M:%SZ"  # formato date di Cert Spotter: confrontabile come stringa


def check(state, c, zone):
    """Applica le regole a un'emissione, aggiorna state["slots"] e restituisce le violazioni."""
    link = "https://crt.sh/?sha256=" + c["cert_sha256"]
    names, issuer, out = c["dns_names"], c["issuer"]["name"], []
    m = len(names) == 1 and re.fullmatch(r"\*\.([a-z2-7]{10})\." + re.escape(zone), names[0])
    if not m:
        out.append({"title": f"CT monitor: SAN fuori schema {c['cert_sha256'][:16]}", "body": f"SAN: {names}\n\n{link}"})
    if "O=Let's Encrypt," not in issuer + ",":
        out.append({"title": f"CT monitor: emittente non LE {c['cert_sha256'][:16]}", "body": f"Emittente: {issuer}\n\n{link}"})
    if not m:
        return out
    slot, key, nb, na = m[1], c["pubkey_sha256"], c["not_before"], c["not_after"]
    keys = state["slots"].setdefault(slot, {})
    plus7 = lambda s: (datetime.strptime(s, FMT) + GAP).strftime(FMT)
    for k, o in keys.items():
        # Due chiavi sullo stesso slot devono avere validità separate da almeno 7 giorni.
        if k != key and nb < plus7(o["not_after"]) and o["not_before"] < plus7(na):
            a, b = sorted([k, key])
            out.append({"title": f"CT monitor: slot {slot} chiavi {a[:12]} {b[:12]}", "body": (
                f"Lo slot `{slot}` ha due chiavi con validità a meno di 7 giorni l'una dall'altra.\n\n"
                "| | SHA-256 chiave pubblica | not_before | not_after | certificato |\n|---|---|---|---|---|\n"
                f"| precedente | `{k}` | {o['not_before']} | {o['not_after']} | {o['link']} |\n"
                f"| nuova | `{key}` | {nb} | {na} | {link} |")})
    o = keys.setdefault(key, {"not_before": nb, "not_after": na, "link": link})
    o["not_before"] = min(o["not_before"], nb)
    if na >= o["not_after"]:
        o.update(not_after=na, link=link)
    return out


def fetch(zone, after):
    req = urllib.request.Request(f"{API}?domain={zone}&include_subdomains=true&expand=dns_names&expand=issuer&after={after}")
    if os.environ.get("CERTSPOTTER_KEY"):
        req.add_header("Authorization", "Bearer " + os.environ["CERTSPOTTER_KEY"])
    with urllib.request.urlopen(req, timeout=60) as r:
        return json.load(r)


def report(found):
    for v in found:
        print(v["title"])
    if os.environ.get("DRY_RUN") or not found:
        return
    gh = lambda *a: subprocess.run(["gh", *a], check=True, capture_output=True, text=True).stdout
    seen = set(gh("issue", "list", "--state", "all", "--limit", "1000", "--json", "title", "-q", ".[].title").splitlines())
    for v in found:
        if v["title"] not in seen:
            gh("issue", "create", "--title", v["title"], "--body", v["body"])
            seen.add(v["title"])


def main():
    zone = os.environ.get("LAN_ZONE", "").strip().lower()
    if not zone:
        return print("LAN_ZONE vuota: nessun controllo.")
    path = os.environ.get("CT_STATE", "ct-state.json")
    state = json.load(open(path)) if os.path.exists(path) else {}
    if state.get("zone") != zone:
        state = {"zone": zone, "after": "", "slots": {}}
    found, n, blocked = [], 0, 0
    try:
        while page := fetch(zone, state["after"]):
            for c in page:
                found += check(state, c, zone)
            n, state["after"] = n + len(page), page[-1]["id"]
    except urllib.error.HTTPError as e:
        if e.code != 429:
            raise
        print("Cert Spotter: limite orario raggiunto, riprendo al prossimo giro.")
        # Un 429 prima della prima pagina lascia il monitor cieco: dal terzo giro di fila il job fallisce.
        blocked = state.get("blocked", 0) + 1 if n == 0 else 0
        if blocked >= 3:
            raise SystemExit(f"Cert Spotter: 429 per {blocked} giri di fila senza dati. Imposta CERTSPOTTER_KEY.")
    state["blocked"] = blocked
    print(f"{n} emissioni lette, ultimo id {state['after']}.")
    # Una chiave scaduta da più di 14 giorni non può più entrare in conflitto con certificati nuovi.
    cutoff = (datetime.now(timezone.utc) - 2 * GAP).strftime(FMT)
    for slot in list(state["slots"]):
        state["slots"][slot] = {k: o for k, o in state["slots"][slot].items() if o["not_after"] >= cutoff}
        if not state["slots"][slot]:
            del state["slots"][slot]
    report(found)
    json.dump(state, open(path, "w"))


if __name__ == "__main__":
    main()
