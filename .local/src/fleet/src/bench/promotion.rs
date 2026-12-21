//! The scorecard's nearest-promotion line (fleet-bench store nearest-promotion), from `model-lane score --dry`.

use crate::dispatch::trainee::kind_ok;
use crate::json;

/// One `trainee <class> <pair>: <verdict>` line of `model-lane score --dry`, as nearest_promotion reads it.
struct Verdict<'a> {
    class: &'a str,
    pair: &'a str,
    why: String,
    clear: bool,
    refused: bool,
    holds: usize,
}

fn verdict(line: &str) -> Option<Verdict<'_>> {
    let (class, rest) = line.strip_prefix("trainee ")?.split_once(' ')?;
    let (kind, size) = class.split_once('/')?;
    if kind.is_empty() || size.is_empty() || !kind.bytes().all(|b| b.is_ascii_lowercase()) {
        return None;
    }
    let (pair, v) = rest.split_once(": ")?;
    if pair.is_empty() || pair.contains(' ') {
        return None;
    }
    let clear = v.starts_with("would promote");
    if !clear && !v.starts_with("stays") {
        return None;
    }
    let why = v
        .strip_prefix("stays sent back: ")
        .or_else(|| v.strip_prefix("stays: "))
        .unwrap_or(v)
        .to_string();
    Some(Verdict {
        class,
        pair,
        refused: !clear && why.contains("harnesses.json"),
        holds: if clear { 0 } else { why.split("; ").count() },
        why,
        clear,
    })
}

/// trainee_section's nearest-promotion line, from `model-lane score --dry`'s output (`out`): the one
/// pair and class failing the fewest bars, each bar as model-lane words it (a `; ` clause is one bar),
/// ties to the class then the pair. A harness refusal is no bar and ranks after every pair failing
/// bars. A class whose kind (the word before its `/`) `kinds` (kinds.json's text, None with no
/// registry) bars to trainees, by the rule dispatch applies (trainee::kind_ok), is no pair the floor
/// can feed: its sample cannot grow, so its line is dropped (ar-10653). Lines that name a verdict and
/// parse as none read `?`, never "no pair".
pub fn nearest_promotion(out: &str, kinds: Option<&str>) -> String {
    let lines: Vec<&str> = out.lines().filter(|l| l.starts_with("trainee ")).collect();
    let all: Vec<Verdict> = lines.iter().filter_map(|l| verdict(l)).collect();
    // a verdict line that parses as none: the `?` case (a "no classed work" line is no verdict)
    let unparsed = lines
        .iter()
        .filter(|l| {
            (l.contains(": stays") || l.contains(": would promote"))
                && !l.ends_with(": stays: no classed trainee work yet")
                && verdict(l).is_none()
        })
        .count();
    if kinds.is_some_and(|k| json::parse(k.trim()).is_none()) {
        return "- Nearest to promotion: ? (kinds.json unreadable)\n".into();
    }
    let mut rows: Vec<&Verdict> = all
        .iter()
        .filter(|r| kind_ok(kinds, r.class.split('/').next().unwrap_or("")))
        .collect();
    rows.sort_by(|a, b| {
        (a.refused, a.holds, a.class, a.pair).cmp(&(b.refused, b.holds, b.class, b.pair))
    });
    let head = "- Nearest to promotion: ";
    match rows.first() {
        Some(n) if n.clear => format!(
            "{head}{} {} clears every bar, so the next `model-lane score` promotes it\n",
            n.pair, n.class
        ),
        Some(n) if n.refused => format!(
            "{head}none; every pair with classed work is refused ({}: {})\n",
            n.pair, n.why
        ),
        Some(n) => format!("{head}{} {}, held by: {}\n", n.pair, n.class, n.why),
        None if unparsed > 0 => {
            format!("{head}? (model-lane score --dry trainee lines unreadable)\n")
        }
        None if !all.is_empty() => format!(
            "{head}no feedable pair waits (every class with a verdict is of a kind no trainee is offered)\n"
        ),
        None => format!("{head}no trainee pair waits on a promotion bar\n"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_nearest_promotion_skips_a_class_no_trainee_is_offered() {
        let kinds = r#"{"fix":{},"check":{"human_only":true},"perf":{"trainee":false}}"#;
        let check = "trainee check/- agy:neon: stays: landed 1 < 5; rated 0 < 10\n";
        let fix = "trainee fix/s agy:neon: stays: landed 3 < 5; rated 4 < 10; CI runs on its PRs 2 < 10\n";
        let near = |out: &str, k: Option<&str>| nearest_promotion(out, k);
        // a barred class at 2 held bars does not beat the open class at 3
        assert_eq!(
            near(&format!("{check}{fix}"), Some(kinds)),
            "- Nearest to promotion: agy:neon fix/s, held by: landed 3 < 5; rated 4 < 10; CI runs on its PRs 2 < 10\n"
        );
        // negative control: with no registry the 2-bar class is the nearest
        assert_eq!(
            near(&format!("{check}{fix}"), None),
            "- Nearest to promotion: agy:neon check/-, held by: landed 1 < 5; rated 0 < 10\n"
        );
        // trainee:false bars a kind too, and only barred lines say no feedable pair waits
        assert!(
            near(check, Some(kinds)).starts_with("- Nearest to promotion: no feedable pair waits")
        );
        assert!(
            near("trainee perf/s a:b: stays: landed 0 < 5\n", Some(kinds))
                .contains("no feedable pair")
        );
    }

    #[test]
    fn the_nearest_promotion_ranks_and_words_every_verdict() {
        let near = |out: &str| nearest_promotion(out, None);
        let out = "opus feat/- claude:sonnet: stays: landed 1 < 5\n\
trainee nim:nemotron: 63 runs\n\
trainee chore/s nim:nemotron: stays: landed 0 < 5; rated 2 < 10; CI runs on its PRs 0 < 10\n\
trainee fix/s nim:nemotron: stays: bad rate 0.462 > claude 0.074; CI runs on its PRs 6 < 10\n\
trainee fix/m nim:nemotron: promoted 2026-12-01\n\
trainee opencode-go:glm: stays: no classed trainee work yet\n";
        assert_eq!(
            near(out),
            "- Nearest to promotion: nim:nemotron fix/s, held by: bad rate 0.462 > claude 0.074; CI runs on its PRs 6 < 10\n"
        );
        assert_eq!(
            near("trainee fix/s a:b: would promote (all bars clear)\ntrainee feat/s c:d: stays: landed 1 < 5\n"),
            "- Nearest to promotion: a:b fix/s clears every bar, so the next `model-lane score` promotes it\n"
        );
        // a harness refusal ranks after a pair failing bars, and alone it reads none
        let refused = "trainee fix/s ocfree:x: stays: no end_reason (harnesses.json), so ends cannot be told\n";
        assert!(near(&format!(
            "{refused}trainee feat/s agy:h: stays: landed 1 < 5; rated 2 < 10\n"
        ))
        .contains("agy:h feat/s, held by: landed 1 < 5; rated 2 < 10"));
        assert!(near(refused).starts_with(
            "- Nearest to promotion: none; every pair with classed work is refused (ocfree:x: "
        ));
        // verdicts in a shape that parses as none read ?, never "no pair"
        assert_eq!(
            near("trainee fix agy:h: stays: landed 1 < 5\n"),
            "- Nearest to promotion: ? (model-lane score --dry trainee lines unreadable)\n"
        );
        // a registry that does not read says so, never that no pair is feedable
        assert_eq!(
            nearest_promotion("trainee fix/s a:b: stays: landed 1 < 5\n", Some("{broken")),
            "- Nearest to promotion: ? (kinds.json unreadable)\n"
        );
        assert_eq!(
            near("trainee opencode-go:glm: stays: no classed trainee work yet\n"),
            "- Nearest to promotion: no trainee pair waits on a promotion bar\n"
        );
    }
}
