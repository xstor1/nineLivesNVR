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

**When.** After an event has ended, the newest first. The model gets two pictures of the best moment, the object alone
and with its surroundings, up to 640 pixels each. They are cut out of the recording, whose frames are decoded on the
card for this one moment. If the recording is missing, the pictures of the substream have to do: the best one, up to
two others from the course of the event, and the whole scene. These wait in `events.db`, so neither a restart nor a missing server loses
them. If more than 20,000 wait, the oldest are dropped and counted. After each answer `analyze` pauses for as long as
the answer took, 5 s at most, so that the card stays free for the detection for half of the time.

**Failures.** A server that does not answer is asked again after 2 s, then ever more rarely up to once a minute. An
event that makes it fail three times is given up. A crash or a hang of the model never stops the detection, not even
the end of the process waits for it.

**A second opinion, not a judge.** The model is not told what the detector reported. It says what it sees, with "thing"
among the answers, and the program compares. Told the answer, the small model agreed with everything
([measurement](../reports/2026-12-23-second-opinion.md)). If they differ, the event is
marked as doubtful and can be hidden. It is never deleted, because the model makes mistakes as well.

**The same doubt again and again.** Added on 25 December 2026. Five doubted events of one kind at one place in two weeks, and
none confirmed there, are offered to be ignored at that place. A person decides, not the model. People are never offered,
because a burglar overlooked costs more than a coat reported. Only this kind is ignored: a mask would hide people as well.

**What it must not say.** The instructions forbid guesses about names, age, origin, mood and intentions. The text is
treated as foreign: control characters are removed, it is cut to 400 characters, and the web shows it only as text.
Writing in front of a camera can influence the model. The worst result is a wrong text or a wrong doubt.

**What was worth knowing.** Added on 24 December 2026. When somebody comes home, or looks after a while, `nvr api` gives the
descriptions of that time to the same model, without pictures, and asks for at most four of them in short words.

- It chooses from numbered lines and does not write a text. In a trial with invented events free text made one person of two
  who were dressed alike on two cameras, and with 32 lines the answer was cut off and useless. Camera and time now come
  from the event, and each line opens it.
- Only when a page asks, so it costs nothing otherwise, and no further memory. An answer is kept until the events change.
- What the model doubts is left out.
- It reads 32 lines at once. More are read in parts of 32, from each it names only the numbers of the best, and then it
  chooses again from those. Twelve parts at most: then people go first, and what lasted longest. At first only one part was
  read, and only the newest 500 events. In a home with 16 cameras that was half a day, and eight days had the same answer.
- The list of events asks the same for whatever is chosen there, up to eight days, but only when a button is pressed. It
  says when there was more than twelve parts.
- It can overlook something. So the pictures stay below, and the number of all events above.

**Vulkan.** The ready image of llama.cpp for CUDA asks for CUDA 12.8; with driver 550 its kernels cannot be
loaded. The one for Vulkan works with 550, is five times smaller and may work on cards of other makers (not tried).

**Models.** `DESCRIBER` chooses one when the image is built, all with 4 bits and under Apache-2.0: `small` is
Qwen3.5-2B, `medium` Qwen3-VL-4B. Models of twice the size were not better. The first choice was made on
[photographs](../reports/2026-12-23-descriptions.md), where the small one looked nearly perfect. On events of real
cameras it confirmed every coat and bag. That was the wrong yardstick, so the models were compared again on
[events](../reports/2026-12-23-second-opinion.md).

## Consequences

- One more container with about 3 GB of model and server, and 2.3 GB of memory on the card or more. It is optional.
- The descriptions are in English only, like the rest of the program.
- There is no encryption and no key, so the server has to be on the same computer or in a trusted network.
