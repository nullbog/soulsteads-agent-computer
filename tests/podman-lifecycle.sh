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
# Direct Podman access is only a test observer here; the preview CLI has no run command.
podman exec "soulsteads-ac-$a" /bin/sh -c 'test "$(id -u)" = 1000 && printf "report:v1\n" > /workspace/report.txt'
podman exec "soulsteads-ac-$b" /bin/sh -c 'test ! -e /workspace/report.txt'
"$bin" stop "$a"
"$bin" stop "$a"
"$bin" status "$a" | grep -Fx "$a: stopped"
"$bin" start "$a"
test "$(podman exec "soulsteads-ac-$a" /bin/cat /workspace/report.txt)" = 'report:v1'

# The owner can explicitly replace the container while reusing its volume.
"$bin" stop "$a"
podman rm "soulsteads-ac-$a"
"$bin" init "$a" "$image"
"$bin" start "$a"
test "$(podman exec "soulsteads-ac-$a" /bin/cat /workspace/report.txt)" = 'report:v1'
test "$(podman container inspect -f '{{.HostConfig.NetworkMode}}' "soulsteads-ac-$a")" = none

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
echo 'Persistent workspace and separate volume checks passed.'
