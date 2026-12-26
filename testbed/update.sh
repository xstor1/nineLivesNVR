#!/usr/bin/env bash
# Tries update/helper.sh and how install.sh sets it up: with made-up repositories, a made-up
# install.sh, Docker and systemd. Needs only bash and git. Linux only.
#
# What `part` sets is used by install.sh, which shellcheck cannot see here.
# shellcheck disable=SC2016,SC2030,SC2031,SC2034,SC2154,SC2317,SC2329
set -Eeuo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export GIT_CONFIG_GLOBAL=$work/gitconfig GIT_CONFIG_SYSTEM=/dev/null HOME=$work/home XDG_CONFIG_HOME=''
mkdir -p "$HOME"
git config --global user.name Somebody
git config --global user.email somebody@example.invalid
git config --global init.defaultBranch main

wrong() { echo "WRONG in \"$case\": $*" >&2; cat "$here/update/state" "$here/update.log" >&2 || true; exit 1; }
same() { [ "$1" = "$2" ] || wrong "\"$1\" instead of \"$2\""; }
told() { sed -n "s/^$1=//p" "$here/update/state"; }

# Docker says where it is, and notes what else it is told.
mkdir "$work/bin"
printf '#!/bin/sh\n[ "$1" = compose ] || { echo /; exit; }\necho "$@" >>"%s/docker"\n' "$work" >"$work/bin/docker"
printf '#!/bin/sh\ntest ! -e "%s/no-group"\n' "$work" >"$work/bin/systemd-run"
printf '#!/bin/sh\necho "$@" >>"%s/systemctl"\n[ ! -e "%s/gone" ] || exit 1\ncase " $* " in *" is-enabled "*) test -e "%s/enabled" ;; esac\n' "$work" "$work" "$work" >"$work/bin/systemctl"
printf '#!/bin/sh\necho linger >>"%s/systemctl"\n' "$work" >"$work/bin/loginctl"
chmod +x "$work/bin/"*
PATH=$work/bin:$PATH
export NINELIVES_LEAST_GB=0

# Where new versions come from, and an installation of the first one.
case=start
source=$work/source here="$work/my cameras"
git init -q "$source"
cd "$source"
mkdir update
cp "$root/update/helper.sh" "$root/update/.gitignore" update/
printf '.env\n/data\n/update.log\n/seen\n/.way-back\n/.install.lock\n' >.gitignore
cat >install.sh <<'X'
#!/bin/sh
echo "$@" >>seen
git pull -q --ff-only || true
sed -i "s/^NVR_BUILD=.*/NVR_BUILD=$(git log -1 --format=%h)/" .env
X
chmod +x install.sh
git add . && git commit -q -m First
git clone -q --depth 1 "file://$source" "$here"
cd "$here"
mkdir data
first=$(git log -1 --format=%h)
printf 'NVR_BUILD=%s\nNVR_PAGE_UPDATES=yes\n' "$first" >.env
helper() { "$here/update/helper.sh"; }

case="nothing new"
helper
same "$(told count) $(told newest) $(told running)" "0 $first "
[ "$(told looked)" -gt 0 ] || wrong "it does not say when it looked"
[ ! -e seen ] || wrong "it has updated without being asked"

case="something new"
cd "$source"
git checkout -q -b change
echo 1 >one && git add one && git commit -q -m "Not shown"
git checkout -q main
git merge -q --no-ff change -m "Merge pull request #7 from somebody/change" -m "Faster & \"better\""
echo 2 >two && git add two && git commit -q -m "Straight to main"
second=$(git log -1 --format=%h)
cd "$here"
: >data/update-look
helper
same "$(told count) $(told newest)" "2 $second"
same "$(cat update/news)" $'Straight to main\nFaster & "better"'
[ ! -e data/update-look ] || wrong "the request is still there"
[ ! -e seen ] || wrong "it has updated without being asked"

case="what a request says does not matter"
touch -d '1 hour ago' data/update-start
helper
[ ! -e seen ] || wrong "it was too old"
[ ! -e data/update-start ] || wrong "the request is still there"
echo 'rm -rf /; --recordings /etc' >data/update-start
helper
same "$(cat seen)" "--yes"
same "$(told count) $(told newest) $(told failed) $(told running)" "0 $second  "
same "$(sed -n 's/^NVR_BUILD=//p' .env)" "$second"

case="it did not work"
cd "$source"
cat >install.sh <<'X'
#!/bin/sh
printf '%s\n' "The version from before runs again." "No camera = none" >"$NINELIVES_TOLD"
exit 1
X
git commit -q -am "Broken" && third=$(git log -1 --format=%h)
cd "$here"
git pull -q
: >data/update-start
helper
same "$(told failed)" "The version from before runs again. No camera = none"
same "$(told count) $(told tried) $(told newest)" "1 $third $third"
# Looking again does not forget it.
helper
same "$(told failed)" "The version from before runs again. No camera = none"

case="something else came since it was looked"
cd "$source"
sed -i 's/^exit 1/git pull -q; exit 1/' install.sh && git commit -q -am "Still broken"
cd "$here" && git pull -q
cd "$source"
echo 3 >three && git add three && git commit -q -m "Later" && fourth=$(git log -1 --format=%h)
cd "$here"
: >data/update-start
helper
same "$(told tried) $(told newest)" "$fourth $fourth"

case="no room"
: >data/update-start
rm seen
NINELIVES_LEAST_GB=99999999 helper
case $(told failed) in "Only "*" GB are free"*) ;; *) wrong "it says nothing" ;; esac

case="it was cut off"
echo "running=5" >>update/state
helper
case $(told failed) in "It was interrupted"*) ;; *) wrong "it says nothing" ;; esac
same "$(told running)" ""
grep -qx "compose start record" "$work/docker" || wrong "nobody starts the recorder"

case="it was cut off after the new version was started"
cat >install.sh <<'X'
#!/bin/sh
echo "$@" >seen
rm .way-back
X
echo "running=5" >>update/state && : >.way-back
helper
same "$(cat seen) $(told running)$(told failed)" "--finish "

case="somebody updates with the command"
rm seen && : >.way-back
(flock 9; helper) 9>.install.lock
[ ! -e seen ] || wrong "it disturbs"
rm .way-back

case="a signal gets to install.sh"
cat >install.sh <<'X'
#!/bin/bash
trap 'echo back >seen; exit 1' TERM
echo begun >seen
for _ in $(seq 100); do sleep 0.1; done
X
: >data/update-start
"$here/update/helper.sh" &
helper=$!
for _ in $(seq 100); do [ "$(cat seen 2>/dev/null)" = begun ] && break; sleep 0.1; done
[ -n "$(told running)" ] || wrong "nobody is told that it is running"
kill -TERM "$helper"
wait "$helper" || true
same "$(cat seen)" back
same "$(told failed) $(told running)" "It ended without a word. "

case="nobody answers"
git remote set-url origin "file://$work/gone"
helper
same "$(told problem)" "The place with new versions could not be reached."
# What runs is known even so.
sed -i "s/^NVR_BUILD=.*/NVR_BUILD=$fourth/" .env
helper
same "$(told count)" 0
git remote set-url origin "file://$source"

case="switched off, but systemd does not know"
sed -i 's/^NVR_PAGE_UPDATES=.*/NVR_PAGE_UPDATES=no/' .env
rm update/state && : >data/update-start
helper
[ ! -e update/state ] || wrong "the page offers it again"
[ ! -e data/update-start ] || wrong "systemd starts it again and again"
sed -i '/^NVR_PAGE_UPDATES=/d' .env

# ------------------------------------------------- what install.sh sets up

sed '/^main$/,$d' "$root/install.sh" >"$work/parts.sh"
part() {
  (
    run=("$@")
    set --
    # shellcheck source=/dev/null
    . "$work/parts.sh"
    here="$work/my cameras" docker=(docker) log=$work/log page_updates=${WANTED:-}
    cd "$here"
    "${run[@]}" </dev/null
  )
}
units=$HOME/.config/systemd/user

case="nobody was asked"
yes=1 part offer_updates
[ ! -e "$units" ] || wrong "it was set up"

case="systemd starts programs of root without HOME"
as_systemd() { id() { echo 0; }; unset HOME XDG_CONFIG_HOME; which_systemd; systemd_can || echo "$why"; echo "$units $after"; }
same "$(part as_systemd)" "/etc/systemd/system After=docker.service"

# finish START AGE: how it goes on if the new version starts (true) or not (false)
finish() {
  tries=$1
  start() { "$tries"; }
  web_port() { :; }
  go_back() { echo "back to $build, ${previous[*]}, $was cameras"; exit 1; }
  keep_new() { echo "keeps it, without $replaced"; }
  begun=$(($(date +%s) - $2)) build=abc was=16 silent='' previous=(nvr:local nvr-analyze:local) replaced=$'sha256:1\nsha256:2' new=''
  cd "$here"
  note_way_back
  build='' was='' previous=() replaced=''
  finish_update | tail -n 1
  ls .way-back 2>/dev/null
}
case="the new version is looked at after the computer was off"
same "$(part finish true 60 || true)" $'keeps it, without sha256:1 sha256:2\n.way-back'
same "$(part finish false 60 || true)" $'back to abc, nvr:local nvr-analyze:local, 16 cameras\n.way-back'
same "$(part finish false 90000 || true)" ""
rm -f .way-back

if [ "$(id -u)" -ne 0 ]; then
  case="the group docker is too new"
  : >"$work/no-group"
  WANTED=yes part offer_updates | grep -q "Restart the computer" || wrong "it says nothing"
  rm "$work/no-group"

  case="it is set up"
  WANTED=yes part offer_updates
  grep -qxF "ExecStart=/usr/bin/env bash \"$here/update/helper.sh\"" "$units/ninelives-update.service" || wrong "another script"
  grep -qxF "PathExists=$here/data/update-start" "$units/ninelives-update.path" || wrong "another request"
  grep -qx "NVR_PAGE_UPDATES=yes" .env || wrong "it is not remembered"
  grep -q "enable --now ninelives-update.path ninelives-update.timer" "$work/systemctl" || wrong "it does not run"
  if command -v systemd-analyze >/dev/null; then systemd-analyze verify --user "$units"/ninelives-update.* || wrong "systemd does not understand it"; fi

  case="again"
  : >"$work/enabled"
  before=$(cat .env)
  part offer_updates
  same "$(cat .env)" "$before"

  case="another installation"
  sed -i 's/my cameras/other/' "$units/ninelives-update.service"
  part offer_updates | grep -q "Another installation" || wrong "it says nothing"
  sed -i 's/other/my cameras/' "$units/ninelives-update.service"

  case="no more"
  WANTED=no part offer_updates
  grep -qx "NVR_PAGE_UPDATES=no" .env || wrong "it is not remembered"
  grep -q "disable --now ninelives-update.path ninelives-update.timer" "$work/systemctl" || wrong "it still runs"
  [ ! -e update/state ] || wrong "the page still offers it"

  case="no more, but systemd cannot be reached"
  sed -i 's/^NVR_PAGE_UPDATES=.*/NVR_PAGE_UPDATES=yes/' .env
  : >update/state && : >"$work/gone"
  WANTED=no part offer_updates | grep -q "cannot be reached" || wrong "it says nothing"
  grep -qx "NVR_PAGE_UPDATES=no" .env || wrong "it is not remembered"
  [ ! -e update/state ] || wrong "the page still offers it"
fi
echo "All as it should be."
