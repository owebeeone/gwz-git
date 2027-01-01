//! Why Git itself is needed for a commit or a tag.

use std::fmt;
use std::path::PathBuf;

use super::ident::IdentRefusal;

/// What in the repository or its surroundings only Git can serve. As text it is a clause,
/// such as "the hook pre-commit has to run".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reason(pub(super) Why);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Why {
    /// A variable whose effect is not known here.
    Environment(String),
    CannotOpen,
    Bare,
    ObjectFormat,
    Config(&'static str),
    SystemConfig(&'static str),
    /// A file that only one of the `git` on the path and libgit2 reads.
    SystemFile {
        why: &'static str,
        path: PathBuf,
    },
    /// The name of the hook, or the key that declares it.
    Hook(String),
    /// The key that asks for it.
    Signing(&'static str),
    /// The state file of a merge, cherry-pick, revert, rebase or bisect.
    InProgress(&'static str),
    IndexState(&'static str),
    /// By this file. Git cannot do it either, so this is never a [`Reason`].
    Locked(PathBuf),
    Identity(IdentRefusal),
    Message(&'static str),
    TagName,
    HeadShape,
}

impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            Why::Environment(name) => write!(f, "the environment has {name}"),
            Why::CannotOpen => write!(f, "the repository could not be opened without it"),
            Why::Bare => write!(f, "the repository is bare"),
            Why::ObjectFormat => write!(f, "the repository does not use SHA-1"),
            Why::Config(what) => write!(f, "of Git's configuration: {what}"),
            Why::SystemConfig(what) => write!(f, "of Git's system configuration: {what}"),
            Why::SystemFile { why, path } => {
                let path = path.display();
                write!(f, "of Git's system configuration in {path}: {why}")
            }
            Why::Hook(name) => write!(f, "the hook {name} has to run"),
            Why::Signing(what) => write!(f, "{what} asks for a signature"),
            Why::InProgress(what) => write!(f, "an operation is in progress ({what})"),
            Why::IndexState(what) => write!(f, "of the state of the index: {what}"),
            Why::Locked(path) => write!(f, "{} exists", path.display()),
            Why::Identity(IdentRefusal::NotExplicit(what)) => {
                write!(f, "the {what} is not set in Git's configuration")
            }
            Why::Identity(IdentRefusal::Unusual(what)) => {
                write!(
                    f,
                    "the {what} has characters that Git treats in its own way"
                )
            }
            Why::Identity(IdentRefusal::Date) => {
                write!(
                    f,
                    "a date in the environment has a form that only Git reads"
                )
            }
            Why::Message(what) => write!(f, "of the message: {what}"),
            Why::TagName => write!(f, "the tag has an unusual name"),
            Why::HeadShape => write!(f, "HEAD leads to no commit, or in an unusual way"),
        }
    }
}
