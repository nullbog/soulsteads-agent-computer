//! Operator-only foreground KVM microVM preview. Never exposed as an MCP tool.
use crate::Result;

const HELP: &str = "Experimental Linux x86_64 KVM microVMs (operator terminal only).
  agent-computer microvm doctor
  agent-computer microvm check <bundle>
  agent-computer microvm run <bundle>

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
        io::{self, IsTerminal, Write},
        os::unix::{
            fs::{FileTypeExt, MetadataExt},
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

    fn common() -> Command {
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
                "512M",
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

    fn boot(bundle: Bundle) -> Result<Command> {
        let mut command = common();
        let filename = bundle
            .disk
            .to_str()
            .ok_or("bundle path must be valid UTF-8")?;
        let file = json!({"driver":"file","node-name":"workspace-file","filename":filename,"locking":"on"});
        let disk = json!({"driver":"raw","node-name":"workspace-disk","file":"workspace-file"});
        command
            .args(["-serial", "stdio", "-kernel"])
            .arg(bundle.kernel)
            .args(["-append", KERNEL_ARGS, "-blockdev"])
            .arg(file.to_string())
            .args([
                "-blockdev",
                &disk.to_string(),
                "-device",
                "virtio-blk-device,drive=workspace-disk",
            ]);
        if let Some(initrd) = bundle.initrd {
            command.arg("-initrd").arg(initrd);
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
        let mut command = common();
        command.args(["-S", "-serial", "none", "-qmp", "stdio"]);
        probe(command)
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
            ["run", dir] => {
                let bundle = load_bundle(Path::new(dir), operator_uid()?)?;
                if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
                    return Err("microvm run requires an operator terminal; it is not an MCP or background command".into());
                }
                prerequisites()?;
                // QEMU alone holds the disk lock, and directly receives terminal
                // signals. There is no daemon, pidfile or retry after an exit.
                let error = boot(bundle)?.exec();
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
            let cmd = boot(Bundle {
                kernel: "/example/kernel".into(),
                disk: "/example,with comma/root.raw".into(),
                initrd: Some("/example/initrd".into()),
            })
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
