# Ninelives

A video recorder for security cameras that runs on your own computer: it records around the clock, finds people,
vehicles, cats and dogs on a graphics card, and lets you search what happened. Written in Rust, licensed under Apache-2.0.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/home-dark.jpg">
  <img alt="Live view of the cameras" src="docs/images/home.jpg">
</picture>

> **Early software.** It has recorded 16 real cameras in one home since 23 December 2026, and tests over several days are
> still to be done. Do not make it your only recorder yet. What was tested, and what was not, is in
> [docs/STATUS.md](docs/STATUS.md). The program itself is still called `nvr`.

## Install

You need a Linux computer and cameras with RTSP, ONVIF, RTMP or HTTP. One command does the rest:

```bash
curl -fsSL https://raw.githubusercontent.com/xstor1/nineLivesNVR/main/install.sh | bash
```

It looks for a graphics card and the largest disk, asks where recordings should go and for a login, builds everything
and prints the address of the web page. If Docker or the NVIDIA Container Toolkit is missing, it asks before it installs
them. Cameras are added on the page: it shows those that it finds in the network. Enter the login, and *Find streams* asks the camera for the rest.
**Coming from Frigate?** Give the page your `config.yml`.

- **To update**, run the same command again. [More about that](#update).
- **Without questions:** `./install.sh --yes --user me --recordings /mnt/disk`, `./install.sh --help` lists the rest.
- **By hand**, with Docker Compose only: [docs/by-hand.md](docs/by-hand.md).

| | needed | |
|---|---|---|
| Recording, live view, playback | Linux with Docker 24 or newer | 16 cameras took a quarter of one processor thread; ARM has not been tried |
| Detection | an NVIDIA card with driver 550 or newer, x86-64 | 0.7 GB of its memory; tried on an RTX 2060 Super only |
| Descriptions in sentences | 4 GB of memory on that card, better 8 GB | optional |

## Update

Run the command from the installation once more, on the computer with Ninelives and as the same user:

```bash
curl -fsSL https://raw.githubusercontent.com/xstor1/nineLivesNVR/main/install.sh | bash
```

It fetches the newest version, builds it and starts it. If you chose another directory than `~/ninelives`, run `./install.sh` in there.

- **What stays:** recordings, exports, events, cameras, names, logins and all settings.
- **How long recording stops:** the old version goes on while the new one is built, so only for the moment of the change.
- **If it goes wrong:** when no camera is recorded or the page does not answer afterwards, the version from before comes back by itself, and
  the script says so. What happened is in `install.log`.
- **Which version you have** is at the bottom of the menu, on a phone under *More*. It is the start of a commit. If the newest one in
  [the list](https://github.com/xstor1/nineLivesNVR/commits/main) begins with something else, there is something new.
  Ninelives does not look for updates by itself, unless you allow the button below.
- **After it**, load a page that was open once more.

**With a button on the page.** `install.sh` asks whether the page may do this from then on. If you agree, it looks once a day for a new version, shows under *System* what has changed, and
an administrator starts the update there. It does the same as the command. The page gets no access to Docker for it:
it only asks, and a small script on your server does the rest ([how](docs/adr/0030-updates-from-the-page.md)). Without questions:
`./install.sh --yes --page-updates`, and `--no-page-updates` ends it.

Installed with Docker Compose only, or want to go back to an older version: [docs/by-hand.md](docs/by-hand.md#updating-and-removing).

## What it does

![Events with descriptions](docs/images/events.jpg)

- **Records what the camera sends**, unchanged, H.264 or H.265, with sound if you want it. Recordings stay as long as
  there is space, and those with events can stay longer.
- **Finds people, cars, trucks, buses, bicycles, motorcycles, dogs and cats**, in zones and with ignored areas you draw
  on the picture. Birds, horses, cows, sheep and bears can be switched on.
- **Estimates how fast cars drive** through a zone, and tells you about whoever is too fast. The zone can have any shape: measure one
  rectangle on the ground, such as a parking space, and mark it in the picture.
- **Searches by a description**, such as "person with a red backpack", in English, or for what looks like an event or
  like anything you draw around. Say what is the same, and see where it was and when. People are compared by their
  figure as well, which works without a face but is still rough.
- **Offers to ignore what is never there.** If the language model doubts the same thing at the same place again and again,
  such as a coat taken for a person, one click ignores this kind of object there and nowhere else.
- **Searches a part of the picture:** draw over a door or a car and see every time something moved there, or when the car
  came and when it was gone, with pictures from before and after.
- **Describes events in a sentence** with a language model that runs on your card, and has it doubt wrong detections.
  [Which model, with examples](docs/language-model.md).
- **Reads number plates and recognises people** you have added, and finds them when you type their name. Both are off until you switch them on. A blurred face, or
  one on a television, can be deleted. Recognising people is still weak: in one home a third of the faces has no name, and
  some get the wrong one.
- **Knows your cats and dogs by name**, if you switch it on and say on a few pictures which one it is. Similar ones can be mixed up.
- **Tells what happened while nobody was there**, on the first page when you come home. If events are described, the model
  chooses up to four things worth knowing.
- **Tells you** on your phone through [ntfy](https://ntfy.sh), by a webhook, or through MQTT, where Home Assistant finds the
  cameras by itself and a ready-made automation sends you the picture. Other things at home than away, if you like: it notices when the last phone has left the Wi-Fi. Only who
  comes in, and not who goes out. A new rule is tried on the last week first, so you know how often it would ring. Or one message
  a day with what happened and whether everything was recorded.
- **Raises an alarm** on your phone when somebody is inside while nobody is at home: for a group of cameras, with the highest priority of ntfy.
  It is a message and no alarm system: without internet or power it does not come.
- **Tells you when it does not work itself:** a camera that is not recorded, was covered or turned, detection that has stopped, a disk
  that reports errors. If the whole computer is gone, an outside service can notice, such as [healthchecks.io](https://healthchecks.io).
- **Plays back with a time bar** that shows pictures while you move over it, up to eight times faster, and shows what the
  other cameras saw at that moment. Or play them together: quiet times are left out, and the camera that sees something
  becomes large by itself. Any part can be saved as MP4, from all of them at once, faster as well.
- **Looks closer** with the wheel or two fingers, live and in recordings, with one camera or several beside each other.
- **Shows where a recording is damaged**, because packets from the camera got lost, and when that happens to several cameras
  at the same time. That points to a cable or switch they share.
- **Shows many cameras at once** without wearing out the browser: a picture moves where something happens.
- **Survives a broken system disk**: a copy of cameras, zones, names and events is kept beside the recordings, and the installation
  offers it on a new computer.
- **Keeps a copy elsewhere**, if you like, for when somebody takes the computer along: recordings with events go to another
  place by WebDAV some seconds after they were made. After an outage it catches up.
- **Gives live video and pictures to other programs**, such as Home Assistant, without telling them the password of the camera.
- **Takes hints from other programs:** a doorbell, an alarm or Home Assistant marks a moment in the recording and tells your phone
  who is there, with a key that can do nothing else. You can do it yourself with one key.
- **Listens to the cameras**, too: a doorbell, a wired contact or a person that the camera finds itself is marked and told, by ONVIF.
- **Is set up in the browser**: cameras, groups, detection, storage, messages and people who may only watch, all cameras or some.
- **Asks for a code from the phone** at the login, if you like, so that a stolen password is not enough.
- **Logs in with a finger or a face**: passkeys instead of the password, where the page is opened over HTTPS.
- **Shares one video by a link** that ends by itself, with somebody who has no login and sees nothing else.
- **Turns cameras** that can turn, over ONVIF, with their saved positions.

![Playback with the time bar](docs/images/playback.jpg)

How to use and set all of it: [docs/guide.md](docs/guide.md). For other programs: [docs/api.md](docs/api.md).

## Why another one

It began with a home of 16 cameras in 4K, recorded by [Frigate](https://frigate.video) on a computer that also had other
work to do. Frigate is a good program, and this one would not exist without its ideas. Two things were wanted differently:

**Nothing may stop the recording.** Recording is a process of its own that needs neither the web, nor the detection, nor
the graphics card. In a test with 16 simulated cameras the recorder and the detection were killed twice each, and thirteen
other things went wrong, from cameras that vanished to a clock that jumped. Each time the recorder was killed, one second
of video was lost. When the detection was killed, nothing was. ([Report](docs/reports/2026-12-23-nvr-detect-final.md))

**A small computer should be enough.** Pictures are decoded, scaled, compared and analysed on the card without a detour
through main memory. The same 16 simulated cameras on the same computer needed:

| | Frigate 0.16.3 | Ninelives | with searching on |
|---|---|---|---|
| graphics memory | 1.95 GB | **0.68 GB** | 0.68 GB |
| memory | 4.5 GB | **1.1 GB** | 1.8 GB |
| processor, in threads | 2.2 | **0.53** | 0.98 |

The two did not do exactly the same: they used different models and choose for themselves which pictures to look at.
Searching was off in Frigate, and 0.16.3 is no longer its newest version.
([Frigate](docs/reports/2026-12-22-frigate-0.16.3.md), [Ninelives](docs/reports/2026-12-22-nvr-detect.md),
[with searching](docs/reports/2026-12-23-nvr-detect-final.md))

**Frigate can do things this program cannot.** It runs on far more kinds of hardware, has years of use behind it, hears
sounds and talks through cameras. [An honest comparison](docs/comparison.md) tells when it is the better choice.

## Privacy

Nothing leaves your computer unless you ask for it. There is no account, no cloud and no statistics, and the page loads
nothing from elsewhere. The page opens on the same computer only until you set a login. Passwords of cameras are never
shown again, neither on the page nor in logs. Messages go only where you send them.

Whether and what you may record, and how you have to tell people, depends on where you live.

## Help and development

- **A camera does not work?** [Tell us which one](https://github.com/xstor1/nineLivesNVR/issues/new?template=camera.yml).
  Only the cameras of one home could be tried, so every report helps.
- Questions and mistakes: [issues](https://github.com/xstor1/nineLivesNVR/issues). Weak spots in security:
  [SECURITY.md](SECURITY.md).
- Pull requests are welcome from anybody. How it is built and how to send a change:
  [CONTRIBUTING.md](CONTRIBUTING.md), and [AGENTS.md](AGENTS.md) for coding agents.
  Why it is built like this: [decisions](docs/adr). What was measured: [reports](docs/reports).
- It is free. If it is useful to you, you can [buy me a coffee](https://buymeacoffee.com/xstor).

[Apache-2.0](LICENSE). Components of others: [THIRD_PARTY.md](THIRD_PARTY.md). The pictures on this page show simulated
cameras that play clips of the [MEVA dataset](https://mevadata.org) by Kitware Inc. and IARPA,
[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/), scaled and overlaid with the interface.
