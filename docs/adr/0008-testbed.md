# ADR 0008: Test environment

Status: accepted

- **Cameras:** one container per camera, running MediaMTX and looping prepared files with `ffmpeg -c copy`.
  Separate containers let us stop, freeze or degrade one camera without touching the others.
- **Measuring recordings:** the video slices of every recorded packet are hashed and compared with the
  source file. This finds lost and altered frames exactly, without decoding 4K video, and does not rely
  on the recorder's own index. It assumes the recorder does not re-encode, which is a product rule.
- **Runner:** a Rust tool that drives the Docker CLI. It only touches containers carrying its own label,
  because the reference machine also runs production services.
- **Rejected:** a custom RTSP server (MediaMTX is an independent counterpart) and frame numbers drawn
  into the picture (they would require decoding every recording).
