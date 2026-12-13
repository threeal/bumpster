//! Wrappers around the `git` command.
//!
//! These run real `git` commands, so they are excluded from coverage instead
//! of being tested with throwaway repositories.

use crate::command::run;
use crate::tool::CommitOptions;
use anyhow::Result;

/// Returns the path of the root of the current repository.
pub fn root() -> Result<String> {
    run("git", &["rev-parse", "--show-toplevel"])
}

/// Returns the path of the current directory relative to the root of the
/// current repository, without a trailing slash, which is empty at the root.
pub fn prefix() -> Result<String> {
    let prefix = run("git", &["rev-parse", "--show-prefix"])?;
    Ok(prefix.trim_end_matches('/').to_string())
}

/// Returns the name of the current branch.
pub fn current_branch() -> Result<String> {
    run("git", &["branch", "--show-current"])
}

/// Returns the changes in the working tree, including untracked files, in
/// git's short status format, one file per line, or an empty string if there
/// are none.
pub fn changes() -> Result<String> {
    run("git", &["status", "--short"])
}

/// Discards the changes in the whole working tree, even from a subdirectory,
/// by resetting tracked files, including staged changes, and removing
/// untracked files, keeping ignored files.
pub fn discard_changes() -> Result<()> {
    run("git", &["reset", "--hard"])?;
    run("git", &["clean", "-fd", "--", ":/"]).map(|_| ())
}

/// Fast-forwards the current branch to the given branch of `origin`, failing
/// instead if it can't be fast-forwarded.
pub fn pull(branch: &str) -> Result<()> {
    run("git", &["pull", "--ff-only", "origin", branch]).map(|_| ())
}

/// Returns whether the given branch has commits that its counterpart on
/// `origin` doesn't.
pub fn is_ahead_of_origin(branch: &str) -> Result<bool> {
    let range = format!("origin/{branch}..{branch}");
    Ok(run("git", &["rev-list", "--count", &range])? != "0")
}

/// Switches to an existing branch.
pub fn switch(branch: &str) -> Result<()> {
    run("git", &["switch", branch]).map(|_| ())
}

/// Creates a new branch and switches to it, resetting the branch if it
/// already exists.
pub fn create_branch(name: &str) -> Result<()> {
    run("git", &["switch", "-C", name]).map(|_| ())
}

/// Commits the given files, skipping git hooks, with a sign-off and signature
/// if the given options ask for them.
pub fn commit(message: &str, paths: &[&str], options: CommitOptions) -> Result<()> {
    let mut args = vec!["commit", "-n"];
    if options.signoff {
        args.push("-s");
    }
    if options.gpg_sign {
        args.push("-S");
    }
    args.extend(["-m", message, "--"]);
    args.extend_from_slice(paths);
    run("git", &args).map(|_| ())
}

/// Pushes the given branch to `origin` and sets it as the upstream,
/// overwriting the branch on `origin` only if it's still where this clone last
/// saw it.
pub fn push(branch: &str) -> Result<()> {
    run(
        "git",
        &["push", "--force-with-lease", "-u", "origin", branch],
    )
    .map(|_| ())
}
