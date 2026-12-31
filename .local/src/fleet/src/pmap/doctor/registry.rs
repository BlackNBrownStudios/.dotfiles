//! Checks over the trackers: relations, names, codes, targets and release fields.

use super::*;

/// Checks 1, 3, 3b, 3c: a `path` has a `repo` (the resolver maps a directory only through the
/// pair); a `repo` names a project (the lab join rides on it); a `board` names a project with a
/// lab and a code (agent-queue files a no-sheet repo's rows there); a `client` names a `clients`
/// profile (a typo'd one hides a work project on every machine).
pub(super) fn relations(c: &Ctx, r: &mut Report) {
    path_repos(c, r);
    repo_relations(c, r);
    board_relations(c, r);
    client_relations(c, r);
}

/// Check 1: every tracker with a `path` has a `repo`.
pub(super) fn path_repos(c: &Ctx, r: &mut Report) {
    let paths: Vec<_> = c
        .trackers()
        .filter(|(_, t)| t.at("path").truthy())
        .collect();
    for (k, t) in &paths {
        if !nonempty(t.at("repo")) {
            r.fail(format!(
                "trackers.{k} has path \"{}\" but no repo, so no directory resolves to it",
                t.at("path").text()
            ));
        }
    }
    count_line(
        r,
        paths.len(),
        "all {} app paths have a repo",
        "no app paths to check",
    );
}

/// Check 3: every `repo` names a registered project.
pub(super) fn repo_relations(c: &Ctx, r: &mut Report) {
    let repos: Vec<_> = c
        .trackers()
        .filter(|(_, t)| !t.at("repo").is_null())
        .collect();
    for (k, t) in &repos {
        let repo = t.at("repo").text();
        if !c.is_known(&repo) {
            r.fail(format!(
                "trackers.{k} has repo \"{repo}\", which names no registered project"
            ));
        }
    }
    count_line(
        r,
        repos.len(),
        "all {} repo relations resolve",
        "no repo relations to check",
    );
}

/// Check 3b: every `board` names a project with a lab and a code.
pub(super) fn board_relations(c: &Ctx, r: &mut Report) {
    let boards: Vec<_> = c
        .trackers()
        .filter(|(_, t)| !t.at("board").is_null())
        .collect();
    for (k, t) in &boards {
        let b = t.at("board");
        let sheet = b.as_str().map(|b| c.tracker(b));
        if !sheet.is_some_and(|s| nonempty(s.at("lab")) && nonempty(s.at("code"))) {
            r.fail(format!(
                "trackers.{k} has board \"{}\", which names no project with a lab and a code",
                b.text()
            ));
        }
    }
    count_line(
        r,
        boards.len(),
        "all {} board relations name a sheet",
        "no board relations to check",
    );
}

/// Check 3c: every `client` names a `clients` profile.
pub(super) fn client_relations(c: &Ctx, r: &mut Report) {
    let clients: Vec<_> = c
        .trackers()
        .filter(|(_, t)| !t.at("client").is_null())
        .collect();
    let mut bad = 0;
    for (k, t) in &clients {
        let cl = t.at("client");
        if !cl
            .as_str()
            .is_some_and(|n| nonempty(c.map.at("clients").at(n).at("profile")))
        {
            r.fail(format!(
                "trackers.{k} has client \"{}\", which clients does not define with a profile",
                cl.text()
            ));
            bad += 1;
        }
    }
    if bad == 0 {
        count_line(
            r,
            clients.len(),
            "all {} tracker clients name a clients profile",
            "no tracker clients to check",
        );
    }
}

/// Check 4: `names` is a list of names, each forge slug is owner/repo, and no spelling of the name
/// index is claimed by two keys: the index order would pick one and the other silently loses its rows.
pub(super) fn names(c: &Ctx, r: &mut Report) {
    for (k, t) in c.trackers() {
        let n = t.at("names");
        if !n.is_null()
            && (n.kind() != "array"
                || n.items()
                    .iter()
                    .any(|s| s.as_str().is_none_or(|s| s.is_empty())))
        {
            r.fail(format!(
                "trackers.{k}.names is not a list of non-empty strings"
            ));
        }
        for s in [t.at("github"), t.at("forgejo")]
            .into_iter()
            .filter(|s| !s.is_null())
        {
            if !s.as_str().is_some_and(owner_repo) {
                r.fail(format!(
                    "trackers.{k} slug {} is not owner/repo",
                    s.to_json()
                ));
            }
        }
    }
    let mut by: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let mut seen = BTreeSet::new();
    for (s, k, src) in c.reg.claims() {
        if seen.insert((s, k)) {
            by.entry(s).or_default().push(format!("{k} ({src})"));
        }
    }
    for (s, ks) in by.iter().filter(|(_, ks)| ks.len() > 1) {
        r.fail(format!(
            "spelling \"{s}\" names more than one project: {} (drop it from all but one)",
            ks.join(", ")
        ));
    }
    count_line(
        r,
        by.len(),
        "all {} spellings in the name index name one project",
        "no name index to check",
    );
}

/// Check 4d: each spelling the runtime wrote (the queue's `project:`, runs.jsonl's `repo`, an
/// outcome's PR `repo`) resolves through the index; one it does not reads as a project of its own.
pub(super) fn observed(c: &Ctx, r: &mut Report) {
    let mut seen: Vec<(&str, String)> = Vec::new();
    for f in md_files(&c.agent.join("queue")) {
        let text = std::fs::read_to_string(&f).unwrap_or_default();
        if let Some(p) = text.lines().find_map(|l| l.strip_prefix("project:")) {
            seen.push(("queue", p.trim_start_matches(' ').to_string()));
        }
    }
    let runs = fleet_base::env_set("CI_RUNS_FILE").map_or_else(
        || agent_core::paths::state_home().join("ci/runs.jsonl"),
        PathBuf::from,
    );
    seen.extend(
        jsonl(&runs)
            .into_iter()
            .filter_map(|v| Some(("runs.jsonl", v.at("repo").as_str()?.to_string()))),
    );
    for f in subfiles(&c.agent.join("outcomes"), "jsonl") {
        for v in jsonl(&f) {
            seen.extend(
                v.at("prs")
                    .items()
                    .iter()
                    .filter_map(|p| Some(("outcomes", p.at("repo").as_str()?.to_string()))),
            );
        }
    }
    seen.retain(|(_, s)| !s.is_empty());
    if seen.is_empty() {
        return r.skip("no queue, runs.jsonl or outcomes to read spellings from");
    }
    let mut by: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (src, s) in &seen {
        by.entry(s).or_default().push(src);
    }
    let mut bad = 0;
    for (s, srcs) in &by {
        if c.reg.lookup(s).is_none() {
            let set: BTreeSet<&&str> = srcs.iter().collect();
            let joined: Vec<&str> = set.into_iter().copied().collect();
            r.fail(format!("\"{s}\" ({} in {}) names no project: add it to its tracker's names, or the forge slug to the tracker", srcs.len(), joined.join(",")));
            bad += 1;
        }
    }
    if bad == 0 {
        r.pass(format!(
            "all {} spellings in the queue, runs.jsonl and outcomes resolve",
            by.len()
        ));
    }
}

/// Check 4b: `notes ptask add` stamps ids from a tracker's `code`, so a code is 2-4 lowercase
/// letters and no two projects share one (the queue joins a row by its id).
pub(super) fn codes(c: &Ctx, r: &mut Report) {
    let coded: Vec<_> = c
        .trackers()
        .filter(|(_, t)| !t.at("code").is_null())
        .collect();
    let mut by: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for (k, t) in &coded {
        let code = t.at("code").text();
        if !(2..=4).contains(&code.len()) || !code.bytes().all(|b| b.is_ascii_lowercase()) {
            r.fail(format!(
                "trackers.{k} has code \"{code}\"; a code is 2-4 lowercase letters"
            ));
        }
        by.entry(code).or_default().push(k);
    }
    for (code, ks) in by.iter().filter(|(_, ks)| ks.len() > 1) {
        r.fail(format!(
            "row-id code \"{code}\" is shared by {}",
            ks.join(", ")
        ));
    }
    count_line(
        r,
        coded.len(),
        "all {} row-id codes checked",
        "no row-id codes to check",
    );
}

/// Check 4c: release-state shows a malformed target as `unknown` forever, which reads like a flaky
/// probe, so each target, channel and tag field is checked against its schema
/// (docs/operations/release-state.md).
pub(super) fn targets(c: &Ctx, r: &mut Report) {
    r.fails(channel_faults(c));
    for (k, t) in c.trackers().filter(|(_, t)| !t.at("targets").is_null()) {
        let ts = t.at("targets");
        if ts.kind() != "array" {
            r.fail(format!("trackers.{k}.targets is not a list"));
            continue;
        }
        for e in ts.items() {
            if e.kind() != "object" {
                r.fail(format!("trackers.{k}.targets has a non-object entry"));
            } else {
                r.fails(target_faults(c, k, e));
            }
        }
    }
    let ids = json::group_by(
        c.targets().map(|(_, e)| e.at("id").clone()).collect(),
        |v| v.clone(),
    );
    for g in ids.iter().filter(|g| g.len() > 1) {
        r.fail(format!(
            "deploy target id \"{}\" is used {} times",
            g[0].text(),
            g.len()
        ));
    }
    let mut refs = 0;
    for (k, e) in c.targets() {
        let id = e.at("id").text();
        let pinned = e.at("pinned").at("repo");
        let repo = pinned.truthy().then(|| ("repo", pinned.text()));
        for (rel, name) in repo
            .into_iter()
            .chain(e.at("deps").items().iter().map(|d| ("dep", d.text())))
        {
            refs += 1;
            if !c.is_known(&name) {
                r.fail(format!(
                    "trackers.{k} target \"{id}\": {rel} \"{name}\" is not a registered project"
                ));
            }
        }
    }
    r.fails(field_faults(c));
    cut_lane(c, r);
    tag_owners(c, r);
    let n: usize = c
        .trackers()
        .map(|(_, t)| t.at("targets").items().len())
        .sum();
    count_line(
        r,
        n,
        &format!("all {{}} deploy targets checked ({refs} references)"),
        "no deploy targets to check",
    );
}

/// The channel words: each a key of `channels` naming a ladder rung at or above alpha (below alpha
/// nothing deploys, ~/.local/src/docs/stages.md).
pub(super) fn channel_faults(c: &Ctx) -> Vec<String> {
    let ch = c.map.at("channels");
    if ch.kind() != "object" {
        let any = c.trackers().any(|(_, t)| t.at("targets").truthy());
        return any
            .then(|| "registry has no channels map (channel word -> stage rung)".to_string())
            .into_iter()
            .collect();
    }
    let l = &c.ladder;
    let at = |s: &str| l.iter().position(|x| x == s);
    if l.is_empty() {
        return Vec::new();
    }
    let floor = at("alpha");
    ch.entries()
        .iter()
        .filter(|(k, v)| {
            !k.starts_with('_')
                && v.as_str()
                    .and_then(at)
                    .is_none_or(|i| floor.is_some_and(|f| i < f))
        })
        .map(|(k, v)| {
            format!(
                "channels.{k}: \"{}\" is not a stage at or above alpha ({})",
                v.text(),
                l.join("|")
            )
        })
        .collect()
}

/// What is wrong with target E of tracker P: its id, channel, `pinned` and `live` shapes.
pub(super) fn target_faults(c: &Ctx, p: &str, e: &Value) -> Vec<String> {
    let id = Some(e.at("id"))
        .filter(|v| v.truthy())
        .map_or("?".into(), Value::text);
    let at = format!("trackers.{p} target \"{id}\"");
    let mut out = Vec::new();
    if !e.at("id").as_str().is_some_and(target_id) {
        out.push(format!("{at}: id must be lowercase letters, digits and -"));
    }
    let ch = c.map.at("channels");
    if ch.kind() == "object" {
        let mut words: Vec<&str> = ch
            .entries()
            .iter()
            .map(|(k, _)| k.as_str())
            .filter(|k| !k.starts_with('_'))
            .collect();
        words.sort();
        let channel = e.at("channel").as_str().unwrap_or("");
        if !words.contains(&channel) {
            out.push(format!(
                "{at}: channel \"{channel}\" is not one of {}",
                words.join("|")
            ));
        }
    }
    let pin = e.at("pinned");
    let yes = |k: &str| pin.at(k) == &Value::Bool(true);
    if !(yes("tag") || yes("deployed") || (nonempty(pin.at("repo")) && nonempty(pin.at("path")))) {
        if pin.at("deployed").as_str() != Some("manual") {
            out.push(format!("{at}: pinned needs {{tag: true}}, {{deployed: true}}, {{deployed: \"manual\", reason}} or repo and path"));
        } else if pin.at("reason").as_str().is_none_or(|s| s.is_empty()) {
            out.push(format!(
                "{at}: {{deployed: \"manual\"}} needs a reason (why nothing records its deploys)"
            ));
        }
    }
    let live = e.at("live");
    let all = |kind: &str, fs: &[&str]| fs.iter().all(|f| live.at(kind).at(f).truthy());
    let ok = live.is_null()
        || all("k8s", &["context", "namespace", "deployment"])
        || all("health", &["url"])
        || all("steam", &["app", "branch"])
        || all("play", &["package", "track"])
        || all("testflight", &["app"]);
    if !ok {
        out.push(format!("{at}: live needs k8s {{context, namespace, deployment}}, health {{url}}, steam {{app, branch}}, play {{package, track}} or testflight {{app}}"));
    }
    if live.kind() == "object" && live.entries().len() > 1 {
        out.push(format!("{at}: live names more than one kind"));
    }
    out
}

/// The per-tracker release fields: `buildTags` globs (readers join them with spaces), a bare
/// vX.Y.Z `releaseFrom` (tags compare to it by version), workflow paths and `artifactStore` on a
/// tracker with a github slug (hub_core matches runs on it), and a `tagGlob` on a repo whose
/// projects declare `buildTags` (its bare `v*` fallback would list theirs).
pub(super) fn field_faults(c: &Ctx) -> Vec<String> {
    let mut out = Vec::new();
    for (p, t) in c.trackers() {
        build_tag_faults(p, t, &mut out);
        let rf = t.at("releaseFrom");
        if !rf.is_null() && !rf.as_str().is_some_and(crate::release_state::tags::release) {
            out.push(format!(
                "trackers.{p}.releaseFrom is {}: give the version the line starts at, vX.Y.Z",
                rf.to_json()
            ));
        }
        let gh = nonempty(t.at("github"));
        workflow_faults(p, t, gh, &mut out);
        store_faults(p, t, gh, &mut out);
    }
    tag_glob_faults(c, &mut out);
    out
}

/// `buildTags` is a non-empty list of one-word globs.
pub(super) fn build_tag_faults(p: &str, t: &Value, out: &mut Vec<String>) {
    let bt = t.at("buildTags");
    if bt.is_null() {
    } else if bt.kind() != "array" || bt.items().is_empty() {
        out.push(format!("trackers.{p}.buildTags is not a list of globs"));
    } else {
        for g in bt.items().iter().filter(|g| {
            !g.as_str()
                .is_some_and(|s| !s.is_empty() && !s.contains(char::is_whitespace))
        }) {
            out.push(format!(
                "trackers.{p}.buildTags has {}: each entry is one glob, no spaces",
                g.to_json()
            ));
        }
    }
}

/// `testWorkflows` and `buildWorkflows` are workflow paths on a tracker with a github slug (GH).
pub(super) fn workflow_faults(p: &str, t: &Value, gh: bool, out: &mut Vec<String>) {
    for k in ["testWorkflows", "buildWorkflows"] {
        let w = t.at(k);
        if w.is_null() {
        } else if w.kind() != "array" || w.items().is_empty() {
            out.push(format!("trackers.{p}.{k} is not a list of workflow paths"));
        } else if !gh {
            out.push(format!(
                "trackers.{p}.{k} needs a github slug to match runs on"
            ));
        } else {
            for f in w
                .items()
                .iter()
                .filter(|f| !f.as_str().is_some_and(workflow_path))
            {
                out.push(format!(
                    "trackers.{p}.{k} has {}: each entry is a .github/workflows/<file>.yml path",
                    f.to_json()
                ));
            }
        }
    }
}

/// `artifactStore` is a clone-relative path on a tracker with a github slug (GH).
pub(super) fn store_faults(p: &str, t: &Value, gh: bool, out: &mut Vec<String>) {
    let st = t.at("artifactStore");
    if st.is_null() {
    } else if !st.as_str().is_some_and(clone_path) {
        out.push(format!(
            "trackers.{p}.artifactStore is {}: a path inside the clone, no spaces, no ..",
            st.to_json()
        ));
    } else if !gh {
        out.push(format!(
            "trackers.{p}.artifactStore needs a github slug to match runs on"
        ));
    }
}

/// A repo whose projects declare `buildTags` declares its own `tagGlob`.
pub(super) fn tag_glob_faults(c: &Ctx, out: &mut Vec<String>) {
    let inner: BTreeSet<String> = c
        .trackers()
        .filter(|(k, t)| !t.at("buildTags").is_null() && repo_of(k, t) != *k)
        .map(|(_, t)| t.at("repo").text())
        .collect();
    for repo in inner {
        if c.trackers()
            .any(|(k, t)| k == repo && !nonempty(t.at("tagGlob")))
        {
            out.push(format!("trackers.{repo} has no tagGlob, so its bare v* tag fallback lists the buildTags of the projects inside it: declare one"));
        }
    }
}
