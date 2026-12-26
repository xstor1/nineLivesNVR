# ADR 0025: Links to exports

Status: proposed, 2026-12-25

## Context

A neighbour, an insurance company or the police need one video. Until now somebody had to download it and send it, which mail and messengers
refuse for large files, or make a login for them, which shows far more than one video.

## Decision

**A link shows one export and nothing else.** *Share* beside an export makes it, for 1, 7 or 30 days. Whoever has it can watch and
download the video, and sees its name, camera and time.

**Only exports, never a camera or a recording.** An export has a beginning and an end that a person chose. A link to live video would go on
showing what happens later.

**It is asked for with every request.** So a link that was ended, or whose time is over, stops at once, also for somebody who has the page open.
What was downloaded before stays with them. Deleting the export ends the link too.

**The link is shown once.** The server keeps only a digest of it, as with keys. Whoever can read the files of the server cannot use it. Who lost a link makes a
new one, which ends the one before. So each export has at most one, and *Shared* on its button says that it has one.

**Only people who may change things make links**, and there has to be a login. Without logins the page opens only on the computer it runs on.

**The secret stands behind the `#`** of the address, so that it is not sent when the page is opened and does not get into what other
pages learn about where somebody came from.

## Consequences

- Nothing makes the server reachable from outside. In most homes a link works only at home or over the VPN. The page says so when it
  makes a link for such an address.
- Nobody has to log in to use a link, so all links together read at most 20 MB/s, and 8 videos at once with each. They cannot hold up the downloads of
  the people who live there.
- Whoever has the link can pass it on. There is no password beside it.
- The page asks for the video with the secret in the path, so it is in the log of a reverse proxy if there is one.
- *Who did what* has who made or ended a link, and downloads with a link, but not who used it.
- Links are not in the [copy beside the recordings](0023-settings-beside-recordings.md): one that was ended would work again after it is used.
