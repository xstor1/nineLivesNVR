#!/usr/bin/env python3
"""Tries `monitoring/homepage.yaml` with a real Homepage and looks at the page with Google Chrome.

    testbed/homepage.py [PICTURE.png]

Needs Docker, Google Chrome and the ports 3000 and 18090. It removes its container at the end.
The answer comes from docs/api.md; a test in `crates/api` compares that with the program.
"""

import http.server
import json
import os
import pathlib
import re
import subprocess
import sys
import tempfile
import threading
import time

ROOT = pathlib.Path(__file__).resolve().parent.parent
KEY = "nvr_try"
HOME = "http://127.0.0.1:3000"
example = (ROOT / "docs/api.md").read_text().split("### `GET /api/cameras`", 1)[1]
answer = json.loads(re.search(r"```json\n(.*?)```", example, re.S)[1])


class Nvr(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        right = self.path == "/api/cameras" and self.headers.get("Authorization") == f"Bearer {KEY}"
        self.send_response(200 if right else 401)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(json.dumps(answer if right else {"error": "not found"}).encode())

    def log_message(self, *_):
        pass


def look(*more):
    chrome = ["google-chrome", "--headless=new", "--no-sandbox", "--window-size=900,500", "--virtual-time-budget=20000"]
    return subprocess.run([*chrome, *more, HOME], capture_output=True, text=True, timeout=120, check=False).stdout


def shown():
    """The words of the page, without its programs."""
    page = re.sub(r"<(script|style)\b.*?</\1>", " ", look("--dump-dom"), flags=re.S)
    return " ".join(re.sub(r"<[^>]+>", " ", page).split())


def main():
    failures = 0
    threading.Thread(target=http.server.ThreadingHTTPServer(("127.0.0.1", 18090), Nvr).serve_forever, daemon=True).start()
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as work:
        settings = (ROOT / "monitoring/homepage.yaml").read_text().replace("SERVER:8080", "127.0.0.1:18090")
        (pathlib.Path(work) / "services.yaml").write_text(settings)
        allowed = ["-e", "HOMEPAGE_ALLOWED_HOSTS=127.0.0.1:3000", "-e", f"HOMEPAGE_VAR_NINELIVES_KEY={KEY}"]
        homepage = ["docker", "run", "-d", "--name", "try-homepage", "--network", "host", *allowed, "--user", f"{os.getuid()}:{os.getgid()}", "-v", f"{work}:/app/config"]
        subprocess.run([*homepage, "ghcr.io/gethomepage/homepage:latest"], check=True, stdout=subprocess.DEVNULL)
        try:
            for state, words in (
                ({}, ("1 Cameras", "1 Recorded now", "Runs Recorder", "Runs Detection")),
                ({"recorded": 0, "recorder": {"running": False}, "analyzer": {"running": False}}, ("0 Recorded now", "Stands still Recorder", "Stands still Detection")),
                ({"analyzer": None}, ("Off Detection",)),
            ):
                before = dict(answer)
                answer.update(state)
                end = time.time() + 120
                while not all(word in (page := shown()) for word in words) and time.time() < end:
                    time.sleep(3)
                for word in words:
                    print("ok   " if word in page else "FAIL ", word, "" if word in page else page[:600], flush=True)
                    failures += word not in page
                answer.update(before)
            if len(sys.argv) > 1:
                look(f"--screenshot={sys.argv[1]}")
        finally:
            if failures:
                subprocess.run(["docker", "logs", "--tail", "30", "try-homepage"], check=False)
            subprocess.run(["docker", "rm", "-f", "try-homepage"], capture_output=True, check=False)
    print("Result:", "PASS" if not failures else f"FAIL ({failures})")
    sys.exit(bool(failures))


main()
