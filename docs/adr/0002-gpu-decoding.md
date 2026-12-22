# ADR 0002: Decoding on the GPU

Status: accepted in M2. Replaces the proposed direction of using the FFmpeg libraries.

**Decision:** `crates/gpu` talks to the driver directly: `libcuda.so.1` and `libnvcuvid.so.1` are loaded at
run time, and the few structures needed are declared by hand from NVIDIA's `nv-codec-headers` (MIT). One
process and one CUDA context serve all cameras.

- retina already delivers whole frames with their headers, which is what the parser of the driver takes. FFmpeg
  would add a large dependency, its licence options and a second demuxer without giving anything in return.
- Scaling, colour conversion and the measuring of motion are small CUDA programs, compiled once to PTX that is
  kept in the repository (`kernels/build.sh`). Building nvr needs no CUDA toolkit.
- Decoded pictures stay on the card. Only the picture chosen for a thumbnail is copied to RAM.
- `unsafe` is confined to this crate. Sizes of all structures are checked against the C headers at compile time.

**Checked** on an RTX 2060 Super with `cargo test -p gpu --test card -- --ignored`: H.264 and H.265 give the same
bytes as FFmpeg, pictures come without delay, damaged data do not end the process.

**Limits:** only NVIDIA. Codecs a card cannot decode, such as AV1 on Turing, are refused with a message before
decoding starts.
