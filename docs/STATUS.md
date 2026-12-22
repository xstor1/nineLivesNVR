# Status

**Milestone:** M1, recording. Developed and tested except for the 24-hour test, which the owner has postponed.
M0 is approved. On the owner's wish work continues with M2, detection, without waiting for the approval of M1.

## Results of M1

Measured on the reference machine below, with simulated cameras. Real cameras have not been contacted.

| Requirement | Result |
|---|---|
| 24 hours, 16 cameras, no gap outside planned outages | **Not run.** An 11-minute run with 16 cameras and 15 faults has passed: [report](reports/2026-12-22-nvr-full.md) |
| After `kill -9` at most the last unfinished segment is lost | at most 1.1 s of video lost, earlier files play |
| Recording continues within 30 s after a camera returns | after 4.9 to 6.1 s |
| A full disk does not end the process | `testbed/full-disk.sh` passes; the same process records again once there is space |
| A crash of the web does not interrupt recording | the web and the live view were killed with four cameras running; no gap in the recordings |
| Understandable errors in the configuration | `nvr check` names the place and the mistake; covered by tests |
| Camera passwords stay out of logs, API and arguments | `testbed/deployment.sh` passes |

The recorder used 24 % of one CPU thread and 66 MB of memory for 16 cameras, and no GPU.

The pages were tried in a browser with four live 4K cameras (H.264 and H.265): login, overview, live view,
playback, stepping by frame, speeds, a lost camera, a stopped recorder, phone size. Full screen could not be
tried, because the browser used for the test does not support it. How the design was reviewed, and by whom:
[ux-review.md](ux-review.md).

## Not done or limited

- The 24-hour and 72-hour tests. "Runs for weeks" is therefore a goal, not a finding.
- Audio is not recorded.
- UDP cameras can lose single frames when the computer is overloaded. A larger receive buffer needs a system
  setting (`net.core.rmem_max`), which has not been changed. TCP is the default and does not have this problem.
- If a camera's video is held up for more than a minute after connecting, or its own clock runs ahead by a few
  seconds, recorded times may be off until the next file.

## Before M2

- Human annotations are missing. MEVA's annotations cover only objects in selected activities, so they
  cannot measure recall. The owner has to provide or approve a set.
- The driver upgrade interrupts the production Frigate, so it needs the owner's consent and a time.
- Limits beyond the original assignment (half of what Frigate needs) have been accepted: 1 GB of VRAM,
  2.2 GB of RAM, 1.1 CPU threads.

## Results of M0

- `testbed/run.sh` starts 16 cameras, runs a fault scenario and writes a report with one command
  ([report](reports/2026-12-22-full.md)).
- A separate Frigate 0.16.3 on the same cameras used 1.95 GB of VRAM, 4.5 GB of RAM and 2.2 CPU threads
  at 51 detections/s ([report](reports/2026-12-22-frigate-0.16.3.md)).
- The detection evaluation works on hand-made examples. It has not been used on real annotations.

## Decisions

See [adr/](adr).

## Reference machine

i5-10600, 46 GB RAM, RTX 2060 Super, driver 550.163.01, Debian 13. It also runs a production Frigate
instance and other services, which must not be touched. Tests may use at most 1 TB on its recording disk.
Real cameras must not be contacted until the owner allows it.

Observed there: 16 cameras, 4K H.264, about 120 Mbit/s in total (1.3 TB per day). Two cameras send
keyframes up to minutes apart. H.265 used to show grey areas and was switched off.
