# 0015: Finding streams, turning cameras, and cameras without RTSP

Status: proposed, 2026-12-23

## Decision

**ONVIF in a crate of our own.** The recorder needs six questions of it: capabilities, profiles, stream addresses, moving,
stopping and positions. The libraries for Rust are either generated from the whole standard or abandoned. The answers are
read with roxmltree, which refuses the tricks known from XML.

- *Find streams* asks the usual ports, fills in the largest stream for recording and the one closest to 640 pixels for
  detection. Nobody has to look for addresses in manuals.
- *Add camera* asks the network which cameras are there (WS-Discovery, added on 25 December 2026): a question to all devices,
  without a login, in every network of the server. The address is the one from which the answer came. **Networks behind a router
  are not searched.** That would mean asking every address there, and a router that takes this for an attack could lock out the
  server, the recording included.
- A camera answers with addresses of its services. Only their paths are used, with the host that the person entered. The
  password never travels as plain text: a camera that wants it so is refused.
- **A camera that turns has to be told again every second.** ONVIF knows a time limit, but not every camera keeps to it, so
  the server stops a camera two seconds after the last order, too. A closed page or a broken Wi-Fi cannot leave it turning.
- Following people automatically, as Frigate can, is left out: it needs calibration for each camera, and while the camera
  follows one person it does not see the rest.

**Everything that is not RTSP goes through go2rtc**, which runs beside for the live view anyway: RTSPS, RTMP, HTTP (FLV,
MPEG-TS, HLS with MPEG-TS), DVRIP and Bubble. It hands the video on as RTSP on the same computer, unchanged. Its modules
that run programs stay off, and addresses are accepted only with these protocols.

RTSP cameras are still recorded directly. For the others, recording depends on go2rtc: it restarts when cameras are changed
on the web, which costs them some seconds. MJPEG cannot be recorded, because that would need encoding.

**HLS is for recording, not for detection.** It sends a second or more of video at once. The model takes the newest picture of
each camera, so in a trial two thirds of the chosen pictures were replaced before their turn. RTMP and FLV do not have this
problem.

## Tested

Finding streams, turning, positions and the stop after a lost page: against a simulated camera (`testbed/camera/onvif.py`)
and the example of the login in the ONVIF guide. Being found in the network: a simulated camera in a network of Docker. The
cameras of the owner are behind a router and did not answer, as expected, so **no real camera was found this way yet**. RTMP and HLS: recorded and analysed from a simulated camera. **Not tested
with a real camera that turns, nor DVRIP, Bubble and RTSPS.**
