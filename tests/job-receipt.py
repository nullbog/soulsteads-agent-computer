"""Exercise the operator CLI with an isolated Podman protocol fixture."""
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time

binary = Path(sys.argv[1]).resolve()

with tempfile.TemporaryDirectory() as folder:
    root = Path(folder).resolve()
    # First use can start under a newly created directory chain.
    receipts = root / "fresh" / "nested" / "receipts"
    receipts.mkdir(mode=0o700, parents=True)
    trace = root / "dispatches"
    command = root / "podman"
    command.write_text("#!" + sys.executable + "\n" + """
from pathlib import Path
import os, sys, time

args = sys.argv[1:]
assert args.pop(0) == "--remote=false"
assert not Path(os.environ["JOB_TEST_FORBID_ENGINE"]).exists(), args
if args[:2] == ["info", "--format"]:
    print({"{{.Host.Security.Rootless}}":"true","{{.Host.CgroupsVersion}}":"v2"}[args[2]])
elif args[1:3] == ["inspect", "--format"]:
    if args[3] == "{{.State.Running}}":
        if race := os.environ.get("RACE_PREFLIGHT"):
            gate = Path(race)
            with gate.open("a") as file:
                file.write("ready\\n")
            until = time.monotonic() + 5
            while len(gate.read_text().splitlines()) < 2:
                assert time.monotonic() < until, "second preflight did not arrive"
                time.sleep(0.01)
        print("false" if os.environ.get("STOPPED") else "true")
    else:
        print("example")
elif args[0] == "exec":
    assert args[1:8] == ["--user=1000:1000","--workdir=/workspace",
        "soulsteads-ac-example","/bin/timeout","-k","2","30"], args
    assert args[8] == "/bin/echo"
    with Path(os.environ["JOB_TEST_TRACE"]).open("a") as file:
        file.write(args[9] + "\\n")
    if args[9] == "interrupted":
        until = time.monotonic() + 8
        while not Path(os.environ["JOB_TEST_RELEASE"]).exists() and time.monotonic() < until:
            time.sleep(0.02)
    print("synthetic-run-output")
    sys.exit(7 if args[9] == "failed" else 0)
else:
    raise AssertionError(args)
""")
    command.chmod(0o700)
    env = os.environ | {
        "PATH": str(root) + os.pathsep + os.environ["PATH"],
        "JOB_TEST_TRACE": str(trace),
        "JOB_TEST_RELEASE": str(root / "release"),
        "JOB_TEST_FORBID_ENGINE": str(root / "forbid-engine"),
    }

    def cli(*args, **options):
        return subprocess.run([binary, *args], env=env, capture_output=True,
                              text=True, timeout=5, **options)

    def status(job, workspace="example", runtime="podman"):
        # No runtime command is available to the observer.
        child = subprocess.run([binary, "--runtime", runtime, "job", "status",
                                receipts, workspace, job], env=env | {"PATH": ""},
                               capture_output=True, text=True, check=True, timeout=5)
        return json.loads(child.stdout)

    def run_args(job, label, directory=receipts):
        return ["job", "run", directory, "example", job, "--", "/bin/echo", label]

    assert status("ready") == {"state": "not_reserved"}
    env["STOPPED"] = "1"
    assert cli(*run_args("ready", "must-not-dispatch")).returncode != 0
    del env["STOPPED"]
    assert status("ready") == {"state": "not_reserved"}
    assert not trace.exists()
    assert cli(*run_args("ready", "completed"), check=True).stdout == "synthetic-run-output\n"
    assert status("ready") == {"state": "runtime_exited", "exit_code": 0}
    assert status("ready", workspace="other") == {"state": "not_reserved"}
    assert status("ready", runtime="docker") == {"state": "not_reserved"}
    duplicate = cli(*run_args("ready", "must-not-dispatch"))
    assert duplicate.returncode != 0 and "not rerunning" in duplicate.stderr

    failed = cli(*run_args("failed", "failed"))
    assert failed.returncode == 7, (failed.stdout, failed.stderr)
    assert status("failed") == {"state": "runtime_exited", "exit_code": 7}

    loose = root / "loose"
    loose.mkdir()
    loose.chmod(0o755)
    alias = root / "alias"
    alias.symlink_to(receipts, target_is_directory=True)
    for directory in (loose, str(alias) + "/", "relative"):
        assert cli(*run_args("invalid", "must-not-dispatch", directory)).returncode != 0
    assert cli(*run_args("../escape", "must-not-dispatch")).returncode != 0

    with subprocess.Popen([binary, *run_args("interrupted", "interrupted")],
                          env=env, start_new_session=True,
                          stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL) as owner:
        try:
            until = time.monotonic() + 5
            while "interrupted" not in trace.read_text().splitlines():
                assert time.monotonic() < until, "fixture dispatch was never reached"
                time.sleep(0.02)
            assert status("interrupted") == {"state": "outcome_unknown"}
            concurrent = cli(*run_args("interrupted", "must-not-dispatch"))
            assert concurrent.returncode != 0 and "not rerunning" in concurrent.stderr
            owner.kill()
            owner.wait(timeout=5)
            assert status("interrupted") == {"state": "outcome_unknown"}
            assert cli(*run_args("interrupted", "must-not-dispatch")).returncode != 0
        finally:
            try:
                os.killpg(owner.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass

    # Force both contenders to pass the initial lookup before either can reserve.
    race_env = env | {"RACE_PREFLIGHT": str(root / "race")}
    with subprocess.Popen([binary, *run_args("race", "race-winner")],
                          env=race_env, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as a:
        with subprocess.Popen([binary, *run_args("race", "race-winner")],
                              env=race_env, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as b:
            exits = []
            for child in (a, b):
                stdout, stderr = child.communicate(timeout=8)
                exits.append((child.returncode, stdout, stderr))
            assert sum(code == 0 for code, _, _ in exits) == 1, exits
            assert any(code != 0 and b"not rerunning" in stderr
                       for code, _, stderr in exits), exits
    assert status("race") == {"state": "runtime_exited", "exit_code": 0}

    def mcp_receipt(workspace, expected=None, job=None):
        argv = [binary, "mcp", workspace]
        if job is not None:
            argv += ["--read-job", receipts, job]
        with subprocess.Popen(argv, env=env, text=True, stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE) as child:
            sequence = 0
            def send(method, params=None, notify=False):
                nonlocal sequence
                sequence += 1
                request = {"jsonrpc": "2.0", "method": method}
                if params is not None:
                    request["params"] = params
                if not notify:
                    request["id"] = sequence
                child.stdin.write(json.dumps(request) + "\n")
                child.stdin.flush()
                if not notify:
                    reply = json.loads(child.stdout.readline())
                    assert reply["id"] == sequence, reply
                    return reply["result"]
            gate = root / "forbid-engine"
            try:
                send("initialize", {"protocolVersion": "2025-11-25", "capabilities": {},
                                    "clientInfo": {"name": "receipt-fixture", "version": "1"}})
                send("notifications/initialized", notify=True)
                gate.touch()
                names = [t["name"] for t in send("tools/list")["tools"]]
                assert names == ["computer_status"] + (["job_status"] if job is not None else [])
                result = send("tools/call", {"name": "job_status"})
                if job is None:
                    assert result["isError"], result
                else:
                    assert not result["isError"], result
                    assert json.loads(result["content"][0]["text"]) == expected, result
                for selector in ({"job_id": "failed"}, {"workspace": "other"}, {"receipt_dir": str(root)}):
                    assert send("tools/call", {"name": "job_status", "arguments": selector})["isError"]
                child.stdin.close()
                assert child.wait(timeout=5) == 0
            finally:
                gate.unlink(missing_ok=True)
                if child.poll() is None:
                    child.kill()

    mcp_receipt("example")
    mcp_receipt("example", {"state": "runtime_exited", "exit_code": 7}, "failed")
    mcp_receipt("example", {"state": "not_reserved"}, "never-started")
    for _ in range(2):
        mcp_receipt("example", {"state": "runtime_exited", "exit_code": 0}, "ready")
        mcp_receipt("example", {"state": "outcome_unknown"}, "interrupted")
    for flags in (("--read-job",), ("--read-job", receipts, "../other"),
                  ("--read-job", loose, "ready"), ("--read-job", receipts, "ready", "--read-job", receipts, "failed")):
        assert cli("mcp", "example", *flags).returncode != 0

    assert trace.read_text().splitlines() == ["completed", "failed", "interrupted", "race-winner"]
    saved = [p.read_bytes() for p in receipts.rglob("*") if p.is_file()]
    assert sorted(saved) == [b"\0", b"\0", b"\7"], saved
    print("Verified CLI job exit receipts and no replay after owner interruption (runtime fixture).")
