# ADR 0007: NVIDIA driver and runtime versions

Status: accepted in M2. Replaces the proposed direction of upgrading the driver first.

**Decision:** stay with driver 550 and CUDA 12. The analysis image contains ONNX Runtime 1.26.0, the last official
build for CUDA 12, and the matching NVIDIA libraries from PyPI, all with checked checksums (`models/runtime.txt`).

- The targets are met without the upgrade, and an upgrade would interrupt the production Frigate.
- ONNX Runtime is loaded at run time through its C interface (crate `ort`, 2.0.0-rc.15). A newer runtime means
  changing the image, not the program.
- The image has about 3 GB because of cuDNN and cuBLAS. It is therefore separate from the one for recording and
  web, which has 90 MB and needs no graphics card.
- TensorRT is left out. It would make the image larger and compile the model for minutes on the first start. It is
  the next step if a weaker card ever needs it.

Three properties of this runtime that the code works around:

- `IoBinding` of the crate blocks itself when the input lies in memory it did not allocate. Inputs are passed
  directly instead.
- Every change of the batch size makes the CUDA provider plan the work again, 250 ms instead of 10 ms. One session
  therefore always takes one picture and another one always four.
- After the first run it plans the memory and takes everything again as one piece, but never gives the pieces of the
  first run back. The planning (*memory pattern*) is off, which saves 118 to 254 MB and no speed was lost
  ([report](../reports/2026-12-24-graphics-memory.md)).
