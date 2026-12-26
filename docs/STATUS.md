# Status

**It works and is young.** It has recorded the 16 cameras of one home since 23 December 2026. Tests lasted minutes, one of
them four hours. **Whether it runs for weeks is not known yet**: the tests over 24 and 72 hours are still to be done.

The work was planned in milestones, and the reports use their names:

| | | |
|---|---|---|
| M0 | simulated cameras, faults and measurements | done |
| M1 | recording, playback, live view | built, the 24 hours are missing |
| M2 | detection and events | built, the 72 hours are missing |
| M3, M4 | searching; descriptions | built |
| M5 | the same person or car on several cameras | not started |

Added since: settings on the web ([0013](adr/0013-settings.md)), notifications ([0014](adr/0014-notifications.md)),
cameras that turn and cameras without RTSP ([0015](adr/0015-connecting-cameras.md)), number plates and faces
([0016](adr/0016-plates-and-faces.md), [report](reports/2026-12-23-plates-and-faces.md)). Turning has been tried with a
simulated camera only.

## Results of M3 and M4

Searching finds events by a description in English ([decision](adr/0010-search.md),
[report](reports/2026-12-22-search.md)).
A small language model describes events and doubts wrong detections ([decision](adr/0011-descriptions.md),
[report](reports/2026-12-23-descriptions.md)). Both were chosen by measurements on photographs, because there are no
annotated pictures from security cameras yet.

The test of M2 was repeated with searching on, while a language model described the events of four other cameras on the
same card, next to the production Frigate: [report](reports/2026-12-23-nvr-detect.md), 11 minutes, 17 faults.

| | only detection | with everything |
|---|---|---|
| gaps outside planned outages, crashes | 0 | 0 |
| 95 % of detections stored within | 0.2 s | 0.4 s |
| dropped frames | 0.16 % | 0.29 % |
| graphics memory of the analysis | 677 MB | 683 MB |
| memory of recording and analysis | 1.1 GB | 1.8 GB |
| processor of recording and analysis, in threads | 0.53 | 1.05 |

The language model needs 2.3 GB of graphics memory more, in a process of its own. Searching costs about half a thread
while there are many new events; here there were 428 in 11 minutes, far more than a home has. The memory includes the
model for questions, which is given back after five minutes without a question. The test never got there, because it
kills the analysis twice. In the demo it took five minutes, too, but only after the C library was told to return large
pieces: private memory fell from 1.68 to 1.34 GB.

After the last changes of the analysis the same test passed again: [report](reports/2026-12-23-nvr-detect-final.md),
95 % stored within 0.25 s, 0.11 % dropped, 679 MB of graphics memory, 1.8 GB of memory and 0.98 threads for both.

### How close a slow disk was to losing video

The recorder at home warned six times within five hours that syncing took about 5.5 s, and once that it took 49 s. In these
49 s the disk was busy all the time but wrote 1 to 4 MB/s instead of the usual 17, then it caught up. No video was missing.
At most of these moments nothing else was started on the server by us. The kernel knows of three commands that this disk did
not answer in time nine days earlier, before this program ran there. Whether the disk is failing is **not known**. What nobody could say was whether that was close: each camera may keep 32 MB in memory. The warning and the page
*System* now tell how much of that was needed at most, and there is also a warning when it was more than half. Tested with
invented numbers, **not** with a disk that pauses.

### Four hours without a hand

The final version ran for 4.2 hours on the reference server with four simulated cameras (3840×2160, 15 pictures/s),
searching and descriptions, next to the production Frigate. No faults were caused, so this does not replace the tests
over 24 and 72 hours.

- No process restarted. The analysis dropped no frame and lost no event.
- The recorder received 15.0 pictures/s from each camera over one connection for the whole time, with no lost packet and
  no failed write. The index itself could be checked for gaps only in two windows of 90 minutes, because the demo may use
  only 20 GB and deletes older recordings: none.
- The disk was slow seven times, syncing took up to 19 s. The recordings did not suffer.
- Private memory of `analyze` grew by 71 MB after the first hour. Most of that, 65 MB, came within ten minutes after
  1.9 hours, and in the last 80 minutes there was no growth. The cause of the step is **not known**. Refilled holes in
  the heap would look like this, but that is a guess, and the longer tests have to watch it.
- `record` and `api` grew by less than 1 MB and the graphics memory of the analysis not at all (482 MB). The server of
  the language model, llama.cpp, grew by 45 MB. Together with it the growth is 116 MB.

### The first real camera

On 2026-12-23 `nvr` recorded and analysed one camera of a home (H.264, 3840×2160, 12.5 pictures/s) for two and a half
minutes. It did not connect to the camera itself but to the restream of the production Frigate, which needs no password.

- **The main stream arrives damaged.** About every five seconds some 1250 packets are missing, a whole keyframe. A small
  independent client saw the same, and so do the recordings of Frigate: one keyframe in two minutes instead of one every
  few seconds. The substream was complete. Whether the camera, the network or go2rtc loses the packets is **not known**.
- **The trial cost the production Frigate three minutes of this camera** (08:21:00 to 08:24:02 UTC). It gets a keyframe
  only when its go2rtc connects to the camera anew, and a second viewer kept the old connection open. `nvr` must not
  share the restream of such a camera.
- `nvr` called this state "recording". Now a connection that loses packets and brings no keyframe for a minute is
  replaced, and the web says that the picture is damaged. Tried on the reference server with a simulated camera behind
  `testbed/lossy.py`, which loses the same packets: the old version went on, the new one connected again after 61 s with
  a gap of 1.2 s. It has not been tried on the real camera yet. The cause of the loss remains.
- Detection found nothing in this time; nothing can be said about its accuracy.

### All cameras of a home

Since 2026-12-23, 09:00 UTC, `nvr` records and analyses all 16 cameras (H.264, 3840×2160, 12 pictures/s) directly, and
Frigate is switched off. The numbers below come from the first half hour, so they say nothing about weeks.

- **Detection was late and dropped pictures.** The cameras do not say in their stream that they never reorder pictures,
  so the decoder waited for up to 16 more before it gave one out. Four cameras dropped 22 to 25 % of the chosen
  pictures and results came after 1.1 s. No simulated camera had shown this. Now pictures are taken as soon as they are
  decoded, unless their times prove another order: 0.03 % dropped, 0.13 s.
- **The overview stayed dark** for the same reason: a browser does not show a single key frame of such a stream. The
  promise is now added to the live video on its way to the browser. All visible tiles showed a picture at once.
- **Two cameras lost some 100,000 packets each in the first six minutes**, with gaps of
  up to 7.8 s, also with Frigate off. Later they lost none or few, and between 11:23 and 12:00 UTC many again. Frigate had gaps in the same two.
  In the bad minutes both together got 9.5 to 15 instead of 16 Mbit/s through, mostly at the same time, while another
  camera was not affected. That points to a part of the network that only these two share. Which one is **not known**.
- Short gaps of 0.2 to 0.8 s without lost packets, most in one camera, come when a camera changes between 12 and 12.5
  pictures/s and sends new parameters. go2rtc saw pauses of up to 0.32 s in the same stream, so at least most of the
  gap is made by the camera. Since 23 December such a change no longer divides the recording, see [below](#gaps-in-recordings).
- Recording takes 6 to 8 % and analysis 6 to 15 % of one processor core, the analysis 0.7 GB of graphics memory with
  D-FINE-S and 0.96 GB with RF-DETR Medium.
  **For moments that was more than the limit of 1 GB**, up to 1083 MiB, because the decoder for a 4K picture comes on top
  when descriptions, plates and faces cut pictures from the recording. A quarter of the memory was never used: ONNX Runtime
  took it twice. In a trial with 16 simulated cameras the most is now 825 MiB instead of 1073, at the same speed
  ([report](reports/2026-12-24-graphics-memory.md)). The server of the home took 713 MiB in the first minutes with this
  version and 819 at most. Whether memory grows over days has to be watched.
- **Cats were events of people**, for two reasons. The analysis threw away what a camera is not asked to look for
  before it followed objects, so a cat that the model took for a person now and then was left with only those votes. Now
  everything votes and the choice comes after. And the model itself was often wrong, so the server now uses RF-DETR
  Medium ([measurement](reports/2026-12-23-models.md), [decision](adr/0003-detection-model.md)).
- **One person made dozens of events**, and a coat, a bag and flower pots were reported again and again. Who is seen at
  the same place again within 30 s now continues the event, and what only stands where an event ended is not reported
  again until it was gone for an hour. Who sat still and moves again continues the event, and what never moves has to be
  more certain ([rules](adr/0004-tracker.md)).
- The accuracy of detection on these cameras has **not been measured**, because nobody has annotated their pictures.

## The web since then

Two simulated people, a householder and a guard, were asked to do their work with the page, and a third looked for what
other recorders can do and this one cannot. These were language models, not people. What they missed most now exists:

- Saving a part of a recording as an ordinary MP4 file, up to an hour, without changing the video, and saving one
  picture in full size. Three clips of 4K video from the demo, 1, 5 and 60 minutes long, were made. `ffmpeg` decoded the
  first two whole without a complaint, and a piece near the end of the third. The hour had 3.2 GB; preparing it took
  20 s because the recordings lie on a slow disk. Other players have not been tried.
- Keeping a part of up to 24 hours on the server, where nothing deletes it: a page to watch, download, rename and
  delete such exports. Each is an MP4 file with a small description beside it, so files from other recorders can be
  added. They are written at 40 MB/s at most, together with all downloads.
- Filters by several days, hours such as last night, several cameras or a group of them, and length.
- Previous and next event while watching, also across cameras and for results of a search.
- Events that follow closely are one card. A page shows how many events began in which hour on which camera.
- Tiles say what is in front of the camera right now.
- A search looks for the words in the descriptions, too, and admits when nothing seems to fit. The limit for that
  sentence comes from two questions on the demo, so it is a guess.
- Moving along the time bar shows the picture of that moment, small above the pointer and large while the bar is dragged.
  It is the key frame at the beginning of the recorded file, so it can be up to some 8 s older than the time beside it.
  Nothing is made or stored for it. With a real 4K camera a picture came after about 25 ms, and a sweep of 3 s over the
  bar showed 46 of them.
- Safari: tried on 2026-12-23 in WebKit of macOS 27.2, the engine of Safari, with seven simulated cameras, in the size of a
  Mac and of a phone. Live view, recordings, jumps, eight times the speed, the next event and the way back to live work.
  For the size of a phone, `MediaSource` was taken away as on iPhones, so video went through `ManagedMediaSource`. The
  picture that follows the drag of the time bar, sound, full screen and saving were not tried there. Neither was a real
  phone nor the Safari program itself; see the next point.
- Safari on an iPhone: tried on the same day in the simulator of iOS (iPhone 18 Pro) with the same cameras. A recording
  opened from the live picture stood still in 14 of 30 attempts, because it was asked to play before it had reached its
  place; after the correction in none of 22. After full screen it stood still, too, and now goes on unless it was paused
  there. Dragging the time bar with its preview, choosing a part, saving a video of 131 s, sound in live and recorded
  video, and turning the phone work. There are no automatic tests for this. Not tried: a real phone, H.265 there, the
  iPad, and whether the sound is really heard.
- All pages are in a menu on the left; on a phone it opens from the side. The pages call the product Ninelives now, the
  program is still `nvr`.
- A page shows how busy the processor, memory, disks and graphics card are, what each process takes and what each camera
  sends, over up to 24 hours. The history is saved every ten minutes and when the web
  server stops.
- A page tells what the recordings take, by camera, and for how many days the disk is enough.
- Zones and ignored areas are drawn on the live picture and saved there.
- Cameras are added, changed, tried, sorted, switched off and removed on the web, in groups and with their own detection
  ([decision](adr/0012-cameras.md)). They can be taken over from the configuration of Frigate.
  Tried on the reference server beside the production, with four simulated cameras: a new camera was recorded 1.4 s after
  it had been saved. While others were added, removed, switched off and on, the two untouched cameras had no gap. The
  configuration of the Frigate used there was read in a preview: all 16 cameras and both groups were found, and no password
  came back. It has not been tried with a file of another person.
- 32 live cameras in one tab need 14 % of a processor core instead of 67 % while nothing happens:
  [report](reports/2026-12-23-browser.md).

Considered and not decided: protecting events from being deleted, marking events as right or wrong, a record of past
outages.

An independent look at the code, by a language model, found ten mistakes in the new parts, all corrected. The ones that
mattered: all downloads together now read at most 40 MB/s, because the recorder writes to the same disk (two clips of
500 MB at once took 29 s), and a search in the descriptions no longer holds up everything else. While drawing zones
another one came up: a person so close that the feet are below the picture was in no zone, so with `only_zones` there
was no event at all.

A second look at these corrections found six more, also corrected. The worst: the page about storage would have stopped
working after hours or days, because SQLite sorts larger results in a temporary file and the container is read-only.
With an index of four million recordings the old image failed and the new one answers in 0.75 s.

### An update that goes wrong

Until now `install.sh` looked only whether the web answered. If the recorder of a new version had not started, it would have
said that all is well, and nothing would have been recorded. Now it asks the recorder. If that does not run, or no camera is
recorded although some were before, the version from before comes back with its databases, and the script says so.

GitHub tries this at every change, with a version that ruins its database and gives up, and with both ways in which Docker
stores images.

It could still be fooled: a sign of life was compared with whole seconds, so the last one of the old recorder counted for the
new one if both fell into the same second. On 26 December 2026 the checks on GitHub showed that. It is corrected, and
`testbed/start-test.sh` fails without the correction. **Not tested:** with real cameras, and with a version whose web alone does not work.

### Updates from the page

Since 26 December 2026 the page can show a new version and start the update (ADR 0030), if `install.sh` was allowed to set that up. GitHub tries it at every change with a real
systemd and Docker: an update that works, and one that does not record and is taken back. `testbed/update.sh` tries the helper with made-up repositories: old requests, requests with something
in them, no space, a computer that shuts down or was off, a new version that comes in between, and links that a taken over web could leave in the data. The page was looked at in Chrome with a simulated server. **Not tested:** with cameras, with detection, as root, a real power cut, and on other systems
than Ubuntu and Debian.

### Using it

On 23 December 2026 the page got a closer look at pictures, recordings that play in the list of events, the news on the
first page, one field that finds everything, and a menu at the bottom of phones. Tried with seven simulated cameras in
Chromium and, except for the mouse, in Safari of an iPhone simulator. On a real phone it was not tried.
[What was found](ux-review.md#the-second-look-23-december-2026).

### A detection that stops

Until now failures were told only for cameras and the recording. If the analysis stopped, for example because the driver of
the card broke down, the phone stayed silent, as if nobody had come. Now this is told after two minutes as well, also for a
single camera whose small stream fails while it is still recorded. A camera that is away is still one message. Tested with
invented states, **not** with a card that breaks down.

### A server that is gone

A computer without power or internet cannot send a message about it. It can now ask for an address every minute while recording
works, and a service elsewhere tells when that stops. Tested with a server of our own, that it is asked only while something is
recorded. **Not tested** with healthchecks.io, Uptime Kuma or a real power cut.

### A system disk that breaks

`nvr api` keeps a copy of settings, names and events beside the recordings, and `install.sh` offers it, see
[ADR 0023](adr/0023-settings-beside-recordings.md). Tried on the reference server with one simulated camera: the copy was there
within a minute. Then settings and databases were deleted and the installation was run again. The camera was recorded at once, the
bookmark was there, and so were the recordings made after the copy. With the answer no, the old copy was put aside. CI repeats
this with a login for every change. A review then found that newer data in `data` would have been overwritten, that detection stayed off
if the driver of the card was installed later, that the chosen models were lost and that two installations with the same recordings would
have filled the disk with copies. This is corrected; `testbed/restore.sh` tries parts of `install.sh` for it with made-up directories. **Not tested:** a disk that really breaks, another computer, and databases of many weeks.

### A recorder that is taken away

Recordings with events and bookmarks are copied to another place by WebDAV, see [ADR 0020](adr/0020-copies.md). Tests cover an
outage of hours, a restart in the middle, a full place, files that are gone or too short and wrong passwords. For every change
Apache takes the copies as a real server. A review found that a clock running ahead would have deleted all copies, that a file
finished late or refused once was never copied, and that one refused file held up everything older. This is corrected and tested.

Tried as a whole with three simulated cameras in 4K and a small server on the same computer: a copy was there 3 seconds after
its file was finished, at most 8. The server was away for three minutes; 45 seconds after it came back nothing was missing.
29 recordings that were deleted here were put back from the copies. All of them were known again after a start, and one was
played. After the corrections all of this was repeated, with a restart during the outage and with a server that refused large
files for a minute; nothing was missing in the end. **Not tried:** Nextcloud, a NAS, a line to the internet, real cameras, and more than some dozen files.

### A camera that is covered or turned

The detection learns for a day what each camera usually shows and tells when it has shown something else for minutes, see
[ADR 0021](adr/0021-views.md). Measured with small pictures of 16 real cameras, one every 10 minutes for 53 hours: after a day of
learning none of about 2750 usual pictures was taken for strange, and all that were covered or turned by at least 5 % of the width in
the computer were noticed.

Tried as a whole with three simulated cameras in 4K and the card. The day of learning was skipped by changing the files with the
views. One camera then sent a dark grey picture: it was noticed after 4 minutes and 50 seconds, and a webhook got the message with a
picture at most three minutes later. A new start of the analysis in between forgot nothing. After the camera was uncovered a
message told that it is over, and *It is right like this* made a new view count as usual. The page was looked at in Chromium, light
and dark and on the width of a phone. **Not tried:** a real camera that somebody covers, a whole day of learning in one piece, snow,
fog and months. A picture out of focus is not noticed.

### What cameras notice themselves

A doorbell, a wired contact, a person: cameras are asked by ONVIF and what they tell becomes a bookmark, see
[ADR 0022](adr/0022-events-of-cameras.md). Tests cover the words of several makers, cameras that never say that something ended,
and a camera that is away for a while.

Tried as a whole with a simulated camera: a webhook got the message 0.3 s after the bell, with a picture. After the camera was away
for some seconds it was asked again by itself. Neither the recorder nor the analysis started again when this was switched
on. The page was looked at in Chromium, light and dark and on the width of a phone.

The 16 real cameras of the reference server were asked once. All answered by ONVIF and said that they have events, and all refused
the login that is used for their streams. So a login for ONVIF can now be entered apart, and a camera that refuses it is left alone for
an hour, because some lock out the whole server. A review found that some kinds of refusal were not known as such and would have been
repeated every minute, and that a camera which allows only Basic authentication would have got the password in plain text. Tests cover seven
kinds of refusal now, and that each costs one or two logins. **Not tried:** hearing an event from any real camera or doorbell. The names
of the events come from other open programs and from forums, so some makes may need a correction.

### A disk that is about to fail

The disk at home had three commands that it did not answer in time, and nobody was told. `nvr api` now reads the lists that
Linux keeps about errors of SATA disks and of ext4, sends a message and shows it on the page *System*. Tested with invented
lists; on the reference server it finds the list of the right disk. **Not tested** with an error that happens while it runs, and
the names of errors other than a timeout were read out of the kernel module of Debian 13.

### What other recorders can do

On 23 December 2026 the documents of Frigate, UniFi Protect, Scrypted, Synology, Agent DVR and ZoneMinder were read for
functions that are missing here. Four were added:

- **Events that look like another one**, on all cameras.
- **Other messages at home than away**, and a pause for messages about events.
- **Motion in a part of the picture** ([decision](adr/0018-motion-search.md)).
- **Up to four cameras playing the same moment** with one time bar.

Tried with an installation of its own, four simulated cameras in 4K and the card, in Chromium in the size of a Mac and of a
phone, light and dark, and in Safari of an iPhone simulator:

- Four cameras stayed within 0.08 s of each other during 20 s, and within 0.05 s at four times the speed. While one camera had
  no recording for 26 s, the others played on and it came back by itself. In Safari they played and followed the time bar,
  but how far they were apart was not measured there. Real cameras may be further apart, because each recording follows the
  clock of its camera.
- Motion in a drawn part was shown on the time bar within seconds, on the phone as well.
- The first results for a person were the same person, on two cameras. The clips repeat, so this was easy. It says nothing
  about how well it works in a home.
- With a rule for *When away*, a webhook got nothing in a minute at home, four messages in 50 s away and nothing in 50 s of a
  pause. People walked in front of the cameras all the time.

**Similar events** can be refined with what is the same and what is different, they start from anything drawn around in a picture,
and make a trail from camera to camera. Tried with simulated cameras in Chromium, on the width of a phone as well: an answer
came in 16 to 43 ms, for a drawn picture in 0.15 to 0.43 s, with 300 events. On real cameras the search itself was
[measured](reports/2026-12-23-similar.md) and finds the same person on another camera badly; answers help, but not enough. A model
made for people now [looks at them as well](reports/2026-12-24-people.md#built-in): somebody right is among the first twelve in
26 % of the questions instead of 14 %. That is better and still not good. Measured with a copy of the events of the
reference server, for 1596 events of people in 15.5 hours; it has **not run there beside the cameras**.

**Home and away switch by themselves**, by phones or by a plan of the week, and the first page tells what happened while nobody was
at home. Tried on the reference server with a container that had a network card of its own in place of a phone: it was away
10 minutes and 2 seconds after the container had stopped, and at home 27 s after it was back. **Not tested with a real
phone**, which sleeps and changes networks. That a lost network sends nobody away is covered by a test of the program only.
A new rule is tried on the last seven days while it is set up; with 20,000 events that took 26 ms.

In Safari of an iPhone simulator eight cameras side by side, drawing a part and finding what looks like it worked. It showed
that the button to search a part was out of sight of the picture, which was corrected.

**Playing together** got a row of events for each camera, up to 16 cameras of which four play, a large picture that follows what
happens, playing without quiet times, and saving from all cameras at once. Tried with eight simulated cameras in Chromium:
four played, the clock ran 22 s in 22.2 s and 26 s in 26.2 s while the players changed, and the large picture went to the
camera on which something had begun. Four cameras were saved at once. More than eight cameras were not tried.

**Other programs can mark a moment** in the recording, with a key that can do nothing else unless you allow it to read
([decision](adr/0019-other-programs.md)). People can do it on the page. A rule for messages can tell a phone about it, with
the picture of whoever is seen there. The page was looked at with an imitated server only, in
Chromium, light and dark and on the width of a phone. A real Home Assistant marks a moment whenever this part changes. **Not
tried with a real doorbell or alarm.**

**Other programs get a picture of a camera**, of now or of any recorded moment. Tried with the card and three simulated cameras
in 4K: the picture of now, 853 × 480, came after 0.2 s, and the longest of 18 asked for at once after 2.8 s. One of an earlier
moment came after 0.4 to 0.6 s, from three seconds back. The card had 71 MB more in use at most than before, measured from
outside with other programs on it. A real Home Assistant shows the picture whenever this part changes, there made by a stand-in
for the analysis. **Not tried:** real cameras, many cameras for days, and cameras without detection.

**What was worth knowing.** The model that describes events also chooses up to four of them for the first page
([decision](adr/0011-descriptions.md)). Tried with six lists of invented events and Qwen3-VL-4B on an RTX 2060 Super: 1.0 to
2.2 s, no line that was not in the list, and the one person among 28 parked cars and cats was found. It repeats itself when
there is nothing else to tell; the same words are shown once. How well it chooses among events of a real home was not measured.
The list of events can ask the same for any time up to eight days. It was looked at in a browser with invented events, light,
dark and on the width of a phone. Then it was tried on a copy of the events of a home with 16 cameras, of which only numbers
were looked at. Half a day had 111 to 122 visits, and 277 were described altogether:

| | first version | reads in parts |
|---|---|---|
| read of eight days | the newest half day | everything described |
| time for a day | 3 to 4 s | 9 to 11 s |
| time for eight days | 4 s | 18 s |
| words that the description does not have, of about 700 | 14, 7 of them from other events | 9, none from other events |

Words that any description may have, such as *holds* or *walking*, are left out of that count. Whether it chooses what a
person would have chosen was **not measured**.

**When something came or went** was added after that. A simulated camera showed a car on a parking place for 90 s, and later a
picture in black and white as at night. Both moments were found, to the ten seconds of one file, with 36 pictures in 1.3 s, and
the night picture was not taken for a change. That was in four minutes of recording. For a whole day it was only computed:
a test finds a car that left with fewer than 50 of 8640 pictures. A week of a real camera, with rain and shadows, was not
tried.

Not tried: a real phone, more than four minutes of motion, and all of it on real cameras.

**Some cameras only.** Somebody who only watches can be limited to some cameras ([decision](adr/0009-web-access.md)). A test asks
for everything of a hidden camera, one address after another, and looks for its name in all lists. Tried in a browser with
invented cameras, light and dark, on the width of a phone. That an open live view ends after a change was not tried.

### Trucks, buses and more animals

Until now a truck was found only if the model took it for a car, and the program asked for six kinds only. **On photographs
18 % of the trucks were found, now 77 %**, and 87 % of the buses instead of almost none ([measurement](reports/2026-12-24-kinds.md)).
Trucks and buses are looked for unless the settings name the kinds themselves; then they have to be added there. Birds,
horses, cows, sheep and bears have to be switched on. The model is the same, so it needs neither more memory nor more time,
but the image for the analysis has to be built anew, which an update does. The new kinds were not tried with pictures from
security cameras.

The language model is now told which kinds there are. Before, it called most dogs and cats people, and only the words of its
description saved the events. It names 121 of 182 things rightly instead of 58.

### Never a car here

A place can now be ignored for one kind of object, by a button at a doubted event or in Zones, and a mistake that comes back
at the same place is offered to be ignored. Masks of Frigate for one kind of object are taken over by the import.

The rule was tried on the events of three days from 16 real cameras, only by counting. On one camera all 16 cars were doubted.
The rule finds two places there with 11 and 5 of them, so it would offer to end all 16. It offers nothing on the other
cameras. Not tested: whether the mistakes stay away afterwards, and the button with a real camera.

### Gaps in recordings

In six hours on 23 December 2026, 258 gaps longer than 0.3 s with 316 s in all were in the index for one of the 16 real
cameras, and 215 and 142 for two others. There were two causes:

- **A single broken packet ended the connection.** Connecting again took one to two seconds. The camera, which also
  loses many packets, sent such nonsense 75 times. Now the packet is left out and counted as lost, and only if no picture
  follows for two seconds is the camera connected to again. Tried with a camera made for the test.
- **Another announced frame rate began a new recording.** Some cameras change it many times an hour. The time of the new
  recording was that of its first, large and therefore late picture, which made a gap in the index and a break in playback.
  Now the recording goes on if nothing else has changed. Tried with a simulated camera, old and new version at the same
  time: seven new recordings in 30 s against none. Chromium and Safari in an iPhone simulator play across the change.

In the first minutes on the real cameras a broken packet came and was left out, and none of the 16 recordings was divided.
The cameras themselves pause for 0.32 s at such a change. That stays, and so does what the first camera loses on its own. After the change the scenario `nvr-smoke` with 16
cameras passed.

The night after that, all 16 cameras were recorded for 8.3 hours, 133 hours of video together. The index has one gap, of
5.0 s. Three cameras lost packets, 57,000 together, in 26 of 57,663 files; the other 13 lost none.

**The computer does not lose them.** For three hours of the next morning the recorder was watched twenty times a second. In the first 119
seconds with a loss, never more than 4 kB waited to be read and nothing waited to be written. Two of the cameras lose
packets in the same hours, between 07:00 and 15:00 UTC and never at night, on both days that are recorded. A camera then
loses about 1,270 packets at once, which is one keyframe, and less video than usual comes through. So these cameras, or a
part of the network that they share, are too slow at that time. Which of it is **not known**.

Such a file is there from beginning to end, but the picture in it stands still or falls apart. The page did not say so.
Now the time bar hatches these times, and a note over the picture says that a part did not arrive. The view of several
cameras side by side tells it for each camera. Before a part is saved the page says for how long its picture is damaged, and
so does the list of exports. The downloaded file itself does not say it.

The recorder remembers the time from the last picture before the loss to the next keyframe, one time for each file. For
recordings made by an older version only the file is known. Tried with two simulated cameras with a keyframe every two
seconds, one of which lost packets for one and a half seconds of every minute: four of four such times were marked, each 3 s long,
and nothing for the other camera. Looked at light, dark and on the width of a phone.

**When packets are lost** is now shown on the page *System*: one row for each camera with the half hours of the last day.
If two cameras lose packets in the same half hours so often that chance explains it in less than one of a thousand cases,
the page names them together, because they probably share the reason. On a copy of the index of the reference server it
named the two cameras that had been found by hand before, and no other of the nine with a loss. That shows a common time,
not the reason. The question to the index took 14 ms with 181,000 files. Looked at light, dark and on the width of a phone.

### A review of everything

Three language models read the code for recording, detection and the web on 23 December 2026, each looking for what could
go wrong in a home. What they found was corrected, each with a test where one was possible. What mattered most:

- **Recording:** a damaged index, a disk that is not mounted, a file that cannot be deleted, a clock that jumps, and a
  mistake in the settings no longer stop it. A damaged index was tried live: rebuilt in 2.4 s with all 2,666 entries.
  The others were tried in tests of the program only.
- **Names:** a face or a plate of somebody else in the same picture could give an event a wrong name.
- **Installing again** after a failure used a new directory each time, and could overwrite settings written by hand.
- **Passwords:** a hidden password could be sent to another device by whoever may change cameras, and a camera could ask
  for the ONVIF password in plain text. Neither works any more.
- **The page** lost what had been typed when somebody left it, and a picture of the open camera stayed grey.

Found in use on the same day: a face with a new name stayed among those without one. The page showed it again at once, and
some faces were not recognised on their own picture. The same face could be stored several times. Blurred faces are not
offered any more.

**Recognising faces is still weak on these cameras.** 26 faces of two people had been named by hand. Each was
compared with the 25 others: 5 got the right name, 1 the wrong one and 20 none. Since a face is compared with the average of
a person it is 9, 0 and 17, and of 137 poor faces of strangers 5 instead of 31 got a name. On 87 other faces 34 names are right and 5
wrong, before it were 47 and 16. It is better and still not good: more than half stay without a name. See the
[report](reports/2026-12-23-plates-and-faces.md).

With 53 named faces new ones still asked for a name. Now the faces of an event are put together and what all faces share is
taken away: **of 52 events 20 get the right name instead of 12**, 2 a wrong one instead of 0, and 0.3 instead of 4.3 % of the
strangers get one ([measurement](reports/2026-12-24-names-for-faces.md)). Events from before keep one face and gain nothing.
**That was measured on the wrong faces:** only on those that people had named, which are the ones the program had not
known. On the server of the home 204 of 530 faces lost their name on 24 December. With a limit of 0.25 instead of 0.35 it
is 49, 45 others got one, and 2.9 % of the strangers. The server runs that since the same afternoon: 547 of 819 faces have a
name.
A face that has no name when its event ends is now looked at up to 11 more times: 28 instead of 22 of the 52 are recognised, 4
instead of 3 wrongly. Of 111 faces from two days 84 instead of 69 got a name. If only one of the two people is known, the other
one gets their name in 11 instead of 10 of 52 events. The server does not run that yet.
A face that is blurred or on a television can be deleted and is not looked for again.

**Memory of recording:** in the first half an hour with 16 real cameras it grew from 113 to 126 MB and then stood still for
8 minutes. The C library keeps memory for each thread. With the settings that the analysis already had, two recorders side
by side on the same 16 simulated 4K streams took 34 instead of 62 MB after 7 minutes, with the same processor time (14.7
and 14.4 % of a thread). Not measured over days.

### Finding cameras in the network

*Add camera* shows the cameras that answer to WS-Discovery. On the reference server it found a simulated camera in a network of
Docker three times out of three, in 3 seconds. The 16 real cameras there are in a network of their own behind a router, where such
a question does not get. **Not tested:** any real camera, and a server with a firewall.

### Who comes in and who goes out

Rules for messages and the page of events can ask for somebody who was in one zone before another. Tried on the reference server with
three simulated cameras in 4K, whose short films repeat, and with the two halves of the picture as zones. The first try showed that somebody who
came in and went out again within half a minute counted only as coming in. Now an event keeps the whole way. After that the way of the person
who walks in and out was right each time, five out of five. Another one stands at the edge between both zones and sways over it for a moment, and
that counts as well; so the guide asks for a gap between zones. Somebody who was lost for a moment between two zones could have them in the
wrong order before; that is corrected and tested. **Not tested:** real cameras. The 16 of the owner have no zones yet.

### Events as a table

*Save as table* asks for the events that fit the filters, 500 at a time and at most 10,000, and the browser makes a CSV file of them. The server was not
changed, so filters and limits for single cameras hold as in the list. Text that a spreadsheet would calculate, such as a sign that begins with `=`,
is made harmless. Tested: the rows, the pages and the limit by unit tests, and the button in Chrome with a simulated server. **Not tested:** opening the
file in Excel or LibreOffice, and thousands of real events.

### Names for cats and dogs

They get names like people do ([ADR 0029](adr/0029-cats-and-dogs.md), [how to](guide.md#cats-and-dogs), [measurement](reports/2026-12-26-cats-and-dogs.md)). The program was given 1778 pictures
of cats from the cameras of the owner on the reference server: its numbers agree with those of the measurement. The page was tried in Chrome with invented animals: naming, adding to
a name, correcting a wrong one, the filter and the switch, light, dark and on the width of a phone.
**Not tested:** how often a name is right, because nobody has named the cats yet, more than two animals, and dogs.

### Searching by name

On 26 December 2026 the field on the page of events and *Find* learned the names of people, cats and dogs, also with a time, a camera or a
description. Tried with tests and on the page with an imitated server, light, dark and on the width of a phone. It uses the filter for people that was
there before. **Not tested:** a name together with a description on real recordings.

### Passkeys

Log in with a finger, a face or the PIN of a device ([ADR 0028](adr/0028-passkeys.md), [how to](guide.md#log-in-with-a-passkey)). Tests cover all three
kinds of signature, answers for another page, another name, another person, without the owner, too late and used twice. Tried with the whole
server in Chrome on `localhost` with a simulated device: adding, logging in, a finger that is not verified, removing, somebody who may
only watch, and the address of numbers. Light, dark and on the width of a phone. **Not tested:** a real phone or key, Safari and Firefox,
Tailscale and a reverse proxy.

### A code from the phone at the login

See [ADR 0026](adr/0026-code-at-the-login.md). Tests compare the codes with those of the standard and cover that each works once, that five wrong ones lead to a
rest, that the password alone opens nothing, and that nothing changes before a code has fitted. Tried on the reference
server with simulated cameras: the reader for QR codes of macOS got the right address from the picture, and codes computed by another program opened the login.
The page was looked at in Chromium, light and dark and on the width of a phone.
**Not tested:** with an app on a real phone.

### Links to exports

*Share* makes a link to one export for some days, see [ADR 0025](adr/0025-links-to-exports.md). Tests cover that it opens this export and nothing else,
ends by time, by hand and with the export, outlasts a start, and is not kept in clear. The page was looked at in Chromium with invented exports,
light and dark and on the width of a phone. Tried on the reference server with simulated cameras and a login: the video played and could be read in parts
without a login, everything else stayed closed, and an ended link was refused at once.
**Not tested:** from the internet, behind a reverse proxy, and on a real phone.

### Who did what

Logins, wrong passwords, who watched or downloaded recordings and every change are noted, see [ADR 0024](adr/0024-who-did-what.md).
Tried on the reference server with simulated cameras and without logins: each of nine things done was listed, also after a restart, and a damaged
file was put aside and begun anew. Tests cover two people with logins and that no password gets in. The page was looked at in Chromium with
invented entries, light and dark and on the width of a phone. **Not tested:** weeks of real use, and an installation behind a reverse proxy.

### Everything in one message a day

A rule can send a summary of the day at a chosen time. Tried on the reference server with four simulated cameras: it came 5 seconds
after the minute had begun, by ntfy's way of sending and as JSON, and not again after `nvr api` was started anew. A camera without a picture was the
title, and one that was lost during the trial was told with its gap, then as not recorded. Reading a day from the index,
164,000 entries for the 16 real cameras there, took a small script 0.8 seconds. The choice of the language model was tried with an imitated one.
**Not tested:** a real phone, and a summary of a whole day.

### Speed in zones

On 26 December 2026 zones learned to measure how fast vehicles drive (ADR 0027). A simulated camera five metres above a road was used in the tests: without trembling the speed is
right within 0.2 km/h from 10 to 90 km/h, with boxes that tremble by 3 % of their size within 10 % from 20 to 70 km/h. A measured piece of each side is enough; how exact that is was simulated only. A zone of any shape can have a scale, a measured
rectangle on the same ground; in the tests one of 2 x 4 m gave the speed within 0.3 km/h from 10 to 50 km/h, and within 20 % with trembling boxes. The page was tried with an imitated server. **Not tested:** a real car with a known speed.

### Prometheus and Grafana

On 25 December 2026 an overview and alerts were added in `monitoring`. `testbed/monitoring.py` lets a real Grafana (13.4.1) take the overview on GitHub's
computers and asks every panel for its values, with invented measurements. `promtool` tries when each alert comes and when not. A test looks whether the
program has all measurements that are asked for. **Not tested:** real cameras, for days, or in older versions. In the home where Ninelives runs, none of 23,478 measured times was above a second, and at 15 cameras 54 pictures were left out while 257,427 were looked at, far below the limits of the alerts. The limit for lost packets is chosen, not measured.

### Homepage

On 26 December 2026 a tile for the start page Homepage was added in `monitoring/homepage.yaml`. `testbed/homepage.py` lets a real Homepage show it on GitHub's
computers and reads the page: all is well, the recorder and the detection stand still, and the detection is off. The answer it gets is the example in `docs/api.md`,
which a test compares with the program. **Not tested:** together with a real installation.

### Home Assistant

Until 24 December 2026 the messages over MQTT were only tried with a broker. Then a real Home Assistant (2026.12.3) ran
beside `nvr api` on GitHub's computers, `testbed/home-assistant.py`. The sensors and the picture were right from the start.
But a camera that was removed stayed there for good. This is corrected, also if it was removed while the program did not run.
New are the last event in words and whether somebody is at home. The events are invented. **Not tested:** Home Assistant with
real cameras, for days, or in an older version.

The connection to the broker can be encrypted since 25 December 2026. The trial on GitHub connects to a real Mosquitto that way, with a certificate as
people make them at home, of the old version 1. Unit tests cover a wrong name, an expired, an unknown and a replaced certificate, and a broker that does not encrypt.
**Not tested:** brokers on the internet, and others than Mosquitto.

On 25 December 2026 a ready-made automation was added, `home-assistant/message.yaml`, which sends messages with a picture to the app of Home Assistant.
The same trial imports it and an imitated phone gets the messages: with the right picture, completed by the description, only for a zone, and taken back after a false
alarm. So that a zone can be waited for, MQTT now also tells when somebody comes into one, and when something turns out to be of another kind. **Not tested:** a real phone, and importing it by its address on the page.

On 26 December 2026 sensors for zones were added, such as *Person in Yard*. They were tried in the same way, with invented events, and the tracker with invented
ways. At the same time a mistake was corrected: after a start of `nvr api`, whoever was in front of a camera already was not counted. **Not tested:** zones
of a real camera, and a light.

It can now show live video, too. Home Assistant takes the address, plays a test picture that go2rtc makes, and records it,
in H.264 and in H.265 with sound.
`ffmpeg` read both streams of a simulated 4K camera. Ten programs at once with the large stream needed 1 % of a processor and
12 MB in `nvr api`, and 9 % in go2rtc. **Not tested:** real cameras and other programs than these two.

[docs/api.md](api.md) describes what other programs can ask for. A test compares its examples with the answers, and looks
whether an address is missing.

On 25 December 2026 the bell of a camera and what else it notices itself were added, as events that can start an automation. The bell
is a program that behaves like a camera. **Not tested:** a real doorbell.
A rule can be about a group of cameras and send its events as an alarm, with the highest priority of ntfy (26 December 2026). Tried with tests and on
the page with an imitated server, light, dark and on the width of a phone. **Not tested:** how a real phone rings.

A rule for messages can choose which bookmarks it tells about. Tried with tests and on the page with an imitated server, not with a
real phone.

### A second review

Several language models read the whole code again on 24 December 2026 for security, speed and mistakes, and others tried to
refute what they had found. 34 findings were left: 5 severe, 14 medium and 15 small. 33 are corrected, and almost every
correction has a test that failed before. What mattered most:

- **Recording:** all five severe ones. Too much or too early was deleted when the clock had jumped, when the index could
  not be written, and on file systems that show freed space later. A broken index stopped the recorder altogether. Now it
  records without one and catches up.
- **Access:** go2rtc told the passwords of the cameras to every program on the same computer. Other users of the computer
  could read the recordings; new installations close them. One address could keep everybody else from logging in.
- **Clips** of more than 13 hours had a wrong length.
- **Speed:** the page asked for much more than it needed, and searching in a time read the numbers of all events.

It was tested by programs on GitHub's computers and with a simulated server for the page. Then the recorder itself ran there:

- `testbed/run.sh nvr-smoke`, 16 simulated cameras with faults: no problem that a fault does not explain. Killing the
  recorder cost 1.0 s.
- `testbed/broken-disk.sh`: disks of 1.3 GB that fill up, and an index whose file system stops with an error. The version
  before deleted 40 files at once on Btrfs, now it is 20, as on ext4. It also did not record at all when it was started with
  that broken index. Now it does, and the index has every file once its disk is back. On so small a Btrfs, writing failed
  now and then for lack of space and was repeated; no pause was found in what was left.

The server of the home runs this version since 24 December 2026. The change cost each of 16 cameras 1.5 to 1.8 s. The first
four minutes had no warning; **longer was not looked at yet**. Not tested: hardware that breaks, a large Btrfs, ZFS and an
iPhone.

One finding is open, because the owner has to decide: see the open questions.

### A camera that comes back

On 24 December 2026 one real camera sent nonsense and had to be connected to again, which made a gap of 3.4 s. For about
2.2 s of it no whole picture came. The rest was lost by waiting and connecting, and that led to three mistakes:

- After a good connection broke, the program waited a second for no reason. Now it connects at once.
- A camera that was away was looked for after 1, 2, 4, 8 and then every 10 s. Now it is every second for the first 600
  attempts, and later every 10 s. A refused login is still tried less and less often, because cameras lock out who tries
  too often. So are cameras through go2rtc, which does not say what is wrong.
- With UDP it waited five seconds for the old session before each attempt. Now only once.

Measured with 13 simulated cameras, each switched off twice for 10 to 20 s, from their return to the first recorded picture:

| | mean | longest |
|---|---|---|
| before | 5.8 s | 10.0 s |
| now | 0.7 s | 1.1 s |

**Not tested** with real cameras that start again.

The connection of that evening did not have to end at all. One packet had a ruined header, and the program can read what
follows it. Such a packet now costs the picture it belonged to, as other nonsense did before. A report of the camera that
cannot be read costs nothing; before, it ended the connection as well. Tried with a simulated camera that sends the same
error. How long the gap would have been that evening is not known, because the camera also sent other nonsense then.

## Results of M2

Measured on the reference machine below with 16 simulated cameras, beside a running production Frigate.
Real cameras have not been contacted. Reports: [detection with 17 faults](reports/2026-12-22-nvr-detect.md),
[capacity](reports/2026-12-22-nvr-capacity.md), [accuracy on COCO](reports/2026-12-22-coco.md).

| Limit for 72 hours | Result of 11 minutes |
|---|---|
| 72 hours with faults | **Not run** |
| unplanned crashes: 0 | 0 |
| gaps in recordings outside planned outages: 0 | 0, also while the analysis was killed twice |
| graphics memory of `analyze` at most 3.5 GB | 677 MB at most |
| growth of memory after the first hour at most 100 MB | **Not measured in this test.** In 4 quiet hours with 4 cameras 71 MB, see below |
| at least 80 pictures/s through the model | 138.9 |
| 95 % of detections stored within 500 ms | 95 % within 200 ms |
| dropped frames below 1 % | 0.16 % |
| precision and recall on annotated recordings | **Not measured**, annotations are missing |

The run before this one was broken off by the test program after 450 s: Docker had not confirmed the end of the
killed analysis within its own limit, it took 14 s. Models were being downloaded to the disk with the recordings at that
time and the queue of the recorder grew to 160 MB, so the slow disk is the likely reason. The run was repeated without
other work and is the one reported.

Stricter targets, half of what Frigate needs:

| | Target | nvr, recording and analysis | Frigate 0.16.3 |
|---|---|---|---|
| graphics memory | 1 GB | 0.68 GB | 1.95 GB |
| memory | 2.2 GB | 1.1 GB, 1.2 GB at most | 4.5 GB |
| processor, in threads | 1.1 | 0.53 | 2.2 |

A card that stops answering was imitated by replacing `cuCtxSynchronize` in the memory of the running analysis with
an endless loop. The analysis gave up after 34 s, was started again by Docker, and detected again 37 s after the
failure. The recorder is another process and does not use the card.

The comparison has limits. Both had the same cameras, but not the same model, and they do not choose the same
pictures: Frigate ran 51 detections/s, nvr 35.5 pictures/s. In the capacity test, at 139 pictures/s, nvr used 0.69 GB
of graphics memory and 0.63 threads. The embeddings of the Frigate configuration were off in the test.

## Results of M1

Measured on the reference machine below, with simulated cameras.

| Requirement | Result |
|---|---|
| 24 hours, 16 cameras, no gap outside planned outages | **Not run.** An 11-minute run with 16 cameras and 15 faults has passed: [report](reports/2026-12-22-nvr-full.md) |
| After `kill -9` at most the last unfinished segment is lost | at most 1.1 s of video lost, earlier files play |
| Recording continues within 30 s after a camera returns | after 4.9 to 6.1 s |
| A full disk does not end the process | `testbed/full-disk.sh` passes; the same process records again once there is space |
| A crash of the web does not interrupt recording | the web and the live view were killed with four cameras running; no gap in the recordings |
| Understandable errors in the configuration | `nvr check` names the place and the mistake; covered by tests |
| Camera passwords stay out of logs, API and arguments | `testbed/deployment.sh` passes |

The recorder used 24 % of one CPU thread and 66 MB of memory for 16 cameras, and no GPU.

The pages were tried in a browser with four live 4K cameras (H.264 and H.265): login, overview, live view,
playback, stepping by frame, speeds, a lost camera, a stopped recorder, phone size. Full screen could not be
tried, because the browser used for the test does not support it. How the design was reviewed, and by whom:
[ux-review.md](ux-review.md).

## Not done or limited

- The 24-hour and 72-hour tests. "Runs for weeks" is therefore a goal, not a finding.
- Detection at night, in rain and with insects. The simulated cameras show daylight and indoor scenes.
- The numbers that decide when an event begins and ends were chosen by eye on MEVA clips.
- Sound is recorded only if the camera sends AAC. It has been tried with a simulated camera that flashes and beeps
  at the same moment, not with a real one. Picture and sound were as far apart as an independent receiver found them.
- Playback pauses for a moment where the sound of a camera was switched on or off, because the player starts anew.
- Searching and descriptions have been looked at by eye on four cameras. How often they are right on pictures from
  security cameras is not known.
- UDP cameras can lose single frames when the computer is overloaded. A larger receive buffer needs a system
  setting (`net.core.rmem_max`), which has not been changed. TCP is the default and does not have this problem.
- If a camera's video is held up for more than a minute after connecting, or its own clock runs ahead by a few
  seconds, recorded times may be off until the next file.

## Open questions

- A directory for recordings on another disk that has no mark counts as a new disk, and recording begins there.
  That helps whoever puts in a new disk, but after a mistake in mounting it can be the wrong one.
  [ADR 0013](adr/0013-settings.md) says that nothing is recorded without the mark.
- Vectors are kept in SQLite instead of LanceDB ([why](adr/0010-search.md)), and the language model runs through Vulkan
  instead of CUDA ([why](adr/0011-descriptions.md)). Both differ from the plan and may change.
- Whether RF-DETR may be the default, although it was pretrained on Objects365
  ([why this matters](adr/0003-detection-model.md)).
- Pictures of security cameras annotated by people are missing. MEVA's annotations cover only objects in selected
  activities, so they cannot measure recall. The limit for precision and recall can be set only after that.

## Results of M0

- `testbed/run.sh` starts 16 cameras, runs a fault scenario and writes a report with one command
  ([report](reports/2026-12-22-full.md)).
- A separate Frigate 0.16.3 on the same cameras used 1.95 GB of VRAM, 4.5 GB of RAM and 2.2 CPU threads
  at 51 detections/s ([report](reports/2026-12-22-frigate-0.16.3.md)).
- The detection evaluation works on hand-made examples. It has not been used on real annotations.

## Decisions

See [adr/](adr).

## Reference machine

i5-10600, 46 GB RAM, RTX 2060 Super, driver 550.163.01, Debian 13. It also records the cameras of one
home: 16 cameras, 4K H.264, about 120 Mbit/s in total (1.3 TB per day). Two cameras send
keyframes up to minutes apart. H.265 used to show grey areas and was switched off.
