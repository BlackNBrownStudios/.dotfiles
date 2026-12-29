//! Which lease's holder alone may start an item (pace.sh). The fleet lease holder has the live dispatch
//! state; the tools lease holder has the cluster login, the fleet ssh aliases and the human's forge token.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table), each reading the item on stdin
//! and its settings from what route_store exports (trainee.sh):
//! lease-causes        what ties the item to a holder, a line each: fleet lease, cluster login, fleet ssh, bot grant; exit 1 with none
//! lease-why --host H  why machine H (empty: here) cannot start the item, nothing when it can

use super::op::{item, line, lines, Ops};
use super::pace::{cluster_login, has_tag, words_name};
use super::trainee_gate::repo_path;
use super::{grants, key_text, sys};
use crate::call::need;
use crate::dispatch_constants::setting;
use crate::hosts::lease_holder;
use crate::json::Value;

const FLEET: &str = "fleet lease";
const CLUSTER: &str = "cluster login";
const SSH: &str = "fleet ssh";
const GRANT: &str = "bot grant";

/// Whether the item needs a host that trusts only fleet clients, such as the mac-mini or the Android
/// emulator host: the `needs:fleet-ssh` tag, or a title or task `words` names. No fleet worker is a
/// fleet client, and none has the Android SDK (ar-11404).
fn fleet_ssh(it: &Value, words: &str) -> bool {
    has_tag(it, "needs:fleet-ssh") || words_name(it, words)
}

/// Why `host` (empty: this machine) cannot start an item with `causes` and the forge bot's `grant` on
/// its repo, or nothing when it holds each lease the item needs. `holder` answers a lease's holder:
/// empty for this machine, none when no holder is known.
fn why(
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

/// A read of one lease or repo by name, none when it has no answer.
type Ask = Box<dyn Fn(&str) -> Option<String>>;

/// The settings and reads that say which machine an item is tied to.
pub(crate) struct Lease {
    projects: String,
    cluster_words: String,
    ssh_words: String,
    bot: String,
    map: Value,
    /// A lease's holder: empty for this machine, none when no holder is known.
    pub holder: Ask,
    /// The forge bot's grant on the repo a checkout lands on, when it is less than write.
    pub grant: Ask,
}

/// What ties one item to a holder.
pub(crate) struct Ties {
    pub causes: Vec<&'static str>,
    grant: String,
}

#[cfg(test)]
impl Lease {
    /// Whose one cluster word is `kubectl`, `holder` holds every lease, and the bot may push anywhere.
    pub fn held_by(holder: Option<&'static str>) -> Lease {
        Lease {
            projects: String::new(),
            cluster_words: "kubectl".into(),
            ssh_words: String::new(),
            bot: "bot".into(),
            map: Value::Null,
            holder: Box::new(move |_| holder.map(String::from)),
            grant: Box::new(|_| None),
        }
    }
}

impl Lease {
    pub fn load() -> Lease {
        Lease {
            projects: setting("DISPATCH_CLUSTER_PROJECTS"),
            cluster_words: setting("DISPATCH_CLUSTER_WORDS"),
            ssh_words: setting("DISPATCH_FLEET_SSH_WORDS"),
            bot: setting("DISPATCH_FORGE_BOT"),
            map: sys::project_map(),
            holder: Box::new(lease_holder),
            grant: Box::new(grants::below_write),
        }
    }

    /// What a tag or a word ties the item to, the fleet lease first.
    fn named(&self, it: &Value) -> Vec<&'static str> {
        [
            (has_tag(it, "needs:lease"), FLEET),
            (
                cluster_login(it, &self.projects, &self.cluster_words),
                CLUSTER,
            ),
            (fleet_ssh(it, &self.ssh_words), SSH),
        ]
        .into_iter()
        .filter_map(|(is, cause)| is.then_some(cause))
        .collect()
    }

    /// The item's causes. The forge bot's grant on its repo is read only when no word already ties
    /// it to the tools lease holder: a worker pushes and merges as that bot (ar-8450).
    pub fn ties(&self, it: &Value) -> Ties {
        let mut causes = self.named(it);
        let mut grant = String::new();
        if !causes.contains(&CLUSTER) && !causes.contains(&SSH) {
            let dir = repo_path(&self.map, &key_text(it, "project"));
            if let Some(g) = (self.grant)(&dir) {
                causes.push(GRANT);
                grant = g;
            }
        }
        Ties { causes, grant }
    }

    /// The holder of the lease the item needs.
    pub fn host(&self, it: &Value) -> Option<String> {
        let fleet = has_tag(it, "needs:lease");
        (self.holder)(if fleet { "fleet" } else { "tools" })
    }

    pub fn why(&self, ties: &Ties, host: &str) -> Option<String> {
        why(&ties.causes, host, &ties.grant, &self.bot, &self.holder)
    }
}

pub(crate) const OPS: &Ops = &[
    ("lease-causes", &[], 0, |c| {
        let causes = Lease::load().ties(&item(c)?).causes;
        let tied = !causes.is_empty();
        lines(causes.into_iter().map(String::from).collect())?;
        Ok(i32::from(!tied))
    }),
    ("lease-why", &["--host"], 0, |c| {
        let (l, host) = (Lease::load(), need(c, "--host")?);
        Ok(line(l.why(&l.ties(&item(c)?), host)))
    }),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json;

    fn v(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    #[test]
    fn a_tag_or_a_word_ties_an_item_to_a_holder() {
        let l = Lease {
            ssh_words: "mac[- ]?mini".into(),
            ..Lease::held_by(None)
        };
        assert!(l.named(&v(r#"{"title":"Set the secret"}"#)).is_empty());
        assert_eq!(
            l.named(&v(r#"{"tags":"needs:lease needs:fleet-ssh"}"#)),
            [FLEET, SSH]
        );
        assert_eq!(
            l.named(&v(r#"{"task":"grep the Mac-Mini log with kubectl"}"#)),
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

    #[test]
    fn a_repo_the_forge_bot_cannot_push_to_ties_its_item_to_the_tools_holder() {
        let l = Lease {
            map: v(r#"{"paths":{"/r/dot":"dot"}}"#),
            grant: Box::new(|dir| (dir == "/r/dot").then(|| "h/o/dot read".into())),
            ..Lease::held_by(Some("razer"))
        };
        let it = v(r#"{"project":"dot","title":"x"}"#);
        let ties = l.ties(&it);
        assert_eq!(ties.causes, [GRANT]);
        assert_eq!(l.why(&ties, "razer"), None);
        assert!(l
            .why(&ties, "hp")
            .unwrap()
            .starts_with("it lands on h/o/dot"));
        // The forge is not asked for an item a word already ties to the same holder.
        let ties = l.ties(&v(r#"{"project":"dot","title":"kubectl get pods"}"#));
        assert_eq!((ties.causes, ties.grant.as_str()), (vec![CLUSTER], ""));
        // NEGATIVE CONTROL: a repo the bot may push to ties nothing.
        assert!(l.ties(&v(r#"{"project":"app"}"#)).causes.is_empty());
    }
}
