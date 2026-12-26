# Guide

Everything here can be set on the page, unless it says otherwise. [nvr.example.toml](../nvr.example.toml) has the same
settings for those who prefer a file. What the page saves replaces the same part of `nvr.toml`; see
[what is where](by-hand.md#what-is-where).

[Finding your way](#finding-your-way) · [Cameras](#cameras) · [Recordings](#recordings) · [Detection](#detection) · [Searching](#searching) ·
[Descriptions](#descriptions) · [Models for your card](#models-for-your-card) · [Number plates and faces](#number-plates-and-faces) · [Cats and dogs](#cats-and-dogs) ·
[Messages](#messages-to-your-phone) · [Home Assistant and MQTT](#home-assistant-and-mqtt) · [Measurements](#measurements) ·
[When something does not work](#when-something-does-not-work)

## Finding your way

- **Find** in the menu, or `Ctrl K` or `/`, leads anywhere from one field: the name of a camera, a page, `14:30` or
  `gate yesterday 9:05` for a recording, `people last night` for events, `Anna yesterday` for somebody you have
  [given a name](#number-plates-and-faces). Anything else is searched in the pictures.
- **Look closer:** turn the wheel over the picture of a camera, spread two fingers or press twice. Drag to move. It works
  live and in recordings; a saved picture is always the whole one. The wheel and two fingers also work with several cameras,
  in *Pictures only* and *Side by side*, where pressing a picture opens its camera.
- **Since you looked last** on the first page shows what is new. Rest the mouse on an event, there or in the list, and its
  recording plays in place. That needs a format your browser can play, as the recording itself does.
- **Side by side:** the button with four squares, beside the name of a camera, plays the same moment on up to 16 cameras
  with one time bar. It begins with cameras of the same group; choose others below. Every camera has its own row with what it
  saw; press one to go there. *Follow* makes the camera large on which something happens. *Only events* leaves out the time
  in which none of them saw anything. The button with the arrow saves the same part from all of them. Four cameras play at
  a time, those that see something; the others show a picture every ten seconds. All of them wait while one loads, for six
  seconds at most. On a phone the button is below the time bar.
- **Copy link**, among the buttons for saving, leads to the moment on the screen, for somebody who can open the page.
- `?` shows all keys. The version is at the bottom of the menu, on a phone under *More*. After an update, load a page that
  was open once more.

## Cameras

**Camera setup → Add camera.** The page shows cameras that answer in the network. Choose one or enter its address, then its
login, and press *Find streams*: the camera is asked over ONVIF. The
largest stream is recorded, a small one is used for the live view and detection. *Try it* shows a picture before anything
is saved. Other cameras are recorded without a gap meanwhile.

- Cameras are found only in the networks to which the server itself belongs. If yours are behind a router in a network of their
  own, which is a good idea, enter the address. A firewall on the server can hide them, too.
- A small stream of about 640 × 480 or 704 × 576 with 5 to 15 pictures per second is right. **Without it there is no
  detection** on that camera.
- One key frame every one to four seconds makes playback jump faster. Many cameras call it the I-frame interval.
- RTSP over TCP is the best choice. With UDP a busy network can lose single pictures; the recording is then marked.
- RTSPS, RTMP, HTTP (FLV, MPEG-TS, HLS), DVRIP and Bubble work through go2rtc. HLS sends video in portions of a second or
  more, and of each portion only the last picture gets to the model, so do not use it for the small stream. MJPEG cannot
  be recorded.
- **Sound** is switched on for each camera. The camera has to send AAC to have it recorded.
- **Cameras that turn** show arrows and their saved positions over the live picture if ONVIF was found.
- **What the camera notices itself**, such as its doorbell, can be marked and told: see
  [below](#what-cameras-notice-themselves).
- **Zones and ignored areas** are drawn on the live picture. A zone can ask that somebody stays there for some seconds.

**From Frigate:** Camera setup → Import from Frigate reads its `config.yml` and shows what it found, and what works differently
here, before it saves anything. Recordings and events are not taken over.

## Recordings

Recordings stay as long as there is space, then the oldest are overwritten. *Settings → Recordings* can limit days, for
all cameras or one, and keep recordings with events or motion longer than the rest. The page *Storage* tells for how
many days the disk is enough. A 4K camera needs about 80 GB a day.

A part of a recording can be downloaded, or kept under *Exports*, where nothing deletes it. Both also work as a
time-lapse.

*Share* beside an export makes a link for somebody without a login, such as a neighbour or the police. They see this one video, can
download it, and nothing else. It works for 1, 7 or 30 days, and *End the link* stops it before. It is shown only once. At home it usually works only
in your own network or over your VPN, because nothing here opens your router. For somebody outside, download the video and send it.

If recordings have a disk of their own and it is missing, recording stops with a message instead of filling the system
disk.

### When the disk of the system breaks

Recordings on a disk of their own are still there then. So that cameras, zones, names, accounts and events are not lost either,
a copy of them is kept beside the recordings: settings within a minute after a change, databases once a day.

Put in a new disk, install Linux, connect the disk with the recordings and run the [installation](../README.md#install) again. Choose the same
directory for recordings; it suggests one where it finds a copy. Then it asks whether to use it. Everybody logs in with the password from before. What was
found or named since the last copy is missing. Recordings are added again by themselves, also those made after the copy.

- **Passwords of cameras are in the copy**, readable for whoever has the disk. The recordings are not encrypted either. To have
  no copy, switch it off under *Settings → Recordings → Settings beside the recordings* and delete the directory `.backup` there.
- It does not help if both are on the same disk, and not if somebody takes the computer along. *Settings → Recordings* tells the
  first, and for the second there are [copies in another place](#copies-in-another-place).
- If there is no driver for the graphics card yet, everything else works. Install the driver and run the same command again.
- If you answer no, the old copy stays in a directory `.backup-` with a number. The new installation never overwrites it.

### Copies in another place

Somebody who breaks in can take the computer with the recordings along. *Settings → Recordings → Copies in another place* sends
recordings with events and bookmarks to a folder somewhere else, some seconds after they were made. With a camera that rarely
sends keyframes it can take up to five minutes.

1. Make a folder for it on a server that speaks WebDAV, best with an account that can do nothing else. In Nextcloud the
   address is `https://YOUR-CLOUD/remote.php/dav/files/USER/FOLDER`, and a password for it is made under *Security → App
   passwords*. On a NAS, WebDAV often has to be switched on first.
2. Enter the address, the name and the password. Some seconds after saving, the page says whether it works.

If the other place cannot be reached, what is missing follows later, the latest first. When it does not work for ten minutes,
phones that hear about failures are told. Copies are deleted after 30 days or as many as you say, and earlier if there is no
space left.

**To see copies**, open them there: they are ordinary MP4 files of a few seconds, by camera, day and hour. The hours are in UTC.
**To have them back**, copy the directories of the cameras into the directory for recordings while the program is stopped.
They are as old as they were, so on a full disk they are the first to be deleted again. Leave more space free before, or
look at them where they are.

Whoever has the computer also has the password for the copies and could delete them, so a place that keeps deleted files for a
while is better. The copies are not encrypted.

## Detection

People, cars, trucks, buses, bicycles, motorcycles, dogs and cats are found on all cameras with a small stream. Birds,
horses, cows, sheep and bears can be switched on, for all cameras or for one. Vans and pickups are sometimes cars and
sometimes trucks for the model, so choose both. The model looks only at
pictures with motion, and while it follows something. For all cameras or one you can choose what to look for, how sure the
model has to be, and the smallest size.

If something is reported by mistake again and again, say that it is never there:

- An event with a doubt (*Car?*) has the button *Never a car or truck here*. Only this is ignored, and only at that place.
  People and everything else are still found there.
- With descriptions, the page of events offers this on its own when the language model has doubted the same thing at the same
  place at least five times in two weeks and has never confirmed it there. It never offers this for people. Nothing is
  ignored before you agree.
- In *Zones* you can see these places, change them and remove them. An ignored area without a chosen kind ignores
  everything, people included.

If mistakes come from many places, raise the certainty for that object.

## Searching

The page of events finds pictures by a description in English, such as "man with a red backpack". It runs on the
processor, and new events can be searched after some seconds. The best matches come first; the page says when nothing
seems to fit.

**Somebody by name.** Write the name of a person, a cat or a dog, there or in *Find*: `Anna`, `Anna yesterday`, `Anna garage` or
`Anna with a red bag`. The name comes first, accents do not matter, and *garage* is a camera or a group. It finds the events in which the face or the
animal was recognised, so it misses those where it was not to be seen well. To search the pictures for that word instead, press the
line below the field.

**A part of the picture.** Open a camera, press the button with the dashed frame (or `A`, on a phone *Search a part*) and
draw over a place: a door, a parked car, a parcel. The page then shows, instead of the other cameras:

- **Motion:** every time something moved there, as a picture, with what was recognised. Choose *Nothing recognised* to see
  only what is no event. The time bar shows the same times, and the arrows lead to the one before or after, up to seven
  days away. This needs detection on that camera, and it knows nothing about the time before the version that brought it.
- **Came or went:** when something appeared there for good or was gone, with pictures from before and after. Choose the time
  on the bar, 24 hours or seven days. It looks into the recordings, so it works on every camera and on old recordings,
  too. Somebody who only walks by does not count, nor does a camera that switches to its night picture. Something that
  came and went again between two of the pictures it looks at, 45 minutes apart in a day, can be missed; a shorter time
  finds it.

**What looks like this.** *Similar*, on a card in the list and beside an event that is being played, finds what looks most
like that event, on all cameras. For something that is no event, draw around it in a picture, live or in a recording, and
press *Find similar*: a bag, a van, somebody the detection has missed.

Then say of what you see whether it is the *Same* or *Different*. Each answer makes the search better, and what is the same
is put in order of time at the top: when it was where. *Just before and after* shows what all cameras saw within five minutes
of that, which is where somebody is found most easily. *Side by side* plays the cameras of this trail together. The address
of the page holds the answers, so it can be kept as a bookmark; a picture you have drawn around is only known to the browser
in which you did it.

It compares looks, not faces. People are compared from head to foot as well, by a model made for that, some seconds after
they have left; after an update those of the last seven days follow little by little. Even so it is rough: in the
[measured home](reports/2026-12-24-people.md#built-in) somebody right was among the first twelve in one of four searches on
other cameras. Expect to need your answers, and do not take the order for a proof. A camera on which
nothing is to be recognised is left out of the comparison from head to foot.

**Save as table** at the top of the events makes a file for a spreadsheet, for an insurance or the management of a house: when, which camera, what,
names, number plates, zones, the description and a link to the recording. It has all events that fit the filters, not only those on the screen, up to
the latest 10,000. Columns are divided as spreadsheets in the language of the browser expect it. If all of it lands in one column, choose the other sign,
comma or semicolon, while importing. On a phone it is the button with the arrow.

## Descriptions

A small language model describes every event in a sentence or two and gives a second opinion on what was detected. Events
where it does not see the object get a question mark and are never deleted. With descriptions on, messages to your phone
wait up to a minute for that opinion.

`install.sh` offers it on cards with 4 GB or more. Any other server that speaks the protocol of OpenAI and understands
pictures should work as well. Pictures of events are sent there without encryption, so use one of your own.

**[Which model for your card, and how to connect it](language-model.md)**, step by step: the same models as in the
installation this program was made for, a file of your own, Ollama, vLLM or another computer.

## Models for your card

Two lines in `.env` choose the models. `./install.sh --detector rfdetr-m --describer medium` writes them and builds anew.

| Memory of the card | `DETECTOR=` | `DESCRIBER=` | Together they take |
|---|---|---|---|
| 4 GB | `dfine-s` (default) | `small` (default) | 3.0 GB |
| 6 GB | `rfdetr-m` | `small` | 3.2 GB |
| 8 GB and more | `rfdetr-m` | `medium` | 5.3 GB |

Detection alone takes 0.7 to 1 GB. The memory was measured on an RTX 2060 Super with 8 GB, the only card tried so far.
There is no larger choice for descriptions on purpose: models of twice the size were slower and made more mistakes.
`DETECTOR` can also be `dfine-n`, `dfine-m`, `dfine-l` or `rfdetr-s`. RF-DETR is more precise, but read
[why it is not the default](adr/0003-detection-model.md) first. What was measured:
[detection](reports/2026-12-23-models.md), [descriptions](reports/2026-12-23-second-opinion.md).

## Number plates and faces

Both are off until you switch them on in *Settings → Detection*, and each camera can be left out. Everything runs on this
computer, and only people you add on the page *People* get a name.

- The recording in full size is looked at, soon after an event begins and again after it ended. The name comes some
  seconds late.
- A plate needs to be readable for you, too, when you stop the recording. A face should be 30 pixels high or more, mostly
  from the front. A camera under the roof sees the top of a head.
- If somebody is not recognised, open an event with their face and give it the name. One picture is
  rarely enough: with ten clear ones, from the cameras where they should be recognised, it gets better.
- A face that is still too blurred, or on a television, can be deleted with the cross on it. It does not ask again, and the
  event stays. If a television keeps being seen, draw an area where nothing is looked for over it in *Zones*.
- Blurred faces are not offered under "Faces without a name". They are in the events, with the filter "Unknown faces".
- What was measured ([first](reports/2026-12-23-plates-and-faces.md), [then](reports/2026-12-24-names-for-faces.md)): on cameras most faces stay without a name, and a
  stranger can get the name of somebody else. Do not rely on it for security.

### Cats and dogs

Switch on *Cats and dogs* in *Settings → Detection*. From then on, each cat and dog that comes close enough appears on the page *Pets* (or *People and
pets*). Press one and say which it is. The name then stands in events, filters and messages, as with people.

- Name at least two animals if you have two. With one name only, the program is more careful and leaves more without a name.
- Three to five pictures of each are good, from different sides and cameras. At first many ask for a name, then fewer.
- *Edit* shows where a name was given lately. Press a picture if it is another one, and it learns from that. The same helps with people.
- A strange cat stays without a name. Delete it with the cross if you do not want to see it.
- It should be at least 120 pixels high and wide in the recording to be offered. Behind another animal it is left out.
- If the detection takes your cat for a dog, it still gets its name.
- Similar cats will be mixed up sometimes. [What was measured](reports/2026-12-26-cats-and-dogs.md), and what not.

## Messages to your phone

*Settings → Notifications* sends a message with a picture through [ntfy](https://ntfy.sh). Install its app, press *Add*,
and the page makes up a topic to subscribe to. Whoever knows the topic can read the messages, so keep it to yourself; ntfy
can also run on a server of your own. Switch off *With a picture* in a rule, and only text leaves your home: a press on the message opens the event on your own page. If a message cannot be sent, for example while the router starts again, it is tried
again for an hour.

Each rule has its own objects, cameras, zones and hours, and can tell you when a camera, the recording or the detection has
not worked for two minutes. So a silent phone means that nothing happened, and not that nobody was looking. The same
message comes when the system reports errors of a disk that this program uses, while everything still works. The page
*System* shows them for a week. No error is no proof that a disk is well: only its own test (SMART) tells more.

**How fast cars drive.** Draw a zone with exactly four corners that are a rectangle on the road, such as both edges of the road at two lamp posts. Then
measure two sides of it and enter them: *A* and *B* stand on the picture. From then on, events of cars, trucks, buses, motorcycles and bicycles in this zone have a speed, people never. Events can be
filtered by it, and a rule can tell you only about those who were faster than you say. The highest speed over one and a half seconds counts.

**If the zone has another shape**, press *Add a scale*. It is a rectangle on the same ground that you have measured, such as a parking space or
four marks of chalk: drag its black marks to the corners and enter how long *A* and *B* are. The zone then says where cars count, and the scale how fast they are. Make it as
long as you can and put it in the middle of the zone, because a small one tells little about what is far from it. The page says so if that matters.

If you cannot measure whole sides, press *Measure only a piece of each side*. Measure one piece along *A* and one along *B*, a metre is enough close to the camera, and drag the black marks to
their ends. The whole sides are worked out from the shape of the zone, and that is only right if its corners really are a rectangle. One piece alone is not enough: how long the other
side is cannot be seen well.

It is an estimate and no evidence against anybody. How good it is depends on your measuring:

- The longer the zone, the better. Somebody has to be seen in it at least three times: at 50 km/h and five pictures a second that takes 10 m, and 20 m is better.
- The road should be even and straight there, and nothing should hide the wheels.
- Measure on the ground, not on a map, and to the points that you have drawn. If a side is 10 % too long, so is every speed along it.
- Some cameras count their own time wrongly, for example because they send fewer pictures than they say. Then every speed is wrong by the same share.
- Drive through it yourself once and compare. If it is always too much by the same share, change the sides by that share.

**Who comes in, but not who goes out.** Draw two zones on the same camera, one on each side of the gate, such as *Street* and *Yard*.
They must not overlap, and a gap between them helps, because at an edge somebody can be on both sides within a second. Then choose the zone *Yard*,
and *Street* under *Coming from*. The page of events can be limited in the same way. The feet have to be seen on both sides. Who comes
in and goes out again is both, also within one event, if each side lasts a second. Events from before this version have only the first of the two.

**If somebody covers or turns a camera**, it is recorded as before, but not what you want to see. The detection learns for a day what
each camera usually shows, by day and by night. After that the same rules tell you, with a picture, when it has shown
something else for about seven minutes. If you have turned it yourself, press *It is right like this* on its page; otherwise the new
view counts as usual after a day. Either way the next day is only learnt again, and nothing is told during it. A picture out of focus is not noticed. Thick fog or the first snow may be taken for it.
It can be switched off for each camera in *Camera setup*, and is always off for cameras that can turn.

**If the server itself is gone.** Without power or internet nothing at home can send a message. Switch on *If this server is
gone* at the same place and enter an address of a service that waits for a sign of life, such as
[healthchecks.io](https://healthchecks.io), or [Uptime Kuma](https://github.com/louislam/uptime-kuma) (type *Push*) on a
computer somewhere else. It is asked for every minute as long as the recorder runs without a problem and records at least one
camera. Let the service expect it every minute and wait for five more before it tells you: an update or a new start takes less.
The service learns that this address was asked for and from where, nothing else.

**At home and away.** A rule can be for *When away* only, so that the garden tells you about people while nobody is there and
stays silent while children play in it. The menu shows *At home* or *Away* at the bottom, on a phone under *More*;
press it to switch. What began before you pressed *Away* is left out, so you may still walk past the cameras. It is the same
for everybody who uses this installation.

**An alarm while nobody is there.** Under *Settings*, *Notifications*, press *Add alarm*: people, *When away* and *As an alarm* are chosen already.
Choose a group of cameras, such as those inside the house, and it holds for every camera that is in this group now or later.
Groups are made in *Camera setup*. Such a message begins with *Alarm:* and has the highest priority of ntfy, with which an
Android phone vibrates for longer; in the settings of the app you can allow this priority to ring in Do Not Disturb as well.
With *Wait for the second check* a cat taken for a person wakes nobody, but the message can come up to a minute later. It is a message, not an
alarm system: without internet or power it does not come.

It can also switch **by itself**, under *Home and away* on the same page of settings:

- *By phones*: open this page on each phone in the Wi-Fi at home, enter whose it is and press *Add this device*. Away begins
  when none of them has been in the network for ten minutes, and home within about half a minute after the first one is back.
  There is no app, nothing leaves your network, and it does not matter whether the phone knows where it is. The list tells
  who is at home, so you see what it is based on. If you cannot open the page on a phone, press *Add another phone by its IP
  address*: on an iPhone it is under *Settings, Wi-Fi*, behind the *i* next to your network, on Android under *Settings,
  Wi-Fi*, your network.
- *By a plan*: days and times at which nobody is at home.

An alarm or Home Assistant can switch it, too, [with a key](#home-and-away-from-other-programs).

If you switch by hand, that holds until somebody comes or the last one leaves, or until the next time in the plan. Whoever
presses *Away* and is back within ten minutes was never missed, so press *At home* again. If the server or the router loses
the network, nobody counts as gone.

For phones, the server and the Wi-Fi have to be in the same network, with a router. The phone needs a fixed Wi-Fi address
for this network, which is what iPhones and Android do unless you choose *rotating*. Most routers also give it the same IP
address each time. If yours does not, the phone counts as gone until this page is opened on it: reserve its address in the
router. A phone that is left at home keeps everything at home, and so does one whose owner is asleep.

After you come home, the first page begins with **what happened while nobody was there**. If events are described, the model
also chooses up to four things worth knowing, such as *20:45 Front gate: person carries a cardboard box*. Press one to see it.
It can overlook something, so all events stay below.

The same works for **any time**: choose a day, some evenings or one camera under *Events* and press *What was worth knowing?*
The time may be up to eight days long. A day of a busy home takes about ten seconds.
If there is more than the model can read, it says so.

**Once a day everything in one message.** Switch on *Summary of the day* in a rule and choose the time. The message tells
how often people, cars and the rest were seen since the day before, at which cameras most, whether every camera is being
recorded and for how long one was not. If events are described, up to four of them are in it that were worth knowing. What does
not work right now is the title. Press the message to see the events of that day.

- A rule can send only this: switch off its *Events*. Then nothing rings during the day.
- *Send summary* in the list sends the one of the last 24 hours now, to see how it looks. The first one by itself comes at the
  next time after you have set it up.
- If the server was off at that time, the summary comes up to three hours later, and after that not at all. The same if messages are
  paused. Otherwise, a day without a summary means that something is wrong.
- Of a camera whose recordings you delete after less than two days, gaps are not told.

**How many messages would that be?** While you set up a rule, the page tries it on the last seven days: how many it would have
sent, from which camera most, and the pictures of the latest. Change the zone or the hours and see the number change, before
your phone rings all night.

At the same place messages can be **paused** for an hour, until morning or for a day. Failures are still told, and what was
seen in the meantime is in *Events* but not sent later.

A rule can also send JSON to any address instead:

```json
{ "title": "…", "text": "…", "link": "…", "alarm": false, "picture": "JPEG in Base64 or null", "event": { }, "bookmark": null, "trouble": null, "day": null }
```

## Who may see what

*Settings → Accounts* has everybody who can log in. Somebody *may change everything* or *may only watch*. Who only watches can
be limited to some cameras: press *All cameras* beside the name and choose. The neighbour then sees the garden and not the
bedroom, neither live nor in recordings, events, searches or exports. Such a person also does not see whether you are at home,
and nothing about the computer. Cameras you add later stay hidden until you choose them.

Whoever logs in stays logged in on that device for 30 days, also after an update. *Log out* ends it there, and a new password
ends it everywhere else.

**A code from the phone.** *Add a code* beside a person makes a stolen password useless: from then on the login also asks for six digits that an app
on their phone shows. Scan the picture with Google Authenticator, 2FAS, the passwords of an iPhone or another app for such codes, and enter
what it shows. If the phone is lost, somebody else who may change everything switches the code off. If there is nobody else, take the line
`code_key` out of `settings.toml` in the directory for data on the server. If *Who did what* says that somebody else had the right password, change the password
as well. The clock of the server has to be right. A program that asks for `/metrics`
with name and password needs a [key](#bookmarks-also-from-other-programs) instead.

In `nvr.toml` it is `cameras = ["garden"]` below `role = "viewer"`. Messages and MQTT know nothing of this: whoever gets them
sees what the rule sends.

**Who did what.** *Settings → Who did what* lists for 90 days who logged in, from which device, who watched or downloaded which camera and who
changed or deleted something. It also shows wrong passwords. Only people who may change everything see it, and nobody can delete it on the page.
It says which setting was changed, but not to what. `log_days` under `[api]` in `nvr.toml` keeps it for longer or, with 0, notes nothing.

### Log in with a passkey

A passkey logs you in with your finger, your face or the PIN of your device. It cannot be guessed, and a false page cannot ask for it. It needs
no code from the phone, because it is two things already: the device and its owner. The password still works.

Add one under *Settings → Your login*, on each device that has no passkey of yours yet. Devices of the same Apple or Google account share theirs. From then on the
login has a second button. If a device is lost, remove its passkey there, or let somebody who may change everything do it under *Accounts*:
wherever it was used, you are logged out. A new password leaves passkeys as they are. If somebody else knew the old one, look whether all passkeys
are yours.

**The address decides whether it works.** Browsers allow passkeys only over HTTPS and with a name, so not at `http://192.168.0.10:8080`. The page
says so instead of offering a button that fails. Two ways to such an address:

- **[Tailscale](https://tailscale.com/kb/1242/tailscale-serve)**, a private network between your own devices. Nothing is opened to the internet.
  Install it on the server and on your devices, switch on *MagicDNS* and *HTTPS Certificates* on the page *DNS* of its settings, and enter on
  the server:

  ```bash
  sudo tailscale serve --bg --https=443 http://127.0.0.1:8080
  ```

  The page is then at `https://SERVER.YOUR-NETWORK.ts.net`. The name of the server gets into a public list of certificates, so do not call it
  anything private.
- **A reverse proxy** with a certificate for a name of your own. It has to pass on the name (`Host`) as it came.

A passkey belongs to the name under which it was made. With another name, make a new one. If nobody uses the address without HTTPS any
more, set `https = true` in `[api]`: browsers then never send your login without encryption. As long as somebody does, leave it out, or they cannot log in.

## Bookmarks, also from other programs

*Bookmark* below a camera, or the key B, marks the moment on the screen with a few words. It is a small flag on the time bar
and a line in *Bookmarks*. A recording with a bookmark stays as long as one with an event. To keep it for good, export it.

A doorbell, an alarm or a script can do the same. Make a key in *Settings → Accounts → Keys for other programs*. It is shown
once, with a command to try it:

```bash
curl http://SERVER:8080/api/bookmarks \
  -H "Authorization: Bearer nvr_…" \
  -H "Content-Type: application/json" \
  -d '{"camera": "gate", "text": "Doorbell"}'
```

| | |
|---|---|
| `camera` | its name, as in the address of its page: `#camera/gate` |
| `text` | up to 200 characters, may be missing |
| `start_ms` | when it was, in milliseconds since 1970; now if it is missing |
| `seconds` | how long it lasted, up to a day |

The same text again within 30 seconds makes the bookmark longer instead of adding another one.

**Tell your phone.** Switch on *Programs and cameras* in a rule under *Settings → Notifications*, and a doorbell sends *Doorbell at
Front gate*. If somebody was seen there within ten seconds, the message has their picture and, if it is known, the name.
Otherwise the picture shows what the camera saw at that moment. The cameras, the hours, the pause and *when away* of the rule count here, too. What a program reports more than ten minutes late is
only marked, and what people mark on the page is not sent. Below the switch you can choose *which* bookmarks, by what they are
called: the bell for the phone, and motion only as a mark in the recording. What was marked once can be chosen there.

A key only adds bookmarks, unless you allow it to [switch between home and away](#home-and-away-from-other-programs). If you choose *Read as well*, it also reads what a person sees who may only watch, for example
`GET /api/bookmarks?camera=gate`, `GET /api/events` or `/metrics`; [all of it is described here](api.md). It never changes settings or deletes anything. Send it over
your own network or over HTTPS only.

In **Home Assistant**, put `nvr_key: "Bearer nvr_…"` into `secrets.yaml` and this into `configuration.yaml`:

```yaml
rest_command:
  nvr_bookmark:
    url: http://SERVER:8080/api/bookmarks
    method: post
    headers:
      authorization: !secret nvr_key
    content_type: application/json
    payload: '{"camera": {{ camera | to_json }}, "text": {{ text | to_json }}}'
```

An automation then calls `rest_command.nvr_bookmark` with `camera: gate` and `text: Doorbell`.

<a id="home-and-away-from-other-programs"></a>**Home and away from other programs.** An alarm that is armed, a smart lock or Home Assistant can switch it, so that nobody has to press it here as well.
Make a key in *Settings → Accounts* and switch on *Switch between home and away*. Then this is *Away*, and with `false` it is *At home*:

```bash
curl -X PUT http://SERVER:8080/api/mode \
  -H "Authorization: Bearer nvr_…" \
  -H "Content-Type: application/json" \
  -d '{"away": true}'
```

It counts like the button on the page. If phones or a plan switch it as well, the last one wins; choose *By hand* there if only the other program shall decide.
`GET /api/mode` tells how it is now. Such a key cannot pause messages. In Home Assistant it is one more command below `rest_command`:

```yaml
  nvr_mode:
    url: http://SERVER:8080/api/mode
    method: put
    headers:
      authorization: !secret nvr_key
    content_type: application/json
    payload: '{"away": {{ away | to_json }}}'
```

An automation calls `rest_command.nvr_mode` with `away: true` when the alarm is armed, and with `away: false` when it is disarmed.

**A picture of a camera.** With a key that may read as well, `GET /api/cameras/gate/picture.jpg` answers with what the camera
sees now. It is taken from the small stream that is watched for objects, so it costs next to nothing. `?at=` and a time in
milliseconds since 1970 gives what was recorded then, sharp, from the large stream; the last five seconds are shown as now.
`&size=` is the longer side in pixels, up to 1920. The detection has to run for it.

**Live video.** With such a key, `http://SERVER:8080/api/cameras/gate/live.mp4` is an MP4 file that never ends, with the video as
the camera sends it. It is the small stream; `live.mp4?full=true` gives the large one. As login, any username and the key as the
password. `ffplay` and other programs that take an address can show it. The program does not have to know the password of the
camera, and when the key is removed, the video ends.

**To see a camera in Home Assistant**, add the integration *Generic Camera* for each. The addresses can be copied in *Settings →
Accounts*:

| | |
|---|---|
| Still Image URL | `http://SERVER:8080/api/cameras/gate/picture.jpg` |
| Stream Source URL | `http://SERVER:8080/api/cameras/gate/live.mp4` |
| Username, Password | anything, and the key |

If Home Assistant says that the stream does not answer in time, the camera sends a keyframe too rarely. A keyframe every two
seconds is good; this is set in the camera. The live video there is some seconds late, because Home Assistant cuts it into pieces.

## What cameras notice themselves

Some cameras have a doorbell, an input for a wired contact, or a detection of their own. If they speak ONVIF, they can tell
Ninelives. Everything they tell becomes a bookmark, so the recording stays as long as one with an event, and it can be sent to
your phone. No key, no other program and no graphics card is needed.

1. **Camera setup → the camera → What the camera notices itself → Ask what it can tell.** Some cameras want ONVIF switched on
   in their own settings first. If the camera refuses the login, it probably keeps users of their own for ONVIF: make one in the
   settings of the camera and enter it under *Another login for ONVIF*. Do not try many passwords in a row, because some cameras
   then lock out the whole server for a while, the recording included.
2. Choose what you want, such as *Doorbell*, and save. Below you see whether the camera is connected and what it told last.
   Nothing is asked for unless you choose it.
3. For messages switch on *Programs and cameras* in a rule under *Settings → Notifications*. Such a rule tells about all
   bookmarks of the cameras it is for, except those that people make on the page. Whoever wants the bell but not every motion
   chooses *Doorbell* below it.

If the same thing happens again within 30 seconds, the bookmark becomes longer. The time is that of the server, not of the
camera. If the connection breaks, it is tried again after some seconds; what lasted until then is told late, what was over is lost.

Not every camera calls things by the usual names. If something does not arrive that the camera should know, please
[tell us](https://github.com/xstor1/nineLivesNVR/issues) the make and what its settings call it.

## Home Assistant and MQTT

Enter your broker in *Settings → Notifications → MQTT*. Home Assistant with the MQTT integration then finds every camera:
whether it records, whether it may be covered, whether somebody is there, and the last event as a picture and in words. It also learns whether somebody
is at home. If you have chosen [what a camera notices itself](#what-cameras-notice-themselves), it has a *Doorbell* and
*Noticed by the camera* there, which can start an automation. As with bookmarks, a second ring within 30 seconds is not told again.
A camera that you remove goes away there as well.

**Turn on a light while somebody is in a zone.** Every zone of a camera has sensors as well, such as *Person in Driveway*. Those for
persons are there at once. The others, such as *Car in Driveway*, are switched off in Home Assistant until you enable them on the page of the camera there.
A sensor is on while the feet, or the wheels, are inside, and for a second longer, so that it does not flicker at the edge. Whoever disappears inside, for example
through a door, counts for three seconds more, or for up to about a minute if they stood still before.
If a zone asks that somebody stays for some seconds, that counts here, too; more than half a minute is of no use for a light, because
whoever does not move for a minute is no longer noticed, and neither is a parked car. So let a light burn some minutes longer than the sensor is on.
After you have changed a camera, all sensors are off for some seconds.

**Messages through the app of Home Assistant.** They reach your phone away from home as well, if Home Assistant does, and need no ntfy. The automation is ready:

1. In Home Assistant open *Settings → Automations & scenes → Blueprints → Import blueprint* and enter
   `https://github.com/xstor1/nineLivesNVR/blob/main/home-assistant/message.yaml`.
2. Press *Create automation* there and choose your phones. Everything else can stay as it is.

You get a message with the picture as soon as somebody is seen. If events are described or faces recognised, the same message is completed
without a second sound. It can be limited to cameras, zones, kinds of objects and whatever Home Assistant knows, for example that *Home or away* is
*away*, and it can also turn on a light. With *Address of Ninelives* a tap plays the video. Home Assistant keeps
only the last picture of each camera: if you look late, it can already be that of the next visitor, and a message that is completed after somebody else came
has none. Whoever was there already when Ninelives started again is not told.

For other programs, below the topic you have chosen:

| topic | |
|---|---|
| `status` | `online` or `offline`, also after a crash |
| `mode` | `home` or `away` |
| `events` | JSON, see below |
| `bookmarks` | JSON for each moment that a camera or another program has marked: `{ "camera_title": "…", "bookmark": { "camera": "gate", "text": "Doorbell", … } }` |
| `CAMERA/recording` | `ON` or `OFF` |
| `CAMERA/unusual` | `ON` if it may be covered or turned, otherwise `OFF` |
| `CAMERA/person`, `CAMERA/car`, … | how many are there now |
| `CAMERA/zones/ZONE` | the same for a zone: `{ "person": 1, "car": 0 }`. In its name `/`, `+`, `#` and `%` become `%2F`, `%2B`, `%23` and `%25` |
| `CAMERA/picture` | JPEG of the last event |
| `CAMERA/doorbell` | `{ "event_type": "ring", "start_ms": … }` whenever the bell of the camera rings |
| `CAMERA/noticed` | the same with `person`, `motion`, `input`, … whenever the camera itself notices something else |
| `CAMERA/last` | JSON: `text` (the description, or the kind of object until there is one), `event_id`, `picture` (whether `CAMERA/picture` is of this event), `object`, `start_ms`, `zones`, `person`, `plate`, `kmh` |

An event is `{ "type": "…", "camera_title": "…", "event": { "id": 7, "camera": "gate", "object": "person", … } }`. The types
are `new`, `end`, `resumed` (somebody came back within ten minutes and the same event goes on), `entered` (it came into a
zone), `changed` (it was taken for something else before), `described` and `recognised`. Beside it, `earlier` lists the kinds and zones that were told of this event already, so a
program that waits for a person in a zone can see whether this is the first message that fits. Nothing can be switched over MQTT. It is tried with Home Assistant
2026.12.3 whenever this part of the program changes, with invented events and without real cameras.

**Encrypted:** without it, everybody in the network could read along, the password as well. Your broker has to offer it, usually at port 8883; for
Mosquitto that is a `listener 8883` with `certfile` and `keyfile`. If the certificate was made at home, paste the text of `certfile` below the switch.
Then only this broker is trusted. If it is made anew, paste the new one and enter the password of the broker once more.

## Measurements

The page *System* shows processor, memory, disks, graphics card and every camera over the last day.
It also shows in which half hours each camera lost packets. If some cameras lose them at the same times, it names them:
what only they share, such as a switch or a wireless link, is then the first thing to look at.
`http://localhost:8080/metrics` has the same for Prometheus; if there is a login, use a [key](#bookmarks-also-from-other-programs) that may read, or a name and password as `basic_auth`. The latter does not work for people who need a code from the phone.

**Prometheus and Grafana**, if you run them already: the folder [`monitoring`](../monitoring) has what belongs into `prometheus.yml`, alerts such as a camera that is
not recorded, and an overview. In Grafana open *Dashboards → New → Import*, choose `grafana.json`. Your Prometheus and the installation are chosen at the top of the overview. The alerts are sent by
the Alertmanager of Prometheus, not by Ninelives; its own [messages](#messages-to-your-phone) need none of this.

**Homepage**, the start page for a server at home, shows how many cameras are being recorded and whether the detection runs. Put
[`monitoring/homepage.yaml`](../monitoring/homepage.yaml) into its `services.yaml`; what to change stands at the top.

## When something does not work

| | |
|---|---|
| The page says a camera is not recorded | *Camera setup*, the camera, *Try it*. The message says whether the address, the login or the video is wrong |
| Parts of the time bar are hatched, the picture stands still | Something the camera sent did not arrive. *System* counts lost packets for each camera. Look at its cable, wireless link or switch, or try a lower bitrate in the camera |
| Recordings have gaps | *System* counts lost packets for each camera. If there are many, the network is at fault, or the camera sends more than it can. Try a lower bit rate, another cable or another port. `left out a broken packet` in the log means that the camera itself sent nonsense |
| Nothing is detected | Does the camera have a small stream? Is detection on? *System* tells whether the analysis runs |
| No picture in the live view | Some browsers cannot show H.265. Let the small stream be H.264 |
| The system disk gets fuller with every update | `docker system df` shows what Docker holds. `docker builder prune` removes what it kept from building, for **all** programs that were built on this computer. Recordings and settings are not touched, the next update takes longer |
| `docker stats` shows more and more memory for `record` | That is what Linux remembers of files that were written, and it gives it back when something else needs it. In one home with 16 cameras it was 557 MB, of which the recorder itself held 41 MB. *System* shows what the programs really use |
| Anything else | `docker compose logs --tail 50 record` (or `api`, `analyze`). Passwords do not appear there |
| It is still the camera | [Tell us which one](https://github.com/xstor1/nineLivesNVR/issues/new?template=camera.yml), so that it can be corrected for others as well |
