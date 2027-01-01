//! schedules-sync, the client of the PR store and the CI run ledger, as the tools here call it.

/// `prs`'s exit code for a repo the store does not list.
pub const EX_UNLISTED: i32 = 3; // mechanism: the store's own code

/// The program: `SCHEDULES_SYNC`, else `<checkout>/.local/bin/schedules-sync`.
pub fn program() -> String {
    std::env::var("SCHEDULES_SYNC")
        .ok()
        .filter(|v| !v.is_empty())
        .or_else(|| {
            fleet_base::checkout::local()
                .ok()
                .map(|l| l.join("bin/schedules-sync").display().to_string())
        })
        .unwrap_or_else(|| "schedules-sync".into())
}
