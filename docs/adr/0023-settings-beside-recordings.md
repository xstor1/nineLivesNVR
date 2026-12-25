# 0023: A copy of the settings beside the recordings

Status: proposed, 2026-12-25

## Context

Most people have the system on a small disk and the recordings on a large one. When the small one breaks, the recordings are still
there, and the index is rebuilt from them. But cameras with their passwords, zones, names of people, accounts, bookmarks and events
are gone. Nobody makes copies of these by hand.

## Decision

**`nvr api` keeps a copy in `.backup` among the recordings**, and `install.sh` offers it to a new installation.

- Not `nvr record`: it must not have anything more to do or to wait for.
- Small files are compared once a minute and copied when they differ. Databases are copied once a day by SQLite's own way of
  copying while others write, at most 10 MB/s and with a `sync` after each megabyte, because the recorder writes to the same disk.
- Everything is written beside and then renamed, so a copy is there as a whole or is the one from before. A database that is
  damaged does not replace a good copy, and one that has suddenly lost more than half stays beside the new one as `NAME.before.db`.
- Nothing is written if the disk for recordings is missing ([ADR 0013](0013-settings.md)).
- **A copy of another installation is never overwritten**, only put aside. Each installation has a number for this
  (`data/backup-id`), which comes back with the copy. Only one at a time may write there (`.backup.lock`), or two
  installations with the same recordings would put aside each other's copy for ever.
- `install.sh` uses a copy only where there are no settings yet, and asks. Without anybody to ask, it uses the one in a directory that
  was named with `--recordings`, and never looks for one itself: it could belong to an installation that is only stopped. While
  another recorder writes there, it refuses.
- It deletes nothing for it: what is in `data` already stays if it belongs to the copy, because it is newer, and is put aside otherwise.
- `install.sh` writes the chosen models to `data/models.env`, so that they come back, too.
- Sessions are not in it, so everybody logs in again.

**It is on by default**, because whoever needs it will not have thought of it before.

## Consequences

- **Whoever has the disk with the recordings has the passwords of the cameras and hashes of those for the web.** Only the user of
  the program can read the files, but that does not help with a disk that was taken out. A password for the copy would have to be known
  when everything is broken, and most would not know it. Whoever does not want this sets `backup = false`, which counts in `nvr.toml` until the page says something else; files that are there have to be
  deleted by hand.
- The API tells when the last copy was made and why there is none, never what is in it. Copies in another place
  ([ADR 0020](0020-copies.md)) do not include it.
- Up to a day of events and names can be missing.
- If both are on one disk, the copy helps only against mistakes. The page says so.
