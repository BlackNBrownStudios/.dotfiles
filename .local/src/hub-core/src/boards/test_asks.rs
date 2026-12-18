/// A throwaway ask store for tests: each line of `tsv` (an `agent-ask list` row) is one ask file,
/// its cells named by fleet's `list::COLUMNS`. Removed on drop.
pub(crate) struct TestAsks(pub std::path::PathBuf);

impl TestAsks {
    pub(crate) fn new(tag: &str, tsv: &str) -> Self {
        // Tests run side by side in one process, so each store gets its own number.
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("hub-core-asks-{tag}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        for line in tsv.lines().filter(|l| !l.trim().is_empty()) {
            let cells: Vec<&str> = line.split('\t').collect();
            let cell = |k: &str| {
                let i = fleet_tools::ask::list::COLUMNS
                    .iter()
                    .position(|c| *c == k)
                    .unwrap();
                cells.get(i).copied().unwrap_or("")
            };
            let project = match cell("project") {
                "" => "none",
                p => p,
            };
            let body: String = fleet_tools::ask::list::COLUMNS
                .iter()
                .zip(&cells)
                .filter(|(_, v)| !v.is_empty())
                .map(|(k, v)| format!("{k}: {v}\n"))
                .collect();
            std::fs::create_dir_all(root.join(project)).unwrap();
            std::fs::write(root.join(project).join(format!("{}.md", cell("id"))), body).unwrap();
        }
        TestAsks(root)
    }
}

impl Drop for TestAsks {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
