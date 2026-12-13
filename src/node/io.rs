//! The steps of bumping Node.js that send requests, run commands, or read and
//! write real files, so they are excluded from coverage instead of being tested.

use super::{
    Bump, TAGS, current_major, current_version, declares_node, newest_version, tag_version,
};
use crate::tool::{self, PullRequest};
use crate::{command, git};
use anyhow::{Context, Result};

/// Prepares a bump of Node.js in the `devEngines.runtime` field of
/// `package.json` to the given target, which is either a version or one of
/// [`TAGS`], without changing anything yet.
///
/// A version with only a major, or a major and minor, such as `24` or `24.22`,
/// is resolved to the newest release matching it.
///
/// If no target is given, Node.js is bumped to the newest release of the major
/// version it's already on in `package.json`.
///
/// If the repository is not on its default branch or its working tree is not
/// clean, it asks whether to switch to the default branch or discard the
/// changes first, unless `yes` is set.
///
/// Returns `None`, showing that Node.js is up to date, if it's already at the
/// version the target resolves to.
///
/// # Errors
///
/// Returns an error if the repository is not ready for the bump, if the
/// target is not a released version or a known tag, or if Node.js can't be
/// bumped to it, such as when it's already at a newer version.
pub fn prepare(target: Option<&str>, yes: bool) -> Result<Option<Bump>> {
    println!("checking that the repository is ready");
    let base = tool::prepare_repository(yes)?;
    tool::check_paths(&["package.json"])?;
    let package_json = tool::read("package.json")?;
    let version = match target {
        Some(target) => resolve_version(target)?,
        None => resolve_version(&current_major(&package_json)?)?,
    };
    let current = current_version(&package_json)?;
    if tool::compare_versions(&version, &current).is_eq() {
        println!("Node.js is up to date at version {current}");
        return Ok(None);
    }
    Bump::new(&package_json, version, base).map(Some)
}

/// Finds whether Node.js in the given `package.json` file is behind the newest
/// release of the major version it's already on, showing it if it's already
/// up to date.
///
/// Returns a bump of it to that release, with a pull request against the given
/// base branch, or `None` if it's up to date or if `devEngines.runtime`
/// doesn't declare Node.js.
///
/// # Errors
///
/// Returns an error if `package.json` can't be parsed, or if the version of
/// Node.js can't be read or resolved.
pub fn find_outdated(package_json: &str, base: &str) -> Result<Option<Bump>> {
    if !declares_node(package_json)? {
        return Ok(None);
    }
    let current = current_version(package_json)?;
    let version = resolve_version(&current_major(package_json)?)?;
    if tool::compare_versions(&version, &current).is_le() {
        println!("Node.js is up to date at version {current}");
        return Ok(None);
    }
    Bump::new(package_json, version, base.to_string()).map(Some)
}

/// Resolves the target of a bump to the version to bump Node.js to, where the
/// target is a version, a version with only a major or a major and minor, or
/// one of [`TAGS`].
fn resolve_version(target: &str) -> Result<String> {
    if tool::is_partial_version(target) {
        println!("finding the newest {target}.x version of Node.js");
        let version = newest_version(&fetch_index()?, target)?;
        println!("found Node.js {version}");
        return Ok(version);
    }

    tool::resolve_target(
        "Node.js",
        target,
        &TAGS,
        |version| tool::check_release("Node.js", "nodejs/node", "v", version),
        |tag| tag_version(&fetch_index()?, tag),
    )
}

/// Fetches the index of Node.js releases, listing every release from the
/// newest.
fn fetch_index() -> Result<String> {
    let url = "https://nodejs.org/dist/index.json";
    tool::http_agent()
        .get(url)
        .call()
        .and_then(|mut response| response.body_mut().read_to_string())
        .with_context(|| format!("failed to request {url}"))
}

impl Bump {
    /// Prepares the bump again from the latest default branch, editing
    /// `package.json` as it is there, so a bump made after another one starts
    /// from the default branch rather than the branch of the one before.
    ///
    /// If the repository is not on its default branch or its working tree is
    /// not clean, it asks whether to switch to the default branch or discard
    /// the changes first, unless `yes` is set.
    ///
    /// # Errors
    ///
    /// Returns an error if the repository is not ready for the bump, or if
    /// Node.js can no longer be bumped to the version.
    pub fn refresh(self, yes: bool) -> Result<Self> {
        println!("checking that the repository is ready");
        let base = tool::prepare_repository(yes)?;
        tool::check_paths(&["package.json"])?;
        Self::new(&tool::read("package.json")?, self.version, base)
    }

    /// Applies the bump, with `pnpm-lock.yaml` updated to match if it exists,
    /// since pnpm records the runtime in it, then commits the change to a new
    /// branch with the given options, pushes it, and opens a pull request for
    /// it, or updates the one already open.
    ///
    /// Returns the pull request, which is the one already open for the bump if
    /// there is one.
    ///
    /// # Errors
    ///
    /// Returns an error if any step of it fails.
    pub fn apply(self, options: tool::CommitOptions) -> Result<PullRequest> {
        let dir = git::prefix()?;
        let branch = tool::branch_name(&dir, "node", &self.version);
        println!("creating branch {branch}");
        git::create_branch(&branch)?;
        println!("updating {}", self.change());
        tool::write("package.json", &self.edit.content)?;
        let paths: &[&str] = if std::path::Path::new("pnpm-lock.yaml").exists() {
            println!("updating pnpm-lock.yaml (pnpm install --lockfile-only)");
            command::run("pnpm", &["install", "--lockfile-only"])?;
            &["package.json", "pnpm-lock.yaml"]
        } else {
            &["package.json"]
        };
        println!("committing {}", paths.join(" and "));
        git::commit(
            &tool::commit_message(&dir, "Node.js", &self.version),
            paths,
            options,
        )?;
        println!("pushing {branch} to origin");
        git::push(&branch)?;

        tool::open_or_update_pull_request(
            &branch,
            &self.base,
            &dir,
            "Node.js",
            &self.version,
            &tool::release_url("nodejs/node", "v", &self.version),
        )
    }
}
