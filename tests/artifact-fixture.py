"""Execute the exact read script against a disposable directory, not a container."""
import os
import subprocess
import sys

script, marker, name, *rest = sys.argv[1:]
assert marker in ("artifact-read", "artifact-import")
assert script.count("/workspace/") == (2 if marker == "artifact-import" else 1)
argv = ["/bin/sh", "-c",
        script.replace("/workspace/", os.environ["AC_FIXTURE_WORKSPACE"] + "/"),
        marker, name, *rest]
if marker == "artifact-import" and os.environ.get("AC_FIXTURE_SHORT_INPUT") == "1":
    # Simulate a transport that silently gives the guest a shorter stream.
    sys.exit(subprocess.run(argv, input=sys.stdin.buffer.read()[:-1]).returncode)
os.execv(argv[0], argv)
