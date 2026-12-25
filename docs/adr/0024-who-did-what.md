# ADR 0024: Who did what

Status: proposed, 2026-12-25

## Context

Several people and programs can use one installation. If a recording is gone, a camera is switched off or somebody guesses
passwords, nobody could tell later who it was. The log of the program had a line "refused a login" without a name or an address.
Recorders for companies keep such a list.

## Decision

**`nvr api` writes it to `log.db`**: logins and wrong passwords, who watched live or recordings and which cameras, what was
downloaded, and every change. With the time, the name of the person or the program, and the address of the device.

**What changes something is noted unless it is on a list of exceptions.** So something new cannot be forgotten. The page has a sentence
for each kind of change, and a test compares them with the addresses the server knows.

**Never what a setting was changed to**, only its name: it could be a password. A name that is wrong at a login is only noted if
somebody has it, because people type the password into the wrong field.

**The same again within 30 minutes is one line** with the first and the last time. Whoever looks at ten cameras has one line with ten names.
A player asks for a new part every few seconds, so watching is written at most once a minute for each camera.

**Watched is not downloaded.** Previews and playing on the page count as watched, only the links to save a file as downloaded. It is what the page says: whoever
has watched something can also have kept it in another way.

**A right password without a code** from the phone gets a line if nothing follows for five minutes: somebody knows the password.

**Nothing waits for it.** A thread of its own writes. If it cannot keep up, entries are left out and the log of the program says so. A
database that is damaged is put aside, and a new one begins.

**It ends by age**, after 90 days or as `log_days` in `nvr.toml` says. With 0 nothing is noted. The page cannot change this and cannot delete entries, so
that nobody covers up what they did there. Of each kind the latest 20,000 stay, so wrong passwords cannot push out the changes.

Only people who may change everything see it. Keys for programs do not.

## Consequences

- It is no proof. Whoever can write to the files of the server can change it.
- Not in it: how long somebody watched live, only when it began. Changes of files by hand. What cameras or phones do by themselves.
  A change whose sender hung up before the answer. Attempts to log in are noted also then.
- Behind a reverse proxy, the address is the one of the proxy.
- It is not in the [copy beside the recordings](0023-settings-beside-recordings.md): it belongs to the old installation and is not needed to go on.
