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
- After 60 s without moving the event ends. Moving again starts a new one.

All of these numbers are constants in one place and were chosen on MEVA clips by eye, not by measurement.
They should be checked again once there are annotated recordings from real cameras.
