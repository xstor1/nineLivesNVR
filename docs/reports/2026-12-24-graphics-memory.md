# Graphics memory of the analysis

24 December 2026, RTX 2060 Super, driver 550, ONNX Runtime 1.26.0, 16 bits, beside the recorder, the analysis and the
language model of a home with 16 cameras. All numbers are MiB, as `nvidia-smi` shows them.

With RF-DETR Medium the analysis took 961 most of the time and up to 1083 while it cut a 4K picture out of a recording. The
limit is 1 GB.

## Where it went

One program that loads the model twice, for one picture and for four, and runs both:

| | RF-DETR Medium | D-FINE-S |
|---|---|---|
| connection to the card, own programs | 88 | 88 |
| both models loaded | 160 | 88 |
| first run with four pictures, with one | 244 + 74 | 194 + 64 |
| **second run with four pictures, with one** | **202 + 52** | **94 + 24** |
| together | 820 | 552 |

Sixteen decoders for small streams take about 72 more, one for a 4K picture another 72 and the picture itself.

The second run should need nothing new. ONNX Runtime plans the memory after the first run (*memory pattern*) and then takes
all of it again as one piece. The pieces of the first run stay with the program, but unused.

## Without the plan

| | RF-DETR Medium | D-FINE-S |
|---|---|---|
| together | 820 → **566** | 552 → **434** |

Speed with RF-DETR Medium, 1200 runs of each variant, taking turns in one program:

| ms | mean | median | 99 % within |
|---|---|---|---|
| four pictures, with the plan | 40.89 | 39.23 | 72.42 |
| four pictures, without | 40.94 | 38.96 | 72.15 |
| one picture, with the plan | 12.56 | 10.41 | 25.97 |
| one picture, without | 12.51 | 10.39 | 26.50 |

The whole program with RF-DETR Medium and 16 simulated cameras, two minutes for each run:

| | before, 6 runs | now, 7 runs |
|---|---|---|
| graphics memory, usual | 927 | 673 to 679 |
| graphics memory, most | 1061 to 1073 | 807 to 825 |
| 95 % of detections stored within | 0.2 to 0.25 s | 0.2 to 0.3 s |
| dropped pictures in each run | 0, 0, 0, 0, 0, 49 | 0, 1, 12, 0, 0, 0, 2 |

Both versions drop pictures now and then. The home used the same card meanwhile, more in some runs than in others, so these
counts do not tell which version drops fewer. All runs stayed below the limit of 1 %.

## What was tried and left out

- **Two pictures at a time instead of four.** Saves 222 with RF-DETR Medium. It dropped 41 and 30 pictures in two of five
  runs. That may have been chance too, as the table shows, but in the quicker quarter of the runs a picture took 5 to 13 %
  longer, and it is not needed any more.
- **Common memory for both models.** Saves 60 more, for some fifty lines of calls into the library that Rust cannot check.
- **Giving memory back after each run.** It looks small between two runs, but every run takes it again, so the most stays
  the same.

## Afterwards

- The analysis of the home, looked at every two seconds for four minutes: 713 most of the time and 819 at most, before 961
  and 1083.
- The whole program with D-FINE-S in the test with 17 faults, 16 simulated cameras and 11 minutes: 691 at most. How much it
  would have been without the change was not measured; older versions, which did less, needed 677 to 683.

## Not tested

- Days without a restart.
