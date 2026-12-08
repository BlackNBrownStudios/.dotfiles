//! The shell's `case` globs, for the tag shapes a gate reads: `*`, `?`, `[0-9]` and literals, so a
//! tag is matched by the pattern its bash `case` arm wrote and no second reading of its shape.

/// Whether `text` matches `pat` as a bash `case` pattern does (`*` any run, `?` one char, `[0-9]`
/// one digit, anything else itself).
pub fn matches(pat: &str, text: &str) -> bool {
    fn go(p: &[char], t: &[char]) -> bool {
        match p.first() {
            None => t.is_empty(),
            Some('*') => (0..=t.len()).any(|i| go(&p[1..], &t[i..])),
            Some('?') => !t.is_empty() && go(&p[1..], &t[1..]),
            Some('[')
                if p.len() >= 5 && p[1] == '0' && p[2] == '-' && p[3] == '9' && p[4] == ']' =>
            {
                t.first().is_some_and(char::is_ascii_digit) && go(&p[5..], &t[1..])
            }
            Some(c) => t.first() == Some(c) && go(&p[1..], &t[1..]),
        }
    }
    let (p, t): (Vec<char>, Vec<char>) = (pat.chars().collect(), text.chars().collect());
    go(&p, &t)
}

#[cfg(test)]
mod tests {
    use super::matches;

    #[test]
    fn star_question_and_digit_classes() {
        assert!(matches("at/[0-9][0-9][0-9][0-9]", "at/0900"));
        assert!(!matches("at/[0-9][0-9][0-9][0-9]", "at/090"));
        assert!(!matches("at/[0-9][0-9][0-9][0-9]", "at/09000"));
        assert!(matches("rbw/?*/?*", "rbw/f/n"));
        assert!(!matches("rbw/?*/?*", "rbw/f/"));
        assert!(matches("rbw//?*", "rbw//n"));
        assert!(matches("pr/?*/?*/[0-9]*", "pr/o/r/12"));
        assert!(!matches("pr/?*/?*/[0-9]*", "pr/o/r/x"));
        assert!(matches("*", ""));
    }

    #[test]
    fn a_star_may_cross_a_slash() {
        assert!(matches("ask/?*/?*", "ask/a/b/c"));
        assert!(!matches("ask/?*/?*", "ask//b"));
    }
}
