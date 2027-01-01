# gwz-git

Follow the workspace AGENTS.md and AGENTS_GWZ.md. Use tests first.

This crate owns the behavior of a single repository. It knows nothing of workspaces,
protocols or endpoints, and it starts no program: what only Git can do is answered with the
reason (`native_commit::Answer::NeedsGit`), and the caller runs `git`. The tests start real
Git to compare with.

Keep native types private. All control-flow bodies use braces; Rust conditional
sections require cfg_if blocks or enclosing platform modules. Verify disabled
branches as source too.
