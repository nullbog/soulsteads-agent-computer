"""Exercise the installed CLI's operator-only validation without requiring KVM."""
import errno
import os
from pathlib import Path
import platform
import selectors
import socket
import subprocess
import sys
import tempfile
import time

binary = Path(sys.argv[1]).resolve()
def run(*args):
    return subprocess.run([binary, "microvm", *args], text=True, capture_output=True, timeout=12)

def read_exact_stdout(pipe, length):
    deadline = time.monotonic() + 5
    response = bytearray()
    with selectors.DefaultSelector() as ready:
        ready.register(pipe, selectors.EVENT_READ)
        while len(response) < length:
            remaining = deadline - time.monotonic()
            if remaining <= 0 or not ready.select(remaining):
                raise TimeoutError("no complete response on relay stdout")
            try:
                chunk = os.read(pipe.fileno(), length - len(response))
            except BlockingIOError:
                continue
            if not chunk:
                raise EOFError("relay stdout closed before the response arrived")
            response.extend(chunk)
    return bytes(response)


def check_relay(server, bundle):
    print("Relay fixture: start child", flush=True)
    stage = "accept the relay socket"
    with tempfile.TemporaryFile() as diagnostic:
        relay = subprocess.Popen(
            [binary, "microvm", "browser-mcp", bundle],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=diagnostic,
        )
        try:
            os.set_blocking(relay.stdout.fileno(), False)
            connection, _ = server.accept()
            with connection:
                connection.settimeout(5)
                with connection.makefile("rb") as received:
                    for request_id in (1, 2):
                        request = f'{{"id":{request_id}}}\n'.encode()
                        answer = f'{{"id":{request_id},"result":{{}}}}\n'.encode()
                        stage = f"forward request {request_id} from stdin"
                        print(f"Relay fixture: {stage}", flush=True)
                        relay.stdin.write(request)
                        relay.stdin.flush()
                        assert received.readline(len(request) + 1) == request
                        stage = f"forward response {request_id} to stdout"
                        print(f"Relay fixture: {stage}", flush=True)
                        if request_id == 2:
                            part = answer[:4]
                            stage = "forward a partial second response without waiting for a newline"
                            print(f"Relay fixture: {stage}", flush=True)
                            connection.sendall(part)
                            assert read_exact_stdout(relay.stdout, len(part)) == part
                            answer = answer[len(part):]
                            stage = "forward the remainder of the second response"
                        connection.sendall(answer)
                        assert read_exact_stdout(relay.stdout, len(answer)) == answer
                    stage = "observe socket EOF after stdin closes"
                    print(f"Relay fixture: {stage}", flush=True)
                    relay.stdin.close()
                    assert received.read(1) == b""
                    stage = "wait for a clean child exit"
                    assert relay.wait(timeout=5) == 0
        except (OSError, EOFError, AssertionError, subprocess.TimeoutExpired) as error:
            diagnostic.seek(0)
            stderr = diagnostic.read(4096).decode(errors="replace").strip()
            raise AssertionError(f"Relay fixture failed while trying to {stage}: {error}; stderr: {stderr or '(empty)'}") from error
        finally:
            if relay.poll() is None:
                relay.kill()
                relay.wait(timeout=2)
            relay.stdin.close()
            relay.stdout.close()
    print("Unix socket relay repeated request, split response and EOF passed.", flush=True)


print("Checking microVM CLI and bundle gates.", flush=True)
assert run("--help").returncode == 0
if platform.system() != "Linux" or platform.machine() not in {"x86_64", "AMD64"}:
    assert "x86_64 Linux" in run("doctor").stderr
    sys.exit(0)

with tempfile.TemporaryDirectory() as folder:
    root = Path(folder).resolve()
    bundle = root / "example,workspace"
    bundle.mkdir(mode=0o700)
    def write(name, data):
        file = bundle / name
        file.write_bytes(data)
        file.chmod(0o600)
        return file
    kernel = write("kernel", b"synthetic kernel marker")
    disk = write("root.raw", b"\0" * 4096)
    result = run("check", bundle)
    assert result.returncode == 0 and "guest boot and KVM have not been checked" in result.stdout, result
    result = run("run", bundle)
    assert result.returncode != 0 and "operator terminal" in result.stderr, result
    alias = root / "alias"
    alias.symlink_to(bundle)
    assert "physical bundle path" in run("check", alias).stderr
    alias.unlink()
    other = root / "extra"
    os.link(disk, other)
    assert "one link" in run("check", bundle).stderr
    other.unlink()
    disk.chmod(0o644)
    assert "private" in run("check", bundle).stderr
    disk.chmod(0o600)
    disk.write_bytes(b"\0" * 4097)
    assert "512-byte sectors" in run("check", bundle).stderr
    disk.write_bytes(b"\0" * 4096)
    kernel.rename(other)
    kernel.symlink_to(other)
    assert "regular file" in run("check", bundle).stderr
    kernel.unlink()
    other.rename(kernel)
    (bundle / "initrd").symlink_to(root / "absent")
    assert "regular file" in run("check", bundle).stderr
    assert run("mcp", bundle).returncode != 0
    assert run("guest-browser").returncode != 0
    (bundle / "initrd").unlink()
    assert "without spaces or commas" in run("browser-mcp", bundle).stderr
    browser_bundle = root / "browser"
    bundle.rename(browser_bundle)
    bundle = browser_bundle
    assert "no browser socket" in run("browser-mcp", bundle).stderr
    socket_path = bundle / "browser.sock"
    socket_path.write_bytes(b"not a socket")
    assert "non-socket" in run("browser-mcp", bundle).stderr
    socket_path.unlink()
    try:
        server = socket.socket(socket.AF_UNIX)
    except PermissionError as exc:
        if "--require-socket" in sys.argv or exc.errno not in {errno.EPERM, errno.EACCES}:
            raise
        print("Unix socket relay not exercised: this sandbox forbids AF_UNIX sockets.")
    else:
        with server:
            server.settimeout(5)
            server.bind(str(socket_path))
            server.listen(1)
            check_relay(server, bundle)
if not Path("/dev/kvm").exists():
    print("Checking the missing KVM device diagnostic.", flush=True)
    result = run("doctor")
    assert result.returncode != 0 and "/dev/kvm" in result.stderr, result
print("KVM bundle validation, terminal gate and missing-device refusal passed.")
