#!/bin/bash
# Reference recorder: one restarting FFmpeg per camera, copying into MP4 segments.
# It exists to check the test environment and is not part of the product.
# Usage: record.sh NAME:TRANSPORT...
set -u
stopping=0
record() {
  local camera="$1" transport="$2" run=0 id
  mkdir -p "/recordings/$camera"
  while :; do
    run=$((run + 1)); id="$(printf %05d "$run")"
    ffmpeg -nostdin -hide_banner -loglevel warning \
      -rtsp_transport "$transport" -timeout 5000000 -i "rtsp://$camera:8554/main" \
      -map 0:v -c copy -f segment -segment_time 10 -segment_format mp4 \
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
