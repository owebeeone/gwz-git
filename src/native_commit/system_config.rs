//! System-level Git configuration, which Git and libgit2 may find in different files.
//!
//! libgit2 reads one system file (`/etc/gitconfig`, or the Git for Windows one
//! it finds, and always `%PROGRAMDATA%/Git/config` on Windows) while the `git`
//! on the path may read others: Homebrew's
//! `/opt/homebrew/etc/gitconfig`, a Linuxbrew, MacPorts, Nix or conda prefix,
//! Apple's command-line-tools file, Git for Windows' `etc/gitconfig`. A key
//! set in a file libgit2 does not read (a hooks path, signing, an identity)
//! would change the result with no warning, and so would a key in a file that
//! only libgit2 reads. So the decision starts from the `git` itself: the first
//! one on the snapshot's `PATH`, which is the one that the caller would run.
//! The work is done here only when every system file that `git` may read, and
//! every file libgit2 reads, is the same file on both sides, and each can be
//! read. A file that only one side reads is no matter if nothing in it can
//! change a commit or a tag, as in the files that Apple's and Homebrew's `git`
//! come with: they name a credential helper. With no `git` at all there is
//! nothing to differ from, and what libgit2 reads is the configuration.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use super::environment::GitEnvironment;
use super::reason::Why;

/// An entry of `PATH` before the first `git` depends on the current folder.
const UNCLEAR: &str = "which git PATH leads to depends on the current folder";
const NO_PREFIX: &str = "no prefix for the git on PATH";
const GIT_ONLY: &str = "the git on PATH reads it and libgit2 does not";
const NATIVE_ONLY: &str = "libgit2 reads it and the git on PATH does not";
const ALWAYS: &str = "libgit2 reads it whatever GIT_CONFIG_NOSYSTEM says";
const UNREADABLE: &str = "system file unreadable";

/// The platform conventions a `git`'s system file follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Host {
    Unix,
    MacOs,
    Windows,
}

impl Host {
    pub(super) fn current() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::MacOs
        } else {
            Self::Unix
        }
    }
}

/// The system files of one `git`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct GitFiles {
    /// Files this `git` certainly reads. A file libgit2 reads that is not one
    /// of these may change only the result of libgit2.
    reads: Vec<PathBuf>,
    /// Files this `git` may read: `reads` and the other places a prefix of
    /// this `git` keeps a system file. One that exists and that libgit2 does
    /// not read may change only the result of Git.
    may_read: Vec<PathBuf>,
}

/// The `git` that the caller would run.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Found<T> {
    One(T),
    /// There is none.
    Nothing,
    /// Nobody can say, and why.
    Unclear(&'static str),
}

/// What the decision knows of the system configuration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SystemView {
    git: Found<GitFiles>,
    /// Files libgit2 reads.
    covered: Vec<PathBuf>,
    /// Files libgit2 reads even when `GIT_CONFIG_NOSYSTEM` is true.
    always: Vec<PathBuf>,
}

fn is_program(path: &Path) -> bool {
    match std::fs::metadata(path) {
        Ok(meta) => {
            cfg_if::cfg_if! {
                if #[cfg(unix)] {
                    use std::os::unix::fs::PermissionsExt;
                    meta.is_file() && meta.permissions().mode() & 0o111 != 0
                } else {
                    meta.is_file()
                }
            }
        }
        Err(_) => false,
    }
}

/// The first `git` on `path`, as `Command::new("git")` finds it.
fn find_git(path: Option<&OsStr>, host: Host) -> Found<PathBuf> {
    let name = if host == Host::Windows {
        "git.exe"
    } else {
        "git"
    };
    // Without `PATH` the systems other than Windows look in these two.
    let usual = (host != Host::Windows).then_some(OsStr::new("/usr/bin:/bin"));
    let path = path.or(usual);
    for directory in path.into_iter().flat_map(std::env::split_paths) {
        if !directory.is_absolute() {
            return Found::Unclear(UNCLEAR);
        }
        let candidate = directory.join(name);
        if is_program(&candidate) {
            return Found::One(candidate);
        }
    }
    Found::Nothing
}

/// The directory above the one holding `program`.
fn prefix_of(program: &Path) -> Option<&Path> {
    program.parent()?.parent()
}

/// Where a `git` built for `prefix` keeps its system file. A build for `/usr`
/// keeps it in `/etc`, as Git's own makefile does.
fn system_etc(prefix: &Path) -> PathBuf {
    if prefix == Path::new("/usr") || prefix == Path::new("/") {
        PathBuf::from("/etc/gitconfig")
    } else {
        prefix.join("etc").join("gitconfig")
    }
}

/// Apple's `git` (behind the `/usr/bin/git` stub) reads the command-line
/// tools' or Xcode's files.
fn apple_files() -> Vec<PathBuf> {
    [
        "/Library/Developer/CommandLineTools/usr/etc/gitconfig",
        "/Library/Developer/CommandLineTools/usr/share/git-core/gitconfig",
        "/Applications/Xcode.app/Contents/Developer/usr/etc/gitconfig",
        "/Applications/Xcode.app/Contents/Developer/usr/share/git-core/gitconfig",
    ]
    .into_iter()
    .map(PathBuf::from)
    .collect()
}

fn push_unique(files: &mut Vec<PathBuf>, file: PathBuf) {
    if !files.contains(&file) {
        files.push(file);
    }
}

/// The system files of the `git` at `program` (its symbolic links resolved to
/// `resolved`, when they lead elsewhere). `None` when no prefix can be derived.
pub(super) fn derive(
    program: &Path,
    resolved: Option<&Path>,
    host: Host,
    program_data: Option<&Path>,
) -> Option<GitFiles> {
    let prefix = prefix_of(program)?;
    let mut files = GitFiles::default();
    match host {
        Host::Windows => {
            // Git for Windows keeps `etc/gitconfig` at the root of the install,
            // above `cmd`, `bin` and `mingw64/bin`.
            const ARCH: [&str; 3] = ["mingw64", "mingw32", "clangarm64"];
            let is_arch = |dir: &Path| {
                dir.file_name()
                    .and_then(OsStr::to_str)
                    .is_some_and(|name| ARCH.contains(&name.to_ascii_lowercase().as_str()))
            };
            let root = if is_arch(prefix) {
                prefix.parent().unwrap_or(prefix)
            } else {
                prefix
            };
            let etc = root.join("etc").join("gitconfig");
            files.reads.push(etc.clone());
            files.may_read.push(etc);
            push_unique(&mut files.may_read, prefix.join("etc").join("gitconfig"));
            for arch in ARCH {
                push_unique(
                    &mut files.may_read,
                    root.join(arch).join("etc").join("gitconfig"),
                );
            }
            if let Some(data) = program_data {
                let config = data.join("Git").join("config");
                files.reads.push(config.clone());
                files.may_read.push(config);
            }
        }
        Host::Unix | Host::MacOs => {
            let apple = host == Host::MacOs && program == Path::new("/usr/bin/git");
            if apple {
                for file in apple_files() {
                    files.reads.push(file.clone());
                    files.may_read.push(file);
                }
            } else {
                files.reads.push(system_etc(prefix));
            }
            push_unique(&mut files.may_read, system_etc(prefix));
            push_unique(&mut files.may_read, prefix.join("etc").join("gitconfig"));
            push_unique(
                &mut files.may_read,
                prefix.join("share").join("git-core").join("gitconfig"),
            );
            if let Some(other) = resolved.filter(|resolved| *resolved != program)
                && let Some(prefix) = prefix_of(other)
            {
                push_unique(&mut files.may_read, system_etc(prefix));
                push_unique(&mut files.may_read, prefix.join("etc").join("gitconfig"));
                push_unique(
                    &mut files.may_read,
                    prefix.join("share").join("git-core").join("gitconfig"),
                );
            }
        }
    }
    Some(files)
}

fn program_data(env: &GitEnvironment) -> Option<PathBuf> {
    env.get("PROGRAMDATA").map(PathBuf::from)
}

cfg_if::cfg_if! {
    if #[cfg(windows)] {
        /// Files libgit2 reads: the one it finds, and `%PROGRAMDATA%/Git/config`.
        fn covered(env: &GitEnvironment) -> Vec<PathBuf> {
            let mut files: Vec<PathBuf> = git2::Config::find_system().into_iter().collect();
            files.extend(always(env));
            files
        }

        /// libgit2 reads `%PROGRAMDATA%/Git/config` whatever `GIT_CONFIG_NOSYSTEM` says.
        fn always(env: &GitEnvironment) -> Vec<PathBuf> {
            program_data(env)
                .map(|root| root.join("Git").join("config"))
                .into_iter()
                .collect()
        }
    } else {
        /// Files libgit2 reads: the one it finds.
        fn covered(_env: &GitEnvironment) -> Vec<PathBuf> {
            git2::Config::find_system().into_iter().collect()
        }

        /// Nothing is read once `GIT_CONFIG_NOSYSTEM` is true.
        fn always(_env: &GitEnvironment) -> Vec<PathBuf> {
            Vec::new()
        }
    }
}

impl SystemView {
    /// Read what the decision needs from the snapshot and this machine.
    pub(super) fn read(env: &GitEnvironment) -> Self {
        let host = Host::current();
        let git = match find_git(env.get("PATH"), host) {
            Found::One(program) => {
                let resolved = program.canonicalize().ok();
                let data = program_data(env);
                let files = derive(&program, resolved.as_deref(), host, data.as_deref());
                files.map_or(Found::Unclear(NO_PREFIX), Found::One)
            }
            Found::Nothing => Found::Nothing,
            Found::Unclear(why) => Found::Unclear(why),
        };
        Self {
            git,
            covered: covered(env),
            always: always(env),
        }
    }
}

fn same_file(left: &Path, right: &Path) -> bool {
    match (left.canonicalize(), right.canonicalize()) {
        (Ok(left), Ok(right)) => left == right,
        _ => left == right,
    }
}

fn readable(path: &Path) -> bool {
    std::fs::File::open(path).is_ok()
}

fn exists(path: &Path) -> bool {
    match std::fs::symlink_metadata(path) {
        Ok(_) => true,
        Err(error) => error.kind() != std::io::ErrorKind::NotFound,
    }
}

/// How `GIT_CONFIG_NOSYSTEM` reads; `None` when Git and libgit2 might not agree.
fn no_system(env: &GitEnvironment) -> Option<bool> {
    match env.get("GIT_CONFIG_NOSYSTEM") {
        None => Some(false),
        Some(value) => match value.to_str()?.to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "on" => Some(true),
            "" | "0" | "false" | "no" | "off" => Some(false),
            _ => None,
        },
    }
}

fn system_file(why: &'static str, path: &Path) -> Why {
    Why::SystemFile {
        why,
        path: path.to_owned(),
    }
}

/// Whether nothing that `path` sets can change a commit of the index or a tag.
fn says_nothing_of_commits(path: &Path) -> bool {
    const SECTIONS: [&str; 30] = [
        "advice",
        "alias",
        "clone",
        "color",
        "column",
        "credential",
        "diff",
        "difftool",
        "fetch",
        "filter",
        "gc",
        "grep",
        "gui",
        "help",
        "http",
        "init",
        "interactive",
        "lfs",
        "log",
        "man",
        "maintenance",
        "merge",
        "mergetool",
        "pack",
        "pager",
        "protocol",
        "pull",
        "push",
        "rebase",
        "status",
    ];
    const OF_CORE: [&str; 7] = [
        "core.askpass",
        "core.autocrlf",
        "core.editor",
        "core.excludesfile",
        "core.fscache",
        "core.pager",
        "core.symlinks",
    ];
    let Ok(config) = git2::Config::open(path) else {
        return false;
    };
    let Ok(entries) = config.entries(None) else {
        return false;
    };
    let mut all = true;
    let read = entries.for_each(|entry| {
        all &= entry.name().is_ok_and(|name| {
            let section = name.split('.').next().unwrap_or_default();
            SECTIONS.contains(&section) || OF_CORE.contains(&name)
        });
    });
    read.is_ok() && all
}

/// Fail safe: the work is done here only when the system files the `git` on
/// `PATH` may read and the files libgit2 reads are the same files or say nothing
/// of commits, and each that exists can be read.
pub(super) fn check(env: &GitEnvironment, view: &SystemView) -> Result<(), Why> {
    let Some(skip) = no_system(env) else {
        return Err(Why::SystemConfig("GIT_CONFIG_NOSYSTEM value"));
    };
    if skip {
        // Git reads no system file. libgit2 also reads none, except a file
        // it always reads (Windows: `%PROGRAMDATA%/Git/config`).
        let mut always = view.always.iter();
        return match always.find(|path| exists(path) && !says_nothing_of_commits(path)) {
            Some(path) => Err(system_file(ALWAYS, path)),
            None => Ok(()),
        };
    }
    if let Some(named) = env.get("GIT_CONFIG_SYSTEM") {
        // Git reads exactly this file, and so does libgit2 given the variable.
        let path = Path::new(named);
        return if !exists(path) || readable(path) {
            Ok(())
        } else {
            Err(Why::SystemConfig("GIT_CONFIG_SYSTEM file unreadable"))
        };
    }
    let (reads, may_read) = match &view.git {
        Found::One(git) => (&git.reads, git.may_read.as_slice()),
        Found::Nothing => (&view.covered, [].as_slice()),
        Found::Unclear(why) => return Err(Why::SystemConfig(why)),
    };
    let differs = |mine: &[PathBuf], theirs: &[PathBuf], why| {
        for path in mine.iter().filter(|path| exists(path)) {
            if !readable(path) {
                return Err(system_file(UNREADABLE, path));
            }
            let shared = theirs.iter().any(|known| same_file(known, path));
            if !shared && !says_nothing_of_commits(path) {
                return Err(system_file(why, path));
            }
        }
        Ok(())
    };
    differs(may_read, &view.covered, GIT_ONLY)?;
    differs(&view.covered, reads, NATIVE_ONLY)
}

cfg_if::cfg_if! {
    if #[cfg(test)] {
        mod tests;
    }
}
