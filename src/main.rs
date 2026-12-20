mod artifact;
mod browser;
mod browser_session;
#[cfg(target_os = "linux")]
mod browser_web;
mod job_receipt;
mod mcp;
mod microvm;
mod runtime;

use runtime::Runtime;

use std::env;
use std::io::{self, Read, Write};
use std::process::{ExitCode, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

const OWNER: &str = "io.soulsteads.agent-computer.workspace";
const IMAGE: &str = "io.soulsteads.agent-computer.image";
const HELP: &str = "Agent Computer (Linux developer preview)
Usage (prefix a command with --runtime docker to use rootless Docker):
  agent-computer doctor
  agent-computer microvm doctor
  agent-computer microvm check <bundle>
  agent-computer microvm run <bundle> [--allow-browser]
  agent-computer microvm browser-mcp <bundle>
  agent-computer init <workspace> <registry/image@sha256:digest>
  agent-computer start <workspace>
  agent-computer status <workspace>
  agent-computer stop <workspace>
  agent-computer exec <workspace> -- <command> [args...]
  agent-computer job run <receipt-dir> <workspace> <job-id> -- <command> [args...]
  agent-computer job status <receipt-dir> <workspace> <job-id>
  agent-computer mcp <workspace> [--allow-exec] [--allow-browser] [--browser-web <new-key-file>] [--read-artifact <filename>] [--read-job <receipt-dir> <job-id>]
  agent-computer artifact read <workspace> <filename>
  agent-computer artifact export <workspace> <filename> > local-file
  agent-computer artifact import <workspace> <filename> [--binary] < local-file
  agent-computer browser status <workspace>
  agent-computer browser render <workspace> <profile> <file.html>

Preload a trusted image with /bin/sleep and /bin/timeout before init (Docker also needs /bin/chown). Nothing is pulled implicitly.
Workspace names use up to 32 lowercase ASCII letters, digits, or hyphens.";

type Result<T> = std::result::Result<T, String>;

#[derive(Clone)]
struct Workspace {
    id: String,
    runtime: Runtime,
    container: String,
    volume: String,
}

impl Workspace {
    fn new(id: &str, runtime: Runtime) -> Result<Self> {
        let bytes = id.as_bytes();
        if bytes.is_empty()
            || bytes.len() > 32
            || !bytes[0].is_ascii_alphanumeric()
            || bytes
                .iter()
                .any(|b| !(b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-'))
        {
            return Err("invalid workspace name; see --help".into());
        }
        Ok(Self {
            id: id.to_owned(),
            runtime,
            container: format!("soulsteads-ac-{id}"),
            volume: format!("soulsteads-ac-{id}-data"),
        })
    }

    fn inspect(&self, kind: &str, name: &str, field: &str) -> Result<String> {
        self.runtime
            .checked(&[kind, "inspect", "--format", field, name])
    }

    fn owned(&self, kind: &str, name: &str) -> Result<()> {
        let labels = match kind {
            "container" => ".Config.Labels",
            "volume" => ".Labels",
            _ => return Err("unexpected object kind".into()),
        };
        let format = format!(r#"{{{{ index {labels} "{OWNER}" }}}}"#);
        if self.inspect(kind, name, &format)? != self.id {
            return Err(format!(
                "refusing to use a {kind} that is not enrolled: {name}"
            ));
        }
        if kind == "volume" {
            self.runtime.volume_policy(name)?;
        }
        Ok(())
    }

    fn both_owned(&self) -> Result<()> {
        self.owned("container", &self.container)?;
        self.owned("volume", &self.volume)
    }

    fn init(&self, image: &str) -> Result<()> {
        validate_image(image)?;
        if self.runtime.exists("container", &self.container)? {
            self.both_owned()?;
            let format = format!(r#"{{{{ index .Config.Labels "{IMAGE}" }}}}"#);
            if self.inspect("container", &self.container, &format)? != image {
                return Err("workspace already exists with a different image".into());
            }
            return Ok(());
        }
        if !self.runtime.exists("image", image)? {
            return Err("pinned image is not in local runtime storage; preload it first".into());
        }
        let owner_label = format!("{OWNER}={}", self.id);
        let image_label = format!("{IMAGE}={image}");
        if !self.runtime.exists("volume", &self.volume)? {
            self.runtime
                .checked(&["volume", "create", "--label", &owner_label, &self.volume])?;
        }
        self.owned("volume", &self.volume)?;
        self.runtime.prepare_volume(self, image)?;
        let volume = self.runtime.volume_spec(self);
        let mut args = vec![
            "create",
            "--name",
            &self.container,
            "--label",
            &owner_label,
            "--label",
            &image_label,
            "--pull=never",
            "--network=none",
            "--read-only",
            "--cap-drop=ALL",
            "--security-opt=no-new-privileges",
            "--user=1000:1000",
            "--pids-limit=128",
            "--memory=512m",
            "--cpus=1",
            if self.runtime == Runtime::Docker {
                "--mount"
            } else {
                "--volume"
            },
            &volume,
            "--workdir=/workspace",
            "--entrypoint=/bin/sleep",
        ];
        args.extend(self.runtime.engine_create_flags());
        args.extend([image, "2147483647"]);
        self.runtime.checked(&args)?;
        self.both_owned()
    }

    fn running(&self) -> Result<bool> {
        self.both_owned()?;
        match self
            .inspect("container", &self.container, "{{.State.Running}}")?
            .as_str()
        {
            "true" => Ok(true),
            "false" => Ok(false),
            _ => Err("runtime returned an unknown container state".into()),
        }
    }
}

const MAX_OUTPUT: usize = 32 * 1024;

struct GuestResult {
    code: u8,
    out: Vec<u8>,
    err: Vec<u8>,
    truncated: bool,
}

fn drain(mut input: impl Read, limit: usize) -> io::Result<(Vec<u8>, bool)> {
    let mut kept = Vec::new();
    let mut truncated = false;
    let mut chunk = [0; 4096];
    loop {
        let n = input.read(&mut chunk)?;
        if n == 0 {
            return Ok((kept, truncated));
        }
        let take = n.min(limit - kept.len());
        kept.extend_from_slice(&chunk[..take]);
        truncated |= take < n;
    }
}

fn args_within_limits(argv: &[&str]) -> bool {
    !argv.is_empty()
        && argv.len() <= 64
        && !argv[0].is_empty()
        && !argv[0].starts_with('-')
        && argv.iter().all(|s| !s.contains('\0') && s.len() <= 4096)
        && argv.iter().map(|s| s.len()).sum::<usize>() <= 16384
}

fn guest_exec(workspace: &Workspace, argv: &[&str]) -> Result<GuestResult> {
    guest_exec_with_input(workspace, argv, None)
}

fn guest_exec_with_input(
    workspace: &Workspace,
    argv: &[&str],
    input: Option<Vec<u8>>,
) -> Result<GuestResult> {
    guest_exec_with_limits(workspace, argv, input, MAX_OUTPUT)
}

fn guest_exec_with_limits(
    workspace: &Workspace,
    argv: &[&str],
    input: Option<Vec<u8>>,
    output_limit: usize,
) -> Result<GuestResult> {
    if !args_within_limits(argv) {
        return Err("invalid or oversized guest command arguments".into());
    }
    if !workspace.running()? {
        return Err("workspace is stopped; ask the operator to start it".into());
    }
    let mut command = workspace.runtime.command()?;
    command
        .arg("exec")
        .args(input.is_some().then_some("-i"))
        .args([
            "--user=1000:1000",
            "--workdir=/workspace",
            &workspace.container,
            "/bin/timeout",
            "-k",
            "2",
            "30",
        ])
        .args(argv);
    capture_workspace_command(command, input, output_limit)
}

fn capture_workspace_command(
    mut command: std::process::Command,
    input: Option<Vec<u8>>,
    output_limit: usize,
) -> Result<GuestResult> {
    let mut child = command
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("could not launch runtime exec: {e}"))?;
    let input_done = input.map(|data| {
        let mut stdin = child.stdin.take().expect("piped stdin");
        let (tx, rx) = mpsc::sync_channel(1);
        thread::spawn(move || {
            let sent = stdin.write_all(&data);
            drop(stdin);
            let _ = tx.send(sent);
        });
        rx
    });
    let out = child.stdout.take().expect("piped stdout");
    let err = child.stderr.take().expect("piped stderr");
    let (out_tx, out_rx) = mpsc::sync_channel(1);
    let (err_tx, err_rx) = mpsc::sync_channel(1);
    thread::spawn(move || {
        let _ = out_tx.send(drain(out, output_limit));
    });
    thread::spawn(move || {
        let _ = err_tx.send(drain(err, MAX_OUTPUT));
    });
    let deadline = Instant::now() + Duration::from_secs(36);
    let unknown = "guest command outcome unknown; inspect its output files before retrying";
    let status = loop {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(unknown.into());
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => thread::sleep(Duration::from_millis(20)),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(unknown.into());
            }
        }
    };
    let (out, out_truncated) = out_rx
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .map_err(|_| unknown)?
        .map_err(|_| unknown)?;
    let (err, err_truncated) = err_rx
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .map_err(|_| unknown)?
        .map_err(|_| unknown)?;
    let code = status
        .code()
        .and_then(|c| u8::try_from(c).ok())
        .ok_or(unknown)?;
    if let Some(input_done) = input_done {
        let sent = input_done
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(|_| unknown)?;
        if code == 0 && sent.is_err() {
            return Err(
                "guest input was not fully delivered; inspect the artifact before retrying".into(),
            );
        }
    }
    Ok(GuestResult {
        code,
        out,
        err,
        truncated: out_truncated || err_truncated,
    })
}

fn validate_image(image: &str) -> Result<()> {
    let valid = image.split_once("@sha256:").is_some_and(|(name, digest)| {
        let registry = name.split('/').next().unwrap_or("");
        name.contains('/')
            && registry.contains('.')
            && registry
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b".-_/".contains(&b))
            && !name
                .split('/')
                .any(|p| p.is_empty() || matches!(p, "." | ".."))
            && digest.len() == 64
            && digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    });
    if !valid {
        return Err("use a fully qualified image pinned as registry/image@sha256:digest".into());
    }
    Ok(())
}

fn print_guest(result: GuestResult) -> Result<u8> {
    io::stdout()
        .write_all(&result.out)
        .map_err(|e| e.to_string())?;
    io::stderr()
        .write_all(&result.err)
        .map_err(|e| e.to_string())?;
    if result.truncated {
        eprintln!("agent-computer: guest output truncated (32 KiB per stream)");
    }
    if matches!(result.code, 124 | 125 | 137 | 143) {
        eprintln!(
            "agent-computer: inspect workspace state before retrying a timed-out or interrupted command"
        );
    }
    Ok(result.code)
}

fn run(args: &[String]) -> Result<u8> {
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    if let ["microvm", rest @ ..] = args.as_slice() {
        return microvm::run(rest);
    }
    let (runtime, args) = match args.as_slice() {
        ["--runtime", runtime, rest @ ..] => (Runtime::parse(runtime)?, rest),
        rest => (Runtime::Podman, rest),
    };
    match args {
        [] | ["--help" | "-h" | "help"] => println!("{HELP}"),
        ["--version" | "-V"] => println!("agent-computer {}", env!("CARGO_PKG_VERSION")),
        ["doctor"] => {
            runtime.doctor()?;
            println!("ready: local rootless {} with cgroup v2", runtime.name());
        }
        ["init", id, image] => {
            let workspace = Workspace::new(id, runtime)?;
            validate_image(image)?;
            runtime.doctor()?;
            workspace.init(image)?;
            println!("enrolled: {id}");
        }
        ["mcp", id, flags @ ..] => {
            let mut allow_exec = false;
            let mut allow_browser = false;
            let mut browser_web = None;
            let mut artifact = None;
            let mut read_job = None;
            let mut flags = flags.iter().copied();
            while let Some(flag) = flags.next() {
                match flag {
                    "--allow-exec" if !allow_exec => allow_exec = true,
                    "--allow-browser" if !allow_browser => allow_browser = true,
                    "--browser-web" if browser_web.is_none() => {
                        browser_web = Some(
                            flags
                                .next()
                                .ok_or("--browser-web needs a new key-file path")?,
                        );
                    }
                    "--read-artifact" if artifact.is_none() => {
                        let name = flags.next().ok_or("--read-artifact needs a filename")?;
                        artifact::validate_name(name)?;
                        artifact = Some(name.to_owned());
                    }
                    "--read-job" if read_job.is_none() => {
                        let dir = flags
                            .next()
                            .ok_or("--read-job needs a receipt directory and job ID")?;
                        let job = flags
                            .next()
                            .ok_or("--read-job needs a receipt directory and job ID")?;
                        read_job = Some((dir, job));
                    }
                    _ => return Err("invalid or repeated MCP option; see --help".into()),
                }
            }
            if browser_web.is_some()
                && (!cfg!(target_os = "linux")
                    || runtime != Runtime::Podman
                    || !allow_browser
                    || allow_exec
                    || artifact.is_some()
                    || read_job.is_some())
            {
                return Err(
                    "--browser-web requires Linux Podman and --allow-browser, without other grants"
                        .into(),
                );
            }
            let workspace = Workspace::new(id, runtime)?;
            let receipt = read_job
                .map(|(dir, job)| job_receipt::Receipt::new(dir, &workspace, job))
                .transpose()?;
            runtime.doctor()?;
            mcp::serve(
                &workspace,
                allow_exec,
                allow_browser,
                artifact,
                receipt,
                browser_web,
            )?;
        }
        ["artifact", "import", id, name] | ["artifact", "import", id, name, "--binary"] => {
            artifact::validate_name(name)?;
            let workspace = Workspace::new(id, runtime)?;
            let binary = args.last() == Some(&"--binary");
            let input = artifact::bounded_input(io::stdin().lock(), binary)?;
            runtime.doctor()?;
            artifact::import(&workspace, name, input)?;
            println!("imported: {name}");
        }
        ["artifact", "read", id, name] => {
            artifact::validate_name(name)?;
            let workspace = Workspace::new(id, runtime)?;
            runtime.doctor()?;
            let content = artifact::read(&workspace, name)?;
            io::stdout()
                .lock()
                .write_all(content.as_bytes())
                .map_err(|e| format!("could not write artifact: {e}"))?;
        }
        ["artifact", "export", id, name] => {
            artifact::validate_name(name)?;
            if std::io::IsTerminal::is_terminal(&io::stdout()) {
                return Err(
                    "redirect artifact bytes to a file or pipe; terminal output is refused".into(),
                );
            }
            let workspace = Workspace::new(id, runtime)?;
            runtime.doctor()?;
            let bytes = artifact::export(&workspace, name)?;
            io::stdout()
                .lock()
                .write_all(&bytes)
                .map_err(|e| format!("could not write artifact: {e}"))?;
        }
        ["browser", "status", id] => {
            let workspace = Workspace::new(id, runtime)?;
            runtime.doctor()?;
            return print_guest(browser::probe(&workspace)?);
        }
        ["browser", "render", id, profile, file] => {
            let workspace = Workspace::new(id, runtime)?;
            runtime.doctor()?;
            return print_guest(browser::render(&workspace, profile, file)?);
        }
        ["job", "status", root, id, job] => {
            let workspace = Workspace::new(id, runtime)?;
            println!(
                "{}",
                job_receipt::Receipt::new(root, &workspace, job)?.status()?
            );
        }
        ["job", "run", root, id, job, "--", argv @ ..] => {
            if !args_within_limits(argv) {
                return Err("invalid or oversized guest command arguments".into());
            }
            let workspace = Workspace::new(id, runtime)?;
            let receipt = job_receipt::Receipt::new(root, &workspace, job)?;
            receipt.require_unused()?;
            runtime.doctor()?;
            if !workspace.running()? {
                return Err("workspace is stopped; ask the operator to start it".into());
            }
            receipt.reserve()?;
            let result = guest_exec(&workspace, argv)?;
            receipt.record_exit(result.code)?;
            return print_guest(result);
        }
        ["exec", id, "--", argv @ ..] => {
            let workspace = Workspace::new(id, runtime)?;
            runtime.doctor()?;
            return print_guest(guest_exec(&workspace, argv)?);
        }
        [operation @ ("start" | "status" | "stop"), id] => {
            let workspace = Workspace::new(id, runtime)?;
            runtime.doctor()?;
            let running = workspace.running()?;
            match (*operation, running) {
                ("start", false) => {
                    runtime.checked(&["start", &workspace.container])?;
                    if !workspace.running()? {
                        return Err("workspace did not stay running".into());
                    }
                }
                ("stop", true) => {
                    runtime.checked(&["stop", "--time", "5", &workspace.container])?;
                    if workspace.running()? {
                        return Err("workspace is still running after stop".into());
                    }
                }
                _ => {}
            }
            let state = if (*operation == "start") || (*operation == "status" && running) {
                "running"
            } else {
                "stopped"
            };
            println!("{id}: {state}");
        }
        _ => return Err("invalid command or arguments; see --help".into()),
    }
    Ok(0)
}

fn main() -> ExitCode {
    match run(&env::args().skip(1).collect::<Vec<_>>()) {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("agent-computer: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_names_are_bounded_and_unambiguous() {
        for id in ["a", "agent-12", "2", "a1234567890123456789012345678901"] {
            assert!(Workspace::new(id, Runtime::Podman).is_ok());
        }
        for id in ["", ".", "-a", "A", "a_b", "a/b", "é", &"a".repeat(33)] {
            assert!(Workspace::new(id, Runtime::Podman).is_err());
        }
        let a = Workspace::new("alpha", Runtime::Podman).unwrap();
        assert_ne!(a.container, a.volume);
    }

    #[test]
    fn capture_drains_beyond_its_return_limit() {
        assert_eq!(drain(&b"abcdef"[..], 3).unwrap(), (b"abc".to_vec(), true));
        assert_eq!(drain(&b"abc"[..], 3).unwrap(), (b"abc".to_vec(), false));
    }

    #[test]
    fn executable_and_argument_limit() {
        assert!(args_within_limits(&["/bin/echo", "-n", "ok"]));
        assert!(!args_within_limits(&["-f"]));
        assert!(!args_within_limits(&[""]));
        assert!(!args_within_limits(&["echo", &"a".repeat(4097)]));
        assert!(!args_within_limits(&vec!["x"; 65]));
    }

    #[test]
    fn only_qualified_digest_references_are_accepted() {
        let hash = "a".repeat(64);
        assert!(validate_image(&format!("docker.io/library/busybox@sha256:{hash}")).is_ok());
        for name in [
            "busybox",
            "-docker.io/busybox",
            "docker.io/../busybox",
            "docker.io//busybox",
            "docker.io/busybox:latest",
        ] {
            assert!(validate_image(&format!("{name}@sha256:{hash}")).is_err());
        }
        assert!(validate_image("docker.io/library/busybox:latest").is_err());
        assert!(validate_image("docker.io/library/busybox@sha256:short").is_err());
    }
}
