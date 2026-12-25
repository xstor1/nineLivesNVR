# Notes for coding agents

Ninelives is a video recorder for security cameras with detection on an NVIDIA card. People rely on it to have the
recording when something happened. Read this before you change anything; [CONTRIBUTING.md](CONTRIBUTING.md) has the
map of the directories, and `docs/adr` tells why things are as they are.

## What matters, in this order

1. **Recordings are never lost.** 2. It runs for weeks without a hand. 3. Detections are right. 4. It needs little of the
computer. 5. Everything else, features included. Never trade an earlier one for a later one.

## How it works

One binary, `nvr`, and three processes in containers of their own. They meet only in SQLite databases and files:

| | reads | writes |
|---|---|---|
| `nvr record` | cameras (`receive`), settings | MP4 files, `recorder.db` |
| `nvr analyze` | small streams, recordings, settings | `events.db`, `views/`; needs the card |
| `nvr api` | all databases, recordings, what cameras tell by ONVIF | settings, `known.db` (people and plates), `log.db` (who did what), exports; serves `web/` and sends messages |

go2rtc runs beside for the live view and for cameras without RTSP. A crash of `analyze` or `api` must not be noticed by
`record`. So `record` never waits for them, and nothing it needs may depend on the card, the web or the network.

Settings are `nvr.toml`, written by hand. What the web saves is in `<data>/cameras.toml` and `<data>/settings.toml`, and
replaces the same parts. All processes notice changes themselves (`config::Watch`).

## Checks

All of these have to pass before you say that something is done:

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cd web && npm ci && npm run build && npm test
shellcheck install.sh        # if you changed it
```

- One crate: `cargo test -p events`. One test: `cargo test -p events name_of_the_test`.
- They need neither a card nor a camera. Changes in `crates/gpu`, or in how pictures get to it, also need
  `cargo test -p gpu -- --ignored` on a computer with an NVIDIA card. If you have none, **say that it was not run**.
- Changes in receiving or writing deserve `testbed/run.sh nvr-smoke`: simulated cameras that are broken on purpose. Only
  Docker is needed. See [testbed/README.md](testbed/README.md).
- `npm test` is Node's own runner, not vitest. The tests cover `web/src/*.ts`; what is in `.svelte` files has to be
  looked at in a browser.

## Rules

- **A corrected mistake comes with a test that fails without the correction.** Do not weaken a test to make it pass.
- Data from outside (cameras, files, settings, requests) never ends a process. `unwrap()` and `expect()` are denied by
  clippy outside of tests.
- `unsafe` only in `crates/gpu`, each with a `// SAFETY:` comment.
- Every queue has a limit. The analysis may drop pictures and counts them. The recorder does not drop video on purpose.
- **Passwords never get into logs, errors, answers of the API, arguments of processes or git.** Addresses of cameras contain
  them. Use `Secret` and what `config` offers for showing an address. The web gets `[hidden]` instead.
- Video is stored as it comes. Nothing that would encode it again.
- Databases change only by a new migration at the end of the list. Never edit an old one; installations have run it.
- New dependencies and models need a licence that `deny.toml` allows and a line in `THIRD_PARTY.md`. Nothing by
  Ultralytics (AGPL). Python is for exporting and measuring models only.
- The name of the program is in `crates/config/src/lib.rs` (`APP_NAME`, `TITLE`). Do not write it into other code.
- Code, comments, documents and the page are in English, in short plain sentences. Comments say why, not what.
- The page is minimalist: cards, neutral colours from `web/src/app.css`, light and dark. Look at it in both and on the
  width of a phone.
- Documents claim only what was run. Write "not tested" where it was not. `docs/STATUS.md` is kept current.
- Settings shown in `nvr.example.toml` are tested against the program. Change both together.

## Easy to get wrong

- Changing a camera restarts only that camera in `record`, but the whole of `analyze`.
- `nvr analyze` ends with `gpu::exit_now`, because the driver can hang while it cleans up. Do not return from `main` there.
- Cameras lie: about their clock, their frame rate and the order of pictures. Many do not say that they never reorder
  pictures, and a decoder that waits for that delays detection by a second.
- Recorded time runs with the clock of the camera and is led back to the clock of the computer in small steps
  (`crates/receive/src/timeline.rs`). Either can jump.
- A file of a recording can still be growing while it is read.
- `analyze` runs ONNX Runtime 1.26, the last one for CUDA 12. A newer one needs a newer driver than many people have.
- Events can go on after they ended: somebody who comes back continues the same event. Do not treat `end_ms` as final.
- `install.sh` is run through a pipe and again as an update. It must never overwrite settings or recordings.

## Do not

- connect to cameras, or stop, update or delete an installation you find on the computer, unless you were asked to;
- put recordings, pictures of people or real settings into the repository, an issue or a request to a service. Pictures in
  the documents show simulated cameras only;
- change a limit or a decision from `docs/adr` in passing. Say why, and let the owner decide.
