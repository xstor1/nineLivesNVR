#!/bin/sh
# Checks that a full disk neither ends the recorder nor stops it for good.
#
# Recordings and the index share a small disk in memory. Another program fills
# it and grabs whatever the recorder frees. Once that program is gone, the same
# process has to record all cameras again. Takes about 75 seconds.
#
# TESTBED_DATA selects the working directory with prepared clips.
set -eu
cd "$(dirname "$0")/.."
data="${TESTBED_DATA:-$PWD/testbed/data}"
cameras="disk01 disk02 disk03"
id="full-disk-$$"
label="org.testbed.full-disk=$id"

docker build -q -f testbed/Dockerfile -t testbed:local . >/dev/null
work="$(mktemp -d)"
cleanup() {
  ids="$(docker ps -aq --filter "label=$label")"
  [ -z "$ids" ] || docker rm -f $ids >/dev/null
  docker network rm "$id" >/dev/null 2>&1 || true
  rm -rf "$work"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

docker network create "$id" >/dev/null
clip="$(cd "$data/clips" && ls *h264*1080* 2>/dev/null | head -1)"
[ -n "$clip" ] || clip="$(cd "$data/clips" && ls | head -1)"
{
  printf '[storage]\nrecordings = "/disk/recordings"\ndata = "/disk/data"\nmin_free_gb = 0.03\n'
  for c in $cameras; do
    docker run -d --init --label "$label" --network "$id" --network-alias "$c" --cap-add NET_ADMIN \
      --memory 512m -v "$data/clips:/clips:ro" -e "MAIN_FILE=$clip" -e "SUB_FILE=$clip" \
      testbed:local /testbed/camera/start.sh >/dev/null
    printf '[[camera]]\nname = "%s"\nmain = "rtsp://%s:8554/main"\n' "$c" "$c"
  done
} > "$work/nvr.toml"
chmod 755 "$work"

recorder="$(docker run -d --init --label "$label" --network "$id" --tmpfs /disk:size=200m \
  -v "$work/nvr.toml:/etc/nvr/nvr.toml:ro" testbed:local \
  sh -c 'mkdir /disk/recordings /disk/data && exec nvr record')"
inside() { docker exec "$recorder" sh -c "$1"; }
process() { inside 'pidof nvr; cut -d" " -f22 /proc/$(pidof nvr)/stat' | tr '\n' ' '; }
newest() { inside "find /disk/recordings/$1 -name '*.mp4' | sort | tail -1"; }
failures=0
check() { # DESCRIPTION COMMAND...
  what="$1"; shift
  if "$@"; then echo "ok    $what"; else echo "FAIL  $what"; failures=$((failures + 1)); fi
}
recording() { # every camera's newest file grows or is replaced
  for c in $cameras; do
    before="$(newest "$c") $(inside "du -b $(newest "$c")")"
    sleep 2
    [ "$before" != "$(newest "$c") $(inside "du -b $(newest "$c")")" ] || return 1
  done
}
same_process() { [ "$first" = "$(process)" ]; }
full() { [ "$(inside 'df --output=avail -k /disk | tail -1')" -lt 2048 ]; }
readable() { # finished files after the disk was full
  for c in $cameras; do
    file="$(inside "find /disk/recordings/$c -name '*.mp4' | sort | tail -2 | head -1")"
    inside "ffmpeg -v error -xerror -i $file -f null - 2>&1" | grep . && return 1
  done
  return 0
}

sleep 12
first="$(process)"
check "records before the disk is full" recording
# Asks for space ten times a second, so that nothing freed is left.
docker exec -d "$recorder" sh -c 'while [ ! -e /tmp/enough ]; do cat /dev/zero >> /disk/other 2>/dev/null; sleep 0.1; done; rm -f /disk/other; touch /tmp/gone'
sleep 5
check "disk is full" full
sleep 20
check "disk is still full" full
check "recorder survives a full disk" same_process
inside 'touch /tmp/enough; while [ ! -e /tmp/gone ]; do sleep 0.1; done'
sleep 12
check "all cameras are recorded again" recording
check "it is still the same process" same_process
sleep 6
check "new recordings can be played" readable
echo "--- recorder log"
docker logs "$recorder" 2>&1 | cut -c1-240 | tail -40
[ "$failures" -eq 0 ] && echo "Result: PASS" || { echo "Result: FAIL ($failures)"; exit 1; }
