#!/bin/sh
# Checks a running deployment (`docker compose up -d`) from the outside.
#
#   testbed/deployment.sh PROJECT CONFIG
#
# Nothing but the web server may be reachable, nothing works without a login,
# and no password from CONFIG shows up in logs, process lists or answers.
set -eu
project="$1" config="$2"
url="http://127.0.0.1:8080"
failures=0
check() { # DESCRIPTION COMMAND...
  what="$1"; shift
  if "$@"; then echo "ok    $what"; else echo "FAIL  $what"; failures=$((failures + 1)); fi
}
status() { curl -s -o /dev/null -w '%{http_code}' "$@"; }
containers="$(docker ps -q --filter "label=com.docker.compose.project=$project")"

only_local() {
  for c in $containers; do
    pids="$(docker top "$c" -eo pid | tail -n +2)"
    for pid in $pids; do
      # Sockets of these processes that listen on something else than loopback.
      for inode in $(docker run --rm --pid host --privileged --user 0 --entrypoint sh nvr:local -c "ls -l /proc/$pid/fd 2>/dev/null" \
        | sed -n 's/.*socket:\[\([0-9]*\)\].*/\1/p'); do
        awk -v i="$inode" '$4 == "0A" && $10 == i && $2 !~ /^0100007F:/ && $2 !~ /^0+01000000:/ { print "      listens on " $2; bad = 1 } END { exit bad }' \
          /proc/net/tcp /proc/net/tcp6 || return 1
      done
    done
  done
}
# Containers of services that are meant to stay up, including the analysis if it was started.
long_lived="$(docker ps -aq --filter "label=com.docker.compose.project=$project" | xargs docker inspect \
  -f '{{if eq .HostConfig.RestartPolicy.Name "unless-stopped"}}{{.Id}}{{end}}' | grep -c .)"
running() { [ "$long_lived" -ge 3 ] && [ "$(echo "$containers" | wc -w)" -eq "$long_lived" ]; }
login_needed() {
  for path in api/cameras api/events api/events/1/thumbnail.jpg metrics; do
    [ "$(status "$url/$path")" = 401 ] || { echo "      $path"; return 1; }
  done
  [ "$(status "$url/")" = 200 ]
}
foreign_refused() { [ "$(status -H 'Origin: http://evil.example' "$url/api/session")" = 403 ]; }
no_passwords() {
  secrets="$(mktemp)"
  sed -n 's/^password *= *"\(.*\)".*/\1/p; s/^password_hash *= *"\(.*\)".*/\1/p' "$config" | sort -u > "$secrets"
  [ -s "$secrets" ] || { echo "      no passwords in $config"; rm "$secrets"; return 1; }
  # Also as they look inside addresses.
  sed 's/@/%40/g; s/#/%23/g' "$secrets" >> "$secrets.url"
  cat "$secrets.url" >> "$secrets"
  found=0
  for c in $(docker ps -aq --filter "label=com.docker.compose.project=$project"); do
    { docker logs "$c" 2>&1; docker inspect "$c"; docker top "$c" -eo args 2>/dev/null || true; } \
      | grep -qFf "$secrets" && { echo "      found in $(docker inspect -f '{{.Name}}' "$c")"; found=1; }
  done
  rm -f "$secrets" "$secrets.url"
  return $found
}
private_file() {
  [ "$(docker run --rm --user 0 -v "${project}_go2rtc:/go2rtc:ro" --entrypoint stat nvr:local -c %a /go2rtc/go2rtc.json)" = 600 ]
}

check "all $long_lived services are running" running
check "nothing listens outside localhost" only_local
check "everything but the page needs a login" login_needed
check "foreign pages are refused" foreign_refused
check "no password in logs, arguments or environment" no_passwords
check "only the owner can read the addresses" private_file
[ "$failures" -eq 0 ] && echo "Result: PASS" || { echo "Result: FAIL ($failures)"; exit 1; }
