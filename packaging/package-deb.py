#!/usr/bin/env python3
"""Package the same native CLI and notices used in the Linux archive."""

import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib

PROJECT = Path(__file__).resolve().parents[1]
ARCH = {"Advanced Micro Devices X86-64": "amd64", "AArch64": "arm64"}


def runtime(binary):
    info = subprocess.check_output(
        ["readelf", "-WhdV", binary], text=True, env={**os.environ, "LC_ALL": "C"}
    )
    machine = re.search(r"^\s*Machine:\s*(.+)$", info, re.M)
    if not machine or machine[1].strip() not in ARCH or "ELF64" not in info:
        raise SystemExit("Expected an amd64 or arm64 ELF executable")
    required = set(re.findall(r"\(NEEDED\).*?\[(.*?)\]", info))
    unknown = required - {
        "libc.so.6", "libm.so.6", "librt.so.1", "libpthread.so.0",
        "libdl.so.2", "libgcc_s.so.1", "libatomic.so.1", "libresolv.so.2",
        "ld-linux-x86-64.so.2", "ld-linux-aarch64.so.1",
    }
    if unknown or "libc.so.6" not in required:
        raise SystemExit(f"Check runtime dependencies {sorted(required)}")
    versions = re.findall(r"\bGLIBC_([0-9]+(?:\.[0-9]+)+)\b", info)
    if "GLIBC_ABI_DT_RELR" in info:
        versions.append("2.36")
    minimum = max(versions, key=lambda v: tuple(map(int, v.split("."))))
    dependencies = [f"libc6 (>= {minimum})"]
    if "libgcc_s.so.1" in required:
        dependencies.append("libgcc-s1")
    if "libatomic.so.1" in required:
        dependencies.append("libatomic1")
    return ARCH[machine[1].strip()], ", ".join(dependencies)


def main(binary, output):
    if not binary.is_file() or binary.is_symlink():
        raise SystemExit("Expected the native executable")
    arch, depends = runtime(binary)
    version = tomllib.loads((PROJECT / "Cargo.toml").read_text())["package"]["version"]
    output.mkdir(exist_ok=True)
    dest = output / f"agent-computer_{version}-1_{arch}.deb"
    with tempfile.TemporaryDirectory(dir=output) as folder:
        root = Path(folder) / "stage"
        control = root / "DEBIAN"
        bindir = root / "usr/bin"
        docs = root / "usr/share/doc/agent-computer"
        for path in (control, bindir, docs):
            path.mkdir(parents=True)
        shutil.copyfile(binary, bindir / "agent-computer")
        shutil.copyfile(PROJECT / "LICENSE", docs / "copyright")
        for file in ("THIRD-PARTY-NOTICES", "THIRD-PARTY-NOTICES.sha256"):
            shutil.copyfile(PROJECT / file, docs / file)
        (control / "control").write_text(
            f"Package: agent-computer\nVersion: {version}-1\nArchitecture: {arch}\n"
            f"Depends: {depends}\nSection: utils\nPriority: optional\n"
            "Maintainer: Soulsteads <soulsteads@gmail.com>\n"
            "Homepage: https://github.com/soulsteads/soulsteads-agent-computer\n"
            "Description: CLI for persistent agent workspaces on Linux\n"
        )
        for item in (root, *root.rglob("*")):
            item.chmod(0o755 if item.is_dir() or item.parent == bindir else 0o644)
        temp = Path(folder) / "built.deb"
        subprocess.run(
            ["dpkg-deb", "--root-owner-group", "-Zxz", "--build", root, temp],
            check=True, stdout=subprocess.DEVNULL,
        )
        os.link(temp, dest)
    print(dest.resolve())


if __name__ == "__main__":
    if len(sys.argv) != 3:
        raise SystemExit("Usage: package-deb.py BINARY OUTPUT_DIR")
    main(Path(sys.argv[1]), Path(sys.argv[2]))
