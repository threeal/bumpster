//! The steps of bumping pnpm that send requests, run commands, or read and
//! write real files, so they are excluded from coverage instead of being tested.

use super::{
    Bump, Field, TAGS, check_published, current_major, current_version, newest_version,
    parse_package_json, tag_version,
};
use crate::tool::{self, PullRequest};
use crate::{command, git};
use anyhow::{Context, Result};

/// Prepares a bump of pnpm in `package.json` to the given target, which is
/// either a version or one of [`TAGS`], without changing anything yet.
///
/// A version with only a major, or a major and minor, such as `10` or `10.18`,
/// is resolved to the newest release matching it.
///
/// If no target is given, pnpm is bumped to the newest release of the major
/// version it's already on in `package.json`.
///
/// Versions and tags are looked up in the npm registry, where pnpm is
/// installed from.
///
/// pnpm is bumped in the `devEngines.packageManager` field, or in the
/// `packageManager` field if the former is not set.
///
/// If the repository is not on its default branch or its working tree is not
/// clean, it asks whether to switch to the default branch or discard the
/// changes first, unless `yes` is set.
///
/// Returns `None`, showing that pnpm is up to date, if it's already at the
/// version the target resolves to.
///
/// # Errors
///
/// Returns an error if the repository is not ready for the bump, if the
/// target is not a released version or a known tag, or if pnpm can't be
/// bumped to it, such as when it's already at a newer version.
pub fn prepare(target: Option<&str>, yes: bool) -> Result<Option<Bump>> {
    println!("checking that the repository is ready");
    let base = tool::prepare_repository(yes)?;
    let package_json = tool::read("package.json")?;
    let value = parse_package_json(&package_json)?;
    let field = Field::find(&value)?;
    tool::check_paths(field.paths())?;
    let version = match target {
        Some(target) => resolve_version(target)?,
        None => resolve_version(&current_major(&value, &field)?)?,
    };
    let current = current_version(&value, &field)?;
    if tool::compare_versions(&version, current).is_eq() {
        println!("pnpm is up to date at version {current}");
        return Ok(None);
    }
    Bump::new(&package_json, version, base).map(Some)
}

/// Finds whether pnpm in the given `package.json` file is behind the newest
/// release of the major version it's already on, showing it if it's already
/// up to date.
///
/// Returns a bump of it to that release, with a pull request against the given
/// base branch, or `None` if it's up to date or if pnpm isn't the package
/// manager declared in `package.json`.
///
/// # Errors
///
/// Returns an error if `package.json` can't be parsed, if the files the bump
/// edits don't exist, or if the version of pnpm can't be read or resolved.
pub fn find_outdated(package_json: &str, base: &str) -> Result<Option<Bump>> {
    let value = parse_package_json(package_json)?;
    let Some(field) = Field::find_pnpm(&value) else {
        return Ok(None);
    };
    tool::check_paths(field.paths())?;
    let current = current_version(&value, &field)?;
    let version = resolve_version(&current_major(&value, &field)?)?;
    if tool::compare_versions(&version, current).is_le() {
        println!("pnpm is up to date at version {current}");
        return Ok(None);
    }
    Bump::new(package_json, version, base.to_string()).map(Some)
}

/// Resolves the target of a bump to the version to bump pnpm to, where the
/// target is a version, a version with only a major or a major and minor, or
/// one of [`TAGS`].
fn resolve_version(target: &str) -> Result<String> {
    if tool::is_partial_version(target) {
        println!("finding the newest {target}.x version of pnpm");
        let version = newest_version(&fetch_registry()?, target)?;
        println!("found pnpm {version}");
        return Ok(version);
    }

    tool::resolve_target(
        "pnpm",
        target,
        &TAGS,
        |version| check_published(&fetch_registry()?, version),
        |tag| tag_version(&fetch_registry()?, tag),
    )
}

/// Fetches the document of pnpm in the npm registry, in its abbreviated form
/// that lists every published version along with the dist-tags.
fn fetch_registry() -> Result<String> {
    let url = "https://registry.npmjs.org/pnpm";
    tool::http_agent()
        .get(url)
        .header("Accept", "application/vnd.npm.install-v1+json")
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
    /// pnpm can no longer be bumped to the version.
    pub fn refresh(self, yes: bool) -> Result<Self> {
        println!("checking that the repository is ready");
        let base = tool::prepare_repository(yes)?;
        let bump = Self::new(&tool::read("package.json")?, self.version, base)?;
        tool::check_paths(bump.field.paths())?;
        Ok(bump)
    }

    /// Applies the bump, with `pnpm-lock.yaml` updated to match if pnpm is
    /// bumped in the `devEngines.packageManager` field, then commits the
    /// change to a new branch with the given options, pushes it, and opens a
    /// pull request for it, or updates the one already open.
    ///
    /// Returns the pull request, which is the one already open for the bump if
    /// there is one.
    ///
    /// # Errors
    ///
    /// Returns an error if any step of it fails.
    pub fn apply(self, options: tool::CommitOptions) -> Result<PullRequest> {
        let paths = self.field.paths();
        let dir = git::prefix()?;
        let branch = tool::branch_name(&dir, "pnpm", &self.version);
        println!("creating branch {branch}");
        git::create_branch(&branch)?;
        println!("updating {}", self.change());
        tool::write("package.json", &self.edit.content)?;
        if self.field == Field::DevEngines {
            println!("updating pnpm-lock.yaml (pnpm install --lockfile-only)");
            command::run("pnpm", &["install", "--lockfile-only"])?;
        }
        println!("committing {}", paths.join(" and "));
        git::commit(
            &tool::commit_message(&dir, "pnpm", &self.version),
            paths,
            options,
        )?;
        println!("pushing {branch} to origin");
        git::push(&branch)?;

        tool::open_or_update_pull_request(
            &branch,
            &self.base,
            &dir,
            "pnpm",
            &self.version,
            &tool::release_url("pnpm/pnpm", "v", &self.version),
        )
    }
}
