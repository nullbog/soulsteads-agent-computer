use super::{Result, Workspace};
use std::process::{Command, Output, Stdio};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Runtime {
    Podman,
    Docker,
}

impl Runtime {
    pub(super) fn parse(name: &str) -> Result<Self> {
        match name {
            "podman" => Ok(Self::Podman),
            "docker" => Ok(Self::Docker),
            _ => Err("runtime must be podman or docker".into()),
        }
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Podman => "Podman",
            Self::Docker => "Docker",
        }
    }

    pub(super) fn command(self) -> Result<Command> {
        match self {
            Self::Podman => {
                let mut command = Command::new("podman");
                command.arg("--remote=false");
                Ok(command)
            }
            Self::Docker => {
                let output = Command::new("id")
                    .arg("-u")
                    .output()
                    .map_err(|e| format!("could not determine the operator UID: {e}"))?;
                let uid = String::from_utf8(output.stdout).map_err(|_| "invalid operator UID")?;
                let uid = uid
                    .trim()
                    .parse::<u32>()
                    .map_err(|_| "invalid operator UID")?;
                if !output.status.success() || uid == 0 {
                    return Err("rootless Docker must be used from a non-root Linux account".into());
                }
                let mut command = Command::new("docker");
                // Do not inherit a context, rootful endpoint, or TCP/SSH connection.
                command
                    .arg(format!("--host=unix:///run/user/{uid}/docker.sock"))
                    .env_remove("DOCKER_CONTEXT")
                    .env_remove("DOCKER_HOST")
                    .env_remove("DOCKER_TLS")
                    .env_remove("DOCKER_TLS_VERIFY")
                    .env_remove("DOCKER_CERT_PATH")
                    .env_remove("DOCKER_API_VERSION");
                Ok(command)
            }
        }
    }

    fn raw(self, args: &[&str]) -> Result<Output> {
        self.command()?
            .args(args)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("could not run local {}: {e}", self.name()))
    }

    fn failure(self, output: &Output) -> String {
        let message = String::from_utf8_lossy(&output.stderr);
        format!(
            "{} exited {}: {}",
            self.name(),
            output.status,
            message.trim()
        )
    }

    pub(super) fn checked(self, args: &[&str]) -> Result<String> {
        let out = self.raw(args)?;
        if !out.status.success() {
            return Err(self.failure(&out));
        }
        String::from_utf8(out.stdout)
            .map(|s| s.trim().to_owned())
            .map_err(|_| format!("{} returned invalid UTF-8", self.name()))
    }

    pub(super) fn exists(self, kind: &str, name: &str) -> Result<bool> {
        if self == Self::Podman {
            let out = self.raw(&[kind, "exists", name])?;
            return match out.status.code() {
                Some(0) => Ok(true),
                Some(1) => Ok(false),
                _ => Err(self.failure(&out)),
            };
        }
        if kind == "image" {
            self.checked(&["image", "inspect", "--format", "{{.Id}}", name])
                .map_err(|e| {
                    format!("preload the pinned Docker image in local storage first: {e}")
                })?;
            return Ok(true);
        }
        // The names are generated from a validated Workspace ID. Require the
        // exact output as well; Docker's filter behavior varies by object kind.
        let filter = match kind {
            "container" => format!("name={name}"),
            "volume" => format!("name={name}"),
            _ => return Err("unexpected object kind".into()),
        };
        let out = match kind {
            "container" => self.checked(&[
                "container",
                "ls",
                "--all",
                "--filter",
                &filter,
                "--format",
                "{{.Names}}",
            ]),
            "volume" => {
                self.checked(&["volume", "ls", "--filter", &filter, "--format", "{{.Name}}"])
            }
            _ => unreachable!(),
        }?;
        Ok(out.lines().any(|line| line == name))
    }

    pub(super) fn doctor(self) -> Result<()> {
        if !cfg!(target_os = "linux") {
            return Err("this preview runs container workspaces on Linux only".into());
        }
        match self {
            Self::Podman => {
                if self.checked(&["info", "--format", "{{.Host.Security.Rootless}}"])? != "true" {
                    return Err("refusing to use Podman without rootless mode".into());
                }
                if self.checked(&["info", "--format", "{{.Host.CgroupsVersion}}"])? != "v2" {
                    return Err("rootless cgroup v2 is required for the workspace limits".into());
                }
            }
            Self::Docker => {
                let data = self.checked(&["info", "--format", "{{json .SecurityOptions}}"])?;
                let options: Vec<String> = serde_json::from_str(&data)
                    .map_err(|_| "could not verify Docker rootless mode")?;
                if !options
                    .iter()
                    .any(|x| x.split(',').any(|part| part == "name=rootless"))
                {
                    return Err("refusing to use Docker without a local rootless daemon".into());
                }
                if self.checked(&["info", "--format", "{{.CgroupVersion}}/{{.CgroupDriver}}"])?
                    != "2/systemd"
                {
                    return Err(
                        "Docker requires cgroup v2 and an active systemd cgroup driver".into(),
                    );
                }
            }
        }
        Ok(())
    }

    pub(super) fn volume_spec(self, w: &Workspace<'_>) -> String {
        match self {
            Self::Podman => format!("{}:/workspace:U", w.volume),
            Self::Docker => format!(
                "type=volume,source={},target=/workspace,volume-nocopy",
                w.volume
            ),
        }
    }

    pub(super) fn volume_policy(self, volume: &str) -> Result<()> {
        if self == Self::Docker
            && self.checked(&[
                "volume",
                "inspect",
                "--format",
                "{{.Driver}}|{{len .Options}}",
                volume,
            ])? != "local|0"
        {
            return Err(
                "Docker workspace volumes must use the plain local driver without mount options"
                    .into(),
            );
        }
        Ok(())
    }

    pub(super) fn engine_create_flags(self) -> &'static [&'static str] {
        match self {
            Self::Podman => &["--http-proxy=false", "--userns=keep-id:uid=1000,gid=1000"],
            Self::Docker => &[
                "--env=HTTP_PROXY=",
                "--env=http_proxy=",
                "--env=HTTPS_PROXY=",
                "--env=https_proxy=",
                "--env=FTP_PROXY=",
                "--env=ftp_proxy=",
                "--env=ALL_PROXY=",
                "--env=all_proxy=",
                "--env=NO_PROXY=",
                "--env=no_proxy=",
            ],
        }
    }

    pub(super) fn prepare_volume(self, w: &Workspace<'_>, image: &str) -> Result<()> {
        if self == Self::Podman {
            return Ok(());
        }
        // Docker rootless maps container root to the operator, not host root.
        // A one-shot helper gets CHOWN only, no network, no other mounts,
        // no writable root, and changes only the volume root (not its files).
        let volume = self.volume_spec(w);
        let mut args = vec![
            "run",
            "--rm",
            "--pull=never",
            "--network=none",
            "--read-only",
            "--cap-drop=ALL",
            "--cap-add=CHOWN",
            "--security-opt=no-new-privileges",
            "--pids-limit=16",
            "--memory=64m",
            "--cpus=1",
            "--user=0:0",
            "--mount",
            &volume,
            "--entrypoint=/bin/timeout",
        ];
        args.extend(self.engine_create_flags());
        // The pinned image is supplied by the operator and already in local storage.
        args.extend([
            image,
            "-k",
            "2",
            "10",
            "/bin/chown",
            "1000:1000",
            "/workspace",
        ]);
        self.checked(&args)?;
        Ok(())
    }
}
