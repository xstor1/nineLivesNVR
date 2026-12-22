# ADR 0007: NVIDIA driver and runtime versions

Status: proposed, decided before M2

The reference machine runs driver 550, which limits it to CUDA 12 and official ONNX Runtime builds up
to 1.26. The owner agreed to upgrade the driver. Current drivers still list the RTX 2060 Super, and
TensorRT 11 supports compute capability 7.5 (Turing).

**Direction:** upgrade before M2, then pin CUDA 13 and matching ONNX Runtime and TensorRT versions.
Run the same benchmark before and after the upgrade.
