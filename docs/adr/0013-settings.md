# 0013: Settings on the web and how long recordings stay

Status: proposed, 2026-12-23

## Context

[ADR 0012](0012-cameras.md) made cameras changeable on the web. Everything else still needed `nvr.toml` and a restart.
Recordings had one limit of days, the same for an empty night and for a burglar.

## Decision

**A file of its own again.** The web writes `settings.toml` into the data directory, with the sections `[storage]`,
`[detect]`, `[search]` and `[describe]` and the people who can log in. While it exists, those settings in `nvr.toml` do
not count; deleting it returns to them. Directories, addresses and HTTPS stay in `nvr.toml` only: a mistake there would
lock out the person who made it.

**Everybody takes it over alone**, as with cameras. `record` changes its rules without touching a connection, `api` its
settings and logins, `analyze` starts again if something other than days changed. A new password ends the sessions of
that person in all other browsers.

**Whoever logged in stays logged in for 30 days**, also when the program starts again, or a tablet on the wall would show
the login after every update. `sessions.json` in the data directory has only digests, with which nobody can log in. It does
not count for anybody whose password was changed in the meantime.

**Recordings stay as long as there is space** unless somebody sets days (`keep_days = "auto"`). A disk that is mostly
empty helps nobody, and how many days fit is on the page Storage.

**Those with events or motion can stay longer**, `keep_events_days` and `keep_motion_days`, for all cameras or one:

| | too old | disk full |
|---|---|---|
| ordinary | deleted after `keep_days` | deleted first, but for the last day |
| with motion or an event, within its days | stays | deleted when nothing else is left |

- `before_event_s` and `after_event_s` around it stay, too. Whole files are kept, so it is up to ten seconds more.
- The last day of ordinary recordings goes after old events. What happened this morning may not have been noticed yet.
- The analysis writes down when it watched a camera. **What nobody watched counts as if it had an event.** If the
  analysis is broken for a week, that week is not deleted as empty.
- If the database of events cannot be read, nothing is deleted before its last limit.
- `keep_days = 0` keeps only what has motion or events, ten minutes after it was recorded. It is refused for a camera
  without detection, because nothing would remain.

| Instead | why not |
|---|---|
| Frigate's way, one setting for alerts and one for detections | they need rules of what is an alert first |
| a mark in the index for each file | it would have to be right at the time of writing, and events are known only later |
| copying events elsewhere | writes twice, and the time bar would have two sources |

**A missing disk is noticed.** If recordings have a disk of their own, it gets a mark (`.recordings-disk`), and the data
directory remembers it. When the directory is there but the mark is not, the disk is not mounted, and nothing is recorded
into the system disk.

## Consequences

- With `auto` the disk is always nearly full. That is the point, but another program on the same disk needs `max_gb`
  or enough `min_free_gb`.
- A person is an *admin*, or a *viewer* who can watch and change nothing. A viewer can be limited to some cameras, see
  [ADR 0009](0009-web-access.md).
