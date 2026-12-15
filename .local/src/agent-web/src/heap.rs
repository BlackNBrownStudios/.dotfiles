//! The server's runtime, built once the malloc arena cap (`agent_core::heap`) is set.

/// The server's tokio runtime, built after `cap_arenas`, so none of its threads has made an arena
/// of its own.
pub fn runtime() -> std::io::Result<tokio::runtime::Runtime> {
    agent_core::heap::cap_arenas_or_say("agent-web");
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
}
