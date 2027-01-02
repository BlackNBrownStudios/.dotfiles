//! The machines a pass can start on, as the last probe left them: the room each one has, why it
//! takes no session now, and which harnesses it runs. The probe's answers are the bash entry's maps
//! (HOST_PROBE and its siblings), which probe.rs fills (probe_hosts runs its probe-table op); the entry hands
//! them to each op as `Table` reads them, so no op probes a worker itself, but for a kit the pass did not
//! read (kit_now).
//! Which machine an item goes to is route.rs, over this table.
//!
//! Its `fleet-dispatch store` ops, each with the table on stdin (place_store in hosts.sh writes it):
//! holder-room                      this machine's row's room, from its own memory now
//! host-start-why NAME ITEM HARNESS why `start --host` cannot open the item there, exit 1; nothing, exit 0, when it can
//! workers-free                     the run units free on the workers that take a session now
//! remote-open                      exit 0 when some worker takes a session now
//! hand-host-why NAME ITEM          why a hand start of the item (its JSON) would overfill that worker, from a probe of it now (the table's maps are not read)
//! host-lacks-clone NAME DIR        exit 0 when the roster lists DIR for the worker and its probe found no checkout there
//! booked                           `hub booked --json` as one line, or the line saying why it is unread

use super::ladder::{harness_map, launcher_of};
use super::load::judged_load;
use super::mem::{cpu_slots, mem_room, session_noun, this_machine, Knobs, Room};
use super::op::{line, text_out, verdict, Ops};
use super::pace::{num, over_pace};
use crate::ask::sys::{run, Opt, Ran};
use fleet_base::call::{emit, Call};
use fleet_base::json::{self, Value};
use fleet_base::var;
use fleet_store::hosts::{self, SSH_LOST};
use fleet_store::queue::hold::has_word;
use std::cell::OnceCell;
use std::collections::BTreeMap;
use std::path::Path;

/// A probe that ssh could not reach.
pub(crate) const UNREACHABLE: &str = "unreachable";

/// One pass's machines, and what every read of them needs.
pub(crate) struct Table {
    /// This machine's roster name, and the inventory group a worker is placed from.
    pub me: String,
    pub group: String,
    pub knobs: Knobs,
    /// The CPU temperature a worker takes nothing at.
    pub crit: String,
    /// The lane sandbox, empty for none.
    pub sandbox: String,
    pub roster: Vec<Value>,
    /// The harness map (harnesses.json), null when unreadable.
    pub harnesses: Value,
    /// The bash entry's maps by name, then machine; `var` holds its plain variables.
    pub maps: BTreeMap<String, BTreeMap<String, String>>,
    /// store_split_why, asked once.
    pub split: OnceCell<Option<String>>,
}

/// The bash entry's maps: `<map> NUL <name> NUL <value> NUL`, once an entry.
pub(crate) fn maps(text: &str) -> BTreeMap<String, BTreeMap<String, String>> {
    let mut out: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut parts = text.split('\0');
    while let (Some(map), Some(name), Some(value)) = (parts.next(), parts.next(), parts.next()) {
        out.entry(map.into())
            .or_default()
            .insert(name.into(), value.into());
    }
    out
}

/// [`maps`]' text of the named maps, each in turn: place_map's form, which the entry reads back.
pub(crate) fn maps_text(
    maps: &BTreeMap<String, BTreeMap<String, String>>,
    names: &[&str],
) -> String {
    let mut out = String::new();
    for name in names {
        for (k, v) in maps.get(*name).into_iter().flatten() {
            out += &format!("{name}\0{k}\0{v}\0");
        }
    }
    out
}

impl Table {
    pub fn load(c: &Call) -> Result<Table, String> {
        Ok(Table {
            me: hosts::this_host(),
            group: hosts::Cfg::from_env().group,
            knobs: Knobs::load()?,
            crit: crate::dispatch_constants::setting("FLEET_CRIT_TCTL"),
            sandbox: var("DISPATCH_SANDBOX_PROFILE"),
            roster: hosts::roster(),
            harnesses: harness_map(&super::sys::harnesses()),
            maps: maps(&c.stdin_text()?),
            split: OnceCell::new(),
        })
    }

    pub(crate) fn set(&mut self, map: &str, name: &str, value: &str) {
        let m = self.maps.entry(map.into()).or_default();
        m.insert(name.into(), value.into());
    }

    pub fn get(&self, map: &str, name: &str) -> Option<&str> {
        self.maps.get(map)?.get(name).map(String::as_str)
    }

    /// One of the entry's plain variables, empty when unset.
    pub fn var(&self, name: &str) -> &str {
        self.get("var", name).unwrap_or("")
    }

    pub fn row(&self, name: &str) -> Option<&Value> {
        self.roster.iter().find(|r| r.str_at("name") == name)
    }

    /// The machines the last probe read, this one's own row too.
    pub fn probed(&self) -> impl Iterator<Item = &str> {
        self.maps
            .get("probe")
            .into_iter()
            .flat_map(|m| m.keys().map(String::as_str))
    }

    /// The workers the last probe read: every machine but this one.
    pub fn workers(&self) -> impl Iterator<Item = &str> {
        self.probed().filter(|n| *n != self.me)
    }

    /// The load the pace judges of a probed machine and what it is called: the cores busy when they are
    /// the load judged (load::busy_is_judged), else the 1-min load average. Fields 9 and 10 of its probe
    /// are its busy cores and 15-min load; an older worker's has none, so its load average stands.
    pub fn judged_load(&self, name: &str) -> (String, &'static str) {
        let probe = self.get("probe", name).unwrap_or("");
        let f: Vec<&str> = probe.split_whitespace().collect();
        let at = |i: usize| f.get(i).copied().unwrap_or("-");
        let load1 = f.first().copied().unwrap_or("0");
        let limit15 = num(&self.knobs.max_load) * num(at(1));
        let load = judged_load(load1, at(9), at(10), limit15);
        let label = if load == load1 { "load" } else { "cores busy" };
        (load, label)
    }

    /// The CPUs the inventory pins a machine's sessions to (agent_cpus); none with none.
    pub fn agent_cores(&self, name: &str) -> Option<i64> {
        super::hosts::cpuset_count(&super::shell_text(self.row(name)?.at("agent_cpus")))
    }

    /// The cores and memory (kB) the k3s pods on that node request; none on a machine that is no
    /// node, or while the cluster is unread.
    pub fn booking(&self, name: &str) -> (Value, f64) {
        let all = json::parse(self.var("booked")).unwrap_or(Value::Null);
        let (cpu, mem) = (all.at(name).at("cpu").f(), all.at(name).at("mem").f());
        (
            Value::Num((cpu * 100.0).round() / 100.0),
            (mem / 1024.0).floor(),
        )
    }

    /// Why the cluster's bookings are unread, or none.
    pub fn booked_why(&self) -> Option<String> {
        let b = self.var("booked");
        (!b.is_empty() && !b.starts_with('{'))
            .then(|| format!("the cluster's pod bookings are unread ({b})"))
    }

    /// The room after a probe, `<slots> <unseen cores> <memory share %> <sessions|-> <why>`: the lesser of
    /// what the machine's memory and its pace hold, the sessions it holds (`-` when it reported no
    /// memory) and what bounds them. Measured, not counted: a set number held razer-laptop at 15
    /// sessions with 18 GB free, load 3.5 on 16 threads (2026-12-08).
    pub fn room(&self, name: &str, mem: &str, fleet: Option<i64>) -> String {
        let probe = self.get("probe", name).unwrap_or(UNREACHABLE);
        if probe == UNREACHABLE {
            return "0 0 0 -".into();
        }
        let cores = probe.split_whitespace().nth(1).unwrap_or("1");
        let (load, what) = self.judged_load(name);
        let (cpu, booked) = self.booking(name);
        let mut r = mem_room(mem, booked, fleet, &self.knobs);
        let cores = self
            .agent_cores(name)
            .map_or(cores.to_string(), |n| n.to_string());
        let k = &self.knobs;
        let slots = cpu_slots(num(&load), num(&cores), cpu.f(), r.unseen, k);
        if slots < r.slots {
            r.slots = slots;
            r.why = format!(
                "{what} {load}, {} cores its k3s pods book and {:.1} for new sessions it does not show yet, under the {} pace on {cores} cores: {slots} {}",
                cpu.text(), r.unseen, k.max_load, session_noun(slots)
            );
        }
        let held = (!mem.is_empty()).then(|| sessions(mem));
        room_text(&r, held)
    }

    /// This machine's row's room, from its own memory now. While it holds the fleet lease, the
    /// memory keeps room for the singletons to double (mem.rs). Measured, so a session waiting on
    /// the human, a hand start and a freed one each hold what they hold.
    pub fn own_room(&self) -> String {
        let mem = this_machine();
        let r = mem_room(&mem, self.booking(&self.me).1, None, &self.knobs);
        room_text(&r, Some(sessions(&mem)))
    }

    /// The nth word of a machine's room.
    pub fn room_word(&self, name: &str, n: usize) -> &str {
        let room = self.get("room", name).unwrap_or("0 0 0 -");
        room.split(' ').nth(n).unwrap_or("")
    }

    /// What bounds a machine's room, the text after its four words.
    pub fn room_why(&self, name: &str) -> &str {
        let room = self.get("room", name).unwrap_or("");
        room.splitn(5, ' ').nth(4).unwrap_or("")
    }

    /// The machine's kit, from this pass's probe or else asked now (a hand start); none when ssh
    /// could not reach it. Any other failure (an older fleet-dispatch, no kit verb) is an empty kit.
    pub fn kit_now(&self, name: &str) -> Option<String> {
        if let Some(kit) = self.get("kit", name) {
            return Some(kit.into());
        }
        let r = run(
            &[&hosts::host_run(), name, "fleet-dispatch", "kit"],
            &Opt::quiet(),
        );
        let said = |r: &Ran| r.out.trim_end().replace('\n', " ");
        (r.code != SSH_LOST).then(|| if r.ok() { said(&r) } else { String::new() })
    }

    /// The run units free there: its room's slots less what this pass's starts took since.
    pub fn free(&self, name: &str) -> i64 {
        let slots = self.room_word(name, 0).parse().unwrap_or(0);
        let taken = self.get("taken", name).and_then(|t| t.parse::<i64>().ok());
        slots - taken.unwrap_or(0)
    }

    /// Whether the machine runs that harness: its launcher is in the kit, and past claude the
    /// machine lists the harness and its probe found it ready. A lane sandbox needs srt too, so a
    /// pass places no item `start --host` would refuse. A harness no worker can run has no
    /// assignment to read, so on this machine its launcher is enough.
    pub fn runs(&self, name: &str, harness: &str) -> bool {
        let kit = self.get("kit", name).unwrap_or("");
        let launcher = launcher_of(&self.harnesses, harness);
        has_word(kit, &launcher)
            && (self.sandbox.is_empty() || has_word(kit, "srt"))
            && (harness == "claude"
                || has_word(self.get("harn", name).unwrap_or(""), harness)
                || (name == self.me && (harness == "opencode" || launcher == "claude-lazer")))
    }

    /// Whether this machine runs it, true before any probe read its kit.
    pub fn own_runs(&self, harness: &str) -> bool {
        self.get("kit", &self.me).is_none() || self.runs(&self.me, harness)
    }

    /// Why no worker can see what this machine writes to the store now: a merge conflict with
    /// origin, no sync that reached it, or a log it cannot read. A worker starts from its own clone,
    /// so a start there would not find its item, and reap cannot settle one (ar-7271). The line
    /// names this machine: after a worker's name alone it read as that worker's store (ar-7832).
    pub fn split_why(&self) -> Option<&str> {
        let ask = || {
            let o = Opt {
                capture_err: true,
                ..Opt::default()
            };
            let r = run(&["store-sync-age", "--origin"], &o);
            (!r.ok()).then(|| {
                let said = if r.out.trim().is_empty() { &r.err } else { &r.out };
                let last = said.trim_end().lines().last().unwrap_or("");
                format!("the dispatcher {}'s store has not reached origin ({last}), so a worker's clone would not hold the item it starts", self.me)
            })
        };
        self.split.get_or_init(ask).as_deref()
    }

    /// Whether a call to it ran past the ssh deadline earlier in this run, which marks it (host_ssh.rs).
    fn wedged(&self, name: &str) -> bool {
        let marks = var("FLEET_SSH_WEDGED_DIR");
        let dest = self.row(name).map_or("", |r| r.str_at("dest"));
        num(&var("FLEET_SSH_DEADLINE")) > 0.0
            && !marks.is_empty()
            && !dest.is_empty()
            && Path::new(&marks).join(dest).exists()
    }

    /// Why the machine takes no session of `need` run units now, or none.
    ///
    /// This machine's row is held by its own pace where the caller read it (SELF_PACE), and takes
    /// the run units its memory has free (UNITS_FREE). A worker's pace
    /// is this runner's over its own load plus the CPU its pods book and its new sessions' unseen cores,
    /// on its agent cores; its room is the sessions its measured memory and pace hold.
    pub fn why(&self, name: &str, need: i64) -> Option<String> {
        if name == self.me {
            return self.own_why(need);
        }
        self.unfit(name).or_else(|| {
            let free = self.free(name);
            (free < need).then(|| {
                let heavy = if need == 1 {
                    String::new()
                } else {
                    format!(", and a heavy item takes {need}")
                };
                format!(
                    "{name} has room for {free} more {}{heavy} ({})",
                    session_noun(free),
                    self.room_why(name)
                )
            })
        })
    }

    fn own_why(&self, need: i64) -> Option<String> {
        let pace = self.var("self_pace");
        if !pace.is_empty() {
            return Some(pace.into());
        }
        let free = self.free(&self.me);
        let free = self
            .var("units_free")
            .parse()
            .map_or(free, |u: i64| u.min(free));
        (free < need).then(|| {
            format!(
                "{} has room for {} more run units, and this item takes {need}",
                self.me,
                free.max(0)
            )
        })
    }

    /// Why a worker takes no session of any size.
    fn unfit(&self, name: &str) -> Option<String> {
        let probe = self.get("probe", name).unwrap_or("");
        if probe.is_empty() {
            return Some(format!(
                "{name} is not placed (fleet_place false, or not in {})",
                self.group
            ));
        }
        if probe == UNREACHABLE {
            return Some(format!("{name} did not answer over ssh"));
        }
        // A start placed on a worker marked after the probe fails: every later call skips it.
        if self.wedged(name) {
            return Some(format!(
                "{name} did not answer over ssh earlier in this run"
            ));
        }
        if let Some(split) = self.split_why() {
            return Some(format!("{name}: {split}"));
        }
        let f: Vec<&str> = probe.split_whitespace().collect();
        let field = |i: usize| f.get(i).copied();
        if field(2) != Some("1") {
            return Some(format!("{name} has no wt, or a store that is not a peer clone (store-sync join), or an agent-core that cannot name it"));
        }
        if field(4).unwrap_or("0") != "0" {
            return Some(format!("{name}: its store is in a merge conflict with origin (.sync/conflict in its store), so a session's queue writes cannot reach origin: resolve it there (agent-queue docs/troubleshooting.md)"));
        }
        if field(5).unwrap_or("1") != "1" {
            return Some(format!("{name} has no ~/.notes clone, so its notes and board commands fail: clone the vault there (notes-sync-bootstrap.sh, NOTES_SYNC_SETUP.md)"));
        }
        // srt and ghwf are no harness: a kit of only those runs nothing.
        let mut kit = self.get("kit", name).unwrap_or("").split_whitespace();
        if kit.all(|w| w == "srt" || w == "ghwf") {
            return Some(format!("{name} reports no harness it runs (fleet-dispatch kit there: claude with every account signed in, codex, opencode; an older fleet-dispatch has no kit verb, or its binary is older than its checkout (kit exits 3 there): pull its ~/.dotfiles and rebuild; an unsigned account: fleet-node signin there)"));
        }
        if self.room_word(name, 3) == "-" {
            return Some(format!("{name} did not report its memory (fleet-dispatch mem there; an older fleet-dispatch has no mem verb: pull its ~/.dotfiles)"));
        }
        // At the critical mark a worker holds at any load: tuf-b550 powered off at 110 C at under
        // 1x cores (2026-11-25, ar-6357). `-` is a machine with no sensor.
        if let Some(t) = field(6).filter(|t| t.starts_with(|c: char| c.is_ascii_digit())) {
            if num(t) >= num(&self.crit) {
                return Some(format!(
                    "{name}: CPU at {t} C is at or over the {} C critical mark",
                    self.crit
                ));
            }
        }
        let (load, what) = self.judged_load(name);
        self.over_pace(name, &load, what, field(1).unwrap_or("1"))
    }

    fn over_pace(&self, name: &str, load: &str, what: &str, cores: &str) -> Option<String> {
        let max = &self.knobs.max_load;
        let unseen = num(self.room_word(name, 1));
        let (cpu, _) = self.booking(name);
        let (count, kind) = match self.agent_cores(name) {
            Some(n) => (n.to_string(), "agent cores"),
            None => (cores.to_string(), "cores"),
        };
        let on = format!("{count} {kind}");
        let pending = (cpu.f() + unseen).to_string();
        over_pace(load, &count, &pending, max).then(|| {
            if cpu.f() > 0.0 {
                format!("{name}: {what} {load} plus the {} cores its k3s pods book (hub booked), on {on}, is over the {max} pace", cpu.text())
            } else if unseen > 0.0 {
                format!("{name}: {what} {load} plus {unseen} for new sessions it does not show yet, on {on}, is over the {max} pace")
            } else {
                format!("{name}: {what} {load} on {on} is over the {max} pace")
            }
        })
    }

    /// The run units free on every worker that takes a session now: the room a pass adds to this
    /// machine's own. The pass and headroom both read it, so the headroom shown judges the room the
    /// pass starts into.
    pub fn workers_free(&self) -> i64 {
        let open = self.workers().filter(|h| self.why(h, 1).is_none());
        open.map(|h| self.free(h)).sum()
    }

    pub fn remote_open(&self) -> bool {
        self.workers().any(|h| self.why(h, 1).is_none())
    }

    /// Why `start --host` cannot open the item on that worker: its kit lacks the
    /// harness's launcher or the lane sandbox's srt.
    pub(super) fn start_why(&self, name: &str, item: &str, harness: &str) -> Option<String> {
        if let Some(split) = self.split_why() {
            return Some(format!("{name}: {split}; {item} stays queued"));
        }
        let Some(kit) = self.kit_now(name) else {
            return Some(format!(
                "{name} did not answer (fleet-dispatch kit there); {item} stays queued"
            ));
        };
        let launcher = launcher_of(&self.harnesses, harness);
        let has = if kit.is_empty() { "nothing" } else { &kit };
        if !has_word(&kit, &launcher) {
            return Some(format!("{item} would run on {harness}, and {name} has no {launcher} it can run (fleet-dispatch kit there: {has}); it stays queued"));
        }
        (!self.sandbox.is_empty() && !has_word(&kit, "srt")).then(|| {
            format!("{name} has no srt (fleet-dispatch kit there: {has}), so it cannot hold lane sandbox '{}'; {item} stays queued", self.sandbox)
        })
    }
}

/// `<slots> <unseen cores> <memory share %> <sessions|-> <why>`, as room_word and room_why read it.
fn room_text(r: &Room, held: Option<usize>) -> String {
    let held = held.map_or("-".into(), |n| n.to_string());
    format!("{} {:.1} {} {held} {}", r.slots, r.unseen, r.share, r.why)
}

fn sessions(mem: &str) -> usize {
    mem.lines().filter(|l| l.starts_with("s ")).count()
}

/// What every k3s node owes its pods (`hub booked --json`), or, unread, the line saying why. Its
/// JSON is the one line that opens with `{`, so a warning on stderr is no read failure. Asked on the
/// machine running the pass: a worker's ssh shell has no cluster login.
pub(super) fn read_booked() -> String {
    let o = Opt {
        capture_err: true,
        ..Opt::default()
    };
    booked_of(&run(&["hub", "booked", "--json"], &o))
}

fn booked_of(r: &Ran) -> String {
    let said = format!("{}\n{}", r.out, r.err);
    let doc = said.lines().find(|l| l.starts_with('{'));
    match doc.filter(|l| matches!(json::parse(l), Some(Value::Obj(_)))) {
        Some(doc) if r.code == 0 => doc.to_string(),
        _ => match said.trim_end().lines().last() {
            Some(l) if !l.is_empty() => l.to_string(),
            _ => "hub booked gave no answer".into(),
        },
    }
}

pub(super) fn rooms(t: &Table, own: bool) -> Vec<(String, String)> {
    let mem = |h: &str| t.get("mem", h).unwrap_or("").to_string();
    // The fleet's figure is the workers' alone: this machine's sessions are the ones no worker may
    // run, so no worker's size.
    let all: Vec<String> = t.workers().map(mem).collect();
    let fleet = super::hosts::mem_figure(&all.join("\n"), t.knobs.settle_s);
    let mut out: Vec<(String, String)> = t
        .probed()
        .filter(|h| !own || *h != t.me)
        .map(|h| (h.to_string(), t.room(h, &mem(h), fleet)))
        .collect();
    if own {
        out.push((t.me.clone(), t.own_room()));
    }
    out
}

/// Why a hand start of an item of `need` run units on `host` would overfill it, or none: a pass's start is
/// placed by `why` already, so only a hand start asks, from a probe of that one worker now, as a pass reads
/// it. About 29 hand starts OOM-rebooted razer-laptop 2026-12-05, when only a pass checked its room (ar-8162).
/// This machine's own row is the table's as given.
pub(super) fn hand_why(t: &mut Table, host: &str, need: i64) -> Option<String> {
    if host != t.me {
        super::probe::one(t, host);
        t.maps
            .entry("var".into())
            .or_default()
            .insert("booked".into(), read_booked());
        let r: Vec<_> = rooms(t, false);
        t.maps.entry("room".into()).or_default().extend(r);
    }
    t.why(host, need)
}

/// The roster lists `dir` for the worker, and its probe found no checkout there: the play that clones it has
/// not run or failed, and a start would die in the worker's wt ("not a directory"), leaving the item queued
/// for the next pass to try again (razer-laptop, unity-core-playground, 2026-11-24, ar-5245). A worker the
/// probe could not reach lacks nothing.
pub(super) fn lacks_clone(t: &Table, name: &str, dir: &str) -> bool {
    t.get("missing", name)
        .is_some_and(|m| m.lines().any(|l| l == dir))
}

pub(crate) const OPS: &Ops = &[
    ("hand-host-why", &[], 2, |c| {
        let mut t = Table::load(c)?;
        let it = json::parse(c.word(1, "an item")?.trim()).unwrap_or(Value::Null);
        let need = i64::from(super::startrows::item_units(&it));
        Ok(line(hand_why(&mut t, c.word(0, "a machine")?, need)))
    }),
    ("host-lacks-clone", &[], 2, |c| {
        let t = Table::load(c)?;
        Ok(verdict(lacks_clone(
            &t,
            c.word(0, "a machine")?,
            c.word(1, "a directory")?,
        )))
    }),
    ("holder-room", &[], 0, |c| {
        emit(Table::load(c)?.own_room());
        Ok(0)
    }),
    ("host-start-why", &[], 3, |c| {
        let t = Table::load(c)?;
        let item = c.word(1, "an item")?;
        let why = t.start_why(c.word(0, "a machine")?, item, c.word(2, "a harness")?);
        Ok(verdict(why.is_none()).max(line(why)))
    }),
    ("workers-free", &[], 0, |c| {
        emit(Table::load(c)?.workers_free().to_string());
        Ok(0)
    }),
    ("remote-open", &[], 0, |c| {
        Ok(verdict(Table::load(c)?.remote_open()))
    }),
    ("booked", &[], 0, |_| Ok(text_out(&read_booked()))),
];

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A table with this machine `here` and the workers `w1` (16 agent cores) and `w2`, both open.
    pub(crate) fn table() -> Table {
        let mut t = Table {
            me: "here".into(),
            group: "fleet_workers".into(),
            knobs: Knobs {
                floor_pct: "20".into(),
                burst_mib: 1024.0,
                young_mib: 0.0,
                settle_s: 300.0,
                max_load: "0.7".into(),
            },
            crit: "100".into(),
            sandbox: String::new(),
            roster: json::values(
                r#"{"name":"here","dest":"here.lan","repos":["/r/dot"]}
{"name":"w1","dest":"w1.lan","agent_cpus":"0-15","place":true,"repos":["/r/dot","/r/app"]}
{"name":"w2","dest":"w2.lan","place":true,"repos":["/r/dot"]}"#,
            ),
            harnesses: json::parse(
                r#"{"harnesses":{"claude":{"launcher":"claude"},"codex":{"launcher":"codex"},"glm":{"launcher":"claude-lazer"}}}"#,
            )
            .unwrap(),
            maps: BTreeMap::new(),
            split: OnceCell::from(None),
        };
        for w in ["w1", "w2"] {
            t.set("probe", w, "2.0 24 1 60 0 1 55.0 1 2");
            t.set("kit", w, "claude codex srt ghwf");
            t.set("room", w, "4 0 50 2 8.0 GiB available: 4 sessions");
        }
        t.set("room", "here", "3 0 40 1 its memory");
        t.set("kit", "here", "claude srt claude-lazer");
        t
    }

    #[test]
    fn a_checkout_the_probe_missed_is_lacked_and_an_unreached_worker_lacks_nothing() {
        let mut t = table();
        t.set("missing", "w1", "/r/app\n/r/x");
        assert!(lacks_clone(&t, "w1", "/r/app") && lacks_clone(&t, "w1", "/r/x"));
        // NEGATIVE CONTROL: a path that only opens a missing one, a clone that is there, a worker never probed
        assert!(!lacks_clone(&t, "w1", "/r") && !lacks_clone(&t, "w1", "/r/dot"));
        assert!(!lacks_clone(&t, "w2", "/r/app"));
    }

    #[test]
    fn this_machine_s_hand_start_is_the_table_s_own_answer_and_no_probe_runs() {
        let mut t = table();
        t.set("var", "self_pace", "paced");
        assert_eq!(hand_why(&mut t, "here", 1).as_deref(), Some("paced"));
    }

    #[test]
    fn the_entry_s_maps_read_back_by_name_a_value_s_newlines_kept() {
        let m = maps("probe\0w1\x001 2 3\0missing\0w1\0/a\n/b\0var\0units_free\0\0");
        assert_eq!(m["probe"]["w1"], "1 2 3");
        assert_eq!(m["missing"]["w1"], "/a\n/b");
        assert_eq!(m["var"]["units_free"], "");
        assert!(maps("").is_empty());
    }

    #[test]
    fn a_worker_with_room_takes_a_session_and_each_fault_is_named() {
        assert_eq!(table().why("w1", 1), None);
        let with = |map: &str, value: &str| {
            let mut t = table();
            t.set(map, "w1", value);
            t.why("w1", 1).unwrap_or_default()
        };
        for (map, value, want) in [
            ("probe", "", "w1 is not placed (fleet_place false, or not in fleet_workers)"),
            ("probe", "unreachable", "w1 did not answer over ssh"),
            ("probe", "2 24 0 60 0 1 55 1 2", "w1 has no wt, or a store"),
            ("probe", "2 24 1 60 1 1 55 1 2", "w1: its store is in a merge conflict"),
            ("probe", "2 24 1 60 0 0 55 1 2", "w1 has no ~/.notes clone"),
            ("probe", "2 24 1 60 0 1 100.5 1 2", "w1: CPU at 100.5 C is at or over the 100 C critical mark"),
            ("probe", "2 24 1 60 0 1 100.0 1 2", "w1: CPU at 100.0 C is at or over the 100 C critical mark"),
            ("probe", "12 24 1 60 0 1 - 1 2", "w1: load 12 on 16 agent cores is over the 0.7 pace"),
            ("kit", "srt ghwf ", "w1 reports no harness it runs"),
            ("room", "0 0 0 - ", "w1 did not report its memory"),
            ("room", "0 0 0 2 no room", "w1 has room for 0 more sessions (no room)"),
            ("room", "4 9.5 50 2 x", "w1: load 2.0 plus 9.5 for new sessions it does not show yet, on 16 agent cores, is over the 0.7 pace"),
        ] {
            let got = with(map, value);
            assert!(got.starts_with(want), "{map} {value}: {got}");
        }
        // An older worker's shorter probe reads as no conflict, a clone and no sensor.
        assert_eq!(with("probe", "2 24 1 60"), "");
        // NEGATIVE CONTROL: under the mark, or with no sensor, the heat holds nothing.
        assert_eq!(with("probe", "2 24 1 60 0 1 99.9 1 2"), "");
        assert_eq!(with("probe", "2 24 1 60 0 1 - 1 2"), "");
    }

    #[test]
    fn a_heavy_item_needs_two_units_and_a_start_takes_from_the_room() {
        let mut t = table();
        t.set("taken", "w1", "3");
        assert_eq!(t.why("w1", 1), None);
        assert_eq!(
            t.why("w1", 2).unwrap(),
            "w1 has room for 1 more session, and a heavy item takes 2 (8.0 GiB available: 4 sessions)"
        );
        assert_eq!(t.workers_free(), 5);
        t.set("probe", "w2", UNREACHABLE);
        assert_eq!(t.workers_free(), 1);
        assert!(t.remote_open());
        t.set("taken", "w1", "4");
        assert!(!t.remote_open());
    }

    #[test]
    fn the_booking_is_hub_s_one_json_line_or_the_last_line_saying_why_not() {
        let of = |code: i32, out: &str, err: &str| {
            booked_of(&Ran {
                code,
                out: out.into(),
                err: err.into(),
            })
        };
        assert_eq!(of(0, "{\"w1\":{}}\n", "a warning\n"), "{\"w1\":{}}");
        // NEGATIVE CONTROL: a failed read, one that is no JSON and a silent one are each no booking
        let why = "hub booked: http://prom did not answer";
        assert_eq!(of(3, "", &format!("trying\n{why}\n")), why);
        assert_eq!(of(0, "{broken\n", ""), "{broken");
        assert_eq!(of(0, "", ""), "hub booked gave no answer");
    }

    #[test]
    fn pods_that_book_a_worker_s_cores_put_it_over_the_pace() {
        let mut t = table();
        t.set("var", "booked", r#"{"w1":{"cpu":10.004,"mem":2097152}}"#);
        assert_eq!(t.booking("w1"), (Value::Num(10.0), 2048.0));
        assert_eq!(t.booking("w2"), (Value::Num(0.0), 0.0));
        assert_eq!(t.booked_why(), None);
        assert_eq!(t.why("w1", 1).unwrap(), "w1: load 2.0 plus the 10 cores its k3s pods book (hub booked), on 16 agent cores, is over the 0.7 pace");
        t.set("var", "booked", "no cluster login");
        assert_eq!(t.why("w1", 1), None);
        assert_eq!(
            t.booked_why().unwrap(),
            "the cluster's pod bookings are unread (no cluster login)"
        );
    }

    #[test]
    fn this_machine_is_held_by_its_own_pace_then_by_the_lesser_of_its_two_rooms() {
        let mut t = table();
        assert_eq!(t.why("here", 3), None);
        t.set("var", "units_free", "1");
        assert_eq!(
            t.why("here", 2).unwrap(),
            "here has room for 1 more run units, and this item takes 2"
        );
        t.set("var", "units_free", "-2");
        assert!(t
            .why("here", 1)
            .unwrap()
            .starts_with("here has room for 0 more"));
        t.set("var", "self_pace", "load 30 is over the pace");
        assert_eq!(t.why("here", 1).unwrap(), "load 30 is over the pace");
    }

    #[test]
    fn a_worker_runs_claude_from_its_kit_and_another_harness_only_by_assignment() {
        let mut t = table();
        assert!(t.runs("w1", "claude"));
        assert!(!t.runs("w1", "codex"));
        t.set("harn", "w1", "codex");
        assert!(t.runs("w1", "codex"));
        // Only this machine's row runs a gateway launcher unassigned.
        assert!(t.runs("here", "glm"));
        t.set("kit", "w1", "claude claude-lazer");
        assert!(!t.runs("w1", "glm"));
        // NEGATIVE CONTROL: a lane sandbox needs srt in the kit.
        t.sandbox = "lane".into();
        assert!(!t.runs("w1", "claude"));
        assert!(t.runs("w2", "claude"));
    }

    #[test]
    fn a_hand_start_is_refused_where_the_kit_lacks_its_launcher_or_the_sandbox() {
        let mut t = table();
        assert_eq!(t.start_why("w1", "a-1", "claude"), None);
        assert_eq!(t.start_why("w1", "a-1", "glm").unwrap(), "a-1 would run on glm, and w1 has no claude-lazer it can run (fleet-dispatch kit there: claude codex srt ghwf); it stays queued");
        t.sandbox = "lane".into();
        t.set("kit", "w1", "claude");
        assert_eq!(t.start_why("w1", "a-1", "claude").unwrap(), "w1 has no srt (fleet-dispatch kit there: claude), so it cannot hold lane sandbox 'lane'; a-1 stays queued");
        t.split = OnceCell::from(Some("the dispatcher here's store is split".into()));
        assert_eq!(
            t.start_why("w1", "a-1", "claude").unwrap(),
            "w1: the dispatcher here's store is split; a-1 stays queued"
        );
        assert_eq!(
            t.why("w1", 1).unwrap(),
            "w1: the dispatcher here's store is split"
        );
    }

    #[test]
    fn a_worker_s_room_is_the_lesser_of_its_memory_s_and_its_pace_s() {
        let mut t = table();
        t.set("mem", "w1", "mem 33554432 29360128 - - - 0\ns 1048576 3600");
        t.set("mem", "w2", "");
        let got = rooms(&t, false);
        assert_eq!(got[0].1, "9 0.0 84 1 load 2.0, 0 cores its k3s pods book and 0.0 for new sessions it does not show yet, under the 0.7 pace on 16 cores: 9 sessions");
        assert!(got[1].1.starts_with("0 0.0 0 - reported no memory"));
        t.set("probe", "w1", "0 64 1 60 0 1");
        t.roster[1].put("agent_cpus", Value::Null);
        assert!(rooms(&t, false)[0]
            .1
            .starts_with("21 0.0 84 1 28.0 GiB available"));
        t.set("probe", "w1", UNREACHABLE);
        assert_eq!(rooms(&t, false)[0].1, "0 0 0 -");
    }
}
