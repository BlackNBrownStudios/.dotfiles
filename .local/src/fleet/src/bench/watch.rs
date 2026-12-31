//! How a reader judges a Sentinel watch, the rules `.local/lib/sentinel-watch.sh` once held in bash
//! and now reaches through `fleet-bench store` (cli): a manifest's interval, fields, severity and the
//! level of a trip, staleness, a watch's red lines and their quarantine key, log_norm, and whether a
//! quarantine holds. watch-companion-loop writes the files read here: `<name>.state`, `.lastrun`,
//! `.level` and `.out` in the state dir, `<name>.quarantine`, `.quarantine.covers` and `.quarantine.taken`
//! in the store's quarantine dir. The sed rules run through libc's regex (fleet_base::ere), the engine GNU sed runs.

use super::routes::{cut_comment, is_ifs, is_space, lines_of, manifest_value};
use fleet_base::ere::Ere;
use fleet_base::text::cat;

/// A slug in log_norm: a hyphenated word led by letters with a digit in a later part, or of four
/// parts or more. A date or a number range starts with a digit, so it stays `N-N-N`. The pattern
/// ends on a word boundary, so a global replace never resumes mid-word.
const SLUG: &str = concat!(
    r"\b([a-z]+(-[a-z0-9]+)*-[a-z0-9]*[0-9][a-z0-9]*(-[a-z0-9]+)*",
    r"|[a-z]+(-[a-z0-9]+){3,})\b"
);
/// A watch whose last poll is older than this many intervals is stale.
const STALE_FACTOR: i64 = 3; // mechanism: the factor watch-companion-loop polls within
/// The interval of a manifest with none, or one the loop's to_secs refuses.
const DEFAULT_INTERVAL: i64 = 300; // mechanism: watch-companion-loop's to_secs default
const LEVELS: [&str; 4] = ["low", "normal", "high", "urgent"];

/// The first line's IFS fields, as `read -r a b _ < <path>` splits them; none for no file.
pub fn read_fields(path: &str) -> Vec<String> {
    lines_of(path)
        .first()
        .map(|l| {
            l.split(is_ifs)
                .filter(|f| !f.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// A digit string as bash arithmetic reads it: a leading 0 is octal; `None` for a digit octal
/// refuses, which fails the arithmetic.
fn bash_num(s: &str) -> Option<i64> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if s.len() > 1 && s.starts_with('0') {
        i64::from_str_radix(&s[1..], 8).ok()
    } else {
        s.parse().ok()
    }
}

/// watch_interval_secs: the poll interval in seconds, `<n>[smhd]` with n above 0, else 300.
pub fn interval_secs(manifest: &str) -> i64 {
    let d = unquote(&manifest_value(manifest, "interval").unwrap_or_default());
    let (n, unit) = match d.char_indices().last() {
        Some((i, u @ ('s' | 'm' | 'h' | 'd'))) => (&d[..i], u),
        _ => (d.as_str(), 's'),
    };
    let Some(n) = bash_num(n).filter(|&n| n > 0) else {
        return DEFAULT_INTERVAL;
    };
    n.wrapping_mul(match unit {
        'm' => 60,
        'h' => 3600,
        'd' => 86_400,
        _ => 1,
    })
}

/// watch_field: a top-level scalar's value, a trailing `# comment`, quotes and spaces dropped, as
/// the YAML parser watch-companion-loop loads manifests with drops them; `None` when missing.
pub fn field(manifest: &str, key: &str) -> Option<String> {
    manifest_value(manifest, key).map(|v| unquote(cut_comment(&v)))
}

/// A value with its quotes and spaces dropped.
fn unquote(v: &str) -> String {
    v.chars()
        .filter(|c| !matches!(c, '"' | '\'' | ' '))
        .collect()
}

/// watch_severity: low, normal, high or urgent; missing, or a word `sentinel-manifest validate`
/// refuses, reads as normal, as watch-companion-loop reads it.
pub fn severity(manifest: &str) -> String {
    let s = field(manifest, "severity").unwrap_or_default();
    if LEVELS.contains(&s.as_str()) {
        s
    } else {
        "normal".into()
    }
}

/// The level of the trip now on, from `<name>.level` (watch-companion-loop writes
/// it off a probe's `page:` line), read only while the state is TRIP, else watch_severity.
pub fn trip_level(manifest: &str, state_dir: &str) -> String {
    let base = manifest
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or("");
    let base = match base.strip_suffix(".paused") {
        Some(b) if !b.is_empty() => b,
        _ => base,
    };
    let n = base.strip_suffix(".yaml").unwrap_or(base);
    let tripped = cat(format!("{state_dir}/{n}.state")).as_deref() == Some("TRIP");
    match cat(format!("{state_dir}/{n}.level")) {
        Some(l) if tripped && LEVELS.contains(&l.as_str()) => l,
        _ => severity(manifest),
    }
}

/// watch_is_stale: its last poll (`lastrun`, an epoch) is older than three intervals. A missing or
/// non-numeric lastrun is not stale: the watch was never polled, and its state says so.
pub fn is_stale(manifest: &str, lastrun: &str, now: i64) -> bool {
    bash_num(lastrun).is_some_and(|l| now - l > STALE_FACTOR * interval_secs(manifest))
}

/// A sed script: each step a `s/<ERE>/<with>/` and whether it is `g`, run in order on one line.
pub struct Sed(Vec<(Ere, &'static str, bool)>);

impl Sed {
    fn new(steps: &[(&str, &'static str, bool)]) -> Sed {
        Sed(steps
            .iter()
            .map(|&(re, with, all)| (Ere::new(re), with, all))
            .collect())
    }

    pub fn run(&self, line: &str) -> String {
        self.0.iter().fold(line.to_string(), |s, (re, with, all)| {
            re.replace(&s, with, *all)
        })
    }

    /// log_norm: a line with what varies between runs taken out, so one error is one signature: a
    /// leading timestamp, quoted strings, paths, slugs, hex ids and numbers become placeholders. A
    /// slug is a letter-led hyphenated word with a digit after its first part, or of four parts or
    /// more (a queue item, a row id, a branch: `ar-9180`, `pelsa-lok-at-the-abundant-karp-p2`); a
    /// tool or host name such as `fleet-dispatch-kick` or `hp-victus` is neither and stays, and a
    /// date keeps its `N-N-N`.
    pub fn log_norm() -> Sed {
        Sed::new(&[
            (r"^\[[^]]*\][[:space:]]*", "", false),
            (r#""[^"]*""#, "\"Q\"", true),
            ("'[^']*'", "'Q'", true),
            (r#"(~|\.)?(/[^[:space:]/:"']+)+/?"#, "P", true),
            (SLUG, "S", true),
            (r"\b[0-9a-f]{7,}\b", "H", true),
            ("[0-9]+", "N", true),
            ("[[:space:]]+", " ", true),
            (" $", "", false),
        ])
    }

    /// watch_red_key: a red line as a quarantine compares it and triage keys its cause on
    /// (routes watch_red_sig), a leading timestamp dropped, each hex id (a sha) H and each number
    /// N, a decimal included, so a KPI that moves from `2.6` to `3` is the same red (ar-12216).
    /// Lighter than log_norm on purpose: a unit, path or quoted name stays, so
    /// `b.service failed` is not covered by a quarantine taken on `a.service failed`.
    pub fn red_key() -> Sed {
        Sed::new(&[
            (r"^\[[^]]*\][[:space:]]*", "", false),
            (r"\b[0-9a-f]{7,}\b", "H", true),
            (r"[0-9]+(\.[0-9]+)?", "N", true),
            ("[[:space:]]+", " ", true),
            (" $", "", false),
        ])
    }
}

/// A `RED` line of a probe that prints one OK or RED line a stage: `RED` and a blank.
pub fn is_stage_red(l: &str) -> bool {
    l.strip_prefix("RED")
        .and_then(|r| r.chars().next())
        .is_some_and(is_space)
}

/// The subject of the first `FAIL <subject>[ (<label>)]: <stages>` line, the line llm-probe prints a
/// failing route (`FAIL free-step (step-5-preview): chat`), as written: a number in it is part of the
/// name (`free-llama-3` is not `free-llama-4`). An indented stage line (`  chat    FAIL: ...`) or a
/// free-text line (`FAIL  jq is not installed`) is not one. None when no line is one.
pub fn fail_subject(lines: &[String]) -> Option<String> {
    let re = Ere::new(r"^FAIL ([^[:space:]:]+)( \([^)]*\))?: ");
    lines.iter().map(|l| re.group(l, 1)).find(|s| !s.is_empty())
}

/// watch_red_lines: the red lines a watch's evidence (`<name>.out`) names, as written, in order:
/// each `RED` line of a probe that prints one OK or RED line a stage; else, for a probe that prints
/// a status row a vendor (`<name> OK|LOW|EXPIRED|NO_CREDS probe=<p> [detail=...]`), its worst rows
/// without a `gap:` owner, detail left off: each EXPIRED or NO_CREDS, else each LOW; else its last
/// non-blank line, usually the error. None for a missing file.
pub fn red_lines(path: &str) -> Vec<String> {
    let lines = lines_of(path);
    let red: Vec<String> = lines.iter().filter(|l| is_stage_red(l)).cloned().collect();
    if !red.is_empty() {
        return red;
    }
    let cred = Ere::new("^[^[:space:]]+ (EXPIRED|NO_CREDS|LOW) probe=");
    let rows: Vec<(u8, &str)> = lines
        .iter()
        .filter(|l| cred.is_match(l) && !l.contains(" gap: "))
        .map(|l| {
            let row = l.find(" detail=").map_or(l.as_str(), |i| &l[..i]);
            (u8::from(row.split_whitespace().nth(1) == Some("LOW")), row)
        })
        .collect();
    if let Some(best) = rows.iter().map(|(r, _)| *r).min() {
        return rows
            .iter()
            .filter(|(r, _)| *r == best)
            .map(|(_, l)| l.to_string())
            .collect();
    }
    lines
        .iter()
        .rev()
        .find(|l| !l.chars().all(is_space))
        .map(|l| vec![l.clone()])
        .unwrap_or_default()
}

/// watch_uncovered: each red line of `<state>/<name>.out` whose red key no red line of the
/// quarantine's covers (`<quarantine>/<name>.quarantine.covers`) has, so a reordered line or a new
/// timestamp is still covered. None for covers that name no red: the quarantine covers whatever is
/// red. An empty `quarantine` is a dir that could not be found: nothing is covered or uncovered.
pub fn uncovered(quarantine: &str, state: &str, name: &str) -> Vec<String> {
    if quarantine.is_empty() {
        return Vec::new();
    }
    let key = Sed::red_key();
    let keys = red_lines(&format!("{quarantine}/{name}.quarantine.covers"))
        .iter()
        .map(|l| key.run(l))
        .collect::<Vec<_>>()
        .join("\n");
    let keys = keys.trim_end_matches('\n');
    if keys.is_empty() {
        return Vec::new();
    }
    let keys: Vec<&str> = keys.split('\n').collect();
    red_lines(&format!("{state}/{name}.out"))
        .into_iter()
        .filter(|l| !keys.contains(&key.run(l).as_str()))
        .collect()
}

/// The quarantine store: `SENTINEL_QUARANTINE`, else the store's; None when neither can be read.
pub fn quarantine_dir() -> Option<String> {
    match std::env::var("SENTINEL_QUARANTINE")
        .ok()
        .filter(|v| !v.is_empty())
    {
        Some(d) => Some(d),
        None => agent_core::store::dir("quarantine")
            .ok()
            .map(|p| p.display().to_string()),
    }
}

/// watch_quarantine_open: `<name>.quarantine`'s first field (UNTIL, an epoch) is ahead of now,
/// whatever it covers.
pub fn quarantine_open(quarantine: &str, name: &str, now: i64) -> bool {
    if quarantine.is_empty() {
        return false;
    }
    read_fields(&format!("{quarantine}/{name}.quarantine"))
        .first()
        .filter(|u| u.bytes().all(|b| b.is_ascii_digit()))
        .is_some_and(|u| u.parse::<i128>().is_ok_and(|u| u > i128::from(now)))
}

/// The line a probe prints when its source is stale only because a hold in force stops the runner
/// that writes it (`source held: <agent-hold check's held: line>`), e.g. fleet-bench bottleneck under a
/// runners hold (ar-11648). Not agent-hold's own `held: ` prefix, which hold-age's red prints.
pub const SOURCE_HELD: &str = "source held: ";

/// Whether the watch's newest reading (`<state>/<name>.out`) says a hold blinds its source and names
/// no `RED` stage beside it: it reads held, a warning as a quarantine is, until the next poll finds the
/// hold released (ar-11648). A red stage in the same reading is a fault the hold does not explain.
pub fn held(state: &str, name: &str) -> bool {
    let lines = lines_of(&format!("{state}/{name}.out"));
    lines
        .iter()
        .any(|l| l.len() > SOURCE_HELD.len() && l.starts_with(SOURCE_HELD))
        && !lines.iter().any(|l| is_stage_red(l))
}

/// watch_quarantined: a quarantine holds, open and covering every red line the watch names now
/// (ar-3916), or the reading says a hold blinds its source ([`held`]). Past UNTIL, or once it names a
/// red it was not taken on, the watch reads red again.
pub fn quarantined(quarantine: &str, state: &str, name: &str, now: i64) -> bool {
    held(state, name)
        || (quarantine_open(quarantine, name, now) && uncovered(quarantine, state, name).is_empty())
}

/// Whether `<name>.yaml.paused` is there. Its state is kept for when it resumes, but it is no
/// live red.
pub fn paused(watches: &str, name: &str) -> bool {
    std::path::Path::new(&format!("{watches}/{name}.yaml.paused")).exists()
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{write, Scratch};

    fn path(s: &Scratch, name: &str) -> String {
        s.0.join(name).display().to_string()
    }

    #[test]
    fn interval_reads_the_loops_grammar() {
        let s = Scratch::new("watch-interval");
        let m = path(&s, "w.yaml");
        for (line, secs) in [
            ("interval: 5m", 300),
            ("interval: \"2h\"", 7200),
            ("interval: 1d", 86_400),
            ("interval: 45", 45),
            ("interval: 0m", 300),
            ("interval: 5x", 300),
            ("interval: 010s", 8),
            ("interval: 09", 300),
            ("name: x", 300),
        ] {
            write(&s.0.join("w.yaml"), &format!("{line}\n"));
            assert_eq!(interval_secs(&m), secs, "{line}");
        }
        assert_eq!(interval_secs("/no/such"), 300);
    }

    #[test]
    fn fields_drop_quotes_and_comments_and_severity_defaults_to_normal() {
        let s = Scratch::new("watch-field");
        let m = path(&s, "w.yaml");
        write(
            &s.0.join("w.yaml"),
            "project: 'agent-runtime'  # the board\nseverity: \"high\"\n",
        );
        assert_eq!(field(&m, "project").as_deref(), Some("agent-runtime"));
        assert_eq!(field(&m, "none"), None);
        assert_eq!(severity(&m), "high");
        write(&s.0.join("w.yaml"), "severity: loud\n");
        assert_eq!(severity(&m), "normal");
    }

    #[test]
    fn a_trip_level_counts_only_while_tripped() {
        let s = Scratch::new("watch-level");
        let st = path(&s, "");
        let m = path(&s, "w.yaml.paused");
        write(&s.0.join("w.yaml.paused"), "severity: low\n");
        write(&s.0.join("w.level"), "urgent\n");
        write(&s.0.join("w.state"), "OK\n");
        assert_eq!(trip_level(&m, &st), "low");
        write(&s.0.join("w.state"), "TRIP\n");
        assert_eq!(trip_level(&m, &st), "urgent");
        write(&s.0.join("w.level"), "loud\n");
        assert_eq!(trip_level(&m, &st), "low");
    }

    #[test]
    fn stale_past_three_intervals_and_never_without_a_lastrun() {
        let s = Scratch::new("watch-stale");
        let m = path(&s, "w.yaml");
        write(&s.0.join("w.yaml"), "interval: 1m\n");
        assert!(!is_stale(&m, "1000", 1180));
        assert!(is_stale(&m, "1000", 1181));
        assert!(!is_stale(&m, "", 99_999));
        assert!(!is_stale(&m, "12a", 99_999));
    }

    #[test]
    fn log_norm_and_the_red_key_take_out_what_varies() {
        let n = Sed::log_norm();
        assert_eq!(
            n.run("[12:00:01]  failed \"x y\" at /home/u/a.sh:12 sha deadbeef1 'q'  "),
            "failed \"Q\" at P:N sha H 'Q'"
        );
        assert_eq!(n.run("open ./rel/path/ and ~/x"), "open P and P");
        assert_eq!(
            n.run(
                "fleet-dispatch-kick: could not start queue item pelsa-lok-at-the-abundant-karp-p2"
            ),
            "fleet-dispatch-kick: could not start queue item S"
        );
        assert_eq!(
            n.run("row ar-9180 of have-bee-gone-for-snoopy-dewdrop on hp-victus: validate-ar-8622-27e53e17 failed"),
            "row S of S on hp-victus: S failed"
        );
        assert_eq!(
            n.run("at 2026-12-10T08:13 a1-b x-2 pod web-12"),
            "at N-N-NTN:N aN-b S pod S"
        );
        // Negative control (P3): two item slugs, one fault, one signature; a runner name stays.
        let slug = |s: &str| {
            n.run(&format!("fleet-dispatch-kick: could not start queue item {s} (exit 1): worktree: no free slot"))
        };
        assert_eq!(
            slug("have-bee-gone-for-snoopy-dewdrop-p8"),
            slug("pasted-content-id-4d39-abstract-p3")
        );
        assert_eq!(
            slug("ar-9015"),
            "fleet-dispatch-kick: could not start queue item S (exit N): worktree: no free slot"
        );
        let k = Sed::red_key();
        assert_eq!(
            k.run("[t] RED  b.service 12 failed "),
            "RED b.service N failed"
        );
        assert_eq!(
            k.run("RED soak on a1b2c3d run 48724962381 at 2026-12-10"),
            "RED soak on H run H at N-N-N"
        );
        assert_eq!(
            k.run("human_answered_per_day 2.6 (max 2)"),
            k.run("human_answered_per_day 3 (max 2)"),
            "a decimal and a whole number are one N (ar-12216)"
        );
    }

    #[test]
    fn red_lines_name_red_then_the_worst_status_rows_then_the_last_line() {
        let s = Scratch::new("watch-red");
        let p = path(&s, "w.out");
        let set = |body: &str| write(&s.0.join("w.out"), body);
        set("TRIP exit 1 (want 0)\nOK  a.yml: success\nRED b.yml: failure\nRED c.yml: failure\nOK  d: none\n");
        assert_eq!(red_lines(&p), ["RED b.yml: failure", "RED c.yml: failure"]);
        set("TRIP exit 2 (want 0)\nghost NO_CREDS probe=listed detail='not in rbw; gap: add-ghost-login'\naws EXPIRED probe=cmd detail='sso token expired'\nstripe OK probe=http\nollama-cloud LOW probe=http detail='timeout'\n");
        assert_eq!(
            red_lines(&p),
            ["aws EXPIRED probe=cmd"],
            "no gap row, no LOW row"
        );
        set("TRIP exit 1 (want 0)\nollama-cloud LOW probe=http detail='timeout'\nstripe OK probe=http\n");
        assert_eq!(red_lines(&p), ["ollama-cloud LOW probe=http"]);
        set("a LOW probe=1\nb LOW probe=2 detail=x\n");
        assert_eq!(
            red_lines(&p),
            ["a LOW probe=1", "b LOW probe=2"],
            "every row at the best rank"
        );
        set("TRIP exit 1 (want 0)\npod web-1 failed\n\n");
        assert_eq!(red_lines(&p), ["pod web-1 failed"]);
        assert!(red_lines("/no/such/file").is_empty());
    }

    #[test]
    fn a_quarantine_holds_while_open_and_covering_every_red() {
        let s = Scratch::new("watch-quarantine");
        let (q, st) = (path(&s, "q"), path(&s, "st"));
        write(&s.0.join("st/w.out"), "RED a.service 12 failed\n");
        assert!(!quarantined(&q, &st, "w", 100), "no record");
        write(&s.0.join("q/w.quarantine"), "200 owner 50 why\n");
        assert!(quarantine_open(&q, "w", 100));
        assert!(
            quarantined(&q, &st, "w", 100),
            "no covers covers whatever is red"
        );
        assert!(!quarantined(&q, &st, "w", 200), "past UNTIL");
        write(
            &s.0.join("q/w.quarantine.covers"),
            "[t] RED a.service 7 failed\n",
        );
        assert!(
            quarantined(&q, &st, "w", 100),
            "a new number is the same red"
        );
        write(
            &s.0.join("q/w.quarantine.covers"),
            "TRIP exit 1 (want 0)\nkpi 2.6 (max 2)\n",
        );
        write(
            &s.0.join("st/w.out"),
            "TRIP exit 1 (want 0)\nkpi 3 (max 2)\n",
        );
        assert!(
            uncovered(&q, &st, "w").is_empty(),
            "2.6 then 3 is the same red"
        );
        write(
            &s.0.join("q/w.quarantine.covers"),
            "[t] RED a.service 7 failed\n",
        );
        write(
            &s.0.join("st/w.out"),
            "RED a.service 1 failed\nRED b.service 1 failed\n",
        );
        assert_eq!(uncovered(&q, &st, "w"), ["RED b.service 1 failed"]);
        assert!(!quarantined(&q, &st, "w", 100));
        assert!(!quarantined("", &st, "w", 100), "no quarantine dir");
        write(&s.0.join("q/w.quarantine"), "");
        assert!(
            !quarantine_open(&q, "w", 100),
            "an ended quarantine is empty"
        );
    }

    // ar-11648: the 2026-12-23 full pause held the shepherd 4.4 days and fleet-bottleneck read TRIP on
    // its stale sampler with no fault; a reading that says a hold blinds it reads held, not red.
    #[test]
    fn a_source_a_hold_blinds_reads_held_with_no_quarantine() {
        let s = Scratch::new("watch-held");
        let (q, st) = (path(&s, "q"), path(&s, "st"));
        write(
            &s.0.join("st/w.out"),
            "TRIP exit 2 (want 0)\nbottleneck --check stalled: the newest session sample is older than 20 minutes\n",
        );
        assert!(!held(&st, "w"));
        assert!(
            !quarantined(&q, &st, "w", 100),
            "a stale source with no hold is red"
        );
        write(
            &s.0.join("st/w.out"),
            "TRIP exit 2 (want 0)\nsource held: held: runners since 2026-12-23T22:48 by human: full pause\npage: low\n",
        );
        assert!(held(&st, "w"));
        assert!(
            quarantined(&q, &st, "w", 100),
            "held, with no quarantine record"
        );
        assert!(
            quarantined("", &st, "w", 100),
            "held, with no quarantine dir"
        );
        write(
            &s.0.join("st/w.out"),
            "TRIP exit 1\nheld: runners\nsource held: \n",
        );
        assert!(
            !held(&st, "w"),
            "agent-hold's own held: line or an empty one is no hold on the source"
        );
        write(
            &s.0.join("st/w.out"),
            "TRIP exit 2\nsource held: held: runners since 2026-12-23T22:48\nRED queue 3 rows stuck\n",
        );
        assert!(
            !quarantined(&q, &st, "w", 100),
            "a red stage beside the held source is still red"
        );
    }
}
