//! `tag_create` and `tag_delete`: every condition of the route rule leaves the
//! work to Git.

use super::compat::*;
use super::support::*;
use crate::native_commit::reason::Why;

fn create(lab: &Lab, name: &str, message: Option<&str>) -> Route {
    lab.backend.tag_create_route(&lab.path, name, message)
}

#[test]
fn plain_tags_are_native() {
    hermetic!();
    let lab = lab();
    assert_eq!(create(&lab, "v1", None), Route::Native);
    assert_eq!(create(&lab, "v1", Some("note")), Route::Native);
    assert_eq!(lab.backend.tag_delete_route(&lab.path, "v1"), Route::Native);
}

#[test]
fn reference_transaction_is_for_git_for_create_and_delete_and_runs() {
    hermetic!();
    let lab = lab();
    let marker = lab.hook("reference-transaction");
    let hook = Route::Git(Why::Hook("reference-transaction".to_owned()));
    assert_eq!(create(&lab, "light", None), hook);
    assert_eq!(create(&lab, "note", Some("m")), hook);
    assert_eq!(lab.backend.tag_delete_route(&lab.path, "light"), hook);
    lab.backend.tag_create(&lab.path, "light", None).unwrap();
    assert!(marker.exists(), "the hook ran for the create");
    std::fs::remove_file(&marker).unwrap();
    lab.backend.tag_delete(&lab.path, "light").unwrap();
    assert!(marker.exists(), "the hook ran for the delete");
}

#[test]
fn ordinary_commit_hooks_do_not_run_for_tags() {
    hermetic!();
    let lab = lab();
    let markers: Vec<_> = [
        "pre-commit",
        "prepare-commit-msg",
        "commit-msg",
        "post-commit",
    ]
    .into_iter()
    .map(|name| lab.hook(name))
    .collect();
    assert_eq!(create(&lab, "light", None), Route::Native);
    assert_eq!(create(&lab, "note", Some("m")), Route::Native);
    lab.backend
        .tag_create(&lab.path, "note", Some("m"))
        .unwrap();
    lab.backend.tag_delete(&lab.path, "note").unwrap();
    assert!(markers.iter().all(|marker| !marker.exists()));
}

#[test]
fn signing_is_for_git_for_tags() {
    hermetic!();
    let lab = lab();
    lab.config("tag.forceSignAnnotated", "true");
    assert!(matches!(
        create(&lab, "a", Some("m")),
        Route::Git(Why::Signing(_))
    ));
    assert_eq!(
        create(&lab, "l", None),
        Route::Native,
        "forceSignAnnotated leaves lightweight tags alone"
    );
    lab.config("tag.forceSignAnnotated", "false");
    lab.config("tag.gpgSign", "true");
    for message in [None, Some("m")] {
        assert!(matches!(
            create(&lab, "g", message),
            Route::Git(Why::Signing(_))
        ));
    }
}

#[test]
fn tag_names_native_and_git_may_judge_differently_are_for_git() {
    hermetic!();
    let lab = lab();
    for name in [
        "",
        "HEAD",
        "-leading",
        ".hidden",
        "trailing.",
        "a..b",
        "a b",
        "x.lock",
        "a//b",
        "a/.b",
        "a@{b}",
        "caf\u{e9}",
        "tilde~1",
        "star*",
        "colon:name",
    ] {
        assert_eq!(
            create(&lab, name, None),
            Route::Git(Why::TagName),
            "{name:?}"
        );
        assert_eq!(
            lab.backend.tag_delete_route(&lab.path, name),
            Route::Git(Why::TagName),
            "delete {name:?}"
        );
    }
    for name in ["v1", "release-1.0_rc+1", "nested/name"] {
        assert_eq!(create(&lab, name, None), Route::Native, "{name:?}");
    }
}

#[test]
fn an_unborn_head_and_odd_messages_are_for_git() {
    hermetic!();
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("unborn");
    unborn(&path);
    let backend = Git2Backend::new();
    assert_eq!(
        backend.tag_create_route(&path, "v1", None),
        Route::Git(Why::HeadShape)
    );
    let lab = lab();
    for message in ["", "  \n", "# only comment\n", "nul\0byte"] {
        assert!(
            matches!(
                create(&lab, "t", Some(message)),
                Route::Git(Why::Message(_))
            ),
            "{message:?}"
        );
    }
    lab.config("core.commentChar", ";");
    assert!(matches!(
        create(&lab, "t", Some("m")),
        Route::Git(Why::Message(_))
    ));
    assert_eq!(create(&lab, "t", None), Route::Native);
}
