# 0014: Messages to phones and MQTT

Status: proposed, 2026-12-23

## Context

Whoever records cameras wants to know that somebody is at the gate, and that a camera stopped. Frigate has pushes of the
browser and MQTT. The owner's cats were sometimes taken for persons, and a message at night for a cat is worse than none.

## Decision

**`nvr api` sends.** It only reads the databases of the other processes, so nothing here can stop recording or
detection. A look at new events every second goes through the primary key.

**Messages go to an address by HTTP**, in the format of [ntfy](https://ntfy.sh) for phones or as JSON for programs. Any
number of them, each with its own objects, cameras, zones, hours and pause.

| Instead | why not |
|---|---|
| pushes of the browser, as in Frigate | need HTTPS with a trusted certificate, which a server at home rarely has, and always go through Google, Apple or Mozilla |
| e-mail | slow, and every provider wants something else |
| Telegram, Discord, … | each is a protocol to maintain; JSON reaches them through n8n or Home Assistant |

ntfy can run on a server of one's own; its public server is only the suggestion. Its topic is the only protection, so the
page makes up a long one, and addresses are treated as passwords: the web shows only the host.

**A message waits for the second check** if descriptions are on. The language model sees the event some seconds after it
ended. What it doubts is not sent, and what it recognises as something else counts as that. Nobody waits more than a
minute: then the message goes out unchecked, because a burglar who stays is worse than a wrong message.

**A rule can be about groups of cameras, and an alarm** (`groups` and `alarm`, added on 26 December 2026). A group is looked up when something happens, so a
camera that joins it is covered at once. A group without cameras is nothing, never all cameras. Renaming a group on the page
renames it in the rules, and one that a rule is about cannot be deleted there: an alarm must not fall silent because somebody
tidies up. Only events are sent as alarms, with the highest priority of ntfy. Failures keep the one below.

**A direction is the order of two zones** (`came_from`, added on 25 December 2026). Other recorders have lines to cross. Zones are drawn already,
their order is stored with every event, also of the past, and somebody who stands on a line does not cross it ten times. A zone that was left
and entered again for a second each is in the order again. At first each zone was there only once. Then somebody who came in and went out
within half a minute, one event, had never gone out, and a rule for it would have been silent.

**Failures are told, too**: a camera or the whole recording has not worked for two minutes, and works again. A recorder
that does not run is one message, not one for each camera. Added on 25 December 2026: the same for the detection, of all
cameras or of one that is still recorded. Without it nothing else is ever told, and nobody would wonder. If `nvr api` itself
or the computer dies, it cannot tell anybody; MQTT then says `offline`, which Home Assistant can watch.

**Errors of a disk are a failure before anything is lost** (added on 25 December 2026). Linux keeps for every SATA disk a list
of commands that failed, and ext4 the time of its last error. Everybody may read both, also in a container. SMART would tell
more but needs an administrator, and no part of this program shall have such rights. Errors from before `nvr api` started do
not count, because their time is not known. Disks at NVMe, USB or a RAID controller have no such list.

**Somebody outside watches the computer** (added on 25 December 2026). While at least one camera is recorded and the recorder
has no problem, `nvr api` asks for an address every minute. If that stops, a service there tells. Off until somebody enters an
address, because it is the only way to learn of a power cut and also the only thing that leaves the house regularly. It is
kept apart from `[[notify]]`: silence is the message.

**A summary once a day** (added on 25 December 2026), for whoever does not want a message for each event. It tells also that all
is well, so that the day without one is noticed. Its time is part of a rule, because the same cameras and objects count. Which one was
sent last is in `daily.json`, written before sending: a server that starts again and again would otherwise send it each time. It has no
picture, because the text beside a picture travels in a header, which has only one line.

**MQTT publishes, but takes no orders.** `status`, `events`, and for each camera `recording`, `picture`, `last` and the
number of each object. Home Assistant finds the cameras by itself. A broker keeps all that for good, so `nvr api` writes down
in `mqtt.json` what it has sent and takes back what is not there any more. It does not ask the broker for it, because another
installation could use the same topic. Switching detection over MQTT, which Frigate can do, is left out
until somebody needs it: it would be a way around the login.

**Who is in a zone now is kept apart from the event** (added on 26 December 2026). The zones of an event are the way it took, which does not
say where it is. A light needs that. The analysis writes it into a small table of its own whenever it changes, and nothing is left there once the
event is over. Each zone is one topic with all kinds as JSON, and in Home Assistant one sensor for each kind. Only those for persons
are enabled there, because ten zones with ten kinds would be a hundred. A sensor follows events, as the sensor of the camera does:
what stands still for a minute has no event any more. Frigate counts it further, which tells that a car is parked, but also
keeps a coat on a hook as a person for days.
The kind is that of the event. If the language model has taken somebody for a dog and the same event goes on within ten minutes, the dog
counts until it ends. The other way round every cat that was corrected would be a person again each time it comes back.

**The connection to the broker can be encrypted** (added on 25 December 2026; before, it never was, and the broker belonged into the
local network). It is off unless somebody turns it on, because most brokers at home do not offer it. Many of those that do have a
certificate made at home, so it can be given in the settings: that of the broker or of whoever signed it. Then nothing else is trusted,
and the certificate itself is enough, whatever name it has and also if it is of the old version 1. Another certificate needs the password of
the broker again, as another address does. There is no switch to trust anybody, as other programs have: it looks
safe, but gives the password to whoever pretends to be the broker. A broker that asks for a certificate of ours is not supported.

**Home and away is a switch on the page, not a setting.** Rules can be for one of them. `nvr api` keeps the switch in
`mode.json`: as a setting it would restart the analysis each time somebody leaves. A pause of messages lasts a day at most, so
that nobody forgets one, and never silences failures. MQTT tells the mode but does not change it, for the reason above.

**It can switch by itself, by phones in the network or by a plan of the week.** Others ask the phone where it is, which
needs an app, a permission and a server outside. Here the server looks into the table of neighbours that its system keeps
(`/proc/net/arp`) and sends each known phone an empty packet every 15 seconds, so that the system asks whether it is still
there. Only phones that somebody has added are asked, and the network is not searched. Phones sleep, so only ten minutes
without an answer count as gone. That time counts only while the router answers as well: otherwise a loose cable would send
everybody away. It acts only when its own opinion changes, so whoever switches by hand is obeyed until then. How it switches
and the phones are in `home.json`, for the same reason as the switch.

**A rule is tried on the past before it is saved.** The same conditions run over the events of the last seven days. Whether
somebody was at home then is not known, so the page says "if nobody had been at home".

**An event can go on.** Somebody who comes back within ten minutes continues the event. Over MQTT that is `resumed`, and
rules count it as the same event, so nobody is told twice.

## Consequences

- New libraries: rumqttc (Apache-2.0), which needs tokio-rustls and some small ones to encrypt, rustls with aws-lc-rs for HTTPS, and Mozilla's list of certificates
  (CDLA-Permissive-2.0).
- What waits while `nvr api` restarts is lost. Events that began before it runs are not told.
