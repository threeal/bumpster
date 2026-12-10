//! Bumping every supported tool in a repository that is behind, each to the
//! version its own bump defaults to.

mod io;

use crate::{dprint, go, node, pnpm, sdkman};

pub use io::prepare_outdated;

/// A bump of any supported tool.
pub enum Bump {
    /// A bump of a dprint plugin.
    Dprint(dprint::Bump<'static>),
    /// A bump of Go.
    Go(go::Bump),
    /// A bump of Node.js.
    Node(node::Bump),
    /// A bump of pnpm.
    Pnpm(pnpm::Bump),
    /// A bump of a SDKMAN! candidate.
    Sdkman(sdkman::Bump<'static>),
}

impl Bump {
    /// Returns the change that the bump makes, as the bump of its tool does.
    #[must_use]
    pub fn change(&self) -> String {
        match self {
            Self::Dprint(bump) => bump.change(),
            Self::Go(bump) => bump.change(),
            Self::Node(bump) => bump.change(),
            Self::Pnpm(bump) => bump.change(),
            Self::Sdkman(bump) => bump.change(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bump_change() {
        let (_, plugin) = &dprint::PLUGINS[2];
        let dprint_json = r#"{ "plugins": ["https://plugins.dprint.dev/toml-0.9.0.wasm"] }"#;
        let package_json = r#"{
  "devEngines": {
    "runtime": { "name": "node", "version": "^24.11.0" },
    "packageManager": { "name": "pnpm", "version": "^10.18.0" }
  }
}"#;
        let cases = [
            (
                Bump::Dprint(
                    dprint::Bump::new(
                        plugin,
                        dprint_json,
                        "0.10.0".to_string(),
                        "main".to_string(),
                    )
                    .unwrap(),
                ),
                "dprint-plugin-toml in dprint.json: 0.9.0 -> 0.10.0",
            ),
            (
                Bump::Go(
                    go::Bump::new(
                        "module example.com/foo\n\ngo 1.27.2\n",
                        "1.27.4".to_string(),
                        "main".to_string(),
                    )
                    .unwrap(),
                ),
                "go directive in go.mod: 1.27.2 -> 1.27.4",
            ),
            (
                Bump::Node(
                    node::Bump::new(package_json, "24.12.0".to_string(), "main".to_string())
                        .unwrap(),
                ),
                "devEngines.runtime.version in package.json: ^24.11.0 -> ^24.12.0",
            ),
            (
                Bump::Pnpm(
                    pnpm::Bump::new(package_json, "10.19.0".to_string(), "main".to_string())
                        .unwrap(),
                ),
                "devEngines.packageManager.version in package.json: ^10.18.0 -> ^10.19.0",
            ),
            (
                Bump::Sdkman(
                    sdkman::Bump::new(
                        &sdkman::CANDIDATES[0],
                        "java=25.0.5.0+8-tem\n",
                        "25.0.5.1+2-tem".to_string(),
                        "main".to_string(),
                    )
                    .unwrap(),
                ),
                "java in .sdkmanrc: 25.0.5.0+8-tem -> 25.0.5.1+2-tem",
            ),
        ];
        for (bump, change) in cases {
            assert_eq!(bump.change(), change);
        }
    }
}
