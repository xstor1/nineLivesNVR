# 0027: Speed in zones

Status: proposed, 2026-12-26

## Context

The owner wants to know how fast cars drive past. Frigate estimates it from the four sides of a zone, which somebody has to measure.

## Decision

**A zone is a rectangle on the road, and two of its sides are measured** (`size_m`). Four corners of a rectangle fix completely where each point
of the picture is on a flat road, so a metre far away counts as much as one close to the camera. Four sides without this would leave the angles open, and
nobody measures those. When zones of Frigate are taken over, the sides that face each other have to be the same within 20 %; otherwise a note says why not.

**The place is the middle of the lower edge of the box**, as for zones. Each of them trembles, so a line is laid through all places of one and a half seconds. The
fastest such part of the way counts, because who brakes for the camera was fast before. Who is through sooner is measured over the whole way, once
it is over, if there are at least three pictures over 0.4 s. A way that is not even, because the box jumped, has no speed, and neither has a
box that touches the edge of the picture: only one of its sides moves then.

**Time is that of the camera**, not when a picture arrived. The network would make a car faster and slower.

**Only vehicles.** The boxes of people change with every step. Below 4 km/h nothing is told, because parked cars tremble, too.

It is kept with the event and costs nothing on the graphics card.

## Consequences

- An estimate. With a simulated camera and boxes that tremble by 3 % of their size, it was wrong by less than 10 % from 20 to 70 km/h. No real car with a known speed was tried.
- Hills and curves inside the zone make it wrong, and nothing notices that.
- It uses the time that the camera gives its pictures, because their arrival trembles. A camera that counts wrongly makes all speeds wrong by the same
  share, and if its clock is put right while somebody drives through, that one speed can be wrong by some 20 %.
- Only km/h. The page has no other units anywhere.
