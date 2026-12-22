# Third-party components

## Test environment (not shipped with the product)

| Component | Licence | Use |
|---|---|---|
| [MediaMTX](https://github.com/bluenviron/mediamtx) | MIT | simulated RTSP cameras |
| FFmpeg (Debian build) | GPL-2.0-or-later | preparing clips, publishing, reference recorder; run as a separate program |
| libfaketime | GPL-2.0-only | clock-step fault, preloaded into the reference recorder only |
| [MEVA dataset](https://mevadata.org) clips | CC BY 4.0 | source video, downloaded by script |

MEVA attribution: "Multiview Extended Video with Activities" (MEVA) dataset by Kitware Inc. and the
Intelligence Advanced Research Projects Activity (IARPA), CC BY 4.0. Clips are cut, rescaled and re-encoded.

## Rust crates

Licences are enforced by `deny.toml` in CI.

## Models

None yet. See [ADR 0003](docs/adr/0003-detection-model.md).
