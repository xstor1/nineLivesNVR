#!/bin/sh
# Builds the test environment, runs one scenario and writes a report.
#
#   testbed/run.sh [SCENARIO] [extra `testkit run` options]
#
# TESTBED_DATA selects the working directory (default testbed/data).
set -eu
cd "$(dirname "$0")/.."
scenario="${1:-full}"
[ $# -eq 0 ] || shift
data="${TESTBED_DATA:-$PWD/testbed/data}"
name="$(date -u +%Y%m%dT%H%M%SZ)-$scenario"
mkdir -p "$data"

docker build -q -f testbed/Dockerfile -t testbed:local . >/dev/null
case " $* " in
  *" --analyze-image "*) ;; # bring your own
  *) if grep -q '^\[analyze\]' "testbed/scenarios/$scenario.toml"; then
       docker build -q --target analyze -t nvr-analyze:local . >/dev/null
     fi ;;
esac

gpu=""
if docker info --format '{{json .Runtimes}}' | grep -q '"nvidia"'; then
  gpu="--gpus all -e NVIDIA_DRIVER_CAPABILITIES=utility"
fi
cleanup() {
  docker rm -f testbed-runner >/dev/null 2>&1 || true
  ids="$(docker ps -aq --filter label=org.testbed.managed=1)"
  [ -z "$ids" ] || docker rm -f $ids >/dev/null
}
trap cleanup EXIT
trap 'exit 130' INT TERM

status=0
# The runner controls Docker and reads host counters; it only touches
# containers carrying its own label.
docker run --name testbed-runner --init --pid host --cgroupns host $gpu \
  -v /var/run/docker.sock:/var/run/docker.sock -v /sys/fs/cgroup:/sys/fs/cgroup:ro \
  -v "$data:$data" testbed:local \
  testkit run --data "$data" --scenario "$scenario" --name "$name" "$@" || status=$?
docker run --rm -v "$data:$data" testbed:local chown -R "$(id -u):$(id -g)" "$data"
echo "Results: $data/runs/$name"
exit "$status"
