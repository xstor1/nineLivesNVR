#!/bin/sh
# Copies recordings to a real WebDAV server, Apache, and looks at what arrives.
# Needs apache2 and openssl. Changes nothing outside of a temporary directory.
set -eu

apache=$(command -v apache2 || command -v httpd)
modules=${APACHE_MODULES:-/usr/lib/apache2/modules}
port=${PORT:-18082}
work=$(mktemp -d)
stop() {
  if [ -f "$work/pid" ]; then kill "$(cat "$work/pid")" || true; fi
  rm -rf "$work"
}
trap stop EXIT
mkdir "$work/files" "$work/locks"
# Made up for this test.
printf 'nvr:%s\n' "$(openssl passwd -apr1 hunter2)" >"$work/users"

{
  for name in mpm_event authn_core authn_file authz_core authz_user auth_basic dav dav_fs; do
    echo "LoadModule ${name}_module $modules/mod_$name.so"
  done
  cat <<CONF
ServerName localhost
Listen 127.0.0.1:$port
PidFile $work/pid
ErrorLog $work/errors
DocumentRoot $work/files
DavLockDB $work/locks/db
<Directory $work/files>
  Dav On
  AuthType Basic
  AuthName copies
  AuthUserFile $work/users
  Require valid-user
</Directory>
CONF
} >"$work/apache.conf"

"$apache" -f "$work/apache.conf"
NVR_DAV_URL="http://127.0.0.1:$port" NVR_DAV_FILES="$work/files" \
  cargo test --locked -p copies -- --ignored || { cat "$work/errors"; exit 1; }
