//! Provenance (docs/operations/release-state.md, Provenance): whether a tag, a Deployment or what a
//! channel serves came through the release flow. A project's line has two facts: the registry's
//! `releaseFrom` (where its line starts; absent, all of its history is legacy) and its repo's cut
//! workflow in the release-cut lane's registry (`RELEASE_CUT_CONF`, `cut_workflow` per repo key),
//! read here, never copied. The one home of the rule: refresh, release-legacy-archive and every
//! other reader ask `release-state provenance`.

use super::scope::{self, Scope};
use super::tags;
use crate::json::Value;
use project_map::Registry;
use std::cell::OnceCell;

/// When the line starts in time: the date of its oldest flow tag, `Never` while it has none.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Start {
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
    /// Why every tag past the start but its own reads outside: no cut workflow to hold them to.
    pub note: String,
    scope: Option<Scope>,
    start: OnceCell<Start>,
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

/// The release-cut lane's registry: `$RELEASE_CUT_CONF`, else `~/.config/release-cut/projects.json`.
fn cut_conf() -> String {
    match crate::var("RELEASE_CUT_CONF") {
        c if !c.is_empty() => c,
        _ => format!("{}/.config/release-cut/projects.json", crate::var("HOME")),
    }
}

impl Line {
    pub fn load(reg: &Registry, proj: &str) -> Line {
        let from = scope::field(reg, proj, "releaseFrom");
        let repo = scope::repo_name(reg, proj);
        let conf = cut_conf();
        let cutter = std::fs::read_to_string(&conf)
            .ok()
            .and_then(|t| crate::json::parse(&t))
            .map(|c| match c.get(&repo).map(|r| r.at("cut_workflow")) {
                Some(w) if w.truthy() => w.text(),
                _ => String::new(),
            })
            .unwrap_or_default();
        let note = if !from.is_empty() && cutter.is_empty() {
            format!("no cut_workflow for {repo} in {conf}")
        } else {
            String::new()
        };
        Line {
            proj: proj.to_string(),
            core: core(&from),
            from,
            cutter,
            note,
            scope: scope::tag_scope(reg, proj),
            start: OnceCell::new(),
        }
    }

    /// `provenance <p> <version> <tagger> [epoch]`: legacy when the project has no releaseFrom or
    /// the version is below it; flow when the version is releaseFrom's own x.y.z (the
    /// grandfathered start of the line, its game builds with it) or the cut workflow tagged it;
    /// outside past the start and made some other way, or a value with no x.y.z once the line has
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
        } else if c == self.core || (!self.cutter.is_empty() && tagger == self.cutter) {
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
            let mut tag = tags::tag_for_version(&s.repo, &self.proj, value, &self.owned_glob(s));
            if tag.is_empty() {
                tag = value.to_string();
                let build = crate::ere::Ere::new(r"^[0-9]+\.[0-9]+\.[0-9]+-[A-Za-z0-9.]+$");
                if tags::tag_at(&s.repo, &tag).is_empty() && build.is_match(&tag) {
                    tag = format!("v{tag}");
                }
            }
            who = tags::tagger(&tags::tag_at(&s.repo, &tag)).to_string();
        }
        self.of(value, &who, epoch)
    }

    /// Every glob the project owns: its release family and its build tags.
    fn owned_glob(&self, s: &Scope) -> String {
        format!(
            "{} {}",
            tags::tag_glob(&s.repo, &self.proj, s.scoped, &s.glob),
            s.builds
        )
    }

    /// `tag_provenance <p>`: every tag the project owns, newest first, one {tag, version, sha, at,
    /// tagger, provenance} each; None with no checkout.
    pub fn tags(&self) -> Option<Vec<Value>> {
        let s = self.scope.as_ref()?;
        let rows = tags::tags(&s.repo, &self.proj, s.scoped, &self.owned_glob(s))
            .into_iter()
            .map(|t| {
                let sa = tags::tag_at(&s.repo, &t);
                let who = tags::tagger(&sa);
                let f: Vec<&str> = if sa.is_empty() {
                    Vec::new()
                } else {
                    sa.split(' ').collect()
                };
                Value::obj(vec![
                    ("tag", Value::Str(t.clone())),
                    ("version", Value::Str(tags::tag_version(&t).to_string())),
                    (
                        "sha",
                        f.first().map_or(Value::Null, |x| Value::Str(x.to_string())),
                    ),
                    ("at", epoch_value(f.get(1).copied().unwrap_or_default())),
                    (
                        "tagger",
                        if who.is_empty() {
                            Value::Null
                        } else {
                            Value::Str(who.to_string())
                        },
                    ),
                    ("provenance", Value::Str(self.of(&t, who, "").into())),
                ])
            })
            .collect();
        Some(rows)
    }

    /// `line_start`: when the line starts in time, read from the tags once per call.
    pub fn start(&self) -> Start {
        *self.start.get_or_init(|| {
            if self.from.is_empty() {
                return Start::Unknown;
            }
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
        let opt = |s: &str| {
            if s.is_empty() {
                Value::Null
            } else {
                Value::Str(s.to_string())
            }
        };
        Value::obj(vec![
            ("from", opt(&self.from)),
            ("cutter", opt(&self.cutter)),
            ("note", opt(&self.note)),
        ])
    }
}

/// jq's `$x // "" | tonumber? // null` on an epoch field.
pub fn epoch_value(s: &str) -> Value {
    crate::json::tonumber(s).unwrap_or(Value::Null)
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
}
