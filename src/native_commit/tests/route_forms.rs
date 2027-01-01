//! Forms of settings, messages and variables that Git reads in its own way.

use super::compat::*;
use super::support::*;
use crate::native_commit::GitEnvironment;
use crate::native_commit::reason::Why;

#[test]
fn a_variable_that_is_empty_is_for_git() {
    hermetic!();
    let lab = lab();
    lab.stage_change();
    for name in [
        "HOME",
        "XDG_CONFIG_HOME",
        "GIT_CONFIG_GLOBAL",
        "GIT_CONFIG_SYSTEM",
    ] {
        let route = |value| {
            let environment =
                GitEnvironment::from_vars([(name, value), ("GIT_CONFIG_NOSYSTEM", "1")]);
            let backend = lab.backend.with_environment(environment);
            backend.commit_route(&lab.path, "m")
        };
        let empty = Why::Environment(format!("an empty {name}"));
        assert_eq!(route(""), Route::Git(empty));
        assert_eq!(route("/nowhere"), Route::Native, "{name}");
    }
}

/// Git 2.52 and later know `:(optional)` before a path.
#[test]
fn hooks_behind_an_optional_path_are_for_git_and_dev_null_has_none() {
    hermetic!();
    let lab = lab();
    lab.stage_change();
    lab.config("core.hooksPath", ":(optional)hooks-of-ours");
    assert!(matches!(lab.commit_route(), Route::Git(Why::Config(_))));
    lab.config("core.hooksPath", "/dev/null");
    assert_eq!(lab.commit_route(), Route::Native);
    lab.config("include.path", ":(optional)more.gitconfig");
    assert!(matches!(lab.commit_route(), Route::Git(Why::Config(_))));
}

#[test]
fn a_condition_with_another_home_is_for_git() {
    hermetic!();
    for (folder, native) in [
        ("~/x/", cfg!(unix)),
        ("./x/", cfg!(unix)),
        ("", false),
        ("~//x/", false),
        ("~", false),
        ("~someone/x/", false),
        ("%(prefix)/x/", false),
    ] {
        for kind in ["gitdir", "gitdir/i"] {
            let lab = lab();
            lab.stage_change();
            lab.config(&format!("includeIf.{kind}:{folder}.path"), "none.gitconfig");
            let route = lab.commit_route();
            assert_eq!(route == Route::Native, native, "{kind}:{folder} {route:?}");
        }
    }
}

/// Git commits them or not, and with the same text.
#[test]
fn messages_that_git_empties_or_cuts_give_the_same_as_git() {
    hermetic!();
    let signed = "Signed-off-by: A <a@example.invalid>";
    let scissors = "text\n# ------------------------ >8 ------------------------\nmore";
    for (message, settings, done) in [
        (signed.to_owned(), &[][..], false),
        (format!("{signed}\n\n{signed}\n"), &[], false),
        (signed.to_owned(), &[("commit.cleanup", "verbatim")], true),
        (format!("text\n\n{signed}"), &[], true),
        (scissors.to_owned(), &[], true),
        (scissors.to_owned(), &[("commit.verbose", "true")], true),
        (
            scissors.to_owned(),
            &[("commit.verbose", "2"), ("commit.cleanup", "verbatim")],
            true,
        ),
        ("text".to_owned(), &[("commit.verbose", "true")], true),
    ] {
        let twin = twin(seeded);
        twin.both(|path| {
            write(path, "tracked.txt", "changed\n");
            git(path, &["add", "tracked.txt"]);
            for (key, value) in settings {
                git(path, &["config", key, value]);
            }
        });
        let here = twin.auto.commit(&twin.native, &message);
        let git = twin.cli_only.commit(&twin.cli, &message);
        assert_eq!(here.is_ok(), done, "{message:?} {settings:?}: {here:?}");
        assert_eq!(git.is_ok(), done, "{message:?} {settings:?}: {git:?}");
        twin.assert_same(&format!("{message:?} {settings:?}"));
    }
}

cfg_if::cfg_if! {
    if #[cfg(unix)] {
        use std::fs;
        use std::os::unix::fs::symlink;
        use std::path::Path;
        use std::process::Command;

        use crate::native_commit::plan;

        const LINKED: &str = "native_commit::tests::route_forms::linked_home_child";

        /// The home folder and the configuration in it may be links, as on a moved disk or with
        /// a folder of dotfiles.
        #[test]
        fn a_condition_counts_as_in_git_when_home_and_the_configuration_are_links() {
            // In the second, a name of a folder would be a pattern.
            for name in ["real", "re[a]l"] {
                let folder = tempfile::TempDir::new().unwrap();
                let folder = real(folder.path());
                let home = folder.join(name);
                fs::create_dir_all(home.join("dots")).unwrap();
                symlink(&home, folder.join("home")).unwrap();
                symlink("dots/gitconfig", home.join(".gitconfig")).unwrap();
                let called = folder.join("home");
                let config = called.join(".gitconfig");
                fs::create_dir_all(&folder).unwrap();
                run_child(
                    LINKED,
                    &[
                        ("HOME", called.to_str().unwrap()),
                        ("GIT_CONFIG_GLOBAL", config.to_str().unwrap()),
                    ],
                );
                fs::remove_dir_all(&folder).unwrap();
            }
        }

        /// The name of the author by Git, started in the folder as it is called.
        fn author_by_git(called: &Path) -> String {
            let output = Command::new("git")
                .args(["config", "user.name"])
                .current_dir(called)
                .env("PWD", called)
                .output()
                .unwrap();
            String::from_utf8(output.stdout).unwrap().trim().to_owned()
        }

        #[test]
        fn linked_home_child() {
            if !is_child() {
                return;
            }
            let called = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
            let home = called.canonicalize().unwrap();
            fs::write(home.join("dots/gitconfig"), "").unwrap();
            fs::write(home.join("dots/included"), "[user]\n\tname = Included\n").unwrap();
            fs::write(home.join("included"), "[user]\n\tname = Included\n").unwrap();
            let one = home.join("work/one");
            seeded(&one);
            git(&one, &["config", "--unset", "user.name"]);
            git(&one, &["worktree", "add", "-q", "../linked"]);
            let environment = GitEnvironment::from_vars(std::env::vars_os());
            let mut included = 0;
            for condition in [
                "gitdir:~/work/",
                "gitdir/i:~/WORK/",
                "gitdir:~/work/one/.git",
                "gitdir:~/other/",
                "gitdir:./work/",
                "gitdir:../work/",
                "gitdir:./../work/",
                "gitdir/i:./../WORK/",
                "gitdir:work/",
                "gitdir:home/work/",
            ] {
                let text = format!(
                    "[user]\n\tname = Usual\n[includeIf \"{condition}\"]\n\tpath = included\n"
                );
                fs::write(home.join("dots/gitconfig"), text).unwrap();
                for folder in [&home, &called] {
                    for repository in ["work/one", "work/linked"] {
                        let path = folder.join(repository);
                        let repo = plan::open(&path).unwrap();
                        write(&path, "tracked.txt", condition);
                        git(&path, &["add", "tracked.txt"]);
                        let plan = plan::plan_commit(&environment, &repo, "m");
                        let plan = plan.unwrap_or_else(|why| panic!("{condition}: {why:?}"));
                        let expected = author_by_git(&path);
                        assert_eq!(plan.author.name, expected, "{condition} {path:?}");
                        included += usize::from(expected == "Included");
                    }
                }
            }
            assert!(included > 3, "{included}");
        }
    }
}
