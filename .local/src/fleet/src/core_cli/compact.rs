//! `agent-core compact <verb>`: where compaction artifacts live, so the three actors agree on the
//! project and the marker path: the PreCompact hook (`precompact`, settings.json), the compact-prep
//! skill (`paths`, `marker`) and the SessionStart preflight, which reads the marker.
//!
//! - `precompact`: the PreCompact hook. Reads its payload on stdin and drops the marker
//!   (`reason=`, `ts=`, `transcript=`), so the next SessionStart says a compaction happened. It
//!   always exits 0: a blocked compaction can trap a full context window.
//! - `paths`: the project and its durable-layer paths as `KEY=VALUE` lines
//! - `marker [--clear]`: the marker path and its contents, or remove it after a reconcile
//!
//! The project is that of `$CLAUDE_PROJECT_DIR`, else the cwd. The marker points at the live
//! transcript, never a copy: compaction does not truncate or rotate the session JSONL, so a copy
//! was always a byte-exact prefix of a file still in ~/.claude/projects/ (measured 2026-08-09: 14
//! archives, 58 MB, zero unique bytes).

use std::path::PathBuf;

use super::usage;
use fleet_base::json;

pub fn run(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let verb = a.first().copied().unwrap_or("paths");
    let marker = || -> Result<PathBuf, String> {
        let dir = agent_core::store_write_dir!("compact").map_err(|e| e.to_string())?;
        Ok(dir.join(format!("{}.pending", project())))
    };
    let done = match (verb, &a[a.len().min(1)..]) {
        ("precompact", []) => {
            if let Ok(m) = marker() {
                precompact(
                    &m,
                    &std::io::read_to_string(std::io::stdin()).unwrap_or_default(),
                );
            }
            return 0;
        }
        ("paths", []) => marker().and_then(|m| paths(&m)),
        ("marker", []) => marker().map(|m| show(&m)),
        ("marker", ["--clear"]) => marker().map(|m| clear(&m)),
        _ => return usage("compact: precompact | paths | marker [--clear]"),
    };
    match done {
        Ok(text) => {
            print!("{text}");
            0
        }
        Err(e) => {
            eprintln!("agent-core compact: {e}");
            1
        }
    }
}

/// The canonical project of `$CLAUDE_PROJECT_DIR`, else the cwd.
fn project() -> String {
    let dir = std::env::var("CLAUDE_PROJECT_DIR")
        .ok()
        .filter(|d| !d.is_empty())
        .or_else(|| {
            std::env::current_dir()
                .ok()
                .map(|d| d.display().to_string())
        })
        .unwrap_or_default();
    crate::project::for_path(project_map::cached().as_deref(), &dir)
}

fn paths(marker: &std::path::Path) -> Result<String, String> {
    let store = |n: &str| {
        agent_core::store::dir(n)
            .map(|d| d.display().to_string())
            .map_err(|e| e.to_string())
    };
    let (anchors, plans, lessons) = (store("anchors")?, store("plans")?, store("lessons")?);
    let p = project();
    let home = agent_core::session::home();
    Ok(format!(
        "PROJECT={p}\nANCHOR={anchors}/{p}.md\nPLAN_DIR={plans}/{p}\nCLAUDE_PLAN_DIR={}\nLESSONS={lessons}/{p}.md\nMARKER={}\n",
        home.join(".claude/plans").display(),
        marker.display()
    ))
}

fn show(marker: &std::path::Path) -> String {
    let mut s = format!("{}\n", marker.display());
    if let Ok(body) = std::fs::read_to_string(marker) {
        s += "--- marker contents ---\n";
        s += &body;
    }
    s
}

fn clear(marker: &std::path::Path) -> String {
    match std::fs::remove_file(marker) {
        Ok(()) => format!("cleared: {}\n", marker.display()),
        Err(_) => format!("no marker to clear: {}\n", marker.display()),
    }
}

/// The marker text for a PreCompact payload (`transcript_path`, `reason`; fields per
/// code.claude.com/docs/en/hooks) at `ts`.
fn marker_text(payload: &str, ts: &str) -> String {
    let v = json::parse(payload);
    let field = |k: &str| v.as_ref().map(|v| json::text_at(v, k)).unwrap_or_default();
    let reason = Some(field("reason")).filter(|r| !r.is_empty());
    format!(
        "reason={}\nts={ts}\ntranscript={}\n",
        reason.as_deref().unwrap_or("unknown"),
        field("transcript_path")
    )
}

/// Writes the marker; a failure is said and passed, since nothing may block a compaction.
fn precompact(marker: &std::path::Path, payload: &str) {
    let ts: String = fleet_base::clock::utc_z(agent_core::now())
        .chars()
        .filter(|c| *c != '-' && *c != ':')
        .collect();
    if let Some(d) = marker.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    agent_core::files::report_write(marker, std::fs::write(marker, marker_text(payload, &ts)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_marker_points_at_the_live_transcript_and_any_payload_drops_one() {
        let t = marker_text(
            r#"{"transcript_path":"/h/.claude/projects/p/s.jsonl","reason":"auto"}"#,
            "20261229T000000Z",
        );
        assert_eq!(
            t,
            "reason=auto\nts=20261229T000000Z\ntranscript=/h/.claude/projects/p/s.jsonl\n"
        );
        assert!(!t.contains("archived="), "no copy is made");
        for bad in ["", "not json", "{}"] {
            assert_eq!(marker_text(bad, "T"), "reason=unknown\nts=T\ntranscript=\n");
        }
    }

    #[test]
    fn precompact_writes_the_marker_and_clear_removes_it() {
        let s = fleet_base::test_util::Scratch::new("compact-marker");
        let m = s.0.join("compact/p.pending");
        precompact(&m, r#"{"reason":"manual"}"#);
        let shown = show(&m);
        assert!(
            shown.contains("--- marker contents ---\nreason=manual\nts="),
            "{shown}"
        );
        assert!(clear(&m).starts_with("cleared: "));
        assert!(!m.exists());
        assert!(clear(&m).starts_with("no marker to clear: "));
        assert_eq!(show(&m), format!("{}\n", m.display()));
    }
}
