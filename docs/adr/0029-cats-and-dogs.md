# ADR 0029: Names for cats and dogs

Status: proposed, 2026-12-26

## Context

The owner has cats and wants to be told which one it was, the way it works for faces: name them once, and find the name in events and messages.

A cat has no face that a model for people could use. The [numbers for searching](0010-search.md) say what is in a picture, not which one it is: they told
two cats that were seen at the same time apart in 11 % of the cases.

## Decision

**A model made for telling animals apart.** [DINOv2-small, trained on by AvitoTech](https://huggingface.co/AvitoTech/DINO-v2-small-for-animal-identification),
turns the picture of an animal into 384 numbers. Two pictures of the same one give similar numbers. It has 87 MB, runs on the processor and is loaded only
if it is switched on.

| Considered | Why not |
|---|---|
| The numbers for searching, which are there already | see above |
| [MegaDescriptor](https://huggingface.co/BVRA/MegaDescriptor-L-384) | its licence forbids commercial use |
| Asking the language model | it would have to be shown all animals for each event, and could not say how sure it is |

**It goes the way of the faces** ([ADR 0016](0016-plates-and-faces.md)): afterwards, from the recording in full size, never more than half of the time. The numbers and the
picture are kept with the event, and names in `known.db`. So filters, messages, MQTT and the search of the page know the names without a change.

**Cats and dogs are compared with each other.** The detection often takes one for the other: of 42 "dogs" in the home of the owner, most looked like one of
its cats. A strange dog is not alike at all, so nothing is lost.

**One name needs more likeness than several.** If only one cat has a name, there is nobody to compare with, and the other cat of the house is
similar as well. The limit is 0.75 then, and 0.65 otherwise, where the second most similar one has to be 0.05 less alike.
[What was measured](../reports/2026-12-26-cats-and-dogs.md).

**An animal behind another one is left out.** If a quarter of it is covered by another animal, the numbers would be those of both.

**Pictures come from events only.** A photograph of a phone shows a room with a cat in it, and the model wants the cat alone. The interface for
programs takes pictures, if they show nothing else.

**A wrong name can be corrected** on the page, for people too: it shows where a name was given lately.

## Consequences

- Off until somebody switches it on, as with faces.
- Similar cats will be mixed up. Nobody should let a door open by it.
- The weights are published under Apache-2.0. They were trained on PetFace, which is meant for research, and on pictures collected from the web, as
  the weights for faces were. [THIRD_PARTY.md](../../THIRD_PARTY.md) says so.
- If an event changes from a person to a cat or back, what was recognised is deleted and looked for again.
- Other animals, such as horses and birds, are not told apart. The model was made for cats and dogs.
