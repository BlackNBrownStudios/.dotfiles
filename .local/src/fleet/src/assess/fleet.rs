//! `--fleet`, run from any machine: every host's busy share, and the agent CPU cap on each agent host.

use super::num;
use crate::out_line;
use fleet_base::json::Value;
use std::collections::BTreeSet;
use std::process::{Command, Stdio};

/// A host at or over this busy share (%) is OVER.
const HOST_BUSY_MAX: f64 = 90.0; // limit(load): the share where an agent host stops answering promptly

/// `(host, busy ratio)` per host node_exporter reports, from Prometheus, one per host (max by host: two
/// exporter series during a rollout are one host); empty when it does not answer.
fn busy_rows() -> Vec<(String, String)> {
    let body =
        agent_core::prom::q("max by (host) (cc:host_cpu_busy_ratio)", None).unwrap_or_default();
    let doc = fleet_base::json::parse(&body);
    let rows = doc
        .iter()
        .flat_map(|d| d.at("data").at("result").items().to_vec());
    rows.map(|r| {
        (
            r.at("metric").at("host").text(),
            r.at("value")
                .items()
                .get(1)
                .map_or(String::new(), Value::text),
        )
    })
    .collect()
}

/// One line and whether a host is over: every host at or over HOST_BUSY_MAX, else the three busiest. Over,
/// the hosts come first and the numbers in parentheses, so the line up to " (" stays the same while the
/// same hosts stay over (fleet-shepherd's due line). A CI-only host is counted but never judged: CI
/// books every thread but its OS cores, so a queued pool fills it by design (ar-8355).
pub(crate) fn busy_line(rows: &[(String, String)], ci: &[String]) -> (String, bool) {
    let max = HOST_BUSY_MAX;
    let mut rows: Vec<&(String, String)> = rows.iter().collect();
    rows.sort_by(|a, b| num(&b.1).total_cmp(&num(&a.1)));
    let (n, mut left, mut top, mut hosts, mut nums) = (rows.len(), 0, vec![], vec![], vec![]);
    for (h, r) in rows {
        if ci.contains(h) {
            left += 1;
            continue;
        }
        let p = num(r) * 100.0;
        let said = format!("{h} {}%", p as i64);
        if top.len() < 3 {
            top.push(said.clone());
        }
        if p >= max {
            hosts.push(h.as_str());
            nums.push(said);
        }
    }
    if n == 0 {
        return (
            "fleet: busy share unreadable (Prometheus did not answer)".into(),
            false,
        );
    }
    let note = if left > 0 {
        format!(", {left} CI-only left out")
    } else {
        String::new()
    };
    if !hosts.is_empty() {
        return (
            format!(
                "fleet: OVER {max}% busy: {} ({}; of {n} hosts{note})",
                hosts.join(", "),
                nums.join(", ")
            ),
            true,
        );
    }
    if top.is_empty() {
        return (
            format!("fleet: no host over {max}% busy ({n} hosts, all CI-only, none judged)"),
            false,
        );
    }
    (
        format!(
            "fleet: no host over {max}% busy ({n} hosts{note}; busiest {})",
            top.join(", ")
        ),
        false,
    )
}

/// The units the agent-host-budget role pins, as `<unit> <EffectiveCPUs>` lines, then `dropin
/// <AllowedCPUs>...`, each distinct value the role's drop-ins on disk hold (home-config
/// agent-host-budget: /etc/systemd/user/<unit>.d/50-agent-cpus.conf), which every user manager reload
/// re-applies (ar-7902). A user manager it cannot reach (no user bus over ssh) exits 1, so the host
/// reads unconfirmed. FLEET_CAP_DROPIN_DIR moves the directory, for the tests.
pub(crate) fn cap_probe() -> String {
    let scopes: String = agent_core::shlib::agent_pane_scopes()
        .iter()
        .map(|s| format!("\"{s}\" "))
        .collect();
    let dir = fleet_base::var_or("FLEET_CAP_DROPIN_DIR", "/etc/systemd/user");
    format!(
        r#"set -o pipefail; units=$(systemctl --user list-units --no-legend --plain --state=active {scopes}app-agentctl.slice "fleet-*.service" "agent-*.service" "claude-acct-*.service" schedules-sync.service store-sync.service | awk "{{print \$1}}") || exit 1; for u in $units; do printf "%s %s\n" "$u" "$(systemctl --user show "$u" -p EffectiveCPUs --value)"; done; printf "dropin %s\n" "$(cat {dir}/*.d/50-agent-cpus.conf 2>/dev/null | sed -n "s/^AllowedCPUs=//p" | sort -u | paste -sd" ")""#
    )
}

/// Where cap host `h` is probed: None here, when it is FLEET_HOST (a row's `local` flag is the same on
/// every machine, so it never means here), else its ssh dest and options.
pub(crate) fn cap_target(h: &Value, me: &str) -> Option<(String, Vec<String>)> {
    (h.at("name").text() != me).then(|| {
        (
            h.at("dest").text(),
            vec!["-p".to_string(), h.at("port").text()],
        )
    })
}

/// A host's probe lines, None when it cannot be read (ssh bounds a silent host, and host_ssh skips
/// one that ran past its deadline earlier in the run).
fn cap_units(h: &Value) -> Option<String> {
    let cmd = ["bash".to_string(), "-c".into(), cap_probe()];
    if let Some((dest, opts)) = cap_target(h, &fleet_store::hosts::this_host()) {
        return crate::host_ssh::ssh_out(&dest, &opts, &cmd, &crate::host_ssh::Env::from_env());
    }
    let mut c = Command::new(&cmd[0]);
    c.args(&cmd[1..]).stdin(Stdio::null()).stderr(Stdio::null());
    let o = fleet_base::output(&mut c)
        .ok()
        .filter(|o| o.status.success())?;
    Some(String::from_utf8_lossy(&o.stdout).into_owned())
}

/// A CPU list ("2-15 18-31", "0,1") as a set; a part that is no number reads 0, as awk does.
fn cpus(spec: &str) -> BTreeSet<i64> {
    let parts = spec.split([' ', ',']).filter(|p| !p.is_empty());
    parts
        .flat_map(|p| {
            let (a, b) = p.split_once('-').unwrap_or((p, p));
            let b = if b.is_empty() { a } else { b };
            num(a) as i64..=num(b) as i64
        })
        .collect()
}

/// One line and whether a unit runs outside: the cap is live on every unit, or which units run outside
/// it. A unit is outside when it may use a CPU the cap does not hold, or has no cpuset at all; one on
/// a subset of the cap (a CPU offline) is inside. Drop-ins holding another set than `want` read NOT
/// deployed: the role has not run since agent_cpus changed, and a `set-property --runtime` cap sorts
/// before 50-agent-cpus.conf, so the next reload undoes it (ar-7902). Output with no dropin line reads
/// as no drop-in, so a probe that stops printing it fails loudly.
pub(crate) fn cap_line(name: &str, want: &str, probe: &str) -> (String, bool) {
    const NONE: &str = "no 50-agent-cpus.conf drop-in";
    let w = cpus(want);
    let (mut stale, mut seen, mut n, mut out) = (None::<String>, false, 0, vec![]);
    for l in probe.lines() {
        let f: Vec<&str> = l.split_whitespace().collect();
        match f.first() {
            None => {}
            Some(&"dropin") => {
                seen = true;
                let odd: Vec<&str> = f[1..].iter().copied().filter(|s| cpus(s) != w).collect();
                stale = if f.len() < 2 {
                    Some(NONE.into())
                } else {
                    (!odd.is_empty()).then(|| format!("drop-ins hold {}", odd.join(" ")))
                };
            }
            Some(u) => {
                n += 1;
                let g = cpus(&f[1..].join(" "));
                if g.is_empty() || !g.is_subset(&w) {
                    let rest = f[1..].join(" ");
                    let on = if rest.contains(|c: char| c.is_ascii_digit()) {
                        format!(" {rest}")
                    } else {
                        " no cpuset".into()
                    };
                    out.push(format!("{u} on{on}"));
                }
            }
        }
    }
    let bad = out.len();
    match (seen, stale) {
        (false, _) => (format!("cap: {name} NOT deployed: {NONE}, agent_cpus is {want} ({bad} of {n} units outside)"), true),
        (_, Some(s)) => (format!("cap: {name} NOT deployed: {s}, agent_cpus is {want} ({bad} of {n} units outside)"), true),
        _ if bad > 0 => (format!("cap: {name} NOT live: {bad} of {n} units outside {want} ({})", out.join(", ")), true),
        _ if n == 0 => (format!("cap: {name} {want} set, no agent unit running"), false),
        _ => (format!("cap: {name} {want} live on {n} of {n} units"), false),
    }
}

/// The busy line, then one cap line per agent host; failing when a host is over or a unit sits
/// outside its cap. Prometheus or a host that does not answer says so and fails nothing: a laptop
/// with its lid shut runs no agent work.
pub(crate) fn lines(
    busy: &[(String, String)],
    ci: &[String],
    hosts: &[Value],
    units: impl Fn(&Value) -> Option<String>,
) -> (Vec<String>, bool) {
    let (line, mut fail) = busy_line(busy, ci);
    let mut out = vec![line];
    for h in hosts {
        let (name, want) = (h.at("name").text(), h.at("agent_cpus").text());
        match units(h) {
            None => out.push(format!("cap: {name} {want} unconfirmed (did not answer)")),
            Some(p) => {
                let (l, bad) = cap_line(&name, &want, &p);
                out.push(l);
                fail |= bad;
            }
        }
    }
    (out, fail)
}

/// `--fleet`: rc 1 when a host is over or a unit runs outside its cap.
pub(crate) fn main() -> i32 {
    let cfg = fleet_store::hosts::Cfg::from_env();
    let ci = fleet_store::hosts::ci_only(&cfg, &cfg.group, &cfg.ci_group);
    let (out, fail) = lines(&busy_rows(), &ci, &fleet_store::hosts::cap(&cfg), cap_units);
    out.iter().for_each(|l| out_line(l));
    i32::from(fail)
}
