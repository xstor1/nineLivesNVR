# ADR 0002: Decoding on the GPU

Status: proposed, decided in M2

**Direction:** FFmpeg libraries (LGPL build, dynamically linked) with NVDEC, wrapped in one FFI crate.
One process and one CUDA context serve all cameras.

Frigate runs one FFmpeg process per camera. On the reference machine 16 of them hold about 1.8 GB of
VRAM, and every frame is copied from the GPU to RAM and back for inference. A shared context with
frames kept on the GPU should avoid both costs. This is a hypothesis until measured.
