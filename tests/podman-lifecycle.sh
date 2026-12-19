#!/usr/bin/env bash
set -euo pipefail

bin=${1:?path to agent-computer binary}
image=${2:?fully-qualified locally available image digest}
runtime=${3:-podman}
case "$runtime" in
    podman) engine=(podman --remote=false) ;;
    docker) engine=(env -u DOCKER_CONTEXT -u DOCKER_HOST -u DOCKER_TLS -u DOCKER_TLS_VERIFY -u DOCKER_CERT_PATH docker "--host=unix:///run/user/$(id -u)/docker.sock") ;;
    *) printf 'Expected podman or docker\n' >&2; exit 2 ;;
esac
agent=("$bin" --runtime "$runtime")
scratch=$(mktemp -d)
nonce=$(printf '%s' "${scratch##*.}" | tr '[:upper:]' '[:lower:]')
a="ci-a-$$-$nonce"
b="ci-b-$$-$nonce"
foreign="ci-foreign-$$-$nonce"
function cleanup {
    for w in "$a" "$b" "$foreign"; do
        "${engine[@]}" rm -f "soulsteads-ac-$w" >/dev/null 2>&1 || true
        "${engine[@]}" volume rm "soulsteads-ac-$w-data" >/dev/null 2>&1 || true
    done
}
trap 'cleanup; rm -rf "$scratch"' EXIT

"${agent[@]}" doctor
"${agent[@]}" init "$a" "$image"
"${agent[@]}" init "$a" "$image"
"${agent[@]}" init "$b" "$image"
"${agent[@]}" start "$a"
"${agent[@]}" start "$a"
"${agent[@]}" start "$b"
"${agent[@]}" status "$a" | grep -Fx "$a: running"
printf 'item,total\nreport,1\n' > "$scratch/input.csv"
"${agent[@]}" artifact import "$a" input.csv < "$scratch/input.csv"
if "${agent[@]}" artifact import "$a" input.csv < /dev/null; then
    echo "artifact import unexpectedly replaced the original" >&2
    exit 1
fi
"${agent[@]}" artifact read "$a" input.csv | cmp - "$scratch/input.csv"
receipts="$scratch/receipts"
mkdir -m 0700 "$receipts"
report_job=(/bin/sh -c 'test "$(id -u)" = 1000 && printf "dispatch\n" >> dispatches.txt && { IFS= read -r header && IFS=, read -r item total && printf "%s:v%s\n" "$item" "$total"; } < input.csv > report.txt')
"${agent[@]}" job run "$receipts" "$a" build-report -- "${report_job[@]}"
check_report_receipt() {
    "${agent[@]}" job status "$receipts" "$a" build-report |
        python3 -c 'import json, sys; assert json.load(sys.stdin) == {"state": "runtime_exited", "exit_code": 0}'
}
check_report_receipt
"${agent[@]}" job status "$receipts" "$b" build-report |
    python3 -c 'import json, sys; assert json.load(sys.stdin) == {"state": "not_reserved"}'
"${agent[@]}" exec "$b" -- /bin/sh -c 'test ! -e /workspace/report.txt'
"${agent[@]}" artifact read "$a" report.txt > "$scratch/before"
printf 'report:v1\n' | cmp - "$scratch/before"
if "${agent[@]}" artifact read "$b" report.txt > "$scratch/other"; then
    echo "unexpectedly read another workspace's artifact" >&2
    exit 1
fi
test ! -s "$scratch/other"
if [ -n "${AC_MCP_SDK_PYTHON:-}" ]; then
    "$AC_MCP_SDK_PYTHON" tests/mcp-sdk-smoke.py "$bin" "$a" --runtime "$runtime" --expect-report "$scratch/before"
    "$AC_MCP_SDK_PYTHON" tests/mcp-sdk-smoke.py "$bin" "$b" --runtime "$runtime" --report-absent
fi
printf '\000\377\012soulsteads' > "$scratch/binary-expected"
"${agent[@]}" artifact import "$a" binary.dat --binary < "$scratch/binary-expected"
"${agent[@]}" artifact export "$a" binary.dat | cmp - "$scratch/binary-expected"
if "${agent[@]}" artifact export "$b" binary.dat > "$scratch/other-export"; then
    echo "unexpectedly read another workspace's binary artifact" >&2
    exit 1
fi
test ! -s "$scratch/other-export"
"${agent[@]}" stop "$a"
"${agent[@]}" stop "$a"
"${agent[@]}" status "$a" | grep -Fx "$a: stopped"
if "${agent[@]}" exec "$a" -- /bin/echo stopped; then
    echo "unexpectedly ran a command on a stopped workspace" >&2
    exit 1
fi
"${agent[@]}" start "$a"
check_report_receipt
"${agent[@]}" artifact read "$a" report.txt | cmp - "$scratch/before"

# The owner can explicitly replace the container while reusing its volume.
"${agent[@]}" stop "$a"
"${engine[@]}" rm "soulsteads-ac-$a"
"${agent[@]}" init "$a" "$image"
"${agent[@]}" start "$a"
check_report_receipt
if "${agent[@]}" job run "$receipts" "$a" build-report -- "${report_job[@]}" 2> "$scratch/replay-error"; then
    echo "unexpectedly dispatched the same job ID after replacement" >&2
    exit 1
fi
grep -Fq 'not rerunning' "$scratch/replay-error"
printf 'dispatch\n' > "$scratch/expected-dispatches"
"${agent[@]}" artifact read "$a" dispatches.txt | cmp - "$scratch/expected-dispatches"
"${agent[@]}" artifact read "$a" report.txt | cmp - "$scratch/before"
"${agent[@]}" artifact read "$a" input.csv | cmp - "$scratch/input.csv"
"${agent[@]}" artifact export "$a" binary.dat | cmp - "$scratch/binary-expected"
test "$("${engine[@]}" container inspect -f '{{.HostConfig.NetworkMode}}' "soulsteads-ac-$a")" = none
timeout 60s python3 tests/mcp-smoke.py "$bin" "$a" "$runtime"

if [ -n "${AC_MCP_SDK_PYTHON:-}" ]; then
    "$AC_MCP_SDK_PYTHON" tests/mcp-sdk-smoke.py "$bin" "$a" --runtime "$runtime" --expect-report "$scratch/before"
    "$AC_MCP_SDK_PYTHON" tests/mcp-sdk-smoke.py "$bin" "$b" --runtime "$runtime" --report-absent
fi

# A preexisting name must not be adopted.
"${engine[@]}" volume create "soulsteads-ac-$foreign-data"
if "${agent[@]}" init "$foreign" "$image"; then
    echo "unexpectedly adopted a foreign volume" >&2
    exit 1
fi
if "${engine[@]}" container inspect "soulsteads-ac-$foreign" >/dev/null 2>&1; then
    echo "unexpectedly created a workspace on a foreign volume" >&2
    exit 1
fi
code=0
"${agent[@]}" exec "$a" -- /bin/sh -c 'printf "fixture error" >&2; exit 7' || code=$?
test "$code" = 7
echo 'Persistent workspace and separate volume checks passed.'
