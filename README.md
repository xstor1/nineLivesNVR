# nvr

A local-first network video recorder with on-device object detection, written in Rust.
`nvr` is a working title.

Status: in development. It records, plays back, shows live video, finds people, vehicles, dogs and cats, and
searches and describes what it has found.
It has seen a real camera only for minutes, and tests longer than minutes are still to be done. See [docs/STATUS.md](docs/STATUS.md).

- **Recording comes first.** `nvr record` is a process of its own. Nothing the web or the detection
  does can interrupt it. Video is stored as the camera sends it, H.264 or H.265, without audio.
- **Power cuts cost seconds.** Files are written in one-second fragments that stay playable. The index is
  rebuilt from the files if it is lost.
- **Detection stays on the graphics card.** Pictures are decoded, scaled and analysed there, in batches over all
  cameras. Sixteen cameras need about 0.7 GB of its memory and less than half of one CPU thread.
- **Everything is local.** No cloud, no account, no external scripts or fonts.

## The web

- Live view of many cameras. Pictures move where something happens, so 32 of them do not wear out the computer.
- A time bar over the recordings with marks for events, playback from a quarter of the speed to eight times, and steps
  from event to event.
- Saving a part of a recording as an MP4 file or one picture.
- Events filtered by kind, camera, zone, days, hours and length, and an overview of which hour was busy.
- What the recordings take and for how many days the disk is enough.
- Zones and ignored areas drawn on the live picture; the page gives you the lines for `nvr.toml`.
- Groups: `group = "Outside"` in `nvr.toml` lets you show some of the cameras together.

## Try it

You need Linux with Docker Compose and cameras with RTSP.

```bash
mkdir -p data exports && cp nvr.example.toml nvr.toml && chmod 600 nvr.toml   # then fill in your cameras
export NVR_RECORDINGS=/path/to/a/big/disk
docker compose build
docker compose run --rm record check                   # explains mistakes in the file
docker compose up -d
```

The web is at <http://localhost:8080>. It listens on this computer only. To open it to others, add a user:
[nvr.example.toml](nvr.example.toml) shows how.

### Detection

You need an NVIDIA card, driver 550 or newer and the
[NVIDIA Container Toolkit](https://docs.nvidia.com/datacenter/cloud-native/container-toolkit/latest/install-guide.html).
So far it has been run on an RTX 2060 Super only.

```bash
echo COMPOSE_PROFILES=analyze >> .env
docker compose build                                   # downloads about 4 GB
docker compose up -d
```

Another model can be chosen before building, for example with `echo DETECTOR=rfdetr-m >> .env`. It is more precise, but
read [why it is not the default](docs/adr/0003-detection-model.md) first.

Cameras with a second stream (`sub`) are analysed. Objects, scores, zones and masks are set in `nvr.toml`,
[nvr.example.toml](nvr.example.toml) shows them all. Events are at <http://localhost:8080/#events>.

### Searching

The page of events finds pictures by a description in English, such as "man with a red backpack". It is a part of
the detection image, needs no settings, runs on the processor and can be switched off in `[search]`. New events can
be searched after a few seconds. The best matches come first; there are always some, even if nothing really fits.

### Descriptions

A small language model can describe every event in a sentence or two and give a second opinion on what the detector
reported. It is off by default and needs about 2.3 GB of memory on the card:

```bash
echo COMPOSE_PROFILES=analyze,describe >> .env         # instead of the line above
docker compose build                                   # downloads about 2.5 GB more
docker compose up -d
```

and in `nvr.toml`

```toml
[describe]
server = "http://127.0.0.1:8081"
```

Everything runs on your computer. Any other server that speaks the protocol of OpenAI and understands pictures should
work as well. Events where the model does not see the object are marked with a question mark, never deleted.

### Metrics

`http://localhost:8080/metrics` has measurements for Prometheus. If a user is set, it asks for the name and
password (`basic_auth` in the configuration of Prometheus).

### Cameras

TCP is the default and the recommended way to receive cameras. With UDP a busy network or computer can lose
single frames; `nvr` then marks the segment and continues.

## Development

| Path | |
|---|---|
| `crates/config`, `crates/index` | configuration, database of segments |
| `crates/media` | video files: writing, checking, cutting clips |
| `crates/receive`, `crates/record` | receiving; writing, retention, recovery |
| `crates/gpu` | decoding, scaling and the model on the graphics card; the only place with `unsafe` |
| `crates/analyze`, `crates/events` | motion, detection, following objects; database of events |
| `crates/search` | pictures and questions as vectors that can be compared |
| `crates/machine` | how busy the computer and its processes are |
| `crates/api`, `web` | HTTP interface, pages |
| `crates/testkit`, `testbed` | [simulated cameras, faults and measurements](testbed/README.md) |
| `models` | export of the models and measuring of their accuracy |
| `docs/adr` | decisions and their reasons |

```bash
cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
cd web && npm ci && npm run build && npm test
```

Licensed under [Apache-2.0](LICENSE). Third-party components: [THIRD_PARTY.md](THIRD_PARTY.md).
