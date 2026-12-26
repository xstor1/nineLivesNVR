#!/usr/bin/env python3
"""Connects `nvr api` with a real Home Assistant and looks at what appears there.

    cargo build -p nvr && cargo build -p events --example pretend
    testbed/home-assistant.py target/debug

Needs Docker and the ports 1883, 8123, 18080, 18081 and 18082. It makes containers of its own and
removes them at the end. No camera is contacted: what is seen is written by `pretend`, and
the bell is that of `camera/onvif.py`.
"""

import base64
import http.server
import json
import os
import pathlib
import secrets
import socketserver
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.parse
import urllib.request

HOME = "http://127.0.0.1:8123"
IMAGES = {
    "broker": "eclipse-mosquitto:2",
    # The one of compose.yaml.
    "go2rtc": "alexxit/go2rtc:1.11.0",
    "home": "ghcr.io/home-assistant/home-assistant:stable",
}
# The smallest picture is enough, nobody looks at it.
PICTURE = bytes.fromhex("ffd8ffe000104a46494600010100000100010000ffd9")
# Home Assistant opens the picture of a camera, so this one is whole: a grey square.
SCENE = bytes.fromhex(
    "ffd8ffe000104a46494600010100004800480000ffc0000b080010001001011100ffc4001f00000105010101010101000000"
    "00000000000102030405060708090a0bffc400b5100002010303020403050504040000017d01020300041105122131410613"
    "516107227114328191a1082342b1c11552d1f02433627282090a161718191a25262728292a3435363738393a434445464748"
    "494a535455565758595a636465666768696a737475767778797a838485868788898a92939495969798999aa2a3a4a5a6a7a8"
    "a9aab2b3b4b5b6b7b8b9bac2c3c4c5c6c7c8c9cad2d3d4d5d6d7d8d9dae1e2e3e4e5e6e7e8e9eaf1f2f3f4f5f6f7f8f9faff"
    "db0043000606060606060a06060a0e0a0a0a0e120e0e0e0e12171212121212171c1717171717171c1c1c1c1c1c1c1c222222"
    "22222227272727272c2c2c2c2c2c2c2c2c2cffdd00040002ffda0008010100003f0028afffd028afffd9"
)
CAMERA = '[[camera]]\nname = "{0}"\ntitle = "{1}"\nmain = "rtsp://127.0.0.1:9/a"\nsub = "rtsp://127.0.0.1:9/b"\n'
BELL = 'own_events = ["doorbell", "person"]\nown_events_port = 18082\n'
# As in docs/guide.md.
MARKS = """
rest_command:
  nvr_bookmark:
    url: http://127.0.0.1:18080/api/bookmarks
    method: post
    headers:
      authorization: !secret nvr_key
    content_type: application/json
    payload: '{"camera": {{ camera | to_json }}, "text": {{ text | to_json }}}'
"""
# A camera that shows a test picture.
LIVE = """
api: {listen: "127.0.0.1:1984"}
rtsp: {listen: "127.0.0.1:18554"}
webrtc: {listen: ""}
streams:
  attic: >-
    exec:ffmpeg -hide_banner -v error -re -f lavfi -i testsrc=size=640x360:rate=10
    -c:v libx264 -preset ultrafast -pix_fmt yuv420p -g 20 -rtsp_transport tcp -f rtsp {output}
  attic.main: >-
    exec:ffmpeg -hide_banner -v error -re -f lavfi -i testsrc=size=1280x720:rate=10
    -f lavfi -i sine=frequency=440:sample_rate=16000 -c:v libx265 -preset ultrafast -x265-params keyint=20:log-level=none
    -pix_fmt yuv420p -c:a aac -rtsp_transport tcp -f rtsp {output}
"""
NVR = "http://127.0.0.1:18080"
# Stands for the phone.
PHONE = """
[[notify]]
name = "phone"
url = "http://127.0.0.1:18081/"
format = "json"
events = false
bookmarks = true
"""
told = []
# What comes to a phone with the app of Home Assistant.
pushed = []
failures = 0


def check(what, right, seen=""):
    global failures
    print("ok   " if right else "FAIL ", what, "" if right else f"-> {seen}", flush=True)
    failures += not right


def ask(path, data=None, token=None, form=False):
    headers = {"Authorization": f"Bearer {token}"} if token else {}
    if data is not None:
        headers["Content-Type"] = "application/x-www-form-urlencoded" if form else "application/json"
        data = (urllib.parse.urlencode(data) if form else json.dumps(data)).encode()
    try:
        with urllib.request.urlopen(urllib.request.Request(HOME + path, data, headers), timeout=20) as answer:
            body = answer.read()
    except urllib.error.HTTPError as e:
        if e.code == 400:
            raise SystemExit(f"{path}: {e.read()[:500]}") from e
        raise
    return json.loads(body) if "json" in answer.headers.get("Content-Type", "") else body


def nvr_api(path, data=None):
    headers = {"Content-Type": "application/json"}
    data = data and json.dumps(data).encode()
    with urllib.request.urlopen(urllib.request.Request(NVR + path, data, headers), timeout=20) as answer:
        return json.load(answer)


class Analysis(socketserver.StreamRequestHandler):
    """Stands for `nvr analyze`, which needs a graphics card."""

    def handle(self):
        self.rfile.read()
        self.wfile.write(SCENE)


class Phone(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        (pushed if self.path == "/push" else told).append(body)
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(b"{}")

    def log_message(self, *_):
        pass


def wait(look, seconds=60):
    """Until `look` returns something, and what it returned last."""
    end = time.time() + seconds
    while True:
        try:
            found = look()
        except (OSError, urllib.error.URLError):
            found = None
        if found or time.time() > end:
            return found
        time.sleep(1)


def container(name, *args):
    subprocess.run(["docker", "rm", "-f", name], capture_output=True, check=False)
    subprocess.run(["docker", "run", "-d", "--name", name, "--network", "host", *args], check=True, stdout=subprocess.DEVNULL)


def log_in():
    """Makes the first user, as the welcome page does."""
    who = {"client_id": f"{HOME}/", "name": "Test", "username": "test", "password": secrets.token_hex(16), "language": "en"}
    code = wait(lambda: ask("/api/onboarding/users", who), 240)["auth_code"]
    data = {"grant_type": "authorization_code", "code": code, "client_id": who["client_id"]}
    return ask("/auth/token", data, form=True)["access_token"]


def add_broker(token):
    flows = "/api/config/config_entries/flow"
    step = ask(flows, {"handler": "mqtt"}, token)
    if step["type"] == "menu":
        step = ask(f"{flows}/{step['flow_id']}", {"next_step_id": "broker"}, token)
    # What has to be there differs from version to version.
    fields = {f["name"]: f.get("default", {}) for f in step["data_schema"] if f.get("required")}
    if "other_settings" in fields:
        fields["other_settings"] = {"set_client_cert": False, "set_ca_cert": "off"}
    step = ask(f"{flows}/{step['flow_id']}", fields | {"broker": "127.0.0.1", "port": 1883}, token)
    assert step["type"] == "create_entry", step


def add_camera(token, key, query=""):
    """The integration "Generic Camera", as docs/guide.md tells. Returns the last step."""
    flows = "/api/config/config_entries/flow"
    step = ask(flows, {"handler": "generic"}, token)
    fields = {"still_image_url": f"{NVR}/api/cameras/attic/picture.jpg", "stream_source": f"{NVR}/api/cameras/attic/live.mp4{query}"}
    fields |= {"username": "nvr", "password": key}
    more = {"framerate": 2, "verify_ssl": True, "authentication": "basic"}
    # Where these belong differs from version to version.
    nested = any(f["name"] == "advanced" for f in step["data_schema"])
    step = ask(f"{flows}/{step['flow_id']}", fields | ({"advanced": more} if nested else more), token)
    if step.get("step_id") != "user_confirm":
        return step
    return ask(f"{flows}/{step['flow_id']}", {step["data_schema"][0]["name"]: True}, token)


def main():
    programs = pathlib.Path(sys.argv[1]).resolve()
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as work:
        work = pathlib.Path(work)
        (work / "go2rtc.yaml").write_text(LIVE)
        for name in ("home", "home/www", "data", "recordings", "web"):
            (work / name).mkdir()
        # Ninelives talks to it encrypted, with a certificate as people make them at home.
        (work / "broker").mkdir()
        # An old kind, as the commands of Mosquitto's guide make it with OpenSSL before 3.2. A newer one has to be told.
        (work / "broker/plain.cnf").write_text("[req]\ndistinguished_name = name\n[name]\n")
        openssl = lambda text: subprocess.run(["openssl", *text.split()], cwd=work / "broker", check=True, capture_output=True, text=True).stdout
        request = "req -config plain.cnf -nodes -newkey rsa:2048"
        openssl(f"{request} -x509 -days 30 -subj /CN=home -keyout ca.key -out ca.crt")
        openssl(f"{request} -subj /CN=broker.home -keyout key.pem -out broker.csr")
        openssl("x509 -req -in broker.csr -CA ca.crt -CAkey ca.key -CAcreateserial -out cert.pem -days 30")
        if "Version: 1 " not in openssl("x509 -in cert.pem -noout -text"):
            openssl(f"{request} -x509v1 -CA ca.crt -CAkey ca.key -days 30 -subj /CN=broker.home -keyout key.pem -out cert.pem")
        assert "Version: 1 " in openssl("x509 -in cert.pem -noout -text"), "this is no old certificate"
        print("The broker shows a certificate of version 1")
        os.chmod(work / "broker/key.pem", 0o644)
        (work / "broker/mosquitto.conf").write_text(
            "allow_anonymous true\nlistener 1883 127.0.0.1\nlistener 8883 127.0.0.1\n"
            "certfile /mosquitto/config/cert.pem\nkeyfile /mosquitto/config/key.pem\n"
        )
        certificate = (work / "broker/cert.pem").read_text()
        os.chmod(work, 0o755)
        parts = "frontend:\nmobile_app:\nautomation: !include automations.yaml\n"
        (work / "home/configuration.yaml").write_text(parts + MARKS)
        (work / "home/automations.yaml").write_text("[]\n")
        blueprints = work / "home/blueprints/automation/ninelives"
        blueprints.mkdir(parents=True)
        blueprint = pathlib.Path(__file__).resolve().parent.parent / "home-assistant/message.yaml"
        (blueprints / "message.yaml").write_text(blueprint.read_text())
        (work / "web/index.html").write_text("No page is needed here.")
        (work / "picture.jpg").write_bytes(PICTURE)
        settings = (
            f'[storage]\nrecordings = "{work}/recordings"\ndata = "{work}/data"\n[api]\nlisten = "127.0.0.1:18080"\n'
            '[detect]\nobjects = ["person", "cat"]\n[mqtt]\nserver = "127.0.0.1"\nencrypted = true\n'
            f'certificate = """\n{certificate}"""\n'
        )
        settings += PHONE
        threading.Thread(target=http.server.HTTPServer(("127.0.0.1", 18081), Phone).serve_forever, daemon=True).start()
        gate = CAMERA.format("gate", "Front gate") + BELL
        zone = '{name = "Yard", area = [[0, 0], [1, 0], [1, 1]]}, {name = "Dvůr / vrata", area = [[0, 0], [1, 0], [1, 1]]}'
        cameras = gate + CAMERA.format("attic", "Attic") + f"sound = true\n[camera.detect]\nzones = [{zone}]\n"
        (work / "nvr.toml").write_text(settings + cameras)
        events = str(work / "data/events.db")

        def pretend(*args):
            words = [programs / "examples/pretend", events, *map(str, args)]
            return subprocess.run(words, check=True, stdout=subprocess.PIPE, text=True).stdout.strip()

        def start():
            return subprocess.Popen([programs / "nvr", "--config", work / "nvr.toml", "api", "--web", work / "web"])

        pretend()
        # Home Assistant has to know the key when it starts.
        nvr = start()
        try:
            wait(lambda: nvr_api("/api/session"), 20)
            key = nvr_api("/api/settings/keys", {"name": "Home Assistant", "reads": True})["key"]
        finally:
            nvr.kill()
            nvr.wait()
        (work / "home/secrets.yaml").write_text(f'nvr_key: "Bearer {key}"\n')
        container("try-broker", "-v", f"{work}/broker:/mosquitto/config:ro", IMAGES["broker"])
        container("try-go2rtc", "-v", f"{work}/go2rtc.yaml:/config/go2rtc.yaml:ro", IMAGES["go2rtc"])
        container("try-home", "-v", f"{work}/home:/config", IMAGES["home"])
        nvr = None
        bell = subprocess.Popen([sys.executable, pathlib.Path(__file__).parent / "camera/onvif.py", "18082"])
        try:
            token = log_in()
            print("Home Assistant", ask("/api/config", token=token)["version"])
            add_broker(token)

            nvr = start()
            analysis = socketserver.ThreadingUnixStreamServer(str(work / "data/pictures.sock"), Analysis)
            threading.Thread(target=analysis.serve_forever, daemon=True).start()

            def states():
                return {s["entity_id"]: s for s in ask("/api/states", token=token)}

            def state(name, value=None):
                """The entity, once it has this value or anything that is known."""
                known = lambda s: s and (s["state"] == value if value else s["state"] not in ("unknown", "unavailable"))
                last = {}

                def look():
                    last["now"] = states().get(name)
                    return known(last["now"])

                return bool(wait(look, 40)), last["now"]

            for name in ("binary_sensor.front_gate_person", "binary_sensor.attic_cat"):
                check(f"{name} is there and says nobody", *state(name, "off"))
            check("the camera has a sensor for recording", wait(lambda: "binary_sensor.attic_recording" in states(), 5))
            check("it knows whether somebody is at home", *state("sensor.ninelives_home_or_away", "home"))

            time.sleep(5)
            pretend("gate", 0, "A man with a box.", work / "picture.jpg")
            picture = "image.front_gate_last_event"
            check("the picture of the event has arrived", *state(picture))
            check("it is the right one", wait(lambda: ask(f"/api/image_proxy/{picture}", token=token), 5) == PICTURE)
            said, seen = state("sensor.front_gate_last_event", "A man with a box.")
            check("what happened can be read", said, seen)
            check("and what it was", said and seen["attributes"].get("object") == "person", seen)
            # Described late, because the model was busy.
            pretend("gate", 60_000, "An older event.", work / "picture.jpg")
            time.sleep(8)
            check("an older event does not replace it", *state("sensor.front_gate_last_event", "A man with a box."))

            pretend("gate", 0, "A man with a box.", work / "picture.jpg")
            time.sleep(3)
            ask("/api/services/rest_command/nvr_bookmark", {"camera": "gate", "text": 'The "bell" rang'}, token)
            marked = wait(lambda: nvr_api("/api/bookmarks")["bookmarks"], 10) or [{}]
            check("Home Assistant marks a moment", marked[0].get("text") == 'The "bell" rang', marked)
            check("and is known by its name", marked[0].get("source") == "Home Assistant", marked)
            wait(lambda: told, 10)
            phone = told[0] if told else {}
            check("the phone is told", phone.get("title") == 'The "bell" rang at Front gate', told)
            check("with a picture of who is there", phone.get("picture") == base64.b64encode(PICTURE).decode(), told)
            check("and nothing else is told", len(told) == 1, told)
            ask("/api/services/rest_command/nvr_bookmark", {"camera": "attic", "text": "Window"}, token)
            wait(lambda: len(told) > 1, 10)
            check("where nobody is seen, the picture is of the place", told[-1].get("picture") == base64.b64encode(SCENE).decode(), told)

            def press(word):
                urllib.request.urlopen(urllib.request.Request(f"http://127.0.0.1:18082/{word}", method="PUT"), timeout=5).close()

            for word, name, kind in (("ring", "doorbell", "ring"), ("person", "noticed_by_the_camera", "person")):
                name = f"event.front_gate_{name}"
                before = states().get(name)
                check(f"{name} is there and nothing has happened", before and before["state"] == "unknown", before)
                press(word)
                said, seen = state(name)
                check("the camera tells and Home Assistant hears it", said and seen["attributes"].get("event_type") == kind, seen)

            phone = {"app_id": "try", "app_name": "Try", "app_version": "1", "device_name": "Eva's phone", "device_id": "try"}
            phone |= {"manufacturer": "Try", "model": "Try", "os_name": "Try", "os_version": "1", "supports_encryption": False}
            phone |= {"app_data": {"push_token": "try", "push_url": "http://127.0.0.1:18081/push"}}
            ask("/api/mobile_app/registrations", phone, token)
            device = ask("/api/template", {"template": "{{ device_id(\"Eva's phone\") }}"}, token)
            device = device.decode() if isinstance(device, bytes) else device

            def automate(name, **chosen):
                use = {"path": "ninelives/message.yaml", "input": {"phones": [device], **chosen}}
                ask(f"/api/config/automation/config/{name}", {"alias": name, "use_blueprint": use}, token)
                on = wait(lambda: states().get(f"automation.{name}"), 20) or {}
                check(f"Home Assistant takes the blueprint for {name}", on.get("state") == "on", on)

            automate("gate", cameras=["Front gate"], address="http://nvr.home:8080/#home")
            light = {"action": "rest_command.nvr_bookmark", "data": {"camera": "{{ event.camera }}", "text": "Light for {{ title }}"}}
            automate("yard", cameras=["attic"], zones=["Yard"], take_back=True, actions=[light])

            def push(count):
                wait(lambda: len(pushed) >= count, 20)
                # Nothing more may come.
                time.sleep(3)
                right = len(pushed) == count
                last = pushed[-1] if pushed else {}
                return right, last, last.get("data", {})

            (work / "scene.jpg").write_bytes(SCENE)
            number = pretend("begin", "gate", work / "scene.jpg")
            right, last, data = push(1)
            check("the phone is told who is there", right and last.get("title") == "Person at Front gate", pushed)
            shown = data.get("image")
            check("with the picture of this event", shown and ask(shown, token=token) == SCENE, data)
            link = data.get("url", "")
            check("a tap leads to the video", link.startswith("http://nvr.home:8080/#camera/gate/") and f"event={number}" in link, data)
            pretend("say", number, "A man with a box.", "yes")
            right, last, more = push(2)
            check("the description completes the message", right and last.get("message", "").endswith(" A man with a box."), pushed)
            check("in its place and silently", more.get("tag") == data.get("tag") and more["push"]["interruption-level"] == "passive", more)

            check("with the picture", more.get("image") == shown, more)

            number = pretend("begin", "gate", work / "scene.jpg", "dog")
            check("a dog is not told", push(2)[0], pushed)
            pretend("kind", number, "person")
            right, last, data = push(3)
            check("until it turns out to be somebody", right and last.get("title") == "Person at Front gate", pushed)
            check("with a sound", data["push"]["interruption-level"] == "active" and not data["alert_once"], data)
            for name in ("dog", "person"):
                pretend("kind", number, name)
                time.sleep(3)
            check("and not again when the detection wavers", push(3)[0], pushed)
            pretend("say", number, "Nobody.", "no")
            check("a doubt changes nothing if it shall not", push(3)[0], pushed)
            pretend("back", number)
            right, last, data = push(4)
            check("who moves again after that is told", right and data["push"]["interruption-level"] == "active", pushed)
            pretend("say", number, "A man with a box.", "yes")
            push(5)
            pushed.clear()

            number = pretend("begin", "attic", work / "scene.jpg")
            check("nobody is told before the zone", push(0)[0], pushed)
            pretend("enter", number, "Yard")
            right, last, data = push(1)
            check("who comes into the zone is told", right and "Yard" in last.get("message", ""), pushed)
            pretend("enter", number, "Door")
            check("once", push(1)[0], pushed)
            pretend("say", number, "An empty yard.", "no")
            right, last, more = push(2)
            check("a false alarm disappears", right and last.get("message") == "clear_notification" and more.get("tag") == data.get("tag"), pushed)
            lights = [b["text"] for b in nvr_api("/api/bookmarks")["bookmarks"] if b["text"].startswith("Light")]
            check("something else is done once", lights == ["Light for Person at Attic"], lights)

            yard, court = "binary_sensor.attic_person_in_yard", "binary_sensor.attic_person_in_dvur_vrata"
            number = pretend("begin", "attic", work / "scene.jpg")
            pretend("inside", number, "Yard", "Dvůr / vrata")
            time.sleep(3)
            check("nobody counts while the detection does not run", *state(yard, "off"))
            pretend("runs", "gate", "attic")
            check("a zone tells that somebody is in it", *state(yard, "on"))
            check("also one with a difficult name", *state(court, "on"))
            check("sensors for other kinds wait until somebody wants them", "binary_sensor.attic_cat_in_yard" not in states())
            nvr.kill()
            nvr.wait()
            check("without Ninelives nobody knows", *state(yard, "unavailable"))
            nvr = start()
            check("who is there already counts after a start", *state(yard, "on"))
            check("on the whole camera as well", *state("binary_sensor.attic_person", "on"))
            pretend("inside", number, "Yard")
            check("who leaves a zone is not in it any more", *state(court, "off"))
            check("but still in the other", *state(yard, "on"))
            pretend("say", number, "A man.", "yes")
            check("with the end of the event the zone is empty", *state(yard, "off"))

            step = add_camera(token, key)
            check("Home Assistant takes the camera", step.get("type") == "create_entry", step)
            camera = wait(lambda: next((s for s in states() if s.startswith("camera.")), None), 10)
            check("and shows what it sees", camera and ask(f"/api/camera_proxy/{camera}", token=token) == SCENE, camera)

            probe = "ffprobe -v error -count_frames -show_entries stream=codec_name,width,nb_read_frames -of csv=p=0"
            probe = ["docker", "run", "--rm", "-v", f"{work}/home/www:/www:ro", "--entrypoint", *probe.split()[:1], IMAGES["go2rtc"], *probe.split()[1:]]

            def film(camera, name):
                """What Home Assistant records of the live video: codec, width and pictures of each track."""
                order = {"entity_id": camera, "filename": f"/config/www/{name}", "duration": 6}
                ask("/api/services/camera/record", order, token)
                look = lambda: subprocess.run([*probe, f"/www/{name}"], capture_output=True, text=True, check=False).stdout
                return [line.strip(",").split(",") for line in (wait(look, 40) or "").split()]

            seen = film(camera, "small.mp4")
            right = seen and seen[0][:2] == ["h264", "640"] and int(seen[0][2]) > 30
            check("it plays the live video and can record it", right, seen)
            step = add_camera(token, key, "?full=true")
            check("Home Assistant takes the large stream", step.get("type") == "create_entry", step)
            large = wait(lambda: next((s for s in states() if s.startswith("camera.") and s != camera), None), 10)
            seen = large and film(large, "large.mp4")
            right = seen and seen[0][:2] == ["hevc", "1280"] and int(seen[0][2]) > 30
            check("it plays H.265 as well", right, seen)
            check("with sound", seen and seen[-1][0] == "aac" and int(seen[-1][-1]) > 30, seen)

            def of(camera):
                return [name for name in states() if camera in name]

            # The page saves cameras in this file.
            (work / "data/cameras.toml").write_text(cameras + CAMERA.format("cellar", "Cellar"))
            check("a new camera appears", wait(lambda: of("cellar"), 40))
            (work / "data/cameras.toml").write_text(cameras)
            check("a camera that is removed goes away", wait(lambda: not of("cellar"), 40), of("cellar"))

            nvr.kill()
            nvr.wait()
            check("after a crash it says so", *state("binary_sensor.front_gate_person", "unavailable"))
            (work / "data/cameras.toml").unlink()
            (work / "nvr.toml").write_text(settings + gate)
            nvr = start()
            check("it is there again", *state("binary_sensor.front_gate_person", "off"))
            check("a camera that was removed meanwhile goes away, too", wait(lambda: not of("attic"), 40), of("attic"))
            check("the other one stays", *state("sensor.front_gate_last_event", "A man with a box."))
            log = subprocess.run(["docker", "logs", "try-home"], capture_output=True, text=True, check=False)
            bad = [l for l in (log.stdout + log.stderr).splitlines() if any(w in l for w in ("mqtt", "automation", "blueprint", "template")) and ("ERROR" in l or "WARNING" in l)]
            check("Home Assistant complains about nothing", not bad, bad[:5])
        finally:
            bell.kill()
            if nvr:
                nvr.kill()
            subprocess.run(["docker", "rm", "-f", "try-home", "try-broker", "try-go2rtc"], capture_output=True, check=False)
            # Home Assistant writes as root.
            subprocess.run(["docker", "run", "--rm", "-v", f"{work}:/work", IMAGES["broker"], "rm", "-rf", "/work/home"], check=False)
    print("Result:", "PASS" if not failures else f"FAIL ({failures})")
    sys.exit(bool(failures))


main()
