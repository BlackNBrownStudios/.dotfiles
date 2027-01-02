//! What a target's channel serves: a store's build (Steam, Play, TestFlight), a cluster
//! Deployment's image, or a health endpoint's commit. A failed probe says why, never the last good
//! value.

use super::stores::{self, Creds, ASC_API, PLAY_API};
use super::txt;
use crate::release_state::tags;
use fleet_base::ere::Ere;
use fleet_base::json::{self, text, Value};

/// How far back GetAppBuilds looks for the build a branch is on.
const STEAM_BUILDS: usize = 50; // mechanism: the API read's page length, a branch's build is among the newest few, no operator choice
const STEAM_API: &str = "https://partner.steam-api.com/ISteamApps";

/// `{value, source, ...}` of what the target serves.
pub fn live(t: &Value, creds: &Creds) -> Value {
    let l = t.at("live");
    let mut kinds: Vec<&str> = l.entries().iter().map(|(k, _)| k.as_str()).collect();
    kinds.sort_unstable();
    match kinds.first().copied() {
        Some("steam") => return steam(l.at("steam"), creds),
        Some("play") => return play(l.at("play"), creds),
        Some("testflight") => return testflight(l.at("testflight"), creds),
        _ => {}
    }
    if l.at("k8s").truthy() {
        k8s(l.at("k8s"))
    } else if l.at("health").truthy() {
        health(l.at("health"))
    } else {
        Value::obj(vec![("value", Value::Null), ("source", text("none"))])
    }
}

fn failed(src: &str, why: &str) -> Value {
    Value::obj(vec![
        ("value", Value::Null),
        ("source", text(src)),
        ("error", text(why)),
    ])
}

/// The Deployment's image, a tab, then its ready replicas: one scaled to 0 still names its image,
/// so the image alone would call a dead target live. The API omits readyReplicas at 0, so a tab with
/// nothing after it is 0; output with no tab or a non-number leaves ready null, and the stage facts
/// then count the target as before rather than calling it dead.
fn k8s(k: &Value) -> Value {
    let (ctx, ns, dep) = (
        k.at("context").text(),
        k.at("namespace").text(),
        k.at("deployment").text(),
    );
    let ctr = txt(k.at("container"));
    let src = format!("k8s {ctx} {ns}/{dep}");
    let image = if ctr.is_empty() {
        "{.spec.template.spec.containers[0].image}".to_string()
    } else {
        format!("{{.spec.template.spec.containers[?(@.name==\"{ctr}\")].image}}")
    };
    let jp = format!("jsonpath={image}{{\"\\t\"}}{{.status.readyReplicas}}");
    let kubectl = fleet_base::var_or("KUBECTL", "kubectl");
    let mut c = tags::probe(&kubectl);
    c.args([
        "--context",
        &ctx,
        "-n",
        &ns,
        "get",
        "deploy",
        &dep,
        "-o",
        &jp,
    ]);
    let (code, out) = fleet_base::code_and_out(&mut c);
    let out = if code == 0 {
        out.trim_end_matches('\n')
    } else {
        ""
    };
    let (img, ready) = match out.split_once('\t') {
        Some((img, "")) => (img, Value::Num(0.0)),
        Some((img, r)) if r.bytes().all(|b| b.is_ascii_digit()) => {
            (img, r.parse::<f64>().map_or(Value::Null, Value::Num))
        }
        Some((img, _)) => (img, Value::Null),
        None => (out, Value::Null),
    };
    if img.is_empty() {
        return failed(&src, "kubectl get failed");
    }
    Value::obj(vec![
        ("value", Value::Str(image_version(img))),
        ("source", Value::Str(src)),
        ("image", text(img)),
        ("ready", ready),
    ])
}

/// An image's version: its digest cut to `sha256:` plus 12 hex, else its tag, else `latest`.
fn image_version(img: &str) -> String {
    if let Some((_, d)) = img.rsplit_once("@sha256:") {
        format!("sha256:{d}").chars().take(19).collect()
    } else if img
        .rsplit('/')
        .next()
        .is_some_and(|last| last.contains(':'))
    {
        img.rsplit(':').next().unwrap_or_default().to_string()
    } else {
        "latest".into()
    }
}

/// A health endpoint's commit (or the field the target names).
fn health(h: &Value) -> Value {
    let url = h.at("url").text();
    let field = match txt(h.at("field")) {
        f if f.is_empty() => "commit".to_string(),
        f => f,
    };
    let mut c = tags::probe("curl");
    c.args(["-fsS", "--max-time", tags::PROBE_TIMEOUT, &url]);
    let (code, body) = fleet_base::code_and_out(&mut c);
    if code != 0 {
        return failed(&url, "health request failed");
    }
    let v = json::parse(&body)
        .map(|b| txt(b.at(&field)))
        .unwrap_or_default();
    let v = v.trim_end_matches('\n');
    if v.is_empty() {
        return failed(&url, &format!("health has no {field} field"));
    }
    Value::obj(vec![
        ("value", text(v)),
        ("sha", text(v)),
        ("source", text(&url)),
    ])
}

/// The branch's BuildID, named by the tag stage.sh writes in that build's description ("<build>
/// <tag> <sha>"). A build with no such description shows its BuildID.
fn steam(s: &Value, creds: &Creds) -> Value {
    let (app, branch) = (s.at("app").text(), s.at("branch").text());
    let src = format!("steam {app}/{branch}");
    let key = match &creds.steam {
        Ok(k) => k,
        Err(why) => return failed(&src, why),
    };
    let Some(betas) = stores::store_get(
        &format!("{STEAM_API}/GetAppBetas/v1/?key={key}&appid={app}"),
        "",
    ) else {
        return failed(&src, "steam GetAppBetas failed");
    };
    let betas = json::parse(&betas).unwrap_or_default();
    let bid = txt(betas.dig(&["response", "betas", &branch, "BuildID"]));
    if bid.is_empty() {
        return failed(&src, &format!("no branch {branch} on the app"));
    }
    let Some(builds) = stores::store_get(
        &format!("{STEAM_API}/GetAppBuilds/v1/?key={key}&appid={app}&count={STEAM_BUILDS}"),
        "",
    ) else {
        return failed(&src, "steam GetAppBuilds failed");
    };
    let builds = json::parse(&builds).unwrap_or_default();
    let Some(build) = builds.dig(&["response", "builds"]).get(&bid) else {
        return failed(
            &src,
            &format!("build {bid} is not in the last {STEAM_BUILDS} builds"),
        );
    };
    let desc = txt(build.at("Description"));
    let tag = Ere::new(r"^v?[0-9]+\.");
    let v = desc
        .split([' ', '\n'])
        .find(|w| tag.is_match(w))
        .map_or_else(|| bid.clone(), str::to_string);
    Value::obj(vec![
        ("value", Value::Str(v)),
        ("build", Value::Str(bid)),
        ("source", Value::Str(src)),
    ])
}

/// The release on the track with the highest version code that users can get, read from the
/// edit-free tracks.releases list: an open edit could invalidate an upload running at the same time.
fn play(p: &Value, creds: &Creds) -> Value {
    let (pkg, track) = (p.at("package").text(), p.at("track").text());
    let src = format!("play {pkg}/{track}");
    let token = match &creds.play {
        Ok(t) => t,
        Err(why) => return failed(&src, why),
    };
    let Some(body) = stores::store_get(
        &format!("{PLAY_API}/applications/{pkg}/tracks/{track}/releases"),
        token,
    ) else {
        return failed(&src, "play releases request failed");
    };
    let doc = json::parse(&body).unwrap_or_default();
    let Some((rel, code)) = published(&doc) else {
        return failed(&src, "nothing published on the track");
    };
    let v = txt(rel.at("releaseName"));
    if v.is_empty() {
        return failed(&src, "published release has no name");
    }
    let mut out = Value::obj(vec![
        ("value", text(&v)),
        ("build", Value::Str(txt(&code))),
        ("source", Value::Str(src)),
    ]);
    let ver = bare_version(&v);
    if !ver.is_empty() {
        out.put("version", Value::Str(ver));
    }
    out
}

/// The published release with the highest versionCode among its artifacts (the last of equals, as
/// jq's max_by), and that code; None when none is published or a code is no number.
fn published(body: &Value) -> Option<(&Value, Value)> {
    let mut best: Option<(&Value, Value)> = None;
    for r in body.at("releases").items() {
        if r.at("releaseLifecycleState").as_str() != Some("RELEASE_LIFECYCLE_STATE_PUBLISHED") {
            continue;
        }
        let mut code = Value::Null;
        for a in r.at("activeArtifacts").items() {
            let c = match a.at("versionCode") {
                Value::Str(s) => json::tonumber(s)?,
                n @ (Value::Num(_) | Value::Lit(..)) => n.clone(),
                _ => return None,
            };
            if code.as_f64().is_none_or(|m| c.f() >= m) {
                code = c;
            }
        }
        if best
            .as_ref()
            .is_none_or(|(_, b)| json::cmp(&code, b).is_ge())
        {
            best = Some((r, code));
        }
    }
    best
}

/// x.y.z when the text is only a version, optionally with "(build)": a store that keeps no tag
/// can be compared on that much and no more.
fn bare_version(v: &str) -> String {
    let re = Ere::new(r"^v?([0-9]+\.[0-9]+\.[0-9]+)( \(.*\))?$");
    if re.is_match(v) {
        re.substitute(v, r"\1", false)
    } else {
        String::new()
    }
}

/// The newest processed iOS build. TestFlight keeps no tag, only the marketing version and a build
/// number.
fn testflight(t: &Value, creds: &Creds) -> Value {
    let app = t.at("app").text();
    let src = format!("testflight {app}");
    let token = match &creds.asc {
        Ok(t) => t,
        Err(why) => return failed(&src, why),
    };
    let Some(body) = stores::store_get(
        &format!("{ASC_API}/builds?filter[app]={app}&filter[processingState]=VALID&filter[expired]=false&filter[preReleaseVersion.platform]=IOS&sort=-uploadedDate&limit=1&include=preReleaseVersion"),
        token,
    ) else {
        return failed(&src, "app store connect request failed");
    };
    let body = json::parse(&body).unwrap_or_default();
    let first = body.at("data").items().first().unwrap_or(&Value::Null);
    let build = txt(first.dig(&["attributes", "version"]));
    let included = body.at("included").items();
    let pre = included
        .iter()
        .find(|i| i.at("type").as_str() == Some("preReleaseVersions"))
        .unwrap_or(&Value::Null);
    let ver = txt(pre.dig(&["attributes", "version"]));
    if build.is_empty() || ver.is_empty() {
        return failed(&src, "no processed build");
    }
    Value::obj(vec![
        ("value", Value::Str(format!("{ver} ({build})"))),
        ("version", Value::Str(ver)),
        ("build", Value::Str(build)),
        ("source", Value::Str(src)),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_image_reads_as_its_digest_then_its_tag_then_latest() {
        assert_eq!(
            image_version("r.io/o/web@sha256:0123456789abcdef"),
            "sha256:0123456789ab"
        );
        assert_eq!(image_version("r.io:5000/o/web:v1.2.0"), "v1.2.0");
        // NEGATIVE CONTROL: a registry port is no tag
        assert_eq!(image_version("r.io:5000/o/web"), "latest");
    }

    #[test]
    fn the_highest_published_code_wins_and_a_draft_never_does() {
        let b = json::parse(r#"{"releases":[
          {"name":"a","releaseLifecycleState":"RELEASE_LIFECYCLE_STATE_PUBLISHED","activeArtifacts":[{"versionCode":"7"},{"versionCode":"9"}]},
          {"name":"b","releaseLifecycleState":"RELEASE_LIFECYCLE_STATE_DRAFT","activeArtifacts":[{"versionCode":"99"}]},
          {"name":"c","releaseLifecycleState":"RELEASE_LIFECYCLE_STATE_PUBLISHED","activeArtifacts":[{"versionCode":8}]}]}"#).unwrap();
        let (r, code) = published(&b).unwrap();
        assert_eq!(r.at("name").text(), "a");
        assert_eq!(txt(&code), "9");
        // NEGATIVE CONTROL: nothing published
        let none = json::parse(r#"{"releases":[]}"#).unwrap();
        assert!(published(&none).is_none());
    }

    #[test]
    fn a_bare_version_is_x_y_z_with_at_most_a_build() {
        assert_eq!(bare_version("v1.2.3 (45)"), "1.2.3");
        assert_eq!(bare_version("1.2.3"), "1.2.3");
        // NEGATIVE CONTROL: words around it
        assert_eq!(bare_version("build 1.2.3"), "");
    }
}
