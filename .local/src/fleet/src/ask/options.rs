//! An ask's options as `slug=meaning` specs: the one parse post and line share, and the merge
//! that adds a decision-sheet line's answers to an open ask (ar-10079).

use crate::store::text::oneline;
use agent_core::asks::Ask;

/// Each `slug=meaning` of a pipe-separated option spec as a (slug, meaning) pair, both one line;
/// Err names the slugs with no meaning, comma-separated. post and line both read a spec here.
pub(crate) fn option_pairs(raw: &str) -> Result<Vec<(String, String)>, String> {
    let (mut pairs, mut bare) = (Vec::new(), Vec::new());
    for o in raw.split('|') {
        let (slug, note) = o.split_once('=').unwrap_or((o, ""));
        let (slug, note) = (oneline(slug), oneline(note));
        if note.is_empty() {
            bare.push(slug.clone());
        }
        pairs.push((slug, note));
    }
    if bare.is_empty() {
        Ok(pairs)
    } else {
        Err(bare.join(", "))
    }
}

/// `options` and `option_notes` with each `slug=meaning` of `spec` not already an option (compared
/// lower-case) appended, pipe-aligned; `spec` empty changes nothing. Every option carries its
/// meaning, as at post, and no slug holds a pipe or an equals sign.
pub(crate) fn with_options(
    options: &str,
    notes: &str,
    spec: &str,
) -> Result<(String, String), String> {
    let split = |s: &str| -> Vec<String> { s.split('|').map(|f| f.trim().to_string()).collect() };
    let (mut opts, mut meant) = if options.trim().is_empty() {
        (Vec::new(), Vec::new())
    } else {
        (split(options), split(notes))
    };
    meant.resize(opts.len(), String::new());
    if spec.trim().is_empty() {
        return Ok((opts.join("|"), meant.join("|")));
    }
    let pairs = option_pairs(spec).map_err(|bare| {
        format!("every option needs its meaning, 'slug=what it does' (no meaning: {bare})")
    })?;
    for (slug, note) in pairs {
        if !opts.iter().any(|x| x.eq_ignore_ascii_case(&slug)) {
            opts.push(slug);
            meant.push(note);
        }
    }
    Ok((opts.join("|"), meant.join("|")))
}

const LINE_USAGE: &str = "usage: agent-ask line [--options 'slug=meaning|...'] <id> <text...>";

/// `line`'s words as its `--options` spec (empty when not given), the ask id and the line's text,
/// or why the call is bad: no id or text, `--options` with no spec, or an option with no meaning.
pub(crate) fn line_args(words: &[String]) -> Result<(&str, &str, String), String> {
    let (spec, rest) = match words {
        [flag, spec, rest @ ..] if flag == "--options" => (spec.as_str(), rest),
        [flag, ..] if flag == "--options" => return Err(LINE_USAGE.into()),
        _ => ("", words),
    };
    let id = rest.first().map_or("", String::as_str);
    let text = oneline(&rest.get(1..).unwrap_or_default().join(" "));
    if id.is_empty() || text.is_empty() {
        return Err(LINE_USAGE.into());
    }
    with_options("", "", spec).map_err(|why| format!("agent-ask line: {why}"))?;
    Ok((spec, id, text))
}

/// The `options` and `option_notes` fields a line's checked `spec` writes onto `ask`; none when it
/// has no spec.
pub(crate) fn line_fields(ask: &Ask, spec: &str) -> Vec<(String, String)> {
    match with_options(ask.get("options"), ask.get("option_notes"), spec) {
        Ok((o, n)) if !spec.is_empty() => {
            vec![("options".into(), o), ("option_notes".into(), n)]
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_adds_only_the_options_the_ask_lacks_each_with_its_meaning() {
        let (o, n) = with_options(
            "recs|start-all",
            "each line|start every row",
            "game start=start it|START-ALL=dup|game inbox=to its Inbox",
        )
        .unwrap();
        assert_eq!(o, "recs|start-all|game start|game inbox");
        assert_eq!(n, "each line|start every row|start it|to its Inbox");
        assert_eq!(
            with_options("a|b", "x|y", "").unwrap(),
            ("a|b".into(), "x|y".into())
        );
        assert_eq!(
            with_options("", "", "go=do it").unwrap(),
            ("go".into(), "do it".into())
        );
        assert!(with_options("a", "x", "bare").is_err());
    }
}
