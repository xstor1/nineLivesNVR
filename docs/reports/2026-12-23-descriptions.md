# Choosing the language model

**This measurement misled.** On events of real cameras the chosen model confirmed everything, see
[the later one](2026-12-23-second-opinion.md).

`models/evaluate_describe.py`, llama.cpp b13638 or near (image `server-vulkan`, digest in the `Dockerfile`), RTX 2060
Super with driver 550.163, other programs running on the card at the same time (Frigate, the detection of a demo).
140 claims about photographs from COCO val2017: 70 true ones, an object that people marked, and 70 false ones, something
else that was marked in a photograph without the claimed object. A crop and the whole photograph, 320 pixels each.

| Model | false claims rejected | true claims rejected by mistake | median time | 95 % within | memory on the card |
|---|---|---|---|---|---|
| **Qwen3.5-2B** Q4_K_M | 68 of 70 | 1 of 70 | 0.80 s | 1.23 s | 2.3 GB |
| Qwen3.5-4B Q4_K_M | 70 of 70 | 11 of 70 | 1.54 s | 2.21 s | 3.8 GB |
| Gemma 4 E2B Q4_0 | 62 of 70 | 8 of 70 | 0.85 s | 1.19 s | 2.3 GB |

- With 70 claims of each kind, a difference of a few claims means little. That the smallest model is not worse than the
  others is enough to choose it.
- These are clear photographs. Pictures from security cameras are worse, and no annotated ones exist here yet.
- 24 thumbnails from the demo were read by eye. All three models recognised that four events reported as a dog are a
  sitting person. The descriptions of clothes and things were right as far as the pictures show them; the
  small, dark ones led to guesses ("standing indoors, possibly in a hallway").
