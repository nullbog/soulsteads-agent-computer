//! Operator-only foreground KVM microVM preview. Never exposed as an MCP tool.
use crate::Result;

const HELP: &str = "Experimental Linux x86_64 KVM microVMs (operator terminal only).
  agent-computer microvm doctor
  agent-computer microvm check <bundle>
  agent-computer microvm run <bundle> [--allow-browser]
  agent-computer microvm browser-mcp <bundle>
  agent-computer microvm guest-browser    (inside the guest, on its dedicated port)

An owned private bundle contains kernel, root.raw, and optionally initrd.
No network, host directory mounts, downloads, or software fallback.";

pub(super) fn run(args: &[&str]) -> Result<u8> {
    if matches!(args, [] | ["--help" | "-h" | "help"]) {
        println!("{HELP}");
        return Ok(0);
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        linux::run(args)
    }
    #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
    {
        Err("KVM microVMs require an x86_64 Linux host; container options are unchanged".into())
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod linux {
    use crate::{Result, drain};
    use serde_json::{Value, json};
    use std::{
        fs::{self, OpenOptions},
        io::{self, IsTerminal, Read, Write},
        net::Shutdown,
        os::unix::{
            fs::{FileTypeExt, MetadataExt},
            net::UnixStream,
            process::CommandExt,
        },
        path::{Path, PathBuf},
        process::{Command, Stdio},
        sync::mpsc,
        thread,
        time::{Duration, Instant},
    };

    const QEMU: &str = "/usr/bin/qemu-system-x86_64";
    const KVM: &str = "/dev/kvm";
    const BROWSER_PORT: &str = "org.soulsteads.browser";
    const BROWSER_SOCKET: &str = "browser.sock";
    const MAX_KERNEL: u64 = 128 * 1024 * 1024;
    const MAX_INITRD: u64 = 512 * 1024 * 1024;
    const MAX_DISK: u64 = 32 * 1024 * 1024 * 1024;
    const KERNEL_ARGS: &str = "console=ttyS0 root=/dev/vda rootfstype=ext4 rw rootwait";

    struct Bundle {
        kernel: PathBuf,
        disk: PathBuf,
        initrd: Option<PathBuf>,
    }

    fn operator_uid() -> Result<u32> {
        let status = fs::read_to_string("/proc/self/status")
            .map_err(|_| "cannot determine the Linux operator UID")?;
        let row = status
            .lines()
            .find_map(|line| line.strip_prefix("Uid:"))
            .ok_or("cannot determine the Linux operator UID")?;
        let fields: Vec<_> = row
            .split_ascii_whitespace()
            .map(str::parse::<u32>)
            .collect::<std::result::Result<_, _>>()
            .map_err(|_| "cannot determine the Linux operator UID")?;
        match fields.as_slice() {
            [real, effective, saved, fs]
                if *real != 0 && real == effective && real == saved && real == fs =>
            {
                Ok(*real)
            }
            _ => Err("run microVMs as an ordinary Linux user, not with sudo".into()),
        }
    }

    fn readable_owned_file(
        path: &Path,
        uid: u32,
        min: u64,
        max: u64,
        optional: bool,
    ) -> Result<Option<PathBuf>> {
        let label = path.file_name().and_then(|s| s.to_str()).unwrap_or("file");
        let m = match fs::symlink_metadata(path) {
            Ok(m) => m,
            Err(e) if e.kind() == io::ErrorKind::NotFound && optional => return Ok(None),
            Err(e) => return Err(format!("cannot inspect bundle {label}: {e}")),
        };
        if !m.is_file()
            || m.nlink() != 1
            || m.uid() != uid
            || m.mode() & 0o7077 != 0
            || m.mode() & 0o400 == 0
            || !(min..=max).contains(&m.len())
        {
            return Err(format!(
                "bundle {label} must be a private, owned, readable regular file with one link and size {min}–{max} bytes"
            ));
        }
        Ok(Some(path.to_owned()))
    }

    fn load_bundle(path: &Path, uid: u32) -> Result<Bundle> {
        let resolved = fs::canonicalize(path).map_err(|e| format!("open bundle directory: {e}"))?;
        let absolute = if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()
                .map_err(|e| e.to_string())?
                .join(path)
        };
        if absolute
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
            || resolved != absolute
        {
            return Err("use a physical bundle path without symlinks or parent aliases".into());
        }
        let m = fs::metadata(&resolved).map_err(|e| format!("inspect bundle directory: {e}"))?;
        if !m.is_dir() || m.uid() != uid || m.mode() & 0o7777 != 0o700 {
            return Err("bundle must be an operator-owned mode 0700 directory".into());
        }
        let kernel = readable_owned_file(&resolved.join("kernel"), uid, 1, MAX_KERNEL, false)?
            .ok_or("bundle kernel is missing")?;
        let disk = readable_owned_file(&resolved.join("root.raw"), uid, 4096, MAX_DISK, false)?
            .ok_or("bundle root.raw is missing")?;
        let m = fs::symlink_metadata(&disk).map_err(|e| format!("inspect root.raw: {e}"))?;
        if m.mode() & 0o200 == 0 || m.len() % 512 != 0 {
            return Err("root.raw must be writable and aligned to 512-byte sectors".into());
        }
        let initrd = readable_owned_file(&resolved.join("initrd"), uid, 1, MAX_INITRD, true)?;
        Ok(Bundle {
            kernel,
            disk,
            initrd,
        })
    }

    fn common(browser: bool) -> Command {
        let mut command = Command::new(QEMU);
        command
            .env_clear()
            .env("LC_ALL", "C")
            .current_dir("/")
            .args([
                "-no-user-config",
                "-nodefaults",
                "-machine",
                "microvm,accel=kvm",
                "-cpu",
                "host",
                "-smp",
                "1",
                "-m",
                if browser { "1024M" } else { "512M" },
                "-nic",
                "none",
                "-display",
                "none",
                "-monitor",
                "none",
                "-no-reboot",
                "-sandbox",
                "on,obsolete=deny,elevateprivileges=deny,spawn=deny,resourcecontrol=deny",
            ]);
        command
    }

    fn boot(bundle: Bundle, browser: bool) -> Result<Command> {
        let mut command = common(browser);
        let filename = bundle
            .disk
            .to_str()
            .ok_or("bundle path must be valid UTF-8")?;
        let file = json!({"driver":"file","node-name":"workspace-file","filename":filename,"locking":"on"});
        let disk = json!({"driver":"raw","node-name":"workspace-disk","file":"workspace-file"});
        command
            .args(["-serial", "stdio", "-kernel"])
            .arg(&bundle.kernel)
            .args(["-append", KERNEL_ARGS, "-blockdev"])
            .arg(file.to_string())
            .args([
                "-blockdev",
                &disk.to_string(),
                "-device",
                "virtio-blk-device,drive=workspace-disk",
            ]);
        if let Some(initrd) = &bundle.initrd {
            command.arg("-initrd").arg(initrd);
        }
        if browser {
            let socket = browser_socket(&bundle)?;
            match fs::symlink_metadata(&socket) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Ok(_) => return Err("browser.sock already exists; stop the VM and inspect any stale socket before retrying".into()),
                Err(e) => return Err(format!("cannot inspect the browser socket: {e}")),
            }
            command.args([
                "-chardev",
                &format!(
                    "socket,id=browser,path={},server=on,wait=off",
                    socket.display()
                ),
                "-device",
                "virtio-serial-device,id=browser-bus",
                "-device",
                &format!("virtserialport,bus=browser-bus.0,chardev=browser,name={BROWSER_PORT}"),
            ]);
        }
        Ok(command)
    }

    fn prerequisites() -> Result<()> {
        let m = fs::symlink_metadata(KVM)
            .map_err(|_| "KVM device unavailable: this host does not expose /dev/kvm")?;
        if !m.file_type().is_char_device() {
            return Err("/dev/kvm is not a character device".into());
        }
        OpenOptions::new()
            .read(true)
            .write(true)
            .open(KVM)
            .map_err(|e| format!("cannot access /dev/kvm as this user: {e}"))?;
        if !Path::new(QEMU).is_file() {
            return Err("install your distribution's qemu-system-x86 package; trusted /usr/bin/qemu-system-x86_64 is required".into());
        }
        Ok(())
    }

    fn verified_kvm(bytes: &[u8]) -> bool {
        let mut greeting = false;
        let mut capabilities = false;
        for line in bytes.split(|b| *b == b'\n').filter(|v| !v.is_empty()) {
            let Ok(v) = serde_json::from_slice::<Value>(line) else {
                return false;
            };
            if v.get("error").is_some() {
                return false;
            }
            greeting |= v.get("QMP").is_some_and(Value::is_object);
            capabilities |= greeting && v["id"] == "cap" && v["return"].is_object();
            if greeting && capabilities && v["id"] == "kvm" {
                return v["return"]["present"] == true && v["return"]["enabled"] == true;
            }
        }
        false
    }

    fn probe(mut command: Command) -> Result<()> {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("could not start the QEMU KVM probe: {e}"))?;
        let mut input = child.stdin.take().expect("piped stdin");
        let output = child.stdout.take().expect("piped stdout");
        let (tx, rx) = mpsc::sync_channel(1);
        thread::spawn(move || {
            let _ = tx.send(drain(output, 16 * 1024));
        });
        let deadline = Instant::now() + Duration::from_secs(8);
        let sample = (|| {
            input
                .write_all(
                    concat!(
                        "{\"execute\":\"qmp_capabilities\",\"id\":\"cap\"}\n",
                        "{\"execute\":\"query-kvm\",\"id\":\"kvm\"}\n",
                        "{\"execute\":\"quit\",\"id\":\"quit\"}\n",
                    )
                    .as_bytes(),
                )
                .ok()?;
            // Keep the pipe open until QEMU processes the quit request.
            let status = loop {
                if let Some(status) = child.try_wait().ok()? {
                    break status;
                }
                if Instant::now() >= deadline {
                    return None;
                }
                thread::sleep(Duration::from_millis(20));
            };
            let (bytes, clipped) = rx
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .ok()?
                .ok()?;
            (status.success() && !clipped && verified_kvm(&bytes)).then_some(())
        })();
        if sample.is_none() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(
                "QEMU did not confirm a KVM-enabled microVM; no software fallback was used".into(),
            );
        }
        Ok(())
    }

    fn doctor() -> Result<()> {
        prerequisites()?;
        let mut command = common(false);
        command.args(["-S", "-serial", "none", "-qmp", "stdio"]);
        probe(command)
    }

    fn browser_socket(bundle: &Bundle) -> Result<PathBuf> {
        let socket = bundle.disk.with_file_name(BROWSER_SOCKET);
        let s = socket.to_str().ok_or("browser socket path must be UTF-8")?;
        if s.len() > 100 || !s.bytes().all(|b| b.is_ascii_graphic() && b != b',') {
            return Err(
                "browser socket requires a short physical bundle path without spaces or commas"
                    .into(),
            );
        }
        Ok(socket)
    }

    // Keep interactive data moving while the sender is still open. On Linux,
    // io::copy can use splice on the stdio pipes, which can block a pipe reader
    // while waiting for another socket write.
    fn relay_bytes(mut reader: impl Read, mut writer: impl Write) -> io::Result<()> {
        let mut buffer = [0; 8192];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) => return Ok(()),
                Ok(count) => {
                    writer.write_all(&buffer[..count])?;
                    writer.flush()?;
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            }
        }
    }

    fn relay_browser(bundle: Bundle, uid: u32) -> Result<()> {
        if io::stdin().is_terminal() || io::stdout().is_terminal() {
            return Err("browser-mcp is for a stdio MCP client, not a terminal".into());
        }
        let socket = browser_socket(&bundle)?;
        let m = fs::symlink_metadata(&socket)
            .map_err(|_| "no browser socket; start the VM with --allow-browser and prepare the guest browser service")?;
        if !m.file_type().is_socket() || m.uid() != uid {
            return Err("refusing a foreign or non-socket browser path".into());
        }
        let inbound = UnixStream::connect(&socket)
            .map_err(|e| format!("cannot connect to the VM browser port: {e}"))?;
        let outbound = inbound.try_clone().map_err(|e| e.to_string())?;
        outbound
            .set_write_timeout(Some(Duration::from_secs(8)))
            .map_err(|e| e.to_string())?;
        // One opaque MCP connection; no raw CDP, host command dispatch, or
        // automatic reconnect. EOF tears down both directions.
        thread::spawn(move || {
            let _ = relay_bytes(io::stdin().lock(), &outbound);
            let _ = outbound.shutdown(Shutdown::Both);
        });
        relay_bytes(inbound, io::stdout().lock())
            .map_err(|e| format!("VM browser transport closed: {e}"))?;
        Ok(())
    }

    fn guest_browser(uid: u32) -> Result<()> {
        let device = fs::metadata(format!("/dev/virtio-ports/{BROWSER_PORT}")).map_err(
            |_| "guest-browser requires the dedicated virtio browser port inside the VM",
        )?;
        if !device.file_type().is_char_device()
            || ["/proc/self/fd/0", "/proc/self/fd/1"].iter().any(|fd| {
                !fs::metadata(fd)
                    .is_ok_and(|m| m.file_type().is_char_device() && m.rdev() == device.rdev())
            })
        {
            return Err("both stdin and stdout must be the dedicated guest browser port".into());
        }
        let workspace = Path::new("/workspace");
        let m = fs::symlink_metadata(workspace)
            .map_err(|_| "prepare /workspace inside the guest first")?;
        if !m.is_dir() || m.uid() != uid || m.mode() & 0o022 != 0 {
            return Err(
                "guest /workspace must be a physical working directory owned by the browser user"
                    .into(),
            );
        }
        let profiles = workspace.join(".agent-computer-browser");
        match fs::symlink_metadata(&profiles) {
            Ok(m) if m.is_dir() && m.uid() == uid && m.mode() & 0o077 == 0 => {}
            Ok(_) => {
                return Err(
                    "guest browser profile directory must be private and owned by the browser user"
                        .into(),
                );
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                use std::os::unix::fs::DirBuilderExt;
                fs::DirBuilder::new()
                    .mode(0o700)
                    .create(&profiles)
                    .map_err(|e| {
                        format!("could not prepare the guest browser profile directory: {e}")
                    })?;
            }
            Err(e) => return Err(format!("cannot inspect guest browser profiles: {e}")),
        }
        crate::mcp::serve_guest_browser()
    }

    pub(super) fn run(args: &[&str]) -> Result<u8> {
        match *args {
            ["doctor"] => {
                operator_uid()?;
                doctor()?;
                println!("ready: QEMU microvm with KVM enabled");
            }
            ["check", dir] => {
                load_bundle(Path::new(dir), operator_uid()?)?;
                println!("bundle files accepted; guest boot and KVM have not been checked");
            }
            ["browser-mcp", dir] => {
                let uid = operator_uid()?;
                relay_browser(load_bundle(Path::new(dir), uid)?, uid)?;
            }
            ["guest-browser"] => guest_browser(operator_uid()?)?,
            ["run", dir] | ["run", dir, "--allow-browser"] => {
                let bundle = load_bundle(Path::new(dir), operator_uid()?)?;
                if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
                    return Err("microvm run requires an operator terminal; it is not an MCP or background command".into());
                }
                prerequisites()?;
                // QEMU alone holds the disk lock, and directly receives terminal
                // signals. There is no daemon, pidfile or retry after an exit.
                let error = boot(bundle, args.last() == Some(&"--allow-browser"))?.exec();
                return Err(format!("could not start the microVM: {error}"));
            }
            _ => return Err("invalid microvm command; see microvm --help".into()),
        }
        Ok(0)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn qmp_must_report_kvm_present_and_enabled_after_negotiation() {
            let good = b"{\"QMP\":{}}\n{\"return\":{},\"id\":\"cap\"}\n{\"return\":{\"present\":true,\"enabled\":true},\"id\":\"kvm\"}\n";
            assert!(verified_kvm(good));
            assert!(!verified_kvm(&good[11..]));
            let negative =
                String::from_utf8_lossy(good).replace("\"enabled\":true", "\"enabled\":false");
            assert!(!verified_kvm(negative.as_bytes()));
        }

        #[test]
        fn boot_uses_fixed_isolated_devices_and_raw_exclusive_disk() {
            let cmd = boot(
                Bundle {
                    kernel: "/example/kernel".into(),
                    disk: "/example,with comma/root.raw".into(),
                    initrd: Some("/example/initrd".into()),
                },
                false,
            )
            .unwrap();
            let args: Vec<_> = cmd.get_args().map(|s| s.to_str().unwrap()).collect();
            assert!(
                args.windows(2)
                    .any(|a| a == ["-machine", "microvm,accel=kvm"])
            );
            assert!(args.windows(2).any(|a| a == ["-nic", "none"]));
            assert!(args.windows(2).any(|a| a == ["-monitor", "none"]));
            assert!(args.windows(2).any(|a| a == ["-serial", "stdio"]));
            assert!(args.windows(2).any(|a| a == ["-initrd", "/example/initrd"]));
            assert!(
                !args
                    .iter()
                    .any(|a| ["-qmp", "-virtfs", "-fsdev", "-netdev"].contains(a))
            );
            let blockdev: Vec<Value> = args
                .windows(2)
                .filter(|a| a[0] == "-blockdev")
                .map(|a| serde_json::from_str(a[1]).unwrap())
                .collect();
            assert_eq!(blockdev[0]["filename"], "/example,with comma/root.raw");
            assert_eq!(blockdev[0]["locking"], "on");
            assert_eq!(blockdev[1]["driver"], "raw");
        }

        #[test]
        fn browser_port_requires_explicit_enablement_and_does_not_add_a_network() {
            let sample = || Bundle {
                kernel: "/agent-example/kernel".into(),
                disk: "/agent-example/root.raw".into(),
                initrd: None,
            };
            let off = boot(sample(), false).unwrap();
            assert!(!off.get_args().any(|a| a == "-chardev"));
            let on = boot(sample(), true).unwrap();
            let args: Vec<_> = on.get_args().map(|s| s.to_str().unwrap()).collect();
            assert!(args.windows(2).any(|a| a == ["-nic", "none"]));
            assert!(args.windows(2).any(|a| a == ["-m", "1024M"]));
            assert!(args.contains(&"virtio-serial-device,id=browser-bus"));
            assert!(args.contains(
                &"virtserialport,bus=browser-bus.0,chardev=browser,name=org.soulsteads.browser"
            ));
            assert!(args.contains(
                &"socket,id=browser,path=/agent-example/browser.sock,server=on,wait=off"
            ));
            assert!(
                !args
                    .iter()
                    .any(|a| ["-qmp", "-netdev", "-virtfs", "-fsdev"].contains(a))
            );
        }

        #[test]
        fn actual_probe_process_requires_the_expected_qmp_response() {
            let mut child = Command::new("/bin/sh");
            child.args(["-c", r#"read -r cap && read -r kvm && read -r quit &&
                [ "$kvm" = '{"execute":"query-kvm","id":"kvm"}' ] &&
                printf '%s\n' '{"QMP":{}}' '{"return":{},"id":"cap"}' '{"return":{"present":true,"enabled":true},"id":"kvm"}'"#]);
            assert!(probe(child).is_ok());
            let mut wrong = Command::new("/bin/sh");
            wrong.args(["-c", "read -r x; printf '%s\n' '{}'"]);
            assert!(probe(wrong).is_err());
        }
    }
}
