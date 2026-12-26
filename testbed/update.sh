#!/usr/bin/env bash
# Tries update/helper.sh and how install.sh sets it up: with made-up repositories, a made-up
# install.sh, Docker and systemd. Needs only bash and git. Linux only.
#
# What `part` sets is used by install.sh, which shellcheck cannot see here.
# shellcheck disable=SC2016,SC2030,SC2031,SC2034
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

# Docker says where it is, and nothing else.
mkdir "$work/bin"
printf '#!/bin/sh\necho /\n' >"$work/bin/docker"
printf '#!/bin/sh\necho "$@" >>"%s/systemctl"\n[ "$2" != is-enabled ] || test -e "%s/enabled"\n' "$work" "$work" >"$work/bin/systemctl"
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
printf '.env\n/data\n/update.log\n/seen\n' >.gitignore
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
echo "NVR_BUILD=$first" >.env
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
git remote set-url origin "file://$source"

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

if [ "$(id -u)" -ne 0 ]; then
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
fi
echo "All as it should be."
