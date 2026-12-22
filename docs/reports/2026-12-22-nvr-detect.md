# Test report: nvr-detect

**Result: PASS**, 0 problems not explained by a fault

- Recorder: nvr record and nvr analyze
- Command: `testkit run --data /mnt/frigate-media/nvr-test --scenario nvr-detect --name 20261222T215236Z-nvr-detect --max-gb 1000 --min-free-gb 1500 --analyze-image nvr-analyze:local`
- Measured period: 660 s, 16 cameras
- Recorded data: 10.5 GB
- CPU: Intel(R) Core(TM) i5-10600 CPU @ 3.30GHz, 12 threads
- GPU: NVIDIA GeForce RTX 2060 SUPER, driver 550.163.01
- Kernel: 6.12.63+deb13-amd64

## Recording

Undecodable frames are intact but depend on a lost or damaged one; a player
shows them grey or smeared. A camera that restarts also starts its video from the
beginning, so frames missing after an outage or restart are not an exact count.

| camera | frames | missing | damaged | undecodable | not explained |
|---|---|---|---|---|---|
| cam01 | 10561 | 114 | 0 | 66 | 0 |
| cam02 | 9897 | 1572 | 0 | 65 | 0 |
| cam03 | 10401 | 848 | 0 | 16 | 0 |
| cam04 | 10503 | 312 | 0 | 224 | 0 |
| cam05 | 10400 | 705 | 0 | 1665 | 0 |
| cam06 | 10778 | 38 | 0 | 52 | 0 |
| cam07 | 10762 | 566 | 0 | 69 | 0 |
| cam08 | 10789 | 26 | 0 | 4 | 0 |
| cam09 | 10795 | 21 | 0 | 9 | 0 |
| cam10 | 10802 | 14 | 0 | 1411 | 0 |
| cam11 | 10397 | 195 | 0 | 41 | 0 |
| cam12 | 10522 | 294 | 0 | 234 | 0 |
| cam13 | 10758 | 499 | 0 | 2337 | 0 |
| cam14 | 10794 | 21 | 0 | 39 | 0 |
| cam15 | 10270 | 697 | 0 | 51 | 0 |
| cam16 | 10773 | 42 | 0 | 1459 | 0 |

## Faults

| at | kind | camera | duration | recording back after |
|---|---|---|---|---|
| 30 s | outage | cam02 | 30 s | 4.9 s |
| 46 s | outage | cam15 | 30 s | 4.9 s |
| 90 s | freeze | cam03 | 20 s | 6.0 s |
| 100 s | freeze | cam05 | 20 s | 6.1 s |
| 150 s | packet_loss | cam04 | 30 s | 0.0 s |
| 150 s | packet_loss | cam12 | 30 s | 0.0 s |
| 160 s | packet_loss | cam09 | 30 s | 0.0 s |
| 200 s | kill_analyzer | analyzer | 1 s | not interrupted |
| 230 s | restart | cam07 | 0 s | 0.6 s |
| 236 s | restart | cam13 | 0 s | 0.6 s |
| 280 s | resolution_change | cam01 | 40 s | 0.1 s |
| 340 s | kill | recorder | 0 s | 0.1 s, lost 1.0 s before |
| 400 s | clock_step | recorder | 30 s | not applicable |
| 450 s | kill_analyzer | analyzer | 0 s | not interrupted |
| 500 s | outage | cam02 | 20 s | 4.9 s |
| 500 s | outage | cam11 | 20 s | 5.1 s |
| 600 s | kill | recorder | 0 s | 0.2 s, lost 1.1 s before |

## Detection

dfine-s on NVIDIA GeForce RTX 2060 SUPER

| limit | result | |
|---|---|---|
| analysis did not stop | yes | ok |
| graphics memory ≤ 3.5 GB | 677 MB | ok |
| 95 % of detections stored within 0.5 s | within 0.2 s | ok |
| dropped frames < 1 % | 0.16 % | ok |
| no change of an event lost | 0 | ok |

| measured | |
|---|---|
| frames received per s | 154.5 |
| frames chosen per s | 77.1 |
| of them without motion per s | 41.4 |
| pictures through the model per s | 35.5 |
| one run of the model, mean ms | 15.5 |
| pictures per run, mean | 1.6 |
| half of the detections stored within | 0.15 s |
| damaged frames | 0 |
| dropped before decoding | 0 |
| dropped without free memory | 0 |
| dropped for a newer picture | 83 |
| lost by an error | 0 |
| events | 423 |
| detecting again after a kill | 6 s |
| detecting again after a kill | 6 s |

## Resources

| metric | mean | p95 | max |
|---|---|---|---|
| analyzer cpu_percent_of_one_thread | 27.1 | 36.4 | 99.1 |
| analyzer ram_private_mb | 1001.4 | 1010.2 | 1011.1 |
| analyzer vram_mb | 654.0 | 661.4 | 677.4 |
| cameras cpu_percent_of_one_thread | 23.3 | 27.0 | 64.3 |
| cameras ram_private_mb | 862.3 | 871.3 | 876.9 |
| gpu gpu_percent | 41.4 | 60.0 | 78.0 |
| gpu nvdec_percent | 1.2 | 2.0 | 2.0 |
| gpu vram_total_used_mb | 3390.7 | 3398.2 | 3414.2 |
| host cpu_percent | 25.7 | 42.0 | 100.0 |
| recorder cpu_percent_of_one_thread | 25.7 | 26.9 | 287.0 |
| recorder ram_private_mb | 73.4 | 167.7 | 199.0 |
| recorder vram_mb | 0.0 | 0.0 | 0.0 |
