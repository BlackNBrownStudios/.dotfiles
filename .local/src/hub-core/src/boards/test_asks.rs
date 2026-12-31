use agent_core::scratch::Scratch;

/// A throwaway ask store for tests: each line of `tsv` (an `agent-ask list` row) is one ask file,
/// its cells named by fleet's `list::COLUMNS`. Removed on drop.
pub(crate) fn test_asks(tag: &str, tsv: &str) -> Scratch {
    let root = Scratch::new(&format!("hub-core-asks-{tag}"));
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
    root
}
