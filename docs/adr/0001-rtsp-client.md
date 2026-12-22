# ADR 0001: RTSP client

Status: proposed, decided in M1

**Direction:** `retina` (MIT/Apache-2.0), with FFmpeg's demuxer as fallback.

It is a Rust library used in production by Moonfire NVR, supports H.264 and H.265, and exposes
packet loss, which lets us mark damaged footage instead of silently storing it. Its UDP support is
documented as experimental, so TCP stays the default.

**To verify in M1:** H.265 with long GOPs, reconnects and packet loss against the testbed.
