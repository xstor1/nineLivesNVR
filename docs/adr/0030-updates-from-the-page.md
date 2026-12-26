# 0030: Updates from the page

Status: proposed, 2026-12-26

## Context

An update means running a command on the server. The owner wants a button on the page for it. Whoever can use Docker is root on the computer, and the web is the
part of the program that others can reach. So it has no access to Docker, and that must stay.

## Decision

**The web asks, and something outside of the containers does it.** The button writes an empty file into the data. systemd waits for it on the computer and runs
`update/helper.sh`, which starts `install.sh --yes`: the same way as the command, with the same way back if no camera is recorded afterwards.

**The web decides when, and nothing else.** The helper looks whether the file is there and never reads it. Which version it is and where it comes from is told by git on the computer:
the newest one of the branch that the installation follows. What the helper tells the page is in a directory that the web can only read.

**Only administrators** see it, and no key of another program can start it. It is noted in the log who did.

**Somebody has to agree.** `install.sh` asks once and remembers the answer. With `--yes` nobody is asked and nothing is set up, unless `--page-updates` is there as well.
Then the helper asks the place with the source once a day whether there is something new. Without it Ninelives still asks nobody.

**systemd and not another container**, because a container that can use Docker would be replaced by the update that it runs, and would be one more way to become root. The
units belong to the user who installed, so no password is needed.

**The computer may go off in the middle.** `install.sh` notes what ran before in `.way-back` until the new version has shown that it records. The helper finds the note after the
start, looks whether the new version records, and otherwise brings back the one from before. After more than a day it only starts what stands still, because what
was found and named since then is worth more.

**`install.sh` touches nothing in the data on the computer itself**, except that the helper removes requests. The web could have left a link there to any other place. What
has to be written there is written in a container.

**With less than 10 GB free it does not begin.** Building takes much space, and the databases of the recorder may be on the same disk.

## Consequences

- Whoever takes over the login of an administrator can start an update to the newest version, and recording then stops for some seconds. They cannot choose the version.
- Whatever is on the branch is installed at a press of the button. That was so before with the command.
- It needs systemd, git and a user who may use Docker without sudo. Otherwise the page tells how to do it with the command.
- A version that did not work here is not announced in the menu again until there is a newer one.
