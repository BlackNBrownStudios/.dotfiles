//! What a target's channel is pinned to: the newest recorded deploy for a store channel, the newest
//! release tag for an implicit row, else the version a gitops file holds on the fetched branch, with
//! the commit that set it and the value before it.

use super::{txt, Run};
use crate::ere::Ere;
use crate::json::{self, str_or_null, text, Value};
use crate::release_state::{scope, tags};

/// `{value, source, ...}` of the target's pin; `d` is its deploys block, `tag` the project's
/// newest release tag.
pub fn pinned(run: &Run, proj: &str, t: &Value, d: &Value, tag: &str) -> Value {
    let pin = t.at("pinned");
    match txt(pin.at("deployed")).as_str() {
        // A channel moved by hand (Steam's public branch is set in Steamworks): nothing records a
        // deploy there, so the pin is the reason the registry gives and live is the only fact.
        "manual" => {
            return Value::obj(vec![
                ("value", Value::Null),
                ("source", text("manual")),
                ("reason", or_null(pin.at("reason"))),
            ])
        }
        // No file pins a store channel: the pin is what the newest successful upload said it put
        // there. Source none is a channel nothing has recorded.
        "true" => return deployed(d),
        _ => {}
    }
    if txt(pin.at("tag")) == "true" {
        return tag_pin(run, proj, tag);
    }
    file_pin(run, proj, pin)
}

/// A `{"tag": true}` pin: the project's newest release tag.
fn tag_pin(run: &Run, proj: &str, tag: &str) -> Value {
    if tag.is_empty() {
        return Value::obj(vec![
            ("value", Value::Null),
            ("source", text("newest release tag")),
            ("error", text("no release tag")),
        ]);
    }
    Value::obj(vec![
        ("value", text(tag)),
        ("source", text("newest release tag")),
        ("provenance", text(run.prov_value(proj, tag, ""))),
    ])
}

/// A `repo` + `path` pin: the value the file holds on the fetched branch, when it took effect and
/// the value before it.
fn file_pin(run: &Run, proj: &str, pin: &Value) -> Value {
    let (repo, path) = (txt(pin.at("repo")), txt(pin.at("path")));
    let (key, image) = (txt(pin.at("key")), txt(pin.at("image")));
    if repo.is_empty() || path.is_empty() {
        return Value::obj(vec![
            ("value", Value::Null),
            ("error", text("pinned needs repo and path, or tag")),
        ]);
    }
    let dir = scope::repo_path(&run.reg, &repo);
    if !tags::has_git(&dir) {
        return Value::obj(vec![
            ("value", Value::Null),
            ("repo", text(&repo)),
            ("path", text(&path)),
            ("error", Value::Str(format!("no checkout for repo {repo}"))),
        ]);
    }
    let branch = pin_branch(run, pin, &repo, &dir);
    let rf = tags::branch_ref(&dir, &branch);
    let src = format!("{repo}:{rf}:{path}");
    let failed = |why: String| {
        Value::obj(vec![
            ("value", Value::Null),
            ("source", text(&src)),
            ("repo", text(&repo)),
            ("path", text(&path)),
            ("error", Value::Str(why)),
        ])
    };
    if !run.fetch_branch(&dir, &branch) {
        return failed("fetch failed".into());
    }
    let key = if key.is_empty() {
        "tag".to_string()
    } else {
        key
    };
    let Some(v) = pin_at(&dir, &rf, &path, &image, &key) else {
        return failed("file not on branch".into());
    };
    if v.is_empty() {
        let k = if image.is_empty() { &key } else { &image };
        return failed(format!("no {k} in file"));
    }
    let (at, was) = set_at(&dir, &rf, &path, &image, &key, &v);
    Value::obj(vec![
        ("value", text(&v)),
        ("source", text(&src)),
        ("repo", text(&repo)),
        ("path", text(&path)),
        ("at", json::tonumber(&at).unwrap_or(Value::Null)),
        ("prev", str_or_null(&was)),
        ("provenance", text(run.prov_value(proj, &v, ""))),
    ])
}

/// The pin's own branch, else the repo's registry branch, else the checkout's default, else main.
fn pin_branch(run: &Run, pin: &Value, repo: &str, dir: &str) -> String {
    [
        txt(pin.at("branch")),
        scope::field(&run.reg, repo, "branch"),
    ]
    .into_iter()
    .find(|b| !b.is_empty())
    .or_else(|| Some(tags::default_branch(dir)).filter(|b| !b.is_empty()))
    .unwrap_or_else(|| "main".into())
}

/// A store channel's pin: the newest ok deploy's version and build.
fn deployed(d: &Value) -> Value {
    if d.at("error").truthy() {
        return Value::obj(vec![
            ("value", Value::Null),
            ("source", text("github deployments")),
            ("error", text("deploy history unreadable")),
        ]);
    }
    let ok = d
        .at("history")
        .items()
        .iter()
        .find(|h| h.at("state") == &text("ok"));
    let ok = ok.unwrap_or(&Value::Null);
    if !ok.at("version").truthy() {
        return Value::obj(vec![("value", Value::Null), ("source", text("none"))]);
    }
    Value::obj(vec![
        ("value", ok.at("version").clone()),
        ("source", text("github deployments")),
        ("build", ok.at("build").clone()),
        ("provenance", ok.at("provenance").clone()),
    ])
}

/// jq's `x // null`.
fn or_null(v: &Value) -> Value {
    if v.truthy() {
        v.clone()
    } else {
        Value::Null
    }
}

/// When the pin took `v`: the epoch of the newest commit on `rf` that changed how often `v`
/// appears in the file and whose parent pinned something else for this key, and that parent's
/// value; both empty when none did. That is the date the gitops PR merged, not the moment the
/// cluster applied it. A gitlink has no text to pickaxe: every commit on its path moved it.
fn set_at(dir: &str, rf: &str, path: &str, image: &str, key: &str, v: &str) -> (String, String) {
    let pick = format!("-S{v}");
    let mut args = vec!["log", "--format=%H %ct"];
    if gitlink_at(dir, rf, path).is_none() {
        args.push(&pick);
    }
    args.extend([rf, "--", path]);
    for hit in tags::git(dir, &args).1.lines() {
        let (hash, epoch) = hit.split_once(' ').unwrap_or((hit, ""));
        let was = pin_at(dir, &format!("{hash}^"), path, image, key).unwrap_or_default();
        if was != v {
            return (epoch.to_string(), was);
        }
    }
    (String::new(), String::new())
}

/// The commit a submodule path (mode 160000) records at `rev`; None for any other path.
fn gitlink_at(dir: &str, rev: &str, path: &str) -> Option<String> {
    let (_, entry) = tags::git(dir, &["ls-tree", rev, "--", path]);
    let entry = entry.trim_end_matches('\n');
    if entry.split(' ').next() != Some("160000") {
        return None;
    }
    let entry = entry.split('\t').next().unwrap_or_default();
    Some(entry.rsplit(' ').next().unwrap_or_default().to_string())
}

/// The version `path` pins at `rev` (a submodule's gitlink commit, else the file's pin); None
/// when the path is not there.
fn pin_at(dir: &str, rev: &str, path: &str, image: &str, key: &str) -> Option<String> {
    if let Some(sha) = gitlink_at(dir, rev, path) {
        return Some(sha);
    }
    let (ok, blob) = tags::git(dir, &["show", &format!("{rev}:{path}")]);
    ok.then(|| pin_value(&blob, image, key))
}

/// The version a gitops file pins, or "". With an image, a kustomize `images:` override (`- name:
/// <image>` then `newTag:` or `digest:`) wins over the `image: <image>:<tag>` it rewrites, as it
/// does when kustomize builds the manifest; a digest wins over a tag beside it (the pod runs
/// <tag>@<digest>) and is cut to `sha256:` plus 12 hex, the form live gives a digest image, so pin
/// and live compare. With no image, the first `<key>:` line's value.
pub fn pin_value(blob: &str, image: &str, key: &str) -> String {
    if image.is_empty() {
        let line = Ere::new(&format!("^[[:space:]-]*{key}:[[:space:]]*"));
        let Some(l) = blob.lines().find(|l| line.is_match(l)) else {
            return String::new();
        };
        let val = Ere::new(&format!(
            r#"^[[:space:]-]*{key}:[[:space:]]*"?([^"[:space:]#]+).*"#
        ));
        return val.substitute(l, r"\1", false);
    }
    let v = kustomize_image(blob, image);
    if !v.is_empty() {
        return v;
    }
    let img = Ere::new(&format!(
        r#"image:[[:space:]]*"?{}:[^"[:space:]]+"#,
        image.replace('.', r"\.")
    ));
    let Some(hit) = blob.lines().find_map(|l| img.each(l).into_iter().next()) else {
        return String::new();
    };
    match hit.rsplit_once(':') {
        Some((_, tag)) if !tag.is_empty() => tag.to_string(),
        _ => hit,
    }
}

/// The awk over a kustomization's `images:` list: the entry named `image`, its digest (cut to 19
/// characters) else its newTag; "" when it has neither.
fn kustomize_image(blob: &str, image: &str) -> String {
    let name = Ere::new("^[[:space:]]*-[[:space:]]*name:[[:space:]]*");
    let new_tag = Ere::new("^[[:space:]]*newTag:[[:space:]]*");
    let digest = Ere::new("^[[:space:]]*digest:[[:space:]]*");
    let top = Ere::new("^[^[:space:]-]");
    let val = |re: &Ere, l: &str| -> String {
        let v = re.replace(l, "", false).replace('"', "");
        v.split(|c: char| c.is_ascii_whitespace())
            .next()
            .unwrap_or_default()
            .to_string()
    };
    let (mut on, mut t, mut d) = (false, String::new(), String::new());
    for l in blob.lines() {
        if name.is_match(l) {
            if on {
                break;
            }
            on = name.replace(l, "", false).replace('"', "") == image;
            continue;
        }
        if on && new_tag.is_match(l) {
            t = val(&new_tag, l);
        }
        if on && digest.is_match(l) {
            d = val(&digest, l);
        }
        if on && top.is_match(l) {
            break;
        }
    }
    if d.is_empty() {
        t
    } else {
        d.chars().take(19).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::pin_value;

    #[test]
    fn a_key_pin_is_the_first_value_of_that_key() {
        assert_eq!(
            pin_value("a: 1\ntag: \"v1.2.3\" # x\ntag: v9\n", "", "tag"),
            "v1.2.3"
        );
        assert_eq!(pin_value("  - version: 2.0\n", "", "version"), "2.0");
        // NEGATIVE CONTROL: no such key reads empty
        assert_eq!(pin_value("other: 1\n", "", "tag"), "");
    }

    #[test]
    fn a_kustomize_override_wins_and_a_digest_wins_over_its_tag() {
        let k = "images:\n- name: app\n  newTag: v2\n- name: ghcr.io/o/web\n  newTag: \"v1.4.0\"\n  digest: sha256:0123456789abcdef0123\nresources: []\n";
        assert_eq!(pin_value(k, "ghcr.io/o/web", "tag"), "sha256:0123456789ab");
        assert_eq!(pin_value(k, "app", "tag"), "v2");
        let plain = "spec:\n  image: ghcr.io/o/web:v1.3.0\n";
        assert_eq!(pin_value(plain, "ghcr.io/o/web", "tag"), "v1.3.0");
        // NEGATIVE CONTROL: another image's line is no pin of this one
        assert_eq!(pin_value(plain, "ghcr.io/o/api", "tag"), "");
    }
}
