//! Bumping the version of SDKMAN! candidates pinned in a `.sdkmanrc` file,
//! either one candidate at a time or every outdated one.
//!
//! Java is the only supported candidate, and only from Eclipse Temurin, whose
//! identifiers end with `-tem`, since its release notes can be linked from a
//! bump's pull request. Java from any other vendor is not supported.

mod io;

use crate::tool::{self, Edit};
use anyhow::{Context, Result, bail};
use std::cmp::Ordering;
use std::fmt;

pub(crate) use io::find_outdated;
pub use io::{prepare, prepare_outdated};

/// A SDKMAN! candidate pinned in `.sdkmanrc` by a Temurin identifier, such as
/// `25.0.5.1+2-tem` for Java.
pub struct Candidate {
    /// The key of the candidate in `.sdkmanrc` and in SDKMAN!, also used as its
    /// short name and in branch names.
    key: &'static str,
    /// The name of the candidate, used in commit messages and pull requests.
    name: &'static str,
}

/// The supported SDKMAN! candidates.
pub static CANDIDATES: [Candidate; 1] = [Candidate {
    key: "java",
    name: "Java",
}];

/// The tags that a SDKMAN! candidate can be bumped to instead of a version.
pub const TAGS: [&str; 1] = ["latest"];

/// The platform whose identifiers are looked up in SDKMAN!, which is the one
/// CI usually runs on, since SDKMAN! serves slightly different identifiers for
/// each platform.
const PLATFORM: &str = "linuxx64";

impl Candidate {
    /// Returns the key of the candidate in `.sdkmanrc`, such as `java`.
    #[must_use]
    pub const fn key(&self) -> &'static str {
        self.key
    }
}

/// A bump of a SDKMAN! candidate, prepared up to the edit of `.sdkmanrc` that
/// it makes.
pub struct Bump<'a> {
    /// The candidate that is bumped.
    candidate: &'a Candidate,
    /// The identifier that the candidate is bumped to.
    identifier: String,
    /// The edit of `.sdkmanrc`.
    edit: Edit,
    /// The default branch that the bump's pull request targets.
    base: String,
}

impl Bump<'_> {
    /// Prepares a bump of a candidate to the given identifier, editing the
    /// given `.sdkmanrc` file, with a pull request against the given base
    /// branch.
    pub(crate) fn new<'c>(
        candidate: &'c Candidate,
        sdkmanrc: &str,
        identifier: String,
        base: String,
    ) -> Result<Bump<'c>> {
        let edit = bump_sdkmanrc(sdkmanrc, candidate, &identifier)?;
        Ok(Bump {
            candidate,
            identifier,
            edit,
            base,
        })
    }

    /// Returns the change that the bump makes, naming the candidate and file
    /// it edits along with the identifiers it changes from and to.
    #[must_use]
    pub fn change(&self) -> String {
        format!(
            "{} in .sdkmanrc: {} -> {}",
            self.candidate.key, self.edit.from, self.edit.to
        )
    }
}

/// A Temurin identifier of a SDKMAN! candidate, such as `25.0.5.1+2-tem`,
/// split into its version and its build.
#[derive(Debug, PartialEq, Eq)]
struct Identifier<'a> {
    /// The whole identifier.
    raw: &'a str,
    /// The plain version, such as `25.0.5.1`.
    version: &'a str,
    /// The plain build number after `+`, such as `2`.
    build: &'a str,
}

impl<'a> Identifier<'a> {
    /// Parses a Temurin identifier, or returns `None` if it's from another
    /// vendor, such as `25.0.5.1+2-zulu`, or if its version or build is not
    /// plain.
    fn parse(raw: &'a str) -> Option<Self> {
        let (version, build) = raw.strip_suffix("-tem")?.split_once('+')?;
        let plain = tool::is_version(version) && tool::is_version(build);
        plain.then_some(Self {
            raw,
            version,
            build,
        })
    }

    /// Returns the major version of the identifier, such as `25` for
    /// `25.0.5.1+2-tem`.
    fn major(&self) -> &'a str {
        self.version.split('.').next().unwrap_or_default()
    }

    /// Returns whether the version of the identifier is the given plain
    /// version or starts with it on whole parts, so `25` matches `25.0.5.1`
    /// but not `250.0.0`.
    fn matches(&self, version: &str) -> bool {
        self.version == version
            || self
                .version
                .strip_prefix(version)
                .is_some_and(|rest| rest.starts_with('.'))
    }

    /// Compares the identifier with another one by their versions, then by
    /// their builds.
    fn compare(&self, other: &Self) -> Ordering {
        tool::compare_versions(self.version, other.version)
            .then_with(|| tool::compare_versions(self.build, other.build))
    }

    /// Returns the name of the Temurin release of the identifier, such as
    /// `jdk-25.0.5.1+2` for `25.0.5.1+2-tem`, `jdk-25.0.5+8` for
    /// `25.0.5.0+8-tem`, since Java drops trailing zero parts of its versions,
    /// or `jdk8u512-b09` for `8.0.512.0+9-tem`, since Java 8 is named
    /// differently.
    fn release_name(&self) -> String {
        let mut parts: Vec<&str> = self.version.split('.').collect();
        if parts[0] == "8" {
            let update = parts.get(2).copied().unwrap_or("0");
            return format!("jdk8u{update}-b{:0>2}", self.build);
        }
        while parts.len() > 1
            && parts
                .last()
                .is_some_and(|part| part.trim_start_matches('0').is_empty())
        {
            parts.pop();
        }
        format!("jdk-{}+{}", parts.join("."), self.build)
    }

    /// Returns the URL of the release notes of the Temurin release of the
    /// identifier on the Adoptium website.
    fn release_url(&self) -> String {
        let name = self.release_name().replace('+', "%2B");
        format!("https://adoptium.net/temurin/release-notes/?version={name}")
    }
}

impl fmt::Display for Identifier<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.raw)
    }
}

/// The candidates pinned in a `.sdkmanrc` file, split by whether they are
/// supported.
struct FoundCandidates<'a> {
    /// The supported candidates, in the order they appear.
    supported: Vec<&'static Candidate>,
    /// The keys and values of the candidates that aren't supported, in the
    /// order they appear.
    unsupported: Vec<(&'a str, &'a str)>,
}

/// Finds the candidates pinned in a `.sdkmanrc` file, where a supported
/// candidate pinned by an identifier that is not from Temurin counts as not
/// supported.
fn find_candidates(sdkmanrc: &str) -> FoundCandidates<'_> {
    let mut found = FoundCandidates {
        supported: Vec::new(),
        unsupported: Vec::new(),
    };
    for (key, value) in sdkmanrc.lines().filter_map(entry) {
        let candidate = CANDIDATES.iter().find(|candidate| candidate.key == key);
        match candidate.filter(|_| Identifier::parse(value).is_some()) {
            Some(candidate) => found.supported.push(candidate),
            None => found.unsupported.push((key, value)),
        }
    }
    found
}

/// Returns the key and value of a line of a `.sdkmanrc` file if the line is a
/// `key=value` entry, rather than a comment or blank.
fn entry(line: &str) -> Option<(&str, &str)> {
    let line = line.trim();
    if line.starts_with('#') {
        return None;
    }
    let (key, value) = line.split_once('=')?;
    Some((key.trim(), value.trim()))
}

/// Returns the identifier of a candidate pinned in a `.sdkmanrc` file.
fn current_identifier<'a>(sdkmanrc: &'a str, candidate: &Candidate) -> Result<Identifier<'a>> {
    let key = candidate.key;
    let values: Vec<&str> = sdkmanrc
        .lines()
        .filter_map(entry)
        .filter_map(|(entry_key, value)| (entry_key == key).then_some(value))
        .collect();
    let count = values.len();
    let [value] = values[..] else {
        bail!("expected exactly one {key} entry in .sdkmanrc, found {count}");
    };
    match Identifier::parse(value) {
        Some(identifier) => Ok(identifier),
        None => {
            bail!("{key} in .sdkmanrc is not a Temurin identifier like 25.0.5.1+2-tem: {value}")
        }
    }
}

/// Returns the edit of a `.sdkmanrc` file with the given candidate bumped to
/// the given identifier, editing only the identifier text to keep the rest of
/// the file as is.
fn bump_sdkmanrc(sdkmanrc: &str, candidate: &Candidate, identifier: &str) -> Result<Edit> {
    let current = current_identifier(sdkmanrc, candidate)?;
    let name = candidate.name;
    let Some(new) = Identifier::parse(identifier) else {
        bail!("{identifier} is not a Temurin identifier of {name} like 25.0.5.1+2-tem");
    };
    match new.compare(&current) {
        Ordering::Greater => {}
        Ordering::Equal => bail!("{name} is already at version {current}"),
        Ordering::Less => bail!("{name} is already at version {current}, newer than {new}"),
    }

    let content = sdkmanrc
        .split_inclusive('\n')
        .map(|line| match entry(line) {
            Some((key, _)) if key == candidate.key => line.replacen(current.raw, new.raw, 1),
            _ => line.to_string(),
        })
        .collect();
    Ok(Edit {
        content,
        from: current.raw.to_string(),
        to: new.raw.to_string(),
    })
}

/// Returns the newest Temurin identifier in a comma-separated list of
/// identifiers of a candidate that matches the given target, which is either
/// a plain version, matched as [`Identifier::matches`] does, or `latest`,
/// matching every version.
///
/// SDKMAN! keeps only the newest identifiers, so the current one is usually
/// not in the list, and is only compared against.
fn newest_identifier(candidate: &Candidate, identifiers: &str, target: &str) -> Result<String> {
    let name = candidate.name;
    identifiers
        .split(',')
        .filter_map(|identifier| Identifier::parse(identifier.trim()))
        .filter(|identifier| target == "latest" || identifier.matches(target))
        .max_by(Identifier::compare)
        .map(|identifier| identifier.raw.to_string())
        .with_context(|| {
            let release = if target == "latest" {
                String::new()
            } else {
                format!("{target}.x ")
            };
            format!("no {release}Temurin release of {name} is found in SDKMAN!")
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SDKMANRC: &str = "# Enable auto-env through the sdkman_auto_env config\n# Add key=value pairs of SDKs to use below\njava=25.0.5.0+8-tem\n";

    fn java() -> &'static Candidate {
        &CANDIDATES[0]
    }

    fn identifier(raw: &str) -> Identifier<'_> {
        Identifier::parse(raw).unwrap()
    }

    #[test]
    fn candidate_key() {
        assert_eq!(java().key(), "java");
    }

    #[test]
    fn bump_sdkmanrc_identifier() {
        let edit = bump_sdkmanrc(SDKMANRC, java(), "25.0.5.1+2-tem").unwrap();
        assert_eq!(
            edit.content,
            SDKMANRC.replace("25.0.5.0+8-tem", "25.0.5.1+2-tem")
        );
        assert_eq!(edit.from, "25.0.5.0+8-tem");
        assert_eq!(edit.to, "25.0.5.1+2-tem");
    }

    #[test]
    fn bump_sdkmanrc_keeps_other_entries() {
        let sdkmanrc = "gradle=9.2.0\n java = 25.0.5.0+8-tem \n#java=25.0.5.0+8-tem\nmaven=3.9.11";
        assert_eq!(
            bump_sdkmanrc(sdkmanrc, java(), "25.0.5.1+2-tem")
                .unwrap()
                .content,
            "gradle=9.2.0\n java = 25.0.5.1+2-tem \n#java=25.0.5.0+8-tem\nmaven=3.9.11"
        );
    }

    #[test]
    fn bump_sdkmanrc_invalid() {
        let cases = [
            (
                SDKMANRC,
                "25.0.5.1+2-zulu",
                "25.0.5.1+2-zulu is not a Temurin identifier of Java like 25.0.5.1+2-tem",
            ),
            (
                SDKMANRC,
                "25.0.5.0+8-tem",
                "Java is already at version 25.0.5.0+8-tem",
            ),
            (
                SDKMANRC,
                "25.0.5.0+7-tem",
                "Java is already at version 25.0.5.0+8-tem, newer than 25.0.5.0+7-tem",
            ),
            (
                SDKMANRC,
                "21.0.13.0+9-tem",
                "Java is already at version 25.0.5.0+8-tem, newer than 21.0.13.0+9-tem",
            ),
            (
                "java=25.0.5.0+8-zulu\n",
                "25.0.5.1+2-tem",
                "java in .sdkmanrc is not a Temurin identifier like 25.0.5.1+2-tem: 25.0.5.0+8-zulu",
            ),
        ];
        for (sdkmanrc, identifier, error) in cases {
            assert_eq!(
                bump_sdkmanrc(sdkmanrc, java(), identifier)
                    .unwrap_err()
                    .to_string(),
                error
            );
        }
    }

    #[test]
    fn bump_change() {
        let bump = Bump::new(
            java(),
            SDKMANRC,
            "25.0.5.1+2-tem".to_string(),
            "main".to_string(),
        )
        .unwrap();
        assert_eq!(
            bump.change(),
            "java in .sdkmanrc: 25.0.5.0+8-tem -> 25.0.5.1+2-tem"
        );
    }

    #[test]
    fn identifier_parse_valid() {
        let cases = [
            ("25.0.5.1+2-tem", "25.0.5.1", "2"),
            ("8.0.512.0+9-tem", "8.0.512.0", "9"),
        ];
        for (raw, version, build) in cases {
            assert_eq!(
                Identifier::parse(raw),
                Some(Identifier {
                    raw,
                    version,
                    build
                }),
                "{raw}"
            );
        }
    }

    #[test]
    fn identifier_parse_invalid() {
        for raw in [
            "25.0.5.1+2-zulu",
            "21.0.13.0-crac+3.1-zulu",
            "25.0.5.1-graal",
            "25.0.5.1-tem",
            "25.0.5.1+b2-tem",
            "25.0.2.r25+1-tem",
            "25.0.5.1",
            "",
        ] {
            assert_eq!(Identifier::parse(raw), None, "{raw}");
        }
    }

    #[test]
    fn identifier_major() {
        assert_eq!(identifier("25.0.5.1+2-tem").major(), "25");
        assert_eq!(identifier("8.0.512.0+9-tem").major(), "8");
    }

    #[test]
    fn identifier_matches() {
        let current = identifier("25.0.5.1+2-tem");
        for version in ["25", "25.0", "25.0.5", "25.0.5.1"] {
            assert!(current.matches(version), "{version}");
        }
        for version in ["2", "25.0.5.10", "26", "25.1"] {
            assert!(!current.matches(version), "{version}");
        }
    }

    #[test]
    fn identifier_compare() {
        let cases = [
            ("25.0.5.1+2-tem", "25.0.5.0+8-tem", Ordering::Greater),
            ("25.0.5.0+10-tem", "25.0.5.0+8-tem", Ordering::Greater),
            ("21.0.13.0+9-tem", "25.0.5.0+8-tem", Ordering::Less),
            ("25.0.5.0+8-tem", "25.0.5.0+8-tem", Ordering::Equal),
        ];
        for (a, b, ordering) in cases {
            assert_eq!(
                identifier(a).compare(&identifier(b)),
                ordering,
                "{a} vs {b}"
            );
        }
    }

    #[test]
    fn identifier_release_name() {
        let cases = [
            ("25.0.5.1+2-tem", "jdk-25.0.5.1+2"),
            ("25.0.5.0+8-tem", "jdk-25.0.5+8"),
            ("11.0.33.0+10-tem", "jdk-11.0.33+10"),
            ("25.0.0.0+36-tem", "jdk-25+36"),
            ("27.0.1.0.2+1-tem", "jdk-27.0.1.0.2+1"),
            ("8.0.512.0+9-tem", "jdk8u512-b09"),
            ("8.0.504.1+11-tem", "jdk8u504-b11"),
            ("8+1-tem", "jdk8u0-b01"),
        ];
        for (raw, name) in cases {
            assert_eq!(identifier(raw).release_name(), name, "{raw}");
        }
    }

    #[test]
    fn identifier_release_url() {
        assert_eq!(
            identifier("25.0.5.1+2-tem").release_url(),
            "https://adoptium.net/temurin/release-notes/?version=jdk-25.0.5.1%2B2"
        );
    }

    #[test]
    fn identifier_display() {
        assert_eq!(identifier("25.0.5.1+2-tem").to_string(), "25.0.5.1+2-tem");
    }

    #[test]
    fn find_supported_and_unsupported_candidates() {
        let sdkmanrc =
            "# java=25.0.5.0+8-tem\ngradle=9.2.0\n\njava=25.0.5.0+8-tem\nkotlin=2.2.21\n";
        let found = find_candidates(sdkmanrc);
        let keys: Vec<_> = found
            .supported
            .iter()
            .map(|candidate| candidate.key)
            .collect();
        assert_eq!(keys, ["java"]);
        assert_eq!(
            found.unsupported,
            [("gradle", "9.2.0"), ("kotlin", "2.2.21")]
        );
    }

    #[test]
    fn find_other_vendor_unsupported() {
        let found = find_candidates("java=25.0.5.1+2-zulu\n");
        assert!(found.supported.is_empty());
        assert_eq!(found.unsupported, [("java", "25.0.5.1+2-zulu")]);
    }

    #[test]
    fn find_no_candidates() {
        let found = find_candidates("# nothing pinned\n\n");
        assert!(found.supported.is_empty());
        assert_eq!(found.unsupported, [] as [(&str, &str); 0]);
    }

    #[test]
    fn current_identifier_valid() {
        assert_eq!(
            current_identifier(SDKMANRC, java()).unwrap(),
            identifier("25.0.5.0+8-tem")
        );
    }

    #[test]
    fn current_identifier_invalid() {
        let cases = [
            (
                "gradle=9.2.0\n",
                "expected exactly one java entry in .sdkmanrc, found 0",
            ),
            (
                "java=25.0.5.0+8-tem\njava=21.0.13.0+9-tem\n",
                "expected exactly one java entry in .sdkmanrc, found 2",
            ),
            (
                "java=25\n",
                "java in .sdkmanrc is not a Temurin identifier like 25.0.5.1+2-tem: 25",
            ),
        ];
        for (sdkmanrc, error) in cases {
            assert_eq!(
                current_identifier(sdkmanrc, java())
                    .unwrap_err()
                    .to_string(),
                error
            );
        }
    }

    const IDENTIFIERS: &str = "11.0.33.0+10-tem,21.0.13.0+9-tem,21.0.13.0-crac+3.1-zulu,25.0.2.r25-mandrel,25.0.5.1+2-tem,25.0.6.0+1-zulu,26.0.2.1+1-tem, 27.0.1.1+4-tem,8.0.512.0+9-tem,250.0.0+1-tem";

    #[test]
    fn newest_identifier_valid() {
        let cases = [
            ("25", "25.0.5.1+2-tem"),
            ("25.0.5.1", "25.0.5.1+2-tem"),
            ("27", "27.0.1.1+4-tem"),
            ("8", "8.0.512.0+9-tem"),
            ("latest", "250.0.0+1-tem"),
        ];
        for (target, newest) in cases {
            assert_eq!(
                newest_identifier(java(), IDENTIFIERS, target).unwrap(),
                newest,
                "{target}"
            );
        }
    }

    #[test]
    fn newest_identifier_invalid() {
        let cases = [
            (
                IDENTIFIERS,
                "28",
                "no 28.x Temurin release of Java is found in SDKMAN!",
            ),
            (
                "25.0.5.1+2-zulu,25.0.5.1-graal",
                "latest",
                "no Temurin release of Java is found in SDKMAN!",
            ),
        ];
        for (identifiers, target, error) in cases {
            assert_eq!(
                newest_identifier(java(), identifiers, target)
                    .unwrap_err()
                    .to_string(),
                error
            );
        }
    }
}
