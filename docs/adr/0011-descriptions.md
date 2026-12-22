# 0011: Descriptions of events

Status: accepted

## Context

Milestone M4: a small model that understands pictures describes events and checks the detector, through a separate
server of llama.cpp. It has to fit on a card with 8 GB next to the detection.

## Decision

**A server of its own.** `analyze` asks an address from the configuration with the protocol of OpenAI
(`/v1/chat/completions`, pictures as base64, the answer bound by a JSON schema). llama.cpp is what `compose.yaml`
starts; another server with the same protocol should work, but only llama.cpp was tried. Without `[describe]`
nothing is asked, no pictures are kept for it, and nothing leaves the computer.

**When.** After an event has ended, the newest first. The model gets the best picture, up to two others from the course
of the event, and the whole scene. Pictures wait in `events.db`, so neither a restart nor a missing server loses
them. If more than 20,000 wait, the oldest are dropped and counted. After each answer `analyze` pauses for as long as
the answer took, 5 s at most, so that the card stays free for the detection for half of the time.

**Failures.** A server that does not answer is asked again after 2 s, then ever more rarely up to once a minute. An
event that makes it fail three times is given up. A crash or a hang of the model never stops the detection, not even
the end of the process waits for it.

**A second opinion, not a judge.** The model says whether it sees what the detector reported. If not, the event is
marked as doubtful and can be hidden. It is never deleted, because the model makes mistakes as well.

**What it must not say.** The instructions forbid guesses about names, age, origin, mood and intentions. The text is
treated as foreign: control characters are removed, it is cut to 400 characters, and the web shows it only as text.
Writing in front of a camera can influence the model. The worst result is a wrong text or a wrong doubt.

**Vulkan.** The ready image of llama.cpp for CUDA asks for CUDA 12.8; with driver 550 its kernels cannot be
loaded. The one for Vulkan works with 550, is five times smaller and may work on cards of other makers (not tried).

**Model.** Qwen3.5-2B, 4 bits (Apache-2.0). Of three candidates it made the fewest mistakes in checking the detector,
was the fastest and needs the least memory: 0.8 s for an event, 2.3 GB. Measurements:
[report](../reports/2026-12-23-descriptions.md).

## Consequences

- One more container with about 3 GB of model and server, and about 2.3 GB of memory on the card. It is optional.
- The descriptions are in English only, like the rest of the program.
- There is no encryption and no key, so the server has to be on the same computer or in a trusted network.
