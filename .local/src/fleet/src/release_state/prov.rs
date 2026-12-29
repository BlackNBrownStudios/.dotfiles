//! Provenance (docs/operations/release-state.md, Provenance): whether a tag, a Deployment or what a
//! channel serves came through the release flow. A project's line has two facts: the registry's
//! `releaseFrom` (where its line starts; absent, all of its history is legacy) and its cut workflow
//! in the release-cut lane's registry (`RELEASE_CUT_CONF`, `cut_workflow` on the project's own key,
//! else on its repo's), read here, never copied. A row with `tags_by: "owner"` has a dry-run cut
//! and the owner's lightweight tag names no tagger, so its line reads the lane's own record of a
//! passed cut instead (its cuts mark, `agentctl-release-cut` cut_state). The one home of the rule:
//! refresh and every other reader ask `release-state provenance`.

use super::scope::{self, Scope};
use super::tags;
use fleet_base::json::{str_or_null, Value};
use project_map::Registry;
use std::cell::OnceCell;
use std::path::Path;

/// When the line starts in time: the date of its oldest flow tag, `Never` while it has none.
#[derive(Clone, Copy)]
enum Start {
    /// No line (no releaseFrom), or no tag to date it by.
    Unknown,
    Never,
    At(f64),
}

/// One project's line facts, loaded once per call (`prov_load`).
pub struct Line {
    pub proj: String,
    pub from: String,
    core: String,
    pub cutter: String,
    /// The cut row's key when it says `tags_by: "owner"`: the name the lane's cuts marks carry.
    owner_key: String,
    /// Why every tag past the start but its own reads outside: no cut workflow to hold them to.
    pub note: String,
    scope: Option<Scope>,
    /// Every glob the project owns, resolved once per call: its release family and its build tags.
    owned: OnceCell<String>,
    start: OnceCell<Start>,
    /// The x.y.z of each version whose owner-tagged cut passed (`passed_cores`), read once per call.
    passed: OnceCell<Vec<String>>,
}

/// The x.y.z of every version of KEY whose cuts mark (`<dir>/cuts/KEY@VER`: sha, time, resends,
/// run id, state) records a passed owner-tagged cut: state `passed` (its ship row filed) or
/// `tagged` (the owner's tag seen). A missing dir or mark is no record.
fn passed_cores(dir: &Path, key: &str) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(dir.join("cuts")) else {
        return Vec::new();
    };
    let pre = format!("{key}@");
    rd.flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let ver = name.strip_prefix(&pre)?;
            let text = std::fs::read_to_string(e.path()).ok()?;
            let state = text.lines().next()?.split('\t').nth(4)?;
            let c = core(ver);
            (matches!(state, "passed" | "tagged") && !c.is_empty()).then_some(c)
        })
        .collect()
}

/// `_prov_core`: the x.y.z a version starts with, or "".
pub fn core(v: &str) -> String {
    let v = tags::tag_version(v);
    let b = v.as_bytes();
    let mut i = 0;
    for part in 0..3 {
        let s = i;
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        if i == s {
            return String::new();
        }
        if part < 2 {
            if b.get(i) != Some(&b'.') {
                return String::new();
            }
            i += 1;
        }
    }
    v[..i].to_string()
}

impl Line {
    pub fn load(reg: &Registry, proj: &str) -> Line {
        let from = scope::field(reg, proj, "releaseFrom");
        let repo = scope::repo_name(reg, proj);
        // The lane keys its rows by project (cut-bnb-studios.yml cuts bnb-studios in bnb-platform);
        // a game with no row of its own is cut by its repo's (unity-core-playground's cut.yml).
        let rows = scope::cut_rows();
        let (key, row) = [proj, repo.as_str()]
            .into_iter()
            .filter_map(|k| rows.get(k).map(|r| (k, r)))
            .find(|(_, r)| r.at("cut_workflow").truthy())
            .map_or(("", Value::Null), |(k, r)| (k, r.clone()));
        let cutter = if key.is_empty() {
            String::new()
        } else {
            row.at("cut_workflow").text()
        };
        let owner_key = if row.at("tags_by").as_str() == Some("owner") {
            key.to_string()
        } else {
            String::new()
        };
        let note = if !from.is_empty() && cutter.is_empty() {
            let keys = if repo == proj {
                repo.clone()
            } else {
                format!("{proj} or its repo {repo}")
            };
            format!("no cut_workflow for {keys} in {}", scope::cut_conf())
        } else {
            String::new()
        };
        Line {
            proj: proj.to_string(),
            core: core(&from),
            from,
            cutter,
            owner_key,
            note,
            scope: scope::tag_scope(reg, proj),
            owned: OnceCell::new(),
            start: OnceCell::new(),
            passed: OnceCell::new(),
        }
    }

    /// `provenance <p> <version> <tagger> [epoch]`: legacy when the project has no releaseFrom or
    /// the version is below it; flow when the version is releaseFrom's own x.y.z (the
    /// grandfathered start of the line, its game builds with it) or the cut workflow tagged it, or,
    /// on an owner-tagged line, the lane recorded a passed cut of its x.y.z; outside past the start and made some other way, or a value with no x.y.z once the line has
    /// started. Given the epoch such a value was recorded at, it is placed by that date instead:
    /// legacy before the line starts, outside after or with no tags to date the line by.
    pub fn of(&self, ver: &str, tagger: &str, epoch: &str) -> &'static str {
        if self.from.is_empty() || ver.is_empty() {
            return "legacy";
        }
        let c = core(ver);
        if c.is_empty() {
            if self.before_line(epoch) {
                "legacy"
            } else {
                "outside"
            }
        } else if !tags::version_ge(ver, &self.from) {
            "legacy"
        } else if c == self.core
            || (!self.cutter.is_empty() && tagger == self.cutter)
            || self.cut_passed(&c)
        {
            "flow"
        } else {
            "outside"
        }
    }

    /// `value_provenance <p> <value> [epoch]`: the provenance of a version some side reads, its
    /// tagger read from the project's own tag of that version. A pin, an image or a store reads
    /// `1.4.0` where the line tags `web-v1.4.0`, so the value is matched by version over the line's
    /// tags (release and build), then as a tag name, its `v` put back on a bare build value (only a
    /// build: a bare `1.4.0` would otherwise take another product's root `v1.4.0` in a monorepo).
    pub fn of_value(&self, value: &str, epoch: &str) -> &'static str {
        if self.from.is_empty() {
            return "legacy";
        }
        let mut who = String::new();
        if let (false, Some(s)) = (core(value).is_empty(), &self.scope) {
            let tag = tags::tag_for_version(&s.repo, &self.proj, value, self.owned_glob(s));
            let mut at = tags::tag_at(&s.repo, if tag.is_empty() { value } else { &tag });
            let build = fleet_base::ere::Ere::new(r"^[0-9]+\.[0-9]+\.[0-9]+-[A-Za-z0-9.]+$");
            if at.is_empty() && tag.is_empty() && build.is_match(value) {
                at = tags::tag_at(&s.repo, &format!("v{value}"));
            }
            who = tags::tagger(&at).to_string();
        }
        self.of(value, &who, epoch)
    }

    /// An owner-tagged line's cut of x.y.z `c` passed, by the lane's cuts marks.
    fn cut_passed(&self, c: &str) -> bool {
        !self.owner_key.is_empty()
            && self
                .passed
                .get_or_init(|| passed_cores(&scope::cut_state(), &self.owner_key))
                .iter()
                .any(|p| p == c)
    }

    /// Every glob the project owns: its release family and its build tags.
    fn owned_glob(&self, s: &Scope) -> &str {
        self.owned.get_or_init(|| {
            format!(
                "{} {}",
                tags::tag_glob(&s.repo, &self.proj, s.scoped, &s.glob),
                s.builds
            )
        })
    }

    /// `tag_provenance <p>`: every tag the project owns, newest first, one {tag, version, sha, at,
    /// tagger, provenance} each; None with no checkout.
    pub fn tags(&self) -> Option<Vec<Value>> {
        let s = self.scope.as_ref()?;
        let rows = tags::tags(&s.repo, &self.proj, s.scoped, self.owned_glob(s))
            .into_iter()
            .map(|t| {
                let sa = tags::tag_at(&s.repo, &t);
                let who = tags::tagger(&sa);
                Value::obj(vec![
                    ("tag", Value::Str(t.clone())),
                    ("version", Value::Str(tags::tag_version(&t).to_string())),
                    ("sha", str_or_null(tags::at_field(&sa, 0))),
                    ("at", epoch_value(tags::at_field(&sa, 1))),
                    ("tagger", str_or_null(who)),
                    ("provenance", Value::Str(self.of(&t, who, "").into())),
                ])
            })
            .collect();
        Some(rows)
    }

    /// `line_start`: when the line starts in time, read from the tags once per call (only [`of`]
    /// asks, past its no-releaseFrom return).
    fn start(&self) -> Start {
        *self.start.get_or_init(|| {
            let rows = self.tags().unwrap_or_default();
            if rows.is_empty() {
                return Start::Unknown;
            }
            rows.iter()
                .filter(|r| r.at("provenance").as_str() == Some("flow"))
                .filter_map(|r| r.at("at").as_f64())
                .reduce(f64::min)
                .map_or(Start::Never, Start::At)
        })
    }

    /// `_before_line`: the epoch falls before the line starts, or the line has no flow tag yet;
    /// false with no epoch or no tags to date the line by.
    fn before_line(&self, epoch: &str) -> bool {
        if epoch.is_empty() || !epoch.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        match self.start() {
            Start::Never => true,
            Start::At(s) => epoch.parse::<f64>().is_ok_and(|e| e < s),
            Start::Unknown => false,
        }
    }

    /// `{from, cutter, note}`: the line's facts for a reader that shows them (refresh's history).
    pub fn facts(&self) -> Value {
        Value::obj(vec![
            ("from", str_or_null(&self.from)),
            ("cutter", str_or_null(&self.cutter)),
            ("note", str_or_null(&self.note)),
        ])
    }
}

/// jq's `$x // "" | tonumber? // null` on an epoch field.
pub fn epoch_value(s: &str) -> Value {
    fleet_base::json::tonumber(s).unwrap_or(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_is_the_leading_x_y_z() {
        assert_eq!(core("v1.2.3"), "1.2.3");
        assert_eq!(core("web-v1.2.3-rc1"), "1.2.3");
        assert_eq!(core("0.5.3-dodginballs5"), "0.5.3");
        // NEGATIVE CONTROL: two parts, a sha or a word have none
        assert_eq!(core("v1.2"), "");
        assert_eq!(core("abc1234"), "");
        assert_eq!(core("latest"), "");
    }

    /// An owner-tagged line: releaseFrom v1.21.1, cut by cut-pmp.yml, the owner tags.
    fn owner_line(state: &Path) -> Line {
        let l = Line {
            proj: "pmp".into(),
            from: "v1.21.1".into(),
            core: "1.21.1".into(),
            cutter: "cut-pmp.yml".into(),
            owner_key: "pmp".into(),
            note: String::new(),
            scope: None,
            owned: OnceCell::new(),
            start: OnceCell::new(),
            passed: OnceCell::new(),
        };
        let _ = l.passed.set(passed_cores(state, "pmp"));
        l
    }

    fn state_dir(tag: &str, marks: &[(&str, &str)]) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("prov-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("cuts")).unwrap();
        for (name, body) in marks {
            std::fs::write(d.join("cuts").join(name), body).unwrap();
        }
        d
    }

    #[test]
    fn an_owner_tagged_tag_reads_flow_once_the_lane_recorded_its_passed_cut() {
        let d = state_dir(
            "owner",
            &[
                ("pmp@v1.21.2", "sha\t2026-12-29T22:11\t0\t77\tpassed\n"),
                ("pmp@v1.21.3", "sha\t2026-12-30T22:11\t0\t78\ttagged\n"),
                // NEGATIVE CONTROL: dispatched but never passed, and another project's passed cut.
                ("pmp@v1.21.4", "sha\t2026-12-31T22:11\t0\t79\n"),
                ("other@v1.21.5", "sha\t2026-12-31T22:11\t0\t80\tpassed\n"),
            ],
        );
        let l = owner_line(&d);
        // The owner's lightweight tag names no tagger.
        assert_eq!(l.of("pmp-v1.21.2", "", ""), "flow");
        assert_eq!(l.of("pmp-v1.21.3", "", ""), "flow");
        assert_eq!(l.of("v1.21.1", "", ""), "flow");
        assert_eq!(l.of("pmp-v1.21.4", "", ""), "outside");
        assert_eq!(l.of("pmp-v1.21.5", "", ""), "outside");
        assert_eq!(l.of("pmp-v1.21.9", "", ""), "outside");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_passed_cut_record_counts_only_on_an_owner_tagged_line() {
        let d = state_dir("keyless", &[("pmp@v1.21.2", "sha\tt\t0\t77\tpassed\n")]);
        let mut l = owner_line(&d);
        l.owner_key = String::new();
        // NEGATIVE CONTROL: a line whose cut workflow tags reads its record as nothing.
        assert_eq!(l.of("pmp-v1.21.2", "", ""), "outside");
        assert_eq!(l.of("pmp-v1.21.2", "cut-pmp.yml", ""), "flow");
        // No state dir at all is no record.
        assert!(passed_cores(&d.join("missing"), "pmp").is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }
}
