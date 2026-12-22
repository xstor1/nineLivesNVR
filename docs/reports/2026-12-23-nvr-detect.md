# Test report: nvr-detect

**Result: PASS**, 0 problems not explained by a fault

- Recorder: nvr record and nvr analyze
- Command: `testkit run --data /mnt/frigate-media/nvr-test --scenario nvr-detect --name 20261222T230918Z-nvr-detect --max-gb 1000 --min-free-gb 1500 --analyze-image nvr-analyze:local`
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
| cam01 | 10568 | 111 | 0 | 69 | 0 |
| cam02 | 9898 | 1567 | 0 | 65 | 0 |
| cam03 | 10540 | 279 | 0 | 50 | 0 |
| cam04 | 10508 | 311 | 0 | 219 | 0 |
| cam05 | 10557 | 262 | 0 | 1769 | 0 |
| cam06 | 10800 | 19 | 0 | 41 | 0 |
| cam07 | 10763 | 566 | 0 | 65 | 0 |
| cam08 | 10786 | 33 | 0 | 27 | 0 |
| cam09 | 10792 | 27 | 0 | 33 | 0 |
| cam10 | 10798 | 21 | 0 | 1402 | 0 |
| cam11 | 10399 | 194 | 0 | 41 | 0 |
| cam12 | 10508 | 311 | 0 | 215 | 0 |
| cam13 | 10735 | 526 | 0 | 2308 | 0 |
| cam14 | 10792 | 27 | 0 | 33 | 0 |
| cam15 | 10272 | 697 | 0 | 51 | 0 |
| cam16 | 10776 | 43 | 0 | 1459 | 0 |

## Faults

| at | kind | camera | duration | recording back after |
|---|---|---|---|---|
| 30 s | outage | cam02 | 30 s | 4.9 s |
| 46 s | outage | cam15 | 30 s | 4.9 s |
| 90 s | freeze | cam03 | 20 s | 0.1 s |
| 100 s | freeze | cam05 | 20 s | 0.2 s |
| 150 s | packet_loss | cam04 | 30 s | 0.1 s |
| 150 s | packet_loss | cam12 | 30 s | 0.0 s |
| 160 s | packet_loss | cam09 | 30 s | 0.0 s |
| 200 s | kill_analyzer | analyzer | 1 s | not interrupted |
| 230 s | restart | cam07 | 1 s | 0.5 s |
| 236 s | restart | cam13 | 0 s | 0.6 s |
| 280 s | resolution_change | cam01 | 40 s | 0.0 s |
| 340 s | kill | recorder | 0 s | 0.1 s, lost 1.0 s before |
| 400 s | clock_step | recorder | 30 s | not applicable |
| 450 s | kill_analyzer | analyzer | 0 s | not interrupted |
| 500 s | outage | cam02 | 20 s | 4.9 s |
| 500 s | outage | cam11 | 20 s | 5.0 s |
| 600 s | kill | recorder | 1 s | 0.1 s, lost 1.0 s before |

## Detection

dfine-s on NVIDIA GeForce RTX 2060 SUPER

| limit | result | |
|---|---|---|
| analysis did not stop | yes | ok |
| graphics memory ≤ 3.5 GB | 683 MB | ok |
| 95 % of detections stored within 0.5 s | within 0.4 s | ok |
| dropped frames < 1 % | 0.29 % | ok |
| no change of an event lost | 0 | ok |

| measured | |
|---|---|
| frames received per s | 154.2 |
| frames chosen per s | 76.8 |
| of them without motion per s | 41.4 |
| pictures through the model per s | 35.3 |
| one run of the model, mean ms | 28.8 |
| pictures per run, mean | 1.9 |
| half of the detections stored within | 0.15 s |
| damaged frames | 0 |
| dropped before decoding | 133 |
| dropped without free memory | 0 |
| dropped for a newer picture | 80 |
| lost by an error | 0 |
| events | 428 |
| detecting again after a kill | 6 s |
| detecting again after a kill | 6 s |

## Resources

| metric | mean | p95 | max |
|---|---|---|---|
| analyzer cpu_percent_of_one_thread | 78.8 | 91.0 | 121.7 |
| analyzer ram_private_mb | 1720.1 | 1744.0 | 1745.4 |
| analyzer vram_mb | 659.3 | 669.4 | 683.4 |
| cameras cpu_percent_of_one_thread | 24.8 | 28.7 | 40.0 |
| cameras ram_private_mb | 842.0 | 852.2 | 856.0 |
| gpu gpu_percent | 68.3 | 100.0 | 100.0 |
| gpu nvdec_percent | 2.0 | 2.0 | 2.0 |
| gpu vram_total_used_mb | 6246.3 | 6256.4 | 6270.4 |
| host cpu_percent | 36.9 | 53.4 | 71.7 |
| recorder cpu_percent_of_one_thread | 25.9 | 28.6 | 29.5 |
| recorder ram_private_mb | 66.8 | 71.4 | 94.9 |
| recorder vram_mb | 0.0 | 0.0 | 0.0 |
