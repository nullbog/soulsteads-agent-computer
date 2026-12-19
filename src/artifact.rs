//! Read one explicitly approved UTF-8 file from the bound workspace.
use super::{Result, Workspace, guest_exec};

pub(super) fn validate_name(name: &str) -> Result<()> {
    if name.is_empty()
        || name.len() > 128
        || !name.as_bytes()[0].is_ascii_alphanumeric()
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err("artifact must be a simple filename in the workspace root".into());
    }
    Ok(())
}

const READ: &str = r#"
file="/workspace/$1"
[ -f "$file" ] && [ ! -L "$file" ] || exit 66
exec 3<"$file" || exit 66
fd="/proc/$$/fd/3"
[ -f "$fd" ] && [ "$(/bin/readlink "$fd")" = "$file" ] || exit 66
exec /bin/head -c 32769 <&3
"#;

pub(super) fn read(workspace: &Workspace, name: &str) -> Result<String> {
    validate_name(name)?;
    let result = guest_exec(workspace, &["/bin/sh", "-c", READ, "artifact-read", name])?;
    if result.code != 0 {
        return Err("cannot read the approved artifact as a regular workspace file".into());
    }
    if result.truncated {
        return Err("artifact exceeds the 32 KiB text limit; no partial content returned".into());
    }
    String::from_utf8(result.out).map_err(|_| "artifact is not valid UTF-8".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn artifact_names_cannot_select_other_paths() {
        for name in [
            "",
            ".",
            "..",
            "../report",
            "/workspace/report",
            ".hidden",
            "a/b",
            "a b",
            "-a",
            "a\0b",
        ] {
            assert!(validate_name(name).is_err(), "{name:?}");
        }
        assert!(validate_name(&"a".repeat(129)).is_err());
        assert!(validate_name("report_v1.2.html").is_ok());
    }
}
