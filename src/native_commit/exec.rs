//! The commit and tag runs, over libgit2 and a decided plan.

use crate::error::Error;

use super::ident::Ident;
use super::message::reflog_message;
use super::plan::{CommitPlan, HeadState, TagPlan};

fn failed(message: impl Into<String>) -> Error {
    Error::operation(message)
}

fn git_error(error: git2::Error) -> Error {
    Error::operation_native(error)
}

/// What time it is "now", for an identity given no date. Git reads the clock
/// once per process and uses that date for the author and the committer, so a
/// run takes it from here at most once.
pub(super) type Clock<'a> = &'a mut dyn FnMut() -> Result<git2::Time, Error>;

/// The system clock, with the local offset libgit2 gives a signature.
pub(super) fn system_clock() -> Result<git2::Time, Error> {
    git2::Signature::now("gwz", "gwz@localhost")
        .map(|signature| signature.when())
        .map_err(git_error)
}

/// The signatures for `idents`, all dated by the one `now` the clock gives
/// when any of them has no date of its own.
fn signatures<const N: usize>(
    idents: [&Ident; N],
    clock: Clock<'_>,
) -> Result<[git2::Signature<'static>; N], Error> {
    let mut now = None;
    let mut made = Vec::with_capacity(N);
    for ident in idents {
        let when = match ident.seconds {
            Some(seconds) => git2::Time::new(seconds, ident.offset_minutes),
            None => match now {
                Some(time) => time,
                None => *now.insert(clock()?),
            },
        };
        made.push(git2::Signature::new(&ident.name, &ident.email, &when).map_err(git_error)?);
    }
    made.try_into()
        .map_err(|_| failed("signatures do not match identities"))
}

/// Fails if the name of a reference is a folder in the name of `reference`, or the other
/// way round. libgit2 checks it for writes outside a transaction only.
fn name_is_free(repo: &git2::Repository, reference: &str) -> Result<(), Error> {
    let conflict = |other: &str| {
        failed(format!(
            "cannot lock ref '{reference}': '{other}' exists; cannot create '{reference}'"
        ))
    };
    // No reference is called `refs` or `refs/tags`.
    for (end, _) in reference.match_indices('/').skip(2) {
        let folder = &reference[..end];
        match repo.find_reference(folder) {
            Ok(_) => return Err(conflict(folder)),
            Err(error) if error.code() == git2::ErrorCode::NotFound => {}
            Err(error) => return Err(git_error(error)),
        }
    }
    let mut below = repo
        .references_glob(&format!("{reference}/*"))
        .map_err(git_error)?;
    match below.names().next() {
        None => Ok(()),
        Some(Ok(name)) => Err(conflict(name)),
        Some(Err(error)) => Err(git_error(error)),
    }
}

/// Lock HEAD and `reference`, check that HEAD still leads there and that it
/// still holds `expected`, and move it to `target` with a reflog line written
/// under `who`.
fn move_reference(
    repo: &git2::Repository,
    reference: &str,
    expected: Option<git2::Oid>,
    target: git2::Oid,
    who: &git2::Signature<'_>,
    log: &str,
) -> Result<(), Error> {
    let mut transaction = repo.transaction().map_err(git_error)?;
    if reference != "HEAD" {
        transaction.lock_ref("HEAD").map_err(git_error)?;
    }
    transaction.lock_ref(reference).map_err(git_error)?;
    let head = repo.find_reference("HEAD").map_err(git_error)?;
    if head.symbolic_target().map_err(git_error)?.unwrap_or("HEAD") != reference {
        return Err(failed("HEAD changed while the commit was made"));
    }
    let observed = match repo.find_reference(reference) {
        Ok(found) => found.target(),
        Err(error) if error.code() == git2::ErrorCode::NotFound => None,
        Err(error) => return Err(git_error(error)),
    };
    if observed != expected {
        return Err(failed(format!(
            "'{reference}' changed while the commit was made"
        )));
    }
    if expected.is_none() {
        name_is_free(repo, reference)?;
    }
    transaction
        .set_target(reference, target, Some(who), log)
        .map_err(git_error)?;
    transaction.commit().map_err(git_error)
}

/// Make the commit `plan` describes. Returns the new commit id.
pub(super) fn commit(repo: &git2::Repository, plan: CommitPlan) -> Result<git2::Oid, Error> {
    commit_at(repo, plan, &mut system_clock)
}

/// `commit`, with the clock the dates of an identity without one come from.
pub(super) fn commit_at(
    repo: &git2::Repository,
    mut plan: CommitPlan,
    clock: Clock<'_>,
) -> Result<git2::Oid, Error> {
    let tree_id = plan.staged.index.write_tree().map_err(git_error)?;
    let tree = repo.find_tree(tree_id).map_err(git_error)?;

    let (reference, tip) = match &plan.head {
        HeadState::Branch { reference, tip } => (reference.as_str(), *tip),
        HeadState::Detached(oid) => ("HEAD", Some(*oid)),
    };
    let parent = tip
        .map(|oid| repo.find_commit(oid))
        .transpose()
        .map_err(git_error)?;
    let unchanged = match &parent {
        Some(parent) => parent.tree_id() == tree_id,
        None => tree.is_empty(),
    };
    if unchanged {
        return Err(failed("nothing to commit"));
    }

    let [author, committer] = signatures([&plan.author, &plan.committer], clock)?;
    let parents: Vec<&git2::Commit<'_>> = parent.iter().collect();
    let oid = repo
        .commit(None, &author, &committer, &plan.message, &tree, &parents)
        .map_err(git_error)?;
    let kind = if parent.is_none() {
        "commit (initial)"
    } else {
        "commit"
    };
    let log = reflog_message(kind, &plan.message);
    move_reference(repo, reference, tip, oid, &committer, &log)?;
    Ok(oid)
}

fn reference_name(name: &str) -> String {
    format!("refs/tags/{name}")
}

/// The steps of a tag creation a test may act between.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TagStage {
    /// Native has seen there is no such tag, and has taken no lock.
    Checked,
    /// The tag's reference is locked and no tag has been seen under the lock.
    Locked,
}

/// Create the tag `plan` describes.
pub(super) fn tag_create(repo: &git2::Repository, name: &str, plan: TagPlan) -> Result<(), Error> {
    tag_create_observed(repo, name, plan, &mut |_| {})
}

/// `tag_create`, telling `observe` where it is. The reference is created in a
/// transaction that locks it, checks under the lock that it does not exist,
/// then writes it; a tag made by another process after the early check is
/// refused rather than overwritten.
pub(super) fn tag_create_observed(
    repo: &git2::Repository,
    name: &str,
    plan: TagPlan,
    observe: &mut dyn FnMut(TagStage),
) -> Result<(), Error> {
    let reference = reference_name(name);
    if repo.find_reference(&reference).is_ok() {
        return Err(failed(format!("tag '{name}' already exists")));
    }
    observe(TagStage::Checked);
    let target = repo.find_object(plan.target, None).map_err(git_error)?;
    let id = match &plan.annotation {
        None => target.id(),
        Some((text, tagger)) => {
            let [tagger] = signatures([tagger], &mut system_clock)?;
            repo.tag_annotation_create(name, &target, &tagger, text)
                .map_err(git_error)?
        }
    };
    let mut transaction = repo.transaction().map_err(git_error)?;
    transaction.lock_ref(&reference).map_err(git_error)?;
    observe(TagStage::Locked);
    match repo.find_reference(&reference) {
        Ok(_) => return Err(failed(format!("tag '{name}' already exists"))),
        Err(error) if error.code() == git2::ErrorCode::NotFound => {}
        Err(error) => return Err(git_error(error)),
    }
    name_is_free(repo, &reference)?;
    transaction
        .set_target(&reference, id, None, "")
        .map_err(git_error)?;
    transaction.commit().map_err(git_error)
}

/// Delete the tag `name`.
pub(super) fn tag_delete(repo: &git2::Repository, name: &str) -> Result<(), Error> {
    if repo.find_reference(&reference_name(name)).is_err() {
        return Err(failed(format!("tag '{name}' not found")));
    }
    repo.tag_delete(name).map_err(git_error)
}
