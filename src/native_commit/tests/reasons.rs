//! What the public calls answer, and how the reasons read.

use super::compat::Git2Backend;
use super::support::*;
use crate::native_commit::{Answer, Reason, commit, tag_create, tag_delete};

fn said<T: std::fmt::Debug>(answer: Result<Answer<T>, crate::Error>) -> String {
    match answer.unwrap() {
        Answer::NeedsGit(reason) => reason.to_string(),
        Answer::Done(what) => panic!("it was done: {what:?}"),
    }
}

#[test]
fn what_only_git_can_do_is_answered_with_the_reason_and_changes_nothing() {
    hermetic!();
    let lab = lab();
    lab.stage_change();
    lab.hook("pre-commit");
    lab.config("tag.gpgSign", "true");
    lab.config("user.useConfigOnly", "true");
    let environment = &lab.backend.environment;
    let before = snapshot(&lab.path);
    assert_eq!(
        said(commit(environment, &lab.path, "m")),
        "the hook pre-commit has to run"
    );
    assert_eq!(
        said(tag_create(environment, &lab.path, "v1", Some("m"))),
        "tag.gpgSign asks for a signature"
    );
    assert_eq!(
        said(tag_delete(environment, &lab.path, "odd~name")),
        "the tag has an unusual name"
    );
    std::fs::remove_file(lab.path.join(".git/hooks/pre-commit")).unwrap();
    git(&lab.path, &["config", "--unset", "user.email"]);
    assert_eq!(
        said(commit(environment, &lab.path, "m")),
        "the email is not set in Git's configuration"
    );
    git(&lab.path, &["config", "user.email", "test@example.invalid"]);
    assert_eq!(snapshot(&lab.path), before);
}

#[test]
fn what_can_be_done_here_is_done_and_read_back() {
    hermetic!();
    let lab = lab();
    lab.stage_change();
    let environment = &Git2Backend::new().environment;
    let Answer::Done(id) = commit(environment, &lab.path, "m").unwrap() else {
        panic!("only Git");
    };
    assert_eq!(id.to_string(), lab.head());
    let Answer::Done(tag) = tag_create(environment, &lab.path, "v1", None).unwrap() else {
        panic!("only Git");
    };
    assert_eq!((tag.name.as_str(), tag.commit), ("v1", id));
    let deleted = tag_delete(environment, &lab.path, "v1").unwrap();
    assert_eq!(deleted, Answer::Done(()));
}

#[test]
fn a_reason_can_be_kept_and_sent_on() {
    fn all_of_it<T: Clone + Send + Sync + std::fmt::Display + 'static>() {}
    all_of_it::<Reason>();
}
