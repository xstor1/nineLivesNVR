# 0021: Noticing that a camera is covered or turned

Status: proposed, 2026-12-25

## Context

A camera with a bag over it is recorded without a mistake. Nobody notices until the recording is needed. Cameras of
[TP-Link](https://www.tapo.com/faq/783/) and
[Vivotek](https://vivotek.zendesk.com/hc/en-001/articles/10075323409945--VORTEX-Camera-Tampering-detection) can notice it
themselves; most others cannot. In the documentation of Frigate we did not find it.

## Decision

**The analysis remembers what each camera usually shows**, and tells when for five minutes everything looks different. Twice a
minute it takes one picture that is decoded anyway.

- The picture is reduced to 64 × 36 cells. Each cell is compared with the cells around it, so what remains are edges and
  patterns, no matter how bright it is.
- Up to 32 such views are kept for each camera: day, night, lamps, snow. The one that was not seen for the longest time gives way.
- If a picture has less than 0.35 in common with every one of them, on a scale from 0 to 1, it is strange. Ten strange pictures in a
  row are told. One that is known ends it.

**A new camera is only learnt for a day**, because it has not seen every light yet. A camera that is covered during this day is not
noticed.

**A strange picture is not learnt, but after a day it counts as usual.** Then it was meant so, or nobody minds. Whoever has turned
the camera on purpose can say so at once on its page. In both cases a day is learnt again, because nobody knows how the new view
looks at night. Otherwise there would be a false alarm every night.

**The views are in files**, `<data>/views/CAMERA.json`, about 100 KB at most. They have to survive a new start, or a covered
camera would be learnt as usual. A file that is lost or damaged costs a day of learning and nothing else, so it needs no database.

**Cameras that can turn are left out.** They show something else all the time.

It is told in the same way as a camera that stopped, two minutes later and with a picture; Home Assistant gets a sensor.

## Measured

One small picture every 10 minutes, for 53 hours, from the 16 cameras of the owner. The middle of each picture was used, so that a
turned camera could be made from the rest. After a day of learning there were 160 to 174 pictures of each camera:

| | |
|---|---|
| The least any usual picture had in common with what was known | 0.47 on one camera, 0.61 to 0.86 on the others |
| Usual pictures that were taken for strange | none of about 2750 |
| Covered by one colour, or nine tenths of the picture | all noticed |
| Turned by 5, 10 and 12 % of the width | all noticed |

One look takes 0.24 ms of one processor.

## Consequences

- **Out of focus is not noticed.** The coarse edges stay. The sharpness of usual pictures varies too much for a promise.
- A picture that only gets darker, but still shows the place, is not strange.
- The numbers come from 53 hours in December without snow and thick fog. Those may look strange the first time. How often this
  gives a wrong message over months is **not known**.
- It needs the detection, because only then somebody looks at pictures.
