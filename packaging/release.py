#!/usr/bin/env python3
"""Bind the four native artifact sets to one GitHub Actions run and attempt."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tomllib

ROOT = Path(__file__).resolve().parents[1]
VERSION = tomllib.loads((ROOT / "Cargo.toml").read_text())["package"]["version"]
TAG = f"v{VERSION}"
TARGETS = {
    "x86_64-unknown-linux-gnu": "amd64",
    "aarch64-unknown-linux-gnu": "arm64",
    "x86_64-apple-darwin": None,
    "aarch64-apple-darwin": None,
}


def names(target):
    result = [f"agent-computer-{TAG}-{target}.tar.gz"]
    if arch := TARGETS[target]:
        result.append(f"agent-computer_{VERSION}-1_{arch}.deb")
    return result


def digest(path):
    if path.is_symlink() or not path.is_file() or path.stat().st_size <= 0:
        raise ValueError(f"Expected a nonempty regular file at {path}")
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def exact(folder, wanted):
    if folder.is_symlink() or not folder.is_dir() or {p.name for p in folder.iterdir()} != set(wanted):
        raise ValueError(f"Unexpected files, missing inputs or invalid directory at {folder}")


def identity():
    env = os.environ
    commit = env["GITHUB_SHA"]
    event = env["GITHUB_EVENT_NAME"]
    if event not in {"pull_request", "workflow_dispatch"}:
        raise ValueError("Unexpected build event")
    if not re.fullmatch("[a-f0-9]{40}", commit):
        raise ValueError("Missing checkout identity")
    if event == "workflow_dispatch" and (
        env["GITHUB_REF"] != "refs/heads/main" or env["EXPECTED_SHA"] != commit
    ):
        raise ValueError("Dispatch must target the selected main revision")
    for key in ("GITHUB_RUN_ID", "GITHUB_RUN_ATTEMPT"):
        if not re.fullmatch("[1-9][0-9]*", env[key]):
            raise ValueError(f"Invalid {key}")
    return {
        "event": event,
        "revision": commit,
        "run": env["GITHUB_RUN_ID"],
        "attempt": env["GITHUB_RUN_ATTEMPT"],
        "ref": env["GITHUB_REF"],
        "version": VERSION,
        "cargo_lock_sha256": digest(ROOT / "Cargo.lock"),
    }


def write_record(folder, record):
    with (folder / "provenance.json").open("x", encoding="utf-8", newline="\n") as out:
        json.dump(record, out, indent=2, sort_keys=True)
        out.write("\n")


def record(folder, target):
    exact(folder, names(target))
    files = {name: digest(folder / name) for name in names(target)}
    write_record(folder, {**identity(), "target": target, "files": files})


def collect(matrix, output):
    expected = identity()
    folders = {f"agent-computer-{expected['attempt']}-{target}": target for target in TARGETS}
    exact(matrix, folders)
    platforms = {}
    payloads = {}
    for sub, target in folders.items():
        path = matrix / sub
        exact(path, [*names(target), "provenance.json"])
        manifest = path / "provenance.json"
        digest(manifest)
        files = {name: digest(path / name) for name in names(target)}
        if json.loads(manifest.read_bytes()) != {**expected, "target": target, "files": files}:
            raise ValueError(f"Wrong run, target or payload digest for {target}")
        platforms[target] = files
        payloads.update({name: path / name for name in files})
    output.mkdir()
    for name, source in payloads.items():
        shutil.copyfile(source, output / name)
    write_record(output, {**expected, "platforms": platforms})
    lines = [f"{digest(f)}  {f.name}\n" for f in sorted(output.iterdir())]
    (output / "SHA256SUMS").write_text("".join(lines), encoding="ascii", newline="\n")


def verify_published():
    env = os.environ
    repo = env["GITHUB_REPOSITORY"]
    rid = env["RELEASE_ID"]
    if (env["RELEASE_TAG"] != TAG or not re.fullmatch("[0-9]+", rid)
            or not re.fullmatch(r"[a-zA-Z0-9_.-]+/[a-zA-Z0-9_.-]+", repo)):
        raise ValueError("Unexpected release identity")
    release = json.loads(subprocess.check_output(
        ["gh", "api", f"repos/{repo}/releases/{rid}"], timeout=30
    ))
    if (str(release["id"]) != rid or release["tag_name"] != TAG
            or release["draft"] or release["prerelease"]):
        raise ValueError("Expected a published stable release")
    ref = "refs/tags/" + TAG
    listing = subprocess.check_output(
        ["git", "ls-remote", f"https://github.com/{repo}.git", ref, ref + "^{}"],
        text=True, timeout=30,
    )
    refs = {line.split()[1]: line.split()[0] for line in listing.splitlines()}
    if refs.get(ref + "^{}", refs.get(ref)) != env["GITHUB_SHA"]:
        raise ValueError("Tag did not resolve to this source revision")
    assets = release["assets"]
    expected = sorted(["provenance.json", *[f for target in TARGETS for f in names(target)]])
    if sorted(a["name"] for a in assets) != sorted([*expected, "SHA256SUMS"]):
        raise ValueError("Expected exactly eight assets")
    by_name = {a["name"]: a for a in assets}
    for a in assets:
        if (a["state"] != "uploaded" or a["size"] <= 0
                or not re.fullmatch(r"sha256:[a-f0-9]{64}", a.get("digest") or "")):
            raise ValueError("Incomplete release asset")
    checksums = subprocess.check_output(
        ["curl", "--fail", "--silent", "--show-error", "--location", "--proto", "=https",
         "--proto-redir", "=https", "--max-filesize", "8192", "--max-time", "25",
         f"https://github.com/{repo}/releases/download/{TAG}/SHA256SUMS"], timeout=30
    )
    if ("sha256:" + hashlib.sha256(checksums).hexdigest() != by_name["SHA256SUMS"]["digest"]
            or checksums != "".join(f"{by_name[f]['digest'][7:]}  {f}\n" for f in expected).encode()):
        raise ValueError("Published checksums differ from the uploaded files")
    print(f"Verified {repo} {TAG}, all eight assets and exact release tag")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="action", required=True)
    package = commands.add_parser("record")
    package.add_argument("folder", type=Path)
    package.add_argument("target", choices=TARGETS)
    aggregate = commands.add_parser("collect")
    aggregate.add_argument("matrix", type=Path)
    aggregate.add_argument("output", type=Path)
    commands.add_parser("verify-published")
    args = parser.parse_args()
    if args.action == "record":
        record(args.folder, args.target)
    elif args.action == "collect":
        collect(args.matrix, args.output)
    else:
        verify_published()
