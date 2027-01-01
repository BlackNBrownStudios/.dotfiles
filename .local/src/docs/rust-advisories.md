# Rust advisories

`.github/workflows/advisories.yml` runs daily at 06:23 UTC and by hand with `gh workflow run advisories.yml --ref <branch>`. It loads the shared Rust CI image, whose `tests/Dockerfile` pins cargo-deny, and checks the workspace lockfile with `cargo deny --locked --all-features check advisories`. It fetches the current RustSec database on each run. There is no pull request or merge queue trigger, and `.config/ci/run-classes.toml` classes it maintenance.

Before checking the workspace, `tests/advisories.sh --self-test` must reject the deliberately vulnerable smallvec 0.6.13 lockfile with RUSTSEC-2021-0003. It reads metadata without compiling the fixture. A failed scan stays a failed workflow in the run ledger and follows [red handling](ci.md#red-handling). For a red, read the advisory ID and affected dependency in the run log, update the dependency and lockfile in their owning crate, then dispatch the scan again. A database or registry fetch error also fails the run; its log distinguishes it from an advisory.

