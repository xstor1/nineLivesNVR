#!/bin/sh
# Starts one simulated camera behind a 100 Mbit/s link, like real cameras have.
# Without it, a 4K keyframe arrives in one burst and overflows UDP receive buffers.
# Usage: start.sh             run the camera
#        start.sh link [LOSS] set the link, optionally with packet loss, e.g. 5%
set -eu
link() { tc qdisc replace dev eth0 root netem limit 20000 rate 100mbit ${1:+loss "$1"}; }
if [ "${1:-}" = link ]; then link "${2:-}"; exit; fi
link
exec mediamtx /testbed/camera/mediamtx.yml
