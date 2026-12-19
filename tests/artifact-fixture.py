"""Execute the exact read script against a disposable directory, not a container."""
import os
import sys

script, marker, name = sys.argv[1:]
assert marker == "artifact-read"
assert script.count("/workspace/") == 1
os.execv("/bin/sh", ["/bin/sh", "-c",
                     script.replace("/workspace/", os.environ["AC_FIXTURE_WORKSPACE"] + "/"),
                     marker, name])
