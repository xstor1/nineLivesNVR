# ADR 0028: Passkeys

Status: proposed, 2026-12-26

## Context

The owner asked for a login without the password. A passkey is a key pair that a phone or computer makes for one page. It signs a question
after it has seen a finger, a face or a PIN. There is nothing to guess, to use twice or to give to a false page.

[ADR 0026](0026-code-at-the-login.md) left passkeys out, because browsers allow them only over HTTPS with a name. That is still so. Some
installations have such an address, and there are easy ways to one.

## Decision

**A passkey replaces the password and the code.** The device has to say that it has verified its owner. Then it is two things already: what
somebody has, and a finger or something they know. Without that sign it is refused.

**The password stays.** It is the way in at an address without HTTPS, on a foreign computer and after a phone is lost.

**Each person has their own**, also who may only watch. A new one needs the password. So whoever finds the open page of
somebody who only watches cannot make a way in that stays. The open page of somebody who may change everything gives more than that anyway:
new people and new passwords. They can remove the passkeys of others, but not add any.

**The page offers it only where it works.** At another address it says why it does not, and links to the guide.

**A login ends with its passkey**, also in the browser that removes it. A new password ends all logins, as before, but
the passkeys stay: whoever forgets a password would lose them for nothing. The page says so where the password is changed.

**Questions are not stored.** A question carries its end and a signature of the server. So nobody can fill the memory by asking, and there is
nothing to clean up. One that was answered well is remembered until its end, five minutes, because each opens once.

**Checked here, not by a library for WebAuthn.** The browser hands over the public key ready for use, and where a device comes from does not
matter here. What remains is short: kind, question, page, name of the server, the owner's sign and one signature. The address with its port has to be the one that was
asked, because browsers let another program on the same computer ask for the same passkeys. `aws-lc-rs`, which is in the
program for HTTPS already, checks it. A library for all of WebAuthn brings many parts that would never run.

## Consequences

- `passkeys.json` holds the public keys. Who reads them cannot log in with them. They are not in the settings, because the recorder reads those: an
  earlier version would refuse them and not record, and somebody who may only watch would write to them.
- The counter that some devices send against copies is not looked at. Passkeys that are shared between devices always send zero.
- A passkey is bound to the name of the server. After a change of the name everybody makes new ones.
- After a restart, a question that was open does not count, and somebody has to press the button again.
- With Tailscale or a proxy, *Who did what* shows their address and not that of the device.
