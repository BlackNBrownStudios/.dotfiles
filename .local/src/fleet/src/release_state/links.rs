//! The release links `hub releases check` joins: the environments each repo records Deployments in,
//! its workflow files and which of them deploy, and each version sheet's stamps and PRs.

use super::facts::{notes, Projects};
use super::prov::Line;
use super::{scope, tags};
use fleet_base::ere::Ere;
use fleet_base::json::{self, str_or_null, text, Value};
use std::collections::{BTreeSet, HashMap};
use std::path::Path;

/// The environments that hold a Deployment with a description, which the deploy workflow's record
/// step writes: one GitHub makes by itself for a job's `environment:` has none.
const ENV_QUERY: &str = "query($owner: String!, $name: String!) {
  repository(owner: $owner, name: $name) {
    deployments(first: 100, orderBy: {field: CREATED_AT, direction: DESC}) { nodes { environment description } }
  }
}";
const ENV_NAMES: &str = r#"[.data.repository.deployments.nodes[] | select((.description // "") != "") | .environment] | unique"#;

/// What makes a workflow file a deploy: its name, or a step that ships (a recorded Deployment, a
/// store upload, a cluster or gitops change, an image push). One that matches and is not a deploy is
/// declared so in the registry's `deployWorkflows`, with why. A step is read from the file's code: a
/// comment naming a marker (a `runs-on:` line's trailing note naming home-config, ar-5591) ships
/// nothing.
const DEPLOY_NAMES: &str = "deploy|release|publish|promote|submit|steam|upload|rollout";
const DEPLOY_MARKERS: &str = "record-deployment|steamcmd|upload-google-play|upload-app|altool|fastlane|kubectl (set image|rollout|apply)|helm upgrade|flux reconcile|home-config|docker push|build-push-action|wrangler";

/// {links: {since, environments, workflows, versions}}, keyed by repo, by repo and by project, each
/// with the error that stopped its read. `since` is the day the links are enforced from.
/// `fetched` holds the branches already fetched, `<dir>@<branch>`, and whether each answered.
pub fn link_facts(
    p: &Projects,
    labs: &[Value],
    since: i64,
    mut fetched: HashMap<String, bool>,
) -> Value {
    let ships = || p.visible.iter().filter(|n| p.ships(n));
    let repos: BTreeSet<String> = ships().map(|n| scope::repo_name(&p.reg, n)).collect();
    let mut environments = Vec::new();
    let mut workflows = Vec::new();
    for key in repos {
        let slug = scope::field(&p.reg, &key, "github");
        if !slug.is_empty() {
            environments.push((key.clone(), environments_of(&slug)));
        }
        let dir = scope::repo_path(&p.reg, &key);
        workflows.push((key, workflows_of(&dir, &mut fetched)));
    }
    let links = Value::obj(vec![
        ("since", Value::Num(since as f64)),
        ("environments", Value::Obj(environments)),
        ("workflows", Value::Obj(workflows)),
        ("versions", Value::Obj(versions(p, labs, ships()))),
    ]);
    Value::obj(vec![("links", links)])
}

/// A block that could not be read: its empty list and why.
fn unread(list: &'static str, why: &str) -> Vec<(&'static str, Value)> {
    vec![(list, Value::Arr(Vec::new())), ("error", text(why))]
}

fn environments_of(slug: &str) -> Value {
    let (owner, name) = slug.split_once('/').unwrap_or((slug, slug));
    let mut c = tags::probe("gh");
    c.args(["api", "graphql", "-f", &format!("query={ENV_QUERY}"), "-F"]);
    c.args([&format!("owner={owner}"), "-F", &format!("name={name}")]);
    c.args(["--jq", ENV_NAMES]);
    let (code, out) = fleet_base::code_and_out(&mut c);
    let names = json::parse(&out).filter(|v| code == 0 && matches!(v, Value::Arr(_)));
    let mut kv = vec![("slug", text(slug))];
    match names {
        Some(n) => kv.push(("names", n)),
        None => kv.extend(unread("names", "gh api deployments failed")),
    }
    Value::obj(kv)
}

/// The workflow files on the default branch of the checkout at `dir`, each marked when it deploys.
fn workflows_of(dir: &str, fetched: &mut HashMap<String, bool>) -> Value {
    if dir.is_empty() || !Path::new(dir).is_dir() {
        return Value::obj(unread("files", "no checkout"));
    }
    let branch = tags::default_branch(dir);
    let at = tags::branch_ref(dir, &branch);
    let remote = at.strip_suffix(&format!("/{branch}")).unwrap_or(&at);
    let fresh = !branch.is_empty()
        && *fetched
            .entry(format!("{dir}@{branch}"))
            .or_insert_with(|| tags::fetch(dir, &[remote, &branch]));
    if !fresh {
        return Value::obj(unread("files", "cannot fetch the default branch"));
    }
    let dirs = [".github/workflows", ".forgejo/workflows"];
    let (_, list) = tags::git(
        dir,
        &["ls-tree", "-r", "--name-only", &at, "--", dirs[0], dirs[1]],
    );
    let (names, markers) = (Ere::new(DEPLOY_NAMES), Ere::icase(DEPLOY_MARKERS));
    let files = list
        .lines()
        .filter(|f| f.ends_with(".yml") || f.ends_with(".yaml"))
        .map(|f| {
            let base = f.rsplit('/').next().unwrap_or(f);
            let deploy = names.is_match(base) || {
                let (_, code) = tags::git(dir, &["show", &format!("{at}:{f}")]);
                let code = agent_core::pick::uncomment(code.as_bytes());
                markers.is_match(&String::from_utf8_lossy(&code))
            };
            Value::obj(vec![("path", text(f)), ("deploy", Value::Bool(deploy))])
        })
        .collect();
    Value::obj(vec![
        ("branch", text(&branch)),
        ("files", Value::Arr(files)),
    ])
}

/// Each project's versions but the current one, from its lab's roadmap. A project whose lab turned
/// automation off is left out (nothing rolls it, so no version check runs on it), as is an archived one: it has no roadmap (`--roadmap` reads current
/// projects only) and rolls no new version. `notes path projects` is the lab's projects/current;
/// archived/ is its sibling, and a project in both is current.
fn versions<'a>(
    p: &Projects,
    labs: &[Value],
    ships: impl Iterator<Item = &'a String>,
) -> Vec<(String, Value)> {
    let manual = |n: &str| {
        labs.iter().any(|l| {
            l.at("name").as_str() == Some(n) && matches!(l.at("automation"), Value::Bool(false))
        })
    };
    let mut roots: HashMap<String, String> = HashMap::new();
    let mut out = Vec::new();
    for proj in ships.filter(|n| !manual(n)) {
        let lab = scope::field(&p.reg, proj, "lab");
        if lab.is_empty() {
            continue;
        }
        let root = roots.entry(lab.clone()).or_insert_with(|| {
            let r = notes(&["--profile", &lab, "path", "projects"]).unwrap_or_default();
            let r = r.trim_end_matches('\n');
            r.strip_suffix('/').unwrap_or(r).to_string()
        });
        let home = Path::new(root.as_str()).join(proj);
        let archived = || {
            let up = Path::new(root.as_str()).parent();
            up.is_some_and(|u| u.join("archived").join(proj).is_dir())
        };
        if !root.is_empty() && !home.is_dir() && archived() {
            continue;
        }
        let roadmap = (!root.is_empty())
            .then(|| notes(&["--profile", &lab, "projects", "--roadmap", proj, "--json"]))
            .flatten()
            .and_then(|t| json::parse(&t))
            .filter(|v| matches!(v, Value::Arr(_)));
        let row = match roadmap {
            Some(r) => {
                let line = Line::load(&p.reg, proj);
                let past = r.items().iter().filter(|v| v.str_at("state") != "current");
                let past = past.map(|v| version_row(v, &home, &line)).collect();
                Value::obj(vec![("list", Value::Arr(past))])
            }
            None => Value::obj(unread("list", "notes projects --roadmap did not answer")),
        };
        out.push((proj.clone(), row));
    }
    out
}

/// One version of a roadmap: its sheet's stamps, its place on the line (the link checks skip a
/// legacy one) and its PRs, each once.
fn version_row(v: &Value, home: &Path, line: &Line) -> Value {
    let ver = v.str_at("version");
    let sheet = std::fs::read(home.join("versions").join(format!("{ver}.md"))).unwrap_or_default();
    let (rolled, uncut) = stamps(&String::from_utf8_lossy(&sheet));
    let prs = v.at("rows").items().iter().flat_map(|r| {
        r.at("prs").items().iter().filter_map(|n| match n {
            Value::Str(s) => json::tonumber(s),
            _ => n.as_f64().map(|_| n.clone()),
        })
    });
    Value::obj(vec![
        ("version", v.at("version").clone()),
        ("state", v.at("state").clone()),
        ("rolled", rolled),
        ("uncut", uncut),
        ("provenance", text(line.of(ver, "", ""))),
        ("prs", Value::Arr(json::unique(prs.collect()))),
    ])
}

/// A sheet's last `<!-- rolled: <epoch> -->`, and the version its last `<!-- uncut: vX.Y -->` line
/// names; null for one it does not carry.
fn stamps(sheet: &str) -> (Value, Value) {
    let rolled = sheet
        .split("<!-- rolled: ")
        .skip(1)
        .filter_map(|r| r.split_once(" -->"))
        .map(|(n, _)| n)
        .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        .last();
    let version = Ere::new(r"^<!-- uncut: (v[0-9]+(\.[0-9]+)*) -->[[:space:]]*$");
    let uncut = sheet.lines().rev().map(|l| version.group(l, 1));
    let uncut = uncut.into_iter().find(|u| !u.is_empty());
    (
        rolled.and_then(json::tonumber).unwrap_or(Value::Null),
        str_or_null(&uncut.unwrap_or_default()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sheets_last_stamps_win() {
        let (rolled, uncut) = stamps(
            "a <!-- rolled: 1 --> b <!-- rolled: 22 -->\n<!-- uncut: v1.2 -->\n<!-- uncut: v1.3.1 --> \nx",
        );
        assert_eq!(rolled.to_json(), "22");
        assert_eq!(uncut.to_json(), r#""v1.3.1""#);
        // NEGATIVE CONTROL: no epoch, a stamp inside a line, no stamp
        let (rolled, uncut) = stamps("<!-- rolled: x -->\nsee <!-- uncut: v1.2 -->\n");
        assert_eq!(
            (rolled.to_json(), uncut.to_json()),
            ("null".into(), "null".into())
        );
    }

    #[test]
    fn a_version_row_lists_each_pr_once_as_a_number() {
        let reg = project_map::Registry::parse(r#"{"trackers": {"p": {}}}"#).unwrap();
        let v = json::parse(
            r#"{"version": "v1", "state": "next", "rows": [{"prs": [7, "5"]}, {"prs": [5, "x", null]}, {}]}"#,
        )
        .unwrap();
        let row = version_row(&v, Path::new("/nonexistent"), &Line::load(&reg, "p"));
        assert_eq!(
            row.to_json(),
            r#"{"version":"v1","state":"next","rolled":null,"uncut":null,"provenance":"legacy","prs":[5,7]}"#
        );
    }

    #[test]
    fn a_marker_in_a_step_is_a_deploy_and_in_a_comment_is_not() {
        let deploys = |yaml: &str| {
            let code = agent_core::pick::uncomment(yaml.as_bytes());
            Ere::icase(DEPLOY_MARKERS).is_match(&String::from_utf8_lossy(&code))
        };
        assert!(deploys("jobs:\n  a:\n    run: Docker push x\n"));
        assert!(!deploys(
            "jobs:\n  a:\n    # docker push x\n    run: true\n"
        ));
    }
}
