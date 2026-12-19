#!/usr/bin/env python3
"""Assert the exact Docker runtime contract via the public binary."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

binary = str(Path(sys.argv[1]).resolve())
image = "docker.io/library/busybox@sha256:" + "a" * 64

with tempfile.TemporaryDirectory() as name:
    root = Path(name)
    engine = root / "docker"
    engine.write_text("""#!/usr/bin/env python3
import json, os, sys
from pathlib import Path
root = Path(os.environ["DOCKER_FIXTURE_ROOT"])
args = sys.argv[1:]
assert args.pop(0) == f"--host=unix:///run/user/{os.getuid()}/docker.sock"
assert "DOCKER_HOST" not in os.environ and "DOCKER_CONTEXT" not in os.environ
with (root / "calls").open("a") as log:
    log.write(json.dumps(args) + "\\n")
state_file = root / "state.json"
state = json.loads(state_file.read_text()) if state_file.exists() else {}
if args[:1] == ["info"]:
    if args[-1] == "{{json .SecurityOptions}}":
        print('["name=rootless"]' if os.environ.get("FIXTURE_ROOTFUL") != "yes" else '["name=seccomp"]')
    else:
        print("2/systemd")
elif args[:2] == ["container", "ls"]:
    if "container" in state:
        print("soulsteads-ac-demo")
elif args[:2] == ["image", "inspect"]:
    print("sha256:present")
elif args[:2] == ["volume", "ls"]:
    if "volume" in state:
        print("soulsteads-ac-demo-data")
elif args[:2] == ["volume", "create"]:
    state["volume"] = "demo"
elif args[:2] in (["volume", "inspect"], ["container", "inspect"]):
    field = args[3]
    if field == "{{.Driver}}|{{len .Options}}":
        print("local|0" if os.environ.get("FIXTURE_FOREIGN_DRIVER") != "yes" else "local|1")
    elif field == "{{.State.Running}}":
        print("true" if state["running"] else "false")
    elif ".image" in field:
        print(state["image"])
    else:
        print(state[args[0]])
elif args[:1] == ["run"]:
    assert "--cap-add=CHOWN" in args and "--network=none" in args and "--read-only" in args
    assert args[-3:] == ["/bin/chown", "1000:1000", "/workspace"]
    assert "type=volume,source=soulsteads-ac-demo-data,target=/workspace,volume-nocopy" in args
elif args[:1] == ["create"]:
    assert "--user=1000:1000" in args and not any(a.startswith("--userns") for a in args)
    assert "--network=none" in args and "--env=HTTPS_PROXY=" in args
    assert "type=volume,source=soulsteads-ac-demo-data,target=/workspace,volume-nocopy" in args
    state.update(container="demo", running=False, image=args[-2])
elif args[:1] == ["start"]:
    state["running"] = True
elif args[:1] == ["stop"]:
    state["running"] = False
elif args[:1] == ["exec"]:
    assert args[-2:] == ["/bin/echo", "ok"]
    print("ok")
else:
    raise AssertionError(args)
state_file.write_text(json.dumps(state))
""")
    engine.chmod(0o700)
    env = os.environ | {
        "PATH": name + os.pathsep + os.environ["PATH"], "DOCKER_FIXTURE_ROOT": name,
        "DOCKER_HOST": "tcp://example.invalid:2376", "DOCKER_CONTEXT": "unwanted",
    }

    def call(*args, extra=None):
        return subprocess.run(
            [binary, "--runtime", "docker", *args],
            env=env | (extra or {}), capture_output=True, text=True, timeout=8,
        )

    bad = call("init", "demo", image, extra={"FIXTURE_ROOTFUL": "yes"})
    assert bad.returncode == 1 and "rootless daemon" in bad.stderr, bad
    assert len((root / "calls").read_text().splitlines()) == 1
    bad = call("init", "demo", image, extra={"FIXTURE_FOREIGN_DRIVER": "yes"})
    assert bad.returncode == 1 and "plain local driver" in bad.stderr, bad
    assert not any(json.loads(line)[0] == "run" for line in (root / "calls").read_text().splitlines())
    for args in [
        ("init", "demo", image), ("init", "demo", image), ("start", "demo"),
        ("exec", "demo", "--", "/bin/echo", "ok"), ("stop", "demo"), ("status", "demo"),
    ]:
        result = call(*args)
        assert result.returncode == 0, result
    assert result.stdout == "demo: stopped\n"
    calls = [json.loads(x) for x in (root / "calls").read_text().splitlines()]
    assert sum(c[0] == "run" for c in calls) == sum(c[0] == "create" for c in calls) == 1
    print("Docker test double: local endpoint, rootless gate, volume ownership, idempotent enrollment, lifecycle and exec passed.")
