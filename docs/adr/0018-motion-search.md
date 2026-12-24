# ADR 0018: Searching motion in a part of the picture

Status: proposed, 2026-12-23

## Context

"When did somebody touch the bicycle?" is a question about a place, not about a person. Events do not answer it: a parcel that
is taken away or a gate that swings open is no object the model knows. Frigate answers it by reading the recordings again
when somebody asks, which takes longer the more time is searched.

## Decision

**The analysis writes down where something moved, when it happens.** It compares each picture with the background anyway, in
cells of 16 pixels, to decide whether the model has to look. These cells were thrown away. Now `events.db` keeps them:

- a grid of 32 × 18 places, the same for every camera and small stream,
- one row for ten seconds, with the time of the first motion and all places that moved until then,
- the numbers of the places if there are few, otherwise the whole grid of 72 bytes.

A question reads the rows of one camera and compares bits. Nothing is decoded and the card is not used.

**What does not count:** cells that change alone, which is noise; masked areas; and changes of light over the whole picture.
So a mask also hides a place from this search.

The rows are deleted together with the times of motion, after the days for which events are kept.

**When something came or was gone is asked of the recordings.** Motion does not tell a parcel that was taken from somebody who
bent over it. The page compares pictures of the drawn part: 32 spread over the time, 64 for a week. Where the part looks
different before and after, it halves the time until one file of ten seconds is left. Differences are measured by structure,
not brightness, and a change of the whole picture is light, not a thing. What does not last a minute is left out. The
pictures are the first of a file, which `nvr api` gives out for the time bar already, so the server decodes nothing.

## Consequences

- *Came or went* works on every camera and on old recordings. It misses what comes and goes between two of the first
  pictures, and it costs the browser one large picture for each look.

- It works only from the moment this version runs. Older recordings have no such rows, and the page says since when it knows.
- Answers are exact to ten seconds and to a thirty-second of the width. Something that moves elsewhere at the same time is told
  apart, two things in the same place are not.
- Only cameras with detection have it, because only their small stream is looked at.
- Size: at most 8640 rows a day for a camera on which something always moves, below 1 MB. On the owner's 16 cameras something
  moved 17 % of nine hours, which makes about 2 MB a day for all of them. This is computed from the times of motion; it has not
  been measured on that installation.
