//! The steps of bumping a SDKMAN! candidate that send requests, run commands,
//! or read and write real files, so they are excluded from coverage instead of
//! being tested.

use super::{
    Bump, Candidate, Identifier, PLATFORM, TAGS, current_identifier, find_candidates,
    newest_identifier,
};
use crate::git;
use crate::tool::{self, Outdated, PullRequest};
use anyhow::{Context, Result};

/// Prepares a bump of a SDKMAN! candidate in `.sdkmanrc` to the given target,
/// which is either a version or one of [`TAGS`], without changing anything
/// yet.
///
/// The target is resolved to the newest Temurin identifier whose version is
/// the given version or starts with it, such as `27` for `27.0.1.1+4-tem`, or
/// to the newest one of any version for `latest`.
///
/// If no target is given, the candidate is bumped to the newest identifier of
/// the major version it's already on in `.sdkmanrc`, since a JDK is usually
/// kept on an LTS release on purpose, so moving to another major version is
/// left to be asked for.
///
/// If the repository is not on its default branch or its working tree is not
/// clean, it asks whether to switch to the default branch or discard the
/// changes first, unless `yes` is set.
///
/// Returns `None`, showing that the candidate is up to date, if it's already
/// at the identifier the target resolves to.
///
/// # Errors
///
/// Returns an error if the repository is not ready for the bump, if the
/// candidate is not pinned by a Temurin identifier, if the target is not a
/// version or a known tag, if no identifier matches it, or if the candidate
/// can't be bumped to it, such as when it's already at a newer version.
pub fn prepare<'a>(
    candidate: &'a Candidate,
    target: Option<&str>,
    yes: bool,
) -> Result<Option<Bump<'a>>> {
    println!("checking that the repository is ready");
    let base = tool::prepare_repository(yes)?;
    tool::check_paths(&[".sdkmanrc"])?;
    let sdkmanrc = tool::read(".sdkmanrc")?;
    let current = current_identifier(&sdkmanrc, candidate)?;
    let target = target.map_or_else(|| current.major().to_string(), str::to_string);
    let identifier = resolve_identifier(candidate, &target)?;
    if identifier == current.raw {
        println!("{} is up to date at version {current}", candidate.name);
        return Ok(None);
    }
    Bump::new(candidate, &sdkmanrc, identifier, base).map(Some)
}

/// Prepares a bump of every supported candidate in `.sdkmanrc` that is behind
/// the newest Temurin identifier of its major version, without changing
/// anything yet.
///
/// It warns about each candidate that isn't supported, including one pinned
/// by an identifier from another vendor, and shows each one that is already up
/// to date.
///
/// If the repository is not on its default branch or its working tree is not
/// clean, it asks whether to switch to the default branch or discard the
/// changes first, unless `yes` is set.
///
/// Returns the bumps in the order their candidates appear in `.sdkmanrc`,
/// which is empty if every supported candidate is up to date, along with
/// whether any candidate was skipped for not being supported.
///
/// # Errors
///
/// Returns an error if the repository is not ready for the bumps, or if the
/// identifier of a candidate can't be read or resolved.
pub fn prepare_outdated(yes: bool) -> Result<Outdated<Bump<'static>>> {
    println!("checking that the repository is ready");
    let base = tool::prepare_repository(yes)?;
    tool::check_paths(&[".sdkmanrc"])?;
    find_outdated(&tool::read(".sdkmanrc")?, &base)
}

/// Finds every supported candidate in the given `.sdkmanrc` file that is
/// behind the newest Temurin identifier of its major version, warning about
/// each candidate that isn't supported, including one pinned by an identifier
/// from another vendor, and showing each one that is already up to date.
///
/// Returns a bump for each of them, with a pull request against the given base
/// branch, in the order their candidates appear in the file, along with
/// whether any candidate was skipped for not being supported.
///
/// # Errors
///
/// Returns an error if the identifier of a candidate can't be read or
/// resolved.
pub fn find_outdated(sdkmanrc: &str, base: &str) -> Result<Outdated<Bump<'static>>> {
    let candidates = find_candidates(sdkmanrc);
    for (key, value) in &candidates.unsupported {
        println!("warning: {key}={value} in .sdkmanrc is not supported, skipping");
    }

    let mut outdated = Outdated {
        bumps: Vec::new(),
        skipped: !candidates.unsupported.is_empty(),
    };
    for candidate in candidates.supported {
        let current = current_identifier(sdkmanrc, candidate)?;
        let identifier = resolve_identifier(candidate, current.major())?;
        let newer = Identifier::parse(&identifier)
            .is_some_and(|identifier| identifier.compare(&current).is_gt());
        if !newer {
            println!("{} is up to date at version {current}", candidate.name);
            continue;
        }
        outdated.bumps.push(Bump::new(
            candidate,
            sdkmanrc,
            identifier,
            base.to_string(),
        )?);
    }
    Ok(outdated)
}

/// Resolves the target of a bump, which is either a version or one of
/// [`TAGS`], to the newest Temurin identifier of a candidate in SDKMAN!,
/// showing what it looks for and finds.
fn resolve_identifier(candidate: &Candidate, target: &str) -> Result<String> {
    if !tool::is_version(target) {
        tool::check_tag(candidate.name, target, &TAGS)?;
    }
    if target == "latest" {
        println!("finding the latest version of {}", candidate.name);
    } else {
        println!(
            "finding the newest {target}.x version of {}",
            candidate.name
        );
    }
    let identifier = newest_identifier(candidate, &fetch_identifiers(candidate)?, target)?;
    println!("found {} {identifier}", candidate.name);
    Ok(identifier)
}

/// Fetches the identifiers of a candidate that SDKMAN! serves for
/// [`PLATFORM`], as a comma-separated list.
fn fetch_identifiers(candidate: &Candidate) -> Result<String> {
    let url = format!(
        "https://api.sdkman.io/2/candidates/{}/{PLATFORM}/versions/all",
        candidate.key
    );
    tool::http_agent()
        .get(&url)
        .call()
        .and_then(|mut response| response.body_mut().read_to_string())
        .with_context(|| format!("failed to request {url}"))
}

impl Bump<'_> {
    /// Prepares the bump again from the latest default branch, editing
    /// `.sdkmanrc` as it is there, so a bump made after another one starts
    /// from the default branch rather than the branch of the one before.
    ///
    /// If the repository is not on its default branch or its working tree is
    /// not clean, it asks whether to switch to the default branch or discard
    /// the changes first, unless `yes` is set.
    ///
    /// # Errors
    ///
    /// Returns an error if the repository is not ready for the bump, or if the
    /// candidate can no longer be bumped to the identifier.
    pub fn refresh(self, yes: bool) -> Result<Self> {
        println!("checking that the repository is ready");
        let base = tool::prepare_repository(yes)?;
        tool::check_paths(&[".sdkmanrc"])?;
        Self::new(
            self.candidate,
            &tool::read(".sdkmanrc")?,
            self.identifier,
            base,
        )
    }

    /// Applies the bump, then commits the change to a new branch with the given
    /// options, pushes it, and opens a pull request for it linking to the
    /// release notes of the identifier, or updates the one already open.
    ///
    /// Returns the pull request, which is the one already open for the bump if
    /// there is one.
    ///
    /// # Errors
    ///
    /// Returns an error if any step of it fails.
    pub fn apply(self, options: tool::CommitOptions) -> Result<PullRequest> {
        let candidate = self.candidate;
        let dir = git::prefix()?;
        let branch = tool::branch_name(&dir, candidate.key, &self.identifier);
        println!("creating branch {branch}");
        git::create_branch(&branch)?;
        println!("updating {}", self.change());
        tool::write(".sdkmanrc", &self.edit.content)?;
        println!("committing .sdkmanrc");
        git::commit(
            &tool::commit_message(&dir, candidate.name, &self.identifier),
            &[".sdkmanrc"],
            options,
        )?;
        println!("pushing {branch} to origin");
        git::push(&branch)?;

        let release_url = Identifier::parse(&self.identifier)
            .context("the bumped identifier is not a Temurin identifier")?
            .release_url();
        tool::open_or_update_pull_request(
            &branch,
            &self.base,
            &dir,
            candidate.name,
            &self.identifier,
            &release_url,
        )
    }
}
