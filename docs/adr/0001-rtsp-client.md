# ADR 0001: RTSP client

Status: accepted in M1

**Decision:** `retina` 0.4 (MIT/Apache-2.0), without an FFmpeg fallback.

It is a Rust library used in production by Moonfire NVR, supports H.264 and H.265, reports packet loss and
returns ready-made MP4 sample entries. The recorder therefore needs no FFI and no child processes.

- TCP is the default. UDP can be selected per camera; retina calls it experimental.
- Timestamps are not enforced by retina, because it would reject streams with B-frames.
  The recorder handles jumps itself.
- Only video is recorded for now. Audio tracks are ignored and a log line says so.
- AV1 and other codecs are refused with an error that names the camera setting to change.
