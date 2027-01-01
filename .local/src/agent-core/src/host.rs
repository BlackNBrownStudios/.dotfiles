//! This machine's name: the kernel's, its short form, and the fleet name a start, a lease and a log
//! segment ([`crate::seglog`]) carry.

extern "C" {
    fn gethostname(name: *mut std::ffi::c_char, len: usize) -> i32;
}

/// The kernel's name for this machine, as `uname -n` prints it. gethostname(2), not /proc, so the mac-mini
/// (no /proc) names itself too.
pub fn host_name() -> String {
    // mechanism: past the longest name the kernels give (64, 255 on macOS)
    let mut buf = [0u8; 256];
    // SAFETY: gethostname writes at most `buf.len()` bytes into the buffer we own.
    if unsafe { gethostname(buf.as_mut_ptr().cast(), buf.len()) } != 0 {
        return String::new();
    }
    let end = buf.iter().position(|b| *b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..end]).into_owned()
}

/// [`host_name`] up to its first dot, as `hostname -s` prints it.
pub fn short_name() -> String {
    let name = host_name();
    name.split('.').next().unwrap_or_default().to_string()
}

/// This machine's fleet name: FLEET_HOST, else its short name (fleet-hosts.sh).
pub fn this_host() -> String {
    std::env::var("FLEET_HOST")
        .ok()
        .filter(|h| !h.is_empty())
        .unwrap_or_else(short_name)
}
