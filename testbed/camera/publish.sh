#!/bin/sh
# Loops one prepared file into the local RTSP server, imitating a camera stream.
# Usage: publish.sh main|sub
# Writing "alt" to /tmp/profile-main and killing the publisher switches the main
# stream to another resolution; the server then restarts this script.
set -eu
stream="$1"
profile="$(cat "/tmp/profile-$stream" 2>/dev/null || echo default)"
case "$stream:$profile" in
  main:alt) file="$ALT_FILE" ;;
  main:*) file="$MAIN_FILE" ;;
  sub:*) file="$SUB_FILE" ;;
  *) echo "unknown stream: $stream" >&2; exit 1 ;;
esac
echo $$ > "/tmp/publisher-$stream.pid"
exec ffmpeg -nostdin -hide_banner -loglevel error -re -stream_loop -1 -i "/clips/$file" \
  -map 0:v -c copy -f rtsp -rtsp_transport tcp "rtsp://127.0.0.1:8554/$stream"
