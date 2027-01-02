//! What more than one tool reads a host by: the CPU's two heat marks and the unit globs of its panes' scopes.
//! It imports no module, so any tool may read it.

/// The throttle point (C), which fleet-assess holds at and boot-cause calls thermal-suspect at: this Zen part
/// boosts until Tctl reads 95, so low 90s under load are by design.
pub(crate) const HOT_TCTL: &str = "95"; // mechanism: a property of the part
/// The critical mark (C), past the boost ceiling: fleet-assess holds at any load and pages urgent, and
/// fleet-dispatch places nothing on a worker reading it. tuf-b550 read 101-105 C at a load of 0.5-0.85x cores
/// and powered off at 110 C (2026-11-25), under the hot rule's load bar.
pub(crate) const CRIT_TCTL: &str = "100"; // mechanism: a property of the part

/// The unit globs a pane's scope can match: tmux's own (`tmux-spawn-*`) and the one `claude-acct scope`
/// moves an agent session into (`agent-*`), the one list, which fleet-assess reads too.
pub(crate) const PANE_SCOPES: [&str; 2] = ["tmux-spawn-*.scope", "agent-*.scope"];
