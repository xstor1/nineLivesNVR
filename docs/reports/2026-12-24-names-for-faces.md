# More names for faces

24 December 2026. The owner had named 53 faces of two people, and new ones still asked for a name. Only numbers were
looked at for this: how alike the faces are, not the pictures.

## Cause

- The average faces of the two people were 0.65 alike, although they are different people. Faces of strangers have much in
  common for this model: the average of their numbers has a length of 0.31, where 0 would mean nothing.
- A new face was 0.38 like the average of its own person (median; a quarter below 0.32, a quarter above 0.44). The limit
  was 0.4, and the other person had to be less alike by 0.1. Both together refused most of them.
- Only one face of each event was compared, the best of up to six moments.

## Change

- **What all faces share is taken away** before comparing. It is the average of 1116 faces from the pictures of COCO, 128
  numbers in `crates/recognise/src/common.rs`. The two people are then 0.32 alike. It was not taken from this home, because
  with one known person at home it would take away that person.
- **The faces of one event are put together**, weighted by their quality, if it is 0.3 or more. The picture that is shown
  is still the best one.
- The limit was 0.35 instead of 0.4, on the new scale, and is 0.25 now, see [below](#the-limit-was-wrong). The distance of 0.1 to the second person stays.

## Result

52 events with a name, each compared only with faces at least half an hour away from it. Strangers are the 1116 faces of
COCO with a quality of 0.5 or more. They got the name of one of the two people in:

| | right | wrong | no name | strangers with a name |
|---|---|---|---|---|
| before | 12 | 0 | 40 | 4.3 % |
| now, events from before: only one face is stored | 11 | 0 | 41 | 0.3 % |
| **now, new events: several faces** | **20** | **2** | **30** | **0.3 %** |
| later, when the pictures of the people come from such events too | 21 | 0 | 31 | 0.8 % |

The first three rows were computed in Python; the program itself gave the same for the second and the third, with 3
strangers of 1116.

If only one of the two is known, the other one got that name in 17 and 23 % of the events before, now in 15 and 4 %, and
in 12 and 20 % with pictures from new events.

A limit of 0.3 would have given 23 right and 2 wrong names, and 0.8 % of the strangers. A wrong name is worse than none, so
the higher one was chosen first. That was a mistake, see [below](#the-limit-was-wrong).

## The limit was wrong

**The 52 events were the wrong ones to measure with.** People name a face when the program did not know it. So these are the
hard ones, and what happened to all the others was not seen. When the home got the new version, 204 of the 530 faces with a
name lost it.

So all 757 faces of the home with a quality of 0.5 or more were compared again, one face for each event, as they are stored.
The two people had to differ by 0.1 as before. The calculation gave the same 204 for the limit of 0.35.

| | faces with a name | lost it | got one | 52 named by hand: right | wrong | strangers with a name |
|---|---|---|---|---|---|---|
| before, limit 0.4 | 529 | | | 13 | 0 | 4.3 % |
| 0.35 | 333 | 204 | 7 | 12 | 1 | 0.3 % |
| 0.30 | 442 | 111 | 23 | 16 | 1 | 0.8 % |
| 0.28 | 475 | 81 | 26 | 17 | 2 | 1.4 % |
| **0.25, chosen** | **526** | **49** | **45** | **21** | **3** | **2.9 %** |
| 0.22 | 558 | 32 | 60 | 22 | 4 | 4.8 % |

With 0.25 as many faces have a name as before, and more of the hard ones the right one. Fewer strangers get a name than
before, but 3 of the hard ones get the wrong one, where before it was none. No face changed from one person to the other.

The finished program did the same on a private copy of the databases: after the start 49 older faces were without the name
they had before, 45 others had got one and nobody was confused with the other person. Three faces that were deleted on this
copy while the analysis ran were gone within a second, their events stayed, and they did not come back after a restart.

Whether the 204 names were right is **not known**, nobody has looked. An attempt to tell from other faces of the same minutes
failed: both people are often there together. New events with several faces were not measured with the new limit.

## More looks for a face without a name

Until now up to six moments of an event were looked at, and that was all, even if the face had no name and was clearer at
another moment. Now up to 11 more follow once the event has ended, but only if there is a face, it has no name yet, and it
is not one of the poorest. They stop as soon as it has one.

Every further look is one more chance for a wrong name. So it was also measured what happens to somebody the program does not
know: of the two people only one was known, and the other one was looked at. All with the recordings of the home, compared only
with faces from other times. The first six looks need a likeness of 0.25 in every row.

| further looks | 52 named by hand: right | wrong | the same 52 as unknown people: got a name | 130 without a name: got one |
|---|---|---|---|---|
| none | 22 | 3 | 10 | 39 |
| 0.25, as the first ones | 33 | 4 | 18 | 62 |
| **0.30, chosen** | **28** | **4** | **11** | **55** |
| 0.35 | 24 | 4 | 10 | 49 |
| 0.40 | 23 | 3 | 10 | 48 |

With the same limit for all looks nearly twice as many unknown people would have got a name. With 0.30 it is one more, and more
than half of the gain stays. If the further looks give no name, the face stays as it was after the first ones. Otherwise it
would get its name at the next start, when all faces are compared again with 0.25.

Then the finished program looked again at 120 events with a face from two days, on a private copy of the databases, once with
the further looks and once without. **84 instead of 69 of 111 faces got a name**, none lost it and none got the other person's.
After a restart it was the same. It looked at 823 instead of 587 pictures. One takes about 0.38 s, mostly to decode it.

How many of the names that people did not give are right is not known.

## What this does not show

- Two people, one home and 52 events are few. The limit was chosen on the same faces. The share of strangers was checked
  with an average from one half of them and the other half to compare, 20 times, for a limit of 0.3: 1.0 % instead of 0.8 %.
- The names were given by the owner and not checked. A wrong one among them would look like a mistake of the program.
- The two people are hard to tell apart for the model, so as unknown people they are a hard test. Real strangers in front of
  these cameras were not measured.
- The strangers are on photographs, not on pictures of security cameras. On those, more strangers got a name
  [before](2026-12-23-plates-and-faces.md), and this was not measured again.
- **20 of 52 events still have no name**, also with the further looks. Up to 16 moments for every event were tried
  before, on both sides, which would have taken about three times the work. Looking more often only where it is needed takes
  half as much again at most.

The faces are private, so they and the scripts are not in the repository.
