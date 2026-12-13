//! The steps of bumping a dprint plugin that send requests, run commands, or
//! read and write real files, so they are excluded from coverage instead of
//! being tested.

use super::{Bump, Plugin, TAGS, find_plugins, read_version};
use crate::git;
use crate::tool::{self, Outdated, PullRequest};
use anyhow::Result;

/// Prepares a bump of a dprint plugin in the `plugins` field of `dprint.json`
/// to the given target, which is either a version or one of [`TAGS`], without
/// changing anything yet.
///
/// If no target is given, the plugin is bumped to the `latest` tag.
///
/// If the repository is not on its default branch or its working tree is not
/// clean, it asks whether to switch to the default branch or discard the
/// changes first, unless `yes` is set.
///
/// Returns `None`, showing that the plugin is up to date, if it's already at
/// the version the target resolves to.
///
/// # Errors
///
/// Returns an error if the repository is not ready for the bump, if the
/// target is not a released version or a known tag, or if the plugin can't be
/// bumped to it, such as when it's already at a newer version.
pub fn prepare<'a>(
    plugin: &'a Plugin,
    target: Option<&str>,
    yes: bool,
) -> Result<Option<Bump<'a>>> {
    println!("checking that the repository is ready");
    let base = tool::prepare_repository(yes)?;
    tool::check_paths(&["dprint.json"])?;
    let target = target.unwrap_or("latest");
    let version = tool::resolve_target(
        plugin.name,
        target,
        &TAGS,
        |version| tool::check_release(plugin.name, plugin.repository, plugin.tag_prefix, version),
        |_| tool::latest_release(plugin.repository, plugin.tag_prefix),
    )?;
    let dprint_json = tool::read("dprint.json")?;
    let current = read_version(&dprint_json, plugin.url_prefix)?;
    if tool::compare_versions(&version, current).is_eq() {
        println!("{} is up to date at version {current}", plugin.name);
        return Ok(None);
    }
    Bump::new(plugin, &dprint_json, version, base).map(Some)
}

/// Prepares a bump of every supported plugin in the `plugins` field of
/// `dprint.json` that is behind its latest release, without changing anything
/// yet.
///
/// It warns about each plugin that isn't supported, and shows each one that is
/// already up to date.
///
/// If the repository is not on its default branch or its working tree is not
/// clean, it asks whether to switch to the default branch or discard the
/// changes first, unless `yes` is set.
///
/// Returns the bumps in the order their plugins appear in `dprint.json`, which
/// is empty if every supported plugin is up to date, along with whether any
/// plugin was skipped for not being supported.
///
/// # Errors
///
/// Returns an error if the repository is not ready for the bumps, or if the
/// version of a plugin can't be read or its latest release can't be found.
pub fn prepare_outdated(yes: bool) -> Result<Outdated<Bump<'static>>> {
    println!("checking that the repository is ready");
    let base = tool::prepare_repository(yes)?;
    tool::check_paths(&["dprint.json"])?;
    find_outdated(&tool::read("dprint.json")?, &base)
}

/// Finds every supported plugin in the given `dprint.json` file that is behind
/// its latest release, warning about each plugin that isn't supported and
/// showing each one that is already up to date.
///
/// Returns a bump for each of them, with a pull request against the given base
/// branch, in the order their plugins appear in the file, along with whether
/// any plugin was skipped for not being supported.
///
/// # Errors
///
/// Returns an error if the version of a plugin can't be read or its latest
/// release can't be found.
pub fn find_outdated(dprint_json: &str, base: &str) -> Result<Outdated<Bump<'static>>> {
    let plugins = find_plugins(dprint_json);
    for url in &plugins.unsupported {
        println!("warning: {url} is not supported, skipping");
    }

    let mut outdated = Outdated {
        bumps: Vec::new(),
        skipped: !plugins.unsupported.is_empty(),
    };
    for plugin in plugins.supported {
        let current = read_version(dprint_json, plugin.url_prefix)?;
        println!("finding the latest version of {}", plugin.name);
        let version = tool::latest_release(plugin.repository, plugin.tag_prefix)?;
        if tool::compare_versions(&version, current).is_le() {
            println!("{} is up to date at version {current}", plugin.name);
            continue;
        }
        outdated
            .bumps
            .push(Bump::new(plugin, dprint_json, version, base.to_string())?);
    }
    Ok(outdated)
}

impl Bump<'_> {
    /// Prepares the bump again from the latest default branch, editing
    /// `dprint.json` as it is there, so a bump made after another one starts
    /// from the default branch rather than the branch of the one before.
    ///
    /// If the repository is not on its default branch or its working tree is
    /// not clean, it asks whether to switch to the default branch or discard
    /// the changes first, unless `yes` is set.
    ///
    /// # Errors
    ///
    /// Returns an error if the repository is not ready for the bump, or if the
    /// plugin can no longer be bumped to the version.
    pub fn refresh(self, yes: bool) -> Result<Self> {
        println!("checking that the repository is ready");
        let base = tool::prepare_repository(yes)?;
        Self::new(self.plugin, &tool::read("dprint.json")?, self.version, base)
    }

    /// Applies the bump, then commits the change to a new branch with the given
    /// options, pushes it, and opens a pull request for it, or updates the one
    /// already open.
    ///
    /// Returns the pull request, which is the one already open for the bump if
    /// there is one.
    ///
    /// # Errors
    ///
    /// Returns an error if any step of it fails.
    pub fn apply(self, options: tool::CommitOptions) -> Result<PullRequest> {
        let plugin = self.plugin;
        let dir = git::prefix()?;
        let branch = tool::branch_name(&dir, plugin.name, &self.version);
        println!("creating branch {branch}");
        git::create_branch(&branch)?;
        println!("updating {}", self.change());
        tool::write("dprint.json", &self.edit.content)?;
        println!("committing dprint.json");
        git::commit(
            &tool::commit_message(&dir, plugin.name, &self.version),
            &["dprint.json"],
            options,
        )?;
        println!("pushing {branch} to origin");
        git::push(&branch)?;

        tool::open_or_update_pull_request(
            &branch,
            &self.base,
            &dir,
            plugin.name,
            &self.version,
            &tool::release_url(plugin.repository, plugin.tag_prefix, &self.version),
        )
    }
}
