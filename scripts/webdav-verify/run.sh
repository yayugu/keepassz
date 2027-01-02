#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
runtime=${CONTAINER_RUNTIME:-podman}
export DAV_USER=interop DAV_PASSWORD
DAV_PASSWORD=$(openssl rand -hex 20)
container=
cleanup() {
    if [[ -n $container ]]; then
        "$runtime" rm -fv "$container" >/dev/null
        container=
    fi
}
trap cleanup EXIT
trap 'exit 130' INT TERM

start() {
    container=$("$runtime" run -d -p 127.0.0.1::80 -e DAV_USER -e DAV_PASSWORD "$@")
    DAV_URL="http://$("$runtime" port "$container" 80/tcp)"
    export DAV_URL
}

if (($# == 0)); then set -- apache nextcloud; fi
failed=0
for server in "$@"; do
    echo "=== $server ==="
    case $server in
        apache)
            start docker.io/library/httpd:2.4 sh -ec '
                mkdir -p htdocs/dav /tmp/locks
                chown www-data htdocs/dav /tmp/locks
                htpasswd -ci /tmp/users "$DAV_USER" <<EOF
$DAV_PASSWORD
EOF
                cat >>conf/httpd.conf <<EOF
LoadModule dav_module modules/mod_dav.so
LoadModule dav_fs_module modules/mod_dav_fs.so
DavLockDB /tmp/locks/DavLock
<Location /dav>
    Dav On
    AuthType Basic
    AuthName WebDAV
    AuthUserFile /tmp/users
    Require valid-user
</Location>
EOF
                exec httpd-foreground'
            DAV_URL+=/dav ;;
        nextcloud)
            start -e NEXTCLOUD_ADMIN_USER="$DAV_USER" -e NEXTCLOUD_ADMIN_PASSWORD="$DAV_PASSWORD" \
                -e SQLITE_DATABASE=interop docker.io/library/nextcloud:33-apache
            DAV_URL+="/remote.php/dav/files/$DAV_USER" ;;
        *) echo "Unknown server: $server" >&2; exit 2 ;;
    esac
    if ! skips=$(python3 scripts/webdav-verify/probe.py); then
        "$runtime" logs --tail 20 "$container"
        exit 1
    fi
    args=()
    for test in $skips; do
        echo "SKIP $test (server capability unavailable)"
        args+=(--skip "$test")
    done
    cargo test -p keepassz-core --test webdav_interop -- --ignored --test-threads=1 "${args[@]}" || failed=1
    cleanup
done
exit "$failed"
