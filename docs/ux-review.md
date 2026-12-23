# Review of the web pages, December 2026

The design was reviewed in two rounds before it was built. **The testers were simulated**: language models
playing a role and looking at still pictures, not real people. That finds unclear words and missing states;
it does not replace watching a real person use the product.

Roles: a parent with four cameras, a 71-year-old with weak sight, a night guard with sixteen cameras, a
security manager of a company, a self-hosting enthusiast and an interface designer. The first four also saw the
second draft.

## What changed because of it

| Finding | Answer in the design |
|---|---|
| Live and recorded pictures look the same | "Live now" or "Recording from <day>" under the name, a filled "Live" button |
| Hard to reach an exact moment | Clock button with "30 min earlier", "Yesterday", a calendar and a typed time |
| A finger or a mouse cannot zoom the bar | Pinch, wheel and four buttons from 10 minutes to a day |
| Gaps and the future look alike | Solid blocks for recordings, a thin line "Not recorded" for gaps, nothing after "Now" |
| A jump by mistake loses the place | "Back to 11:08" after each longer jump |
| A failed camera is easy to miss | The headline says it, a red line on each camera page, the title of the tab |
| Nothing says what to do about a failure | Steps on the page of the camera, the technical reason below them |
| Gigabytes say nothing | "Recordings go back to November 28" |
| Sixteen cameras need scrolling | A wall that always fits the screen |
| Too bright at night | Dark colours by the setting of the computer, or chosen in the menu |

## The second look, 23 December 2026

This time the finished pages were used instead of drawings, by the language model that builds them, on a desktop, on the
width of a phone and in Safari of an iPhone simulator. Again no real person was watched.

| Finding | Answer |
|---|---|
| A face or a plate is too small to see | Looking closer with the wheel, two fingers or two taps, up to ten times |
| One has to open every event to see what happened | The recording plays under the pointer, in the list |
| The first page does not say what happened meanwhile | "Since you looked last" |
| On a phone all pages were behind one button at the top | A menu at the bottom, where the thumb is |
| With 16 cameras a laptop showed two columns and eight rows | Four columns |
| Many clicks to a camera, a time or a setting | One field that finds them |
| Keys were only listed in the settings | `?` shows them anywhere |
| A moment could only be shared by copying the address | "Copy link" |

## Asked for, not built

Most wishes of the first round exist by now: saving a part, messages to a phone, several users and groups of cameras.
Left are:

- playing several cameras at the same moment (manager, guard); there are only small still pictures of the others,
- the reason for each gap and a history of outages (guard, manager),
- times with AM and PM.

Finding people and vehicles in a recording was the most frequent wish. It came with milestone M2.
