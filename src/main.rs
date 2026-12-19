use std::env;
use std::process::{Command, ExitCode, Output};

const OWNER: &str = "io.soulsteads.agent-computer.workspace";
const IMAGE: &str = "io.soulsteads.agent-computer.image";
const HELP: &str = "Agent Computer (Linux rootless Podman preview)
Usage:
  agent-computer doctor
  agent-computer init <workspace> <registry/image@sha256:digest>
  agent-computer start <workspace>
  agent-computer status <workspace>
  agent-computer stop <workspace>

Preload a trusted image with /bin/sleep before init. Nothing is pulled implicitly.
Workspace names use up to 32 lowercase ASCII letters, digits, or hyphens.";

type Result<T> = std::result::Result<T, String>;

struct Workspace<'a> {
    id: &'a str,
    container: String,
    volume: String,
}

impl<'a> Workspace<'a> {
    fn new(id: &'a str) -> Result<Self> {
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
            id,
            container: format!("soulsteads-ac-{id}"),
            volume: format!("soulsteads-ac-{id}-data"),
        })
    }

    fn inspect(kind: &str, name: &str, field: &str) -> Result<String> {
        checked(&[kind, "inspect", "--format", field, name])
    }

    fn owned(&self, kind: &str, name: &str) -> Result<()> {
        let labels = match kind {
            "container" => ".Config.Labels",
            "volume" => ".Labels",
            _ => return Err("unexpected object kind".into()),
        };
        let format = format!(r#"{{{{ index {labels} "{OWNER}" }}}}"#);
        if Self::inspect(kind, name, &format)? != self.id {
            return Err(format!(
                "refusing to use a {kind} that is not enrolled: {name}"
            ));
        }
        Ok(())
    }

    fn both_owned(&self) -> Result<()> {
        self.owned("container", &self.container)?;
        self.owned("volume", &self.volume)
    }

    fn init(&self, image: &str) -> Result<()> {
        validate_image(image)?;
        if exists("container", &self.container)? {
            self.both_owned()?;
            let format = format!(r#"{{{{ index .Config.Labels "{IMAGE}" }}}}"#);
            if Self::inspect("container", &self.container, &format)? != image {
                return Err("workspace already exists with a different image".into());
            }
            return Ok(());
        }
        if !exists("image", image)? {
            return Err("pinned image is not in local Podman storage; preload it first".into());
        }
        let owner_label = format!("{OWNER}={}", self.id);
        let image_label = format!("{IMAGE}={image}");
        if !exists("volume", &self.volume)? {
            checked(&["volume", "create", "--label", &owner_label, &self.volume])?;
        }
        self.owned("volume", &self.volume)?;
        let volume = format!("{}:/workspace:U", self.volume);
        checked(&[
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
            "--userns=keep-id:uid=1000,gid=1000",
            "--user=1000:1000",
            "--pids-limit=128",
            "--memory=512m",
            "--cpus=1",
            "--volume",
            &volume,
            "--workdir=/workspace",
            "--entrypoint=/bin/sleep",
            image,
            "2147483647",
        ])?;
        self.both_owned()
    }

    fn running(&self) -> Result<bool> {
        self.both_owned()?;
        match Self::inspect("container", &self.container, "{{.State.Running}}")?.as_str() {
            "true" => Ok(true),
            "false" => Ok(false),
            _ => Err("Podman returned an unknown container state".into()),
        }
    }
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

fn podman(args: &[&str]) -> Result<Output> {
    Command::new("podman")
        .arg("--remote=false")
        .args(args)
        .output()
        .map_err(|e| format!("could not run local Podman: {e}"))
}

fn failure(output: &Output) -> String {
    let message = String::from_utf8_lossy(&output.stderr);
    format!("Podman exited {}: {}", output.status, message.trim())
}

fn checked(args: &[&str]) -> Result<String> {
    let out = podman(args)?;
    if !out.status.success() {
        return Err(failure(&out));
    }
    String::from_utf8(out.stdout)
        .map(|s| s.trim().to_owned())
        .map_err(|_| "Podman returned invalid UTF-8".into())
}

fn exists(kind: &str, name: &str) -> Result<bool> {
    let out = podman(&[kind, "exists", name])?;
    match out.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(failure(&out)),
    }
}

fn doctor() -> Result<()> {
    if !cfg!(target_os = "linux") {
        return Err("this preview runs container workspaces on Linux only".into());
    }
    if checked(&["info", "--format", "{{.Host.Security.Rootless}}"])? != "true" {
        return Err("refusing to use Podman without rootless mode".into());
    }
    if checked(&["info", "--format", "{{.Host.CgroupsVersion}}"])? != "v2" {
        return Err("rootless cgroup v2 is required for the workspace limits".into());
    }
    Ok(())
}

fn run(args: &[String]) -> Result<()> {
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        [] | ["--help" | "-h" | "help"] => println!("{HELP}"),
        ["--version" | "-V"] => println!("agent-computer {}", env!("CARGO_PKG_VERSION")),
        ["doctor"] => {
            doctor()?;
            println!("ready: local rootless Podman with cgroup v2");
        }
        ["init", id, image] => {
            let workspace = Workspace::new(id)?;
            validate_image(image)?;
            doctor()?;
            workspace.init(image)?;
            println!("enrolled: {id}");
        }
        [operation @ ("start" | "status" | "stop"), id] => {
            let workspace = Workspace::new(id)?;
            doctor()?;
            let running = workspace.running()?;
            match (*operation, running) {
                ("start", false) => {
                    checked(&["start", &workspace.container])?;
                    if !workspace.running()? {
                        return Err("workspace did not stay running".into());
                    }
                }
                ("stop", true) => {
                    checked(&["stop", "--time", "5", &workspace.container])?;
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
    Ok(())
}

fn main() -> ExitCode {
    match run(&env::args().skip(1).collect::<Vec<_>>()) {
        Ok(()) => ExitCode::SUCCESS,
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
            assert!(Workspace::new(id).is_ok());
        }
        for id in ["", ".", "-a", "A", "a_b", "a/b", "é", &"a".repeat(33)] {
            assert!(Workspace::new(id).is_err());
        }
        let a = Workspace::new("alpha").unwrap();
        assert_ne!(a.container, a.volume);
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
