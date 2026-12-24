# Security

Please report a weak spot privately with **Report a vulnerability** on the
[Security page](https://github.com/xstor1/nineLivesNVR/security) of this repository, not in an issue. Tell what you did, what
happened and which version it was. There is no bounty, and only the newest version is corrected.

What the program promises:

- Without a login the page opens on the computer itself only. It refuses to listen on other addresses without a user.
- Passwords of cameras do not appear on the page, in logs, in the API or in the arguments of processes. They are stored
  in readable form in files that only their owner may read, because the cameras want them.
- Passwords for the page are stored as Argon2 hashes.
- `install.sh` makes the directories for recordings, exports and data so that only their owner can read them. Those of
  an older installation stay as they are; `chmod 700` closes them.
- go2rtc, which knows the passwords of the cameras, listens on the computer itself only and asks for a password.
- Containers run without root, without additional rights and with a read-only file system.

What it does not:

- The page is not encrypted by itself. Use a VPN or a reverse proxy with HTTPS outside your own network.
- Programs on the computer itself can watch the live view without a login, because go2rtc offers its streams there and
  cannot ask them for a password. Do not run programs you do not trust on it.
- Whoever may change settings can make the server connect to any address. Give others the role *viewer*.
- RTSP and MQTT travel unencrypted. Keep cameras and the broker in a network of their own.
