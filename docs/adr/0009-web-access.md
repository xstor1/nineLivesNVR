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
