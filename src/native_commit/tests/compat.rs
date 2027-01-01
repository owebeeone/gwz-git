//! The vocabulary these tests were written in while they lived in gwz-core
//! (`Git2Backend`, `ModelResult`, `ErrorCode`), as a thin test fixture over
//! this crate's `native_commit` API, so the moved tests assert what they
//! asserted there. Nothing here is production code: the fixture reads
//! repositories with `git2` directly, as core's backend did.

use std::path::Path;

use super::real_git;
use crate::error::Error;
use crate::native_commit::reason::Why;
use crate::native_commit::{self, Answer, GitEnvironment, plan};
use crate::repository::Repository;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ErrorCode {
    GitCommandFailed,
}

#[derive(Debug)]
#[allow(
    dead_code,
    reason = "the message is read through Debug output in failures"
)]
pub(super) struct ModelError {
    pub(super) code: ErrorCode,
    pub(super) message: String,
}

pub(super) type ModelResult<T> = Result<T, ModelError>;

pub(super) fn model_error(error: Error) -> ModelError {
    ModelError {
        code: ErrorCode::GitCommandFailed,
        message: error.message().to_owned(),
    }
}

fn native_error(error: git2::Error) -> ModelError {
    ModelError {
        code: ErrorCode::GitCommandFailed,
        message: error.message().to_owned(),
    }
}

/// What was done; nothing if only Git can do it.
fn done<T>(answer: Result<Answer<T>, Error>) -> ModelResult<Option<T>> {
    match answer.map_err(model_error)? {
        Answer::Done(what) => Ok(Some(what)),
        Answer::NeedsGit(_) => Ok(None),
    }
}

#[derive(Debug)]
pub(super) struct GitCommitResult {
    pub(super) commit: String,
}

#[derive(Debug)]
#[allow(
    dead_code,
    reason = "the name is read through Debug output in failures"
)]
pub(super) struct GitTagResult {
    pub(super) name: String,
    pub(super) commit: String,
}

pub(super) struct GitHeadState {
    pub(super) commit: Option<String>,
}

/// Who does it.
#[derive(Debug, Eq, PartialEq)]
pub(super) enum Route {
    Native,
    Git(Why),
}

fn route<T>(planned: Result<T, Why>) -> Route {
    match planned {
        Ok(_) => Route::Native,
        Err(why) => Route::Git(why),
    }
}

/// What the caller of this crate does: it runs Git for what only Git can do.
/// With `only_git` it runs Git for everything, to compare with.
#[derive(Clone)]
pub(super) struct Git2Backend {
    pub(super) environment: GitEnvironment,
    only_git: bool,
}

impl Git2Backend {
    pub(super) fn new() -> Self {
        Self {
            environment: GitEnvironment::from_vars(std::env::vars_os()),
            only_git: false,
        }
    }

    pub(super) fn with_only_git(&self, only_git: bool) -> Self {
        let mut backend = self.clone();
        backend.only_git = only_git;
        backend
    }

    pub(super) fn with_environment(&self, environment: GitEnvironment) -> Self {
        let mut backend = self.clone();
        backend.environment = environment;
        backend
    }

    pub(super) fn commit(&self, path: &Path, message: &str) -> ModelResult<GitCommitResult> {
        let answer = if self.only_git {
            None
        } else {
            done(native_commit::commit(&self.environment, path, message))?
        };
        answer
            .map_or_else(|| real_git::commit(path, message), Ok)
            .map(|id| GitCommitResult {
                commit: id.to_string(),
            })
            .map_err(model_error)
    }

    pub(super) fn tag_create(
        &self,
        path: &Path,
        name: &str,
        message: Option<&str>,
    ) -> ModelResult<GitTagResult> {
        let answer = if self.only_git {
            None
        } else {
            done(native_commit::tag_create(
                &self.environment,
                path,
                name,
                message,
            ))?
        };
        answer
            .map_or_else(|| real_git::tag_create(path, name, message), Ok)
            .map(|outcome| GitTagResult {
                name: outcome.name,
                commit: outcome.commit.to_string(),
            })
            .map_err(model_error)
    }

    pub(super) fn tag_delete(&self, path: &Path, name: &str) -> ModelResult<()> {
        let answer = if self.only_git {
            None
        } else {
            done(native_commit::tag_delete(&self.environment, path, name))?
        };
        answer
            .map_or_else(|| real_git::tag_delete(path, name), Ok)
            .map_err(model_error)
    }

    pub(super) fn commit_route(&self, path: &Path, message: &str) -> Route {
        route(
            plan::open(path)
                .and_then(|repo| plan::plan_commit(&self.environment, &repo, message).map(|_| ())),
        )
    }

    pub(super) fn tag_create_route(&self, path: &Path, name: &str, message: Option<&str>) -> Route {
        route(plan::open(path).and_then(|repo| {
            plan::plan_tag_create(&self.environment, &repo, name, message).map(|_| ())
        }))
    }

    pub(super) fn tag_delete_route(&self, path: &Path, name: &str) -> Route {
        route(
            plan::open(path)
                .and_then(|repo| plan::plan_tag_delete(&self.environment, &repo, name).map(|_| ())),
        )
    }

    /// A repository born the way gwz births one: `main`, and the filter
    /// pins core's `create_repo` writes at creation.
    pub(super) fn create_repo(&self, path: &Path) -> ModelResult<()> {
        let mut options = git2::RepositoryInitOptions::new();
        options.bare(false).no_reinit(true).initial_head("main");
        let repo = git2::Repository::init_opts(path, &options).map_err(native_error)?;
        let mut config = repo.config().map_err(native_error)?;
        config
            .set_bool("core.autocrlf", false)
            .map_err(native_error)?;
        config.set_str("core.eol", "lf").map_err(native_error)?;
        Ok(())
    }

    pub(super) fn stage_paths(&self, path: &Path, pathspecs: &[&str]) -> ModelResult<()> {
        let repo = git2::Repository::open(path).map_err(native_error)?;
        let mut index = repo.index().map_err(native_error)?;
        index
            .add_all(
                pathspecs.iter().copied(),
                git2::IndexAddOption::DEFAULT,
                None,
            )
            .map_err(native_error)?;
        index.write().map_err(native_error)
    }

    pub(super) fn head(&self, path: &Path) -> ModelResult<GitHeadState> {
        let commit = Repository::open_exact(path)
            .and_then(|repo| repo.resolve("HEAD"))
            .map_err(model_error)?;
        Ok(GitHeadState {
            commit: commit.map(|id| id.to_string()),
        })
    }
}

// Only the Unix-only characterization tests read the tag list.
cfg_if::cfg_if! {
    if #[cfg(unix)] {
        impl Git2Backend {
            pub(super) fn tag_list(&self, path: &Path) -> ModelResult<Vec<String>> {
                let repo = git2::Repository::open(path).map_err(native_error)?;
                let names = repo.tag_names(None).map_err(native_error)?;
                let mut tags = Vec::new();
                for entry in names.iter() {
                    if let Some(name) = entry.map_err(native_error)? {
                        tags.push(name.to_owned());
                    }
                }
                tags.sort();
                Ok(tags)
            }
        }
    }
}
