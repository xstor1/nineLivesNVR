# Test report: nvr-capacity

**Result: PASS**, 0 problems not explained by a fault

- Recorder: nvr record and nvr analyze
- Command: `testkit run --data /mnt/frigate-media/nvr-test --scenario nvr-capacity --name 20261222T210655Z-nvr-capacity --max-gb 1000 --min-free-gb 1500 --analyze-image nvr-analyze:tmp`
- Measured period: 60 s, 16 cameras
- Recorded data: 1.4 GB
- CPU: Intel(R) Core(TM) i5-10600 CPU @ 3.30GHz, 12 threads
- GPU: NVIDIA GeForce RTX 2060 SUPER, driver 550.163.01
- Kernel: 6.12.63+deb13-amd64

## Recording

Undecodable frames are intact but depend on a lost or damaged one; a player
shows them grey or smeared. A camera that restarts also starts its video from the
beginning, so frames missing after an outage or restart are not an exact count.

| camera | frames | missing | damaged | undecodable | not explained |
|---|---|---|---|---|---|
| cam01 | 1415 | 0 | 0 | 0 | 0 |
| cam02 | 1416 | 0 | 0 | 0 | 0 |
| cam03 | 1416 | 0 | 0 | 0 | 0 |
| cam04 | 1415 | 0 | 0 | 0 | 0 |
| cam05 | 1415 | 0 | 0 | 507 | 0 |
| cam06 | 1416 | 0 | 0 | 0 | 0 |
| cam07 | 1416 | 0 | 0 | 0 | 0 |
| cam08 | 1416 | 0 | 0 | 0 | 0 |
| cam09 | 1416 | 0 | 0 | 0 | 0 |
| cam10 | 1416 | 0 | 0 | 523 | 0 |
| cam11 | 1416 | 0 | 0 | 0 | 0 |
| cam12 | 1415 | 0 | 0 | 0 | 0 |
| cam13 | 1415 | 0 | 0 | 532 | 0 |
| cam14 | 1416 | 0 | 0 | 0 | 0 |
| cam15 | 1416 | 0 | 0 | 0 | 0 |
| cam16 | 1416 | 0 | 0 | 540 | 0 |

## Detection

dfine-s on NVIDIA GeForce RTX 2060 SUPER

More pictures were asked for than the card can do, to find the limit.

| limit | result | |
|---|---|---|
| analysis did not stop | yes | ok |
| graphics memory ≤ 3.5 GB | 685 MB | ok |
| ≥ 80 pictures/s through the model | 138.9 | ok |

| measured | |
|---|---|
| frames received per s | 154.8 |
| frames chosen per s | 154.9 |
| of them without motion per s | 0.0 |
| pictures through the model per s | 138.9 |
| one run of the model, mean ms | 27.8 |
| pictures per run, mean | 4.0 |
| half of the detections stored within | 0.2 s |
| damaged frames | 0 |
| dropped before decoding | 0 |
| dropped without free memory | 0 |
| dropped for a newer picture | 961 |
| events | 40 |

## Resources

| metric | mean | p95 | max |
|---|---|---|---|
| analyzer cpu_percent_of_one_thread | 37.6 | 41.8 | 44.2 |
| analyzer ram_private_mb | 1046.7 | 1047.4 | 1047.4 |
| analyzer vram_mb | 685.4 | 685.4 | 685.4 |
| cameras cpu_percent_of_one_thread | 23.0 | 25.1 | 25.8 |
| cameras ram_private_mb | 837.3 | 849.8 | 850.6 |
| gpu gpu_percent | 97.5 | 98.0 | 98.0 |
| gpu nvdec_percent | 1.2 | 2.0 | 2.0 |
| gpu vram_total_used_mb | 3422.2 | 3422.2 | 3422.2 |
| host cpu_percent | 27.7 | 39.7 | 52.3 |
| recorder cpu_percent_of_one_thread | 24.9 | 26.3 | 28.3 |
| recorder ram_private_mb | 64.6 | 65.5 | 65.5 |
| recorder vram_mb | 0.0 | 0.0 | 0.0 |
