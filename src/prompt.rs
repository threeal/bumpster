//! Prompts that ask the user on the terminal before going ahead.

mod io;

pub use io::confirm;

/// Returns whether an answer to a prompt is yes, which is either `y` or `yes`
/// in any case, or `default` if the answer is empty.
#[must_use]
pub fn is_yes(answer: &str, default: bool) -> bool {
    match answer.trim().to_lowercase().as_str() {
        "" => default,
        answer => matches!(answer, "y" | "yes"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_yes_answers() {
        for default in [true, false] {
            for answer in ["y\n", "Y", "yes", " YES \n"] {
                assert!(is_yes(answer, default), "{answer:?}");
            }
            for answer in ["n\n", "N", "no", "nope", "x"] {
                assert!(!is_yes(answer, default), "{answer:?}");
            }
            for answer in ["", "\n", " \n"] {
                assert_eq!(is_yes(answer, default), default, "{answer:?}");
            }
        }
    }
}
