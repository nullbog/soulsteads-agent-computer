//! An operator-local no-replay receipt. Not a job runner or a lease.
use crate::{Result, Workspace};
use serde_json::json;
use std::fs::{self, DirBuilder, File, Metadata, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

pub(super) struct Receipt {
    slot: PathBuf,
}

fn private_directory(meta: &Metadata) -> bool {
    meta.is_dir() && meta.permissions().mode() & 0o077 == 0
}

fn sync_directory(path: &Path) -> std::io::Result<()> {
    File::open(path)?.sync_all()
}

// An existing receipt directory may itself have just been created. Flush the
// slot and every directory entry that makes it reachable before dispatching.
fn persist_reservation(
    slot: &Path,
    mut sync: impl FnMut(&Path) -> std::io::Result<()>,
) -> std::io::Result<()> {
    for directory in slot.ancestors() {
        sync(directory)?;
    }
    Ok(())
}

impl Receipt {
    pub(super) fn new(root: &str, workspace: &Workspace, id: &str) -> Result<Self> {
        if id.is_empty()
            || id.len() > 64
            || !id.as_bytes()[0].is_ascii_alphanumeric()
            || !id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err("job ID must use 1–64 lowercase ASCII letters, digits or hyphens".into());
        }
        let requested: PathBuf = Path::new(root).components().collect();
        if !requested.is_absolute()
            || !fs::symlink_metadata(&requested).is_ok_and(|m| private_directory(&m))
        {
            return Err(
                "use an existing absolute private receipt directory (mode 0700), not a symlink"
                    .into(),
            );
        }
        let root = requested
            .canonicalize()
            .map_err(|e| format!("open receipt directory: {e}"))?;
        let runtime = workspace.runtime.name().to_ascii_lowercase();
        let slot = root.join(format!("v1.{runtime}.{}.{id}", workspace.id));
        Ok(Self { slot })
    }

    fn slot_exists(&self) -> Result<bool> {
        match fs::symlink_metadata(&self.slot) {
            Ok(meta) if private_directory(&meta) => Ok(true),
            Ok(_) => Err("invalid job reservation; inspect the receipt directory".into()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
            Err(e) => Err(format!("inspect reservation: {e}")),
        }
    }

    pub(super) fn require_unused(&self) -> Result<()> {
        if self.slot_exists()? {
            return Err(
                "job ID already reserved; use job status and inspect its artifacts; not rerunning"
                    .into(),
            );
        }
        Ok(())
    }

    pub(super) fn reserve(&self) -> Result<()> {
        match DirBuilder::new().mode(0o700).create(&self.slot) {
            Ok(()) => {}
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                return Err("job ID already reserved; use job status; not rerunning".into());
            }
            Err(e) => return Err(format!("reserve job before dispatch: {e}")),
        }
        // Leave the reservation in place on any error, including a failed sync.
        persist_reservation(&self.slot, sync_directory)
            .map_err(|e| format!("persist job reservation; not dispatched: {e}"))
    }

    pub(super) fn record_exit(&self, code: u8) -> Result<()> {
        let publish = || -> std::io::Result<()> {
            let staged = self.slot.join("exit.pending");
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&staged)?;
            file.write_all(&[code])?;
            file.sync_all()?;
            drop(file);
            fs::rename(staged, self.slot.join("exit"))?;
            sync_directory(&self.slot)
        };
        publish().map_err(|e| format!("could not persist the observed runtime exit; use job status and inspect the artifacts: {e}"))
    }

    pub(super) fn status(&self) -> Result<serde_json::Value> {
        if !self.slot_exists()? {
            return Ok(json!({"state":"not_reserved"}));
        }
        let result = self.slot.join("exit");
        match fs::symlink_metadata(&result) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(json!({"state":"outcome_unknown"})),
            Ok(meta)
                if meta.is_file() && meta.len() == 1 && meta.permissions().mode() & 0o077 == 0 =>
            {
                let mut code = [0];
                File::open(result)
                    .and_then(|mut f| f.read_exact(&mut code))
                    .map_err(|e| format!("read job exit receipt: {e}"))?;
                Ok(json!({"state":"runtime_exited","exit_code":code[0]}))
            }
            _ => {
                Err("cannot read a valid exit receipt; do not repeat the job automatically".into())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reservation_syncs_the_slot_and_every_link_up_to_root() {
        let mut seen = Vec::new();
        persist_reservation(Path::new("/one/two/receipts/slot"), |path| {
            seen.push(path.to_path_buf());
            Ok(())
        })
        .unwrap();
        assert_eq!(
            seen,
            [
                "/one/two/receipts/slot",
                "/one/two/receipts",
                "/one/two",
                "/one",
                "/"
            ]
            .map(PathBuf::from)
        );
    }

    #[test]
    fn reservation_propagates_an_ancestor_sync_failure() {
        let mut seen = Vec::new();
        let err = persist_reservation(Path::new("/one/two/receipts/slot"), |path| {
            seen.push(path.to_path_buf());
            if path == Path::new("/one/two") {
                return Err(std::io::Error::other("directory sync failed"));
            }
            Ok(())
        })
        .unwrap_err();
        assert_eq!(err.to_string(), "directory sync failed");
        assert_eq!(seen.last().unwrap(), Path::new("/one/two"));
    }
}
