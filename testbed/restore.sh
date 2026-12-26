#!/usr/bin/env bash
# Tries how install.sh brings settings back from the copy beside the recordings: parts of
# the script with made-up directories, without Docker, a card or root. Linux only.
#
# What `part` sets and replaces is used by install.sh, which shellcheck cannot see here.
# shellcheck disable=SC2030,SC2031,SC2034,SC2329
set -Eeuo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
# Everything but the call at the end.
sed '/^main$/,$d' "$root/install.sh" >"$work/parts.sh"

wrong() { echo "WRONG in \"$case\": $*" >&2; exit 1; }
same() { [ "$1" = "$2" ] || wrong "\"$1\" instead of \"$2\""; }

# A disk with recordings of an installation, and an empty place for a new one.
place() {
  case=$1
  here=$work/new disk=$work/disk/cameras
  rm -rf "$work/disk" "$here"
  mkdir -p "$disk/recordings/.backup" "$disk/exports" "$here"
  cd "$here"
  copy=$disk/recordings/.backup
  printf 'one' >"$copy/backup-id"
  printf 'old names' >"$copy/known.db"
  printf 'x' >"$copy/known.before.db"
  printf 'DETECTOR=rfdetr-m\nDESCRIBER=medium\n' >"$copy/models.env"
  : >"$copy/complete"
  printf '[storage]\nrecordings = "/recordings"\ndata = "/data"\nexports = "/exports"\n\n[api]\nlisten = "0.0.0.0:8080"\n' >"$copy/nvr.toml"
}
# Runs a part of install.sh in $here. ANSWER is what somebody says, BUSY a list of ports.
part() {
  (
    run=("$@")
    # shellcheck disable=SC2086
    set -- ${OPTIONS:-}
    # shellcheck source=/dev/null
    . "$work/parts.sh"
    can_ask() { [ -n "${ANSWER:-}" ]; }
    agree() { echo "$1" >>"$work/questions"; [ "${ANSWER:-$2}" = y ]; }
    ask() { answer=$2; }
    taken() { case " ${BUSY:-} " in *" $1 "*) return 0 ;; *) return 1 ;; esac; }
    free_gb() { echo "${FREE:-500}"; }
    df() { printf 'Filesystem 1K Used Available Use%% Mounted\n/dev/x 9 9 9 9%% %s\n' "$work/disk"; }
    nvidia-smi() { [ -n "${CARD:-}" ] || return 1; echo "RTX, 550.1, $CARD"; }
    card_works() { true; }
    uid=$(id -u) gid=$(id -g) profiles=${PROFILES-analyze} memory=${CARD:-0} copy=''
    recordings=${RECORDINGS:-} compose=(in_container) log=$work/log
    "${run[@]}"
  ) >"$work/output" 2>&1 || { cat "$work/output" >&2; return 1; }
}
# What runs in the container, with the data of $here.
in_container() { while [ "$1" != sh ]; do shift; done; "${@:1:$#-1}" data/models.env; }
restore() { choose_disk; offer_copy; if [ -n "$copy" ]; then use_copy; else echo anew; fi; write_environment; }
line() { grep -E "^$1 *=" "$here/nvr.toml.new" || true; }

place "a new disk for the system"
ANSWER=y CARD=8192 part restore
grep -q "NVR_RECORDINGS='$disk/recordings'" .env.new || wrong "it did not find the disk"
same "$(cat data/known.db)" "old names"
for name in known.before.db complete .unfinished; do
  [ ! -e "data/$name" ] || wrong "$name was brought back"
done
grep -q '^DETECTOR=rfdetr-m$' .env.new || wrong "another model to detect with"
grep -q '^DESCRIBER=medium$' .env.new || wrong "another model to describe with"
same "$(stat -c %a nvr.toml.new .env.new data/known.db | sort -u)" 600

place "a smaller card and other wishes"
ANSWER=y CARD=6144 OPTIONS="--detector dfine-s" part restore
grep -q '^DETECTOR=dfine-s$' .env.new || wrong "not the model that was asked for"
if grep -q '^DESCRIBER=medium$' .env.new; then wrong "the model is too large for the card"; fi

place "only nvr.toml is lost"
mkdir data && printf 'one' >data/backup-id && printf 'new names' >data/known.db
ANSWER=y part restore
same "$(cat data/known.db)" "new names"
[ -s nvr.toml.new ] || wrong "no settings"

place "it was interrupted while it copied"
mkdir data && printf 'one' >data/backup-id && printf 'half' >data/known.db && : >data/.unfinished
ANSWER=y part restore
same "$(cat data/known.db)" "old names"
same "$(cat data.before-*/known.db)" half

place "the data belong to something else"
mkdir data && printf 'two' >data/backup-id && printf 'other names' >data/known.db && : >data/known.db-wal
ANSWER=y part restore
same "$(cat data/known.db)" "old names"
[ ! -e data/known.db-wal ] || wrong "changes of another database"
same "$(cat data.before-*/known.db)" "other names"

place "yes at first, then no"
ANSWER=y part restore
rm -f nvr.toml.new .env.new
ANSWER=n part restore
[ ! -e data/known.db ] || wrong "two installations are mixed"
same "$(cat data.before-*/known.db)" "old names"
[ -f "$copy/nvr.toml" ] || wrong "the copy is gone"

place "a disk that is full, as it should be"
ANSWER=y FREE=2 part restore
[ -s nvr.toml.new ] || wrong "no settings"
rm -rf "$disk/recordings/.backup" nvr.toml.new
if ANSWER=y FREE=2 RECORDINGS=$disk part restore 2>/dev/null; then wrong "a full disk is no place for a new installation"; fi

place "nobody is there to answer"
part find_copy
same "$(cat "$work/output")" "$disk"
part choose_disk
if grep -q "installation before this one" "$work/output"; then wrong "it may be somebody else's"; fi

place "settings written by hand"
printf "[storage]\n  recordings = '/mnt/a'\ndata=\"/srv/d\"\n[[camera]]\nname = \"gate\"\n[api]\n  listen = '0.0.0.0:9000' # all\n go2rtc = 'http://localhost:1984'\nhttps = true\n" >"$copy/nvr.toml"
ANSWER=y BUSY="9000 1984" part restore
same "$(line listen)" 'listen = "0.0.0.0:9001"'
same "$(line recordings)" 'recordings = "/recordings"'
same "$(line data)" 'data = "/data"'
same "$(line go2rtc)" 'go2rtc = "http://127.0.0.1:1985"'
same "$(line name)" 'name = "gate"'

place "settings without a place for the web"
printf '[storage]\nrecordings = "/recordings"\ndata = "/data"\n' >"$copy/nvr.toml"
ANSWER=y OPTIONS="--port 8123" part restore
same "$(line listen)" 'listen = "127.0.0.1:8123"'
place "the same with other settings of the web"
printf '[storage]\nrecordings = "/recordings"\ndata = "/data"\n[api]\nhttps = true\ngo2rtc = "http://10.0.0.7:1984"\n' >"$copy/nvr.toml"
ANSWER=y BUSY="8080 1984" part restore
same "$(line listen)" 'listen = "127.0.0.1:8081"'
same "$(line go2rtc)" 'go2rtc = "http://10.0.0.7:1984"'

place "the driver of the card comes later"
cp "$copy/nvr.toml" nvr.toml && printf 'NVR_UID=1\nCOMPOSE_PROFILES=\n' >.env
ANSWER=y part change_settings
grep -q '^COMPOSE_PROFILES=$' .env || wrong "there is no card yet"
ANSWER=y CARD=8192 part change_settings
grep -q '^COMPOSE_PROFILES=analyze,describe$' .env || wrong "detection stays off"
grep -q '^server = ' nvr.toml || wrong "no descriptions"
printf 'COMPOSE_PROFILES=\n' >.env && : >"$work/questions"
CARD=8192 part change_settings
printf '[detect]\nenabled = false\n' >nvr.toml
ANSWER=y CARD=8192 part change_settings
grep -q '^COMPOSE_PROFILES=$' .env || wrong "somebody wants to record only"
[ ! -s "$work/questions" ] || wrong "it asks although somebody wants to record only"

place "the models are remembered"
mkdir data && printf 'DETECTOR=rfdetr-m\n' >.env
part remember_models
same "$(cat data/models.env)" "$(printf 'DETECTOR=rfdetr-m\nDESCRIBER=')"
same "$(stat -c %a data/models.env)" 600
# The web can write there and may leave something else.
mkdir -m 755 "$work/victim"
ln -sfn "$work/victim" data/models.env
part remember_models
[ ! -L data/models.env ] || wrong "the link is still there"
[ -f data/models.env ] || wrong "there is no file"
same "$(stat -c %a "$work/victim") $(ls "$work/victim")" "755 "
rm data/models.env && mkfifo data/models.env
part remember_models
[ -f data/models.env ] || wrong "it waits for ever"

echo "install.sh brings settings back as it should"
