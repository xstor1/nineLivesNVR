# ADR 0019: Keys and bookmarks for other programs

Status: proposed, 2026-12-25

## Context

A doorbell, an alarm or Home Assistant often knows that something happened before a picture shows it, or when no picture does.
Until now nothing outside could say so. Only people could log in, with a password and a cookie, and MQTT takes no orders
([0014](0014-notifications.md)). Frigate takes events from outside from anybody who may change everything, with a login that
ends after a day unless that is changed.

## Decision

**A bookmark is a moment with a text**, on one camera, up to a day long. A person makes it on the page, a program with
`POST /api/bookmarks`. It is no event: nobody has seen an object, so it is not searched, described or counted.

**It is kept like an event.** The recorder reads `bookmarks.db` beside `events.db` when it decides what to delete. It needs
neither: without the file there are no bookmarks, and if it cannot be read, everything is kept that could be marked. A bookmark
does not keep a recording for ever. That would let a program fill the disk. For ever is what exports are for.

**A program has a key of its own**, 256 random bits, sent as `Authorization: Bearer nvr_…` or, for programs that
know only names and passwords, as the password beside any name. It is shown once. The file
`keys.json` has only its digest. By itself a key can do one thing, add bookmarks, for all cameras or for some. If it is allowed,
it also reads what a person sees who only watches. No key changes settings, deletes anything or sees other keys. What is new
in the program is forbidden to keys until somebody lists it.

A key is not taken from the address, because addresses end in the logs of proxies. So a device that can only open an address
and cannot send a header needs something between, such as Home Assistant.

**The same again is one bookmark.** The same text from the same program on the same camera within 30 seconds makes the
bookmark longer. A bell is pressed three times, and a sensor reports for as long as it is on.

**A rule for messages can tell about bookmarks of programs**, if somebody switches that on. The picture is the one of an event
at the same time and place, because whoever rings has usually been seen on the way. Without one it shows the whole place.

**Live video is an endless MP4 file over HTTP**, `GET /api/cameras/NAME/live.mp4`, and not RTSP as in Frigate. go2rtc could
offer RTSP, but knows only one password for everything. This way the keys and their cameras count here as well, the port is the
same, HTTPS works, and removing a key ends the video within seconds. go2rtc asks the camera once,
however many watch. A program that reads too slowly is cut off. Programs that take nothing but RTSP cannot use it.

**The analysis makes pictures when somebody asks**, `GET /api/cameras/NAME/picture.jpg`, on a socket of its own beside the one for
[questions](0010-search.md). What a camera sees now is the next picture of the small stream, which is decoded anyway. Of an
earlier moment the recording is decoded, by the same code that cuts out plates, one picture at a time. Nothing is made in
advance. go2rtc could do the first of these as well, but only with its part that runs ffmpeg, and all parts that run other
programs are switched off. The price is that there is no picture while the analysis does not run.

## Consequences

- `record` opens one more database. It is read at the same moments as the events, so the recording itself does not wait.
- Of one person or program, 20,000 bookmarks are kept. The oldest give way.
- Whoever has the key of a program that may read sees the cameras it is for. Removing the key ends that at once.
- MQTT still takes no orders.

## Home and away (added on 26 December 2026)

The owner wants other programs to switch between home and away. **A key may do it if somebody allows that**, with `PUT /api/mode`, and no key of before can. It
is a right of its own beside reading: whoever has such a key can keep a rule for *When away* silent, which matters more than a bookmark. Therefore it
cannot pause all messages either, and the log says which program switched. Over MQTT everybody who can write to the broker could do it, without a name.
