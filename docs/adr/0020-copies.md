# 0020: Copies in another place

Status: proposed, 2026-12-25

## Context

Whoever breaks in can take the recorder along, and with it the recording of the break-in. A disk can break as well.
[Frigate](https://docs.frigate.video/configuration/record) has nothing for this; people write scripts for it. UniFi Protect,
Synology and Shinobi have something.

## Decision

**The files are copied as they are**, under the same names, `CAMERA/YYYY-MM-DD/HH/START_MS.mp4`. They play anywhere, and put
back into the directory for recordings they are recordings again, because [the files are the truth](0005-segments.md).

**Only what matters is copied:** recordings with an event or a bookmark, with the seconds around it that are kept as well.
Sixteen cameras in 4K make 120 Mbit/s, which hardly any line to the internet can take.

**Files are copied as soon as they are finished**, and not when the event is over. A file is about ten seconds long, or up to
five minutes with a camera that rarely sends whole pictures. Otherwise
somebody who stays for five minutes has five minutes to pull the plug.

**After an outage the latest comes first.** Everything from the last 15 minutes is looked at every three seconds. Older times
are looked at every five minutes, hour by hour, back to where everything was copied. A file that is not finished or cannot be
copied holds this place for up to a day. What was deleted here in the meantime is lost.

**One file that the server refuses does not stop the others.** If the server takes a small file right after that, it is about the
recording, for example its size. It is tried again after 30 seconds, then after a minute and so on, and the page tells about it.

**A moment that is marked later is copied as well**, as long as copies are kept, even if it is older than the first copy.

**WebDAV**, because Nextcloud, many NAS and rented storage speak it, and it is HTTP: a server that is gone is an error after
some seconds.

| Instead | why not |
|---|---|
| a mounted share (NFS, SMB) | a share that hangs can block every process that touches it, and mounting needs an administrator |
| S3 | nothing at home speaks it; could be added |
| SFTP | a large library for one task |

**`nvr api` copies**, on a thread of its own. It only reads recordings and databases, so the recorder does not notice whether it
works. It reads no faster than `max_mbit`, because the disk is the one the recorder writes to.

**Copies are deleted after some days**, and earlier if the place is full: the oldest give way to newer ones. If that does not
help, somebody else has filled it, and nothing more is given up. Only files that `copies.db` knows are deleted, and
directories only when a list says that they are empty. If the clock went forward by more than an hour, nothing is deleted because
of its age for a day, as in the recorder.

**It is told when it does not work**: on the page at once, and to phones that hear about failures after ten minutes.

## Consequences

- Whoever takes the recorder has the password, too, and can delete the copies. A place that keeps deleted files for some days,
  as Nextcloud does, helps against that.
- The copies are not encrypted. Whoever runs the place can see them.
- Without detection only bookmarks lead to copies.
- The list of events is not copied. Recordings that are put back are there without it.
- If `copies.db` is lost or the address changes, copies made before stay until somebody deletes them.
