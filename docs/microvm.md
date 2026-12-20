# Opt-in KVM microVM preview

Agent Computer can launch an offline Linux guest with a separate kernel on an
**x86-64 Linux host**. This is a foreground operator console, not yet a
container replacement for MCP, guest command execution, artifact transfer, or
browser automation. Podman and Docker are unchanged.

## Prepare the host and guest

Install your distribution's QEMU system emulator and microvm firmware (on
Debian-family systems the emulator package is `qemu-system-x86`). The CLI uses
`/usr/bin/qemu-system-x86_64`. Your ordinary user must have read/write access to
`/dev/kvm`. Do not run Agent Computer with sudo. The CLI does not install
packages, change permissions, download images, or fall back to software
emulation. KVM is Linux-only: a macOS binary does not provide KVM support.

Use a guest kernel and image from a source you trust. Prepare a physical
directory owned by your current user with mode 0700; use a separate directory
and disk per workspace. Inside it, place:

- `kernel`: an x86-64 Linux bootable kernel image (bzImage).
- `root.raw`: a **private copy** of a raw, writable ext4 root filesystem, with
  no partition table and with its own init and serial-console login. The guest
  sees it as `/dev/vda`. Do not rename a qcow2 file or use an existing mounted
  disk as this image. The file must be sector-aligned and no larger than 32 GiB.
- Optional `initrd`: the trusted matching initial RAM disk. The kernel or its
  initrd must supply virtio MMIO, virtio block, ext4, and an ISA serial console.

Use mode 0600 for these files. Symlinks, hardlinks, special files and shared
permission bits are refused. Keep the bundle and its parent path under your
control; don't let other processes modify it while the VM runs.

## Check, boot, and return

```sh
agent-computer microvm doctor
agent-computer microvm check "$HOME/agent-computers/example"
agent-computer microvm run "$HOME/agent-computers/example"
```

`doctor` starts a paused machine with no guest disk and verifies through a
private QEMU management pipe that KVM is actually enabled. `check` only
validates local file and directory constraints, not whether the guest boots.
`run` uses one vCPU, 512 MiB of guest RAM, an interactive serial console, and
an exclusive host lock on the raw disk. No NIC, host directory, host socket,
credential, or management port is presented to the guest. Only run trusted
guest images; this developer preview is not a service for mutually untrusted
tenants. On completion, shut down inside the guest before leaving the terminal.

To qualify real persistence, start a disposable guest, write a unique file,
shut down cleanly, and boot the **same** bundle again to read back its exact
bytes. A second guest using a separate freshly prepared disk must not have
that file. Compile-time and mocked launch checks do not count as a KVM boot.
The [QEMU microvm guide](https://www.qemu.org/docs/master/system/i386/microvm.html)
describes the machine and kernel requirements.
