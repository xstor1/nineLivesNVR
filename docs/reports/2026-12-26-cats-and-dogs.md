# Telling cats and dogs apart

26 December 2026. How well can a cat be recognised on cameras at home? Measured on the server of the owner with events of seven cameras. Only numbers were
looked at, not the pictures. **Nobody has said which cat is which**, so nothing here is a rate of right names. What can be said without that:

- Two cats seen at the same moment at different places are two cats. There were 19 such pairs, which is few.
- One event is one cat. So the two halves of its pictures should get the same name.

There were 372 events with cats and 1785 pictures, of which about 10 % at night.

## Which model

How often are two pictures of one event more alike than those of two cats seen at once? 0.5 is chance, 1 is always.

| | |
|---|---|
| numbers for searching (SigLIP 2) | 0.78 |
| the same without what all pictures of the camera share | 0.88, but one cat on two cameras is then no longer alike |
| **DINOv2-small of AvitoTech** | **0.84** |

All events were then divided into two groups by likeness alone, whatever the camera. Two cats seen at once came into different groups in 16 of 19 cases, and
in 2 of 19 with the numbers for searching. By chance it would be half.

It does not matter whether the animal is 100 or 200 pixels high, and a border around it or the middle only make it worse.

## The limits

The two groups stand for two cats here. Four pictures of each got a name, and the rest was compared.

| Least likeness | own | the other cat | 189 strange cats |
|---|---|---|---|
| **0.65** | 96 % | 41 % | under 1 % |
| 0.70 | 92 % | 21 % | under 1 % |
| **0.75** | 83 % | 7 % | under 1 % |
| 0.80 | 71 % | 1 % | under 1 % |

With several names the likeness to the others decides, and 0.65 only keeps strangers out. With one name there is nothing to compare, and
0.75 is needed.

| How much less alike the second one has to be | events with a name | halves of one event disagree | two at once with the same name |
|---|---|---|---|
| **0.05** | 92 % | 3 of 241 | 1 of 16 |
| 0.08 | 86 % | 0 of 217 | |

After two or three pictures of each cat were named, 96 % of the others got the name of their group and 1 % the other one, after five 99 %.

## Strangers and dogs

Likeness to the more similar of the two cats, single pictures from COCO:

| | median | highest | would get a name |
|---|---|---|---|
| 189 strange cats | 0.07 | 0.68 | 1 |
| 179 strange dogs | 0.09 | 0.60 | 0 |
| 42 "dogs" on the cameras of the owner | 0.89 | 0.95 | 79 % |

So the dogs of this home are cats that the detection took for dogs. That is why cats and dogs are compared with each other.

## The program itself

The numbers above were computed in Python. The program makes pictures smaller in another way, so it was given the same 1778 pictures: its numbers are 0.99
alike to those from Python (median; 1 % are below 0.94). With them, 94 instead of 92 % of the events get a name, the halves disagree in 2 of 242, and two cats at once get the
same name in 2 of 17. With one name only, the other cat gets it in 8 instead of 7 %. 99 % of the pictures are large enough to be offered for a name.

## Time

0.07 s for a picture on six threads of an i5-10600, with cutting it out. At most six pictures for an event.

## What this does not say

- How often a name is right. That needs an owner who knows the cats. The two groups may differ by something else than the cat.
- Whether two cats of one litter can be told apart, and more than two animals.
- Dogs with a name. There is none in this home.
