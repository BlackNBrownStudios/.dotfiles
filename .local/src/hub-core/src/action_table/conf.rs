//! A runner's conf, read for the rows that name a runner.

/// The KIND of `~/.config/agentctl/agents/<name>.conf`, empty when the conf names none (agentctl
/// refuses such a conf), or None when there is no such conf.
pub fn conf_kind(name: &str) -> Option<String> {
    let paths = crate::fleet::Paths::from_env();
    let text = std::fs::read_to_string(paths.agents.join(format!("{name}.conf"))).ok()?;
    let home = std::env::var("HOME").unwrap_or_default();
    agent_core::conf::kv(&text, &["KIND"], &home)
        .remove("KIND")
        .or(Some(String::new()))
}
