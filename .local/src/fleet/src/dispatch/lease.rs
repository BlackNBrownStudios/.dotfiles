//! Which lease's holder alone may start an item (pace.sh). The fleet lease holder has the live dispatch
//! state; the tools lease holder has the cluster login, the fleet ssh aliases and the human's forge token.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table), each reading the item on stdin.
//! `<names>` is `--projects L --words RE --ssh-words RE` (the DISPATCH_CLUSTER_PROJECTS, _CLUSTER_WORDS and
//! _FLEET_SSH_WORDS settings):
//! lease-causes <names>                             what ties the item to a holder, a line each: fleet lease, cluster login, fleet ssh; exit 1 with none (a bot grant is pace.sh's bot_read_item, which reads the forge)
//! lease-host                                       the holder of the lease the item needs, nothing for this machine; exit 1 when none is known
//! lease-why --host H <names> --bot B --grant G     why machine H (empty: here) cannot start the item, nothing when it can; G is bot_read_item's `<repo> <permission>`, or empty

use super::op::Ops;
use super::pace::{cluster_login, has_tag, words_name};
use crate::call::{emit, need, Call};
use crate::hosts::lease_holder;
use crate::json::{self, Value};

/// The settings that name the items only the tools lease holder starts.
pub struct Names<'a> {
    pub projects: &'a str,
    pub cluster_words: &'a str,
    pub ssh_words: &'a str,
}

const FLEET: &str = "fleet lease";
const CLUSTER: &str = "cluster login";
const SSH: &str = "fleet ssh";

/// Whether the item needs a host that trusts only fleet clients, such as the mac-mini or the Android
/// emulator host: the `needs:fleet-ssh` tag, or a title or task `words` names. No fleet worker is a
/// fleet client, and none has the Android SDK (ar-11404).
pub fn fleet_ssh(it: &Value, words: &str) -> bool {
    has_tag(it, "needs:fleet-ssh") || words_name(it, words)
}

/// What ties the item to a lease's holder, the fleet lease first; a bot grant is not read here.
pub fn causes(it: &Value, n: &Names) -> Vec<&'static str> {
    [
        (has_tag(it, "needs:lease"), FLEET),
        (cluster_login(it, n.projects, n.cluster_words), CLUSTER),
        (fleet_ssh(it, n.ssh_words), SSH),
    ]
    .into_iter()
    .filter_map(|(is, cause)| is.then_some(cause))
    .collect()
}

/// Why `host` (empty: this machine) cannot start an item with `causes` and the forge bot's `grant` on
/// its repo, or nothing when it holds each lease the item needs. `holder` answers a lease's holder:
/// empty for this machine, none when no holder is known.
pub fn why(
    causes: &[&str],
    host: &str,
    grant: &str,
    bot: &str,
    holder: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    let named = |login: &str| match login {
        "" => "this machine".to_string(),
        other => other.to_string(),
    };
    if causes.contains(&FLEET) {
        let need = "its proof reads the fleet lease holder's live dispatch state (needs:lease)";
        let Some(login) = holder("fleet") else {
            return Some(format!(
                "{need}, and no machine is known to hold the fleet lease (fleet-lease status)"
            ));
        };
        if host != login {
            return Some(format!(
                "{need}, which only {}, the fleet lease holder, answers locally",
                named(&login)
            ));
        }
    }
    let (need, tail): (String, [&str; 2]) = if causes.contains(&CLUSTER) {
        (
            "it needs the cluster login (needs:cluster)".into(),
            ["which only ", ", the tools lease holder, has"],
        )
    } else if causes.contains(&SSH) {
        (
            "it needs a host that trusts only fleet clients, such as the mac-mini or the Android emulator host (needs:fleet-ssh)"
                .into(),
            ["which only ", ", the tools lease holder, may log in to"],
        )
    } else if let Some((repo, perm)) = grant.rsplit_once(' ') {
        let access = if perm == "read" {
            "read access only"
        } else {
            "no access"
        };
        (
            format!("it lands on {repo}, where the forge bot {bot} has {access}"),
            ["so only ", ", the tools lease holder, may push there"],
        )
    } else {
        return None;
    };
    let Some(login) = holder("tools") else {
        return Some(format!(
            "{need}, and no machine is known to hold the tools lease (fleet-lease status --lease tools)"
        ));
    };
    (host != login).then(|| format!("{need}, {}{}{}", tail[0], named(&login), tail[1]))
}

fn item(c: &Call) -> Result<Value, String> {
    Ok(json::parse(c.stdin_text()?.trim()).unwrap_or(Value::Null))
}

fn names<'a>(c: &'a Call) -> Result<Names<'a>, String> {
    Ok(Names {
        projects: need(c, "--projects")?,
        cluster_words: need(c, "--words")?,
        ssh_words: need(c, "--ssh-words")?,
    })
}

pub(crate) const OPS: &Ops = &[
    (
        "lease-causes",
        &["--projects", "--words", "--ssh-words"],
        0,
        |c| {
            let found = causes(&item(c)?, &names(c)?);
            if found.is_empty() {
                return Ok(1);
            }
            emit(found.join("\n"));
            Ok(0)
        },
    ),
    ("lease-host", &[], 0, |c| {
        let lease = if has_tag(&item(c)?, "needs:lease") {
            "fleet"
        } else {
            "tools"
        };
        let Some(host) = lease_holder(lease) else {
            return Ok(1);
        };
        if !host.is_empty() {
            emit(host);
        }
        Ok(0)
    }),
    (
        "lease-why",
        &[
            "--host",
            "--projects",
            "--words",
            "--ssh-words",
            "--bot",
            "--grant",
        ],
        0,
        |c| {
            let found = causes(&item(c)?, &names(c)?);
            let (host, grant) = (need(c, "--host")?, need(c, "--grant")?);
            if let Some(text) = why(&found, host, grant, need(c, "--bot")?, &lease_holder) {
                emit(text);
            }
            Ok(0)
        },
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    const NAMES: Names = Names {
        projects: "home-config",
        cluster_words: "kubectl",
        ssh_words: "mac[- ]?mini",
    };

    #[test]
    fn a_tag_or_a_word_ties_an_item_to_a_holder() {
        assert!(causes(&v(r#"{"title":"Set the secret"}"#), &NAMES).is_empty());
        assert_eq!(
            causes(&v(r#"{"tags":"needs:lease needs:fleet-ssh"}"#), &NAMES),
            [FLEET, SSH]
        );
        assert_eq!(
            causes(
                &v(r#"{"task":"grep the Mac-Mini log with kubectl"}"#),
                &NAMES
            ),
            [CLUSTER, SSH]
        );
        // An empty ERE would match every title, so no words is no match.
        assert!(!fleet_ssh(&v(r#"{"title":"x"}"#), ""));
    }

    #[test]
    fn only_the_holder_starts_it() {
        let held = |l: &str| Some(if l == "tools" { "" } else { "razer" }.to_string());
        assert_eq!(why(&[], "hp", "", "bot", &held), None);
        assert_eq!(why(&[CLUSTER], "", "", "bot", &held), None);
        assert_eq!(
            why(&[CLUSTER], "hp", "", "bot", &held).unwrap(),
            "it needs the cluster login (needs:cluster), which only this machine, the tools lease holder, has"
        );
        assert_eq!(
            why(&[], "hp", "h/o/repo read", "bot", &held).unwrap(),
            "it lands on h/o/repo, where the forge bot bot has read access only, so only this machine, the tools lease holder, may push there"
        );
        assert_eq!(
            why(&[FLEET], "", "", "bot", &held).unwrap(),
            "its proof reads the fleet lease holder's live dispatch state (needs:lease), which only razer, the fleet lease holder, answers locally"
        );
        // The fleet lease holder still needs the tools lease for the cluster login.
        assert!(why(&[FLEET, CLUSTER], "razer", "", "bot", &held).is_some());
        assert!(why(&[SSH], "hp", "", "bot", &|_| None).unwrap().ends_with(
            "no machine is known to hold the tools lease (fleet-lease status --lease tools)"
        ));
    }
}
