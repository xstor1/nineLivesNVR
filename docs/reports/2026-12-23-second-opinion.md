# Which language model notices a wrong detection

23 December 2026, RTX 2060 Super, llama.cpp with Vulkan (digest in the `Dockerfile`), all models with 4 bits and a
separate part for pictures. 92 events of the owner's 16 cameras, detected by RF-DETR Medium. 21 of them show a thing
that was taken for a person, such as a coat, a bag or a box; 71 show the reported object.

**What the events show was judged by a language model that looked at the pictures, not by a person.** The events were
not chosen at random either. This compares models with each other. It is not a measurement of accuracy.

| Model | things rejected | right ones rejected | median | 95 % within | memory |
|---|---|---|---|---|---|
| Qwen3.5-2B (`small`) | 16 of 21 | 0 of 71 | 2.02 s * | | 2,277 MiB |
| Qwen3.5-4B | 18 of 21 | 0 of 71 | 2.87 s * | | 3,816 MiB |
| **Qwen3-VL-4B (`medium`)** | **20 of 21** | 0 of 71 | 1.74 s | 2.46 s | 4,334 MiB |
| Gemma 4 E4B | 19 of 21 | 0 of 71 | 1.58 s | 1.90 s | 4,086 MiB |
| Qwen3.5-9B, IQ4_XS | 16 of 21 | 1 of 71 | 3.13 s | 3.88 s | 5,848 MiB |
| Qwen3-VL-8B | 16 of 21 | 1 of 71 | 2.54 s | 3.30 s | 6,491 MiB |

\* Both ran on the card at the same time, so alone they are faster.

- **Bigger is not better.** The two largest models rejected no more things than the smallest one and were slower.
  There is therefore no choice above `medium`.
- With 21 things, a difference of one or two says nothing. 20 against 16 is a hint, not a proof.
- The one right event that each of the two large models rejected is kept if the words of the description count, too, which
  they do in `nvr`.

## The question matters more than the model

Before, the model was asked whether the picture shows a person, with a small thumbnail. The small model then agreed with
everything: it rejected 0 to 1 of the 21 things. Now it is asked what it sees, without being told what the detector
reported, and it gets pictures cut out of the recording in full size. The same model rejects 16.
