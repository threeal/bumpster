//! A command-line interface for bumping the version of a tool in a repository.

use std::io::IsTerminal;

fn main() {
    let matches = command().get_matches();
    let args = matches.subcommand().map_or(&matches, |(_, args)| args);
    let result = dir(args)
        .map_or(Ok(()), bumpster::enter_project)
        .and_then(|()| bump(&matches));

    if let Err(err) = result {
        eprintln!("error: {err:#}");
        std::process::exit(1);
    }
}

/// Bumps the tool given in the arguments, or every outdated one if none is
/// given.
fn bump(matches: &clap::ArgMatches) -> anyhow::Result<()> {
    match matches.subcommand() {
        Some(("dprint", matches)) => matches.get_one::<String>("plugin").map_or_else(
            || {
                bumpster::dprint::prepare_outdated(yes(matches)).and_then(|outdated| {
                    finish_all(
                        outdated.map(bumpster::all::Bump::Dprint),
                        "every plugin is up to date",
                        yes(matches),
                        commit_options(matches),
                    )
                })
            },
            |plugin| bump_dprint_plugin(plugin, matches),
        ),
        Some(("go", matches)) => {
            bumpster::go::prepare(target(matches), yes(matches)).and_then(|bump| {
                bump.map_or(Ok(()), |bump| {
                    finish(&bump.change(), yes(matches), || {
                        bump.apply(commit_options(matches))
                    })
                })
            })
        }
        Some(("node", matches)) => {
            bumpster::node::prepare(target(matches), yes(matches)).and_then(|bump| {
                bump.map_or(Ok(()), |bump| {
                    finish(&bump.change(), yes(matches), || {
                        bump.apply(commit_options(matches))
                    })
                })
            })
        }
        Some(("pnpm", matches)) => {
            bumpster::pnpm::prepare(target(matches), yes(matches)).and_then(|bump| {
                bump.map_or(Ok(()), |bump| {
                    finish(&bump.change(), yes(matches), || {
                        bump.apply(commit_options(matches))
                    })
                })
            })
        }
        Some(("sdkman", matches)) => matches.get_one::<String>("candidate").map_or_else(
            || {
                bumpster::sdkman::prepare_outdated(yes(matches)).and_then(|outdated| {
                    finish_all(
                        outdated.map(bumpster::all::Bump::Sdkman),
                        "every candidate is up to date",
                        yes(matches),
                        commit_options(matches),
                    )
                })
            },
            |candidate| bump_sdkman_candidate(candidate, matches),
        ),
        None => bumpster::all::prepare_outdated(yes(matches)).and_then(|outdated| {
            finish_all(
                outdated,
                "everything is up to date",
                yes(matches),
                commit_options(matches),
            )
        }),
        Some((name, _)) => unreachable!("{name} is not a subcommand"),
    }
}

/// Returns the command-line interface of Bumpster.
fn command() -> clap::Command {
    let target_arg = |tags: &'static [&'static str], default: &str| {
        clap::Arg::new("target").value_name("VERSION").help(format!(
            "The version to bump to, or a tag of it: {}. If not given, bumps to {default}",
            tags.join(", ")
        ))
    };
    let dir_arg = || clap::arg!(--dir <DIR> "The directory of the project to bump, relative to the git root. If not given, bumps the project at the current directory");
    let yes_arg = || clap::arg!(-y --yes "Answer yes to every question, including discarding uncommitted changes");
    let commit_args = || {
        [
            clap::arg!(-s --signoff "Add a Signed-off-by trailer to each commit, as git commit --signoff does"),
            clap::arg!(-S --"gpg-sign" "Sign each commit, as git commit --gpg-sign does"),
        ]
    };
    clap::Command::new("bumpster")
        .version(env!("CARGO_PKG_VERSION"))
        .about("Bump the version of a tool, or every outdated one, in the current repository")
        .args_conflicts_with_subcommands(true)
        .arg(dir_arg())
        .arg(yes_arg())
        .args(commit_args())
        .subcommand(
            clap::Command::new("dprint")
                .about("Bump a dprint plugin, or every outdated one, in the plugins field of dprint.json")
                .arg(clap::arg!([plugin] "The plugin to bump. If not given, bumps every plugin in dprint.json that is behind its latest release").value_parser(
                    clap::builder::PossibleValuesParser::new(
                        bumpster::dprint::PLUGINS.iter().map(|(plugin, _)| *plugin),
                    ),
                ))
                .arg(target_arg(
                    &bumpster::dprint::TAGS,
                    "the plugin's latest release (latest)",
                ))
                .arg(dir_arg())
                .arg(yes_arg())
                .args(commit_args()),
        )
        .subcommand(
            clap::Command::new("go")
                .about("Bump Go in the go directive of go.mod")
                .arg(target_arg(
                    &bumpster::go::TAGS,
                    "the newest patch release of its current minor version",
                ))
                .arg(dir_arg())
                .arg(yes_arg())
                .args(commit_args()),
        )
        .subcommand(
            clap::Command::new("node")
                .about("Bump Node.js in the devEngines.runtime field of package.json")
                .arg(target_arg(
                    &bumpster::node::TAGS,
                    "the newest release of its current major version",
                ))
                .arg(dir_arg())
                .arg(yes_arg())
                .args(commit_args()),
        )
        .subcommand(
            clap::Command::new("pnpm")
                .about("Bump pnpm in the devEngines.packageManager or packageManager field of package.json")
                .arg(target_arg(
                    &bumpster::pnpm::TAGS,
                    "the newest release of its current major version",
                ))
                .arg(dir_arg())
                .arg(yes_arg())
                .args(commit_args()),
        )
        .subcommand(
            clap::Command::new("sdkman")
                .about("Bump a SDKMAN! candidate, or every outdated one, in .sdkmanrc")
                .arg(clap::arg!([candidate] "The candidate to bump. If not given, bumps every candidate in .sdkmanrc that is behind the newest release of its current major version").value_parser(
                    clap::builder::PossibleValuesParser::new(
                        bumpster::sdkman::CANDIDATES.iter().map(bumpster::sdkman::Candidate::key),
                    ),
                ))
                .arg(target_arg(
                    &bumpster::sdkman::TAGS,
                    "the newest release of its current major version from the same vendor",
                ))
                .arg(dir_arg())
                .arg(yes_arg())
                .args(commit_args()),
        )
}

/// Returns the target to bump to, given as a version or a tag of it, or `None`
/// if not given, leaving the tool to decide what to bump to.
fn target(matches: &clap::ArgMatches) -> Option<&str> {
    matches.get_one::<String>("target").map(String::as_str)
}

/// Returns the directory of the project to bump relative to the git root, or
/// `None` if not given, leaving the project at the current directory.
fn dir(matches: &clap::ArgMatches) -> Option<&str> {
    matches.get_one::<String>("dir").map(String::as_str)
}

/// Returns whether the bump is made without asking to confirm it, given as
/// the yes flag.
fn yes(matches: &clap::ArgMatches) -> bool {
    matches.get_flag("yes")
}

/// Returns the options for committing a bump, given as the signoff and
/// gpg-sign flags.
fn commit_options(matches: &clap::ArgMatches) -> bumpster::CommitOptions {
    bumpster::CommitOptions {
        signoff: matches.get_flag("signoff"),
        gpg_sign: matches.get_flag("gpg-sign"),
    }
}

/// Finishes a prepared bump that makes the given change, by showing the
/// change and, unless confirmation is skipped, asking whether to go ahead,
/// then applying it and showing the URL of its pull request, saying whether it
/// was opened or an already open one was updated.
fn finish(
    change: &str,
    yes: bool,
    apply: impl FnOnce() -> anyhow::Result<bumpster::PullRequest>,
) -> anyhow::Result<()> {
    println!("will update {change}");
    if !confirm("open a pull request", yes)? {
        println!("aborted");
        return Ok(());
    }
    show(&apply()?);
    Ok(())
}

/// Bumps the dprint plugin with the given short name to the target given in
/// the arguments.
fn bump_dprint_plugin(plugin: &str, matches: &clap::ArgMatches) -> anyhow::Result<()> {
    let (_, plugin) = bumpster::dprint::PLUGINS
        .iter()
        .find(|(name, _)| *name == plugin)
        .expect("the plugin is validated by clap");
    bumpster::dprint::prepare(plugin, target(matches), yes(matches)).and_then(|bump| {
        bump.map_or(Ok(()), |bump| {
            finish(&bump.change(), yes(matches), || {
                bump.apply(commit_options(matches))
            })
        })
    })
}

/// Bumps the SDKMAN! candidate with the given key to the target given in the
/// arguments.
fn bump_sdkman_candidate(candidate: &str, matches: &clap::ArgMatches) -> anyhow::Result<()> {
    let candidate = bumpster::sdkman::CANDIDATES
        .iter()
        .find(|supported| supported.key() == candidate)
        .expect("the candidate is validated by clap");
    bumpster::sdkman::prepare(candidate, target(matches), yes(matches)).and_then(|bump| {
        bump.map_or(Ok(()), |bump| {
            finish(&bump.change(), yes(matches), || {
                bump.apply(commit_options(matches))
            })
        })
    })
}

/// Finishes the prepared bumps of everything that is outdated, by showing
/// their changes and, unless confirmation is skipped, asking once whether to
/// go ahead, then applying them one after another from the default branch,
/// committing them with the given options,
/// showing the URL of each pull request as it goes and stopping at the first
/// failure.
///
/// If there are no bumps, it shows the given message saying everything is up
/// to date instead, or that there's nothing else to bump if anything was
/// skipped, so a warning isn't followed by a claim that everything is up to
/// date.
fn finish_all(
    outdated: bumpster::Outdated<bumpster::all::Bump>,
    up_to_date: &str,
    yes: bool,
    options: bumpster::CommitOptions,
) -> anyhow::Result<()> {
    let bumps = outdated.bumps;
    let question = match bumps.len() {
        0 if outdated.skipped => {
            println!("nothing else to bump");
            return Ok(());
        }
        0 => {
            println!("{up_to_date}");
            return Ok(());
        }
        1 => "open a pull request".to_string(),
        count => format!("open {count} pull requests"),
    };
    for bump in &bumps {
        println!("will update {}", bump.change());
    }
    if !confirm(&question, yes)? {
        println!("aborted");
        return Ok(());
    }
    for bump in bumps {
        show(&bump.refresh(yes)?.apply(options)?);
    }
    Ok(())
}

/// Confirms going ahead with the bump by asking the given question with yes as
/// the default answer, unless confirmation is skipped.
///
/// Returns an error if there's no terminal to ask on.
fn confirm(question: &str, yes: bool) -> anyhow::Result<bool> {
    if yes {
        return Ok(true);
    }
    if !std::io::stdin().is_terminal() {
        anyhow::bail!(
            "no terminal to confirm the bump on, pass --yes to make it without confirming"
        );
    }
    bumpster::prompt::confirm(question, true)
}

/// Shows the URL of the pull request of a bump, saying whether it was opened
/// or an already open one was updated.
fn show(pull_request: &bumpster::PullRequest) {
    if pull_request.opened {
        println!("opened {}", pull_request.url);
    } else {
        println!("updated {}", pull_request.url);
    }
}
