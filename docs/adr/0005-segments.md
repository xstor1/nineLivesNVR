# ADR 0005: Recording segments

Status: accepted in M1

**Decision:** fragmented MP4 files, `CAMERA/YYYY-MM-DD/HH/START_MS.mp4` in UTC, written by our own small muxer.

- A fragment is written every second regardless of keyframes, so a killed process loses about one second.
  Frigate-style files that only grow at keyframes would lose minutes with "smart codec" cameras.
- A new file starts at a keyframe, chosen so that files stay within 10 s if keyframes are frequent enough.
  Without keyframes a file is closed after 5 minutes anyway.
- Frames received before the first keyframe are kept. They may not be decodable, but they are what the
  camera sent.
- Open files are synced to disk every 5 s, and once more after they are finished, which bounds the loss after a power
  failure.
- The start time is the time the first frame was taken, not the time it arrived. A camera that froze or a
  congested network delivers old video late and then faster than real time. As soon as frames come before
  their time, the files since the start of the connection are renamed (within its first minute). A clock that
  nobody sets tells such delays from corrections of the wall clock.
- Media time continues across files of one connection, so players can join them without a visible seam.
- **The files are the truth.** Everything in the database can be rebuilt from them. That begins
  with the oldest of all cameras, and what is not compared yet does not count when the disk is full. Otherwise an empty
  database would know only what was just recorded, and that would be deleted as the oldest.
