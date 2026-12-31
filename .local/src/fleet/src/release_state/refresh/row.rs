//! One snapshot row: a target's pin, what it serves live, its deploys and telemetry, and the
//! status and provenance that follow from them.

use super::{deploys, live, pin, txt, Run};
use crate::release_state::{facts, scope, tags};
use fleet_base::json::{str_or_null, text, Value};

/// The facts the status reads, each as `jq -r '.x // empty'` prints it.
#[derive(Default)]
struct Sides {
    implicit: bool,
    pv: String,
    psrc: String,
    pb: String,
    lv: String,
    lver: String,
    lsrc: String,
    lb: String,
    lsha: bool,
}

/// The row's status. `sha_is_tag` is asked only when live names a sha and nothing before decided.
fn status(s: &Sides, sha_is_tag: impl FnOnce() -> bool) -> &'static str {
    let (pv, lv) = (s.pv.as_str(), s.lv.as_str());
    if pv.is_empty() && s.implicit {
        return "unreleased";
    }
    // A store channel no upload has been recorded for, with live known, or one moved by hand whose
    // live is known or not probed: there is nothing to hold live to.
    if pv.is_empty()
        && ((s.psrc == "none" && !lv.is_empty())
            || (s.psrc == "manual" && (!lv.is_empty() || s.lsrc == "none")))
    {
        return "released";
    }
    if pv.is_empty() || (s.lsrc != "none" && lv.is_empty()) {
        return "unknown";
    }
    if pv == "latest" || lv == "latest" {
        return "floating";
    }
    if s.lsrc == "none" {
        return "released";
    }
    // The upload recorded the store's build number and the store reports one (TestFlight, Play,
    // Steam's BuildID): the build decides, since two builds of one version are two deploys and the
    // version alone would call the older one live.
    if !s.pb.is_empty() && !s.lb.is_empty() {
        return if s.pb == s.lb { "ok" } else { "drift" };
    }
    if pv == lv || (s.lsha && sha_is_tag()) {
        return "ok";
    }
    let semver = fleet_base::ere::Ere::new("[0-9]+\\.[0-9]+\\.[0-9]+");
    if !s.lver.is_empty() && semver.each(pv).first().is_some_and(|m| *m == s.lver) {
        return "ok";
    }
    "drift"
}

/// Whether the commit live serves is the pinned tag's (either sha a prefix of the other).
fn sha_is_tag(run: &Run, proj: &str, t: &Value, sha: &str, tag: &str) -> bool {
    let repo = match txt(t.dig(&["pinned", "repo"])) {
        r if r.is_empty() => run.reg.repo_name(proj).to_string(),
        r => r,
    };
    let dir = scope::repo_path(&run.reg, &repo);
    if dir.is_empty() {
        return false;
    }
    let (ok, tsha) = tags::git(
        &dir,
        &["rev-parse", "-q", "--verify", &format!("{tag}^{{commit}}")],
    );
    let tsha = tsha.trim_end_matches('\n');
    ok && (tsha.starts_with(sha) || sha.starts_with(tsha))
}

/// When a drift started: the previous snapshot's for the same drift, else now. A build-decided
/// drift is a new one when either build moves, though the versions do not.
fn drift_since(prev: &Value, id: &str, s: &Sides, now: i64) -> Value {
    let build = |v: &Value| match v {
        Value::Null | Value::Bool(false) => String::new(),
        v => v.text(),
    };
    prev.at("rows")
        .items()
        .iter()
        .find(|r| {
            r.at("id").as_str() == Some(id)
                && r.at("status").as_str() == Some("drift")
                && r.dig(&["pinned", "value"]).as_str() == Some(s.pv.as_str())
                && r.dig(&["live", "value"]).as_str() == Some(s.lv.as_str())
                && build(r.dig(&["pinned", "build"])) == s.pb
                && build(r.dig(&["live", "build"])) == s.lb
        })
        .map(|r| r.at("drift_since"))
        .filter(|d| d.truthy())
        .and_then(|d| fleet_base::json::tonumber(&d.text()))
        .unwrap_or(Value::Num(now as f64))
}

/// The stronger of a row's two sides: outside, then flow, then legacy.
fn strongest(sides: [&Value; 2]) -> Value {
    let words: Vec<&str> = sides.iter().filter_map(|v| v.as_str()).collect();
    ["outside", "flow", "legacy"]
        .into_iter()
        .find(|w| words.contains(w))
        .map_or(Value::Null, text)
}

/// One snapshot row of target `t` of `proj`, whose newest shipped tag is `tag`.
pub fn row(run: &Run, proj: &str, t: &Value, prev: &Value, tag: &str) -> Value {
    let id = t.at("id").text();
    let d = deploys::deploys(run, proj, t);
    let mut p = pin::pinned(run, proj, t, &d, tag);
    let mut l = live::live(t, &run.creds);
    let tel = facts::telemetry(t);
    let now = fleet_base::clock::now();
    let s = Sides {
        implicit: txt(t.at("implicit")) == "true",
        pv: txt(p.at("value")),
        psrc: txt(p.at("source")),
        pb: txt(p.at("build")),
        lv: txt(l.at("value")),
        lver: txt(l.at("version")),
        lsrc: txt(l.at("source")),
        lb: txt(l.at("build")),
        lsha: !txt(l.at("sha")).is_empty(),
    };
    let st = status(&s, || sha_is_tag(run, proj, t, &s.lv, &s.pv));
    let since = if st == "drift" {
        drift_since(prev, &id, &s, now)
    } else {
        Value::Null
    };
    // What live serves came through the flow when it is the pin the flow recorded (status ok), so
    // it takes the pin's provenance, which on a store channel holds the Deployment's creator. A
    // store channel serving anything else is outside: no flow upload records it. Elsewhere live's
    // own version decides. A version before the line starts is legacy whatever the side.
    let mut lp = String::new();
    if !s.lv.is_empty() {
        let pp = txt(p.at("provenance"));
        let v = if s.lver.is_empty() { &s.lv } else { &s.lver };
        lp = run.prov_value(proj, v, "").to_string();
        if lp != "legacy" {
            if st == "ok" && !pp.is_empty() {
                lp = pp;
            } else if txt(t.dig(&["pinned", "deployed"])) == "true" {
                lp = "outside".into();
            }
        }
        // A channel moved by hand records no pin, so the pin is what live shows.
        if s.psrc == "manual" {
            p.put("provenance", text(&lp));
        }
    }
    l.put("provenance", str_or_null(&lp));
    let or = |k: &str, d: Value| match t.at(k) {
        v if v.truthy() => v.clone(),
        _ => d,
    };
    let provenance = strongest([l.at("provenance"), p.at("provenance")]);
    Value::obj(vec![
        ("project", text(proj)),
        ("id", t.at("id").clone()),
        ("channel", or("channel", text("release"))),
        ("where", or("where", Value::Null)),
        ("implicit", or("implicit", Value::Bool(false))),
        ("tag", str_or_null(tag)),
        ("pinned", p),
        ("live", l),
        ("deploys", d),
        ("status", text(st)),
        ("provenance", provenance),
        ("drift_since", since),
        ("telemetry", tel),
        ("deps", or("deps", Value::Arr(vec![]))),
        ("probed_at", Value::Num(now as f64)),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sides(pv: &str, lv: &str, lsrc: &str) -> Sides {
        Sides {
            pv: pv.into(),
            lv: lv.into(),
            lsrc: lsrc.into(),
            psrc: "branch".into(),
            ..Sides::default()
        }
    }

    #[test]
    fn the_status_ladder_reads_as_the_bash_did() {
        let never = || panic!("sha_is_tag asked");
        let implicit = Sides {
            implicit: true,
            ..sides("", "", "none")
        };
        assert_eq!(status(&implicit, never), "unreleased");
        let unrecorded = Sides {
            psrc: "none".into(),
            ..sides("", "1.0.0", "play")
        };
        assert_eq!(status(&unrecorded, never), "released");
        assert_eq!(status(&sides("v1", "", "k8s"), never), "unknown");
        assert_eq!(status(&sides("latest", "v1", "k8s"), never), "floating");
        assert_eq!(status(&sides("v1", "", "none"), never), "released");
        let builds = Sides {
            pb: "41".into(),
            lb: "42".into(),
            ..sides("v1", "v1", "play")
        };
        assert_eq!(
            status(&builds, never),
            "drift",
            "the build decides over the version"
        );
        assert_eq!(status(&sides("v1", "v1", "k8s"), never), "ok");
        let by_sha = Sides {
            lsha: true,
            ..sides("v1", "abc", "health")
        };
        assert_eq!(status(&by_sha, || true), "ok");
        let by_version = Sides {
            lver: "1.2.3".into(),
            ..sides("app-v1.2.3", "1.2.3 (9)", "play")
        };
        assert_eq!(status(&by_version, never), "ok");
        // NEGATIVE CONTROL: a version that differs is drift
        let other = Sides {
            lver: "1.2.4".into(),
            ..sides("app-v1.2.3", "1.2.4 (9)", "play")
        };
        assert_eq!(status(&other, never), "drift");
    }

    #[test]
    fn a_drift_keeps_its_start_only_while_nothing_moved() {
        let prev = fleet_base::json::parse(
            r#"{"rows":[{"id":"t","status":"drift","pinned":{"value":"v2","build":41},"live":{"value":"v1"},"drift_since":100}]}"#,
        )
        .unwrap();
        let s = Sides {
            pb: "41".into(),
            ..sides("v2", "v1", "k8s")
        };
        assert_eq!(drift_since(&prev, "t", &s, 500), Value::Num(100.0));
        let moved = Sides {
            pb: "42".into(),
            ..sides("v2", "v1", "k8s")
        };
        assert_eq!(drift_since(&prev, "t", &moved, 500), Value::Num(500.0));
    }

    #[test]
    fn the_row_is_its_strongest_side() {
        assert_eq!(strongest([&text("legacy"), &text("flow")]), text("flow"));
        assert_eq!(
            strongest([&text("flow"), &text("outside")]),
            text("outside")
        );
        assert_eq!(strongest([&Value::Null, &Value::Null]), Value::Null);
    }
}
