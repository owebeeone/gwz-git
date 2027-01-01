# gwz-git

What [GWZ](https://github.com/owebeeone/gwz-cli) does with a single Git repository, over
libgit2 (the fork [git2-rs](https://github.com/owebeeone/git2-rs), published as `gwz-git2`).
It is made for GWZ, and its interface changes as GWZ needs it.

The crate starts no program, uses no network and changes nothing of the process. A
`Repository` owns one handle: move it between threads, but do not share it. Everything it
returns is an owned record.

```rust,no_run
use gwz_git::{ObjectId, Repository};

fn inspect(path: &std::path::Path, full_id: &str) -> Result<(), gwz_git::Error> {
    let repository = Repository::open_exact(path)?;
    let id = ObjectId::parse_hex(repository.object_format(), full_id)?;
    let commit = repository.read_commit(id)?;
    println!("{} has {} parents", commit.id, commit.parents.len());
    Ok(())
}
```

- `Repository` reads: HEAD, tags, commits and their graph, committed files, changed paths,
  the status, the index, remotes.
- `native_commit` commits the index and creates and deletes tags, with the same result as
  Git to the byte, or answers why only Git can do it (a hook, signing, a setting that
  libgit2 does not follow) before it has changed anything.

Exact opening: a path names a worktree root, a Git directory or a bare root. The parents of
a nested path are not searched.

## Working on it

git2-rs has to lie beside this repository, at the commit in `.github/git2-rs.commit`, with
its submodule.

```text
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

On a published GitHub release, `release.yml` publishes the crate to crates.io.
