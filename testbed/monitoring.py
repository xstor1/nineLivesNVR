#!/usr/bin/env python3
"""Tries the files in `monitoring` with a real Prometheus and a real Grafana.

    testbed/monitoring.py [PICTURE.png]

With a name it also saves how the overview looks, if Google Chrome is there.
Needs Docker and the ports 3000, 9090 and 18090. It makes containers of its own and removes them at the end.
The measurements are invented here; a test in `crates/api` looks whether the program has all of them.
"""

import http.server
import json
import math
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request

FILES = pathlib.Path(__file__).resolve().parent.parent / "monitoring"
PROMETHEUS, GRAFANA = "prom/prometheus:latest", "grafana/grafana:latest"
HOME = "http://127.0.0.1:3000"
STATES = ("nvr_recorder_up nvr_analyzer_up nvr_describe_waiting_events nvr_recognise_waiting nvr_search_waiting_pictures "
          "nvr_recordings_free_bytes nvr_gpu_memory_used_bytes nvr_gpu_memory_bytes nvr_gpu_busy_ratio nvr_gpu_decoder_busy_ratio").split()
OF_CAMERAS = "nvr_camera_recording nvr_camera_queued_bytes nvr_camera_unusual nvr_detect_running".split()
COUNTERS = "nvr_camera_bytes_total nvr_camera_lost_packets_total nvr_camera_write_errors_total nvr_detect_events_total".split()
began = time.time()


def measured():
    passed = time.time() - began
    wave = 1 + math.sin(passed / 5) / 3
    values = {"nvr_recordings_free_bytes": 4e12, "nvr_gpu_memory_used_bytes": 7e8 * wave, "nvr_gpu_memory_bytes": 8e9}
    values |= {"nvr_gpu_busy_ratio": wave / 4, "nvr_gpu_decoder_busy_ratio": wave / 3}
    lines = [f"{name} {values.get(name, 1)}" for name in STATES]
    for i, camera in enumerate(("gate", "yard")):
        # One camera fails for a while.
        states = {"nvr_camera_unusual": 0, "nvr_camera_recording": int(i == 0 or not 20 < passed < 30)}
        lines += [f'{name}{{camera="{camera}"}} {states.get(name, 1)}' for name in OF_CAMERAS]
        lines += [f'{name}{{camera="{camera}"}} {passed * (1e6 if "bytes" in name else 1) * (i + 1)}' for name in COUNTERS]
        lines += [f'nvr_detect_dropped_frames_total{{camera="{camera}",reason="late"}} {passed}']
    lines += [f'nvr_detection_stored_seconds_bucket{{le="{le}"}} {passed}' for le in ("0.5", "+Inf")]
    lines += [f'nvr_process_cpu_seconds_total{{process="record"}} {passed}', 'nvr_process_memory_bytes{process="record"} 1']
    return "\n".join(lines) + "\n"


class Nvr(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200)
        self.send_header("Content-Type", "text/plain; version=0.0.4")
        self.end_headers()
        self.wfile.write(measured().encode())

    def log_message(self, *_):
        pass


def ask(path, data=None):
    data = data and json.dumps(data).encode()
    request = urllib.request.Request(HOME + path, data, {"Content-Type": "application/json"})
    try:
        with urllib.request.urlopen(request, timeout=20) as answer:
            return json.load(answer)
    except urllib.error.HTTPError as e:
        return {"error": f"{e.code} {e.read()[:300]}"}


def main():
    files = ["docker", "run", "--rm", "-v", f"{FILES}:/files:ro", "--entrypoint", "promtool", PROMETHEUS]
    subprocess.run([*files, "check", "config", "/files/prometheus.yml"], check=True)
    subprocess.run([*files, "test", "rules", "/files/alerts.test.yml"], check=True)

    failures = 0
    threading.Thread(target=http.server.ThreadingHTTPServer(("127.0.0.1", 18090), Nvr).serve_forever, daemon=True).start()
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as work:
        work = pathlib.Path(work)
        work.chmod(0o755)
        settings = (FILES / "prometheus.yml").read_text().replace("SERVER:8080", "127.0.0.1:18090").replace("15s", "1s")
        (work / "prometheus.yml").write_text(settings)
        (work / "alerts.yml").write_text((FILES / "alerts.yml").read_text())
        (work / "source.yaml").write_text(
            "apiVersion: 1\ndatasources: [{name: Prometheus, uid: try, type: prometheus, access: proxy, "
            "url: 'http://127.0.0.1:9090', isDefault: true, jsonData: {timeInterval: 1s}}]\n"
        )
        subprocess.run(["docker", "run", "-d", "--name", "try-prometheus", "--network", "host", "-v", f"{work}:/etc/prometheus:ro", PROMETHEUS], check=True, stdout=subprocess.DEVNULL)
        try:
            source = f"{work}/source.yaml:/etc/grafana/provisioning/datasources/source.yaml:ro"
            free = ["-e", "GF_AUTH_ANONYMOUS_ENABLED=true", "-e", "GF_AUTH_ANONYMOUS_ORG_ROLE=Admin"]
            subprocess.run(["docker", "run", "-d", "--name", "try-grafana", "--network", "host", *free, "-v", source, GRAFANA], check=True, stdout=subprocess.DEVNULL)
            end = time.time() + 180
            while time.time() < end:
                try:
                    if ask("/api/health").get("database") == "ok":
                        break
                except (OSError, ValueError):
                    pass
                time.sleep(2)
            print("Grafana", ask("/api/health").get("version"))
            taken = ask("/api/dashboards/db", {"dashboard": json.loads((FILES / "grafana.json").read_text()), "overwrite": True})
            print("ok   " if taken.get("status") == "success" else "FAIL ", "Grafana takes the overview", taken)
            failures += taken.get("status") != "success"
            shown = ask("/api/dashboards/uid/ninelives").get("dashboard", {})
            # Rates need some measurements first.
            time.sleep(45)
            for panel in shown.get("panels", []):
                for target in panel["targets"]:
                    query = target | {"datasource": {"type": "prometheus", "uid": "try"}, "intervalMs": 1000, "maxDataPoints": 60}
                    query["expr"] = query["expr"].replace("$camera", ".*").replace("$instance", "127.0.0.1:18090")
                    answer = ask("/api/ds/query", {"queries": [query], "from": "now-30s", "to": "now"})
                    result = answer.get("results", {}).get(target["refId"], {})
                    values = [v for f in result.get("frames", []) for v in f["data"]["values"][1:]]
                    right = any(x is not None for v in values for x in v)
                    print("ok   " if right else "FAIL ", panel["title"], "" if right else str(answer)[:400], flush=True)
                    failures += not right
            failures += len(shown.get("panels", [])) < 15
            if len(sys.argv) > 1 and shutil.which("google-chrome"):
                page = f"{HOME}/d/ninelives?kiosk&from=now-2m&to=now&theme={os.environ.get('THEME', 'light')}"
                look = ["google-chrome", "--headless=new", "--no-sandbox", "--window-size=1400,1900", "--virtual-time-budget=30000"]
                subprocess.run([*look, f"--screenshot={sys.argv[1]}", page], check=True, capture_output=True, timeout=120)
        finally:
            subprocess.run(["docker", "rm", "-f", "try-prometheus", "try-grafana"], capture_output=True, check=False)
    print("Result:", "PASS" if not failures else f"FAIL ({failures})")
    sys.exit(bool(failures))


main()
