//! agent-core: the CLI bash calls for logic ported to Rust (a runner's verdict and
//! outcome, the fleet roster's reads, the dispatch wakes, the project registry's verbs, and the live
//! sessions, transcript and state document reads, the prompt renderer, the test picker's uncomment, and audit.sh's,
//! fleet-dispatch's machine-mode level and scale, and capabilities.sh's wrappers). There is no bash tool behind it, so
//! `--version` says `bash none`. Its groups: [`fleet::core_cli`], and
//! `hosts worker-panel`: [`fleet::sessions::worker_panel`].

fn main() {
    fleet::front::main_native("agent-core", fleet::sessions::worker_panel::front)
}
