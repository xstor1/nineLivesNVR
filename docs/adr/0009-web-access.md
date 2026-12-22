# ADR 0009: Web access, playback and live view

Status: accepted in M1

**Access.** If a user is configured, every request needs a login, including requests from localhost.
Without users the server refuses to start on anything but a loopback address and answers only requests whose
`Host` is loopback. The simpler rule "localhost needs no login" would open the system to everyone as soon as
somebody puts a reverse proxy on the same machine.

**Playback.** HLS playlists over the recorded files, played by `hls.js` (Apache-2.0) or natively. Nothing is
transcoded or remuxed. Whether H.265 plays depends on the browser and its hardware.

**Live view.** go2rtc runs as a separate process on localhost and is reached only through a WebSocket proxy in
`api`. The proxy passes on nothing but the video handshake and data: go2rtc's error messages may contain
camera URLs including passwords. `nvr go2rtc-config` generates its configuration with only the needed modules.

The grid shows substreams. The page of one camera starts with the substream as well, because it appears at
once, and replaces it with the main stream when that has begun to play. Browsers that cannot play the main
stream (often H.265) stay with the substream. The main stream is a second connection to the camera, open
only while somebody watches.

**Pages.** Svelte, built to static files; no script, style or font comes from elsewhere. The text is English
only. Times are shown in the zone of the viewer, 24-hour. The look and the behaviour follow
[the review with test personas](../ux-review.md).
