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

## Shipped programs

| Component | Licence | Use |
|---|---|---|
| [go2rtc](https://github.com/AlexxIT/go2rtc) 1.11 | MIT | live view; a separate process in its own container, unchanged |
| Debian 13 base image | various | container image |

## Web pages

| Component | Licence | Use |
|---|---|---|
| [Svelte](https://svelte.dev) | MIT | compiled into the pages |
| [hls.js](https://github.com/video-dev/hls.js) | Apache-2.0 | playback of recordings |
| [Host Grotesk](https://github.com/Element-Type/HostGrotesk) | OFL-1.1 | font, packaged by Fontsource, served by `nvr api` itself |

Vite, TypeScript and svelte-check are used only to build them. The licence texts of what is shipped are
in `/usr/share/doc/nvr` of the image.

## Rust crates

| Component | Licence | Use |
|---|---|---|
| [retina](https://github.com/scottlamb/retina) | MIT or Apache-2.0 | receiving RTSP |
| tokio, tokio-tungstenite, futures | MIT (or Apache-2.0) | networking |
| axum, tower, tower-http | MIT | web server |
| rusqlite with bundled SQLite | MIT; SQLite is in the public domain | index |
| argon2, getrandom | MIT or Apache-2.0 | passwords and sessions |
| serde, serde_json, toml, clap, jiff, url, anyhow, tracing | MIT or Apache-2.0 | configuration, time, errors, logging |

The full list with exact versions is in `Cargo.lock`; `deny.toml` enforces the licences in CI.

## Models

None yet. See [ADR 0003](docs/adr/0003-detection-model.md).
