# Test report: nvr-detect

**Result: PASS**, 0 problems not explained by a fault

- Recorder: nvr record and nvr analyze
- Command: `testkit run --data /mnt/frigate-media/nvr-test --scenario nvr-detect --name 20261223T003157Z-nvr-detect --max-gb 1000 --min-free-gb 1500 --analyze-image nvr-analyze:local`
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
| cam01 | 10565 | 111 | 0 | 69 | 0 |
| cam02 | 9898 | 1569 | 0 | 68 | 0 |
| cam03 | 10402 | 845 | 0 | 18 | 0 |
| cam04 | 10518 | 298 | 0 | 236 | 0 |
| cam05 | 10405 | 699 | 0 | 1668 | 0 |
| cam06 | 10777 | 39 | 0 | 51 | 0 |
| cam07 | 10764 | 564 | 0 | 70 | 0 |
| cam08 | 10789 | 27 | 0 | 3 | 0 |
| cam09 | 10795 | 21 | 0 | 9 | 0 |
| cam10 | 10801 | 15 | 0 | 1409 | 0 |
| cam11 | 10401 | 189 | 0 | 47 | 0 |
| cam12 | 10497 | 319 | 0 | 205 | 0 |
| cam13 | 10761 | 497 | 0 | 2338 | 0 |
| cam14 | 10794 | 22 | 0 | 38 | 0 |
| cam15 | 10273 | 692 | 0 | 55 | 0 |
| cam16 | 10776 | 40 | 0 | 1462 | 0 |

## Faults

| at | kind | camera | duration | recording back after |
|---|---|---|---|---|
| 30 s | outage | cam02 | 30 s | 4.9 s |
| 46 s | outage | cam15 | 30 s | 4.9 s |
| 90 s | freeze | cam03 | 20 s | 6.0 s |
| 100 s | freeze | cam05 | 20 s | 6.0 s |
| 150 s | packet_loss | cam04 | 30 s | 0.0 s |
| 150 s | packet_loss | cam12 | 30 s | 0.0 s |
| 160 s | packet_loss | cam09 | 30 s | 0.0 s |
| 200 s | kill_analyzer | analyzer | 1 s | not interrupted |
| 230 s | restart | cam07 | 0 s | 0.6 s |
| 236 s | restart | cam13 | 0 s | 0.6 s |
| 280 s | resolution_change | cam01 | 40 s | 0.0 s |
| 340 s | kill | recorder | 0 s | 0.1 s, lost 1.0 s before |
| 400 s | clock_step | recorder | 30 s | not applicable |
| 450 s | kill_analyzer | analyzer | 1 s | not interrupted |
| 500 s | outage | cam02 | 20 s | 4.8 s |
| 500 s | outage | cam11 | 20 s | 5.0 s |
| 600 s | kill | recorder | 0 s | 0.1 s, lost 1.0 s before |

## Detection

dfine-s on NVIDIA GeForce RTX 2060 SUPER

| limit | result | |
|---|---|---|
| analysis did not stop | yes | ok |
| graphics memory ≤ 3.5 GB | 679 MB | ok |
| 95 % of detections stored within 0.5 s | within 0.25 s | ok |
| dropped frames < 1 % | 0.11 % | ok |
| no change of an event lost | 0 | ok |

| measured | |
|---|---|
| frames received per s | 154.7 |
| frames chosen per s | 77.1 |
| of them without motion per s | 41.9 |
| pictures through the model per s | 35.2 |
| one run of the model, mean ms | 25.5 |
| pictures per run, mean | 2.1 |
| half of the detections stored within | 0.15 s |
| damaged frames | 0 |
| dropped before decoding | 0 |
| dropped without free memory | 0 |
| dropped for a newer picture | 58 |
| lost by an error | 0 |
| events | 420 |
| detecting again after a kill | 6 s |
| detecting again after a kill | 6 s |

## Resources

| metric | mean | p95 | max |
|---|---|---|---|
| analyzer cpu_percent_of_one_thread | 72.3 | 81.9 | 125.5 |
| analyzer ram_private_mb | 1736.0 | 1754.6 | 1756.2 |
| analyzer vram_mb | 657.8 | 667.4 | 679.4 |
| cameras cpu_percent_of_one_thread | 24.3 | 27.4 | 43.2 |
| cameras ram_private_mb | 825.3 | 839.5 | 846.4 |
| gpu gpu_percent | 57.7 | 99.0 | 100.0 |
| gpu nvdec_percent | 2.0 | 2.0 | 2.0 |
| gpu vram_total_used_mb | 6244.7 | 6254.4 | 6266.4 |
| host cpu_percent | 32.3 | 47.8 | 65.8 |
| recorder cpu_percent_of_one_thread | 25.3 | 27.7 | 29.8 |
| recorder ram_private_mb | 66.7 | 69.1 | 69.1 |
| recorder vram_mb | 0.0 | 0.0 | 0.0 |
