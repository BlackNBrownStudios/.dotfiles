//! `agent-core store-sync <verb>`: store-sync's git-object rules ([`crate::store_sync`]) for the bash engine, which
//! calls them through its `rs` with STORE, SYNC_DIR, HOST_TAG and STORE_SYNC_BIN set.
//!
//! - `merge-ask B O T P`, `merge-hold B O T P`: git's `ask` and `hold` merge drivers; 0 with the merge in O, 1 a
//!   conflict
//! - `keep-ours THEIRS PATH [KEYS]`: merge-item's last resort, the other copy kept under lost/
//! - `settle-twins REF BASE MERGED MSG`: the merge to fast-forward to (empty for none) on line 1, then each open
//!   copy it dropped
//! - `conflict-twins REF TREE PATH...`: `<twin> <side> <kept>` for each conflict path that is a moved twin
//! - `ready`: exit 0, so the engine knows this build runs before a merge whose drivers need it

use std::io::Write;
use std::path::Path;

use super::{print_lines, usage};
use crate::store_sync::{keep_ours, merge_ask, merge_hold, twins, Ctx};

/// The engine's die: exit 2 and why, under its name.
const EX_DIE: i32 = 2; // mechanism: store-sync's die code, the exit its drivers' callers read

pub fn run(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let Some((&verb, rest)) = a.split_first() else {
        return usage("store-sync: no verb");
    };
    let ctx = match Ctx::from_env() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("store-sync: {e}");
            return EX_DIE;
        }
    };
    match (verb, rest) {
        ("merge-ask" | "merge-hold", [b, o, t, p]) => {
            let f = if verb == "merge-ask" { merge_ask::merge } else { merge_hold::merge };
            f(&ctx, Path::new(b), Path::new(o), Path::new(t), p)
        }
        ("merge-ask" | "merge-hold", _) => {
            eprintln!("store-sync: {verb} needs <base> <ours> <theirs> <path>");
            EX_DIE
        }
        ("ready", []) => 0,
        ("keep-ours", [t, p]) => keep_ours(&ctx, Path::new(t), p, ""),
        ("keep-ours", [t, p, k]) => keep_ours(&ctx, Path::new(t), p, k),
        ("settle-twins", [rf, base, merged, msg]) => {
            let (m, dropped) = twins::settle(&ctx, rf, base, merged, msg);
            let mut out = std::io::stdout().lock();
            let _ = out.write_all(&twins::settle_lines(m, dropped));
            let _ = out.flush();
            0
        }
        ("conflict-twins", [rf, tree, paths @ ..]) => {
            let paths: Vec<String> = paths.iter().map(|p| p.to_string()).collect();
            print_lines(twins::conflict_twins(&ctx, rf, tree, &paths))
        }
        _ => usage(
            "store-sync: ready | merge-ask|merge-hold B O T P | keep-ours THEIRS PATH [KEYS] | settle-twins REF BASE MERGED MSG | conflict-twins REF TREE PATH...",
        ),
    }
}

#[cfg(test)]
mod tests {
    fn code(a: &[&str]) -> i32 {
        super::run(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn no_verb_is_the_usage_error() {
        assert_eq!(code(&[]), fleet_base::EX_USAGE);
    }
}
