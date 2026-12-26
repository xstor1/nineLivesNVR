#!/usr/bin/env bash
# Looks for a new version, and starts the update when somebody has asked for it on the page.
#
# systemd runs this as the user who installed, see `offer_updates` in install.sh. The web can only
# leave a request in the data. What is in it is never read, so the web decides when, and nothing
# else: neither which version nor from where. See docs/adr/0030-updates-from-the-page.md.
set -uo pipefail

# env_value FILE NAME, like in install.sh
env_value() {
  local value
  [ -f "$1" ] || return 0
  value=$(sed -n "s/^$2=//p" "$1" | tail -n 1)
  value=${value#\'} value=${value%\'}
  printf '%s' "${value//\\\'/\'}"
}
# One line that cannot be anything else than text.
plain() { tr '\n' ' ' | tr -d '\000-\037\177' | cut -c 1-300 | sed 's/ *$//'; }
now() { date +%s; }

# Whoever has switched it off may have been unable to tell systemd.
allowed() { [ "$(env_value .env NVR_PAGE_UPDATES)" = yes ]; }

running='' looked='' problem='' newest='' count=0 tried='' ended='' failed=''
load() {
  local name
  for name in looked problem newest count tried ended failed; do
    printf -v "$name" '%s' "$(env_value update/state "$name")"
  done
  count=${count:-0}
}
save() {
  allowed || return 0
  # The page reads it at any time, so it is never half there.
  printf 'running=%s\nlooked=%s\nproblem=%s\nnewest=%s\ncount=%s\ntried=%s\nended=%s\nfailed=%s\n' \
    "$running" "$looked" "$problem" "$newest" "$count" "$tried" "$ended" "$failed" >update/state.part &&
    mv update/state.part update/state
}

# The commit that runs. Without the note of the installer it is the one that is here.
present() {
  local known
  known=$(env_value .env NVR_BUILD)
  git rev-parse --quiet --verify "${known:-HEAD}^{commit}" 2>/dev/null || git rev-parse HEAD
}
look() {
  local reached=0
  looked=$(now) problem=''
  if ! git rev-parse --quiet --verify '@{upstream}' >/dev/null 2>&1; then
    problem="This installation follows no branch, so there is nothing to look for."
    return 1
  fi
  if ! timeout 120 git fetch --quiet 2>/dev/null; then
    problem="The place with new versions could not be reached."
    reached=1
  fi
  # Also without it: this version may have come since the last time.
  newest=$(git rev-parse --short '@{upstream}')
  count=$(git rev-list --first-parent --count "$(present)..@{upstream}" 2>/dev/null) || count=0
  # A pull request is one change, and its name is below the first line.
  git log --first-parent --max-count=30 --format='%x02%s%n%b' "$(present)..@{upstream}" 2>/dev/null | tr -d '\r' | awk '
    /^\002/ { if (wanted) print name; name = substr($0, 2); wanted = 1
              if (name !~ /^Merge pull request/) { print name; wanted = 0 }
              next }
    wanted && NF { print; wanted = 0 }
    END { if (wanted) print name }' | tr -d '\000-\011\013-\037\177' | cut -c 1-200 >update/news.part &&
    mv update/news.part update/news
  return "$reached"
}

# Building takes much space, and the databases of the recorder may be on the same disk.
LEAST_GB=${NINELIVES_LEAST_GB:-10}
room() {
  local place free
  place=$(docker info --format '{{.DockerRootDir}}' 2>/dev/null) || { failed="Docker does not answer."; return 1; }
  [ -e "$place" ] || place=.
  free=$(($(df -Pk "$place" | awk 'NR == 2 { print $4 }') / 1048576))
  [ "$free" -ge "$LEAST_GB" ] || {
    failed="Only $free GB are free where Docker builds, and $LEAST_GB are needed. Nothing was changed."
    return 1
  }
}
# installer OPTION: runs install.sh, and "failed" says why it did not work.
installer() {
  local child status
  : >update/state.told
  NINELIVES_TOLD=$PWD/update/state.told ./install.sh "$1" >>update.log 2>&1 &
  child=$!
  # The computer shuts down: install.sh knows how to go back.
  trap 'kill -TERM "$child" 2>/dev/null' TERM INT HUP
  wait "$child"
  status=$?
  # A signal ends the waiting, but not what is waited for.
  while kill -0 "$child" 2>/dev/null; do wait "$child"; status=$?; done
  trap - TERM INT HUP
  if [ "$status" -ne 0 ]; then
    failed=$(plain <update/state.told)
    failed=${failed:-It ended without a word.}
  fi
}
# The computer went off in the middle of an update, perhaps while nothing was recorded.
resume() {
  local _
  failed="It was interrupted, perhaps because the computer was started again."
  for _ in $(seq "${NINELIVES_PATIENCE:-120}"); do docker info >/dev/null 2>&1 && break; sleep 5; done
  if [ -f .way-back ]; then
    failed=''
    installer --finish
    [ -z "$failed" ] || tried=$(git rev-parse --short '@{upstream}' 2>/dev/null)
  fi
  # Docker does not start by itself what was being stopped. This changes nothing that runs.
  docker compose start record >>update.log 2>&1
  docker compose start >>update.log 2>&1
  running='' ended=$(now)
}
update() {
  running=$(now) failed='' ended=''
  save
  if room; then
    : >update.log
    installer --yes
  fi
  # What has just been fetched, which may be newer than what the page has shown.
  tried=$(git rev-parse --short '@{upstream}' 2>/dev/null)
  running='' ended=$(now)
  look
  if [ -z "$failed" ] && [ "$count" -gt 0 ]; then
    failed="The newest version could not be fetched. Was a file of the program changed by hand?"
  fi
  save
}

main() {
  local data asked=''
  cd "$(dirname "${BASH_SOURCE[0]}")/.." || exit 1
  umask 022
  export GIT_TERMINAL_PROMPT=0
  # systemd starts programs of root without it.
  export HOME=${HOME:-$(getent passwd "$(id -u)" | cut -d : -f 6)}
  data=$(env_value .env NVR_DATA)
  data=${data:-./data}
  load
  # While this runs, no other one does. So whatever was running has been cut off, unless
  # somebody has started install.sh as a command.
  running=$(env_value update/state running)
  if [ -n "$running" ] || [ -f .way-back ]; then
    if (flock -n 9) 9>>.install.lock; then resume; else running=''; fi
  fi
  # A request from before a long pause is no longer meant.
  [ -z "$(find "$data/update-start" -maxdepth 0 -mmin -10 2>/dev/null)" ] || asked=1
  # Otherwise systemd would start this again at once and for ever.
  rm -f "$data/update-start" "$data/update-look" || sleep 60
  allowed || return 0
  if [ -n "$asked" ]; then update; else look; save; fi
}

# Read as a whole before anything runs, because an update replaces this file.
main
exit 0
