//! Agent Computer's first browser slice: an offline, sandboxed Chromium run.
use super::{GuestResult, Result, Workspace, guest_exec};
use std::process::Command;

#[derive(Clone)]
pub(super) enum Target {
    Container(Workspace),
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    MicrovmGuest,
}

impl Target {
    pub(super) fn status(&self) -> Result<serde_json::Value> {
        match self {
            Self::Container(w) => Ok(serde_json::json!({"workspace":w.id,"running":w.running()?})),
            #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
            Self::MicrovmGuest => Ok(serde_json::json!({"workspace":"microvm","running":true})),
        }
    }

    pub(super) fn command(&self, _interactive: bool) -> Result<Command> {
        match self {
            Self::Container(w) => {
                if !w.running()? {
                    return Err("start the assigned workspace before opening Chromium".into());
                }
                let mut command = w.runtime.command()?;
                command.args([
                    "exec",
                    "-i",
                    "--user=1000:1000",
                    "--workdir=/workspace",
                    &w.container,
                ]);
                Ok(command)
            }
            #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
            Self::MicrovmGuest => Ok(guest_command(_interactive)),
        }
    }

    pub(super) fn page(&self, file: &str) -> Result<String> {
        let url = local_file(file)?;
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        if matches!(self, Self::MicrovmGuest) {
            let meta = std::fs::symlink_metadata(std::path::Path::new("/workspace").join(file))
                .map_err(|_| "choose an existing regular HTML file inside the microVM workspace")?;
            if !meta.is_file() {
                return Err(
                    "choose a regular HTML file, not a symlink, inside the microVM workspace"
                        .into(),
                );
            }
        }
        Ok(url)
    }

    pub(super) fn profile(&self, name: &str) -> Result<String> {
        let flag = profile_path(name)?;
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        if matches!(self, Self::MicrovmGuest) {
            use std::os::unix::fs::MetadataExt;
            let parent = std::path::Path::new("/workspace/.agent-computer-browser");
            let dir = std::fs::symlink_metadata(parent)
                .map_err(|_| "guest browser profile directory is unavailable")?;
            if !dir.is_dir() || dir.mode() & 0o077 != 0 {
                return Err("guest browser profile directory is not private".into());
            }
            match std::fs::symlink_metadata(parent.join(name)) {
                Ok(m) if m.is_dir() && m.uid() == dir.uid() && m.mode() & 0o077 == 0 => {}
                Ok(_) => {
                    return Err(
                        "choose a private guest browser profile directory, not a symlink".into(),
                    );
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => return Err("cannot inspect the guest browser profile".into()),
            }
        }
        Ok(flag)
    }

    fn run(&self, argv: &[&str]) -> Result<GuestResult> {
        match self {
            Self::Container(w) => guest_exec(w, argv),
            #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
            Self::MicrovmGuest => {
                let mut cmd = guest_command(false);
                cmd.args(argv);
                super::capture_workspace_command(cmd, None, super::MAX_OUTPUT)
            }
        }
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn guest_command(interactive: bool) -> Command {
    // The host has no launcher for this target. It is created only by the
    // unprivileged guest entrypoint bound to the VM's dedicated virtio port.
    let mut cmd = Command::new(if interactive {
        "/bin/sh"
    } else {
        "/bin/timeout"
    });
    if !interactive {
        cmd.args(["-k", "2", "30"]);
    }
    cmd.current_dir("/workspace")
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", "/workspace")
        .env("LANG", "C.UTF-8");
    cmd
}

pub(super) const CHROMIUM: &str = "/usr/bin/chromium";

pub(super) fn probe(w: &Workspace) -> Result<GuestResult> {
    probe_at(&Target::Container(w.clone()))
}

pub(super) fn probe_at(w: &Target) -> Result<GuestResult> {
    w.run(&[CHROMIUM, "--version"])
}

pub(super) fn local_file(file: &str) -> Result<String> {
    if file.len() > 96
        || !(file.ends_with(".html") || file.ends_with(".htm"))
        || !file
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        || !file
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return Err("choose an HTML file in the workspace root by filename only".into());
    }
    Ok(format!("file:///workspace/{file}"))
}

pub(super) fn profile_path(profile: &str) -> Result<String> {
    if profile.len() > 32
        || !profile
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_lowercase)
        || !profile
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err("profile name must start with a lowercase letter and contain only letters, digits, or hyphens".into());
    }
    Ok(format!(
        "--user-data-dir=/workspace/.agent-computer-browser/{profile}"
    ))
}

pub(super) fn render(w: &Workspace, profile: &str, file: &str) -> Result<GuestResult> {
    render_at(&Target::Container(w.clone()), profile, file)
}

pub(super) fn render_at(w: &Target, profile: &str, file: &str) -> Result<GuestResult> {
    let url = w.page(file)?;
    let profile = w.profile(profile)?;
    // Keep the browser sandbox enabled; no live debugging listener or host browser profile.
    w.run(&[
        CHROMIUM,
        "--headless",
        "--no-first-run",
        "--dump-dom",
        &profile,
        &url,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn does_not_accept_remote_urls_or_host_paths() {
        assert_eq!(
            local_file("report-v1.html").unwrap(),
            "file:///workspace/report-v1.html"
        );
        for value in [
            "https://example.invalid",
            "file:///etc/test.html",
            "../a.html",
            "dir/a.html",
            "a%2fb.html",
            "a.html#hash",
            "-f.html",
        ] {
            assert!(local_file(value).is_err(), "{value}");
        }
        assert!(profile_path("reports-01").unwrap().ends_with("/reports-01"));
        for value in ["", "../other", "-flag", "a/b", "Chrome", "a b"] {
            assert!(profile_path(value).is_err(), "{value}");
        }
    }
}
