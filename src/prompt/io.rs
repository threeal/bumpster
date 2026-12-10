//! Asking the user on the terminal, which is excluded from coverage instead of
//! being tested.

use super::is_yes;
use anyhow::{Context, Result};
use std::io::{BufRead, Write};

/// Asks the user whether to go ahead with the given question, answered with
/// `default` if the answer is empty.
///
/// Returns whether the user answered yes, or `false` if the input ended
/// without an answer.
///
/// # Errors
///
/// Returns an error if the question can't be shown or the answer can't be
/// read.
pub fn confirm(question: &str, default: bool) -> Result<bool> {
    let choices = if default { "Y/n" } else { "y/N" };
    print!("{question}? [{choices}] ");
    std::io::stdout()
        .flush()
        .context("failed to show the prompt")?;
    let mut answer = String::new();
    let read = std::io::stdin()
        .lock()
        .read_line(&mut answer)
        .context("failed to read the answer")?;
    Ok(read > 0 && is_yes(&answer, default))
}
