# Ninelives and Frigate

Written on 23 December 2026, when the newest [Frigate](https://github.com/blakeblackshear/frigate/releases) was 0.18.4.
What is said about it comes from [its documentation](https://docs.frigate.video), not from trying every function. If
something is wrong or has changed, please [tell us](https://github.com/xstor1/nineLivesNVR/issues).

## When Frigate is the better choice

- **You have no NVIDIA card.** Frigate [detects](https://docs.frigate.video/configuration/object_detectors) on Intel, AMD,
  Hailo, Apple, Rockchip and others. Ninelives detects on NVIDIA only.
- **You want something proven.** Frigate has had years and many users. Ninelives has run in one home since 23 December 2026.
- **You want [Home Assistant](https://docs.frigate.video/integrations/home-assistant) at the centre.** Frigate has an
  integration of its own with cameras, recordings and switches. Ninelives offers only sensors, also for zones, pictures and the words about an event over MQTT, and one automation that sends messages.
- **You want to talk through the camera**, or a live view with [almost no delay](https://docs.frigate.video/configuration/live)
  over WebRTC.
- **You need one of the things in the last table.**

## The same work on the same computer

16 simulated cameras in 4K, i5-10600, RTX 2060 Super, recording and detection:

| | Frigate 0.16.3 | Ninelives | Ninelives with searching |
|---|---|---|---|
| graphics memory | 1.95 GB | 0.68 GB | 0.68 GB |
| memory | 4.5 GB | 1.1 GB | 1.8 GB |
| processor, in threads | 2.2 | 0.53 | 0.98 |
| measured for | 5 minutes | 11 minutes | 11 minutes |

**What this does not say.** The models differ, and so does the choice of pictures: Frigate ran 51 detections a second on
parts of pictures, Ninelives 35 whole pictures. Searching, faces and plates were off in Frigate. A newer version may need
more or less. Which of them detects better has not been measured, because that needs recordings annotated by people.
Reports: [Frigate](reports/2026-12-22-frigate-0.16.3.md), [Ninelives](reports/2026-12-22-nvr-detect.md),
[with searching](reports/2026-12-23-nvr-detect-final.md). The [test environment](../testbed/README.md) is part of this
repository, so anybody can repeat it.

## What is done differently

| | Frigate | Ninelives |
|---|---|---|
| Recording and the rest | one container; segments go [through a cache in memory](https://docs.frigate.video/configuration/record) and are moved to the disk | the recorder is a process and container of its own and writes to the disk at once |
| Default | recording is off, then [days are set](https://docs.frigate.video/configuration/record) for alerts, detections, motion and everything | everything is recorded as long as there is space; days are optional |
| Setting up | in the browser, or in YAML | in the browser, or in TOML; one command installs it and asks for the rest |
| Model for an NVIDIA card | [you export one yourself](https://docs.frigate.video/configuration/object_detectors), or subscribe to [Frigate+](https://docs.frigate.video/plus/) | comes with the installation, a choice of seven |
| Models trained on security cameras | with Frigate+, for a fee | none |
| Descriptions of events | [by a server of your own or in a cloud](https://docs.frigate.video/configuration/genai/genai_objects) | the server with a model is part of the installation; one of your own works, too |
| Wrong detections | certainty, size, [areas](https://docs.frigate.video/configuration/masks), also for one kind of object | the same, and the language model doubts what it does not see; messages wait for it. What it doubts again and again at one place is offered to be ignored there |
| [Faces](https://docs.frigate.video/configuration/face_recognition) and [plates](https://docs.frigate.video/configuration/license_plate_recognition) | in the stream for detection | in the recording in full size, some seconds later |
| Messages | [in the browser](https://docs.frigate.video/configuration/notifications), needs HTTPS | ntfy and webhooks, no HTTPS needed |
| Searching | [many languages](https://docs.frigate.video/configuration/semantic_search), also by a similar picture of an object | English, also by a similar event or by anything drawn around in a picture |
| Similar events | the most similar ones | answers *same* and *different* make the next search better, and those that are the same become a trail from camera to camera. People are compared by a [model made for that](reports/2026-12-24-people.md#built-in) as well. It stays rough |
| [Speed in a zone](https://docs.frigate.video/configuration/zones) | from four measured sides; km/h or mph | from two measured sides of a rectangle on the road, which can be the zone or a scale in a zone of any shape; km/h only. Events can be filtered by it, and a rule can wait for whoever is faster |
| [Motion in a part of the picture](https://docs.frigate.video/usage/review) | recordings are read again when somebody asks; a list of times | written down while recording, so the answer comes at once, but only for the time since then; every time with its picture |
| When something came or was gone | the same search | a search of its own that halves the time again and again: some dozens of pictures for a day; a change of light is left out |
| [Rights for single cameras](https://docs.frigate.video/configuration/authentication) | roles with lists of cameras | a list of cameras for each person who only watches |
| [Events from other programs](https://docs.frigate.video/integrations/api/create-event-events-camera-name-label-create-post) | with a login that may change everything | with a key for each program, which only adds bookmarks unless it may read as well |
| What cameras notice themselves (doorbell, wired contact) | not found in its documentation; another program can pass it on | asked for by ONVIF, becomes a bookmark and a message |
| One video for somebody without a login | a button copies the address of an export, [which asks for a login](https://github.com/blakeblackshear/frigate/issues/13103) | a link to one export that ends after some days |
| Copies of recordings in another place | none; [scripts of others](https://github.com/blakeblackshear/frigate/discussions/4315) | those with events and bookmarks, seconds after they were made, by WebDAV |
| Licence | MIT | Apache-2.0 |

## What Frigate has and Ninelives does not

| | |
|---|---|
| Other hardware for detection | the largest difference; nothing is planned before NVIDIA works for weeks |
| Integration for Home Assistant | sensors, the last picture, what happened in words and the bell of a camera come over MQTT, a ready-made automation sends messages with a picture, and live video comes with its *Generic Camera*; no recordings there and no switches |
| Talking through the camera, WebRTC | |
| [Recognising sounds](https://docs.frigate.video/configuration/audio_detectors) and transcription | sound is only recorded |
| [Following with a camera that turns](https://docs.frigate.video/configuration/autotracking) | turning by hand and saved positions exist |
| Parcels, [species of birds](https://docs.frigate.video/configuration/bird_classification), [classes of your own](https://docs.frigate.video/configuration/custom_classification/object_classification), and [more kinds of objects](https://docs.frigate.video/configuration/objects) | 13 kinds here. Trucks are a kind of their own; Frigate calls them cars by default |
| [Reports for any time](https://docs.frigate.video/configuration/genai/genai_review) about what happened, and a judgement of how suspicious it is | up to four things worth knowing, after you were away or for any time up to eight days, also for single cameras. No text about it, and no judgement |
| Parked cars and who stands still in the numbers of a zone | they count while they move and for a minute after that |
| [Profiles](https://docs.frigate.video/configuration/profiles) that change detection and recording | home and away exist for messages. They switch by themselves, by phones in the network or by a plan; Frigate [leaves that](https://docs.frigate.video/configuration/profiles) to other programs |
| [One picture of all cameras](https://docs.frigate.video/configuration/birdseye) as a stream for others | a page with all cameras exists |
| Page in other languages | English |

## What Ninelives has and we did not find in Frigate's documentation

- Installing with one command that finds the card and the disk and adds what is missing.
- A code from the phone at the [login](https://docs.frigate.video/configuration/authentication). A proxy in front of Frigate can add one.
- Playing the same moment on several cameras in full size with a row of events for each, where the times without events are
  left out and the camera that sees something becomes large by itself. Frigate has
  [a grid of all cameras](https://docs.frigate.video/usage/review) with one time and marks those with motion.
- Webhooks for single rules, and messages when a camera has not been recorded for two minutes, was covered or turned, when detection
  has stopped or when Linux reports errors of a disk. A sign of life for an outside service, which notices that the whole computer is gone.
- An update that does not record goes back to the version before by itself.
- A copy of the settings beside the recordings, which the installation offers after the system disk broke.
- A list of who logged in, watched, downloaded and changed something, as recorders for companies have it.
- Detection of a recording disk that is not mounted, before the system disk fills up.
- Recording that carries on with the last good settings if there is a mistake in the file.
