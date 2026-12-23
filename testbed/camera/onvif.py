#!/usr/bin/env python3
"""A camera that can be turned, as far as ONVIF is concerned.

Runs beside the simulated streams and prints every order. The login is that of
the streams: ONVIF_USER and ONVIF_PASSWORD.
"""

import base64
import hashlib
import os
import re
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from xml.sax.saxutils import escape

USER = os.environ.get("ONVIF_USER", "")
PASSWORD = os.environ.get("ONVIF_PASSWORD", "")
STREAMS = [("main", 3840, 2160), ("sub", 640, 480)]
presets = ["Gate", "Garden"]


def value(text, name):
    found = re.search(rf"<(?:\w+:)?{name}\b[^>]*>([^<]*)<", text)
    return found.group(1) if found else ""


def allowed(text):
    if not USER:
        return True
    nonce = base64.b64decode(value(text, "Nonce"))
    proof = hashlib.sha1(nonce + (value(text, "Created") + PASSWORD).encode()).digest()
    return value(text, "Username") == USER and value(text, "Password") == base64.b64encode(proof).decode()


def answer(text, host):
    question = re.search(r"Body>\s*<(?:\w+:)?(\w+)", text).group(1)
    if question == "GetSystemDateAndTime":
        return "<R/>"
    if not allowed(text):
        return "<s:Fault><s:Code><s:Subcode><s:Value>ter:NotAuthorized</s:Value></s:Subcode></s:Code></s:Fault>"
    if question == "GetCapabilities":
        return (
            f"<R><Media><XAddr>http://{host}/onvif/media</XAddr></Media>"
            f"<PTZ><XAddr>http://{host}/onvif/ptz</XAddr></PTZ></R>"
        )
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
        body = answer(text, self.headers["host"])
        body = f'<s:Envelope xmlns:s="s" xmlns:ter="t"><s:Body>{body}</s:Body></s:Envelope>'.encode()
        self.send_response(200)
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_):
        pass


ThreadingHTTPServer(("", int(sys.argv[1]) if len(sys.argv) > 1 else 80), Camera).serve_forever()
