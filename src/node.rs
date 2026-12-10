//! Bumping the version of Node.js in the `devEngines.runtime` field of a
//! `package.json` file.

mod io;

use crate::tool::{self, Edit, replace_once};
use anyhow::{Context, Result, bail};

pub(crate) use io::find_outdated;
pub use io::prepare;

/// The tags that Node.js can be bumped to instead of a version.
pub const TAGS: [&str; 2] = ["lts", "latest"];

/// A bump of Node.js, prepared up to the edit of `package.json` that it makes.
pub struct Bump {
    /// The version that Node.js is bumped to.
    version: String,
    /// The edit of `package.json`.
    edit: Edit,
    /// The default branch that the bump's pull request targets.
    base: String,
}

impl Bump {
    /// Prepares a bump of Node.js to the given version, editing the given
    /// `package.json` file, with a pull request against the given base branch.
    pub(crate) fn new(package_json: &str, version: String, base: String) -> Result<Self> {
        let edit = bump_package_json(package_json, &version)?;
        Ok(Self {
            version,
            edit,
            base,
        })
    }

    /// Returns the change that the bump makes, naming the field and file it
    /// edits along with the values it changes from and to.
    #[must_use]
    pub fn change(&self) -> String {
        format!(
            "devEngines.runtime.version in package.json: {} -> {}",
            self.edit.from, self.edit.to
        )
    }
}

/// Returns the edit of a `package.json` file with Node.js bumped to the given
/// version, keeping the range prefix and editing only the version text to keep
/// the rest of the file as is.
fn bump_package_json(package_json: &str, version: &str) -> Result<Edit> {
    let range = read_range(package_json)?;
    let (prefix, current) = split_simple_range(&range)?;
    tool::check_newer("Node.js", current, version)?;

    let to = format!("{prefix}{version}");
    let content = replace_once(package_json, &format!("\"{range}\""), &format!("\"{to}\""))?;
    Ok(Edit {
        content,
        from: range,
        to,
    })
}

/// Returns whether the `devEngines.runtime` field of a `package.json` file
/// declares Node.js, rather than another runtime or none.
fn declares_node(package_json: &str) -> Result<bool> {
    let value: serde_json::Value =
        serde_json::from_str(package_json).context("failed to parse package.json")?;
    Ok(value
        .pointer("/devEngines/runtime/name")
        .and_then(serde_json::Value::as_str)
        == Some("node"))
}

/// Returns the version of Node.js in the `devEngines.runtime` field of a
/// `package.json` file, such as `24.22.0` for `^24.22.0`.
fn current_version(package_json: &str) -> Result<String> {
    let range = read_range(package_json)?;
    let (_, current) = split_simple_range(&range)?;
    Ok(current.to_string())
}

/// Returns the major version of Node.js in the `devEngines.runtime` field of a
/// `package.json` file, such as `24` for `^24.22.0`.
fn current_major(package_json: &str) -> Result<String> {
    let current = current_version(package_json)?;
    Ok(current.split('.').next().unwrap_or_default().to_string())
}

/// Splits the Node.js version range from `package.json` into its prefix and
/// plain version, as [`tool::split_range`] does.
fn split_simple_range(range: &str) -> Result<(&str, &str)> {
    tool::split_range(range).with_context(|| {
        format!("devEngines.runtime.version in package.json is not a simple range: {range}")
    })
}

/// Parses the index of Node.js releases into its list of releases, ordered from
/// the newest version.
fn parse_index(index: &str) -> Result<Vec<serde_json::Value>> {
    let index: serde_json::Value =
        serde_json::from_str(index).context("failed to parse the index of Node.js releases")?;
    let serde_json::Value::Array(releases) = index else {
        bail!("the index of Node.js releases is not an array");
    };
    Ok(releases)
}

/// Returns the version of a release in the index of Node.js releases without
/// its `v` prefix, or `None` if it has no plain version, such as a prerelease.
fn plain_version(release: &serde_json::Value) -> Option<&str> {
    let version = release.get("version")?.as_str()?.strip_prefix('v')?;
    tool::is_version(version).then_some(version)
}

/// Returns the newest plain version of Node.js in the index of Node.js
/// releases that matches a partial version on whole parts, so `24` matches
/// `24.22.1` but not `240.0.0`.
fn newest_version(index: &str, partial: &str) -> Result<String> {
    let prefix = format!("{partial}.");
    parse_index(index)?
        .iter()
        .filter_map(plain_version)
        .find(|version| version.starts_with(&prefix))
        .map(str::to_string)
        .with_context(|| {
            format!("no {partial}.x release is found in the index of Node.js releases")
        })
}

/// Returns the version of Node.js that a tag refers to in the index of Node.js
/// releases: the newest release for `latest`, or the newest LTS release for
/// `lts`.
///
/// Releases without a plain version, such as prereleases, are skipped, since
/// they are never something to bump to.
fn tag_version(index: &str, tag: &str) -> Result<String> {
    parse_index(index)?
        .iter()
        .filter(|release| tag == "latest" || release.get("lts").is_some_and(|lts| lts != false))
        .find_map(plain_version)
        .map(str::to_string)
        .with_context(|| format!("no {tag} release is found in the index of Node.js releases"))
}

/// Reads the Node.js version range from the `devEngines.runtime` field of a
/// `package.json` file.
fn read_range(package_json: &str) -> Result<String> {
    let value: serde_json::Value =
        serde_json::from_str(package_json).context("failed to parse package.json")?;

    let runtime = value
        .pointer("/devEngines/runtime")
        .context("devEngines.runtime is not set in package.json")?;
    let Some(fields) = runtime.as_object() else {
        bail!("devEngines.runtime in package.json is not an object: {runtime}");
    };

    if fields.get("name").and_then(serde_json::Value::as_str) != Some("node") {
        bail!("devEngines.runtime in package.json is not node: {runtime}");
    }

    let range = fields
        .get("version")
        .and_then(serde_json::Value::as_str)
        .context("devEngines.runtime.version is not set in package.json")?;

    Ok(range.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn package_json(range: &str) -> String {
        format!(
            "{{\n  \"engines\": {{\n    \"node\": \">=24\"\n  }},\n  \"devEngines\": {{\n    \"runtime\": {{\n      \"name\": \"node\",\n      \"version\": \"{range}\",\n      \"onFail\": \"download\"\n    }}\n  }}\n}}\n"
        )
    }

    #[test]
    fn bump_package_json_version() {
        for prefix in ["^", "~", ""] {
            let edit =
                bump_package_json(&package_json(&format!("{prefix}24.22.0")), "24.22.1").unwrap();
            assert_eq!(edit.content, package_json(&format!("{prefix}24.22.1")));
            assert_eq!(edit.from, format!("{prefix}24.22.0"));
            assert_eq!(edit.to, format!("{prefix}24.22.1"));
        }
    }

    #[test]
    fn bump_change() {
        let bump = Bump::new(
            &package_json("^24.22.0"),
            "24.22.1".to_string(),
            "main".to_string(),
        )
        .unwrap();
        assert_eq!(
            bump.change(),
            "devEngines.runtime.version in package.json: ^24.22.0 -> ^24.22.1"
        );
    }

    #[test]
    fn bump_package_json_same_version() {
        assert_eq!(
            bump_package_json(&package_json("^24.22.0"), "24.22.0")
                .unwrap_err()
                .to_string(),
            "Node.js is already at version 24.22.0"
        );
    }

    #[test]
    fn bump_package_json_older_version() {
        assert_eq!(
            bump_package_json(&package_json("^25.1.0"), "24.22.1")
                .unwrap_err()
                .to_string(),
            "Node.js is already at version 25.1.0, newer than 24.22.1"
        );
    }

    #[test]
    fn bump_package_json_ambiguous_version() {
        let package_json = r#"{ "devEngines": { "runtime": { "name": "node", "version": "^24.22.0" } }, "devDependencies": { "@types/node": "^24.22.0" } }"#;
        assert_eq!(
            bump_package_json(package_json, "24.22.1")
                .unwrap_err()
                .to_string(),
            "expected exactly one \"^24.22.0\", found 2"
        );
    }

    #[test]
    fn bump_package_json_complex_range() {
        for range in [">=24 <25", "^~24.22.0", "^", "24.x"] {
            assert_eq!(
                bump_package_json(&package_json(range), "24.22.1")
                    .unwrap_err()
                    .to_string(),
                format!(
                    "devEngines.runtime.version in package.json is not a simple range: {range}"
                )
            );
        }
    }

    #[test]
    fn declares_node_or_not() {
        assert!(declares_node(&package_json("^24.22.0")).unwrap());
        let cases = [
            "{}",
            r#"{ "devEngines": {} }"#,
            r#"{ "devEngines": { "runtime": { "name": "bun", "version": "1.3.0" } } }"#,
            r#"{ "devEngines": { "runtime": [{ "name": "node", "version": "24.22.0" }] } }"#,
        ];
        for package_json in cases {
            assert!(!declares_node(package_json).unwrap(), "{package_json}");
        }
    }

    #[test]
    fn declares_node_invalid() {
        assert_eq!(
            declares_node("{").unwrap_err().to_string(),
            "failed to parse package.json"
        );
    }

    #[test]
    fn current_version_valid() {
        let cases = [("^24.22.0", "24.22.0"), ("~22.1", "22.1"), ("26", "26")];
        for (range, version) in cases {
            assert_eq!(current_version(&package_json(range)).unwrap(), version);
        }
    }

    #[test]
    fn current_major_valid() {
        let cases = [("^24.22.0", "24"), ("~22.1", "22"), ("26", "26")];
        for (range, major) in cases {
            assert_eq!(current_major(&package_json(range)).unwrap(), major);
        }
    }

    #[test]
    fn current_major_invalid() {
        assert_eq!(
            current_major("{").unwrap_err().to_string(),
            "failed to parse package.json"
        );
        assert_eq!(
            current_major(&package_json(">=24"))
                .unwrap_err()
                .to_string(),
            "devEngines.runtime.version in package.json is not a simple range: >=24"
        );
    }

    const INDEX: &str = r#"[
  { "version": "v27.0.0-alpha.0.0.0", "lts": false },
  { "version": "v26.1.0", "lts": false },
  { "version": "v24.22.1", "lts": "Krypton" },
  { "version": "v22.30.0", "lts": "Jod" }
]"#;

    const RELEASES: &str = r#"[
  { "version": "v27.0.0-alpha.0" },
  { "version": "v26.1.0" },
  { "lts": "Krypton" },
  { "version": "v24.22.1" },
  { "version": "v24.21.0" },
  { "version": "v2.0.0" }
]"#;

    #[test]
    fn newest_version_valid() {
        let cases = [
            ("26", "26.1.0"),
            ("24", "24.22.1"),
            ("24.21", "24.21.0"),
            ("2", "2.0.0"),
        ];
        for (partial, version) in cases {
            assert_eq!(newest_version(RELEASES, partial).unwrap(), version);
        }
    }

    #[test]
    fn newest_version_invalid() {
        let cases = [
            ("{", "24", "failed to parse the index of Node.js releases"),
            ("{}", "24", "the index of Node.js releases is not an array"),
            (
                RELEASES,
                "27",
                "no 27.x release is found in the index of Node.js releases",
            ),
            (
                RELEASES,
                "24.20",
                "no 24.20.x release is found in the index of Node.js releases",
            ),
        ];
        for (index, partial, error) in cases {
            assert_eq!(
                newest_version(index, partial).unwrap_err().to_string(),
                error
            );
        }
    }

    #[test]
    fn tag_version_valid() {
        assert_eq!(tag_version(INDEX, "latest").unwrap(), "26.1.0");
        assert_eq!(tag_version(INDEX, "lts").unwrap(), "24.22.1");
    }

    #[test]
    fn tag_version_invalid() {
        let cases = [
            ("{", "lts", "failed to parse the index of Node.js releases"),
            ("{}", "lts", "the index of Node.js releases is not an array"),
            (
                "[]",
                "latest",
                "no latest release is found in the index of Node.js releases",
            ),
            (
                r#"[{ "version": "v26.1.0", "lts": false }]"#,
                "lts",
                "no lts release is found in the index of Node.js releases",
            ),
            (
                r#"[{ "lts": "Krypton" }]"#,
                "lts",
                "no lts release is found in the index of Node.js releases",
            ),
            (
                r#"[{ "version": "26.1.0" }]"#,
                "latest",
                "no latest release is found in the index of Node.js releases",
            ),
            (
                r#"[{ "version": "v26.0.0-rc.1" }]"#,
                "latest",
                "no latest release is found in the index of Node.js releases",
            ),
        ];
        for (index, tag, error) in cases {
            assert_eq!(tag_version(index, tag).unwrap_err().to_string(), error);
        }
    }

    #[test]
    fn read_range_invalid() {
        let cases = [
            ("{", "failed to parse package.json"),
            (
                r#"{ "name": "foo" }"#,
                "devEngines.runtime is not set in package.json",
            ),
            (
                r#"{ "devEngines": { "runtime": [] } }"#,
                "devEngines.runtime in package.json is not an object: []",
            ),
            (
                r#"{ "devEngines": { "runtime": { "name": "bun" } } }"#,
                r#"devEngines.runtime in package.json is not node: {"name":"bun"}"#,
            ),
            (
                r#"{ "devEngines": { "runtime": { "name": "node" } } }"#,
                "devEngines.runtime.version is not set in package.json",
            ),
        ];
        for (package_json, error) in cases {
            assert_eq!(read_range(package_json).unwrap_err().to_string(), error);
        }
    }
}
