//! Agent Computer's first browser slice: an offline, sandboxed Chromium run.
use super::{GuestResult, Result, Workspace, guest_exec};

pub(super) const CHROMIUM: &str = "/usr/bin/chromium";

pub(super) fn probe(w: &Workspace) -> Result<GuestResult> {
    guest_exec(w, &[CHROMIUM, "--version"])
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
    let url = local_file(file)?;
    let profile = profile_path(profile)?;
    // Keep the browser sandbox enabled; no live debugging listener or host browser profile.
    guest_exec(
        w,
        &[
            CHROMIUM,
            "--headless",
            "--no-first-run",
            "--dump-dom",
            &profile,
            &url,
        ],
    )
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
