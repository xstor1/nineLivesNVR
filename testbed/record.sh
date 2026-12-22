#!/bin/bash
# Reference recorder: one restarting FFmpeg per camera, copying into MP4 segments.
# It exists to check the test environment and is not part of the product.
# Probing is kept short: files are named after the time they are opened, and long
# probing would make the first one look seconds late.
# FFMPEG_PRELOAD names a library loaded into FFmpeg only, used to move its clock.
# Usage: record.sh NAME:TRANSPORT...
set -u
stopping=0
record() {
  local camera="$1" transport="$2" run=0 id
  while :; do
    mkdir -p "/recordings/$camera" || { sleep 1; continue; }
    run=$((run + 1)); id="$(printf %05d "$run")"
    ${FFMPEG_PRELOAD:+env LD_PRELOAD="$FFMPEG_PRELOAD"} ffmpeg -nostdin -hide_banner -loglevel warning \
      -rtsp_transport "$transport" -timeout 5000000 -analyzeduration 500000 -i "rtsp://$camera:8554/main" \
      -map 0:v -c copy -copyinkf -f segment -segment_time 10 -segment_format mp4 \
      -segment_format_options movflags=+frag_keyframe+empty_moov+default_base_moof \
      -segment_list "/recordings/$camera/$id.csv" -segment_list_type csv \
      -strftime 1 "/recordings/$camera/$id-%s.mp4" 2>>"/recordings/$camera/ffmpeg.log"
    sleep 1
  done
}
stop() { stopping=1; kill "${jobs[@]}" 2>/dev/null; pkill -INT -x ffmpeg; }
trap stop TERM INT
jobs=()
for spec in "$@"; do record "${spec%%:*}" "${spec##*:}" & jobs+=($!); done
wait
while pgrep -x ffmpeg >/dev/null; do sleep 0.2; done
exit $((stopping ? 0 : 1))
