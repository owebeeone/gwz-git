//! What this crate does itself, and what only Git can do.
//!
//! Fail safe: a plan is made only when nothing is in play that libgit2 would do
//! otherwise than Git. Every refusal names its reason. The checks read; none of
//! them changes the repository.

use std::ffi::OsStr;
use std::io::ErrorKind;
use std::path::Path;

use super::config_view::{ConfigView, Flag};
use super::environment::GitEnvironment;
use super::hooks::{self, COMMIT_HOOKS, TAG_HOOKS};
use super::ident::{self, Ident, Role};
use super::index_lock::IndexLock;
use super::message::{self, Cleanup};
use super::reason::Why;
use super::system_config;
use crate::repository::Repository;

/// What HEAD is, read once for a commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum HeadState {
    /// On a branch; `tip` is `None` while the branch is unborn.
    Branch {
        reference: String,
        tip: Option<git2::Oid>,
    },
    Detached(git2::Oid),
}

/// Everything a commit needs, decided before anything is written.
pub(super) struct CommitPlan {
    pub(super) message: String,
    pub(super) author: Ident,
    pub(super) committer: Ident,
    pub(super) head: HeadState,
    /// It stays as it was read until `_lock` is dropped.
    pub(super) index: git2::Index,
    _lock: Option<IndexLock>,
}

/// Everything a tag creation needs.
pub(super) struct TagPlan {
    pub(super) target: git2::Oid,
    pub(super) annotation: Option<(String, Ident)>,
}

/// Opens the repository as it is used here: no parent search, and the
/// configuration locations Git's own variables name. This is
/// [`Repository::open_from_env`], the one environment-honouring open.
pub(super) fn open(path: &Path) -> Result<git2::Repository, Why> {
    Repository::open_from_env(path)
        .map(Repository::into_native)
        .map_err(|_| Why::CannotOpen)
}

fn exists(path: &Path) -> bool {
    match std::fs::symlink_metadata(path) {
        Ok(_) => true,
        Err(error) => error.kind() != std::io::ErrorKind::NotFound,
    }
}

cfg_if::cfg_if! {
    if #[cfg(windows)] {
        /// libgit2 and Git for Windows can read drive letters and separators in a
        /// `gitdir:` pattern differently, so a Windows includeIf is Git's to read.
        const INCLUDE_IF_NATIVE: bool = false;
    } else {
        const INCLUDE_IF_NATIVE: bool = true;
    }
}

/// Checks every operation shares; returns the configuration view.
fn common(env: &GitEnvironment, repo: &git2::Repository) -> Result<ConfigView, Why> {
    if let Some(name) = env.unsupported() {
        return Err(Why::Environment(name.to_owned()));
    }
    // Git takes some of these for not set when they are empty, and libgit2 others.
    for name in [
        "HOME",
        "XDG_CONFIG_HOME",
        "GIT_CONFIG_GLOBAL",
        "GIT_CONFIG_SYSTEM",
    ] {
        if env.get(name).is_some_and(OsStr::is_empty) {
            return Err(Why::Environment(format!("an empty {name}")));
        }
    }
    if env.contains("GIT_CONFIG_GLOBAL") && git2::Config::find_xdg().is_ok() {
        return Err(Why::Environment(
            "GIT_CONFIG_GLOBAL beside an XDG configuration".to_owned(),
        ));
    }
    system_config::check(env, &system_config::SystemView::read(env))?;
    if repo.is_bare() || repo.workdir().is_none() {
        return Err(Why::Bare);
    }
    if repo.object_format() != git2::ObjectFormat::Sha1 {
        return Err(Why::ObjectFormat);
    }
    let config = ConfigView::new(repo).map_err(|_| Why::Config("unreadable"))?;
    for (key, what) in [
        ("extensions.worktreeConfig", "per-worktree configuration"),
        ("core.splitIndex", "split index"),
        ("index.sparse", "sparse index"),
        ("core.sparseCheckout", "sparse checkout"),
    ] {
        if config.flag(key).may_be_true() {
            return Err(Why::Config(what));
        }
    }
    if config.is_set("core.sharedRepository") {
        return Err(Why::Config("core.sharedRepository"));
    }
    // libgit2 honours `core.fsyncObjectFiles` only; with `core.fsync` or
    // `core.fsyncMethod` set, a ref could outlive an unsynced object.
    if config.is_set("core.fsync") || config.is_set("core.fsyncMethod") {
        return Err(Why::Config("core.fsync or core.fsyncMethod"));
    }
    if matches!(
        config.flag("core.logAllRefUpdates"),
        Flag::False | Flag::Unknown
    ) {
        return Err(Why::Config("core.logAllRefUpdates other than default"));
    }
    let conditions = config
        .names_matching("^includeif\\.")
        .map_err(|_| Why::Config("includeIf unreadable"))?;
    if !conditions.is_empty() && !INCLUDE_IF_NATIVE {
        return Err(Why::Config("includeIf on Windows"));
    }
    for name in conditions {
        let condition = name.trim_start_matches("includeif.");
        let condition = condition.strip_suffix(".path").unwrap_or(condition);
        let folder = condition
            .strip_prefix("gitdir:")
            .or_else(|| condition.strip_prefix("gitdir/i:"));
        // Of the names that Git expands, libgit2 knows `~/`. Without a name the condition
        // is always true for Git, and with `~//` never.
        let usual = |folder: &str| {
            !folder.is_empty()
                && !folder.starts_with("%(")
                && !folder.starts_with("~//")
                && (!folder.starts_with('~') || folder.starts_with("~/"))
        };
        if !folder.is_some_and(usual) {
            return Err(Why::Config("an unusual condition of includeIf"));
        }
    }
    include_paths(&config)?;
    Ok(config)
}

/// libgit2 expands an `include.path` that is absolute, relative (to the
/// including file) or begins with `~/`, and silently ignores the other forms
/// Git reads (`~user/`, `%(prefix)/`, `:(optional)`). A file it ignores can set hooks or
/// signing, so such a path is Git's to read.
fn include_paths(config: &ConfigView) -> Result<(), Why> {
    let paths = config
        .values_matching("^include(if\\..*)?\\.path$")
        .map_err(|_| Why::Config("include.path unreadable"))?;
    for (_, value) in paths {
        let expanded = match value.as_deref() {
            None | Some("") => false,
            Some(path) => {
                !path.starts_with("%(")
                    && !path.starts_with(":(")
                    && (!path.starts_with('~') || path.starts_with("~/"))
            }
        };
        if !expanded {
            return Err(Why::Config("an unusual form of include.path"));
        }
    }
    Ok(())
}

fn hook_check(repo: &git2::Repository, config: &ConfigView, names: &[&str]) -> Result<(), Why> {
    // Git 2.54 and later run hooks declared as `hook.<name>.event` and
    // `hook.<name>.command`; none of them is known here, so any such key is Git's.
    let declared = config
        .names_matching("^hook\\.")
        .map_err(|_| Why::Config("hook configuration unreadable"))?;
    if let Some(name) = declared.into_iter().next() {
        return Err(Why::Hook(name));
    }
    let worktree = repo.workdir().ok_or(Why::Bare)?;
    let configured = config
        .text("core.hooksPath")
        .map_err(|_| Why::Config("core.hooksPath unreadable"))?;
    let directories = hooks::hook_directories(
        configured.as_deref(),
        config.path("core.hooksPath"),
        worktree,
        repo.path(),
        repo.commondir(),
    )
    .map_err(|_| Why::Config("core.hooksPath form"))?;
    match hooks::firing_hook(&directories, names) {
        Some(name) => Err(Why::Hook(name)),
        None => Ok(()),
    }
}

fn head_state(repo: &git2::Repository) -> Result<HeadState, Why> {
    let head = repo.find_reference("HEAD").map_err(|_| Why::HeadShape)?;
    if let Some(target) = head.symbolic_target().map_err(|_| Why::HeadShape)? {
        if !target.starts_with("refs/heads/") {
            return Err(Why::HeadShape);
        }
        let tip = match repo.find_reference(target) {
            Ok(reference) => {
                let oid = reference.target().ok_or(Why::HeadShape)?;
                repo.find_commit(oid).map_err(|_| Why::HeadShape)?;
                Some(oid)
            }
            Err(error) if error.code() == git2::ErrorCode::NotFound => None,
            Err(_) => return Err(Why::HeadShape),
        };
        return Ok(HeadState::Branch {
            reference: target.to_owned(),
            tip,
        });
    }
    let oid = head.target().ok_or(Why::HeadShape)?;
    repo.find_commit(oid).map_err(|_| Why::HeadShape)?;
    Ok(HeadState::Detached(oid))
}

fn in_progress(repo: &git2::Repository) -> Result<(), Why> {
    if repo.state() != git2::RepositoryState::Clean {
        return Err(Why::InProgress("repository state"));
    }
    let git_dir = repo.path();
    for name in [
        "MERGE_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "rebase-merge",
        "rebase-apply",
        "sequencer",
        "BISECT_LOG",
        "MERGE_MSG",
        "SQUASH_MSG",
    ] {
        if exists(&git_dir.join(name)) {
            return Err(Why::InProgress(name));
        }
    }
    if exists(&git_dir.join("info").join("sparse-checkout"))
        || exists(&repo.commondir().join("info").join("sparse-checkout"))
    {
        return Err(Why::Config("info/sparse-checkout"));
    }
    for directory in [git_dir, repo.commondir()] {
        if let Ok(entries) = std::fs::read_dir(directory) {
            for entry in entries.flatten() {
                if entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("sharedindex.")
                {
                    return Err(Why::Config("split index files"));
                }
            }
        }
    }
    Ok(())
}

const ENTRY_INTENT_TO_ADD: u16 = 1 << 13;

/// Locks the index.
fn lock(repo: &git2::Repository) -> Result<IndexLock, Why> {
    IndexLock::take(repo.path()).map_err(|error| match error.kind() {
        ErrorKind::AlreadyExists => Why::Locked(IndexLock::of(repo.path())),
        _ => Why::IndexState("index.lock cannot be made"),
    })
}

/// Whether nobody has locked the index. It leaves no file, whatever ends this process.
pub(super) fn is_not_locked(repo: &git2::Repository) -> Result<(), Why> {
    let lock = IndexLock::of(repo.path());
    match exists(&lock) {
        true => Err(Why::Locked(lock)),
        false => Ok(()),
    }
}

fn staged(repo: &git2::Repository) -> Result<git2::Index, Why> {
    let unreadable = |_| Why::IndexState("unreadable");
    let mut index = repo.index().map_err(unreadable)?;
    index.read(true).map_err(unreadable)?;
    if index.has_conflicts() {
        return Err(Why::IndexState("unmerged entries"));
    }
    if index
        .iter()
        .any(|entry| entry.flags_extended & ENTRY_INTENT_TO_ADD != 0)
    {
        return Err(Why::IndexState("intent-to-add entry"));
    }
    Ok(index)
}

fn identity(env: &GitEnvironment, config: &ConfigView, role: Role) -> Result<Ident, Why> {
    ident::resolve(env, config, role).map_err(Why::Identity)
}

fn comment_style_check(config: &ConfigView) -> Result<(), Why> {
    if config.is_set("core.commentChar") || config.is_set("core.commentString") {
        return Err(Why::Message("custom comment character"));
    }
    Ok(())
}

/// Decide a commit of the index. `Ok` carries everything the run needs, and the lock.
pub(super) fn plan_commit(
    env: &GitEnvironment,
    repo: &git2::Repository,
    message: &str,
) -> Result<CommitPlan, Why> {
    commit_plan(env, repo, message, || lock(repo).map(Some))
}

/// What `plan_commit` would say now.
pub(super) fn ask_commit(
    env: &GitEnvironment,
    repo: &git2::Repository,
    message: &str,
) -> Result<(), Why> {
    commit_plan(env, repo, message, || is_not_locked(repo).map(|()| None)).map(drop)
}

fn commit_plan(
    env: &GitEnvironment,
    repo: &git2::Repository,
    raw_message: &str,
    lock: impl FnOnce() -> Result<Option<IndexLock>, Why>,
) -> Result<CommitPlan, Why> {
    let config = common(env, repo)?;
    if config.flag("commit.gpgSign").may_be_true() {
        return Err(Why::Signing("commit.gpgSign"));
    }
    hook_check(repo, &config, COMMIT_HOOKS)?;
    // First the lock: what is read after it, a merge in progress and HEAD too, is not older
    // than the index.
    let lock = lock()?;
    in_progress(repo)?;
    let index = staged(repo)?;
    if raw_message.contains('\0') {
        return Err(Why::Message("NUL byte"));
    }
    if let Some(encoding) = config
        .text("i18n.commitEncoding")
        .map_err(|_| Why::Config("i18n.commitEncoding"))?
        && !matches!(encoding.to_ascii_lowercase().as_str(), "utf-8" | "utf8")
    {
        return Err(Why::Config("i18n.commitEncoding"));
    }
    let cleanup = Cleanup::from_commit_config(
        config
            .text("commit.cleanup")
            .map_err(|_| Why::Config("commit.cleanup"))?
            .as_deref(),
    )
    .ok_or(Why::Config("commit.cleanup value"))?;
    if cleanup.uses_comment_character() {
        comment_style_check(&config)?;
    }
    let message = message::clean_commit_message(raw_message, cleanup);
    if message::says_nothing(&message, cleanup) {
        return Err(Why::Message("empty after cleanup"));
    }
    if config.flag("commit.verbose").may_be_true() && message.contains(message::SCISSORS) {
        return Err(Why::Message("a scissors line"));
    }
    let author = identity(env, &config, Role::Author)?;
    let committer = identity(env, &config, Role::Committer)?;
    let head = head_state(repo)?;
    Ok(CommitPlan {
        message,
        author,
        committer,
        head,
        index,
        _lock: lock,
    })
}

/// A tag name made of characters and shapes that Git and libgit2 judge alike.
pub(super) fn plain_tag_name(name: &str) -> bool {
    !name.is_empty()
        && name != "HEAD"
        && !name.starts_with(['-', '/', '.'])
        && !name.ends_with(['/', '.'])
        && !name.contains("..")
        && !name.contains("//")
        && !name.contains("@{")
        && !name.ends_with(".lock")
        && !name.contains("/.")
        && !name.contains(".lock/")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'/' | b'+'))
}

/// Decide a tag creation.
pub(super) fn plan_tag_create(
    env: &GitEnvironment,
    repo: &git2::Repository,
    name: &str,
    raw_message: Option<&str>,
) -> Result<TagPlan, Why> {
    if !plain_tag_name(name) {
        return Err(Why::TagName);
    }
    let config = common(env, repo)?;
    if config.flag("tag.gpgSign").may_be_true() {
        return Err(Why::Signing("tag.gpgSign"));
    }
    if raw_message.is_some() && config.flag("tag.forceSignAnnotated").may_be_true() {
        return Err(Why::Signing("tag.forceSignAnnotated"));
    }
    hook_check(repo, &config, TAG_HOOKS)?;
    let head = head_state(repo)?;
    let target = match head {
        HeadState::Branch { tip: Some(oid), .. } | HeadState::Detached(oid) => oid,
        HeadState::Branch { tip: None, .. } => return Err(Why::HeadShape),
    };
    let annotation = match raw_message {
        None => None,
        Some(raw) => {
            if raw.contains('\0') {
                return Err(Why::Message("NUL byte"));
            }
            comment_style_check(&config)?;
            let text = message::clean_tag_message(raw);
            if text.trim().is_empty() {
                return Err(Why::Message("empty after cleanup"));
            }
            Some((text, identity(env, &config, Role::Committer)?))
        }
    };
    Ok(TagPlan { target, annotation })
}

/// Decide a tag deletion.
pub(super) fn plan_tag_delete(
    env: &GitEnvironment,
    repo: &git2::Repository,
    name: &str,
) -> Result<(), Why> {
    if !plain_tag_name(name) {
        return Err(Why::TagName);
    }
    let config = common(env, repo)?;
    hook_check(repo, &config, TAG_HOOKS)
}
