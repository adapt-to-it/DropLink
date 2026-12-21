#!/usr/bin/env python3
"""Test di tune_auto: coordinate descent con measure finta, nessuna rete."""

import collections
import json
import os
import sys
import unittest
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import tune_auto as ta  # noqa: E402


class CoordinateDescentTest(unittest.TestCase):
    def test_trova_il_massimo_su_due_chiavi(self):
        space = {"a": [1, 2, 4, 8], "b": ["x", "y", "z"]}
        pa = {1: 10, 2: 20, 4: 30, 8: 25}
        pb = {"x": 1, "y": 3, "z": 2}

        def measure(c):
            return {"mbps": pa[c["a"]] + pb[c["b"]]}

        best, _ = ta.coordinate_descent(space, {"a": 1, "b": "x"}, measure, repeats=1)
        self.assertEqual(best, {"a": 4, "b": "y"})

    def test_ignora_guadagni_sotto_min_gain(self):
        space = {"a": [1, 2]}
        speed = {1: 100, 2: 102}  # +2 %

        def measure(c):
            return {"mbps": speed[c["a"]]}

        best, _ = ta.coordinate_descent(space, {"a": 1}, measure, repeats=1, min_gain=0.03)
        self.assertEqual(best, {"a": 1})

        best, _ = ta.coordinate_descent(space, {"a": 1}, measure, repeats=1, min_gain=0.01)
        self.assertEqual(best, {"a": 2})

    def test_errore_vale_zero(self):
        space = {"a": [1, 2]}

        def measure(c):
            if c["a"] == 2:
                return {"mbps": 999, "error": "boom"}
            return {"mbps": 5}

        best, records = ta.coordinate_descent(space, {"a": 1}, measure, repeats=1)
        self.assertEqual(best, {"a": 1})
        err = [r for r in records if r["value"] == 2]
        self.assertTrue(err)
        self.assertEqual(ta._score(err[0]), 0.0)

    def test_stop_dopo_passata_senza_cambi(self):
        space = {"a": [1, 2]}
        calls = []

        def measure(c):
            calls.append(dict(c))
            return {"mbps": 10}

        _, records = ta.coordinate_descent(space, {"a": 1}, measure, repeats=1, passes=5)
        self.assertEqual(len(calls), 2)  # baseline (valore attuale, riusata) + candidato 2
        self.assertEqual({r["pass"] for r in records}, {1})

    def test_candidato_uguale_al_attuale_riusa_la_baseline(self):
        space = {"a": [1, 2, 4]}
        calls = []

        def measure(c):
            calls.append(dict(c))
            return {"mbps": 10}

        _, records = ta.coordinate_descent(space, {"a": 1}, measure, repeats=2, passes=1)
        # baseline 2 misure + candidato 2 + candidato 4 = 6; il candidato 1 non si rimisura
        self.assertEqual(len(calls), 6)
        self.assertEqual(len(records), 6)
        self.assertEqual(collections.Counter(r["value"] for r in records), {1: 2, 2: 2, 4: 2})

    def test_mediana_sulle_ripetizioni(self):
        space = {"a": [2]}
        seq = {1: [10, 10, 10], 2: [1000, 1, 1]}
        idx = {1: 0, 2: 0}

        def measure(c):
            k = c["a"]
            v = seq[k][idx[k]]
            idx[k] += 1
            return {"mbps": v}

        best, records = ta.coordinate_descent(space, {"a": 1}, measure, repeats=3)
        self.assertEqual(best, {"a": 1})  # mediana 1 < 10, la media 334 non deve contare
        self.assertEqual(len(records), 6)
        self.assertEqual({r["run"] for r in records}, {1, 2, 3})

    def test_on_record_riceve_ogni_record(self):
        space = {"a": [1, 2]}
        seen = []
        _, records = ta.coordinate_descent(
            space, {"a": 1}, lambda c: {"mbps": 1}, repeats=2, on_record=seen.append)
        self.assertEqual(seen, records)


class ApiTest(unittest.TestCase):
    def test_api_header_e_url(self):
        resp = mock.MagicMock()
        resp.__enter__.return_value.read.return_value = b'{"ok": 1}'
        with mock.patch.dict(os.environ, {"DL_TOKEN": "tok"}), \
                mock.patch("urllib.request.urlopen", return_value=resp) as up:
            out = ta.api("10.0.0.2", "tuning", "PUT", {"pull_read_batch": 32})
        self.assertEqual(out, {"ok": 1})
        req = up.call_args[0][0]
        self.assertEqual(req.full_url, "http://10.0.0.2:7878/api/dev/tuning")
        self.assertEqual(req.get_method(), "PUT")
        headers = {k.lower(): v for k, v in req.headers.items()}
        self.assertEqual(headers["x-dev-token"], "tok")
        self.assertEqual(json.loads(req.data), {"pull_read_batch": 32})


if __name__ == "__main__":
    unittest.main()
