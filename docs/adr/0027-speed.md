# 0027: Speed in zones

Status: proposed, 2026-12-26

## Context

The owner wants to know how fast cars drive past. Frigate estimates it from the four sides of a zone, which somebody has to measure.

## Decision

**A zone is a rectangle on the road, and two of its sides are measured** (`size_m`). Four corners of a rectangle fix completely where each point
of the picture is on a flat road, so a metre far away counts as much as one close to the camera. Four sides without this would leave the angles open, and
nobody measures those. When zones of Frigate are taken over, the sides that face each other have to be the same within 20 %; otherwise a note says why not.

**It is enough to measure a piece of each side.** The page has two marks on both sides for that. The corners tell how lengths on the ground shrink with the distance, so
the page works out the whole sides and saves those; the program knows nothing of pieces.

**A zone of any shape can have a scale** (`scale`, added on 26 December 2026). The owner's only zone had twelve corners, so it could not measure. A scale is another
rectangle on the same ground with the same two lengths; it may lie anywhere in the picture. One line with a length would not do, see the next paragraph. What is above the horizon by this scale has no place on the road and
no speed. The page works out how wrong a speed gets at the corner of the zone that the scale fits worst, if its marks are beside their place as above, and says so from 15 % on.

One length for the whole zone was tried and is not enough. How long the other side is would follow from the shape of the rectangle alone, if the lens draws straight lines. In a simulation of
4000 cameras, with corners and marks beside their place by 0.0015 of the width of the picture (3 pixels of 1920), the length of the road was wrong by more than 28 % in half of the cases
when the road led away from the camera. With one metre on each side at the near end it was wrong by 3 % in half of the cases, and by less than 8 % in nine of ten. With
four metres those were 2 % and 6 %. The page says so if a piece is so short in the picture that a mark beside its place matters.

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
