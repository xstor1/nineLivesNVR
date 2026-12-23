# ADR 0004: Object tracker

Status: accepted in M2

**Decision:** our own implementation of the ByteTrack association in `crates/analyze/src/track.rs`, with the
Hungarian method for pairing and constant smoothing instead of a Kalman filter. It needs no GPU.

What differs from the original, because five pictures per second are few:

- Boxes are enlarged by half on each side before they are compared. A car moves by more than its own length
  between two pictures; with a smaller reach the tracker lost it.
- The class is decided by all pictures together. The model takes a person for a dog now and then; the event
  neither ends nor starts anew because of it, and no event begins until one class clearly prevails.
- A box that is probably a part of an object already followed makes no event of its own.

When something becomes an event:

- A vehicle has to move. Parked cars make no events. People and animals are also noticed when they stay for 3 s.
- After 60 s without moving the event ends. A vehicle that moves again starts a new one. People and animals continue
  theirs if they stood still for at most ten minutes and it is not half an hour long yet. People who had sat down at a
  table made several events in a few minutes.
- What was never seen moving has to be more certain by 0.15 than the settings say. The pictures of all 27 such events
  with a score below 0.65 were looked at: 22 showed things or a cat, five showed people. The price: somebody whom the
  model finds only while they stand, and is not sure about, is not reported until they move.
- Who disappears and is seen at the same place again within 30 s continues the event. On the first day with real
  cameras one person on the phone in a door made nearly thirty events in a quarter of an hour. Of 90 events in that time
  this would have joined 40. The price: two people who stand in the same place within 30 s are one event.
- What only stands where an event ended makes no other one until it was not seen there for an hour. A coat, a bag and
  flower pots were taken for people again and again. The price: a person who appears at such a place without having been
  seen walking there is not reported.

All of these numbers are constants in one place and were chosen on MEVA clips by eye, not by measurement.
They should be checked again once there are annotated recordings from real cameras.
