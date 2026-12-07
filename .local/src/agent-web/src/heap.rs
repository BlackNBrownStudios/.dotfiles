//! The allocator's shape for this process. glibc's malloc gives a thread that allocates under
//! contention an arena of its own, up to eight a core, and keeps what is freed in that arena. Every
//! read here refreshes on a blocking-pool thread and allocates its buffers there, so the freed
//! memory spread over tens of arenas and stayed resident: on 2026-12-07 a probe held 340 MB live
//! in 1011 MB of arenas, and its RSS grew with each refresh (agent-web-bug-bash-1207). With two
//! arenas the same load held the same live memory in 531 MB, flat, at the same latency.

/// How many malloc arenas the process may use.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
const ARENAS: std::ffi::c_int = 2; // mechanism: measured for this process (above), no operator choice

/// `M_ARENA_MAX`, glibc's `mallopt` parameter for the arena count (malloc.h).
#[cfg(all(target_os = "linux", target_env = "gnu"))]
const M_ARENA_MAX: std::ffi::c_int = -8;

/// Caps glibc's malloc at `ARENAS` arenas; true when it took. Call it before any other thread
/// starts, so none has made an arena of its own. Elsewhere there is no glibc to tune, and this
/// does nothing.
pub fn cap_arenas() -> bool {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        extern "C" {
            fn mallopt(param: std::ffi::c_int, value: std::ffi::c_int) -> std::ffi::c_int;
        }
        // SAFETY: mallopt sets one malloc tunable and takes no pointers.
        unsafe { mallopt(M_ARENA_MAX, ARENAS) == 1 }
    }
    #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
    {
        false
    }
}

/// The server's tokio runtime, built after `cap_arenas`, so none of its threads has made an arena
/// of its own.
pub fn runtime() -> std::io::Result<tokio::runtime::Runtime> {
    if !cap_arenas() && cfg!(all(target_os = "linux", target_env = "gnu")) {
        eprintln!("agent-web: glibc refused the malloc arena cap; freed memory may stay resident");
    }
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
}

#[cfg(test)]
mod tests {
    #[test]
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    fn glibc_takes_the_arena_cap() {
        assert!(super::cap_arenas());
    }
}
