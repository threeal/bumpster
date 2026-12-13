//! The steps of bumping Go that send requests, run commands, or read and write
//! real files, so they are excluded from coverage instead of being tested.

use super::{
    Bump, TAGS, check_released, current_minor, current_version, declares_go, latest_version,
    newest_version, release_url,
};
use crate::git;
use crate::tool::{self, PullRequest};
use anyhow::{Context, Result};

/// Prepares a bump of Go in the `go` directive of `go.mod` to the given
/// target, which is either a version or one of [`TAGS`], without changing
/// anything yet.
///
/// A version with only a major, or a major and minor, such as `1` or `1.28`,
/// is resolved to the newest stable release matching it.
///
/// If no target is given, Go is bumped to the newest patch release of the
/// minor version it's already on in `go.mod`, since the `go` directive is also
/// the minimum Go version every user of the module needs, so raising the minor
/// version is left to be asked for.
///
/// If the repository is not on its default branch or its working tree is not
/// clean, it asks whether to switch to the default branch or discard the
/// changes first, unless `yes` is set.
///
/// Returns `None`, showing that Go is up to date, if it's already at the
/// version the target resolves to.
///
/// # Errors
///
/// Returns an error if the repository is not ready for the bump, if the
/// target is not a released version or a known tag, or if Go can't be bumped
/// to it, such as when it's already at a newer version.
pub fn prepare(target: Option<&str>, yes: bool) -> Result<Option<Bump>> {
    println!("checking that the repository is ready");
    let base = tool::prepare_repository(yes)?;
    tool::check_paths(&["go.mod"])?;
    let go_mod = tool::read("go.mod")?;
    let version = match target {
        Some(target) => resolve_version(target)?,
        None => resolve_version(&current_minor(&go_mod)?)?,
    };
    let current = current_version(&go_mod)?;
    if tool::compare_versions(&version, current).is_eq() {
        println!("Go is up to date at version {current}");
        return Ok(None);
    }
    Bump::new(&go_mod, version, base).map(Some)
}

/// Finds whether Go in the given `go.mod` file is behind the newest patch
/// release of the minor version it's already on, showing it if it's already
/// up to date.
///
/// Returns a bump of it to that release, with a pull request against the given
/// base branch, or `None` if it's up to date or if `go.mod` has no `go`
/// directive.
///
/// # Errors
///
/// Returns an error if the version of Go can't be read or resolved.
pub fn find_outdated(go_mod: &str, base: &str) -> Result<Option<Bump>> {
    if !declares_go(go_mod) {
        return Ok(None);
    }
    let current = current_version(go_mod)?;
    let version = resolve_version(&current_minor(go_mod)?)?;
    if tool::compare_versions(&version, current).is_le() {
        println!("Go is up to date at version {current}");
        return Ok(None);
    }
    Bump::new(go_mod, version, base.to_string()).map(Some)
}

/// Resolves the target of a bump to the version to bump Go to, where the
/// target is a version, a version with only a major or a major and minor, or
/// one of [`TAGS`].
fn resolve_version(target: &str) -> Result<String> {
    if tool::is_partial_version(target) {
        println!("finding the newest {target}.x version of Go");
        let version = newest_version(&fetch_releases()?, target)?;
        println!("found Go {version}");
        return Ok(version);
    }

    tool::resolve_target(
        "Go",
        target,
        &TAGS,
        |version| check_released(&fetch_releases()?, version),
        |_| latest_version(&fetch_releases()?),
    )
}

/// Fetches the list of Go releases, listing every release from the newest,
/// including unstable ones and those no longer supported.
fn fetch_releases() -> Result<String> {
    let url = "https://go.dev/dl/?mode=json&include=all";
    tool::http_agent()
        .get(url)
        .call()
        .and_then(|mut response| response.body_mut().read_to_string())
        .with_context(|| format!("failed to request {url}"))
}

impl Bump {
    /// Prepares the bump again from the latest default branch, editing
    /// `go.mod` as it is there, so a bump made after another one starts from
    /// the default branch rather than the branch of the one before.
    ///
    /// If the repository is not on its default branch or its working tree is
    /// not clean, it asks whether to switch to the default branch or discard
    /// the changes first, unless `yes` is set.
    ///
    /// # Errors
    ///
    /// Returns an error if the repository is not ready for the bump, or if Go
    /// can no longer be bumped to the version.
    pub fn refresh(self, yes: bool) -> Result<Self> {
        println!("checking that the repository is ready");
        let base = tool::prepare_repository(yes)?;
        tool::check_paths(&["go.mod"])?;
        Self::new(&tool::read("go.mod")?, self.version, base)
    }

    /// Applies the bump, then commits the change to a new branch, pushes it,
    /// and opens a pull request for it, or updates the one already open.
    ///
    /// Returns the pull request, which is the one already open for the bump if
    /// there is one.
    ///
    /// # Errors
    ///
    /// Returns an error if any step of it fails.
    pub fn apply(self, options: tool::CommitOptions) -> Result<PullRequest> {
        let dir = git::prefix()?;
        let branch = tool::branch_name(&dir, "go", &self.version);
        println!("creating branch {branch}");
        git::create_branch(&branch)?;
        println!("updating {}", self.change());
        tool::write("go.mod", &self.edit.content)?;
        println!("committing go.mod");
        git::commit(
            &tool::commit_message(&dir, "Go", &self.version),
            &["go.mod"],
            options,
        )?;
        println!("pushing {branch} to origin");
        git::push(&branch)?;

        tool::open_or_update_pull_request(
            &branch,
            &self.base,
            &dir,
            "Go",
            &self.version,
            &release_url(&self.version),
        )
    }
}
