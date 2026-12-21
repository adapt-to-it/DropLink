import os, tempfile, unittest, urllib.error
from datetime import datetime, timedelta
from unittest import mock

import ct_monitor
from ct_monitor import FMT, check

ZONE = "lan.example"
SLOT = "abcdefgh23"
LE = "C=US, O=Let's Encrypt, CN=E7"


def cert(start, key, days=6, san=f"*.{SLOT}.{ZONE}", issuer=LE):
    t = datetime(2026, 11, 1) + timedelta(days=start)
    return {"cert_sha256": f"{key}{start}".ljust(64, "0"), "dns_names": [san] if isinstance(san, str) else san,
            "issuer": {"name": issuer}, "pubkey_sha256": key.ljust(64, "0"),
            "not_before": t.strftime(FMT), "not_after": (t + timedelta(days=days)).strftime(FMT)}


def run(*certs):
    state = {"slots": {}}
    return [v["title"] for c in certs for v in check(state, c, ZONE)]


class Rules(unittest.TestCase):
    def test_rinnovo_stessa_chiave(self):
        self.assertEqual(run(cert(0, "a"), cert(3, "a"), cert(6, "a")), [])

    def test_riuso_dopo_7_giorni(self):
        self.assertEqual(run(cert(0, "a"), cert(13, "b")), [])

    def test_riuso_retrodatato_dal_relay(self):
        # Il relay libera lo slot a not_after + 7 giorni + 2 ore, LE retrodata not_before di un'ora.
        self.assertEqual(run(cert(0, "a"), cert(13 + 1 / 24, "b")), [])

    def test_riuso_prima_di_7_giorni(self):
        self.assertEqual(len(run(cert(0, "a"), cert(12, "b"))), 1)

    def test_sovrapposizione_chiave_diversa(self):
        self.assertIn(f"CT monitor: slot {SLOT} chiavi {'a'.ljust(12, '0')} {'b'.ljust(12, '0')}", run(cert(0, "a"), cert(3, "b")))

    def test_sovrapposizione_scoperta_fuori_ordine(self):
        self.assertEqual(len(run(cert(3, "b"), cert(0, "a"))), 1)

    def test_san_fuori_schema(self):
        for san in ["*.ABCDEFGH23." + ZONE, "*.abcdefgh1." + ZONE, f"{SLOT}.{ZONE}", [f"*.{SLOT}.{ZONE}", "x." + ZONE]]:
            [title] = run(cert(0, "a", san=san))
            self.assertTrue(title.startswith("CT monitor: SAN fuori schema"))

    def test_emittente_non_le(self):
        for issuer in ["C=US, O=Evil CA, CN=X", "C=US, O=(STAGING) Let's Encrypt, CN=Y"]:
            self.assertEqual(len(run(cert(0, "a", issuer=issuer))), 1)


class RateLimit(unittest.TestCase):
    def test_429_senza_dati_per_3_giri_fallisce(self):
        err = urllib.error.HTTPError("", 429, "", None, None)
        state = os.path.join(tempfile.mkdtemp(), "s.json")
        with mock.patch.dict(os.environ, {"LAN_ZONE": ZONE, "CT_STATE": state}), \
                mock.patch.object(ct_monitor, "fetch", side_effect=err):
            ct_monitor.main()
            ct_monitor.main()
            self.assertRaises(SystemExit, ct_monitor.main)


if __name__ == "__main__":
    unittest.main()
