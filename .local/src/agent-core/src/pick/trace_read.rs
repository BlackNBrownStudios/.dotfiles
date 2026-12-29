//! What the function trace map says of a change (tests/pick-trace.sh `_test_pick_trace_read`):
//! the map read against the sums of the scope at HEAD ([`super::trace::sums`]) and the tests at
//! HEAD, from the changed functions.
//!
//! The map's lines: `F <file> <func> <sums>` a function or top-level code summed, `T <test> <sum>`
//! a test traced (`-` one the map marks), `C <test> <file> <func>` a function a test's run called.
//! A file's top-level code is read by its statements whose sum the map lacks ([`topnew`]).

use super::code::{prefixes, scan};
use super::records;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

type Key = (Vec<u8>, Vec<u8>);

/// The fields of a tab-separated line, as awk `-F'\t'` reads them: a missing one is empty.
fn field(l: &[u8], i: usize) -> &[u8] {
    l.split(|c| *c == b'\t').nth(i).unwrap_or_default()
}

fn split_comma(s: &[u8]) -> Vec<&[u8]> {
    if s.is_empty() {
        vec![]
    } else {
        s.split(|c| *c == b',').collect()
    }
}

/// The ids of the statements whose sum the map lacks, counted (two equal statements are two),
/// comma-joined; all of `hi` when one ending in `!` changed, the statements both hold are in
/// another order, or the map predates P7 (`ms` none).
pub fn topnew(ms: &[u8], hs: &[u8], hi: &[u8]) -> Vec<u8> {
    let (c, a, b) = (split_comma(ms), split_comma(hs), split_comma(hi));
    let mut cnt: HashMap<&[u8], usize> = HashMap::new();
    for x in &c {
        *cnt.entry(x).or_default() += 1;
    }
    let (mut kept, mut hk, mut r) = (HashMap::<&[u8], usize>::new(), vec![], vec![]);
    let mut stp = false;
    for (j, x) in a.iter().enumerate() {
        match cnt.get_mut(x) {
            Some(n) if *n > 0 => {
                *n -= 1;
                *kept.entry(x).or_default() += 1;
                hk.push(*x);
            }
            _ => {
                r.push(b.get(j).copied().unwrap_or_default());
                stp |= x.ends_with(b"!");
            }
        }
    }
    stp |= cnt.iter().any(|(x, n)| *n > 0 && x.ends_with(b"!"));
    let mut mk = vec![];
    for x in &c {
        if let Some(n) = kept.get_mut(x).filter(|n| **n > 0) {
            *n -= 1;
            mk.push(*x);
        }
    }
    if stp || hk != mk {
        hi.to_vec()
    } else {
        r.join(&b","[..])
    }
}

/// The map's sums, traced tests and the tests each function's run called.
#[derive(Default)]
struct Map {
    sum: HashMap<Key, Vec<u8>>,
    test: HashMap<Vec<u8>, Vec<u8>>,
    calls: HashMap<Key, Vec<Vec<u8>>>,
}

fn read_map(map: &[u8]) -> Map {
    let mut m = Map::default();
    for l in records(map) {
        let f = |i| field(l, i).to_vec();
        match field(l, 0) {
            b"F" => drop(m.sum.insert((f(1), f(2)), f(3))),
            b"T" => drop(m.test.insert(f(1), f(2))),
            b"C" => m.calls.entry((f(2), f(3))).or_default().push(f(1)),
            _ => {}
        }
    }
    m
}

fn w(out: &mut Vec<u8>, why: &[u8]) -> Vec<u8> {
    out.extend_from_slice(b"W\t");
    out.extend_from_slice(why);
    out.push(b'\n');
    std::mem::take(out)
}

/// The scope's ids by function and the functions whose sum differs from the map's; the why when
/// span() cannot read a file at HEAD.
type Scope = (BTreeMap<Key, Vec<u8>>, HashSet<Key>);

fn scope(m: &Map, sums: &[u8]) -> Result<Scope, Vec<u8>> {
    let (mut ids, mut d) = (BTreeMap::new(), HashSet::new());
    for l in records(sums) {
        if field(l, 0) == b"-" {
            return Err([b"span() cannot read ", field(l, 1), b" at HEAD"].concat());
        }
        let k: Key = (field(l, 0).to_vec(), field(l, 1).to_vec());
        let mut id = field(l, 3).to_vec();
        if m.sum.get(&k).is_none_or(|s| s != field(l, 2)) {
            if k.1 == b"(top)" {
                id = topnew(m.sum.get(&k).map_or(&[][..], |s| s), field(l, 2), &id);
            }
            d.insert(k.clone());
        }
        ids.insert(k, id);
    }
    Ok((ids, d))
}

/// What the walk from the changed functions holds: the functions it reached, the names it
/// queued (each once) and the queue.
#[derive(Default)]
struct Reach {
    ins: HashSet<Key>,
    rname: BTreeSet<Vec<u8>>,
    q: Vec<Vec<u8>>,
}

/// The walk's start: the changed functions `s0`; the why when one is not in the map.
fn seeds(m: &Map, s0: &[u8]) -> Result<Reach, Vec<u8>> {
    let mut r = Reach::default();
    for l in records(s0).into_iter().filter(|l| !l.is_empty()) {
        let k: Key = (field(l, 0).to_vec(), field(l, 1).to_vec());
        if !m.sum.contains_key(&k) {
            return Err([&k.1[..], b" in ", &k.0, b" is not in the map"].concat());
        }
        if r.rname.insert(k.1.clone()) {
            r.q.push(k.1.clone());
        }
        r.ins.insert(k);
    }
    Ok(r)
}

/// Every function at HEAD that names a queued name, to any depth: a changed one is reached, and
/// the why when it is top-level code or new since the map.
fn walk(m: &Map, d: &HashSet<Key>, (by, bb): &(Who, Who), r: &mut Reach) -> Result<(), Vec<u8>> {
    let mut seen = HashSet::new();
    let mut qi = 0;
    while qi < r.q.len() {
        let t = r.q[qi].clone();
        qi += 1;
        let mut p = HashSet::new();
        prefixes(&t, &mut p);
        let built = p.into_iter().collect::<BTreeSet<_>>();
        let l = by
            .get(&t)
            .into_iter()
            .chain(built.iter().filter_map(|p| bb.get(p)));
        for k in l.flatten() {
            if !seen.insert(k.clone()) {
                continue;
            }
            if d.contains(k) {
                if k.1 == b"(top)" {
                    let why: [&[u8]; 4] = [
                        b"a top-level statement of ",
                        &k.0,
                        b" changed since the map and names ",
                        &t,
                    ];
                    return Err(why.concat());
                }
                if !m.sum.contains_key(k) {
                    return Err([
                        &k.1[..],
                        b" in ",
                        &k.0,
                        b" is new since the map and names ",
                        &t,
                    ]
                    .concat());
                }
                r.ins.insert(k.clone());
            }
            if k.1 != b"(top)" && r.rname.insert(k.1.clone()) {
                r.q.push(k.1.clone());
            }
        }
    }
    Ok(())
}

/// `_test_pick_trace_read`: `map` the trace map, `sums` the scope's sum lines at HEAD, `tests` its
/// `<test>\t<sum>` lines, `s0` the changed functions (`<file>\t<func>` a line) and `text` the text
/// summed under an id. Prints `S <test>` for each test the map cannot speak for, then either `W <why>`
/// (the map cannot speak for the change) or `H <test>` for each test whose run called a function the
/// change reaches and `R <name>` for each function at HEAD that names a changed one, to any depth.
pub fn read(
    map: &[u8],
    sums: &[u8],
    tests: &[u8],
    s0: &[u8],
    text: impl Fn(&[u8]) -> Option<Vec<u8>>,
) -> Vec<u8> {
    let m = read_map(map);
    let mut out = vec![];
    let (ids, d) = match scope(&m, sums) {
        Ok(s) => s,
        Err(why) => return w(&mut out, &why),
    };
    for l in records(tests) {
        let t = field(l, 0);
        if m.test.get(t).is_none_or(|s| s == b"-" || s != field(l, 1)) {
            out.extend_from_slice(&[b"S\t", t, b"\n"].concat());
        }
    }
    let mut r = match seeds(&m, s0) {
        Ok(r) => r,
        Err(why) => return w(&mut out, &why),
    };
    if let Err(why) = walk(&m, &d, &names(&ids, &text), &mut r) {
        return w(&mut out, &why);
    }
    let hit: BTreeSet<&Vec<u8>> = r
        .ins
        .iter()
        .filter_map(|k| m.calls.get(k))
        .flatten()
        .collect();
    for (tag, set) in [(&b"H\t"[..], hit), (b"R\t", r.rname.iter().collect())] {
        for x in set {
            out.extend_from_slice(&[tag, x, b"\n"].concat());
        }
    }
    out
}

type Who = HashMap<Vec<u8>, Vec<Key>>;

/// Who names what, for every function at HEAD: the functions with a word that can call
/// ([`scan`]), and those that build a name from one (`"cmd_$v"`), each list in key order.
fn names(ids: &BTreeMap<Key, Vec<u8>>, text: &impl Fn(&[u8]) -> Option<Vec<u8>>) -> (Who, Who) {
    let (mut by, mut bb) = (Who::new(), Who::new());
    for (k, il) in ids {
        let (mut c, mut b) = (HashSet::new(), HashSet::new());
        for id in split_comma(il) {
            for ln in records(&text(id).unwrap_or_default()) {
                scan(ln, &mut c, &mut b);
            }
        }
        for t in c {
            by.entry(t).or_default().push(k.clone());
        }
        for t in b {
            bb.entry(t).or_default().push(k.clone());
        }
    }
    (by, bb)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topnew_reads_only_the_statements_the_map_lacks() {
        assert_eq!(topnew(b"a,b", b"a,b,c", b"1,2,3"), b"3");
        assert_eq!(topnew(b"a,b", b"a,b", b"1,2"), b"");
    }

    #[test]
    fn topnew_reads_all_on_a_stop_a_reorder_or_an_old_map() {
        assert_eq!(topnew(b"a,b", b"a,b,c!", b"1,2,3"), b"1,2,3");
        assert_eq!(topnew(b"a,b!", b"a", b"1"), b"1");
        assert_eq!(topnew(b"a,b", b"b,a", b"1,2"), b"1,2");
        assert_eq!(topnew(b"", b"a", b"1"), b"1");
    }

    fn texts(id: &[u8]) -> Option<Vec<u8>> {
        match id {
            b"1" => Some(b"helper\n".to_vec()),
            b"2" => Some(b"other\n".to_vec()),
            _ => None,
        }
    }

    #[test]
    fn a_caller_of_a_changed_function_is_read_and_its_tests_hit() {
        let map = b"F\tlib.sh\thelper\tx\nF\tlib.sh\tcaller\ty\nT\tt1\ts1\nC\tt1\tlib.sh\thelper\n";
        let sums = b"lib.sh\thelper\tx2\t0\nlib.sh\tcaller\ty\t1\n";
        let out = read(map, sums, b"t1\ts1\nt2\ts2\n", b"lib.sh\thelper\n", texts);
        assert_eq!(out, b"S\tt2\nH\tt1\nR\tcaller\nR\thelper\n");
    }

    #[test]
    fn a_changed_caller_new_since_the_map_leaves_the_change_to_the_read() {
        let map = b"F\tlib.sh\thelper\tx\n";
        let sums = b"lib.sh\thelper\tx2\t0\nlib.sh\tcaller\ty\t1\n";
        let out = read(map, sums, b"", b"lib.sh\thelper\n", texts);
        assert_eq!(
            out,
            b"W\tcaller in lib.sh is new since the map and names helper\n"
        );
        let out = read(map, b"-\tlib.sh\n", b"", b"lib.sh\thelper\n", texts);
        assert_eq!(out, b"W\tspan() cannot read lib.sh at HEAD\n");
        let out = read(map, sums, b"", b"lib.sh\tgone\n", texts);
        assert_eq!(out, b"W\tgone in lib.sh is not in the map\n");
    }
}
