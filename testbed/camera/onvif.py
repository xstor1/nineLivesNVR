#!/usr/bin/env python3
"""A camera that can be turned, as far as ONVIF is concerned.

Runs beside the simulated streams and prints every order. The login is that of
the streams: ONVIF_USER and ONVIF_PASSWORD.

It also has a bell: `curl -X PUT http://CAMERA/ring` presses it. Any other word of
TOPICS in place of "ring" makes it tell that instead.
"""

import base64
import hashlib
import os
import re
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from xml.sax.saxutils import escape

USER = os.environ.get("ONVIF_USER", "")
PASSWORD = os.environ.get("ONVIF_PASSWORD", "")
STREAMS = [("main", 3840, 2160), ("sub", 640, 480)]
presets = ["Gate", "Garden"]
TOPICS = {
    "ring": ("RuleEngine/MyRuleDetector/Visitor", "State"),
    "person": ("RuleEngine/MyRuleDetector/PeopleDetect", "State"),
    "motion": ("RuleEngine/CellMotionDetector/Motion", "IsMotion"),
    "input": ("Device/Trigger/DigitalInput", "LogicalState"),
}
# Who listens: what is waiting for each of them.
listeners = {}
news = threading.Condition()


def message(word, value, operation):
    topic, name = TOPICS[word]
    return (
        f"<NotificationMessage><Topic>tns1:{topic}</Topic><Message>"
        f'<Message UtcTime="{time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())}" PropertyOperation="{operation}">'
        f'<Source><SimpleItem Name="Source" Value="0"/></Source><Data><SimpleItem Name="{name}" Value="{value}"/></Data>'
        f"</Message></Message></NotificationMessage>"
    )


def tell(word, value):
    with news:
        for waiting in listeners.values():
            waiting.append(message(word, value, "Changed"))
        news.notify_all()


def pull(name, seconds):
    with news:
        news.wait_for(lambda: listeners.get(name), timeout=min(seconds, 60))
        if name not in listeners:
            return "<s:Fault><s:Code><s:Value>s:Sender</s:Value></s:Code></s:Fault>"
        waiting, listeners[name] = listeners[name], []
        return f"<PullMessagesResponse>{''.join(waiting)}</PullMessagesResponse>"


def value(text, name):
    found = re.search(rf"<(?:\w+:)?{name}\b[^>]*>([^<]*)<", text)
    return found.group(1) if found else ""


def allowed(text):
    if not USER:
        return True
    nonce = base64.b64decode(value(text, "Nonce"))
    proof = hashlib.sha1(nonce + (value(text, "Created") + PASSWORD).encode()).digest()
    return value(text, "Username") == USER and value(text, "Password") == base64.b64encode(proof).decode()


def answer(text, host, path):
    question = re.search(r"Body>\s*<(?:\w+:)?(\w+)", text).group(1)
    if question == "GetSystemDateAndTime":
        return "<R/>"
    if not allowed(text):
        return "<s:Fault><s:Code><s:Subcode><s:Value>ter:NotAuthorized</s:Value></s:Subcode></s:Code></s:Fault>"
    if question == "GetCapabilities":
        return (
            f"<R><Media><XAddr>http://{host}/onvif/media</XAddr></Media>"
            f"<PTZ><XAddr>http://{host}/onvif/ptz</XAddr></PTZ>"
            f"<Events><XAddr>http://{host}/onvif/events</XAddr></Events></R>"
        )
    if question == "GetEventProperties":
        topics = "".join(
            "".join(f"<{p}>" for p in topic.split("/")[:-1])
            + f'<{topic.split("/")[-1]} t:topic="true"/>'
            + "".join(f"</{p}>" for p in reversed(topic.split("/")[:-1]))
            for topic, _ in TOPICS.values()
        )
        return f'<R xmlns:t="t"><TopicSet>{topics}</TopicSet></R>'
    if question == "CreatePullPointSubscription":
        with news:
            name = f"pull{len(listeners)}"
            listeners[name] = [message(word, "false", "Initialized") for word in TOPICS]
        print(question, name, flush=True)
        return f"<R><SubscriptionReference><Address>http://{host}/onvif/{name}</Address></SubscriptionReference></R>"
    if question == "PullMessages":
        return pull(path.rsplit("/", 1)[-1], int(re.sub(r"\D", "", value(text, "Timeout")) or 0))
    if question == "Unsubscribe":
        with news:
            listeners.pop(path.rsplit("/", 1)[-1], None)
    if question == "GetProfiles":
        return "".join(
            f'<Profiles token="{name}"><Name>{name}</Name><VideoEncoderConfiguration><Encoding>H264</Encoding>'
            f"<Resolution><Width>{w}</Width><Height>{h}</Height></Resolution></VideoEncoderConfiguration>"
            f"<PTZConfiguration/></Profiles>"
            for name, w, h in STREAMS
        )
    if question == "GetStreamUri":
        return f"<R><Uri>rtsp://{host.split(':')[0]}:8554/{value(text, 'ProfileToken')}</Uri></R>"
    if question == "GetPresets":
        return "".join(f'<Preset token="{i}"><Name>{escape(p)}</Name></Preset>' for i, p in enumerate(presets))
    if question == "SetPreset":
        presets.append(value(text, "PresetName"))
    speed = " ".join(re.findall(r'<(?:PanTilt|Zoom) [^>]*?((?:[xy]="[^"]*" ?)+)', text))
    print(question, speed or value(text, "PresetToken") or value(text, "PresetName"), flush=True)
    return "<R/>"


class Camera(BaseHTTPRequestHandler):
    def do_POST(self):
        text = self.rfile.read(int(self.headers["content-length"])).decode()
        body = answer(text, self.headers["host"], self.path)
        body = f'<s:Envelope xmlns:s="s" xmlns:ter="t"><s:Body>{body}</s:Body></s:Envelope>'.encode()
        self.send_response(200)
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_PUT(self):
        word = self.path.strip("/")
        known = word in TOPICS
        if known:
            print("told", word, flush=True)
            tell(word, "true")
            threading.Timer(3, tell, (word, "false")).start()
        self.send_response(204 if known else 404)
        self.end_headers()

    def log_message(self, *_):
        pass


ThreadingHTTPServer(("", int(sys.argv[1]) if len(sys.argv) > 1 else 80), Camera).serve_forever()
