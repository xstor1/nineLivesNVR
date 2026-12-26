#!/usr/bin/env bash
# Tests how install.sh decides that a new version records. It needs neither Docker nor cameras:
# the recorder is only a sign of life in a variable.
set -euo pipefail
cd "$(dirname "$0")/.."

# Only this one function, everything it calls is imitated below.
eval "$(sed -n '/^start() {$/,/^}$/p' install.sh)"

# The clock stands at the first second after the start, and goes on by "sleep".
clock=1000
date() { printf '%s\n' "$clock"; }
sleep() { clock=$((clock + 1)) SECONDS=$((SECONDS + 1)); }
answers() { :; }
mine() { return 1; }
of_recorder() { printf '%s\n' "$ends"; }
# shellcheck disable=SC2034
compose=(true) log=/dev/null port=1 was=1

# The one before said something in the very second in which it was replaced. The new one never does.
beat=1000400 ends=0 problem=""
# Like `nvr status --since`, which counts what is not older than that second.
recorded() {
  [ "$beat" -ge "$(($2 * 1000))" ] || return 1
  printf 1
}
if start; then
  echo "A sign of life of the recorder from before the update counts for the new one." >&2
  exit 1
fi
[ "$problem" = "The recorder does not run." ]

# One that says something a moment later runs.
clock=1000 beat=1002000
start
echo "The start is judged as it should be."
