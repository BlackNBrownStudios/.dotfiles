//! Checks over runtime keys, anchors, the exporter feed and the Gatus groups.

use super::*;

/// A project the release-cut lane cuts has a line, so it needs a `releaseFrom`: with none every tag
/// its workflow cuts reads legacy (bnb-studios, black-dev, portfolio, binks and trader, ar-11678).
pub(super) fn cut_lane(c: &Ctx, r: &mut Report) {
    let conf = scope::cut_conf();
    let Ok(text) = std::fs::read_to_string(&conf) else {
        return r.skip(format!("no release-cut registry at {conf}; cannot check that each cut project has a releaseFrom"));
    };
    let Some(rows) = json::parse(&text).filter(|v| v.kind() == "object") else {
        return r.fail(format!("the release-cut registry {conf} is not a JSON object; cannot check that each cut project has a releaseFrom"));
    };
    let missing: Vec<String> = rows
        .entries()
        .iter()
        .filter(|(k, v)| !k.starts_with('_') && v.kind() == "object" && !v.at("cut_workflow").is_null())
        .filter(|(k, _)| c.tracker(k).at("releaseFrom").is_null())
        .map(|(k, v)| format!("trackers.{k} has no releaseFrom, yet {} cuts it (release-cut): every tag it cuts reads legacy; set the version of its first cut tag", v.at("cut_workflow").text()))
        .collect();
    if r.fails(missing) == 0 {
        r.pass("every project the release-cut lane cuts has a releaseFrom");
    }
}

/// One owner per tag, on the tags that exist: a tag two projects of one repo list (their release
/// globs or buildTags) is claimed by both histories and version rolls. A repo-only key (no lab, no
/// targets) has no version anyone reads, so only the others count.
pub(super) fn tag_owners(c: &Ctx, r: &mut Report) {
    let repos: Vec<&str> = c.trackers().map(|(k, t)| repo_of(k, t)).collect();
    let shared = |repo: &str| repos.iter().filter(|x| **x == repo).count() > 1;
    let mut owners: BTreeMap<(String, String), Vec<&str>> = BTreeMap::new();
    for (p, _) in c.trackers().filter(|(k, t)| {
        shared(repo_of(k, t)) && (t.at("lab").truthy() || t.at("targets").truthy())
    }) {
        let Some(s) = scope::tag_scope(&c.reg, p) else {
            continue;
        };
        let g = tags::tag_glob(&s.repo, p, s.scoped, &s.glob);
        let mut mine: BTreeSet<String> = BTreeSet::new();
        for glob in [g, s.builds.clone()].iter().filter(|g| !g.is_empty()) {
            mine.extend(tags::tags(&s.repo, p, s.scoped, glob));
        }
        for tag in mine {
            owners.entry((s.repo.clone(), tag)).or_default().push(p);
        }
    }
    for ((repo, tag), who) in owners.iter().filter(|(_, w)| w.len() > 1) {
        r.fail(format!(
            "tag {tag} in {repo} is listed by {}: one tag, one project (tagGlob, buildTags)",
            who.join(" and ")
        ));
    }
}

/// An app with a prod web target has a Gatus group named for its key: the app status page reads
/// that group, so without one it reads `no check` everywhere. A game's server is UDP and sleeps
/// until played, so it needs none. The groups are read from the live Gatus under CC_GATUS_URL; an
/// answer that is not its check list (down, a login page) is a SKIP.
pub(super) fn gatus(c: &Ctx, r: &mut Report) {
    let apps: BTreeSet<&str> = c
        .targets()
        .filter(|(k, e)| {
            c.tracker(k).at("type").as_str() == Some("app")
                && e.at("channel").as_str() == Some("prod")
        })
        .filter(|(_, e)| !e.at("live").or("k8s", e.at("live").at("health")).is_null())
        .map(|(k, _)| k)
        .collect();
    let url = fleet_base::env_set("CC_GATUS_URL")
        .or_else(gatus_env)
        .unwrap_or_default();
    if apps.is_empty() {
        return r.skip("no app has a prod web target; no Gatus group to check");
    }
    if url.is_empty() {
        return r.skip("CC_GATUS_URL is not set (env or ~/.config/command-center/env); cannot check app Gatus groups");
    }
    let q = format!("{url}/api/v1/endpoints/statuses?pageSize=1");
    let (rc, out) = fleet_base::code_and_out(
        Command::new("curl")
            .args(["-fsS", "--max-time", "10", &q])
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    );
    let groups: BTreeSet<String> = json::parse(&out)
        .iter()
        .flat_map(|v| v.items())
        .filter_map(|e| e.at("group").as_str().map(String::from))
        .collect();
    if rc != 0 || groups.is_empty() {
        return r.skip(format!(
            "Gatus at {url} did not answer with its checks; cannot check app Gatus groups"
        ));
    }
    let mut missing = 0;
    for app in apps.iter().filter(|a| !groups.contains(**a)) {
        r.warn(format!("app \"{app}\" has a prod web target but no Gatus check in group \"{app}\"; its status page reads \"no check\" (add one in home-config apps/gatus/config.yaml)"));
        missing += 1;
    }
    if missing == 0 {
        r.pass(format!(
            "every app with a prod web target has a Gatus group ({} apps)",
            apps.len()
        ));
    }
}

/// CC_GATUS_URL from ~/.config/command-center/env, its last assignment, quotes dropped.
pub(super) fn gatus_env() -> Option<String> {
    let text = std::fs::read_to_string(format!(
        "{}/.config/command-center/env",
        fleet_base::var("HOME")
    ))
    .ok()?;
    let line = text
        .lines()
        .filter_map(|l| {
            l.strip_prefix("export ")
                .unwrap_or(l)
                .strip_prefix("CC_GATUS_URL=")
        })
        .next_back()?;
    Some(line.replace(['"', '\''], ""))
}

/// Check 5: plans, lessons, sessions and the rest are filed per project; a key the registry does not
/// know is state nothing reads (a lesson no preflight injects). A leading `_` marks a key that is
/// deliberately no project (_unscoped, _runner, _archive).
pub(super) fn runtime_keys(c: &Ctx, r: &mut Report) {
    let d = c.agent.display();
    if !c.agent.is_dir() {
        return r.skip(format!("no {d}; cannot check runtime keys"));
    }
    let mut keys: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for kind in KINDS {
        for e in dir_entries(&c.agent.join(kind)) {
            let name = file_name(&e);
            let name = if e.is_dir() {
                name
            } else if let Some(n) = name.strip_suffix(".md") {
                n.strip_suffix(".decisions").unwrap_or(n).to_string()
            } else {
                continue;
            };
            if !name.starts_with('_') && name != "README" {
                keys.entry(name).or_default().push(kind);
            }
        }
    }
    let mut bad = 0;
    for (name, kinds) in keys.iter_mut().filter(|(n, _)| !c.is_known(n)) {
        kinds.sort();
        let kinds = kinds.join(" ");
        bad += 1;
        match c.reg.lookup(name) {
            Some(key) => r.fail(format!("runtime key \"{name}\" ({kinds}) under {d} is another spelling of {key}; readers look under {key}, so move its files there")),
            None => r.fail(format!("runtime key \"{name}\" ({kinds}) under {d} names no registered project: register its repo in paths, or move it into that store's own _archive/")),
        }
    }
    if keys.is_empty() {
        r.skip(format!("no keys under {d} to check"));
    } else if bad == 0 {
        r.pass(format!(
            "all {} runtime keys under {d} are registered projects",
            keys.len()
        ));
    }
}

/// Check 5b: every listed project but a pathless one (no session reads its anchor) has an anchor,
/// within budget. The budget counts what is injected: the decisions log is swapped for a pointer.
pub(super) fn anchors(c: &Ctx, r: &mut Report) {
    let dir = c.agent.join("anchors");
    if !dir.is_dir() {
        return r.skip(format!("no {}; cannot check anchors", dir.display()));
    }
    let keys: Vec<&String> = c
        .listed
        .iter()
        .filter(|k| c.reg.pathless_repo(k).is_none())
        .collect();
    let mut bad = 0;
    for name in &keys {
        let Ok(text) = std::fs::read(dir.join(format!("{name}.md"))) else {
            r.fail(format!(
                "project \"{name}\" has no anchor (`sessions anchor {name}` scaffolds one)"
            ));
            bad += 1;
            continue;
        };
        let (injected, facts) = anchor_bytes(&text);
        if injected > ANCHOR_MAX {
            r.fail(format!("anchor {name} injects {injected} bytes, over the {ANCHOR_MAX} budget (move history to lessons or a dated session note)"));
        } else if facts > FACTS_MAX {
            r.fail(format!(
                "anchor {name} has {facts} bytes of key facts, over the {FACTS_MAX} budget"
            ));
        } else {
            continue;
        }
        bad += 1;
    }
    if bad == 0 {
        r.pass(format!("all {} projects have an anchor inside the budget ({ANCHOR_MAX} B injected, {FACTS_MAX} B key facts)", keys.len()));
    }
}

/// An anchor's injected bytes (all but its `## Decisions log` section) and its `## Key URLs`
/// section's bytes, each line counted with its newline.
pub(super) fn anchor_bytes(text: &[u8]) -> (usize, usize) {
    let (mut sec, mut injected, mut facts): (&[u8], usize, usize) = (b"", 0, 0);
    for line in text
        .strip_suffix(b"\n")
        .unwrap_or(text)
        .split(|b| *b == b'\n')
    {
        if let Some(h) = line.strip_prefix(b"## ") {
            sec = h;
        }
        injected += if sec.starts_with(b"Decisions log") {
            0
        } else {
            line.len() + 1
        };
        facts += if sec.starts_with(b"Key URLs") {
            line.len() + 1
        } else {
            0
        };
    }
    (injected, facts)
}

/// Check 7c: the PR store reads Forgejo PRs only for the exporter feed's `forgejo_repos`, a copy of
/// the map's Forgejo slugs in home-config the in-cluster exporter keeps; a slug it lacks stalls
/// agentctl-session-outcomes (tilecast, 2026-11-18). Read as schedules-sync last cached it.
pub(super) fn forgejo(c: &Ctx, r: &mut Report) {
    let mapped: BTreeSet<String> = c
        .trackers()
        .filter_map(|(_, t)| t.at("forgejo").as_str().map(str::to_lowercase))
        .collect();
    let ledger = fleet_base::env_set("SCHEDULES_RUNS_LEDGER").map_or_else(
        || agent_core::paths::state_home().join("ci/runs.jsonl"),
        PathBuf::from,
    );
    let sync = ledger.parent().unwrap_or(Path::new("")).join("sync.json");
    if mapped.is_empty() {
        return r.skip("the map names no Forgejo repo; no exporter list to check");
    }
    let feed = std::fs::read_to_string(&sync)
        .ok()
        .and_then(|t| json::parse(&t));
    let fed: Option<BTreeSet<String>> = feed
        .as_ref()
        .map(|f| f.at("exporter").at("forgejo_repos"))
        .filter(|v| v.kind() == "array" && !v.items().is_empty())
        .map(|v| v.items().iter().map(|s| s.text().to_lowercase()).collect());
    let Some(fed) = fed else {
        return r.skip(format!("no exporter feed with forgejo_repos in {} (schedules-sync has not synced); cannot check the Forgejo repo list", sync.display()));
    };
    let missing: Vec<String> = mapped
        .iter()
        .filter(|m| !fed.contains(*m))
        .map(|m| format!("the map lists Forgejo repo {m} but the exporter feed's forgejo_repos lacks it (add it to FORGEJO_REPOS in home-config apps/github-runner-exporter/deployment.yaml)"))
        .collect();
    if r.fails(missing) == 0 {
        r.pass(format!(
            "the exporter feed lists all {} Forgejo repos the map names",
            mapped.len()
        ));
    }
}
