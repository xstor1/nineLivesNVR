# Contributing

Thank you for looking in here. Mistakes with a way to reproduce them, and reports from cameras and graphics cards nobody
has tried yet, help as much as code. Never attach recordings of other people or files with passwords.

## Sending a change

Anybody can send one; you need no permission for it.

1. For something larger, open an [issue](https://github.com/xstor1/nineLivesNVR/issues) or a
   [discussion](https://github.com/xstor1/nineLivesNVR/discussions) first, so that nobody works for nothing.
2. Fork the repository, make a branch and run the [checks](#checks).
3. Open a pull request to `main` and say what it changes and what you have tried.

The checks run by themselves. If it is your first pull request, they wait until the owner starts them. The owner,
[@xstor1](https://github.com/xstor1), looks at every pull request and decides what is merged.

## What matters, in this order

1. Recordings are never lost.
2. It runs for weeks without a hand.
3. Detections are right.
4. It needs little of the computer.
5. Everything else.

A change that improves one at the cost of an earlier one will not be accepted.

## Where things are

| Path | |
|---|---|
| `crates/receive`, `crates/record` | receiving; writing, retention, recovery |
| `crates/media` | video files: writing, checking, cutting |
| `crates/config`, `crates/index`, `crates/events` | settings; databases of recordings and of events |
| `crates/gpu` | decoding, scaling and models on the graphics card; the only place with `unsafe` |
| `crates/analyze` | motion, detection, following objects |
| `crates/search`, `crates/recognise` | searching by description; number plates, faces, cats and dogs |
| `crates/notify`, `crates/onvif`, `crates/import` | messages and MQTT; finding and turning cameras and what they notice themselves; settings of Frigate |
| `crates/copies` | copies of recordings in another place |
| `crates/api`, `crates/machine`, `web` | HTTP interface; how busy the computer is; pages in Svelte |
| `home-assistant` | [an automation that people import into Home Assistant](docs/guide.md#home-assistant-and-mqtt), tried by `testbed/home-assistant.py` |
| `monitoring` | [an overview for Grafana and alerts for Prometheus](docs/guide.md#measurements), tried by `testbed/monitoring.py` |
| `crates/testkit`, `testbed` | [simulated cameras, faults and measurements](testbed/README.md) |
| `models` | export of models and measuring of their accuracy; the only Python |
| `install.sh`, `update` | installing and updating; the script behind the button for updates, tried by `testbed/update.sh` |
| `docs/api.md` | what other programs can ask for; tested against the program |
| `docs/adr`, `docs/reports` | decisions and their reasons; what was measured |

`nvr record`, `nvr analyze` and `nvr api` are one program and three processes. They meet only in databases and files, so
one that crashes takes nobody along.

## Checks

```bash
cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
cd web && npm ci && npm run build && npm test
```

Neither a camera nor a graphics card is needed for them. Tests on a card are marked `#[ignore]` in `crates/gpu/tests`.
`testbed/run.sh smoke` records simulated cameras and breaks them on purpose.

## Rules

- A corrected mistake comes with a test that fails without the correction.
- Data from outside never ends a process: no `unwrap()` or `expect()` on it.
- Queues have a limit. Dropped pictures of the analysis are counted, recorded video is never dropped on purpose.
- New dependencies and models need a licence compatible with Apache-2.0 and a line in
  [THIRD_PARTY.md](THIRD_PARTY.md). `cargo deny check licenses` has to pass. AGPL is not possible, which rules out
  models by Ultralytics.
- Documents claim only what was run. "Not tested" is a good sentence.
- A decision that others will ask about gets a page in `docs/adr`.

By contributing you agree that your work is licensed under [Apache-2.0](LICENSE).
