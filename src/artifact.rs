//! Transfer explicitly selected, bounded files at the workspace boundary.
use super::{MAX_OUTPUT, Result, Workspace, guest_exec_with_input, guest_exec_with_limits};
use std::io::Read;

const BINARY_LIMIT: usize = 2 * 1024 * 1024;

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
exec /bin/head -c "$2" <&3
"#;

fn read_bytes(workspace: &Workspace, name: &str, limit: usize, cap_name: &str) -> Result<Vec<u8>> {
    validate_name(name)?;
    let one_past_limit = (limit + 1).to_string();
    let result = guest_exec_with_limits(
        workspace,
        &[
            "/bin/sh",
            "-c",
            READ,
            "artifact-read",
            name,
            &one_past_limit,
        ],
        None,
        limit,
    )?;
    if result.code != 0 {
        return Err("cannot read the approved artifact as a regular workspace file".into());
    }
    if result.truncated {
        return Err(format!(
            "artifact exceeds the {cap_name} limit; no partial content returned"
        ));
    }
    Ok(result.out)
}

pub(super) fn read(workspace: &Workspace, name: &str) -> Result<String> {
    String::from_utf8(read_bytes(workspace, name, MAX_OUTPUT, "32 KiB text")?)
        .map_err(|_| "artifact is not valid UTF-8".into())
}

pub(super) fn export(workspace: &Workspace, name: &str) -> Result<Vec<u8>> {
    read_bytes(workspace, name, BINARY_LIMIT, "2 MiB export")
}

/// Consume at most one byte beyond the limit, before starting any guest command.
pub(super) fn bounded_input(input: impl Read, binary: bool) -> Result<Vec<u8>> {
    let (limit, cap_name) = if binary {
        (BINARY_LIMIT, "2 MiB binary")
    } else {
        (MAX_OUTPUT, "32 KiB text")
    };
    let mut data = Vec::new();
    input
        .take(limit as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|e| format!("could not read artifact stdin: {e}"))?;
    if data.len() > limit {
        return Err(format!("artifact exceeds the {cap_name} limit"));
    }
    if !binary {
        std::str::from_utf8(&data).map_err(|_| "artifact is not valid UTF-8")?;
    }
    Ok(data)
}

const IMPORT: &str = r#"
umask 077
file="/workspace/$1"
tmp=$(/bin/mktemp -d /workspace/.agent-computer-import.XXXXXXXX) || exit 74
trap '/bin/rm -f -- "$tmp/data"; /bin/rmdir -- "$tmp"' EXIT
/bin/cat >"$tmp/data" || exit 74
actual=$(/bin/wc -c <"$tmp/data") || exit 74
[ "$actual" -eq "$2" ] || exit 74
# A hard link on the same workspace volume publishes the completed file
# without replacing an existing file or following an existing target directory.
# The staging link is removed on exit.
if ! /bin/ln -T -- "$tmp/data" "$file"; then
    if [ -e "$file" ] || [ -L "$file" ]; then exit 73; fi
    exit 74
fi
"#;

pub(super) fn import(workspace: &Workspace, name: &str, data: Vec<u8>) -> Result<()> {
    validate_name(name)?;
    let expected_size = data.len().to_string();
    let result = guest_exec_with_input(
        workspace,
        &[
            "/bin/sh",
            "-c",
            IMPORT,
            "artifact-import",
            name,
            &expected_size,
        ],
        Some(data),
    )?;
    match result.code {
        0 => Ok(()),
        73 => Err("artifact already exists; import did not replace it".into()),
        124 | 125 | 137 | 143 => Err("artifact import outcome unknown; inspect the workspace before retrying".into()),
        _ => Err("could not publish the artifact; inspect the workspace and check the guest image utilities".into()),
    }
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
