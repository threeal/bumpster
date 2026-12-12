//! Bumping the version of dprint plugins pinned by their URLs in a
//! `dprint.json` file, either one plugin at a time or every outdated one.

mod io;

use crate::tool::{self, Edit, replace_once};
use anyhow::{Result, bail};

pub(crate) use io::find_outdated;
pub use io::{prepare, prepare_outdated};

/// A dprint plugin pinned by its URL in `dprint.json`.
pub struct Plugin {
    /// The name of the plugin, used in branch names, commit messages, and
    /// pull requests.
    name: &'static str,
    /// The GitHub repository of the plugin, used to link its release notes.
    repository: &'static str,
    /// The text before the version in the plugin's release tags, such as `v`.
    tag_prefix: &'static str,
    /// The text before the version in the plugin's URL.
    url_prefix: &'static str,
}

/// The supported dprint plugins, each paired with its short name.
pub static PLUGINS: [(&str, Plugin); 4] = [
    (
        "json",
        Plugin {
            name: "dprint-plugin-json",
            repository: "dprint/dprint-plugin-json",
            tag_prefix: "",
            url_prefix: "https://plugins.dprint.dev/json-",
        },
    ),
    (
        "markdown",
        Plugin {
            name: "dprint-plugin-markdown",
            repository: "dprint/dprint-plugin-markdown",
            tag_prefix: "",
            url_prefix: "https://plugins.dprint.dev/markdown-",
        },
    ),
    (
        "toml",
        Plugin {
            name: "dprint-plugin-toml",
            repository: "dprint/dprint-plugin-toml",
            tag_prefix: "",
            url_prefix: "https://plugins.dprint.dev/toml-",
        },
    ),
    (
        "yaml",
        Plugin {
            name: "pretty_yaml",
            repository: "g-plane/pretty_yaml",
            tag_prefix: "v",
            url_prefix: "https://plugins.dprint.dev/g-plane/pretty_yaml-v",
        },
    ),
];

/// The tags that a dprint plugin can be bumped to instead of a version.
pub const TAGS: [&str; 1] = ["latest"];

/// A bump of a dprint plugin, prepared up to the edit of `dprint.json` that it
/// makes.
pub struct Bump<'a> {
    /// The plugin that is bumped.
    plugin: &'a Plugin,
    /// The version that the plugin is bumped to.
    version: String,
    /// The edit of `dprint.json`.
    edit: Edit,
    /// The default branch that the bump's pull request targets.
    base: String,
}

impl Bump<'_> {
    /// Prepares a bump of a plugin to the given version, editing the given
    /// `dprint.json` file, with a pull request against the given base branch.
    pub(crate) fn new<'p>(
        plugin: &'p Plugin,
        dprint_json: &str,
        version: String,
        base: String,
    ) -> Result<Bump<'p>> {
        let edit = bump_url(dprint_json, &version, plugin)?;
        Ok(Bump {
            plugin,
            version,
            edit,
            base,
        })
    }

    /// Returns the change that the bump makes, naming the plugin and file it
    /// edits along with the versions it changes from and to.
    #[must_use]
    pub fn change(&self) -> String {
        format!(
            "{} in dprint.json: {} -> {}",
            self.plugin.name, self.edit.from, self.edit.to
        )
    }
}

/// The plugins pinned in a `dprint.json` file, split by whether they are
/// supported.
struct FoundPlugins<'a> {
    /// The supported plugins, in the order they appear.
    supported: Vec<&'static Plugin>,
    /// The URLs of the plugins that aren't supported, in the order they
    /// appear.
    unsupported: Vec<&'a str>,
}

/// Finds the plugins pinned in a `dprint.json` file, from every quoted
/// `https://` URL of a `.wasm` file in it, reading it as text like the edits
/// do, so comments don't need to be parsed.
fn find_plugins(dprint_json: &str) -> FoundPlugins<'_> {
    let mut found = FoundPlugins {
        supported: Vec::new(),
        unsupported: Vec::new(),
    };
    for (start, _) in dprint_json.match_indices("\"https://") {
        let url = dprint_json[start + 1..]
            .split('"')
            .next()
            .unwrap_or_default();
        if !url.contains(".wasm") {
            continue;
        }
        match PLUGINS
            .iter()
            .find(|(_, plugin)| url.starts_with(plugin.url_prefix))
        {
            Some((_, plugin)) => found.supported.push(plugin),
            None => found.unsupported.push(url),
        }
    }
    found
}

/// Returns the edit of a `dprint.json` file with the URL of the given plugin
/// bumped to the given version, editing it as text so comments and formatting
/// are kept.
fn bump_url(dprint_json: &str, version: &str, plugin: &Plugin) -> Result<Edit> {
    let prefix = plugin.url_prefix;
    let current = read_version(dprint_json, prefix)?;
    tool::check_newer(plugin.name, current, version)?;

    let content = replace_once(
        dprint_json,
        &format!("{prefix}{current}.wasm"),
        &format!("{prefix}{version}.wasm"),
    )?;
    Ok(Edit {
        content,
        from: current.to_string(),
        to: version.to_string(),
    })
}

/// Reads the version from the plugin URL starting with `prefix` in a
/// `dprint.json` file.
fn read_version<'a>(dprint_json: &'a str, prefix: &str) -> Result<&'a str> {
    let mut parts = dprint_json.split(prefix).skip(1);
    let Some(rest) = parts.next() else {
        bail!("{prefix}<version>.wasm is not found in dprint.json");
    };
    if parts.next().is_some() {
        bail!("expected exactly one {prefix}<version>.wasm in dprint.json");
    }

    let url = rest.split('"').next().unwrap_or_default();
    match url.strip_suffix(".wasm") {
        Some(version) if tool::is_version(version) => Ok(version),
        _ => bail!("{prefix}<version>.wasm in dprint.json has no plain version: {prefix}{url}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DPRINT_JSON: &str = r#"{
  // Formats JSON, Markdown, TOML, and YAML files.
  "plugins": [
    "https://plugins.dprint.dev/json-0.25.2.wasm",
    "https://plugins.dprint.dev/markdown-0.28.1.wasm",
    "https://plugins.dprint.dev/toml-0.9.0.wasm",
    "https://plugins.dprint.dev/g-plane/pretty_yaml-v0.6.0.wasm"
  ]
}
"#;

    #[test]
    fn bump_plugins() {
        let cases = [
            ("json", "json-0.25.2", "json-0.25.3"),
            ("markdown", "markdown-0.28.1", "markdown-0.28.3"),
            ("toml", "toml-0.9.0", "toml-0.9.3"),
            ("yaml", "pretty_yaml-v0.6.0", "pretty_yaml-v0.6.3"),
        ];
        for ((name, plugin), (short_name, from, to)) in PLUGINS.iter().zip(cases) {
            assert_eq!(*name, short_name);
            let current = from.rsplit_once('-').unwrap().1.trim_start_matches('v');
            let version = to.rsplit_once('-').unwrap().1.trim_start_matches('v');
            let edit = bump_url(DPRINT_JSON, version, plugin).unwrap();
            assert_eq!(edit.content, DPRINT_JSON.replace(from, to));
            assert_eq!(edit.from, current);
            assert_eq!(edit.to, version);
        }
    }

    #[test]
    fn bump_change() {
        let (_, plugin) = &PLUGINS[0];
        let bump = Bump::new(
            plugin,
            DPRINT_JSON,
            "0.25.3".to_string(),
            "main".to_string(),
        )
        .unwrap();
        assert_eq!(
            bump.change(),
            "dprint-plugin-json in dprint.json: 0.25.2 -> 0.25.3"
        );
    }

    #[test]
    fn bump_url_same_version() {
        assert_eq!(
            bump_url(DPRINT_JSON, "0.25.2", &PLUGINS[0].1)
                .unwrap_err()
                .to_string(),
            "dprint-plugin-json is already at version 0.25.2"
        );
    }

    #[test]
    fn bump_url_older_version() {
        assert_eq!(
            bump_url(DPRINT_JSON, "0.25.1", &PLUGINS[0].1)
                .unwrap_err()
                .to_string(),
            "dprint-plugin-json is already at version 0.25.2, newer than 0.25.1"
        );
    }

    #[test]
    fn find_supported_and_unsupported_plugins() {
        let dprint_json = r#"{
  // Plugins are pinned by "https://" URLs.
  "$schema": "https://dprint.dev/schemas/v0.json",
  "plugins": [
    "https://plugins.dprint.dev/toml-0.9.0.wasm",
    "https://plugins.dprint.dev/foo-1.0.0.wasm",
    "https://plugins.dprint.dev/json-0.25.2.wasm",
    "https://plugins.dprint.dev/g-plane/pretty_yaml-v0.6.0.wasm",
    "https://example.com/bar.wasm@abc123"
  ]
}
"#;
        let found = find_plugins(dprint_json);
        let names: Vec<_> = found.supported.iter().map(|plugin| plugin.name).collect();
        assert_eq!(
            names,
            ["dprint-plugin-toml", "dprint-plugin-json", "pretty_yaml"]
        );
        assert_eq!(
            found.unsupported,
            [
                "https://plugins.dprint.dev/foo-1.0.0.wasm",
                "https://example.com/bar.wasm@abc123"
            ]
        );
    }

    #[test]
    fn find_no_plugins() {
        let found = find_plugins(r#"{ "plugins": [] }"#);
        assert!(found.supported.is_empty());
        assert_eq!(found.unsupported, [] as [&str; 0]);
    }

    #[test]
    fn read_version_invalid() {
        let prefix = "https://plugins.dprint.dev/json-";
        let cases = [
            (
                r#"{ "plugins": [] }"#,
                "https://plugins.dprint.dev/json-<version>.wasm is not found in dprint.json",
            ),
            (
                r#"{ "plugins": ["https://plugins.dprint.dev/json-0.25.2.wasm", "https://plugins.dprint.dev/json-0.25.1.wasm"] }"#,
                "expected exactly one https://plugins.dprint.dev/json-<version>.wasm in dprint.json",
            ),
            (
                r#"{ "plugins": ["https://plugins.dprint.dev/json-latest.wasm"] }"#,
                "https://plugins.dprint.dev/json-<version>.wasm in dprint.json has no plain version: https://plugins.dprint.dev/json-latest.wasm",
            ),
            (
                r#"{ "plugins": ["https://plugins.dprint.dev/json-0.25.2"] }"#,
                "https://plugins.dprint.dev/json-<version>.wasm in dprint.json has no plain version: https://plugins.dprint.dev/json-0.25.2",
            ),
        ];
        for (dprint_json, error) in cases {
            assert_eq!(
                read_version(dprint_json, prefix).unwrap_err().to_string(),
                error
            );
        }
    }

    #[test]
    fn format_output() {
        let cases = [
            (
                "dprint-plugin-json",
                "https://github.com/dprint/dprint-plugin-json/releases/tag/0.25.3",
            ),
            (
                "dprint-plugin-markdown",
                "https://github.com/dprint/dprint-plugin-markdown/releases/tag/0.25.3",
            ),
            (
                "dprint-plugin-toml",
                "https://github.com/dprint/dprint-plugin-toml/releases/tag/0.25.3",
            ),
            (
                "pretty_yaml",
                "https://github.com/g-plane/pretty_yaml/releases/tag/v0.25.3",
            ),
        ];
        for ((_, plugin), (name, url)) in PLUGINS.iter().zip(cases) {
            assert_eq!(plugin.name, name);
            assert_eq!(
                tool::release_url(plugin.repository, plugin.tag_prefix, "0.25.3"),
                url
            );
        }
    }
}
