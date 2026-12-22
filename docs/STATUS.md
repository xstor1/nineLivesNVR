# Status

**Milestone:** M0, test environment. Finished, waiting for the owner's approval. M1 has not started.

## Results of M0

- `testbed/run.sh` starts 16 cameras, runs a fault scenario and writes a report with one command.
- The ten-minute `full` scenario passes: 13 faults, no unexplained problem ([report](reports/2026-12-22-full.md)).
- A separate Frigate 0.16.3 on the same cameras used 1.95 GB of VRAM, 4.5 GB of RAM and 2.2 CPU threads
  at 51 detections/s ([report](reports/2026-12-22-frigate-0.16.3.md)).
- The detection evaluation works on hand-made examples. It has not been used on real annotations.

## Next step

Approval of M0, then M1 (recording). Start with these two, because the 24-hour test depends on them:

1. Compare segments while the test is running. Reading 10 GB back from the busy hard disk took about three
   minutes; a day of recording would take hours.
2. Choose the disk limit for the test. A day of 16 cameras is about 1.3 TB, the agreed limit is 1 TB.

## Open points

- Human annotations are missing. MEVA's annotations cover only objects in selected activities, so they
  cannot measure recall. The owner has to provide or approve a set.
- In one early run a camera was not recorded at all. 1,120 recorder starts did not reproduce it and the cause
  is unknown. The clock library is now loaded into FFmpeg only, the recorder retries, and its log is
  kept with the results.
- "Clock step" moves the clock of the recorder. A camera with a wrong clock is not simulated yet.
- Limits beyond the original assignment (half of what Frigate needs) are proposed, not approved.

## Decisions

See [adr/](adr). ADR 0008 is accepted; the others are directions to be confirmed by measurement.

## Reference machine

i5-10600, 46 GB RAM, RTX 2060 Super, driver 550.163.01, Debian 13. It also runs a production Frigate
instance and other services, which must not be touched. Tests may use at most 1 TB on its recording disk.
Real cameras must not be contacted until the owner allows it. The driver will be upgraded before M2.

Observed there: 16 cameras, 4K H.264, about 120 Mbit/s in total (1.3 TB per day). Two cameras send
keyframes up to minutes apart. H.265 used to show grey areas and was switched off.
