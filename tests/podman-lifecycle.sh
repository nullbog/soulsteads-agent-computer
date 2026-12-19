#!/usr/bin/env bash
set -euo pipefail

bin=${1:?path to agent-computer binary}
image=${2:?fully-qualified locally available image digest}
a="ci-a-$$"
b="ci-b-$$"
foreign="ci-foreign-$$"
function cleanup {
    for w in "$a" "$b" "$foreign"; do
        podman rm -f "soulsteads-ac-$w" >/dev/null 2>&1 || true
        podman volume rm "soulsteads-ac-$w-data" >/dev/null 2>&1 || true
    done
}
trap cleanup EXIT

"$bin" doctor
"$bin" init "$a" "$image"
"$bin" init "$a" "$image"
"$bin" init "$b" "$image"
"$bin" start "$a"
"$bin" start "$a"
"$bin" start "$b"
"$bin" status "$a" | grep -Fx "$a: running"
"$bin" exec "$a" -- /bin/sh -c 'test "$(id -u)" = 1000 && printf "report:v1\n" > /workspace/report.txt'
"$bin" exec "$b" -- /bin/sh -c 'test ! -e /workspace/report.txt'
"$bin" stop "$a"
"$bin" stop "$a"
"$bin" status "$a" | grep -Fx "$a: stopped"
if "$bin" exec "$a" -- /bin/echo stopped; then
    echo "unexpectedly ran a command on a stopped workspace" >&2
    exit 1
fi
"$bin" start "$a"
test "$("$bin" exec "$a" -- /bin/cat /workspace/report.txt)" = 'report:v1'

# The owner can explicitly replace the container while reusing its volume.
"$bin" stop "$a"
podman rm "soulsteads-ac-$a"
"$bin" init "$a" "$image"
"$bin" start "$a"
test "$("$bin" exec "$a" -- /bin/cat /workspace/report.txt)" = 'report:v1'
test "$(podman container inspect -f '{{.HostConfig.NetworkMode}}' "soulsteads-ac-$a")" = none
timeout 60s python3 tests/mcp-smoke.py "$bin" "$a"

# A preexisting name must not be adopted.
podman volume create "soulsteads-ac-$foreign-data"
if "$bin" init "$foreign" "$image"; then
    echo "unexpectedly adopted a foreign volume" >&2
    exit 1
fi
if podman container exists "soulsteads-ac-$foreign"; then
    echo "unexpectedly created a workspace on a foreign volume" >&2
    exit 1
fi
code=0
"$bin" exec "$a" -- /bin/sh -c 'printf "fixture error" >&2; exit 7' || code=$?
test "$code" = 7
echo 'Persistent workspace and separate volume checks passed.'
