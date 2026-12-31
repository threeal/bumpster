//! Steps shared by the bump flows that send requests, run commands, or read
//! and write real files, so they are excluded from coverage instead of being
//! tested.

use super::{
    PullRequest, check_tag, is_version, normalize_dir, pull_request_body, pull_request_title,
    release_url, release_version,
};
use crate::{gh, git, prompt};
use anyhow::{Context, Result, bail};
use std::io::IsTerminal;

/// Enters the project at the given directory relative to the root of the
/// current git repository, making it the current directory, so its tools are
/// bumped there instead.
///
/// # Errors
///
/// Returns an error if not in a git repository, or if the directory leads
/// outside the repository or isn't a directory.
pub fn enter_project(dir: &str) -> Result<()> {
    let path = std::path::Path::new(&git::root()?).join(normalize_dir(dir)?);
    if !path.is_dir() {
        bail!("{dir} is not a directory in the repository");
    }
    std::env::set_current_dir(&path).with_context(|| format!("failed to enter {}", path.display()))
}

/// Prepares the current repository for a bump, by first checking that `gh` is
/// logged in to open the pull request, so nothing is discarded for a bump that
/// can't be made, then getting it onto its default branch with a clean
/// working tree, switching to the default branch and discarding its changes
/// after asking unless `yes` is set, then pulling the default branch from
/// `origin` so the bump starts from its latest commit.
///
/// Returns the name of the default branch, which the bump's pull request
/// targets.
pub fn prepare_repository(yes: bool) -> Result<String> {
    gh::check_auth()?;
    let base = gh::default_branch()?;

    let on_base = git::current_branch()? == base;
    let changes = git::changes()?;
    match (on_base, changes.is_empty()) {
        (true, true) => {}
        (false, true) => {
            println!("switching to the {base} branch");
            git::switch(&base)?;
        }
        (false, false) => {
            println!("uncommitted changes:\n{changes}");
            confirm_fix(
                &format!("not on the {base} branch and the working tree is not clean"),
                &format!("discard the changes and switch to the {base} branch"),
                yes,
            )?;
            println!("discarding the changes");
            git::discard_changes()?;
            println!("switching to the {base} branch");
            git::switch(&base)?;
        }
        (true, false) => {
            println!("uncommitted changes:\n{changes}");
            confirm_fix("the working tree is not clean", "discard the changes", yes)?;
            println!("discarding the changes");
            git::discard_changes()?;
        }
    }

    println!("pulling the {base} branch from origin");
    git::pull(&base)?;
    if git::is_ahead_of_origin(&base)? {
        bail!("the {base} branch has commits not pushed to origin");
    }
    Ok(base)
}

/// Confirms making the given fix to the given problem with the repository,
/// asking whether to with no as the default answer unless `yes` is set, since
/// the fix can't be undone.
///
/// Returns an error naming the problem if the fix is declined or there's no
/// terminal to ask on.
fn confirm_fix(problem: &str, fix: &str, yes: bool) -> Result<()> {
    if yes {
        return Ok(());
    }
    if !std::io::stdin().is_terminal() {
        bail!("{problem}, and no terminal to confirm on, pass --yes to {fix}");
    }
    if !prompt::confirm(&format!("{problem}, {fix}"), false)? {
        bail!("{problem}");
    }
    Ok(())
}

/// Checks that every given path to edit exists.
pub fn check_paths(paths: &[&str]) -> Result<()> {
    for path in paths {
        if !std::path::Path::new(path).exists() {
            bail!("{path} does not exist");
        }
    }
    Ok(())
}

/// Returns the agent that every HTTP request is sent through, which times out
/// a request that takes longer than a minute instead of waiting forever on a
/// stalled connection.
pub fn http_agent() -> &'static ureq::Agent {
    use std::sync::LazyLock;
    use std::time::Duration;

    static AGENT: LazyLock<ureq::Agent> = LazyLock::new(|| {
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(60)))
            .build()
            .into()
    });
    &AGENT
}

/// Checks that the given version of a tool is released, by requesting its
/// release page in the given GitHub repository, where tags are the version
/// prefixed by `tag_prefix`.
pub fn check_release(name: &str, repository: &str, tag_prefix: &str, version: &str) -> Result<()> {
    let url = release_url(repository, tag_prefix, version);
    match http_agent().head(&url).call() {
        Ok(_) => Ok(()),
        Err(ureq::Error::StatusCode(404)) => {
            bail!("{name} {version} is not released: {url} is not found")
        }
        Err(err) => Err(err).with_context(|| format!("failed to request {url}")),
    }
}

/// Resolves the target of a bump to the version to bump a tool to, where the
/// target is either a version, which is checked to be released by
/// `check_version`, or one of the tool's `tags`, which is resolved to a version
/// by `resolve_tag`.
pub fn resolve_target(
    name: &str,
    target: &str,
    tags: &[&str],
    check_version: impl FnOnce(&str) -> Result<()>,
    resolve_tag: impl FnOnce(&str) -> Result<String>,
) -> Result<String> {
    if is_version(target) {
        println!("checking that {name} {target} is released");
        check_version(target)?;
        return Ok(target.to_string());
    }

    check_tag(name, target, tags)?;
    println!("finding the {target} version of {name}");
    let version = resolve_tag(target)?;
    println!("found {name} {version}");
    Ok(version)
}

/// Finds the version of the latest release of a tool in the given GitHub
/// repository, where tags are the version prefixed by `tag_prefix`, from where
/// its latest release page redirects to.
pub fn latest_release(repository: &str, tag_prefix: &str) -> Result<String> {
    let url = format!("https://github.com/{repository}/releases/latest");
    let response = http_agent()
        .head(&url)
        .config()
        .max_redirects(0)
        .build()
        .call()
        .with_context(|| format!("failed to request {url}"))?;
    let location = response
        .headers()
        .get("location")
        .and_then(|location| location.to_str().ok())
        .with_context(|| format!("{url} does not redirect to a release"))?;
    release_version(repository, tag_prefix, location)
}

/// Reads the content of a file to edit.
pub fn read(path: &str) -> Result<String> {
    std::fs::read_to_string(path).with_context(|| format!("failed to read {path}"))
}

/// Reads the content of a file to edit if it exists, showing that it's read,
/// or returns `None` without showing anything if it doesn't.
pub fn read_if_exists(path: &str) -> Result<Option<String>> {
    if !std::path::Path::new(path).exists() {
        return Ok(None);
    }
    println!("reading {path}");
    read(path).map(Some)
}

/// Writes the edited content of a file.
pub fn write(path: &str, content: &str) -> Result<()> {
    std::fs::write(path, content).with_context(|| format!("failed to write {path}"))
}

/// Opens the pull request for bumping a tool to the given version in the
/// project at the given directory relative to the git root, which is empty
/// for the root, on the given branch against the given base branch, or
/// updates the one already open there, linking to the given URL of the
/// version's release.
///
/// An open pull request is given the same title, body, and base as opening one
/// would, as the push already gave it the new commit. Either way, the
/// logged-in user is assigned to it.
pub fn open_or_update_pull_request(
    branch: &str,
    base: &str,
    dir: &str,
    name: &str,
    version: &str,
    release_url: &str,
) -> Result<PullRequest> {
    let title = pull_request_title(dir, name, version);
    let body = pull_request_body(dir, name, version, release_url);
    if let Some(url) = gh::find_pull_request(branch)? {
        println!("updating the pull request");
        gh::edit_pull_request(&url, base, &title, &body)?;
        return Ok(PullRequest { url, opened: false });
    }
    println!("opening a pull request");
    let url = gh::create_pull_request(base, &title, &body)?;
    Ok(PullRequest { url, opened: true })
}
