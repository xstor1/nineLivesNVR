#!/bin/sh
# Records onto small disks that fill up, and with an index whose disk breaks.
#
#   sudo testbed/broken-disk.sh
#
# Needs root, because it makes file systems in files and mounts them. Everything is
# in a new directory below TMPDIR and is removed at the end. Takes about 15 minutes
# and 4 GB. No clips are downloaded.
#
# - Btrfs shows space that was freed only half a minute later. The recorder must not go
#   on deleting until then. Ext4 is there to compare.
# - The file system of the index stops with an error, as it does on a disk that dies.
#   Recording has to go on, also after a new start, and the index has to have
#   everything again once its disk is back.
set -eu
cd "$(dirname "$0")/.."
[ "$(id -u)" -eq 0 ] || { echo "this needs root to mount disks" >&2; exit 2; }
cameras="disk01 disk02 disk03"
id="broken-disk-$$"
label="org.testbed.broken-disk=$id"
work="$(mktemp -d)"
recorder=""
remove_recorder() {
  [ -z "$recorder" ] || docker rm -f "$recorder" >/dev/null
  recorder=""
}
cleanup() {
  ids="$(docker ps -aq --filter "label=$label")"
  # shellcheck disable=SC2086 # one word for each container
  [ -z "$ids" ] || docker rm -f $ids >/dev/null
  docker network rm "$id" >/dev/null 2>&1 || true
  for d in "$work"/*.mounted; do umount "$d" 2>/dev/null || true; done
  rm -rf --one-file-system "$work"
}
trap cleanup EXIT
trap 'exit 130' INT TERM
failures=0
check() { # DESCRIPTION COMMAND...
  what="$1"; shift
  if "$@"; then echo "ok    $what"; else echo "FAIL  $what"; failures=$((failures + 1)); fi
}

[ -n "${TESTBED_IMAGE:-}" ] || docker build -q -f testbed/Dockerfile -t testbed:local . >/dev/null
image="${TESTBED_IMAGE:-testbed:local}"
chmod 755 "$work"
mkdir "$work/clips"
# Noise, so that it is as large as a camera in 4K.
docker run --rm -v "$work/clips:/clips" "$image" ffmpeg -nostdin -loglevel error \
  -f lavfi -i testsrc2=s=1280x720:r=15 -vf noise=alls=60:allf=t -t 20 -pix_fmt yuv420p \
  -c:v libx264 -preset ultrafast -b:v 20M -minrate 20M -maxrate 20M -bufsize 20M -g 30 /clips/clip.mp4
docker network create "$id" >/dev/null
for c in $cameras; do
  docker run -d --init --label "$label" --network "$id" --network-alias "$c" --cap-add NET_ADMIN \
    -v "$work/clips:/clips:ro" -e MAIN_FILE=clip.mp4 -e SUB_FILE=clip.mp4 \
    "$image" /testbed/camera/start.sh >/dev/null
done

disk() { # NAME KIND SIZE: a file system in a file
  truncate -s "$3" "$work/$1.img"
  "mkfs.$2" -q "$work/$1.img"
  mkdir "$work/$1.mounted"
  mount -o loop "$work/$1.img" "$work/$1.mounted"
}
start() { # RECORDINGS DATA MIN_FREE_GB
  {
    printf '[storage]\nrecordings = "/disk/recordings"\ndata = "/data"\nmin_free_gb = %s\n' "$3"
    for c in $cameras; do printf '[[camera]]\nname = "%s"\nmain = "rtsp://%s:8554/main"\n' "$c" "$c"; done
  } > "$work/nvr.toml"
  mkdir -p "$1/recordings"
  recorder="$(docker run -d --init --label "$label" --network "$id" -v "$1:/disk" -v "$2:/data" \
    -v "$work/nvr.toml:/etc/nvr/nvr.toml:ro" "$image" nvr record)"
}
process() { docker exec "$recorder" sh -c 'pidof nvr; cut -d" " -f22 /proc/$(pidof nvr)/stat' | tr '\n' ' '; }
same_process() { [ "$first" = "$(process)" ]; }
newest() { f="$(find "$1/recordings/$2" -name '*.mp4' | sort | tail -1)"; echo "$f $(stat -c %s "$f" 2>/dev/null)"; }
recording() { # RECORDINGS: every camera's newest file grows or is replaced
  for c in $cameras; do
    before="$(newest "$1" "$c")"
    sleep 3
    [ "$before" != "$(newest "$1" "$c")" ] || return 1
  done
}
# Files that the index does not have, files it has that are gone, and pauses of
# more than 2 s inside the recording of a camera.
cat > "$work/compare.py" <<'P'
import pathlib, sqlite3, sys, time
root, db, pauses = pathlib.Path(sys.argv[1]), sys.argv[2], int(sys.argv[3])
rows = sqlite3.connect(db).execute("SELECT camera, start_ms, duration_ms FROM segment ORDER BY 1, 2").fetchall()
files = {}
for f in root.rglob("*.mp4"):
    files.setdefault(f.relative_to(root).parts[0], []).append(f)
bad = False
for camera in sorted(files):
    mine = [r for r in rows if r[0] == camera]
    # What is being written now may be missing in one of them.
    if abs(len(mine) - len(files[camera])) > 1:
        print(f"      {camera}: {len(files[camera])} files, {len(mine)} in the index")
        bad = True
    gaps = [b[1] - a[1] - a[2] for a, b in zip(mine, mine[1:])]
    long = [g for g in gaps if g > 2000]
    print(f"      {camera}: {len(mine)} in the index, pauses of {long} ms")
    bad |= len(long) > pauses
sys.exit(bad or not files)
P
complete() { python3 "$work/compare.py" "$1/recordings" "$2/recorder.db" "$3"; }

freeing() { # KIND
  echo "--- a small disk with $1"
  disk "$1" "$1" 1300M
  root="$work/$1.mounted"
  mkdir "$work/data-$1"
  start "$root" "$work/data-$1" 0.2
  sleep 10
  first="$(process)"
  most=0 least=0 lowest=999999
  for i in $(seq 100); do
    sleep 3
    used="$(du -sm "$root/recordings" 2>/dev/null | cut -f1)"
    free="$(df --output=avail -m "$root" | tail -1 | tr -d ' ')"
    [ $((i % 5)) -ne 0 ] || echo "      after $((i * 3)) s: $used MB of recordings, $free MB free"
    [ "$free" -ge "$lowest" ] || lowest="$free"
    if [ "$used" -gt "$most" ]; then
      most="$used"
      [ "$least" -ne 0 ] || continue
    fi
    # What is there after it has begun to delete.
    if [ "$used" -lt "$most" ] && { [ "$least" -eq 0 ] || [ "$used" -lt "$least" ]; }; then least="$used"; fi
  done
  echo "      most $most MB, least after that $least MB, never less than $lowest MB free"
  check "$1: something was deleted" [ "$least" -gt 0 ]
  check "$1: at least two thirds were always kept" [ $((least * 3)) -ge $((most * 2)) ]
  check "$1: the disk was never full" [ "$lowest" -gt 20 ]
  check "$1: still the same process" same_process
  check "$1: all cameras are recorded" recording "$root"
  check "$1: the index has every file, without pauses" complete "$root" "$work/data-$1" 0
  docker logs "$recorder" 2>&1 | grep -v "deleted .* segments" | cut -c1-220 | tail -12
  remove_recorder
  umount "$root"
  rm "$work/$1.img"
}
freeing btrfs
freeing ext4

echo "--- the disk of the index breaks"
disk index ext4 200M
data="$work/index.mounted" root="$work/recordings"
mkdir "$root"
tune2fs -e remount-ro "$work/index.img" >/dev/null 2>&1 || true
mount -o remount,errors=remount-ro "$data"
start "$root" "$data" 0.1
sleep 25
first="$(process)"
check "it records" recording "$root"
device="$(basename "$(findmnt -no SOURCE "$data")")"
echo 1 > "/sys/fs/ext4/$device/trigger_fs_error"
broken() { ! touch "$data/try" 2>/dev/null; }
check "nothing can be written beside the index" broken
sleep 45
check "it is still the same process" same_process
check "it goes on recording without an index" recording "$root"
docker restart -t 20 "$recorder" >/dev/null
sleep 25
check "it records after a new start as well" recording "$root"
docker stop -t 20 "$recorder" >/dev/null
umount "$data"
fsck.ext4 -fy "$work/index.img" >/dev/null 2>&1 || true
mount -o loop "$work/index.img" "$data"
docker start "$recorder" >/dev/null
sleep 30
check "it records when the disk is back" recording "$root"
check "the index has every file, with a pause for each of the two starts" complete "$root" "$data" 2
docker logs "$recorder" 2>&1 | cut -c1-220 | tail -40
[ "$failures" -eq 0 ] || { echo "Result: FAIL ($failures)"; exit 1; }
echo "Result: PASS"
