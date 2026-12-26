# 0022: What cameras notice themselves

Status: proposed, 2026-12-25

## Context

A camera with a doorbell knows when somebody rings, and one with a wired contact knows when a door opens. No picture tells that.
Many cameras also find people and vehicles themselves, which helps where there is no graphics card. Until now another program had to
listen and mark the moment with a key ([ADR 0019](0019-other-programs.md)).

## Decision

**`nvr api` asks the cameras by ONVIF.** Not `nvr record`: a camera that answers nonsense must not come near the recording. Not
`nvr analyze`: a bell has to work without a card.

- **Pull points.** The server asks and the camera answers when there is something, or after 10 seconds. The other way,
  where the camera calls the server, needs an open port and an address that the camera can reach.
- One thread for each camera, and only for those of which it is wanted. If the camera does not answer, it is asked again after 5
  seconds, later once a minute.
- **After a refused login the camera is left alone for an hour, later for eight.** Many cameras lock out a computer after some
  wrong logins, and that would stop the recording. A change of the settings is tried at once. For the same reason the time is asked
  without a login, so one attempt is one wrong login, or two if the camera wants that of HTTP. A login that has worked until now is tried once more
  after 5 seconds, because the clock of the camera may have been set. Turning a camera keeps to the same hour.
- **The password itself is never sent.** A camera that allows nothing else than Basic authentication over HTTP is told about as a problem.
- **ONVIF can have a login of its own** (`onvif_username`, `onvif_password`), which counts for turning, too. As with the other
  password, it has to be entered again if the address leads to another device.
- As for everything by ONVIF, only the path of an address that the camera names is used, never another host.

**Everything becomes a bookmark** with the source *the camera*. Keeping, copies, the list, the time bar and messages then work as they
do already, and nothing is mixed with what the model has found.

**Ten kinds, chosen for each camera, none by default.** Every maker has words of its own for the same thing, so parts of the words
decide: `Visitor` and `Doorbell` are a doorbell. What is not known is left out. A free list of topics would leave
this work to the owner.

**Only what begins while somebody listens is news.** After connecting, cameras repeat how everything is. That is remembered and
compared, also with the time before the connection broke. Some cameras never say that something ended; what they repeat within
two minutes is the same thing, later it is a new one.

**The clock of the server counts**, because those of cameras are often wrong. The bookmark is late by as much as the camera is.

**Each source has room for 20 000 bookmarks on each camera**, not altogether as before. Otherwise a camera that reports motion all day
would push out the bell of another one.

## Consequences

- Whoever chooses motion here gets a message for motion, unless the rule tells only about some bookmarks (`bookmark_texts`).
- Cameras can have only a few listeners. One that is stopped hard leaves its place occupied for up to two minutes.
- What happens and ends while the camera is not connected is lost.
- **Nothing was heard from a real camera yet.** The 16 cameras of the owner were asked once: all answer by ONVIF and say that they
  have events, and all refuse the login that is used for their streams. This is why there is a login of its own. The words come from what other open programs know and what people report.
- Own protocols of makers, such as those of Hikvision, Dahua and Reolink, are not used.
