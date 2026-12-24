# ADR 0009: Web access, playback and live view

Status: accepted in M1

**Access.** If a user is configured, every request needs a login, including requests from localhost.
Without users the server refuses to start on anything but a loopback address and answers only requests whose
`Host` is loopback. The simpler rule "localhost needs no login" would open the system to everyone as soon as
somebody puts a reverse proxy on the same machine.

**Some cameras only.** A viewer can have a list of cameras (`cameras` of `[[api.user]]`). Added on 24 December 2026.

- The server decides, not the page, and in one place before anything else runs. What is not on the list of permitted
  addresses is refused, so something new stays hidden until somebody has thought about it.
- Answers about several cameras contain only the permitted ones. For everything of another camera the answer is "not
  found", as if it did not exist: recordings, live view, events and their pictures, exports. It also cannot be an example for
  similar events, because even the order of the answer would tell something.
- Not only pictures tell something. Limited people do not get the state of the computer, the storage, the measurements, the
  pictures of known people and named plates, because these come from all cameras, nor whether somebody is at home.
- They do get the names of known people, because events of their cameras show them.
- Cameras that are added later stay hidden. A change counts for the next request, and ends a live view that
  is open within seconds.
- An admin sees everything. A list for an admin is a mistake in the settings, because it would protect nothing.

**Playback.** HLS playlists over the recorded files, played by `hls.js` (Apache-2.0) or natively. Nothing is
transcoded or remuxed. Whether H.265 plays depends on the browser and its hardware.

**Live view.** go2rtc runs as a separate process on localhost and is reached only through a WebSocket proxy in
`api`. The proxy passes on nothing but the video handshake and data: go2rtc's error messages may contain
camera URLs including passwords. `nvr go2rtc-config` generates its configuration with only the needed modules
and a random password for its API, which would otherwise tell the configuration to every program on the computer.

The grid shows substreams. The page of one camera starts with the substream as well, because it appears at
once, and replaces it with the main stream when that has begun to play. Browsers that cannot play the main
stream (often H.265) stay with the substream. The main stream is a second connection to the camera, open
only while somebody watches.

**Pages.** Svelte, built to static files; no script, style or font comes from elsewhere. The text is English
only. Times are shown in the zone of the viewer, 24-hour. The look and the behaviour follow
[the review with test personas](../ux-review.md).
