#!/usr/bin/env bash
# Installs Ninelives, or brings an installation up to date.
#
#   ./install.sh                 asks the few things it has to know
#   ./install.sh --yes           asks nothing and takes what fits
#   ./install.sh --help
#
# Everything stays in the directory of this file and in the one for recordings.
# Whatever changes the system itself, such as installing Docker, is asked first.
set -Eeuo pipefail

APP="Ninelives"
REPOSITORY="${NINELIVES_REPOSITORY:-https://github.com/xstor1/nineLivesNVR.git}"
BRANCH="${NINELIVES_BRANCH:-main}"

usage() {
  cat <<'X'
Installs Ninelives, or brings an installation up to date.

  --recordings DIR   where recordings and exports go, best on a large disk of its own
  --user NAME        login for the web; the password comes from NINELIVES_PASSWORD
                     or is asked for. Without a login only this computer gets in.
  --port N           port of the web, 8080 unless it is taken
  --no-detection     only record, also with an NVIDIA card
  --no-descriptions  no language model
  --detector NAME    another model, see "Models for your card" in docs/guide.md
  --describer NAME   small or medium
  --page-updates     the page may show new versions and start an update;
                     --no-page-updates ends that
  --prepare          write the settings, but do not build or start anything
  --yes              ask nothing
X
}

# ---------------------------------------------------------------- talking

if [ -t 1 ]; then bold=$'\e[1m' dim=$'\e[2m' red=$'\e[31m' plain=$'\e[0m'; else bold='' dim='' red='' plain=''; fi
step() { printf '\n%s%s%s\n' "$bold" "$*" "$plain"; }
say() { printf '  %s\n' "$*"; }
note() { printf '  %s%s%s\n' "$dim" "$*" "$plain"; }
fail() {
  # For the page, if that has started this. See update/helper.sh.
  [ -z "${NINELIVES_TOLD:-}" ] || printf '%s\n' "$1" "${2:-}" >"$NINELIVES_TOLD"
  printf '\n%s%s%s\n' "$red" "$1" "$plain" >&2
  shift
  for line in "$@"; do printf '  %s\n' "$line" >&2; done
  exit 1
}
# Nothing ends without a word.
trap 'fail "Something went wrong in line $LINENO of install.sh." "Nothing is lost. The messages above may tell why."' ERR

yes=''
# The script itself may come through a pipe, so answers are read from the terminal.
can_ask() { [ -z "$yes" ] && { : </dev/tty; } 2>/dev/null; }
# ask QUESTION DEFAULT: the answer is in $answer
ask() {
  answer=$2
  can_ask || return 0
  local given
  read -r -p "  $1${2:+ [$2]}: " given </dev/tty || true
  answer=${given:-$2}
}
# agree QUESTION y|n: the default counts when nobody can answer
agree() {
  local given=$2
  if can_ask; then
    read -r -p "  $1 [$([ "$2" = y ] && echo Y/n || echo y/N)] " given </dev/tty || true
    given=${given:-$2}
  fi
  case $given in [yY]*) return 0 ;; *) return 1 ;; esac
}

# ---------------------------------------------------------------- arguments

given=("$@")
recordings='' login='' port='' detection=auto descriptions=auto detector='' describer='' prepare='' page_updates='' finish=''
need() { [ $# -ge 2 ] && [ -n "$2" ] || fail "$1 needs a value."; }
while [ $# -gt 0 ]; do
  case $1 in
    --recordings) need "$@"; recordings=$2; shift ;;
    --user) need "$@"; login=$2; shift ;;
    --port) need "$@"; port=$2; shift ;;
    --detector) need "$@"; detector=$2; shift ;;
    --describer) need "$@"; describer=$2; shift ;;
    --no-detection) detection='' ;;
    --no-descriptions) descriptions='' ;;
    --page-updates) page_updates=yes ;;
    --no-page-updates) page_updates=no ;;
    --prepare) prepare=1 ;;
    # Only for update/helper.sh: goes on with an update that was cut off.
    --finish) finish=1 yes=1 ;;
    --yes | -y) yes=1 ;;
    --help | -h) usage; exit 0 ;;
    *) usage >&2; fail "There is no option $1." ;;
  esac
  shift
done
case $port in *[!0-9]*) fail "--port has to be a number." ;; esac
case $login in *[!A-Za-z0-9._@-]*) fail "A login may have letters, digits and . _ @ - only." ;; esac
case $detector$describer in *[!a-z0-9-]*) fail "This is not the name of a model." ;; esac
asked_describer=$describer

# ---------------------------------------------------------------- the computer

# Read as a whole before anything runs: an update replaces this very file, and a
# download may break off in the middle.
main() {
  printf '%s%s%s\n' "$bold" "$APP" "$plain"
  [ "$(uname -s)" = Linux ] || fail "$APP runs on Linux." "On Windows it may work inside WSL 2, but nobody has tried."

  step "Docker"
  if ! command -v docker >/dev/null; then
    say "Docker is missing. Its own installer from https://get.docker.com can add it."
    agree "Install Docker now?" n || fail "Install Docker and run this again." "https://docs.docker.com/engine/install/"
    command -v curl >/dev/null || fail "curl is missing. Install it and run this again."
    installer=$(mktemp)
    curl -fsSL https://get.docker.com -o "$installer"
    as_root sh "$installer"
    rm -f "$installer"
  fi
  docker=(docker)
  if ! docker info >/dev/null 2>&1; then
    # Not everybody belongs to the group docker.
    if [ "$(id -u)" -ne 0 ] && command -v sudo >/dev/null && sudo docker info >/dev/null 2>&1; then
      docker=(sudo docker)
    else
      fail "Docker is installed but does not run." "Try: sudo systemctl start docker"
    fi
  fi
  version=$("${docker[@]}" version --format '{{.Server.Version}}')
  [ "${version%%.*}" -ge 24 ] 2>/dev/null || fail "Docker $version is too old, 24 or newer is needed."
  "${docker[@]}" compose version >/dev/null 2>&1 || fail "Docker Compose is missing." "https://docs.docker.com/compose/install/linux/"
  say "Docker $version"

  # ---------------------------------------------------------------- the files

  # Through a pipe there is no file, and the present directory says nothing.
  here=/nonexistent
  if [ -f "${BASH_SOURCE[0]:-}" ]; then here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd); fi
  if [ ! -f "$here/compose.yaml" ] || [ ! -f "$here/nvr.example.toml" ]; then
    here=${NINELIVES_DIR:-$HOME/ninelives}
    step "Download"
    command -v git >/dev/null || fail "git is missing. Install it and run this again."
    if [ -d "$here/.git" ]; then
      say "$here is there already."
    elif [ -e "$here" ] && [ -n "$(ls -A "$here" 2>/dev/null)" ]; then
      fail "$here is not empty and was not made by this script." "Choose another directory: NINELIVES_DIR=/somewhere"
    else
      git clone --quiet --depth 1 --branch "$BRANCH" "$REPOSITORY" "$here"
      say "Copied to $here"
    fi
  fi
  cd "$here"

  old='' copy=''
  [ -f .env ] && [ -f nvr.toml ] && old=1
  if [ -z "$old" ] && [ -f nvr.toml ]; then
    fail "There is a nvr.toml in $here, but no .env, so this script did not make it." \
      "To keep it, start the containers as docs/by-hand.md describes." \
      "To begin anew, move it away and run this again."
  fi
  if [ -n "$old" ]; then
    # Two at once would take away each other's way back.
    if command -v flock >/dev/null; then
      exec 9>.install.lock
      flock -n 9 || fail "An update is running already." "Wait until it has finished."
    fi
    if [ -n "$finish" ]; then finish_update; exit 0; fi
    step "Update"
    say "$here is installed already. Settings and recordings stay."
    if [ -d .git ] && [ -n "$(git remote)" ] && git symbolic-ref -q HEAD >/dev/null; then
      local before
      before=$(git rev-parse HEAD)
      # What git goes on doing in the background must not hold the lock.
      if timeout --foreground 600 git pull --quiet --ff-only 2>/dev/null 9>&-; then
        say "Version $(git log -1 --format='%h of %cs')"
        if [ "$before" != "$(git rev-parse HEAD)" ]; then exec "$here/install.sh" "${given[@]}"; fi
      else
        note "The newest version could not be fetched. Going on with the one that is here."
      fi
    fi
  fi

  if [ -n "$old" ]; then
    change_settings
  else
    # Never as root inside the containers.
    uid=$(id -u) gid=$(id -g)
    if [ "$uid" -eq 0 ]; then uid=${SUDO_UID:-1000} gid=${SUDO_GID:-1000}; fi
    choose_card
    choose_disk
    offer_copy
    if [ -n "$copy" ]; then use_copy; else choose_login; write_settings; fi
    write_environment
  fi
  build_and_start
}

# ---------------------------------------------------------------- new settings

as_root() {
  if [ "$(id -u)" -eq 0 ]; then "$@"
  elif command -v sudo >/dev/null; then sudo "$@"
  else fail "This needs root and there is no sudo:" "$*"
  fi
}
# The settings may belong to the user of the containers.
mine() { if [ -r nvr.toml.new ] || [ -r nvr.toml ]; then "$@"; else as_root "$@"; fi; }

# Whether something listens on a port of this computer.
taken() { (exec 3<>"/dev/tcp/127.0.0.1/$1") 2>/dev/null; }
free_port() {
  local n=$1
  while taken "$n"; do n=$((n + 1)); done
  echo "$n"
}
# A value for .env, which knows quotes.
quoted() { printf "'%s'" "${1//\'/\\\'}"; }
# env_value FILE NAME, and back
env_value() {
  local value
  [ -f "$1" ] || return 0
  value=$(sed -n "s/^$2=//p" "$1" | tail -n 1)
  value=${value#\'} value=${value%\'}
  printf '%s' "${value//\\\'/\'}"
}
set_env() {
  local rest
  rest=$(grep -v "^$1=" .env || true)
  # If the disk is full, the old one stays.
  printf '%s\n%s=%s\n' "$rest" "$1" "$2" >.env.part && chmod 600 .env.part && mv .env.part .env
}

# An update keeps everything, except for what was asked for or has become possible.
NO_CARD='enabled = false            # there was no suitable graphics card'
change_settings() {
  # Also if the update does not work.
  if [ "$page_updates" = no ]; then
    log=$here/install.log
    offer_updates
    page_updates=''
  fi
  if [ -n "$recordings$login$port" ]; then
    note "--recordings, --user and --port count for a new installation only."
    note "Change these in the web or in $here/nvr.toml and .env."
  fi
  [ -z "$detector" ] || set_env DETECTOR "$detector"
  [ -z "$describer" ] || set_env DESCRIBER "$describer"
  [ -n "$detection" ] || return 0
  local text
  text=$(mine cat nvr.toml)
  case $text in *"$NO_CARD"*) ;; *)
    # The settings of another computer came back to one without a card. Whoever records only
    # on purpose looks the same, so somebody has to be there to decide.
    [ -z "$(env_value .env COMPOSE_PROFILES)" ] && can_ask || return 0
    if printf '%s\n' "$text" | grep -Eq '^[[:space:]]*enabled *= *false'; then return 0; fi
    ;;
  esac
  # Without a word if there is still none.
  nvidia-smi -L >/dev/null 2>&1 || return 0
  choose_card
  [ -n "$profiles" ] || return 0
  agree "Switch detection on?" y || return 0
  text=${text/"$NO_CARD"/enabled = true}
  case $profiles in *describe*)
    case $text in *"[describe]"*) ;; *) text+=$'\n\n[describe]\nserver = "http://127.0.0.1:8081"' ;; esac
    [ -z "$describer" ] || set_env DESCRIBER "$describer"
    ;;
  esac
  mine cp -p nvr.toml nvr.toml.old
  printf '%s\n' "$text" | mine tee nvr.toml >/dev/null
  set_env COMPOSE_PROFILES "$profiles"
}

choose_card() {
  profiles='' memory=0
  step "Graphics card"
  [ -n "$detection" ] || { say "Not used, as you wished."; return 0; }
  if [ "$(uname -m)" != x86_64 ]; then
    say "Detection works on x86-64 only. Everything else works without it."
    return 0
  fi
  local found
  if ! found=$(nvidia-smi --query-gpu=name,driver_version,memory.total --format=csv,noheader,nounits 2>/dev/null | head -n 1) || [ -z "$found" ]; then
    say "No NVIDIA card with a working driver was found."
    note "Cameras are recorded and shown without one. People, cars and animals are not detected."
    note "When there is one, run this again."
    return 0
  fi
  local name driver
  IFS=, read -r name driver memory <<<"$found"
  driver=${driver// /} memory=${memory// /}
  say "$name, $((memory / 1024)) GB, driver $driver"
  if [ "${driver%%.*}" -lt 550 ]; then
    say "The driver is too old for detection, 550 or newer is needed. Going on without it."
    return 0
  fi
  if ! card_works; then
    say "Docker cannot use the card yet. The NVIDIA Container Toolkit is missing or not set up."
    note "Installing it restarts Docker, and with it all containers on this computer."
    if agree "Install the NVIDIA Container Toolkit now?" n; then install_toolkit; fi
    if ! card_works; then
      say "Going on without detection."
      note "https://docs.nvidia.com/datacenter/cloud-native/container-toolkit/latest/install-guide.html"
      return 0
    fi
  fi
  profiles=analyze
  say "People, cars and animals are detected on this card."

  [ -n "$descriptions" ] || return 0
  if [ "$memory" -lt 3900 ]; then
    note "The card has too little memory for a language model as well."
  elif taken 8081; then
    note "Port 8081 is in use, so there will be no descriptions."
  else
    [ -n "$describer" ] || describer=$([ "$memory" -ge 7900 ] && echo medium || echo small)
    say "A language model can describe every event in a sentence and notice wrong detections."
    say "It runs here, takes $([ "$describer" = medium ] && echo 4.3 || echo 2.3) GB of the card and $([ "$describer" = medium ] && echo 3 || echo 2) GB more to download."
    if agree "Use it?" y; then profiles=analyze,describe; fi
  fi
}
card_works() {
  "${docker[@]}" run --rm --gpus all -e NVIDIA_DRIVER_CAPABILITIES=utility debian:trixie-slim nvidia-smi -L >/dev/null 2>&1
}
install_toolkit() {
  local keys=/usr/share/keyrings/nvidia-container-toolkit-keyring.gpg from=https://nvidia.github.io/libnvidia-container list
  if command -v apt-get >/dev/null; then
    as_root apt-get update -qq
    as_root apt-get install -y -qq curl gnupg ca-certificates
    curl -fsSL "$from/gpgkey" | as_root gpg --batch --yes --dearmor -o "$keys"
    list=$(curl -fsSL "$from/stable/deb/nvidia-container-toolkit.list" | sed "s#deb https://#deb [signed-by=$keys] https://#g")
    printf '%s\n' "$list" | as_root tee /etc/apt/sources.list.d/nvidia-container-toolkit.list >/dev/null
    as_root apt-get update -qq
    as_root apt-get install -y -qq nvidia-container-toolkit
  elif command -v dnf >/dev/null; then
    curl -fsSL "$from/stable/rpm/nvidia-container-toolkit.repo" | as_root tee /etc/yum.repos.d/nvidia-container-toolkit.repo >/dev/null
    as_root dnf install -y nvidia-container-toolkit
  else
    say "This works by itself on Debian, Ubuntu and Fedora only."
    return 0
  fi
  as_root nvidia-ctk runtime configure --runtime=docker
  as_root systemctl restart docker || as_root service docker restart
  local i
  for i in 1 2 3 4 5 6 7 8 9 10; do "${docker[@]}" info >/dev/null 2>&1 && break; sleep "$i"; done
}

# Free space of the disk with a directory that may not exist yet, in GB.
free_gb() {
  local dir=$1
  while [ ! -d "$dir" ]; do dir=$(dirname "$dir"); done
  # One disk that does not answer must not end everything.
  { df -Pk "$dir" 2>/dev/null || true; } | awk 'NR == 2 { found = 1; print int($4 / 1048576) } END { if (!found) print 0 }'
}
read_only() {
  local dir=${1// /\\040}
  awk -v dir="${dir//\\/\\\\}" '$2 == dir { state = $4 } END { exit state !~ /(^|,)ro(,|$)/ }' /proc/self/mounts
}
# Whether a recorder writes there at this moment. When in doubt, it does.
in_use() { [ -e "$1/recordings/.recorder.lock" ] && ! flock -n "$1/recordings/.recorder.lock" true 2>/dev/null; }
# Whether a directory for recordings belongs to this installation or is still empty.
ours() {
  local mark
  [ -n "$(ls -A "$1" 2>/dev/null)" ] || return 0
  # Left by an installation before this one, whose own disk is gone. Or by another one that is
  # only stopped, so somebody has to be there to decide.
  if [ ! -f data/recordings-disk ] && [ -f "$1/recordings/.backup/nvr.toml" ] && can_ask && ! in_use "$1"; then return 0; fi
  # Prepared, but the installation was not finished.
  [ -n "$(find "$1" -mindepth 1 ! -path "$1/recordings" ! -path "$1/exports" -print -quit 2>/dev/null)" ] || return 0
  mark=$(cat data/recordings-disk 2>/dev/null) || return 1
  [ -n "$mark" ] && [ "$mark" = "$(cat "$1/recordings/.recordings-disk" 2>/dev/null)" ]
}
# A directory for recordings with a copy of settings that nobody uses, on any disk.
find_copy() {
  { df -Pk -x tmpfs -x devtmpfs -x overlay -x squashfs -x efivarfs 2>/dev/null || true; } |
    awk 'NR > 1 { $1 = $2 = $3 = $4 = $5 = ""; sub(/^ +/, ""); print }' |
    while IFS= read -r dir; do
      for dir in "${dir%/}" "${dir%/}"/*; do
        [ -f "$dir/recordings/.backup/nvr.toml" ] && [ -r "$dir/recordings/.backup/nvr.toml" ] || continue
        if ! in_use "$dir" && ! read_only "$dir"; then printf '%s\n' "$dir"; fi
      done
    done | sed -n 1p
}
choose_disk() {
  step "Recordings"
  if [ -z "$recordings" ]; then
    # Real disks, the one with the most space first.
    local best
    best=$({ df -Pk -x tmpfs -x devtmpfs -x overlay -x squashfs -x efivarfs 2>/dev/null || true; } |
      awk 'NR > 1 && $6 !~ /^\/(boot|snap|sys|proc|run|var\/lib\/docker)/ { size = $4; $1 = $2 = $3 = $4 = $5 = ""; sub(/^ +/, ""); print size "\t" $0 }' |
      sort -rn | cut -f 2 | while IFS= read -r dir; do read_only "$dir" || printf '%s\n' "$dir"; done | sed -n 1p)
    if [ -z "$best" ] || [ "$best" = / ] || [ "$(df -P "$best" | tail -n 1)" = "$(df -P "$here" | tail -n 1)" ]; then
      best=$here
    else
      # Something may be there already, perhaps another installation.
      local base=${best%/}/ninelives n=2
      best=$base
      while ! ours "$best"; do best=$base-$n n=$((n + 1)); done
    fi
    # Whoever has replaced a broken disk looks for what was there before.
    local copy before
    if can_ask; then
      copy=$(find_copy)
      if [ -n "$copy" ]; then
        best=$copy
        say "There are recordings and settings of an installation before this one in $best."
      fi
    fi
    # What was chosen before something broke off.
    before=$(env_value .env.new NVR_RECORDINGS)
    [ -z "$before" ] || best=${before%/recordings}
    say "A 4K camera needs about 80 GB a day. When the disk is full, the oldest recordings go."
    ask "Where should they be kept? ($(free_gb "$best") GB free there)" "$best"
    recordings=$answer
  fi
  recordings=${recordings/#\~\//$HOME/}
  recordings=${recordings%/}
  case $recordings in /*) ;; *) recordings=$here/$recordings ;; esac
  # Exports are kept for good and need the large disk as well.
  exports=$recordings/exports
  recordings=$recordings/recordings
  local dir
  for dir in "$recordings" "$exports"; do
    # It would look empty, and the recorder could not use it.
    if [ -d "$dir" ] && [ ! -r "$dir" ]; then
      fail "$dir belongs to $(stat -c %U "$dir") and cannot be read." \
        "Run this as that user, or give it to the one who runs this:" "sudo chown -R $uid:$gid $(quoted "${dir%/*}")"
    fi
    if ! mkdir -p "$dir" 2>/dev/null; then as_root mkdir -p "$dir"; fi
    # Only a new and empty directory changes its owner.
    if [ -z "$(ls -A "$dir" 2>/dev/null)" ] && [ "$(stat -c %u "$dir")" != "$uid" ]; then as_root chown "$uid:$gid" "$dir"; fi
    # Other users of the computer have not logged in to the web.
    if [ -z "$(ls -A "$dir" 2>/dev/null)" ]; then chmod 700 "$dir" 2>/dev/null || as_root chmod 700 "$dir"; fi
  done
  local space
  space=$(free_gb "$recordings")
  # A disk with recordings is always almost full.
  if [ "$space" -lt 5 ] && [ ! -e "$recordings/.recordings-disk" ] && [ ! -e "$recordings/.backup/nvr.toml" ]; then
    fail "There are only $space GB free at $recordings."
  fi
  # A tenth of a small disk, 50 GB of a large one.
  keep_free=$((space / 10 < 50 ? (space / 10 > 1 ? space / 10 : 1) : 50))
  say "$recordings, $space GB free"
}

# The program keeps a copy of its settings beside the recordings, for when the disk of the
# system breaks. Other people of this computer cannot see whether there is one.
offer_copy() {
  copy=$recordings/.backup
  if [ ! -f "$copy/nvr.toml" ]; then copy=''; return 0; fi
  if in_use "${recordings%/recordings}"; then
    fail "Another installation records to $recordings." "Choose another directory, or stop that one first."
  fi
  step "Settings from before"
  local made=$copy/complete
  [ -f "$made" ] || made=$copy/nvr.toml
  say "This disk has a copy of the settings of an installation before this one, from $(date -r "$made" '+%-d %B %Y, %H:%M')."
  say "Cameras, zones, names, accounts and events would be as they were then."
  if agree "Use it?" y; then return 0; fi
  # Brought back before, but the installation was not finished.
  if same_as_copy; then put_aside; fi
  copy=''
  say "It stays on the disk, and this installation begins anew."
}
# Whether the data here is that of the copy.
same_as_copy() { [ -s data/backup-id ] && cmp -s data/backup-id "$copy/backup-id"; }
put_aside() {
  local aside
  aside=data.before-$(date +%Y%m%d-%H%M%S)
  mv data "$aside"
  say "What was in $here/data is now in $here/$aside."
}
# Only one line of a file with settings: has_key FILE NAME
has_key() { grep -Eq "^[[:space:]]*$2[[:space:]]*=" "$1"; }
listens_on() { sed -nE "s/^[[:space:]]*listen[[:space:]]*=[[:space:]]*[\"']([^\"']*)[\"'].*/\1/p" "$1" | head -n 1; }
use_copy() {
  umask 077
  if [ -n "$login" ]; then note "--user is not used: whoever could log in before can do so again."; fi
  # Nobody new, so there is no password to fill in.
  login=''
  local file name
  if [ ! -e data/.unfinished ] && same_as_copy; then
    say "What is in $here/data belongs to it and is newer, so it stays."
  else
    if [ -n "$(ls -A data 2>/dev/null)" ]; then put_aside; fi
    mkdir -p data
    : >data/.unfinished
    for file in "$copy"/*; do
      name=${file##*/}
      case $name in *.part | *.before.db | complete | nvr.toml) continue ;; esac
      cp "$file" "data/$name"
    done
    rm data/.unfinished
  fi
  cp "$copy/nvr.toml" nvr.toml.new
  # The models that somebody has chosen, unless others are asked for now.
  name=$(env_value data/models.env DETECTOR)
  case $name in *[!a-z0-9-]*) name='' ;; esac
  [ -n "$detector" ] || detector=$name
  name=$(env_value data/models.env DESCRIBER)
  # The large one does not fit on every card.
  if [ -z "$asked_describer" ] && { [ "$name" = small ] || { [ "$name" = medium ] && [ "$memory" -ge 7900 ]; }; }; then describer=$name; fi

  # Where the containers find everything, whatever it was before.
  for name in recordings data exports; do
    sed -Ei "/^[[:space:]]*\\[storage\\]/,/^[[:space:]]*\\[[^s]/s|^[[:space:]]*${name}[[:space:]]*=.*|$name = \"/$name\"|" nvr.toml.new
  done
  local listen before relay
  if [ -z "$(listens_on nvr.toml.new)" ]; then
    # What counts if nothing is said.
    if grep -Eq '^[[:space:]]*\[api\]' nvr.toml.new; then
      sed -Ei 's/^[[:space:]]*\[api\].*/&\nlisten = "127.0.0.1:8080"/' nvr.toml.new
    else
      printf '\n[api]\nlisten = "127.0.0.1:8080"\n' >>nvr.toml.new
    fi
  fi
  listen=$(listens_on nvr.toml.new)
  before=${listen##*:}
  if [ -n "$port" ]; then
    taken "$port" && fail "Port $port is in use."
  else
    port=$(free_port "${before:-8080}")
    [ "$port" = "${before:-8080}" ] || say "Port $before is in use, so the web gets $port."
  fi
  sed -Ei "s/^[[:space:]]*listen[[:space:]]*=.*/listen = \"${listen%:*}:$port\"/" nvr.toml.new
  relay=$(free_port 1984)
  sed -Ei "/^[[:space:]]*go2rtc[[:space:]]*=[[:space:]]*[\"']http:\/\/(127\.0\.0\.1|localhost):/d" nvr.toml.new
  if [ "$relay" != 1984 ] && ! has_key nvr.toml.new go2rtc; then
    sed -i "s/^listen = .*/&\ngo2rtc = \"http:\/\/127.0.0.1:$relay\"/" nvr.toml.new
  fi
  if [ "$uid" != "$(id -u)" ]; then as_root chown -R "$uid:$gid" data nvr.toml.new; fi
  say "The settings are back. The recordings that are there can be watched again."
}

choose_login() {
  step "Login"
  password=${NINELIVES_PASSWORD:-}
  if [ -z "$login" ] && can_ask; then
    say "With a login, phones and other computers in your network can open the web, too."
    ask "Name, or nothing to let only this computer in" ""
    login=$answer
    case $login in *[!A-Za-z0-9._@-]*) fail "A login may have letters, digits and . _ @ - only." ;; esac
  fi
  if [ -n "$login" ] && [ -z "$password" ]; then
    can_ask || fail "--user needs a password in NINELIVES_PASSWORD."
    local again=''
    while :; do
      read -r -s -p "  Password, at least 8 characters: " password </dev/tty; echo
      [ "${#password}" -ge 8 ] || { say "This is too short."; continue; }
      read -r -s -p "  Once more: " again </dev/tty; echo
      [ "$password" = "$again" ] && break
      say "They differ."
    done
  fi
  [ -z "$login" ] || [ "${#password}" -ge 8 ] || fail "The password needs at least 8 characters."
  if [ -n "$port" ]; then
    taken "$port" && fail "Port $port is in use."
  else
    port=$(free_port 8080)
    [ "$port" = 8080 ] || say "Port 8080 is in use, so the web gets $port."
  fi
  say "$([ -n "$login" ] && echo "$login gets in from everywhere in your network." || echo "Only this computer gets in, without a login.")"
}

write_settings() {
  umask 077
  local host=127.0.0.1 relay
  [ -n "$login" ] && host=0.0.0.0
  relay=$(free_port 1984)
  mkdir -p data
  if [ "$(stat -c %u data)" != "$uid" ]; then as_root chown "$uid:$gid" data; fi
  {
    echo "# Written by install.sh. The web changes most settings, and nvr.example.toml"
    echo "# explains all of them. Contains a login: only its owner may read this file."
    echo
    echo "[storage]"
    echo 'recordings = "/recordings"'
    echo 'data = "/data"'
    echo 'exports = "/exports"'
    echo "min_free_gb = $keep_free"
    echo
    echo "[api]"
    echo "listen = \"$host:$port\""
    [ "$relay" = 1984 ] || echo "go2rtc = \"http://127.0.0.1:$relay\""
    if [ -n "$login" ]; then
      echo
      echo "[[api.user]]"
      echo "name = \"$login\""
      echo "password_hash = \"@HASH@\""
    fi
    echo
    echo "[detect]"
    if [ -n "$profiles" ]; then :
    elif [ -n "$detection" ]; then echo "$NO_CARD"
    else echo "enabled = false            # as it was asked for"
    fi
    case $profiles in *describe*)
      echo
      echo "[describe]"
      echo 'server = "http://127.0.0.1:8081"'
      ;;
    esac
  } >nvr.toml.new
  [ "$uid" = "$(id -u)" ] || as_root chown "$uid:$gid" nvr.toml.new
}
write_environment() {
  umask 077
  {
    echo "# Written by install.sh."
    echo "NVR_RECORDINGS=$(quoted "$recordings")"
    echo "NVR_EXPORTS=$(quoted "$exports")"
    echo "NVR_UID=$uid"
    echo "NVR_GID=$gid"
    echo "COMPOSE_PROFILES=$profiles"
    [ -z "$detector" ] || echo "DETECTOR=$detector"
    [ -z "$describer" ] || echo "DESCRIBER=$describer"
  } >.env.new
}

# The models are chosen in .env. Beside the data they get into the copy of the settings.
remember_models() {
  local text
  text=$(printf 'DETECTOR=%s\nDESCRIBER=%s' "$(env_value .env DETECTOR)" "$(env_value .env DESCRIBER)")
  # The web can write to the data, too, and could leave a link there to anything on this
  # computer. In a container it leads nowhere. It is worth no failure.
  # shellcheck disable=SC2016
  "${compose[@]}" run --rm --no-deps -T --entrypoint timeout record 20 sh -c '
    umask 077
    if [ -f "$1" ] && [ "$0" = "$(cat "$1")" ]; then exit; fi
    new=$(mktemp "$1.XXXXXX") && printf "%s\n" "$0" >"$new" && mv -fT "$new" "$1"
  ' "$text" /data/models.env </dev/null >>"$log" 2>&1 || true
}

# ---------------------------------------------------------------- updates from the page

UNIT=ninelives-update
which_systemd() {
  if [ "$(id -u)" -eq 0 ]; then
    systemd=(systemctl) units=/etc/systemd/system target=multi-user.target after="After=docker.service"
  else
    # systemd starts programs of root without HOME, so it is asked for only here.
    systemd=(systemctl --user) units=${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user target=default.target after=''
  fi
}
# Whether what systemd has is for this installation.
unit_is_ours() { grep -qF "\"${here//%/%%}/update/" "$units/$UNIT.service" 2>/dev/null; }
# Whether systemd can run something for this user, also while nobody is logged in.
systemd_can() {
  if ! command -v systemctl >/dev/null || ! "${systemd[@]}" show-environment >/dev/null 2>&1; then
    why="systemd does not run here."
  # Nobody is there to enter a password.
  elif [ "${docker[0]}" != docker ]; then
    why="$(id -un) may use Docker only with sudo."
  elif ! env -u SUDO_UID git rev-parse --quiet --verify '@{upstream}' >/dev/null 2>&1; then
    why="$here is no copy that git can bring up to date."
  elif [[ $here == *[\"\\]* ]]; then
    why="The name of $here is too unusual."
  elif "${systemd[@]}" is-enabled --quiet "$UNIT.path" 2>/dev/null && ! unit_is_ours; then
    why="Another installation of this user does that already."
  # Whoever has just joined the group docker may use it here, but systemd still knows the old groups.
  elif [ "$(id -u)" -ne 0 ] && ! timeout 60 systemd-run --user --wait --quiet "$(command -v docker)" info >/dev/null 2>&1; then
    why="systemd may not use Docker for $(id -un) yet. Restart the computer and run this again."
  else
    return 0
  fi
  return 1
}
unit() {
  local file=$units/$UNIT.$1
  # Written only if it differs, because this may be running from it.
  [ "$2" = "$(cat "$file" 2>/dev/null)" ] || printf '%s\n' "$2" >"$file"
}
# Otherwise the helper would run only while somebody is logged in.
stay_awake() {
  [ "$(loginctl show-user "$(id -un)" --property=Linger --value 2>/dev/null)" != yes ] || return 0
  loginctl enable-linger >>"$log" 2>&1 || { can_ask && as_root loginctl enable-linger "$(id -un)"; }
}
allow_updates() {
  local place=${here//%/%%} data
  data=$(env_value .env NVR_DATA)
  data=${data:-./data}
  case $data in /*) ;; *) data=$here/${data#./} ;; esac
  data=${data//%/%%}
  mkdir -p "$units" || return 1
  unit service "# Written by install.sh.
[Unit]
Description=Looks for a new version of $APP, or updates it if its page asks for that
# A request that cannot be removed must not end it for ever.
StartLimitIntervalSec=0
$after
[Service]
Type=oneshot
# Nobody is there to end what hangs.
TimeoutStartSec=6h
ExecStart=/usr/bin/env bash \"$place/update/helper.sh\"
# The helper hands it on to install.sh, which goes back.
KillMode=mixed
TimeoutStopSec=5min" || return 1
  unit path "# Written by install.sh.
[Unit]
Description=Waits until the page of $APP asks for an update
[Path]
PathExists=$data/update-start
PathExists=$data/update-look
[Install]
WantedBy=$target" || return 1
  unit timer "# Written by install.sh.
[Unit]
Description=Looks for a new version of $APP once a day
[Timer]
OnStartupSec=1min
OnCalendar=daily
RandomizedDelaySec=6h
Persistent=true
[Install]
WantedBy=timers.target" || return 1
  if [ "$(id -u)" -ne 0 ]; then stay_awake || return 1; fi
  "${systemd[@]}" daemon-reload >>"$log" 2>&1 || return 1
  "${systemd[@]}" enable --now "$UNIT.path" "$UNIT.timer" >>"$log" 2>&1 || return 1
  # The page knows by its first answer that it is there.
  [ -n "${NINELIVES_TOLD:-}" ] || "${systemd[@]}" start --no-block "$UNIT.service" >>"$log" 2>&1
}
# The files stay, but systemd does not use them any more. If it cannot be told, the helper
# still wakes up and sees in .env that it may not do anything.
forbid_updates() {
  if unit_is_ours && ! "${systemd[@]}" disable --now "$UNIT.path" "$UNIT.timer" >>"$log" 2>&1; then
    note "systemd cannot be reached, so a script still runs once a day. It does nothing."
  fi
  # Without this file the page does not offer it.
  if [ -f update/state ]; then mv -f update/state update/state.old; fi
}
# Asked once, .env remembers the answer. Whatever goes wrong here, the installation works.
offer_updates() {
  local wanted before why=''
  before=$(env_value .env NVR_PAGE_UPDATES)
  wanted=${page_updates:-$before}
  [ -n "$wanted" ] || can_ask || return 0
  which_systemd
  # Whether it can be switched on does not matter for switching it off.
  if [ "$wanted" != no ] && ! systemd_can; then
    [ "$wanted" != yes ] || note "The page cannot start updates. $why"
    return 0
  fi
  if [ -z "$wanted" ]; then
    step "Updates"
    say "The page can tell when there is a new version, and start the update with a button."
    say "For that, systemd runs a small script here. It asks once a day where this came from."
    if agree "Allow it?" y; then wanted=yes; else wanted=no; fi
  fi
  # First, because the helper looks there.
  [ "$wanted" = "$before" ] || set_env NVR_PAGE_UPDATES "$wanted"
  if [ "$wanted" = no ]; then
    [ "$before/$page_updates" = no/ ] || forbid_updates
  elif ! allow_updates; then
    note "The page cannot start updates. The messages are in $log"
  fi
}

# ---------------------------------------------------------------- build and start

# Whether the web answers.
answers() {
  local line=''
  taken "$1" || return 1
  exec 3<>"/dev/tcp/127.0.0.1/$1"
  printf 'GET /api/session HTTP/1.0\r\nHost: localhost:%s\r\n\r\n' "$1" >&3
  read -r -t 5 line <&3 || true
  exec 3>&-
  case $line in *" 200 "*) return 0 ;; *) return 1 ;; esac
}

# The images that belong to this installation, as far as they exist.
images() {
  local name
  for name in $("${compose[@]}" --env-file "$environment" config --images 2>/dev/null | sort -u); do
    "${docker[@]}" image inspect -f '{{.Id}}' "$name" 2>/dev/null || true
  done
}

# With its older way to store images, Docker keeps what an update has replaced, up to 4 GB
# each time, until the disk is full.
remove_replaced() {
  local image names present
  present=$(images)
  [ -n "$present" ] || return 0
  for image in $1; do
    case $present in *"$image"*) continue ;; esac
    # Somebody may have given it a name to be able to go back.
    names=$("${docker[@]}" image inspect -f '{{join .RepoTags " "}}' "$image" 2>/dev/null) || continue
    [ -z "$names" ] || continue
    # It refuses if a container still uses it.
    "${docker[@]}" image rm "$image" >>"$log" 2>&1 || true
  done
}

# What Docker knows about the container of the recorder.
of_recorder() {
  local container
  for container in $("${compose[@]}" ps -aq record 2>>"$log"); do
    # Commands that somebody ran once are listed as well.
    [ "$("${docker[@]}" inspect -f '{{index .Config.Labels "com.docker.compose.oneoff"}}' "$container" 2>/dev/null)" = False ] || continue
    "${docker[@]}" inspect -f "$1" "$container" 2>/dev/null || true
    return 0
  done
}
# How many cameras are being recorded. Fails if the recorder does not run. Versions
# before 0.3 cannot tell ("silent"), so there it has to run for a while.
recorded() {
  local line
  if [ -n "$silent" ]; then
    [ "$((SECONDS - started))" -ge 10 ] && [ "$(of_recorder '{{.State.Running}}')" = true ] &&
      [ "$(of_recorder '{{.RestartCount}}')" = "$restarts" ] || return 1
    printf '%s' "$was"
    return
  fi
  line=$("${compose[@]}" --env-file .env run --rm --no-deps -T record status "$@" </dev/null 2>>"$log") || return 1
  printf '%s' "${line%% *}"
}
web_port() {
  listen=$(listens_on <(mine cat nvr.toml))
  port=${listen##*:}
  port=${port:-8080}
}

# Gives the version that runs now a name, so that it is still there after building.
keep_version() {
  local service container name
  previous=()
  for service in record analyze describe; do
    container=$("${compose[@]}" --env-file .env ps -q "$service" 2>/dev/null | head -n 1) || true
    [ -n "$container" ] || continue
    name=$("${docker[@]}" inspect -f '{{.Config.Image}}' "$container")
    case $name in *:local) ;; *) continue ;; esac
    "${docker[@]}" tag "$("${docker[@]}" inspect -f '{{.Image}}' "$container")" "${name%:*}:before-update" 2>>"$log" || continue
    previous+=("$name")
  done
}
# Nothing was started yet, so the version from before runs. A later start has to find it, too.
stay_with_it() {
  local name built
  [ "${#previous[@]}" -gt 0 ] || return 0
  built=$(images)
  for name in "${previous[@]}"; do "${docker[@]}" tag "${name%:*}:before-update" "$name" >>"$log" 2>&1 || true; done
  forget_version
  remove_replaced "$built"
}
forget_version() {
  local name
  for name in "${previous[@]}"; do "${docker[@]}" image rm "${name%:*}:before-update" >>"$log" 2>&1 || true; done
}

# If the power fails from here on, this tells the helper how to go on.
WAY_BACK=.way-back
note_way_back() {
  printf '%s=%s\n' begun "$begun" build "$build" was "$was" silent "$silent" previous "${previous[*]}" \
    replaced "${replaced//$'\n'/ }" new "${new//$'\n'/ }" >"$WAY_BACK"
  sync "$WAY_BACK" 2>/dev/null || true
}
# Looks whether the new version records after all, and otherwise goes back.
finish_update() {
  log=$here/install.log environment=.env compose=("${docker[@]}" compose)
  [ -f "$WAY_BACK" ] || return 0
  begun=$(env_value "$WAY_BACK" begun) build=$(env_value "$WAY_BACK" build)
  was=$(env_value "$WAY_BACK" was) silent=$(env_value "$WAY_BACK" silent)
  replaced=$(env_value "$WAY_BACK" replaced) new=$(env_value "$WAY_BACK" new)
  read -r -a previous <<<"$(env_value "$WAY_BACK" previous)"
  # What was recorded and named for days is worth more than the way back.
  if [ "${#previous[@]}" -eq 0 ] || [ "$(($(date +%s) - ${begun:-0}))" -gt 86400 ]; then
    rm -f "$WAY_BACK"
    return 0
  fi
  step "Finishing the update"
  web_port
  trap 'problem="This was interrupted."; go_back' INT HUP TERM
  start || go_back
  keep_new
}
# The new version does what it should.
keep_new() {
  trap - INT HUP TERM
  rm -f "$WAY_BACK"
  forget_version
  remove_replaced "$replaced"
}

# Starts everything and waits until it does what it did before. Otherwise "problem" says
# what is missing.
start() {
  local since now end latest
  problem="The containers could not be started."
  "${compose[@]}" up -d --remove-orphans >>"$log" 2>&1 || return 1
  started=$SECONDS
  restarts=$(of_recorder '{{.RestartCount}}')
  restarts=${restarts:-0}
  # The recorder from before may have said something in this very second.
  since=$(($(date +%s) + 1))
  end=$((SECONDS + 90)) latest=$((SECONDS + 900))
  while [ "$SECONDS" -lt "$end" ]; do
    if ! answers "$port"; then
      problem="The web does not answer on port $port."
    elif ! now=$(recorded --since "$since"); then
      problem="The recorder does not run."
      # Nothing is recorded meanwhile, so what ends again and again gets no more time.
      now=$(of_recorder '{{.RestartCount}}')
      [ "$((${now:-0} - restarts))" -lt 4 ] || return 1
      # It records already, but tells only after its database is copied.
      if [ "$SECONDS" -lt "$latest" ] && mine test -e data/recorder.before-update.part; then end=$((SECONDS + 90)); fi
    elif [ "$was" -gt 0 ] && [ "$now" -eq 0 ]; then
      problem="No camera is being recorded, and before it were $was."
    else
      return 0
    fi
    sleep 1
  done
  return 1
}

# A recorder that does not record is worse than an old one.
go_back() {
  local why=$problem name
  # Nothing may end this halfway, because then nothing would be recorded at all.
  set +e
  trap - ERR
  trap '' INT HUP TERM PIPE
  # Docker listens to Ctrl-C even so, therefore the terminal must not send it.
  trap '{ stty isig </dev/tty; } 2>/dev/null' EXIT
  { stty -isig </dev/tty; } 2>/dev/null
  step "Going back"
  say "$why The version from before the update is started again."
  "${compose[@]}" logs --no-color --tail 40 record api >>"$log" 2>&1 || true
  "${compose[@]}" stop >>"$log" 2>&1 || true
  for name in "${previous[@]}"; do "${docker[@]}" tag "${name%:*}:before-update" "$name" >>"$log" 2>&1; done
  # It cannot use databases that the new version has changed. That one has left copies.
  # shellcheck disable=SC2016
  "${compose[@]}" run --rm --no-deps -T --entrypoint sh record -c '
    rm -f /data/*.before-update.part
    find /data -maxdepth 1 -name "*.before-update.db" -newermt "@$0" | while IFS= read -r copy; do
      to=${copy%.before-update.db}.db
      rm -f "$to-wal" "$to-shm"
      mv "$copy" "$to"
    done' "$begun" </dev/null >>"$log" 2>&1 || true
  set_env NVR_BUILD "$build"
  "${compose[@]}" run --rm --no-deps -T record status --help </dev/null >>"$log" 2>&1 || silent=1
  # First what matters most. The rest may fail for reasons of its own.
  "${compose[@]}" up -d --no-deps record >>"$log" 2>&1
  start || fail "Neither the new version nor the one before works." "$why" "$problem" "All messages are in $log"
  rm -f "$WAY_BACK"
  forget_version
  remove_replaced "$new"
  fail "The update did not work, so the version from before it runs again." "$why" "All messages are in $log" \
    "Please tell: https://github.com/xstor1/nineLivesNVR/issues"
}

build_and_start() {
  compose=("${docker[@]}" compose)
  if [ -n "$prepare" ]; then
    step "Prepared"
    say "Nothing was built or started."
    [ -n "$old" ] || say "The settings are in $here/nvr.toml.new and $here/.env.new"
    exit 0
  fi

  step "Building"
  [ -n "$old" ] || say "This downloads and compiles everything, which takes a while the first time."
  log=$here/install.log
  environment=.env
  [ -n "$old" ] || environment=.env.new
  : >"$log"
  replaced=$(images)
  previous=()
  if [ -n "$old" ]; then
    keep_version
    trap 'stay_with_it; fail "This was interrupted." "Nothing was changed."' INT HUP TERM
  fi
  if [ -t 1 ]; then
    "${compose[@]}" --env-file "$environment" build ||
      { stay_with_it; fail "Building failed." "Run this again: what is finished is not done twice."; }
  else
    "${compose[@]}" --env-file "$environment" build >>"$log" 2>&1 ||
      { tail -n 30 "$log" >&2; stay_with_it; fail "Building failed." "All messages are in $log"; }
  fi

  if [ -z "$old" ]; then
    if [ -n "$login" ]; then
      hash=$(printf '%s\n' "$password" | "${docker[@]}" run --rm -i --network none nvr:local hash-password)
      unset password
      text=$(mine cat nvr.toml.new)
      printf '%s\n' "${text/@HASH@/$hash}" | mine tee nvr.toml.new >/dev/null
    fi
    mv nvr.toml.new nvr.toml
    mv .env.new .env
    environment=.env
  fi

  remember_models
  web_port
  was=0 back='' silent='' new=$(images)
  # Only to something that worked.
  if [[ " ${previous[*]} " == *" nvr:local "* ]] && answers "$port" && was=$(recorded); then back=1; else was=0; fi

  step "Starting"
  if ! "${compose[@]}" run --rm --no-deps -T record check >>"$log" 2>&1; then
    tail -n 5 "$log" >&2
    [ -n "$old" ] || fail "There is a mistake in nvr.toml."
    stay_with_it
    fail "The new version does not accept the settings." "The one from before goes on. What is wrong is in $log"
  fi
  begun=$(date +%s) build=$(env_value .env NVR_BUILD)
  rm -f "$WAY_BACK"
  trap - INT HUP TERM
  if [ -n "$back" ]; then
    trap 'problem="This was interrupted."; go_back' INT HUP TERM
    note_way_back
  fi
  # The page shows it as the version.
  if [ -d .git ]; then set_env NVR_BUILD "$(git log -1 --format=%h)"; fi
  if ! start; then
    [ -z "$back" ] || go_back
    tail -n 20 "$log" >&2
    "${compose[@]}" ps >&2
    fail "$problem" "See: cd $here && docker compose logs" "All messages are in $log"
  fi
  keep_new
  offer_updates || true

  step "$APP is running"
  say "http://localhost:$port"
  case $listen in 0.0.0.0:*)
    address=$(ip -4 route get 1.1.1.1 2>/dev/null | sed -n 's/.* src \([0-9.]*\).*/\1/p' | head -n 1)
    [ -z "$address" ] || say "http://$address:$port from other devices"
    ;;
  esac
  [ -n "$old$copy" ] || say "Open it and add your cameras on the page Camera setup. It can take them over from Frigate."
  note "Run this script again to update. Stop everything: cd $here && docker compose down"
}

main
exit 0
