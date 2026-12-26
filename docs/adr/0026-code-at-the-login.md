# ADR 0026: A code from the phone at the login

Status: proposed, 2026-12-25

## Context

Whoever knows the password sees the cameras of a home and can delete recordings. Passwords are used twice, guessed and stolen from other
services. Banks and mail ask for a second thing, mostly a code from the phone.

## Decision

**Codes of an app on the phone** (RFC 6238): six digits, new every 30 seconds. Every such app can do it, nothing goes through the internet and it
needs no HTTPS. Passkeys are safer against false pages, but browsers allow them only over HTTPS with a name, which most installations at home
do not have. They came later, for those who do ([ADR 0028](0028-passkeys.md)).

**For each person, off until somebody switches it on** under *Settings → Accounts*. It is switched on only after the phone has shown a code that
fits, so nobody is locked out by a scan that did not work. If the code fits another time, the page says how far the clocks are apart.

**Each code opens once**, and also the one before and after count, because clocks differ. After five wrong ones in a row nobody can try for
this person for ten minutes. Who gets that far knows the password, so *Who did what* says that the password was right.

**Switching it on or off logs the person out in all other browsers**, like a new password.

**A lost phone** is no way out by itself: somebody else who may change everything switches the code off. Who is alone takes the line `code_key` out of
`settings.toml` on the server. There are no codes on paper: whoever can reach the files of the server can do everything anyway.

**The password alone opens nothing else.** `/metrics` with name and password is refused for people with a code. Programs get a key.

## Consequences

- The key is in the settings in clear, because the server has to compute the same codes. The file is readable for the server only, but the
  [copy beside the recordings](0023-settings-beside-recordings.md) has it as well.
- The clock of the server has to be right within half a minute. If it is wrong by more, codes do not fit and somebody has to correct it.
- Who knows the password can keep its owner from logging in by entering wrong codes again and again. *Who did what* shows it. Then the
  password has to be changed, not only the code switched off.
- A false page that asks for the code can still use it at once.
- `hmac` computes the codes and `qrcodegen` draws the picture for the phone. Both are small, have no further dependencies and run only when somebody
  logs in or sets it up, so their speed does not matter.
