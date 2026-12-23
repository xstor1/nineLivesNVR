# ADR 0017: Sound

Status: proposed

**Decision:** AAC sound is stored as the camera sends it, as a second track in the same files. It is off until the
owner switches it on for a camera (`sound = true`).

- Recording what people say is a different matter from recording a yard, in many places also for the law. That should
  be a decision, not a default. Live sound is offered only for the same cameras.
- Only AAC, because it fits into MP4 and every browser plays it. Turning G.711 into AAC would need an encoder in the
  process that must never fail. The setup page tells what to change in the camera. Live sound also works with G.711,
  because go2rtc turns it into FLAC.
- **Video comes first.** If a camera refuses the sound, or its connection breaks twice within ten minutes, it is
  recorded without sound for an hour. A frame of the video never waits for sound.
- Cameras count the time of picture and sound with different clocks. Their RTCP sender reports connect the two. Until
  the first report, and for cameras that send none, sound belongs to the pictures that arrive together with it.
- Files with and without sound do not continue each other. The page asks for a new playlist at such a place, because
  players cannot add a track while they play.
- A file begins anew at the first keyframe if the stream began in the middle of a group of pictures. Otherwise
  everything up to the next file would have been lost for viewers.
