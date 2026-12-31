//! Steps shared by the bump flows of the supported tools.

mod io;

use anyhow::{Result, bail};
use std::cmp::Ordering;

pub use io::{
    check_paths, check_release, enter_project, http_agent, latest_release,
    open_or_update_pull_request, prepare_repository, read, read_if_exists, resolve_target, write,
};

/// Returns whether the target of a bump is a plain version, which is numbers
/// separated by dots, rather than a tag.
#[must_use]
pub fn is_version(target: &str) -> bool {
    target
        .split('.')
        .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()))
}

/// Returns whether a target is a plain version with only a major, or a major
/// and minor, such as `24` or `24.22`, rather than a full version.
#[must_use]
pub fn is_partial_version(target: &str) -> bool {
    is_version(target) && target.split('.').count() < 3
}

/// Checks that a tag is one of the tags supported by a tool.
pub fn check_tag(name: &str, tag: &str, tags: &[&str]) -> Result<()> {
    if !tags.contains(&tag) {
        bail!(
            "{tag} is neither a version nor a tag of {name}, expected a version or one of: {}",
            tags.join(", ")
        );
    }
    Ok(())
}

/// Returns the version of a release from the URL of its release page in the
/// given GitHub repository, where tags are the version prefixed by
/// `tag_prefix`.
pub fn release_version(repository: &str, tag_prefix: &str, url: &str) -> Result<String> {
    match url.strip_prefix(&release_url(repository, tag_prefix, "")) {
        Some(version) if is_version(version) => Ok(version.to_string()),
        _ => bail!("{url} is not a release of a plain version"),
    }
}

/// Checks that a tool can be bumped from its current version to the given
/// version, which must be newer.
pub fn check_newer(name: &str, current: &str, version: &str) -> Result<()> {
    match compare_versions(version, current) {
        Ordering::Greater => Ok(()),
        Ordering::Equal => bail!("{name} is already at version {version}"),
        Ordering::Less => bail!("{name} is already at version {current}, newer than {version}"),
    }
}

/// Compares two plain versions by their numeric parts in order, where a
/// missing part counts as zero.
#[must_use]
pub fn compare_versions(a: &str, b: &str) -> Ordering {
    fn parts(version: &str) -> Vec<&str> {
        version
            .split('.')
            .map(|part| part.trim_start_matches('0'))
            .collect()
    }
    let (a, b) = (parts(a), parts(b));

    (0..a.len().max(b.len()))
        .map(|i| {
            let a = a.get(i).copied().unwrap_or_default();
            let b = b.get(i).copied().unwrap_or_default();
            a.len().cmp(&b.len()).then_with(|| a.cmp(b))
        })
        .find(|ordering| ordering.is_ne())
        .unwrap_or(Ordering::Equal)
}

/// Returns the path of a project directory relative to the git root, given
/// relative to the git root, with `.` and empty parts dropped and `..` parts
/// resolved, so it's empty for the root itself.
///
/// Returns an error if the directory is absolute or leads outside the
/// repository.
pub fn normalize_dir(dir: &str) -> Result<String> {
    use std::path::Component;

    let mut parts = Vec::new();
    for component in std::path::Path::new(dir).components() {
        match component {
            Component::Normal(part) => parts.push(part.to_string_lossy()),
            Component::CurDir => {}
            Component::ParentDir => {
                if parts.pop().is_none() {
                    bail!("{dir} is outside the repository");
                }
            }
            Component::RootDir | Component::Prefix(_) => {
                bail!("{dir} is not relative to the git root");
            }
        }
    }
    Ok(parts.join("/"))
}

/// Returns where a project is, to follow the name of a tool bumped in it,
/// such as ` in web` for the given directory relative to the git root, with
/// the directory wrapped in `quote`, or nothing for the root.
fn location(dir: &str, quote: &str) -> String {
    if dir.is_empty() {
        String::new()
    } else {
        format!(" in {quote}{dir}{quote}")
    }
}

/// Returns the name of the branch for bumping a tool to the given version in
/// the project at the given directory relative to the git root, which is
/// empty for the root.
///
/// The directory's `/` are replaced by `-`, since a branch named with a `/`
/// can't exist next to a branch named as the part before it.
#[must_use]
pub fn branch_name(dir: &str, id: &str, version: &str) -> String {
    if dir.is_empty() {
        format!("bump-{id}-{version}")
    } else {
        format!("bump-{}-{id}-{version}", dir.replace('/', "-"))
    }
}

/// Returns the commit message for bumping a tool to the given version in the
/// project at the given directory relative to the git root, which is empty
/// for the root.
#[must_use]
pub fn commit_message(dir: &str, name: &str, version: &str) -> String {
    format!("bump {name}{} to version {version}", location(dir, ""))
}

/// The options for the commit of a bump, saying which of `git commit`'s
/// options to add to it.
#[derive(Clone, Copy, Debug, Default)]
pub struct CommitOptions {
    /// Whether to add a `Signed-off-by` trailer, as `--signoff` does.
    pub signoff: bool,
    /// Whether to sign the commit, as `--gpg-sign` does. Without it, git still
    /// signs the commit if the user's `commit.gpgSign` setting asks for it.
    pub gpg_sign: bool,
}

/// The pull request for a bump.
#[derive(Debug)]
pub struct PullRequest {
    /// The URL of the pull request.
    pub url: String,
    /// Whether the pull request was opened by the bump, rather than already
    /// open from an earlier run of it and updated.
    pub opened: bool,
}

/// The bumps of everything that is behind the version its own bump defaults
/// to, along with whether anything was skipped instead of checked.
pub struct Outdated<T> {
    /// The bumps, which is empty if everything that wasn't skipped is up to
    /// date.
    pub bumps: Vec<T>,
    /// Whether anything was skipped, either because it isn't supported or
    /// because finding whether it is behind failed.
    pub skipped: bool,
}

impl<T> Default for Outdated<T> {
    fn default() -> Self {
        Self {
            bumps: Vec::new(),
            skipped: false,
        }
    }
}

impl<T> Outdated<T> {
    /// Returns the bumps converted by the given function, keeping whether
    /// anything was skipped.
    #[must_use]
    pub fn map<U>(self, f: impl FnMut(T) -> U) -> Outdated<U> {
        Outdated {
            bumps: self.bumps.into_iter().map(f).collect(),
            skipped: self.skipped,
        }
    }

    /// Adds the given bumps, recording a skip if anything was skipped there.
    pub fn extend(&mut self, other: Self) {
        self.bumps.extend(other.bumps);
        self.skipped |= other.skipped;
    }

    /// Returns what was found for the tools with the given name, or, if
    /// finding it failed, warns that those tools are skipped, records the
    /// skip, and returns nothing found, so the other tools can still be bumped.
    pub fn or_skip<U: Default>(&mut self, name: &str, found: Result<U>) -> U {
        found.unwrap_or_else(|err| {
            println!("warning: skipping {name}: {err:#}");
            self.skipped = true;
            U::default()
        })
    }
}

/// Returns the title of the pull request for bumping a tool to the given
/// version in the project at the given directory relative to the git root,
/// which is empty for the root.
#[must_use]
pub fn pull_request_title(dir: &str, name: &str, version: &str) -> String {
    format!("Bump {name}{} to version {version}", location(dir, "`"))
}

/// Returns the description of the pull request for bumping a tool to the
/// given version in the project at the given directory relative to the git
/// root, which is empty for the root, linking to the given URL of the
/// version's release.
#[must_use]
pub fn pull_request_body(dir: &str, name: &str, version: &str, release_url: &str) -> String {
    format!(
        "This pull request bumps {name}{} to version [{version}]({release_url}).",
        location(dir, "`")
    )
}

/// Returns the URL of the release of the given version in the given GitHub
/// repository, where tags are the version prefixed by `tag_prefix`.
#[must_use]
pub fn release_url(repository: &str, tag_prefix: &str, version: &str) -> String {
    format!("https://github.com/{repository}/releases/tag/{tag_prefix}{version}")
}

/// The edited content of a file, along with the values it changed, to show the
/// change in the log.
#[derive(Debug)]
pub struct Edit {
    /// The content of the file after the edit.
    pub content: String,
    /// The value before the edit.
    pub from: String,
    /// The value after the edit.
    pub to: String,
}

/// Replaces the only occurrence of `from` in `content` with `to`, so a version
/// can be edited without rewriting the rest of a file.
pub fn replace_once(content: &str, from: &str, to: &str) -> Result<String> {
    let count = content.matches(from).count();
    if count != 1 {
        bail!("expected exactly one {from}, found {count}");
    }
    Ok(content.replacen(from, to, 1))
}

/// Splits a version range into its prefix (`^`, `~`, or none) and plain
/// version, or returns `None` if the range is anything more complex.
#[must_use]
pub fn split_range(range: &str) -> Option<(&str, &str)> {
    let version = range.trim_start_matches(['^', '~']);
    let prefix = &range[..range.len() - version.len()];
    (prefix.len() <= 1 && is_version(version)).then_some((prefix, version))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outdated_map() {
        let outdated = Outdated {
            bumps: vec![1, 2],
            skipped: true,
        };
        let outdated = outdated.map(|bump| bump * 10);
        assert_eq!(outdated.bumps, [10, 20]);
        assert!(outdated.skipped);
    }

    #[test]
    fn outdated_extend() {
        let mut outdated = Outdated {
            bumps: vec![1],
            skipped: false,
        };
        outdated.extend(Outdated {
            bumps: vec![2],
            skipped: false,
        });
        assert_eq!(outdated.bumps, [1, 2]);
        assert!(!outdated.skipped);
        outdated.extend(Outdated {
            bumps: vec![3],
            skipped: true,
        });
        assert_eq!(outdated.bumps, [1, 2, 3]);
        assert!(outdated.skipped);
    }

    #[test]
    fn outdated_or_skip_found() {
        let mut outdated = Outdated::<()>::default();
        let found = outdated.or_skip("Node.js", Ok(Some("24.12.0")));
        assert_eq!(found, Some("24.12.0"));
        assert!(!outdated.skipped);
    }

    #[test]
    fn outdated_or_skip_failed() {
        let mut outdated = Outdated::<()>::default();
        let found: Result<Option<&str>> = Err(anyhow::anyhow!("failed to request"));
        assert_eq!(outdated.or_skip("Node.js", found), None);
        assert!(outdated.skipped);
    }

    #[test]
    fn normalize_dir_valid() {
        let cases = [
            ("", ""),
            (".", ""),
            ("web", "web"),
            ("web/", "web"),
            ("./web", "web"),
            ("apps//web", "apps/web"),
            ("apps/../web", "web"),
            ("web/..", ""),
        ];
        for (dir, normalized) in cases {
            assert_eq!(normalize_dir(dir).unwrap(), normalized, "{dir}");
        }
    }

    #[test]
    fn normalize_dir_invalid() {
        assert_eq!(
            normalize_dir("../web").unwrap_err().to_string(),
            "../web is outside the repository"
        );
        assert_eq!(
            normalize_dir("web/../..").unwrap_err().to_string(),
            "web/../.. is outside the repository"
        );
        assert_eq!(
            normalize_dir("/web").unwrap_err().to_string(),
            "/web is not relative to the git root"
        );
    }

    #[test]
    fn format_output() {
        assert_eq!(branch_name("", "node", "24.22.1"), "bump-node-24.22.1");
        assert_eq!(
            commit_message("", "Node.js", "24.22.1"),
            "bump Node.js to version 24.22.1"
        );
        assert_eq!(
            pull_request_title("", "Node.js", "24.22.1"),
            "Bump Node.js to version 24.22.1"
        );
        assert_eq!(
            pull_request_body(
                "",
                "Node.js",
                "24.22.1",
                "https://github.com/nodejs/node/releases/tag/v24.22.1"
            ),
            "This pull request bumps Node.js to version [24.22.1](https://github.com/nodejs/node/releases/tag/v24.22.1)."
        );
        assert_eq!(
            release_url("nodejs/node", "v", "24.22.1"),
            "https://github.com/nodejs/node/releases/tag/v24.22.1"
        );
    }

    #[test]
    fn format_output_in_dir() {
        assert_eq!(
            branch_name("apps/web", "node", "24.22.1"),
            "bump-apps-web-node-24.22.1"
        );
        assert_eq!(
            commit_message("apps/web", "Node.js", "24.22.1"),
            "bump Node.js in apps/web to version 24.22.1"
        );
        assert_eq!(
            pull_request_title("apps/web", "Node.js", "24.22.1"),
            "Bump Node.js in `apps/web` to version 24.22.1"
        );
        assert_eq!(
            pull_request_body(
                "apps/web",
                "Node.js",
                "24.22.1",
                "https://github.com/nodejs/node/releases/tag/v24.22.1"
            ),
            "This pull request bumps Node.js in `apps/web` to version [24.22.1](https://github.com/nodejs/node/releases/tag/v24.22.1)."
        );
    }

    #[test]
    fn is_version_or_tag() {
        for target in ["24.22.1", "24", "0.6.0"] {
            assert!(is_version(target), "{target}");
        }
        for target in [
            "", ".", "24.", ".24", "1..2", "latest", "lts", "v24.22.1", "24.x",
        ] {
            assert!(!is_version(target), "{target}");
        }
    }

    #[test]
    fn is_partial_version_or_not() {
        for target in ["24", "24.22"] {
            assert!(is_partial_version(target), "{target}");
        }
        for target in ["24.22.1", "24.", "lts", ""] {
            assert!(!is_partial_version(target), "{target}");
        }
    }

    #[test]
    fn check_tag_supported() {
        check_tag("Node.js", "lts", &["lts", "latest"]).unwrap();
    }

    #[test]
    fn check_tag_unsupported() {
        assert_eq!(
            check_tag("Node.js", "next", &["lts", "latest"])
                .unwrap_err()
                .to_string(),
            "next is neither a version nor a tag of Node.js, expected a version or one of: lts, latest"
        );
    }

    #[test]
    fn release_version_valid() {
        assert_eq!(
            release_version(
                "g-plane/pretty_yaml",
                "v",
                "https://github.com/g-plane/pretty_yaml/releases/tag/v0.6.0"
            )
            .unwrap(),
            "0.6.0"
        );
    }

    #[test]
    fn release_version_invalid() {
        for url in [
            "https://github.com/g-plane/pretty_yaml/releases",
            "https://github.com/g-plane/pretty_yaml/releases/tag/0.6.0",
            "https://github.com/g-plane/pretty_yaml/releases/tag/v0.6.0-beta.1",
        ] {
            assert_eq!(
                release_version("g-plane/pretty_yaml", "v", url)
                    .unwrap_err()
                    .to_string(),
                format!("{url} is not a release of a plain version")
            );
        }
    }

    #[test]
    fn check_newer_versions() {
        check_newer("Node.js", "24.22.0", "24.22.1").unwrap();
        assert_eq!(
            check_newer("Node.js", "24.22.0", "24.22.0")
                .unwrap_err()
                .to_string(),
            "Node.js is already at version 24.22.0"
        );
        assert_eq!(
            check_newer("Node.js", "25.1.0", "24.22.1")
                .unwrap_err()
                .to_string(),
            "Node.js is already at version 25.1.0, newer than 24.22.1"
        );
    }

    #[test]
    fn compare_versions_order() {
        let cases = [
            ("24.22.1", "24.22.0", Ordering::Greater),
            ("24.22.0", "24.22.1", Ordering::Less),
            ("24.10.0", "24.9.0", Ordering::Greater),
            ("100.0.0", "99.99.99", Ordering::Greater),
            ("24.1", "24.0.9", Ordering::Greater),
            ("24", "24.0.0", Ordering::Equal),
            ("24.01.0", "24.1.0", Ordering::Equal),
            ("24.22.1", "24.22.1", Ordering::Equal),
        ];
        for (a, b, ordering) in cases {
            assert_eq!(compare_versions(a, b), ordering, "{a} vs {b}");
        }
    }

    #[test]
    fn replace_once_single() {
        assert_eq!(replace_once("a b c", "b", "d").unwrap(), "a d c");
    }

    #[test]
    fn replace_once_not_single() {
        assert_eq!(
            replace_once("a c", "b", "d").unwrap_err().to_string(),
            "expected exactly one b, found 0"
        );
        assert_eq!(
            replace_once("a b b", "b", "d").unwrap_err().to_string(),
            "expected exactly one b, found 2"
        );
    }
}
