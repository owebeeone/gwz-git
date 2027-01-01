//! `commit`, `tag_create` and `tag_delete`, exactly as Git does them or not at all.
//!
//! Nothing here starts a program. Each call either does the work over libgit2 or answers
//! [`Answer::NeedsGit`] before it has changed anything, with the [`Reason`]: a hook, signing, an
//! identity that only Git can derive, a setting whose effect libgit2 does not have. The caller
//! then runs `git`, or says what it was needed for. `commit -a` is Git's alone (operator
//! decision of 2026-10-13), so there is no such call.
//!
//! The caller gives the capture of the process environment as a [`GitEnvironment`].

use std::path::Path;

use crate::error::Error;
use crate::object_id::ObjectId;

mod config_view;
mod environment;
mod exec;
mod hooks;
mod ident;
mod index_lock;
mod message;
mod plan;
mod reason;
mod system_config;
mod verify;

pub use environment::GitEnvironment;
pub use reason::Reason;
use reason::Why;

cfg_if::cfg_if! {
    if #[cfg(test)] {
        mod tests;
    }
}

/// What came of a request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Answer<T> {
    /// It is done, and was read back from the disk.
    Done(T),
    /// Only Git can do it. Nothing was changed.
    NeedsGit(Reason),
}

/// The result of a tag creation: the name and the commit the tag resolves to.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct TagOutcome {
    /// As it was asked for.
    pub name: String,
    /// The commit that it leads to, also through an annotation.
    pub commit: ObjectId,
}

/// What a caller can ask for.
#[derive(Clone, Copy, Debug)]
pub enum Request<'a> {
    /// [`commit`].
    Commit {
        /// The message.
        message: &'a str,
    },
    /// [`tag_create`].
    TagCreate {
        /// The name of the tag.
        name: &'a str,
        /// That of an annotated tag.
        message: Option<&'a str>,
    },
    /// [`tag_delete`].
    TagDelete {
        /// The name of the tag.
        name: &'a str,
    },
}

/// What the request would come to now, without doing it: nothing is written. For a caller
/// that has several repositories and wants to know of all before it changes the first.
pub fn ask(
    environment: &GitEnvironment,
    path: &Path,
    request: Request<'_>,
) -> Result<Answer<()>, Error> {
    let planned = plan::open(path).and_then(|repo| match request {
        Request::Commit { message } => plan::ask_commit(environment, &repo, message),
        Request::TagCreate { name, message } => {
            plan::plan_tag_create(environment, &repo, name, message).map(drop)
        }
        Request::TagDelete { name } => plan::plan_tag_delete(environment, &repo, name),
    });
    decided(planned).map(|decided| match decided {
        Ok(()) => Answer::Done(()),
        Err(reason) => Answer::NeedsGit(reason),
    })
}

/// Fails if another command has locked the index of the repository at `path`, and names the
/// file. Then nobody can commit there.
pub fn index_is_free(path: &Path) -> Result<(), Error> {
    let looked = plan::open(path).and_then(|repo| plan::is_not_locked(&repo));
    decided(looked).map(drop)
}

/// A plan, or why only Git can do it. Fails if Git cannot do it either.
fn decided<T>(planned: Result<T, Why>) -> Result<Result<T, Reason>, Error> {
    match planned {
        Ok(plan) => Ok(Ok(plan)),
        Err(Why::Locked(lock)) => Err(Error::operation(format!(
            "'{}' exists: another command is changing this repository, or one crashed; \
             if none is running, remove the file",
            lock.display()
        ))),
        Err(why) => Ok(Err(Reason(why))),
    }
}

/// Commits the index of the repository at `path` and gives the new commit.
pub fn commit(
    environment: &GitEnvironment,
    path: &Path,
    message: &str,
) -> Result<Answer<ObjectId>, Error> {
    let planned = plan::open(path).and_then(|repo| {
        let plan = plan::plan_commit(environment, &repo, message)?;
        Ok((repo, plan))
    });
    let (repo, plan) = match decided(planned)? {
        Ok(planned) => planned,
        Err(reason) => return Ok(Answer::NeedsGit(reason)),
    };
    let id = ObjectId::from_git2(exec::commit(&repo, plan)?);
    if verify::head_after(path, "commit")? != Some(id) {
        return Err(Error::operation("HEAD is not the new commit after commit"));
    }
    Ok(Answer::Done(id))
}

/// Creates the tag `name` at HEAD, annotated if there is a `message`.
pub fn tag_create(
    environment: &GitEnvironment,
    path: &Path,
    name: &str,
    message: Option<&str>,
) -> Result<Answer<TagOutcome>, Error> {
    let planned = plan::open(path).and_then(|repo| {
        let plan = plan::plan_tag_create(environment, &repo, name, message)?;
        Ok((repo, plan))
    });
    let (repo, plan) = match decided(planned)? {
        Ok(planned) => planned,
        Err(reason) => return Ok(Answer::NeedsGit(reason)),
    };
    exec::tag_create(&repo, name, plan)?;
    verify::tag_created(path, name).map(Answer::Done)
}

/// Deletes the tag `name`.
pub fn tag_delete(
    environment: &GitEnvironment,
    path: &Path,
    name: &str,
) -> Result<Answer<()>, Error> {
    let planned = plan::open(path).and_then(|repo| {
        plan::plan_tag_delete(environment, &repo, name)?;
        Ok(repo)
    });
    let repo = match decided(planned)? {
        Ok(repo) => repo,
        Err(reason) => return Ok(Answer::NeedsGit(reason)),
    };
    exec::tag_delete(&repo, name)?;
    verify::tag_deleted(path, name).map(Answer::Done)
}
