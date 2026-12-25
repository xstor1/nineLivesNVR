# Test environment

Sixteen simulated RTSP cameras, scripted faults and measurements. One command does everything:

```bash
testbed/run.sh smoke
```

The first run downloads about 750 MB of source video and encodes it, which takes several minutes.
Only Docker is needed on the host. With the NVIDIA Container Toolkit, GPU use is measured too.

| Scenario | Purpose |
|---|---|
| `clean` | no faults; any reported problem is an error of the environment |
| `smoke` | every kind of fault once, about four minutes |
| `full` | ten minutes with repeated and overlapping faults (default) |
| `nvr-smoke`, `nvr-full`, `nvr-day` | the same faults against `nvr record`, which is also killed |
| `nvr-detect` | `nvr-full` with `nvr analyze` on all cameras; needs an NVIDIA card |
| `nvr-capacity` | how many pictures per second the card can do |
| `frigate` | the same cameras recorded by a separate Frigate instance |

Results are written to `testbed/data/runs/<time>-<scenario>/`: `report.md`, `summary.json`,
`metrics.csv` and `anomalies.csv`. The command fails if the recording has a problem that no injected
fault explains.

Useful options and settings:

- `TESTBED_DATA=/path` selects the working directory. It needs space for the clips and one run
  (about 0.9 GB per minute).
- `--max-gb` (default 100) and `--min-free-gb` (default 50) stop a run before it fills the disk.
- `--keep-recordings` keeps the video for inspection.
- `--frigate-model /path/model.onnx` is required by the `frigate` scenario. No model is included.

## A camera that loses its keyframes

`testbed/lossy.py PORT HOST CAMERA_PORT` stands between a simulated camera and `nvr` and drops every H.264 keyframe but
the first of a connection. A real camera behaved like this. It is not a part of the scenarios yet.

## Disks that fill up or break

`sudo testbed/broken-disk.sh` records onto small disks with Btrfs and ext4 until they are full, and with an index whose file
system stops with an error. It makes the disks in files and needs root to mount them, so use a computer of its own. It takes
about 15 minutes. `testbed/full-disk.sh` is shorter and needs no root: another program fills the disk.

GitHub runs `broken-disk.sh` and the scenario `nvr-smoke` for every pull request that changes recording, see
`.github/workflows/testbed.yml`.

## How recordings are checked

Cameras send prepared files without re-encoding. After a run, the compressed picture data of every
recorded frame is hashed and matched with those files. This shows exactly which frames are missing or
altered, and which intact frames cannot be decoded because they depend on a lost one. The recorder's
own index is not used.

A problem counts as explained if it falls into the time of a fault on the same camera, plus 30 seconds
and one keyframe interval for recovery.

## A real Home Assistant

`testbed/home-assistant.py` starts Home Assistant and a broker, connects `nvr api` with them and looks at what appears: the
sensors, the picture and the words of an event, and that cameras go away when they are removed. The events are invented, no
camera is needed. It needs Docker and the ports 1883, 8123 and 18080. GitHub runs it when that part of the program changes.

## Evaluating detections

```bash
docker run --rm -v "$PWD:/work" testbed:local testkit eval --truth /work/truth.json --detections /work/detections.json
```

Both files use the COCO format. The annotations must contain
`"info": {"annotation_source": "human", "approved_by": "..."}`. Output of a model is never ground truth.
MEVA's own annotations cover only objects that take part in selected activities, so they cannot be used
to measure recall.

## Safety on a shared machine

The runner needs the Docker socket, which is equivalent to root access. It only changes containers that
carry its own label, gives them a low CPU weight and an isolated network without internet access. The
`packet_loss` fault makes the kernel load the `sch_netem` module.
