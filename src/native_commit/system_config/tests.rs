use super::*;

fn file(dir: &tempfile::TempDir, name: &str) -> PathBuf {
    let path = dir.path().join(name);
    std::fs::write(&path, "[core]\n\thooksPath = /elsewhere\n").unwrap();
    path
}

fn view(reads: &[&PathBuf], may_read: &[&PathBuf], covered: &[&PathBuf]) -> SystemView {
    let own = |files: &[&PathBuf]| files.iter().map(|file| (*file).clone()).collect();
    SystemView {
        git: Found::One(GitFiles {
            reads: own(reads),
            may_read: own(may_read),
        }),
        covered: own(covered),
        always: Vec::new(),
    }
}

fn is_file_reason(result: &Result<(), Why>, why: &str, path: &Path) -> bool {
    matches!(result, Err(Why::SystemFile { why: found, path: file }) if *found == why && file == path)
}

#[test]
fn a_file_the_git_may_read_that_native_does_not_is_for_git() {
    let dir = tempfile::TempDir::new().unwrap();
    let read = file(&dir, "read");
    let other = file(&dir, "other");
    let env = GitEnvironment::none();
    assert_eq!(check(&env, &view(&[&read], &[&read], &[&read])), Ok(()));
    assert!(is_file_reason(
        &check(&env, &view(&[&read], &[&read, &other], &[&read])),
        GIT_ONLY,
        &other
    ));
    assert!(is_file_reason(
        &check(&env, &view(&[], &[&other], &[])),
        GIT_ONLY,
        &other
    ));
    let missing = dir.path().join("missing");
    assert_eq!(
        check(&env, &view(&[&read], &[&missing, &read], &[&read])),
        Ok(())
    );
}

#[test]
fn a_file_native_reads_that_the_git_does_not_read_is_for_git() {
    let dir = tempfile::TempDir::new().unwrap();
    let read = file(&dir, "read");
    let stranger = file(&dir, "stranger");
    let env = GitEnvironment::none();
    // libgit2 reads `/etc/gitconfig` where a Homebrew `git` reads its own prefix's file.
    assert!(is_file_reason(
        &check(&env, &view(&[&read], &[&read], &[&read, &stranger])),
        NATIVE_ONLY,
        &stranger
    ));
    let missing = dir.path().join("missing");
    assert_eq!(
        check(&env, &view(&[&read], &[&read], &[&read, &missing])),
        Ok(())
    );
}

#[test]
fn a_file_of_one_side_that_says_nothing_of_commits_is_no_matter() {
    let dir = tempfile::TempDir::new().unwrap();
    let env = GitEnvironment::none();
    let path = dir.path().join("gitconfig");
    let verdict = |text: &str| {
        std::fs::write(&path, text).unwrap();
        let git = check(&env, &view(&[], &[&path], &[]));
        let libgit2 = check(&env, &view(&[], &[], &[&path]));
        assert_eq!(git.is_ok(), libgit2.is_ok(), "{text}");
        git.is_ok()
    };
    // What Homebrew, Apple and Git for Windows bring.
    assert!(verdict(
        "[credential]\n\thelper = osxkeychain\n[init]\n\tdefaultBranch = main\n"
    ));
    assert!(verdict(
        "[core]\n\tautocrlf = true\n\tsymlinks = false\n[filter \"lfs\"]\n\tclean = x\n"
    ));
    for text in [
        "[core]\n\thooksPath = /h\n",
        "[commit]\n\tgpgSign = true\n",
        "[tag]\n\tgpgSign = true\n",
        "[user]\n\tname = N\n",
        "[include]\n\tpath = other\n",
        "[hook \"a\"]\n\tcommand = x\n",
        "[credential]\n\thelper = x\n[gpg]\n\tprogram = x\n",
        "[unheard]\n\tof = it\n",
        "not a configuration",
    ] {
        assert!(!verdict(text), "{text}");
    }
}

#[test]
fn files_both_sides_read_leave_the_route_native() {
    let dir = tempfile::TempDir::new().unwrap();
    // A Homebrew-like prefix whose file libgit2 is also given.
    let prefix = dir.path().join("brew");
    std::fs::create_dir_all(prefix.join("etc")).unwrap();
    let shared = prefix.join("etc").join("gitconfig");
    std::fs::write(&shared, "").unwrap();
    let git = derive(&prefix.join("bin").join("git"), None, Host::Unix, None).unwrap();
    assert!(git.reads.contains(&shared));
    let env = GitEnvironment::none();
    let both = SystemView {
        git: Found::One(git),
        covered: vec![shared.clone()],
        always: Vec::new(),
    };
    assert_eq!(check(&env, &both), Ok(()));
}

#[test]
fn without_a_git_what_libgit2_reads_is_the_configuration() {
    let dir = tempfile::TempDir::new().unwrap();
    let read = file(&dir, "read");
    let env = GitEnvironment::none();
    let of = |git| SystemView {
        git,
        covered: vec![read.clone()],
        always: Vec::new(),
    };
    assert_eq!(check(&env, &of(Found::Nothing)), Ok(()));
    assert_eq!(
        check(&env, &of(Found::Unclear(UNCLEAR))),
        Err(Why::SystemConfig(UNCLEAR))
    );
    assert_eq!(derive(Path::new("/git"), None, Host::Unix, None), None);
    assert_eq!(derive(Path::new("git"), None, Host::Windows, None), None);
}

#[test]
fn no_system_leaves_only_the_files_native_always_reads() {
    let dir = tempfile::TempDir::new().unwrap();
    let other = file(&dir, "other");
    let always = file(&dir, "always");
    let missing = dir.path().join("missing");
    for value in ["1", "true", "YES", "on"] {
        let env = GitEnvironment::from_vars([("GIT_CONFIG_NOSYSTEM", value)]);
        let mut subject = view(&[], &[&other], &[&other]);
        assert_eq!(check(&env, &subject), Ok(()), "{value}");
        subject.always = vec![missing.clone()];
        assert_eq!(check(&env, &subject), Ok(()), "{value}: absent");
        subject.always = vec![always.clone()];
        assert!(
            is_file_reason(&check(&env, &subject), ALWAYS, &always),
            "{value}: libgit2 reads it whatever NOSYSTEM says"
        );
    }
    // Without NOSYSTEM that file is just another covered file.
    let env = GitEnvironment::none();
    let mut subject = view(&[&always], &[&always], &[&always]);
    subject.always = vec![always];
    assert_eq!(check(&env, &subject), Ok(()));
}

#[test]
fn the_named_system_file_and_odd_nosystem_values_are_honoured() {
    let dir = tempfile::TempDir::new().unwrap();
    let other = file(&dir, "other");
    let named = GitEnvironment::from_vars([("GIT_CONFIG_SYSTEM", other.to_str().unwrap())]);
    assert_eq!(check(&named, &view(&[], &[&other], &[])), Ok(()));
    let odd = GitEnvironment::from_vars([("GIT_CONFIG_NOSYSTEM", "perhaps")]);
    assert!(matches!(
        check(&odd, &view(&[], &[], &[])),
        Err(Why::SystemConfig(_))
    ));
    let off = GitEnvironment::from_vars([("GIT_CONFIG_NOSYSTEM", "0")]);
    assert!(is_file_reason(
        &check(&off, &view(&[], &[&other], &[])),
        GIT_ONLY,
        &other
    ));
}

#[test]
fn the_system_file_follows_the_prefix_of_the_git() {
    let etc = |files: &GitFiles| files.reads.clone();
    for (program, expected) in [
        ("/opt/homebrew/bin/git", "/opt/homebrew/etc/gitconfig"),
        ("/usr/local/bin/git", "/usr/local/etc/gitconfig"),
        (
            "/home/linuxbrew/.linuxbrew/bin/git",
            "/home/linuxbrew/.linuxbrew/etc/gitconfig",
        ),
        ("/opt/local/bin/git", "/opt/local/etc/gitconfig"),
        // A build for /usr keeps its file in /etc, as does a /bin/git.
        ("/usr/bin/git", "/etc/gitconfig"),
        ("/bin/git", "/etc/gitconfig"),
    ] {
        let files = derive(Path::new(program), None, Host::Unix, None).unwrap();
        assert_eq!(etc(&files), [PathBuf::from(expected)], "{program}");
        assert!(
            files.may_read.contains(&PathBuf::from(expected)),
            "{program}"
        );
    }
    let files = derive(Path::new("/opt/homebrew/bin/git"), None, Host::Unix, None).unwrap();
    assert!(
        files
            .may_read
            .contains(&PathBuf::from("/opt/homebrew/share/git-core/gitconfig"))
    );
    // A link into a Cellar adds the Cellar's own prefix to what the git may read.
    let linked = derive(
        Path::new("/opt/homebrew/bin/git"),
        Some(Path::new("/opt/homebrew/Cellar/git/2.52.0/bin/git")),
        Host::Unix,
        None,
    )
    .unwrap();
    assert_eq!(linked.reads, [PathBuf::from("/opt/homebrew/etc/gitconfig")]);
    assert!(linked.may_read.contains(&PathBuf::from(
        "/opt/homebrew/Cellar/git/2.52.0/etc/gitconfig"
    )));
}

#[test]
fn apples_git_stub_reads_the_developer_directory_files() {
    let stub = derive(Path::new("/usr/bin/git"), None, Host::MacOs, None).unwrap();
    assert!(
        stub.reads
            .iter()
            .all(|file| file.to_string_lossy().contains("/Developer/"))
    );
    assert!(!stub.reads.contains(&PathBuf::from("/etc/gitconfig")));
    assert!(stub.may_read.contains(&PathBuf::from("/etc/gitconfig")));
    let elsewhere = derive(Path::new("/opt/homebrew/bin/git"), None, Host::MacOs, None).unwrap();
    assert_eq!(
        elsewhere.reads,
        [PathBuf::from("/opt/homebrew/etc/gitconfig")]
    );
}

#[test]
fn git_for_windows_keeps_its_file_at_the_root_of_the_install() {
    let data = Path::new("C:/ProgramData");
    for program in [
        "C:/Program Files/Git/cmd/git.exe",
        "C:/Program Files/Git/mingw64/bin/git.exe",
        "C:/Program Files/Git/bin/git.exe",
    ] {
        let files = derive(Path::new(program), None, Host::Windows, Some(data)).unwrap();
        assert_eq!(
            files.reads,
            [
                PathBuf::from("C:/Program Files/Git/etc/gitconfig"),
                PathBuf::from("C:/ProgramData/Git/config")
            ],
            "{program}"
        );
        assert!(
            files
                .may_read
                .contains(&PathBuf::from("C:/Program Files/Git/mingw64/etc/gitconfig"))
        );
    }
}

#[test]
fn the_first_git_on_path_is_the_one_found() {
    let dir = tempfile::TempDir::new().unwrap();
    let make = |name: &str, executable: bool| {
        let bin = dir.path().join(name).join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let program = bin.join(if cfg!(windows) { "git.exe" } else { "git" });
        std::fs::write(&program, "").unwrap();
        cfg_if::cfg_if! {
            if #[cfg(unix)] {
                use std::os::unix::fs::PermissionsExt;
                let mode = if executable { 0o755 } else { 0o644 };
                std::fs::set_permissions(&program, std::fs::Permissions::from_mode(mode)).unwrap();
            } else {
                let _ = executable;
            }
        }
        (bin, program)
    };
    let (empty, _) = {
        let bin = dir.path().join("empty");
        std::fs::create_dir_all(&bin).unwrap();
        (bin, ())
    };
    let (first_bin, first) = make("first", true);
    let (second_bin, second) = make("second", true);
    let join = |entries: &[&Path]| std::env::join_paths(entries).unwrap();
    let host = Host::current();
    assert_eq!(
        find_git(Some(&join(&[&empty, &first_bin, &second_bin])), host),
        Found::One(first.clone())
    );
    assert_eq!(
        find_git(Some(&join(&[&second_bin, &first_bin])), host),
        Found::One(second)
    );
    assert_eq!(find_git(Some(&join(&[&empty])), host), Found::Nothing);
    assert_eq!(find_git(None, Host::Windows), Found::Nothing);
    // A directory that depends on the working directory, before any git, leaves it open;
    // after the git it does not matter.
    assert_eq!(
        find_git(Some(&join(&[Path::new("relative"), &first_bin])), host),
        Found::Unclear(UNCLEAR)
    );
    assert_eq!(
        find_git(Some(&join(&[&first_bin, Path::new("relative")])), host),
        Found::One(first)
    );
    cfg_if::cfg_if! {
        if #[cfg(unix)] {
            let (blocked_bin, _) = make("blocked", false);
            assert_eq!(find_git(Some(&join(&[&blocked_bin])), host), Found::Nothing, "not executable");
        }
    }
}

cfg_if::cfg_if! {
    if #[cfg(unix)] {
        #[test]
        fn an_unreadable_file_is_for_git() {
            use std::os::unix::fs::PermissionsExt;
            let dir = tempfile::TempDir::new().unwrap();
            let path = file(&dir, "locked");
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
            let env = GitEnvironment::none();
            let result = check(&env, &view(&[&path], &[&path], &[&path]));
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
            // Running as root can read it anyway; then the file is covered.
            if std::fs::File::open(&path).is_ok() && result.is_ok() {
                return;
            }
            assert!(is_file_reason(&result, UNREADABLE, &path));
        }
    }
}
