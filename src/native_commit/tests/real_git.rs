//! The same with real Git, as gwz-core runs it when it is needed: what the tests
//! compare with.

use std::path::Path;
use std::process::Command;

use crate::error::Error;
use crate::native_commit::{TagOutcome, verify};
use crate::object_id::ObjectId;

fn run(command: &mut Command, what: &str) -> Result<(), Error> {
    let output = command
        .output()
        .map_err(|err| Error::operation(format!("failed to run {what}: {err}")))?;
    if !output.status.success() {
        return Err(Error::operation(format!(
            "{what} failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(())
}

pub(super) fn commit(path: &Path, message: &str) -> Result<ObjectId, Error> {
    let before = verify::head(path)?;
    let mut command = Command::new("git");
    command.arg("-C").arg(path).args(["commit", "-m", message]);
    run(&mut command, "git commit")?;
    let after: ObjectId = verify::head_after(path, "git commit")?
        .ok_or_else(|| Error::operation("HEAD is unborn after commit"))?;
    if Some(after) == before {
        return Err(Error::operation("git commit did not advance HEAD"));
    }
    Ok(after)
}

pub(super) fn tag_create(
    path: &Path,
    name: &str,
    message: Option<&str>,
) -> Result<TagOutcome, Error> {
    let mut command = Command::new("git");
    command.arg("-C").arg(path).arg("tag");
    if let Some(message) = message {
        command.args(["-a", "-m", message]);
    }
    command.arg(name);
    run(&mut command, "git tag")?;
    verify::tag_created(path, name)
}

pub(super) fn tag_delete(path: &Path, name: &str) -> Result<(), Error> {
    let mut command = Command::new("git");
    command.arg("-C").arg(path).arg("tag").arg("-d").arg(name);
    run(&mut command, "git tag -d")?;
    verify::tag_deleted(path, name)
}
