//! A runner's conf, read for the rows that name a runner.

/// The KIND of `~/.config/agentctl/agents/<name>.conf` (agentctl's own default, oneshot, when the
/// conf names none), or None when there is no such conf.
pub fn conf_kind(name: &str) -> Option<String> {
    let paths = crate::fleet::Paths::from_env();
    let text = std::fs::read_to_string(paths.agents.join(format!("{name}.conf"))).ok()?;
    let home = agent_core::paths::home_or_empty_string();
    let kind = crate::fleet::parse_conf(name, &text, &home, &paths.jobs.agentctl).kind;
    Some(if kind.is_empty() {
        "oneshot".into()
    } else {
        kind
    })
}
