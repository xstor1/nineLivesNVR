# nvr

A local-first network video recorder with on-device object detection, written in Rust.
`nvr` is a working title.

Status: milestone M1, recording. It records, plays back and shows live video. Detection comes with M2.
It has not been used with real cameras yet. See [docs/STATUS.md](docs/STATUS.md).

- **Recording comes first.** `nvr record` is a process of its own. Nothing the web or, later, the detection
  does can interrupt it. Video is stored as the camera sends it, H.264 or H.265, without audio.
- **Power cuts cost seconds.** Files are written in one-second fragments that stay playable. The index is
  rebuilt from the files if it is lost.
- **Everything is local.** No cloud, no account, no external scripts or fonts.

## Try it

You need Linux with Docker Compose and cameras with RTSP.

```bash
mkdir -p data && cp nvr.example.toml nvr.toml && chmod 600 nvr.toml   # then fill in your cameras
export NVR_RECORDINGS=/path/to/a/big/disk
docker compose build
docker compose run --rm record check                   # explains mistakes in the file
docker compose up -d
```

The web is at <http://localhost:8080>. It listens on this computer only. To open it to others, add a user:
[nvr.example.toml](nvr.example.toml) shows how.

TCP is the default and the recommended way to receive cameras. With UDP a busy network or computer can lose
single frames; `nvr` then marks the segment and continues.

## Development

| Path | |
|---|---|
| `crates/config`, `crates/index` | configuration, database of segments |
| `crates/record` | receiving, writing, retention, recovery |
| `crates/api`, `web` | HTTP interface, pages |
| `crates/testkit`, `testbed` | [simulated cameras, faults and measurements](testbed/README.md) |
| `docs/adr` | decisions and their reasons |

```bash
cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
cd web && npm ci && npm run build && npm test
```

Licensed under [Apache-2.0](LICENSE). Third-party components: [THIRD_PARTY.md](THIRD_PARTY.md).
