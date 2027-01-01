//! Tests of commit and tag.
//!
//! * `route` proves that each condition of the rule leaves the work to Git, by
//!   the answer and, for hooks, by the hook's side effect;
//! * `differential` does the same operation here on one repository and with
//!   real Git on an identical twin, and compares object ids, references,
//!   reflogs, the index and failure codes;
//! * `route_config` covers the inputs of the rule beyond hooks and signing;
//! * `environment` does the same with Git's own variables set, in a clean
//!   child process.

mod compat;
#[macro_use]
mod support;

// Its tests are Unix-only (shell hooks and a mock signer), and so are its helpers.
cfg_if::cfg_if! {
    if #[cfg(unix)] {
        mod commit_tag_characterization;
    }
}
mod commit_tag_identity_characterization;
mod differential_commit;
mod differential_edges;
mod differential_tag;
mod environment;
mod real_git;
mod reasons;
mod route_commit;
mod route_config;
mod route_forms;
mod route_tag;
mod verify;
