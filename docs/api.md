# The interface for other programs

Everything the page shows can be asked for by other programs, too: a dashboard, a script, a home automation. The addresses below
are the ones the page uses itself.

What stands here is meant to stay as it is. A test compares the answers below with the program. Answers may contain more than
is shown here; ignore what you do not know. What only the page needs is listed at the end and may change with any version.

## Before you begin

**The key.** Make one in *Settings → Accounts → Keys for other programs* and choose *Read as well*. It can be limited to some
cameras; the others then do not exist for it. Send it with every request:

```bash
curl -H "Authorization: Bearer nvr_…" http://SERVER:8080/api/cameras
```

Programs that know only a username and password send any username and the key as the password. A key never changes settings
and never deletes anything. Send it over your own network or over HTTPS only.

**Times** are in milliseconds since 1970, in UTC, and end in `_ms`. `from` and `to` are such times as well.

**Mistakes** are answered with a status such as 400 or 404 and a sentence: `{"error": "not found"}`. 401 is a missing or wrong key,
403 something this key may not do, 429 too much at once, 503 something that does not work right now. Try again later after the
last two.

**To be told instead of asking**, let the program send messages: with a rule in *Settings → Notifications*, as JSON to an
address of your choice, or with [MQTT](guide.md#home-assistant-and-mqtt).

## Cameras

### `GET /api/cameras`

All cameras and how they are. `version` is the commit the program was made from, or `null` if nobody has told it.

```json
{
  "now_ms": 1767225600000,
  "version": "d66f450",
  "recorded": 1,
  "recorder": { "running": true, "error": null },
  "analyzer": { "running": true, "error": null },
  "cameras": [
    {
      "name": "gate",
      "title": "Front gate",
      "groups": ["Outside"],
      "state": "recording",
      "since_ms": 1767139200000,
      "error": null,
      "damaged": false,
      "last_frame_ms": 1767225599960,
      "codec": "h264",
      "width": 3840,
      "height": 2160,
      "oldest_ms": 1764547200000,
      "newest_ms": 1767225595000,
      "detect": { "state": "running", "error": null, "zones": ["Driveway"], "objects": ["person", "car"], "present": ["person"], "unusual_ms": null },
      "own_events": { "on": true, "error": null, "last": ["doorbell", 1767221000000] }
    }
  ]
}
```

| | |
|---|---|
| `name` | what the camera is called in addresses; `title` is for people |
| `state` | `recording`, `connecting` or `waiting` until it tries again; `error` tells why |
| `damaged` | parts of the video do not arrive |
| `oldest_ms`, `newest_ms` | from when to when there are recordings, with gaps perhaps |
| `detect` | `null` if nothing is looked for there; `present` is what it sees right now, `unusual_ms` since when it may be covered or turned |
| `own_events` | `null` if nobody wants to know what the camera notices itself; `on` is whether it is connected, `last` what it told last and when, or `null` |
| `recorded` | how many of these cameras are being recorded now |
| `analyzer` | `null` if detection is switched off |

### `GET /api/cameras/NAME/picture.jpg`

What the camera sees now, as a JPEG. Needs the detection.

| | |
|---|---|
| `at` | a time; then it is what was recorded at that moment |
| `size` | pixels of the longer side, 64 to 1920; otherwise 1280 |

### `GET /api/cameras/NAME/live.mp4`

Live video as an MP4 file that never ends. It is the small stream, with `?full=true` the large one. 503 if the camera sends
nothing, or if 32 programs watch already: the rest is for people. See also the [guide](guide.md#bookmarks-also-from-other-programs).

## Recordings

### `GET /api/cameras/NAME/recordings?from=…&to=…`

From when to when there are recordings, for up to 32 days at once.

```json
{ "ranges": [[1767225600000, 1767229200000]], "damaged": [[1767226000000, 1767226010000]] }
```

`damaged` are the times in which something the camera sent did not arrive.

### `GET /api/cameras/NAME/clip.mp4?from=…&to=…`

This part as one MP4 file, for up to an hour. The video is not encoded again, so it begins with the keyframe before `from`, up
to some seconds earlier.

### `GET /api/cameras/NAME/playlist.m3u8?from=…&to=…`

The same to watch without waiting for the whole file, as HLS, for up to 25 hours.

## Events

### `GET /api/events`

What was seen, the latest first.

```json
{
  "events": [
    {
      "id": 4711,
      "camera": "gate",
      "object": "person",
      "start_ms": 1767225600000,
      "last_ms": 1767225612000,
      "end_ms": null,
      "score": 0.87,
      "best_ms": 1767225604200,
      "area": { "x": 0.41, "y": 0.22, "w": 0.09, "h": 0.31 },
      "zones": ["Driveway"],
      "speed": null,
      "description": { "text": "A man in a yellow jacket carries a parcel.", "confirmed": true },
      "recognised": { "face": true, "name": "Eva", "plate": null, "plate_name": null }
    }
  ],
  "next": "1767225600000-4711"
}
```

| | |
|---|---|
| `end_ms` | `null` while it goes on. An event that has ended can go on again if the same object comes back |
| `zones` | in the order in which they were entered; one that was left and entered again is there again |
| `speed` | the highest one of a vehicle in a zone that measures it: `{ "kmh": 47.3, "zone": "Road" }`; otherwise `null`. An estimate |
| `best_ms`, `area` | when and where it was seen best; parts of the picture from 0 to 1, from the top left |
| `description` | from the language model, `null` without one or before it is written; `confirmed` is `false` if the model does not see the object |
| `recognised` | whose face, which cat or dog and which number plate, if that is switched on. `face` says that there is a picture of the face or the animal |

Everything in the address is optional, and an event has to fit all of it:

| | |
|---|---|
| `camera`, `object` | one or more, with commas between them |
| `zone` | the name of a zone |
| `came_from` | another zone where it was before; with `zone=Yard&came_from=Street` only who came in |
| `from`, `to` | events that go on in this time |
| `min_score` | from 0 to 1 |
| `min_ms` | how long it lasts at least |
| `min_kmh` | how fast it was at least, where that is measured |
| `words` | words that are in the description |
| `text` | what the picture should show, in English; the most similar come first, and there is no next page |
| `person` | numbers from `/api/people`, or `unknown` for faces, cats and dogs without a name; with `object` only for one of them |
| `plate` | a number plate or a part of it |
| `hide_doubtful=true` | without those that the language model does not confirm |
| `limit` | up to 500, otherwise 60 |
| `before` | `next` of the last answer, for the next page |
| `after` | an event as `START-ID`; the ones that began after it follow, the oldest first |

**To follow what happens**, remember the last event you know and ask every few seconds for
`/api/events?after=1767225600000-4711`. An event has no description yet when it begins; ask for it again later.

### `GET /api/events/ID`

One event, and the way the object took.

```json
{
  "event": { "id": 4711, "camera": "gate", "object": "person", "start_ms": 1767225600000, "end_ms": 1767225612000 },
  "points": [{ "time_ms": 1767225600000, "x": 0.41, "y": 0.22, "w": 0.09, "h": 0.31, "score": 0.62 }]
}
```

### `GET /api/events/ID/thumbnail.jpg`

The object as it was seen best. While the event goes on, a better picture can follow.

### `GET /api/events/ID/face.jpg`

The face, or the cat or dog, if there is one. `/api/events/ID/plate.jpg` is the number plate.

### `GET /api/activity?from=…&to=…&step=…`

How many events began when, for charts. `step` is in milliseconds, at least 1000, with up to 2500 steps in up to 100 days. The filters
of `/api/events` work here, too.

```json
{ "parts": [{ "camera": "gate", "part": 0, "count": 3 }] }
```

`part` counts the steps after `from`, beginning with 0. Parts without events are missing.

### `GET /api/cameras/NAME/motion?from=…&to=…&x=…&y=…&w=…&h=…`

When something moved in a part of the picture, from 0 to 1 like `area` above.

```json
{ "ranges": [[1767225600000, 1767225609000]], "since_ms": 1764547200000 }
```

Before `since_ms` nobody remembers it.

## Bookmarks

### `GET /api/bookmarks`

Moments that a person or a program has marked, the latest first. `camera`, `from` and `to` limit them.

```json
{
  "bookmarks": [
    { "id": 12, "camera": "gate", "start_ms": 1767225600000, "end_ms": 1767225600000, "text": "Doorbell", "source": "Front door" }
  ],
  "more": false
}
```

There are 500 at most in one answer. With `more`, ask again with `to` at the start of the last one.

### `POST /api/bookmarks`

Marks a moment. Every key may do this. Beside it, a key can only [switch between home and away](#get-apimode), if you allow it. The
[guide](guide.md#bookmarks-also-from-other-programs) tells what to send. The answer is the bookmark.

## Home and away

### `GET /api/mode`

Whether somebody is at home, as far as the messages are concerned.

```json
{ "away": true, "since_ms": 1767225600000, "by": "hand", "quiet_until_ms": null }
```

| | |
|---|---|
| `by` | what else switches it: `hand` (nothing), `phones` or `week` (the plan) |
| `quiet_until_ms` | until when somebody has paused all messages, or `null` |

For keys that may switch, and for those that read all cameras.

### `PUT /api/mode`

Switches. Only for a key with *Switch between home and away*. Send `{"away": true}` or `{"away": false}`; the answer is the same as above.
Sending the same again changes nothing. A key cannot pause messages.

```bash
curl -X PUT http://SERVER:8080/api/mode \
  -H "Authorization: Bearer nvr_…" \
  -H "Content-Type: application/json" \
  -d '{"away": true}'
```

It counts like the button on the page: if phones or a plan switch as well, the last one wins. *Settings → Log* tells which program it was.

## The rest

### `GET /api/people`

The people, cats, dogs and number plates that have a name. A key for some cameras gets no plates and no pictures.

```json
{ "people": [{ "id": 3, "name": "Eva", "pet": false }, { "id": 4, "name": "Tom", "pet": true }], "plates": [{ "text": "1AB2345", "name": "Eva's car" }] }
```

### `GET /api/exports`

What was saved for good. `/api/exports/ID/video.mp4` is the video.

```json
{
  "exports": [
    { "id": "1767225600000-gate", "camera": "gate", "name": "Parcel", "start_ms": 1767225600000, "end_ms": 1767225660000, "bytes": 1048576, "done": 1.0, "error": null }
  ]
}
```

`done` is below 1 while it is being made.

### `GET /metrics`

Numbers for Prometheus: cameras, lost packets, detection, disk, processor and graphics card. Only for keys that see all
cameras.

## Only for the page

These may change with any version: `/api/session`, `/api/storage`, `/api/system`, `/api/system/losses`, `/api/summary`,
`/api/events/marks`, `/api/cameras/NAME/areas`, `/api/cameras/NAME/turn`, `/api/cameras/NAME/glimpse.mp4`, `/api/cameras/NAME/segments/FILE`,
`/api/cameras/NAME/live`, `/api/faces/ID`, `/api/exports/ID/picture`, `/api/shared/TOKEN`, `/api/shared/TOKEN/video.mp4`, `/api/shared/TOKEN/picture`,
`/api/login/passkey`, `/api/passkeys` and everything below `/api/settings`. No key may read
`/api/settings` or `/api/cameras/NAME/turn`.
