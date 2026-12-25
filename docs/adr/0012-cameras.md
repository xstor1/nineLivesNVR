# ADR 0012: Cameras that are changed on the web

Status: proposed, 2026-12-23

The owner wants to add and change cameras on the web, switch detection off for one of them, sort them into groups and take
them over from Frigate. So far everything was in `nvr.toml`, written by hand and mounted read-only.

**A file of its own.** Cameras changed on the web are in `<data>/cameras.toml`. While it exists, it replaces the
`[[camera]]` sections of `nvr.toml`. The first change copies all cameras there; deleting the file returns to `nvr.toml`.

| Considered | Why not |
|---|---|
| writing into `nvr.toml` | the web could then change its own login and addresses, and comments would get lost |
| a table in the database | recording would depend on one more thing; a file can be read, repaired and backed up by hand |
| both places merged | nobody could tell which value counts |

The file is written under another name, synced and renamed, so a power cut leaves the old one or the new one. What does
not pass the same checks as `nvr.toml` is not saved.

**Nobody else is interrupted.** Every process looks at the file every two seconds.

- `record` starts, stops or changes single cameras. A camera connects again only if its main stream changed; a new
  title or number of days does not interrupt it.
- `analyze` ends and is started again by Docker, 3 s after the last change that matters to it. That costs some seconds of
  detection on all cameras. Changing single cameras inside would be better, but its batches, decoders and trackers are
  built for a fixed set, and events in progress survive the restart.
- `api` uses the new list at once. If streams changed, it writes the configuration of go2rtc and asks it to restart.
  Live views stop for a moment.

A mistake in a file written by hand is logged and the old cameras stay. The last good settings are also kept in
`<data>/last-good.toml`, so a restart with a broken file records what it did before.

**Passwords only go in.** The page shows that there is one, never which. Parts of addresses that look like a login or a
secret are replaced by `[hidden]`. If an address is changed to another device, the password has to be entered again;
otherwise anybody with a login could have it sent to a computer of their own. The log says who changed something, not
what. The files are readable only by their owner.

**Frigate.** Its file is read in memory and not kept. The page first shows what was found, without passwords, and what
works differently here: motion masks are left out, because here a mask would hide people as well, and everything is
recorded, not only motion. Masks for one kind of object are taken over (`ignore`). Values that Frigate takes from its environment are asked for.

## Consequences

- Everybody with the role *admin* can change cameras and make the server connect to any address. A *viewer* cannot.
- Recordings of a removed camera stay until they are old. Its own days to keep are remembered in `cameras.toml` under
  `[[removed]]`, or a camera that was to be kept for a year would lose its recordings when it is taken down. It cannot be renamed, because its directory has its name;
  only its title can change.
- Settings other than cameras followed in [ADR 0013](0013-settings.md).
