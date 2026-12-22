# ADR 0003: Detection model

Status: proposed, decided in M2

**Candidates:** RF-DETR Small (Apache-2.0 code and weights) and D-FINE Small trained on COCO only.

The D-FINE README warns that checkpoints trained on Objects365 may be subject to that dataset's
terms, so those are excluded. RF-DETR sizes Atto, Femto, Pico, XL and 2XL use the PML licence and are
excluded. Ultralytics models are AGPL and excluded.

**Decision rule:** accuracy on human annotations approved by the project owner, then latency and VRAM
on an RTX 2060 Super.
