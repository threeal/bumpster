//! Preparing and applying the bumps of every supported tool, which send
//! requests and run commands, so they are excluded from coverage instead of
//! being tested.

use super::Bump;
use crate::tool::{self, Outdated, PullRequest};
use crate::{dprint, go, node, pnpm, sdkman};
use anyhow::Result;

/// Prepares a bump of every supported tool in the repository that is behind
/// the version its own bump defaults to, without changing anything yet,
/// showing each one that is already up to date.
///
/// Tools the repository doesn't use are skipped without showing anything,
/// while a tool whose file can't be read or whose version can't be read or
/// resolved, and an entry of a tool that isn't supported, are skipped with a
/// warning, without stopping the other tools.
///
/// If the repository is not on its default branch or its working tree is not
/// clean, it asks whether to switch to the default branch or discard the
/// changes first, unless `yes` is set.
///
/// Returns the bumps of the tools that are behind, in the order of dprint
/// plugins, Go, Node.js, pnpm, then SDKMAN! candidates, along with whether
/// anything was skipped.
///
/// # Errors
///
/// Returns an error if the repository is not ready for the bumps.
pub fn prepare_outdated(yes: bool) -> Result<Outdated<Bump>> {
    println!("checking that the repository is ready");
    let base = tool::prepare_repository(yes)?;
    let mut outdated = Outdated::default();
    if let Some(dprint_json) = outdated.or_skip("dprint", tool::read_if_exists("dprint.json")) {
        let found = outdated.or_skip("dprint", dprint::find_outdated(&dprint_json, &base));
        outdated.extend(found.map(Bump::Dprint));
    }
    if let Some(go_mod) = outdated.or_skip("Go", tool::read_if_exists("go.mod")) {
        let found = outdated.or_skip("Go", go::find_outdated(&go_mod, &base));
        outdated.bumps.extend(found.map(Bump::Go));
    }
    let package_json = tool::read_if_exists("package.json");
    if let Some(package_json) = outdated.or_skip("Node.js and pnpm", package_json) {
        let found = outdated.or_skip("Node.js", node::find_outdated(&package_json, &base));
        outdated.bumps.extend(found.map(Bump::Node));
        let found = outdated.or_skip("pnpm", pnpm::find_outdated(&package_json, &base));
        outdated.bumps.extend(found.map(Bump::Pnpm));
    }
    if let Some(sdkmanrc) = outdated.or_skip("SDKMAN!", tool::read_if_exists(".sdkmanrc")) {
        let found = outdated.or_skip("SDKMAN!", sdkman::find_outdated(&sdkmanrc, &base));
        outdated.extend(found.map(Bump::Sdkman));
    }
    Ok(outdated)
}

impl Bump {
    /// Prepares the bump again from the latest default branch, as the bump of
    /// its tool does.
    ///
    /// # Errors
    ///
    /// Returns an error if the bump of its tool can't be prepared again.
    pub fn refresh(self, yes: bool) -> Result<Self> {
        match self {
            Self::Dprint(bump) => bump.refresh(yes).map(Self::Dprint),
            Self::Go(bump) => bump.refresh(yes).map(Self::Go),
            Self::Node(bump) => bump.refresh(yes).map(Self::Node),
            Self::Pnpm(bump) => bump.refresh(yes).map(Self::Pnpm),
            Self::Sdkman(bump) => bump.refresh(yes).map(Self::Sdkman),
        }
    }

    /// Applies the bump, committing it with the given options, as the bump of
    /// its tool does.
    ///
    /// # Errors
    ///
    /// Returns an error if any step of it fails.
    pub fn apply(self, options: tool::CommitOptions) -> Result<PullRequest> {
        match self {
            Self::Dprint(bump) => bump.apply(options),
            Self::Go(bump) => bump.apply(options),
            Self::Node(bump) => bump.apply(options),
            Self::Pnpm(bump) => bump.apply(options),
            Self::Sdkman(bump) => bump.apply(options),
        }
    }
}
