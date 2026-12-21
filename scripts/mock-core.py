#!/usr/bin/env python3
"""
Mock DropLink core HTTP server — only for simulating the UI states of web/.

Serves everything under web/ as /web/* AND at /* (so index.html works from root
just like the real core). Implements the subset of endpoints that app.js talks
to, so you can click through every view without building mac/iOS.

Usage:
    python3 scripts/mock-core.py                  # default: empty state
    python3 scripts/mock-core.py --state download # 5 fake files
    python3 scripts/mock-core.py --state upload   # receiving_enabled true
    python3 scripts/mock-core.py --state password # password_protected=true,
                                                    # password is "droplink"
    python3 scripts/mock-core.py --state preparing

Then open http://localhost:7878/
"""

import argparse
import json
import os
import sys
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import urlparse, parse_qs

_REPO = Path(__file__).resolve().parent.parent
WEB_ROOT = _REPO / "web" if (_REPO / "web").exists() else _REPO / "web-server" / "web"

# ── Mock state ───────────────────────────────────────────────────────────────

FAKE_FILES = [
    {"id": "1", "name": "holiday-photos.zip",   "size":  218_103_808},
    {"id": "2", "name": "presentation.pdf",     "size":    5_242_880},
    {"id": "3", "name": "design-notes.md",      "size":        4_096},
    {"id": "4", "name": "demo-reel.mp4",        "size":  524_288_000},
    {"id": "5", "name": "invoice-2026-03.xlsx", "size":       45_312},
]

VALID_PASSWORD = "droplink"
VALID_TOKEN = "mock-jwt-token-abcdef"
UPLOAD_OFFSETS = {}  # file_id -> bytes_received

STATE = {
    "mode": "empty",          # empty | download | upload | password | preparing | zip_only
    "password_protected": False,
    "receiving_enabled": False,
    "shared_files": list(FAKE_FILES),
    "preparing": False,
    "zip_only": False,
}

# ── Helpers ──────────────────────────────────────────────────────────────────

CONTENT_TYPES = {
    ".html": "text/html; charset=utf-8",
    ".css":  "text/css; charset=utf-8",
    ".js":   "application/javascript; charset=utf-8",
    ".json": "application/json; charset=utf-8",
    ".svg":  "image/svg+xml",
    ".png":  "image/png",
    ".woff2": "font/woff2",
    ".ico":  "image/x-icon",
}

def content_type(path: Path) -> str:
    return CONTENT_TYPES.get(path.suffix.lower(), "application/octet-stream")


class Handler(BaseHTTPRequestHandler):
    def log_message(self, fmt, *args):
        sys.stderr.write("[mock] %s - %s\n" % (self.address_string(), fmt % args))

    # ── helpers ──────────────────────────────────────────────────────────
    def _send_json(self, obj, status=200):
        body = json.dumps(obj).encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Access-Control-Allow-Origin", "*")
        self.end_headers()
        self.wfile.write(body)

    def _send_empty(self, status=204):
        self.send_response(status)
        self.send_header("Content-Length", "0")
        self.end_headers()

    def _send_file(self, path: Path):
        if not path.exists() or not path.is_file():
            self.send_response(404); self.end_headers(); return
        data = path.read_bytes()
        self.send_response(200)
        self.send_header("Content-Type", content_type(path))
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Cache-Control", "no-cache")
        self.end_headers()
        self.wfile.write(data)

    def _read_json_body(self):
        length = int(self.headers.get("Content-Length", "0"))
        raw = self.rfile.read(length) if length > 0 else b""
        try: return json.loads(raw.decode("utf-8"))
        except Exception: return {}

    def _resolve_static(self, url_path: str) -> Path | None:
        # Accept both /web/* and /* so the same UI works at root (like mac/iOS)
        # and at /web/* (path used by core axum mounts).
        if url_path.startswith("/web/"):
            rel = url_path[len("/web/"):]
        else:
            rel = url_path.lstrip("/")
        if rel == "":
            rel = "index.html"
        # prevent traversal
        candidate = (WEB_ROOT / rel).resolve()
        try:
            candidate.relative_to(WEB_ROOT.resolve())
        except ValueError:
            return None
        return candidate

    # ── GET ──────────────────────────────────────────────────────────────
    def do_GET(self):
        u = urlparse(self.path)
        path = u.path
        qs = parse_qs(u.query)

        if path == "/status":
            return self._send_json({
                "password_protected": STATE["password_protected"],
                "receiving_enabled":  STATE["receiving_enabled"],
                "shared_files_count": 0 if STATE["mode"] == "upload" else len(STATE["shared_files"]),
                "preparing":          STATE["preparing"],
            })

        if path == "/files":
            if STATE["password_protected"] and qs.get("token", [""])[0] != VALID_TOKEN:
                return self._send_json({"error": "unauthorized"}, status=403)
            return self._send_json({
                "files":    STATE["shared_files"],
                "zip_only": STATE["zip_only"],
            })

        if path == "/upload/status":
            fid = qs.get("file_id", [""])[0]
            return self._send_json({"bytes_received": UPLOAD_OFFSETS.get(fid, 0)})

        if path.startswith("/download/"):
            # Fake download: either /download/<id> or /download/all
            kind = path.split("/", 2)[2]
            if STATE["password_protected"] and qs.get("token", [""])[0] != VALID_TOKEN:
                return self._send_json({"error": "unauthorized"}, status=403)
            if kind == "all":
                body = b"mock-zip-bytes-" + b"0" * 1024
                fname = "DropLink.zip"
                ctype = "application/zip"
            else:
                match = next((f for f in STATE["shared_files"] if f["id"] == kind), None)
                if not match:
                    return self._send_empty(status=404)
                body = f"mock file content for {match['name']}\n".encode() + b"0" * 1024
                fname = match["name"]
                ctype = "application/octet-stream"
            self.send_response(200)
            self.send_header("Content-Type", ctype)
            self.send_header("Content-Disposition", f'attachment; filename="{fname}"')
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return

        # Static files from web/
        candidate = self._resolve_static(path)
        if candidate is None:
            return self._send_empty(status=404)
        if candidate.is_dir():
            candidate = candidate / "index.html"
        return self._send_file(candidate)

    # ── POST ─────────────────────────────────────────────────────────────
    def do_POST(self):
        u = urlparse(self.path)
        if u.path == "/auth":
            body = self._read_json_body()
            if body.get("password") == VALID_PASSWORD:
                return self._send_json({"token": VALID_TOKEN})
            return self._send_json({"error": "bad password"}, status=401)
        return self._send_empty(status=404)

    # ── PUT ──────────────────────────────────────────────────────────────
    def do_PUT(self):
        u = urlparse(self.path)
        if u.path == "/upload/raw":
            file_id = self.headers.get("X-File-Id", "")
            offset  = int(self.headers.get("X-Upload-Offset", "0"))
            size    = int(self.headers.get("X-File-Size", "0"))
            fname   = self.headers.get("X-Filename", "")
            # Consume body (without saving anywhere)
            length = int(self.headers.get("Content-Length", "0"))
            remaining = length
            chunk = 256 * 1024
            while remaining > 0:
                buf = self.rfile.read(min(chunk, remaining))
                if not buf: break
                remaining -= len(buf)
                time.sleep(0.02)  # simulate some delay so progress is visible
            UPLOAD_OFFSETS[file_id] = min(size, offset + length)
            return self._send_json({"file": fname, "bytes_written": UPLOAD_OFFSETS[file_id]})
        return self._send_empty(status=404)


# ── CLI ──────────────────────────────────────────────────────────────────────

def apply_state(mode: str):
    STATE["mode"] = mode
    STATE["password_protected"] = False
    STATE["receiving_enabled"]  = False
    STATE["preparing"]          = False
    STATE["zip_only"]           = False
    STATE["shared_files"]       = list(FAKE_FILES)

    if mode == "empty":
        STATE["shared_files"] = []
    elif mode == "download":
        pass  # default
    elif mode == "single":
        STATE["shared_files"] = STATE["shared_files"][:1]
    elif mode == "upload":
        STATE["receiving_enabled"] = True
        STATE["shared_files"] = []
    elif mode == "password":
        STATE["password_protected"] = True
    elif mode == "preparing":
        STATE["preparing"] = True
        STATE["shared_files"] = STATE["shared_files"][:2]
    elif mode == "zip_only":
        STATE["zip_only"] = True
    else:
        raise SystemExit(f"unknown state: {mode}")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--state", default=os.environ.get("MOCK_STATE", "download"),
                    choices=["empty", "download", "single", "upload", "password", "preparing", "zip_only"])
    ap.add_argument("--port",  type=int, default=7878)
    args = ap.parse_args()

    if not WEB_ROOT.exists():
        raise SystemExit(f"web/ not found at {WEB_ROOT}")

    apply_state(args.state)
    srv = ThreadingHTTPServer(("127.0.0.1", args.port), Handler)
    print(f"[mock] DropLink mock core on http://127.0.0.1:{args.port}/")
    print(f"[mock] state: {args.state}  (password is 'droplink' if --state password)")
    print(f"[mock] serving static from {WEB_ROOT}")
    try:
        srv.serve_forever()
    except KeyboardInterrupt:
        print("\n[mock] stopped")


if __name__ == "__main__":
    main()
