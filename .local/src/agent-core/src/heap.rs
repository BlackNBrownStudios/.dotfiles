//! The allocator's shape for a long-running view. glibc's malloc gives a thread that allocates
//! under contention an arena of its own, up to eight a core, and keeps what is freed in that arena.
//! agent-web refreshes each reader on a blocking-pool thread and the hub TUI on a thread of its
//! own, so the freed memory spread over tens of arenas and stayed resident: on 2026-12-07 an
//! agent-web probe held 340 MB live in 1011 MB of arenas (agent-web-bug-bash-1207), and on
//! 2026-12-08 razer's hub held 1055 MB of its 1394 MB RSS in eighteen 64 MB arena heaps (ar-8352).
//! With two arenas agent-web held the same live memory in 531 MB, flat, at the same latency.

/// How many malloc arenas the process may use.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
const ARENAS: std::ffi::c_int = 2; // mechanism: measured on agent-web (above) and taken for the hub, no operator choice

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

/// `cap_arenas`, with a line on stderr from `who` when glibc refuses it. A false return on a
/// platform with no glibc is no refusal and says nothing.
pub fn cap_arenas_or_say(who: &str) {
    if !cap_arenas() && cfg!(all(target_os = "linux", target_env = "gnu")) {
        eprintln!("{who}: glibc refused the malloc arena cap; freed memory may stay resident");
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    fn glibc_takes_the_arena_cap() {
        assert!(super::cap_arenas());
    }
}
