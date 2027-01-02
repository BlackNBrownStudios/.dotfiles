//! How many sessions a machine's memory and pace hold: its memory as `fleet-dispatch mem` prints it
//! (each worker's probe runs that verb there), the room above its floors, and the starts its load
//! still takes. place.rs reads the room of every machine in a pass's table from here.

use super::hosts::mem_figure;
use crate::ask::sys::{run, Opt};
use agent_core::fmt::noun;
use fleet_base::clock;
use fleet_store::dispatch_conf::Conf;
use fleet_store::hosts::{lease_held, lease_tool};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

/// One settled session, kB, before any was measured on the fleet: 1 GiB.
const SESSION_KB: i64 = 1_048_576; // mechanism: the guess a machine with no settled session is divided by

/// What a machine keeps free, from the conf the bash entry read.
#[derive(Clone, Debug)]
pub(crate) struct Knobs {
    /// Percent of memory kept free, as the conf writes it (the why names it).
    pub floor_pct: String,
    /// What live sessions may grow by together, MiB: the least floor of a slice.
    pub burst_mib: f64,
    /// What a session holds by the end of the settle window, MiB: the charge of a young session and
    /// of a start, when it is more than the settled mean; 0 charges the mean alone.
    pub young_mib: f64,
    pub settle_s: f64,
    /// Load per core the pace holds.
    pub max_load: String,
}

impl Knobs {
    /// From the dispatch conf (its environment, live setting or conf line), so an op reads the same
    /// figures whoever started it; a figure that is missing or no number refuses.
    pub fn load() -> Result<Knobs, String> {
        let conf = Conf::load()?;
        let number = |k: &str, v: String| {
            v.parse::<f64>()
                .map(|_| v.clone())
                .map_err(|_| format!("{k} is no number ({v:?})"))
        };
        let figure = |k: &str| number(k, conf.need(k)?);
        let of = |k: &str| figure(k).map(|v| super::pace::num(&v));
        Ok(Knobs {
            floor_pct: figure("DISPATCH_HOST_MEM_MIN_PCT")?,
            burst_mib: of("DISPATCH_SLICE_BURST_MIB")?,
            young_mib: of("DISPATCH_YOUNG_SESSION_MIB")?,
            settle_s: super::pace::num(&number("WAKE_SETTLE_MIN", conf.wake_settle_min()?)?) * 60.0,
            max_load: number("DISPATCH_MAX_LOAD", conf.max_load()?)?,
        })
    }
}

// ---- the `mem` verb ----

/// A cgroup's non-reclaimable memory in kB: memory.current less its file LRU and reclaimable slab,
/// the part MemAvailable does not count as free. With `ws` the active file LRU stays charged (the
/// working set: the binaries a full slice re-reads, so evicting it is the thrash, not room). None
/// when the cgroup has no memory controller.
fn cg_kb(dir: &Path, ws: bool) -> Option<i64> {
    let current = whole(fs::read_to_string(dir.join("memory.current")).ok()?.trim())?;
    let stat = fs::read_to_string(dir.join("memory.stat")).unwrap_or_default();
    let mut free = stat_of(&stat, "inactive_file") + stat_of(&stat, "slab_reclaimable");
    if !ws {
        free += stat_of(&stat, "active_file");
    }
    Some((current - free).max(0) / 1024)
}

fn whole(s: &str) -> Option<i64> {
    agent_core::whole(s).and_then(|n| n.try_into().ok())
}

fn stat_of(stat: &str, key: &str) -> i64 {
    stat.lines()
        .filter_map(|l| l.split_once(' '))
        .find(|(k, _)| *k == key)
        .and_then(|(_, v)| whole(v.trim()))
        .unwrap_or(0)
}

/// The dispatched sessions' cgroups: each agent-*.scope under the user manager's app.slice.
fn scopes(app: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = fs::read_dir(app)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            name.starts_with("agent-") && name.ends_with(".scope") && p.is_dir()
        })
        .collect();
    dirs.sort();
    dirs
}

/// This machine's memory as a start reads it: one line `mem <MemTotal kB> <MemAvailable kB>
/// <pods kB|-> <slice max kB|-> <slice kB|-> <reserve kB> <slice shmem kB|->`, then
/// `s <kB> <age s>` for each dispatched session.
///
/// Every kB is non-reclaimable (`cg_kb`). pods is the k3s pods' cgroup (kubepods.slice, or kubepods
/// under the cgroupfs driver), `-` on a machine that is no node. slice is the login user's slice,
/// whose MemoryMax holds every pane and session; a fleet-agent container has none, so there it is
/// the container's own cgroup, whose memory.max is the limit and not the host's MemAvailable. With a
/// session live the slice's active file pages stay charged: hp-victus's 9G slice read 6 free with
/// them netted off, then thrashed to load 175 (ar-8758); with none live an idle build cache must not
/// stall dispatch. A session is an agent-*.scope, aged from its start as `starts` reads it from
/// systemd (`scope_starts`), which owns it. A scope with no start (systemctl failed, or no timestamp
/// yet) is named on stderr and reads 0 s old, so it is charged as young: dropping it would let a pass
/// start into memory its sessions are about to take (ar-12171 /code-review high).
/// Its cgroup directory's mtime is no start: cgroupfs moves it long after, and on cachyos-x8664-main
/// all 33 scopes read 31 s old at once while systemd showed the youngest 534 s old, so dispatch
/// charged each as young and gave 0 of 34 slots with 87 GiB available (2026-12-29, ar-12171).
/// reserve is what the fleet lease's singleton units hold on the machine holding it, room for each
/// to double: sessions filled razer-laptop and agent-web was OOM-killed 20 times on 2026-12-07
/// (ar-7433). shmem is tmpfs already counted in the slice: with no swap it never pages out, and a
/// leaked /tmp held 11 of razer's 20 GiB while every pass read 0 room (ar-10135).
fn section(
    cg: &Path,
    meminfo: &str,
    uid: &str,
    now: i64,
    reserve: i64,
    starts: impl FnOnce() -> HashMap<String, i64>,
) -> String {
    let mut slice = cg.join(format!("user.slice/user-{uid}.slice"));
    let app = slice.join(format!("user@{uid}.service/app.slice"));
    let dash = |v: Option<i64>| v.map_or("-".to_string(), |n| n.to_string());
    let live = scopes(&app);
    let pods = ["kubepods.slice", "kubepods"]
        .iter()
        .find_map(|d| cg_kb(&cg.join(d), false));
    let mut held = cg_kb(&slice, !live.is_empty());
    if held.is_none() {
        slice = cg.to_path_buf();
        held = cg_kb(&slice, !live.is_empty());
    }
    let read = |f: &str| fs::read_to_string(slice.join(f)).unwrap_or_default();
    let max = held.and_then(|_| whole(read("memory.max").trim()).map(|b| b / 1024));
    let shmem = held.map(|_| stat_of(&read("memory.stat"), "shmem") / 1024);
    let kb = |key: &str| {
        let l = meminfo.lines().find_map(|l| l.strip_prefix(key))?;
        whole(l.split_whitespace().next()?)
    };
    let mut out = String::new();
    if let Some(total) = kb("MemTotal:").filter(|t| *t > 0) {
        out = format!(
            "mem {total} {} {} {} {} {reserve} {}\n",
            kb("MemAvailable:").map_or(String::new(), |a| a.to_string()),
            dash(pods),
            dash(max),
            dash(held),
            dash(shmem)
        );
    }
    let born = if live.is_empty() {
        HashMap::new()
    } else {
        starts()
    };
    for dir in &live {
        let name = dir.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let born = born.get(name).copied().unwrap_or_else(|| {
            eprintln!(
                "fleet-dispatch mem: systemd has no start for {name}, so it reads as just started"
            );
            now
        });
        if let Some(kb) = cg_kb(dir, false) {
            out += &format!("s {kb} {}\n", now - born);
        }
    }
    out
}

/// Each agent-*.scope's start epoch, by unit name, in `show` (`systemctl --user show
/// 'agent-*.scope' -p Id,ActiveEnterTimestamp --timestamp=unix`, blank-line-separated blocks); a
/// unit with no timestamp is left out.
fn scope_starts(show: &str) -> HashMap<String, i64> {
    fleet_base::systemd::show_by_id(show)
        .into_iter()
        .filter_map(|(id, p)| Some((id, p.epoch("ActiveEnterTimestamp")?)))
        .collect()
}

/// This machine's agent-*.scope starts from systemd (`scope_starts`); none when the show fails.
fn systemd_starts() -> HashMap<String, i64> {
    let show = [
        "systemctl",
        "--user",
        "show",
        "agent-*.scope",
        "-p",
        "Id,ActiveEnterTimestamp",
        "--timestamp=unix",
    ];
    let r = run(&show, &Opt::quiet());
    if r.code != 0 {
        eprintln!(
            "fleet-dispatch mem: systemctl --user show agent-*.scope exited {}",
            r.code
        );
    }
    scope_starts(&r.out)
}

/// This machine's section, now. DISPATCH_CGROUP and DISPATCH_MEMINFO point it at another tree (tests).
pub(crate) fn this_machine() -> String {
    let at = |k: &str, dflt: &str| {
        PathBuf::from(fleet_base::env_set(k).unwrap_or_else(|| dflt.to_string()))
    };
    let cg = at("DISPATCH_CGROUP", "/sys/fs/cgroup");
    let meminfo = fs::read_to_string(at("DISPATCH_MEMINFO", "/proc/meminfo")).unwrap_or_default();
    let uid = agent_core::procmap::euid().to_string();
    section(
        &cg,
        &meminfo,
        &uid,
        clock::now(),
        reserve(&cg),
        systemd_starts,
    )
}

/// What the lease's singleton units hold here, kB; 0 on a machine that does not hold the lease.
fn reserve(cg: &Path) -> i64 {
    if !lease_held() {
        return 0;
    }
    let units = run(&[&lease_tool(), "units"], &Opt::quiet()).out;
    units
        .lines()
        .filter_map(|unit| {
            let show = [
                "systemctl",
                "--user",
                "show",
                "-p",
                "ControlGroup",
                "--value",
                unit,
            ];
            let group = run(&show, &Opt::quiet()).out;
            let group = group.trim().trim_start_matches('/');
            (!group.is_empty()).then(|| cg_kb(&cg.join(group), false))?
        })
        .sum()
}

/// `fleet-dispatch mem`: `section` of this machine, which the dispatching machine's probe reads.
pub fn verb(_: &[String]) -> i32 {
    print!("{}", this_machine());
    0
}

// ---- the room ----

/// The sessions one machine's memory holds now.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Room {
    pub slots: i64,
    /// How many of its sessions are young (started within the settle window).
    pub young: i64,
    /// The cores its newest sessions hold until its 1-min load shows them (load.rs `unseen`).
    pub unseen: f64,
    /// The room left, percent of its bound's capacity above the floor.
    pub share: i64,
    pub why: String,
}

fn gib(kb: f64) -> String {
    format!("{:.1}", kb / 1_048_576.0)
}

/// `session` for one, `sessions` for any other count, a room below 0 among them.
pub(crate) fn session_noun(n: i64) -> &'static str {
    noun(n.try_into().unwrap_or(0), "session", "sessions")
}

/// One `fleet-dispatch mem` section's `mem` line, its figures in kB.
struct Head<'a> {
    f: Vec<&'a str>,
}

impl Head<'_> {
    fn field(&self, i: usize) -> &str {
        self.f.get(i).copied().unwrap_or("")
    }

    fn n(&self, i: usize) -> f64 {
        super::pace::num(self.field(i))
    }

    fn total(&self) -> f64 {
        self.n(1)
    }

    /// What the slice holds.
    fn held(&self) -> f64 {
        self.n(5)
    }

    /// What the lease singletons keep.
    fn reserve(&self) -> f64 {
        self.n(6)
    }
}

/// One limit on a machine's sessions: what it leaves before the young sessions and the reserve, the
/// most it could leave, and what it is.
struct Bound {
    room: f64,
    cap: f64,
    why: String,
}

/// MemAvailable above the percent floor of MemTotal, less what the pods book but do not use: the
/// booking less their own memory, all of it when that is unread. A booking taken whole off a
/// MemAvailable that already counts what the pods use read hp-victus's 52% free as under the floor
/// (2026-12-08).
fn machine_bound(h: &Head, booked: f64, k: &Knobs) -> Bound {
    let keep = h.total() * super::pace::num(&k.floor_pct) / 100.0;
    let used = if h.field(3) == "-" { 0.0 } else { h.n(3) };
    let unused = (booked - used).max(0.0);
    let mut why = format!(
        "{} GiB available less the {}% floor ({})",
        gib(h.n(2)),
        k.floor_pct,
        gib(keep)
    );
    if unused > 0.0 {
        why += &format!(", the {} its k3s pods book but do not use", gib(unused));
    }
    Bound {
        room: h.n(2) - keep - unused,
        cap: h.total() - keep,
        why,
    }
}

/// The slice's MemoryMax above its own floor less what the slice holds, None for a slice with no
/// max. Its floor is the larger of the same percent and the burst, what live sessions grow by
/// together: that growth does not shrink with the slice, so 20% of hp-victus's 6G kept 1.2 GiB for
/// bursts of 4 and systemd-oomd killed its sessions (ar-11356). When tmpfs is over a quarter of what
/// it holds, the why names the tmpfs (ar-10135); an older worker sends no shmem field.
fn slice_bound(h: &Head, k: &Knobs) -> Option<Bound> {
    if h.field(4) == "-" {
        return None;
    }
    let (max, held) = (h.n(4), h.held());
    let keep = (max * super::pace::num(&k.floor_pct) / 100.0).max(k.burst_mib * 1024.0);
    let mut why = format!(
        "its slice MemoryMax {} GiB less the {} floor and the {} it holds",
        gib(max),
        gib(keep),
        gib(held)
    );
    if whole(h.field(7)).is_some_and(|t| t as f64 * 4.0 > held) {
        why += &format!(", {} of it tmpfs (/tmp, /dev/shm)", gib(h.n(7)));
    }
    Some(Bound {
        room: max - keep - held,
        cap: max - keep,
        why,
    })
}

/// How many sessions of the section are younger than `settle_s`, and what they have yet to grow to
/// `figure`.
fn young_sessions(mem: &str, figure: f64, settle_s: f64) -> (i64, f64) {
    let sizes = |l: &str| match l.split_whitespace().collect::<Vec<_>>()[..] {
        ["s", kb, age, ..] => Some((super::pace::num(kb), super::pace::num(age))),
        _ => None,
    };
    mem.lines()
        .filter_map(sizes)
        .filter(|(_, age)| *age < settle_s)
        .fold((0, 0.0), |(n, owed), (kb, _)| {
            (n + 1, owed + (figure - kb).max(0.0))
        })
}

/// The room in one `fleet-dispatch mem` section, `booked` kB of requests its k3s pods book there and
/// `fleet` the fleet's figure for one settled session when it has none of its own.
///
/// It is the lesser of the machine's bound and its slice's. From either, each young session is
/// charged the charge less what it holds yet, and the lease singletons' reserve comes off; the rest
/// is divided by the charge. The charge is the larger of the settled figure and what a session holds
/// by the end of the settle window (DISPATCH_YOUNG_SESSION_MIB): a start grows past 2 GiB within
/// minutes, and charging the settled mean, about 190 MiB, let razer-laptop take 11 starts from 24
/// sessions at 4.4 GiB, which reached 15.6 GiB while systemd-oomd killed 5 (2026-12-28, hc-2393).
pub(crate) fn mem_room(mem: &str, booked: f64, fleet: Option<i64>, k: &Knobs) -> Room {
    let mut lines = mem
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>());
    let h = Head {
        f: lines
            .rfind(|f| f.first() == Some(&"mem"))
            .unwrap_or_default(),
    };
    if h.total() == 0.0 {
        return Room {
            slots: 0,
            young: 0,
            unseen: 0.0,
            share: 0,
            why: "reported no memory (fleet-dispatch mem; an older fleet-dispatch there: pull its ~/.dotfiles)".into(),
        };
    }
    let figure = (mem_figure(mem, k.settle_s).or(fleet).unwrap_or(SESSION_KB) as f64)
        .max(k.young_mib * 1024.0);
    let (young, owed) = young_sessions(mem, figure, k.settle_s);
    let machine = machine_bound(&h, booked, k);
    let Bound { room, cap, mut why } = match slice_bound(&h, k) {
        Some(slice) if slice.room < machine.room => slice,
        _ => machine,
    };
    if owed > 0.0 {
        let s = session_noun(young);
        why += &format!(", {} charged to {young} young {s}", gib(owed));
    }
    if h.reserve() > 0.0 {
        why += &format!(", {} kept for the lease singletons", gib(h.reserve()));
    }
    let room = (room - owed - h.reserve()).max(0.0);
    let slots = (room / figure) as i64;
    why += &format!(
        ": {} GiB, {slots} {} of {} MiB",
        gib(room),
        session_noun(slots),
        (figure / 1024.0) as i64
    );
    let share = if room > 0.0 {
        (room * 100.0 / cap) as i64
    } else {
        0
    };
    Room {
        slots,
        young,
        unseen: unseen_cores(mem),
        share,
        why,
    }
}

/// The cores a section's sessions hold until the machine's 1-min load shows them.
fn unseen_cores(mem: &str) -> f64 {
    mem.lines()
        .filter_map(|l| {
            l.strip_prefix("s ")?
                .split_whitespace()
                .nth(1)?
                .parse()
                .ok()
        })
        // from 0.0: the empty f64 sum is -0.0, which the room's text would print
        .fold(0.0, |held, age: f64| held + super::load::unseen(age, None))
}

/// The sessions the pace holds on a machine now: a start for each core left under it, less the load,
/// the cores its pods book and those its newest sessions hold unseen.
pub(crate) fn cpu_slots(load: f64, cores: f64, booked: f64, unseen: f64, k: &Knobs) -> i64 {
    let room = super::pace::num(&k.max_load) * cores - load - booked - unseen;
    (room as i64).max(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{write, Scratch};

    fn knobs() -> Knobs {
        Knobs {
            floor_pct: "20".into(),
            burst_mib: 1024.0, // under every slice's 20% here; the burst case sets its own
            young_mib: 0.0,    // the settled mean alone; the young case sets its own
            settle_s: 300.0,
            max_load: "0.7".into(),
        }
    }

    fn room(mem: &str, booked: f64) -> Room {
        mem_room(mem, booked, None, &knobs())
    }

    // hp-victus 2026-12-08, kB: 52% available, its pods booking 15.34 GB and holding 12.57 GB.
    const HPV: &str = "mem 32536540 17162760 12275390";
    const HPV_BOOKED: f64 = 14_980_468.0;

    #[test]
    fn a_node_s_pods_take_only_what_they_book_and_do_not_hold() {
        let r = room(&format!("{HPV} - - 0"), HPV_BOOKED);
        assert_eq!((r.slots, r.young, r.share), (7, 0, 30));
        assert_eq!(r.why, "16.4 GiB available less the 20% floor (6.2), the 2.6 its k3s pods book but do not use: 7.6 GiB, 7 sessions of 1024 MiB");
        // Its agent_mem slice (9 GiB MemoryMax, 2 GiB held) is the tighter bound.
        let r = room(&format!("{HPV} 9437184 2097152 0"), HPV_BOOKED);
        assert_eq!((r.slots, r.young, r.share), (5, 0, 72));
        assert_eq!(r.why, "its slice MemoryMax 9.0 GiB less the 1.8 floor and the 2.0 it holds: 5.2 GiB, 5 sessions of 1024 MiB");
    }

    #[test]
    fn a_booking_no_pod_holds_or_unread_comes_off_whole() {
        // NEGATIVE CONTROL: the same booking with the pods holding none of it, on 25% free.
        let r = room("mem 32536540 8134135 0 - - 0", HPV_BOOKED);
        assert_eq!((r.slots, r.share), (0, 0));
        assert!(r.why.starts_with("7.8 GiB available less the 20% floor (6.2), the 14.3 its k3s pods book but do not use: 0.0 GiB, 0 sessions"), "{}", r.why);
        assert_eq!(room("mem 32536540 8134135 - - - 0", HPV_BOOKED).slots, 0);
        assert_eq!(room("mem 32536540 8134135 - - - 0", 0.0).slots, 1);
    }

    #[test]
    fn a_machine_under_the_memory_floor_has_no_room_and_the_floor_is_the_knob() {
        // 14.3% of 64 GiB available: under the 20% floor, 1.5 GiB over a 12% one.
        let at = |floor: &str| {
            let k = Knobs {
                floor_pct: floor.into(),
                ..knobs()
            };
            mem_room("mem 67108864 9625927 - - - 0", 0.0, None, &k).slots
        };
        assert_eq!((at("20"), at("12")), (0, 1));
    }

    #[test]
    fn a_slice_keeps_what_its_sessions_grow_by_together_not_a_percent_of_a_small_slice() {
        let at = |mem: &str, burst: f64| {
            let k = Knobs {
                burst_mib: burst,
                ..knobs()
            };
            mem_room(mem, 0.0, None, &k)
        };
        // hp-victus 2026-12-22 08:57: a 6 GiB slice holding 4.1, its settled sessions at 97 MiB.
        let full = "mem 32536540 23341452 2793647 6291456 4327327 0 109996\ns 99328 3600";
        let r = at(full, 4096.0);
        assert_eq!((r.slots, r.share), (0, 0));
        assert!(r.why.starts_with("its slice MemoryMax 6.0 GiB less the 4.0 floor and the 4.1 it holds: 0.0 GiB, 0 sessions"), "{}", r.why);
        let r = at(
            "mem 32536540 23341452 2793647 6291456 1048576 0 0\ns 99328 3600",
            4096.0,
        );
        assert_eq!((r.slots, r.share), (10, 50));
        // NEGATIVE CONTROL: with no burst kept, the 29 sessions' slice read room for 7 more.
        assert_eq!(at(full, 0.0).slots, 7);
        // razer-laptop's 20 GiB slice: its 20% is the burst already, so its room does not move.
        let razer = "mem 32113908 25381116 180595 20971520 8374529 1360399 889320\ns 91136 3600";
        assert_eq!(at(razer, 4096.0), at(razer, 0.0));
        assert!(at(razer, 4096.0)
            .why
            .contains("its slice MemoryMax 20.0 GiB less the 4.0 floor"));
    }

    #[test]
    fn a_young_session_is_charged_the_settled_mean_less_what_it_holds() {
        let one = "mem 10485760 8388608 - - - 0\ns 524288 3600";
        assert_eq!(room(one, 0.0).slots, 12);
        let r = room(&format!("{one}\ns 102400 30\ns 102400 30"), 0.0);
        assert_eq!((r.slots, r.young), (10, 2));
        assert!(
            r.why
                .contains(", 0.8 charged to 2 young sessions: 5.2 GiB, 10 sessions of 512 MiB"),
            "{}",
            r.why
        );
        // One already past the mean is charged nothing.
        let r = room(&format!("{one}\ns 900000 30"), 0.0);
        assert_eq!((r.slots, r.young), (12, 1));
    }

    #[test]
    fn a_start_is_charged_what_a_session_holds_by_the_end_of_the_settle_window_razer_2026_12_28() {
        let at = |mem: &str, young: f64| {
            let k = Knobs {
                burst_mib: 4096.0,
                young_mib: young,
                ..knobs()
            };
            mem_room(mem, 0.0, None, &k)
        };
        // razer-laptop 18:00Z: a 20 GiB slice holding 4.4 GiB in 24 settled sessions (190 MiB each).
        let settled = "s 194560 3600\n".repeat(24);
        let razer = format!("mem 32113908 25381116 - 20971520 4613734 0 0\n{settled}");
        let r = at(&razer, 2730.0);
        assert_eq!((r.slots, r.young), (4, 0));
        assert!(
            r.why.ends_with(
                "less the 4.0 floor and the 4.4 it holds: 11.6 GiB, 4 sessions of 2730 MiB"
            ),
            "{}",
            r.why
        );
        // NEGATIVE CONTROL: charged the settled mean, the same slice read room for 62.
        assert_eq!(at(&razer, 0.0).slots, 62);
        // Two started a minute ago at 200 MiB are each charged the rest of the 2730.
        let r = at(&format!("{razer}s 204800 60\ns 204800 60\n"), 2730.0);
        assert_eq!((r.slots, r.young), (2, 2));
        assert!(
            r.why.contains(", 4.9 charged to 2 young sessions: "),
            "{}",
            r.why
        );
        // A host whose settled sessions are larger than the charge keeps its own figure.
        let big = "mem 32113908 25381116 - 20971520 6291456 0 0\ns 3145728 3600\ns 3145728 3600";
        assert_eq!(at(big, 2730.0), at(big, 0.0));
    }

    #[test]
    fn the_reserve_comes_off_and_a_machine_with_no_memory_line_has_no_room() {
        let want = "8.0 GiB available less the 20% floor (2.0), 2.0 kept for the lease singletons: 4.0 GiB, 4 sessions of 1024 MiB";
        // Settled sessions reading 0 kB are no figure: the 1 GiB guess, never a division by 0.
        for mem in [
            "mem 10485760 8388608 - - - 2097152",
            "mem 10485760 8388608 - - - 2097152\ns 0 3600",
        ] {
            let r = room(mem, 0.0);
            assert_eq!((r.slots, r.share, r.why.as_str()), (4, 50, want));
        }
        let r = room("", 0.0);
        assert_eq!((r.slots, r.young, r.share), (0, 0, 0));
        assert!(r.why.starts_with("reported no memory ("));
    }

    #[test]
    fn tmpfs_over_a_quarter_of_a_full_slice_is_named() {
        let slice = |shm: &str| {
            room(
                &format!("mem 32113908 25381116 - 20971520 16777216 0{shm}"),
                0.0,
            )
            .why
        };
        assert!(slice(" 11534336").contains("it holds, 11.0 of it tmpfs (/tmp, /dev/shm)"));
        // NEGATIVE CONTROL: a small tmpfs, and an older worker that sends no shmem field.
        assert!(!slice(" 1048576").contains("tmpfs"));
        assert!(!slice("").contains("tmpfs"));
    }

    #[test]
    fn the_pace_holds_a_start_for_each_core_its_load_and_unseen_sessions_leave() {
        let k = knobs();
        assert_eq!(cpu_slots(2.0, 20.0, 0.0, 0.0, &k), 12);
        assert_eq!(cpu_slots(2.0, 20.0, 4.0, 2.0, &k), 6);
        assert_eq!(cpu_slots(30.0, 20.0, 0.0, 0.0, &k), 0);
        // A session is unseen by its age: a new one holds a core, one 5 min old is in the load.
        let at = |ages: &str| room(&format!("mem 10485760 8388608 - - - 0{ages}"), 0.0).unseen;
        assert_eq!(at("\ns 1024 0\ns 1024 0"), 2.0);
        assert!(at("\ns 1024 300\ns 1024 3600") < 0.01);
        assert_eq!(format!("{:.1}", at("")), "0.0");
    }

    const MEMINFO: &str =
        "MemTotal:       32536540 kB\nMemFree: 1 kB\nMemAvailable:   17162760 kB\n";

    fn group(dir: &Path, current: u64, stat: &str, max: &str) {
        write(&dir.join("memory.current"), &format!("{current}\n"));
        write(&dir.join("memory.stat"), stat);
        write(&dir.join("memory.max"), &format!("{max}\n"));
    }

    #[test]
    fn the_verb_reads_the_pods_the_slice_and_each_session_from_the_cgroup_tree() {
        let t = Scratch::new("dispatch-mem");
        let cg = t.0.clone();
        let slice = cg.join("user.slice/user-7.slice");
        let stat =
            "active_file 1048576\ninactive_file 1048576\nslab_reclaimable 1024\nshmem 2048\n";
        group(&cg.join("kubepods"), 10_485_760, stat, "max");
        group(&slice, 20_971_520, stat, "1073741824");
        // None live: the active file cache nets off the slice.
        let unasked = || -> HashMap<String, i64> { panic!("no session, so no systemd call") };
        assert_eq!(
            section(&cg, MEMINFO, "7", 0, 5, unasked),
            "mem 32536540 17162760 8191 1048576 18431 5 2\n"
        );
        // A session live keeps the slice's working set charged, and is a line of its own.
        let scope = slice.join("user@7.service/app.slice/agent-a.scope");
        group(&scope, 4_194_304, "", "max");
        let starts = || HashMap::from([("agent-a.scope".to_string(), 1_000)]);
        assert_eq!(
            section(&cg, MEMINFO, "7", 1_040, 0, starts),
            "mem 32536540 17162760 8191 1048576 19455 0 2\ns 4096 40\n"
        );
    }

    #[test]
    fn a_session_is_aged_from_its_systemd_start_not_its_fresh_cgroup_mtime_ar_12171() {
        let t = Scratch::new("dispatch-mem-age");
        let app = t.0.join("user.slice/user-7.slice/user@7.service/app.slice");
        group(&t.0.join("user.slice/user-7.slice"), 20_971_520, "", "max");
        // Both directories are made now, so their mtimes read 0 s old.
        group(&app.join("agent-old.scope"), 4_194_304, "", "max");
        group(&app.join("agent-new.scope"), 4_194_304, "", "max");
        let now = clock::now();
        let show = format!(
            "Id=agent-old.scope\nActiveEnterTimestamp=@{}\n\n\
             Id=agent-new.scope\nActiveEnterTimestamp=@{}\n\n\
             Id=agent-gone.scope\nActiveEnterTimestamp=\n",
            now - 534,
            now - 31
        );
        let mem = section(&t.0, MEMINFO, "7", now, 0, || scope_starts(&show));
        assert!(mem.ends_with("s 4096 31\ns 4096 534\n"), "{mem}");
        // The one started 534 s ago is settled; only the 31 s one is young in a 300 s window.
        assert_eq!(young_sessions(&mem, 2_795_520.0, 300.0).0, 1);
        // NEGATIVE CONTROL: a scope systemd gives no start (systemctl failed) reads just started,
        // so it is charged as young, never dropped from the count.
        let mem = section(&t.0, MEMINFO, "7", now, 0, HashMap::new);
        assert!(mem.ends_with("s 4096 0\ns 4096 0\n"), "{mem}");
        assert_eq!(young_sessions(&mem, 2_795_520.0, 300.0).0, 2);
    }

    #[test]
    fn a_container_with_no_user_slice_reads_its_own_cgroup_s_limit() {
        let t = Scratch::new("dispatch-mem-container");
        group(&t.0, 2_097_152, "", "4294967296");
        assert_eq!(
            section(&t.0, MEMINFO, "7", 0, 0, HashMap::new),
            "mem 32536540 17162760 - 4194304 2048 0 0\n"
        );
        // A user slice that reads wins over the root's memory.max.
        let slice = t.0.join("user.slice/user-7.slice");
        group(&slice, 3_145_728, "", "9663676416");
        assert_eq!(
            section(&t.0, MEMINFO, "7", 0, 0, HashMap::new),
            "mem 32536540 17162760 - 9437184 3072 0 0\n"
        );
        fs::remove_dir_all(t.0.join("user.slice")).unwrap();
        // An unlimited container (memory.max is "max") reads its use and no limit.
        group(&t.0, 2_097_152, "", "max");
        assert_eq!(
            section(&t.0, MEMINFO, "7", 0, 0, HashMap::new),
            "mem 32536540 17162760 - - 2048 0 0\n"
        );
        // NEGATIVE CONTROL: a root with no memory controller (the host's) reads no slice at all.
        let host = Scratch::new("dispatch-mem-host");
        assert_eq!(
            section(&host.0, MEMINFO, "7", 0, 0, HashMap::new),
            "mem 32536540 17162760 - - - 0 -\n"
        );
    }
}
