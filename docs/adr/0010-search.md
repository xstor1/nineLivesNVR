# ADR 0010: Searching in events

Status: built in M3, waits for the owner's consent; differs from the assignment, see "Where vectors are kept"

A question in English should find events in which something similar can be seen, together with the usual filters by
time, camera, object and zone.

The assignment asked for Czech as well. The owner has dropped it, the whole program is in English.

**Model.** SigLIP 2 base with patches of 32 pixels (Apache-2.0). It gives a picture and a text vectors that can be
compared. Models considered:

| Model | Why not |
|---|---|
| jina-clip-v2 | CC BY-NC, not free for every use |
| MobileCLIP 2 | weights for research only |
| SigLIP 1 | less accurate at the same cost |
| SigLIP 2 with patches of 16 pixels | finds the right picture first in 55 % instead of 53 % of cases, but takes three times as long |

Measurements: [report](../reports/2026-12-22-search.md).

**Two halves.** The text half contains a table of 256,000 tokens, two thirds of the whole model. A question needs at
most 64 rows of it. The table is therefore a separate file of which only these rows are read. This saves memory and
needs no special support from ONNX Runtime. Questions are changed to small letters, because the model was trained so;
it matters.

**Where it runs.** On the processor, one thread, at most half of its time, inside `analyze`. A picture takes 0.13 s.
The model for pictures takes 380 MB of memory. The one for questions takes 350 MB more, but only for five minutes
after a search. The C library has to be told to return it (`MALLOC_…` in the `Dockerfile`). The graphics card stays
free for detection and for a language model later. Pictures wait in the database, so a restart loses none; the newest
are first. If more than 20,000 wait, the oldest are dropped and counted.

**What is remembered.** The object at the beginning of an event and after 2, 4, 8 and 16 seconds, and the whole scene
once. An event is as similar as the best of its pictures; the scene counts for a tenth less, because an object that
fits is a better answer than an object that merely was in a fitting place.

**Examples instead of words.** An event can be compared with others, and answers *same* and *different* change the question:
the middle of what is the same, minus half of the middle of what is not. The half was
[measured](../reports/2026-12-23-similar.md). Something drawn around in a picture is turned into a vector by the same model on
request, by the thread that does it for events, so it is not loaded twice. The picture is not kept.

**People have a second look.** SigLIP knows a man in dark clothes, but not which one. Youtu ReID (Apache-2.0) was made for telling
people apart by their figure. It looks at up to four moments of each person, cut from the recording in full size, and its
likeness is added to the other one. Both have the same say: the likeness of two people on different cameras varies about half
as much with SigLIP, so the figure counts half. That was computed and not tuned; half or twice as much finds nearly the same
([measurement](../reports/2026-12-24-people.md)). Other decisions about it:

- It runs on the processor, in the thread that reads plates and faces, after them and at most half of its time. Events of the
  last seven days are looked at later, the newest first.
- It belongs to searching and is on with it. It says that two people look alike, never who somebody is, and nothing is
  told to anybody because of it. A camera on which nothing is to be recognised is left out.
- Somebody it has not looked at counts as alike as any two people are, so they are neither preferred nor hidden.
- Words and parts drawn in a picture are compared by SigLIP only.
- The numbers are deleted with the event. An installation without the file of the model searches as before.

**Where vectors are kept.** In `events.db`, as 8-bit numbers, about 800 bytes for a picture. A search compares all
vectors that pass the filter. With 400,000 vectors, 100,000 events, that takes 0.26 s.

The assignment asked for LanceDB. It was not used, because

- an exact search is fast enough for the number of events of a home or a small company,
- filters, deleting an event and its vectors, and backups work in one transaction of one file,
- LanceDB brings several hundred further crates, a second storage format and its own cleaning up of old versions.

LanceDB becomes useful with millions of vectors. Then the function `Events::find` is the only place to change. The
owner has to agree with this.

**Questions.** Only `analyze` has the model. `api` hands the question over through a socket in the data directory,
which only the user of nvr can open, and gets a vector back. Without `analyze` there is no searching, the list of
events works as before. Questions are not written to the log.

**Another model.** The name of the model is stored with the vectors. If it changes, all vectors are deleted and made
again from the thumbnails, which are the only pictures kept for long.
