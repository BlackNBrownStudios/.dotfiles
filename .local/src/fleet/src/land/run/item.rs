//! That the PR is the item's work, proven before anything is touched, and the names each gives the other.

use std::process::Command;

use super::{Gate, Land};
use crate::land::body;
use crate::land::gate::ctx::{cut, git_ok, last, run, word};
use crate::land::gate::{die, fail};
use crate::land::plumb::lastline;
use fleet_base::json::{self, Value};

/// The keys of an item that hold PR refs.
const REF_KEYS: [&str; 3] = ["pr", "open_pr", "closing_pr"];

/// `[host/]<owner>/<repo>#<n>` as its two halves; None for a bare number.
pub(super) fn split_ref(r: &str) -> Option<(&str, &str)> {
    agent_core::forge::pr_ref(r)
        .then(|| r.rsplit_once('#'))
        .flatten()
}

/// The slug on BODY's first `Item:` line; "" for none, and for a line that names nothing.
fn named_item(body: &str) -> String {
    let line = body
        .lines()
        .find_map(|l| l.strip_prefix("Item:"))
        .unwrap_or("");
    let line = line.trim_start_matches(' ');
    line.split(char::is_whitespace)
        .next()
        .unwrap_or("")
        .to_string()
}

fn has_item(body: &str, item: &str) -> bool {
    body.replace('\r', "")
        .lines()
        .any(|l| l == format!("Item: {item}"))
}

/// HEAD holds the commit.
fn in_head(sha: &str) -> bool {
    git_ok(&["merge-base", "--is-ancestor", sha, "HEAD"])
}

/// IT without the superseded PR in `pr:`, and its merge commit out of `merged:` at the same place. Lists out of step (a
/// `merged:` neither empty nor as long as `pr:`) are left as they are, for settle_prior to refuse.
fn without(it: &mut Value, refs: [&str; 2]) {
    let words = |k: &str| {
        it.str_at(k)
            .split(' ')
            .filter(|w| !w.is_empty())
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    let (prs, merged) = (words("pr"), words("merged"));
    let gone = |p: &String| refs.contains(&p.as_str());
    if !prs.iter().any(gone) || (!merged.is_empty() && merged.len() != prs.len()) {
        return;
    }
    let keep = |of: &[String]| {
        let kept = prs
            .iter()
            .zip(of)
            .filter(|(p, _)| !gone(p))
            .map(|(_, v)| v.as_str());
        Value::Str(kept.collect::<Vec<_>>().join(" "))
    };
    let (prs_left, merged_left) = (keep(&prs), keep(&merged));
    it.put("pr", prs_left);
    it.put("merged", merged_left);
}

impl Land {
    /// The item's record, or why it cannot be had.
    pub(super) fn read_item(&self) -> Result<Value, String> {
        let item = &self.c.item;
        let show = self.c.aq(&["show", item, "--json"]);
        if show.rc == fleet_base::EX_TEMPFAIL {
            return Err("the queue is locked by another writer: nothing merged, re-run".into());
        }
        let it = json::parse(show.out.trim()).filter(|_| show.rc == 0);
        it.ok_or_else(|| format!("no queue item {item} (agent-queue show)"))
    }

    /// The record read again after a step wrote it.
    // gate: none
    pub(super) fn item_again(&mut self) -> Gate {
        match self.read_item() {
            Ok(it) => {
                self.c.it = it;
                Ok(())
            }
            Err(why) => {
                eprintln!("agent-land: {why}");
                Err(crate::land::gate::Stop::Exit(1))
            }
        }
    }

    /// The item's `pr:` refs.
    pub(super) fn item_prs(&self) -> Vec<String> {
        self.c
            .of("pr")
            .split_whitespace()
            .map(str::to_string)
            .collect()
    }

    /// R is this PR; a bare ref (a PR whose URL did not parse, or an old item) matches on its number alone.
    fn same_pr(&self, r: &str) -> bool {
        let number = |r: &str| r.rsplit('#').next() == Some(&self.c.pr);
        r == self.c.pr_ref || (split_ref(r).is_none() || self.c.nwo().is_none()) && number(r)
    }

    /// The body of the PR as it reads now, kept for the gates that judge it.
    // gate: none
    fn read_body(&mut self) -> Gate {
        match self.c.view("body", ".body") {
            Ok(b) => {
                self.c.body = b;
                Ok(())
            }
            // gate: none
            Err(e) => fail("item-line", format!("{} pr view: {e}", self.api())),
        }
    }

    /// git, the merge proof and autopull all read this checkout, so a PR in another repo is refused here, before
    /// anything is touched: from the wrong checkout its merge proof would test the wrong graph, or pass on an unrelated
    /// PR that shares the number.
    // gate: none
    pub(super) fn own_repo(&self) -> Gate {
        let c = &self.c;
        let here = if c.fj.is_empty() {
            agent_core::forge::remote::origin_repo(".")
        } else {
            c.fj.split_once('/').map_or("", |(_, r)| r).to_string()
        };
        if here.is_empty() {
            println!("repo: not checked, this checkout has no origin");
            return Ok(());
        }
        self.repo_is(&here)
    }

    /// own_repo's refusal of a PR outside HERE, the checkout's repo.
    // gate: none
    pub(super) fn repo_is(&self, here: &str) -> Gate {
        let c = &self.c;
        let Some(want) = c.nwo().filter(|w| !w.eq_ignore_ascii_case(here)) else {
            return Ok(());
        };
        let pr = &c.pr;
        let from = crate::land::gate::ctx::opt("", &self.repo_from);
        let (from, or) = if from.is_empty() {
            ("the repo gh picks here".to_string(), String::new())
        } else {
            (from, format!(", or pass --repo {here} for {here}#{pr}"))
        };
        // gate: none
        fail("repo", format!("#{pr} is {} ({from}), but this checkout's {} is {here}: run from a checkout of {want}{or}", c.pr_ref, c.remote))
    }

    /// An item this run did not name is only the session's guess, so before anything is touched it takes only a PR that
    /// is its work. First the repo: a session lands side PRs in other repos, and one outside the item project's repo
    /// would close the item and its row with a PR that is not their work (2026-11-07: dotfiles-private#652, a
    /// store-console skill fix, closed shape-city-steam-console and row ucp-1207). Then the PR itself: a session lands
    /// side fixes in its item's repo too, and the subagents of one coordinator share its Claude session id, so
    /// `agent-queue mine` can return a sibling's item. Such an item takes only a PR it records, or whose body names it
    /// on an "Item: <slug>" line. Not the branch: `branch:` is the last push the Stop hook saw, and a run that re-cuts
    /// its branch lands from the new one in the same turn. Why: home-config #1195 got a sibling subagent's "Item:" line
    /// on 2026-11-18 (ar-3047), and unity-core-playground#2985, an iOS side fix with no "Item:" line, closed its
    /// session's overnight release watch on 2026-11-20 (ar-3970). `--item` claims either.
    // gate: al-own-item
    pub(super) fn own_item(&mut self) -> Gate {
        if self.implied.is_empty() {
            return Ok(());
        }
        let (pr, pr_ref, item, from) = (
            self.c.pr.clone(),
            self.c.pr_ref.clone(),
            self.c.item.clone(),
            self.implied.clone(),
        );
        let project = self.c.of("project");
        let reg = crate::registry();
        if let (Some((_, name)), Some(reg), false) = (
            self.c.nwo().and_then(|r| r.split_once('/')),
            reg,
            project.is_empty(),
        ) {
            let (want, got) = (reg.repo_name(&project).to_string(), reg.canonical(name));
            if !got.eq_ignore_ascii_case(&want) {
                // gate: al-own-item
                return die(format!("#{pr} is in {} ({got}), and {item}, taken from {from}, is a {project} item in {want}: a PR outside the item's repo names its item. Pass --item {item} if this PR is that item's work (with --partial while its own PR is still to land), or give it its own item (agent-queue add --running --project {got} \"<type(area): title>\") and pass --item <that slug>", self.c.nwo().unwrap_or("")));
            }
        }
        let (prs, open_pr) = (self.item_prs(), self.c.of("open_pr"));
        let recorded = item_refs(&prs, &open_pr).any(|r| self.same_pr(r));
        if !self.sup_ref.is_empty() || recorded {
            return Ok(());
        }
        self.read_body()?;
        let named = named_item(&self.c.body);
        if named == item {
            return Ok(());
        }
        // A placeholder ("Item: <slug>", "Item: n/a") names no item, as no line does.
        let rc = if named.is_empty() {
            1
        } else {
            self.c.aq(&["show", &named]).rc
        };
        // gate: al-own-item
        match rc {
            fleet_base::EX_TEMPFAIL => die("the queue is locked by another writer: nothing touched, re-run"),
            0 => die(format!("#{pr} ({pr_ref}) is not {item}'s work, taken from {from}: its body names its item, {named}. Pass --item {named} for the item #{pr} is the work of, or --item {item} if it is this item's")),
            _ => die(format!("#{pr} ({pr_ref}) may be a side fix, not {item}'s work, taken from {from}: its body has no \"Item: {item}\" line and {item} does not record it. If it is {item}'s work, add that line to the body or pass --item {item}; else give it its own item (agent-queue add --running --project <p> \"<type(area): title>\") and pass --item <that slug>")),
        }
    }

    /// A MERGED PR skips own_head, which is what ties an open PR to this checkout. So it must be the item's some other
    /// way: the item records it (a re-run, or a --pr-only item), its body has "Item: <slug>" (one-shot writes it, and a
    /// landing stamps it before any merge), or its head commit is in this checkout's HEAD. Not the branch name: recycled
    /// worktrees reuse agent-N names across tasks.
    // gate: none
    pub(super) fn own_merged(&mut self) -> Gate {
        let refs = self.item_prs();
        if refs.iter().any(|r| *r == self.c.pr_ref || *r == self.c.pr) {
            return Ok(());
        }
        self.read_body()?;
        let c = &self.c;
        if has_item(&c.body, &c.item) || in_head(&c.head) || !self.sup_ref.is_empty() {
            return Ok(());
        }
        let has = if refs.is_empty() {
            "no PR".to_string()
        } else {
            refs.join(" ")
        };
        // gate: none
        fail("match", format!("#{} ({}, from {}) is merged, and nothing ties it to {item}: its body has no \"Item: {item}\" line, its head {} is not in this checkout's HEAD, and the item records {has}. A PR in another repo: run from a checkout of it, with --repo <owner>/<repo>. If #{} replaced {item}'s own PR and you closed that one: --supersedes <its number>", c.pr, c.pr_ref, c.head_ref, cut(&c.head), c.pr, item = c.item))
    }

    /// `--supersedes <n>` says merged #pr replaced the item's own PR #n, closed unmerged, so #pr lands the item though
    /// its body names its own session's item and its head is not in this checkout. #n must be in #pr's repo, CLOSED,
    /// opened before #pr merged (an older merged PR replaced nothing), and the item's by own_merged's ties. It takes a
    /// recorded #n off the item read here, since settle_prior refuses a closed one and once_done a second in the same
    /// repo; the queue keeps it until the record step writes the lists, so a refusal before then leaves the item as it
    /// was. Why: 2026-11-11 unity-core-playground agent-17 closed #2271 for agent-5's merged #2276, and nothing tied
    /// #2276 to its item, so the item stayed open and the session read closed without merging (bk-3).
    // gate: none
    pub(super) fn supersedes_mine(&mut self) -> Gate {
        let (pr, sup, item, api) = (
            self.c.pr.clone(),
            self.sup.clone(),
            self.c.item.clone(),
            self.api(),
        );
        if self.state != "MERGED" {
            // gate: none
            return die(format!("--supersedes takes a merged PR, and #{pr} is {}: let the session that made it land it, then re-run", self.state));
        }
        let repo = self
            .c
            .pr_ref
            .rsplit_once('#')
            .map_or(self.c.pr_ref.clone(), |(r, _)| r.to_string());
        let own = self
            .c
            .nwo()
            .map_or_else(|| sup.clone(), |r| format!("{r}#{sup}"));
        let old = self.closed_pr(&sup, &repo)?;
        let merged = match self.c.view("mergedAt", ".mergedAt") {
            Ok(t) => t,
            // gate: none
            Err(e) => return die(format!("--supersedes {sup}: {api} pr view {pr}: {e}")),
        };
        let stamp = |s: &str| fleet_base::clock::epoch_of(s);
        let (Some(opened), Some(merged)) = (stamp(old.str_at("createdAt")), stamp(&merged)) else {
            // gate: none
            return die(format!(
                "--supersedes {sup}: cannot read when #{sup} opened or #{pr} merged"
            ));
        };
        if merged < opened {
            // gate: none
            return die(format!("--supersedes {sup}: #{pr} merged before #{sup} was opened, so it did not replace it"));
        }
        let head = old.str_at("headRefOid");
        let (prs, open_pr) = (self.item_prs(), self.c.of("open_pr"));
        let recorded = item_refs(&prs, &open_pr).any(|r| r == own || r == sup);
        if !has_item(old.str_at("body"), &item) && !in_head(head) && !recorded {
            // gate: none
            return die(format!("--supersedes {sup}: nothing ties #{sup} to {item}: its body has no \"Item: {item}\" line, its head {} is not in this checkout's HEAD, and the item does not record it", cut(head)));
        }
        self.sup_ref = own;
        println!("supersedes: #{sup} closed, replaced by #{pr}");
        self.drop_sup();
        Ok(())
    }

    /// PR SUP of REPO as its forge has it, which must be closed unmerged.
    // gate: none
    fn closed_pr(&mut self, sup: &str, repo: &str) -> Gate<Value> {
        let (pr, api) = (self.c.pr.clone(), self.api());
        self.c.pr = sup.to_string();
        let query = "{state, headRefOid, body, createdAt} | tojson";
        let read = self.c.view("state,headRefOid,body,createdAt", query);
        self.c.pr.clone_from(&pr);
        let old = match read.map(|t| json::parse(&t).unwrap_or(Value::Null)) {
            Ok(v) => v,
            // gate: none
            Err(e) => {
                return die(format!(
                    "--supersedes {sup}: {api} pr view {sup} in {repo}: {e}"
                ))
            }
        };
        match old.str_at("state") {
            "CLOSED" => {}
            // gate: none
            "MERGED" => return die(format!("--supersedes {sup}: #{sup} merged, so nothing replaced it: land it with agent-land {sup}")),
            st => {
                let st = if st.is_empty() { "unreadable" } else { st };
                // gate: none
                return die(format!("--supersedes {sup}: #{sup} in {repo} is {st}, not closed: close it first (gh pr close {sup} --comment \"superseded by #{pr}\"), then re-run"));
            }
        }
        Ok(old)
    }

    /// The item read here without the superseded PR.
    pub(super) fn drop_sup(&mut self) {
        if !self.sup_ref.is_empty() {
            without(&mut self.c.it, [&self.sup_ref, &self.sup]);
        }
    }

    /// The set argument that adds "<this session>=<pr_ref>" to the item's `landed_by:` pairs; None with no session id or
    /// no repo in pr_ref. The nightly outcomes pass credits each session with the PRs it landed from these pairs;
    /// `sessions:` alone cannot say which one did (ar-2779).
    pub(super) fn landed_by(&self) -> Option<String> {
        let sid = fleet_base::var("CLAUDE_CODE_SESSION_ID");
        if sid.is_empty() || split_ref(&self.c.pr_ref).is_none() {
            return None;
        }
        let pair = format!("{sid}={}", self.c.pr_ref);
        let cur = self.c.of("landed_by");
        let has = cur.split(' ').any(|p| p == pair);
        let all = if has {
            cur
        } else {
            [cur, pair]
                .iter()
                .filter(|s| !s.is_empty())
                .cloned()
                .collect::<Vec<_>>()
                .join(" ")
        };
        Some(format!("landed_by={all}"))
    }

    /// The PR body names its work item on one "Item: <slug>" line. Before the checks, so a CI job that reads the body
    /// runs on the stamped one. A first line that is another queue item's link stays (others_link).
    // gate: none
    pub(super) fn stamp_item(&mut self) -> Gate {
        if self.c.body.is_empty() {
            self.read_body()?;
        }
        let item = self.c.item.clone();
        let Some(new) = body::stamp(&format!("{}\n", self.c.body), &item) else {
            println!("item-line: present");
            return Ok(());
        };
        if let Some(named) = self.others_link()? {
            println!("item-line: the body names another item ({named}), left as is");
            return Ok(());
        }
        let new = new.trim_end_matches('\n').to_string();
        let r = self.c.edit_body(&format!("{new}\n"));
        if r.rc != 0 {
            // gate: none
            return fail("item-line", format!("{} pr edit: {}", self.api(), last(&r)));
        }
        self.c.body = new;
        println!("item-line: added \"Item: {item}\" to the body");
        Ok(())
    }

    /// The other queue item the body's first "Item:" line links, when this landing must not cut that link; None for a
    /// placeholder or an unknown slug. On a MERGED PR, any item: a duplicate item lands on the PR that did its work
    /// (ar-4252). On an open PR, an item not done yet, and only for the stranded-PR sweep's item, which records its PR
    /// itself: the split and overlay gates find an item's other PRs by that line. Why: landing private #939 on its sweep
    /// item took the line from ar-13086, and the overlay gate of its public pair #8205 then found no private PR (ar-13624).
    // gate: none
    fn others_link(&self) -> Gate<Option<String>> {
        let merged = self.state == "MERGED";
        let named = named_item(&self.c.body);
        if named.is_empty() || !merged && self.c.of("from") != "auto:adopt" {
            return Ok(None);
        }
        let show = self.c.aq(&["show", &named, "--json"]);
        if show.rc == fleet_base::EX_TEMPFAIL {
            // gate: none
            return fail(
                "item-line",
                format!("the queue is locked by another writer, so {named} cannot be read: re-run"),
            );
        }
        let it = json::parse(show.out.trim()).filter(|_| show.rc == 0);
        Ok(it
            .filter(|it| merged || crate::queue::store::ACTIVE.contains(&it.str_at("state")))
            .map(|_| named))
    }

    /// What this PR is to an item that already records PRs: `rerun` of the one that closed it, `again` one it carries,
    /// or `more`, a further repo's. One PR per repo.
    // gate: al-item-pr-gate
    fn once_done(&self) -> Gate<&'static str> {
        let (c, refs) = (&self.c, self.item_prs());
        let (item, pr) = (&c.item, &c.pr);
        if let Some(i) = refs.iter().position(|r| self.same_pr(r)) {
            let closing = c.of("closing_pr");
            let closed = closing == c.pr_ref || closing.is_empty() && i == 0;
            return Ok(if closed { "rerun" } else { "again" });
        }
        let Some(own) = c.nwo() else {
            // gate: al-item-pr-gate
            return die(format!(
                "queue item {item} is done, and #{pr} names no repo to add it under"
            ));
        };
        // An open item can still say it carries more PRs; a done one cannot.
        let (state, out) = if c.of("state") == "done" {
            ("done", String::new())
        } else {
            (
                "open",
                format!(
                    "; if both are this item's work, agent-queue set {item} partial=yes and re-run"
                ),
            )
        };
        for r in &refs {
            match r.rsplit_once('#').filter(|(repo, _)| repo.contains('/')) {
                // gate: al-item-pr-gate
                None => return die(format!("queue item {item} is {state} and already carries a bare pr:{r}, which names no repo to tell #{pr} apart from")),
                // gate: al-item-pr-gate
                Some((repo, _)) if repo == own => return die(format!("queue item {item} is {state} and already carries {r}, and an item carries one PR per repo: give #{pr} its own item (agent-queue add --running), then --item <that slug>{out}")),
                _ => {}
            }
        }
        Ok("more")
    }

    /// The one-PR-per-repo rule on a done item, whose answer says how this landing is recorded, and on an open one
    /// unless a --partial landing (this one, or an earlier one that left `partial: yes`) says it carries more PRs: a
    /// brief that asks for two PRs in one repo lands both on its one item. Why: release-windows-only had to file
    /// ucp-1987 for #2397 (2026-11-12).
    // gate: al-item-pr-gate
    pub(super) fn item_pr_gate(&self) -> Gate<String> {
        if self.c.of("state") == "done" {
            return self.once_done().map(str::to_string);
        }
        if !self.item_prs().is_empty() && !self.c.partial && self.c.of("partial") != "yes" {
            self.once_done()?;
        }
        Ok(String::new())
    }

    /// The item's refs name a repo by the name it had when they were recorded, and a moved repo answers to both, so
    /// every comparison read the item's own PR as another one. A repo other than the landing's own is asked once per run (`gh repo
    /// view` follows the redirect; the answer is kept, so the record step's re-read is rewritten the same way even if gh
    /// then fails). GitHub only: a Forgejo landing, or a ref the forge cannot resolve, keeps its ref.
    pub(super) fn canon_item_refs(&mut self) {
        let want = &self.c.nwo().unwrap_or("").to_string();
        if !self.c.fj.is_empty() || !want.contains('/') {
            return;
        }
        let refs: Vec<String> = REF_KEYS
            .iter()
            .flat_map(|k| {
                self.c
                    .of(k)
                    .split(' ')
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
            .collect();
        let mut repos: Vec<&str> = refs
            .iter()
            .filter_map(|r| split_ref(r))
            .map(|(repo, _)| repo)
            .filter(|r| *r != want)
            .collect();
        repos.sort_unstable();
        repos.dedup();
        for old in repos {
            if !self.canon_seen.contains_key(old) {
                let now = if old.eq_ignore_ascii_case(want) {
                    want.to_string()
                } else {
                    named_now(old)
                };
                if now.eq_ignore_ascii_case(want) {
                    println!(
                        "item: {old} in the item's refs is {want}, which the forge now names it"
                    );
                }
                self.canon_seen.insert(old.to_string(), now);
            }
            if !self.canon_seen[old].eq_ignore_ascii_case(want) {
                continue;
            }
            for k in REF_KEYS
                .iter()
                .filter(|k| self.c.it.get(k).is_some())
                .collect::<Vec<_>>()
            {
                let moved = |r: &str| match r.rsplit_once('#') {
                    Some((repo, n)) if repo == old => format!("{want}#{n}"),
                    _ => r.to_string(),
                };
                let fixed: Vec<String> = self.c.of(k).split(' ').map(moved).collect();
                self.c.it.put(k, Value::Str(fixed.join(" ")));
            }
        }
    }

    /// Each other PR the item records has its merge commit, read now or from its forge, for the record step's lists.
    // gate: none
    pub(super) fn settle_prior(&mut self) -> Gate {
        let (refs, item, pr) = (self.item_prs(), self.c.item.clone(), self.c.pr.clone());
        let oids: Vec<String> = self
            .c
            .of("merged")
            .split_whitespace()
            .map(str::to_string)
            .collect();
        // Space-split lists lose an empty slot, so a shorter merged: cannot say which PR lacks its merge.
        if !oids.is_empty() && oids.len() < refs.len() {
            // gate: none
            return die(format!("queue item {item} records pr:{} with merged:{}, out of step: set both lists (agent-queue set {item} pr=... merged=...), then re-run", refs.join(" "), oids.join(" ")));
        }
        for (i, r) in refs
            .iter()
            .enumerate()
            .filter(|(_, r)| **r != self.c.pr_ref && **r != pr)
        {
            // A merge recorded now is kept too: a writer that sets a new pr: during the checks drops merged:, and the
            // record step's re-read would find none (ar-9003: private #418's first landing failed on #5558).
            if let Some(oid) = oids.get(i) {
                self.prior_oid.insert(r.clone(), oid.clone());
                continue;
            }
            let Some((repo, n)) = r.rsplit_once('#').filter(|(repo, _)| repo.contains('/')) else {
                // gate: none
                return die(format!("queue item {item} records pr:{r} with no merge, and a bare number names no repo to look it up in"));
            };
            let out = self.merge_of(r)?;
            match out.as_str() {
                // gate: none
                "MERGED" => return die(format!("queue item {item} records {r}, which its forge reads MERGED with no merge commit: record it (agent-queue set {item} merged=<sha>), then re-run")),
                // gate: none
                "CLOSED" => return die(format!("queue item {item} records {r}, closed unmerged or not found: drop it from the item's pr: (agent-queue set {item} pr=...), then re-run")),
                "OPEN" if self.c.partial => continue,
                sha if sha.len() == 40 && sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) => {
                    self.prior_oid.insert(r.clone(), out);
                }
                // gate: none
                _ => return die(format!("queue item {item} records {r}, which is {out}: land it first (agent-land {n} --repo {repo} --item {item} --partial), then #{pr}")),
            }
        }
        Ok(())
    }

    /// The merge commit of PR R as its forge has it, else its state; a PR it has not is CLOSED.
    // gate: none
    fn merge_of(&self, r: &str) -> Gate<String> {
        let dir = self.c.forge_pr(&["dir", r]).unwrap_or_default();
        let (fields, query) = ("state,mergeCommit", ".mergeCommit.oid // .state");
        let crate::child::Ran { code: rc, out, err } =
            self.c.forge(&["view", r, &dir, fields, query]);
        if !err.is_empty() {
            eprintln!("{err}");
        }
        match rc {
            0 => Ok(out),
            3 => Ok("CLOSED".into()),
            // gate: none
            _ => die(format!(
                "reading {r} from its forge failed (agent-core forge view rc {rc}): re-run"
            )),
        }
    }

    /// The --partial marker follows the merge, never the attempt. Set before it, a merge that failed left `partial: yes`
    /// on an item with nothing merged, and reap requeued it as "merged as a partial" (ar-2904). Called once the PR is
    /// known merged, ahead of the state read, the proof and the record steps, so one that fails after still leaves it.
    // gate: none
    pub(super) fn mark_partial(&self) -> Gate {
        if !self.c.partial {
            return Ok(());
        }
        self.c
            .aq_do(&["set", &self.c.item, "partial=yes"])
            // gate: none
            .or_else(|e| fail("item", e))
    }

    /// The merged body's score against comms-standard, after each ~/.cache copy of it is deleted; on a re-run of a
    /// merged PR too. A score, never a gate: the PR is merged, and the line tells its author what to fix in the next.
    pub(super) fn score_body(&self) {
        let body = match self.c.view("body", ".body") {
            Ok(b) => format!("{b}\n"),
            Err(e) => return println!("body: not scored ({} pr view: {e})", self.api()),
        };
        for line in body::drop_scratch(&body, &agent_core::session::home().join(".cache")) {
            println!("{line}");
        }
        if crate::which("comms-lint").is_none() {
            return println!("body: not scored (no comms-lint on PATH)");
        }
        let (rc, out, err) = crate::land::gate::ctx::piped(
            Command::new("comms-lint").args(["--channel", "pr-body", "-"]),
            &body,
        );
        let out = [out, err]
            .iter()
            .filter(|s| !s.is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join("\n");
        match rc {
            0 => println!("body: passes comms-lint --channel pr-body"),
            1 => println!(
                "body: {} First: {}",
                lastline(&out),
                out.lines().next().unwrap_or("").trim_start_matches(' ')
            ),
            _ => println!("body: not scored ({})", lastline(&out)),
        }
    }

    /// What `agent-queue attribute` recorded, for the item line: the PR's changed files credit the item to the registry
    /// project whose `path` owns most of them (a game inside the playground). It never fails the landing: the PR is
    /// merged, and the item keeps the project it was added under, so the line says why it was not credited.
    pub(super) fn credit(&self) -> String {
        if self.c.nwo().is_none() {
            return format!(", not credited (no repo on #{})", self.c.pr);
        }
        let files = match self.c.files_kept() {
            Ok(f) => f,
            Err(e) => return format!(", not credited ({} api: {})", self.api(), lastline(&e)),
        };
        let r = crate::queue::TOOL
            .call(&["attribute", &self.c.item])
            .stdin(&format!("{files}\n"))
            .run();
        fleet_base::signals::stop_if_caught();
        let out = format!("{}{}", r.out, r.err)
            .trim_end_matches('\n')
            .to_string();
        match (r.rc, out.as_str()) {
            (0, "") => String::new(),
            (0, out) => format!(", {out}"),
            (rc, "") => {
                format!(", not credited (agent-queue attribute exited {rc} with no output)")
            }
            (_, out) => format!(", not credited ({})", lastline(out)),
        }
    }
}

/// The name the forge gives REPO now, "" when it cannot say.
fn named_now(repo: &str) -> String {
    let mut gh = Command::new("timeout");
    gh.args([
        "30",
        "gh",
        "repo",
        "view",
        repo,
        "--json",
        "nameWithOwner",
        "-q",
        ".nameWithOwner",
    ]);
    match run(&mut gh) {
        (0, out, _) => word(&out, 0).to_string(),
        _ => String::new(),
    }
}

/// Every PR ref the item records: its `pr:` list and each word of `open_pr:`, which lists all its open PRs (ar-11430).
fn item_refs<'a>(prs: &'a [String], open_pr: &'a str) -> impl Iterator<Item = &'a str> {
    prs.iter()
        .map(String::as_str)
        .chain(open_pr.split_whitespace())
        .filter(|r| !r.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_ref_of_a_multi_pr_open_pr_counts_as_the_items() {
        // NEGATIVE CONTROL: own_item read open_pr: as one ref, so "o/r#42 o/p#9" never matched #42 (ar-11430).
        let prs = vec!["o/q#1".to_string(), String::new()];
        let refs: Vec<&str> = item_refs(&prs, "o/r#42 o/p#9").collect();
        assert_eq!(refs, ["o/q#1", "o/r#42", "o/p#9"]);
        assert_eq!(item_refs(&[], "").count(), 0);
    }

    #[test]
    fn a_ref_is_split_only_when_it_names_a_repo() {
        assert_eq!(split_ref("o/r#7"), Some(("o/r", "7")));
        for bare in ["7", "#7", "o/r", "o/r/s#7", "o/r#x"] {
            assert_eq!(split_ref(bare), None, "{bare}");
        }
    }

    /// A Forgejo body edit that fails (agent-core's error once the proxy refused every try) stops at item-line naming
    /// Forgejo's call and that error; one that goes through stamps the body.
    #[test]
    fn a_forgejo_body_edit_that_fails_stops_at_item_line_naming_its_error() {
        let proxy = "forgejo.example: the proxy in front of Forgejo refused pulls/42 4 times with a plain-text 403 \"Forbidden\", not Forgejo's";
        let s = fleet_base::test_util::calls::Script::new();
        s.on("pr-edit-body", 1, "", &format!("{proxy}\n"));
        let mut l = super::super::tests::scripted(&s, "");
        (l.c.fj, l.c.item, l.c.body) = (
            "forgejo.example/o/r".into(),
            "ship".into(),
            "Fix it.".into(),
        );
        assert_eq!(
            l.stamp_item(),
            fail("item-line", format!("Forgejo pr edit: {proxy}"))
        );
        assert_eq!(l.c.body, "Fix it.");
        // NEGATIVE CONTROL: an edit that goes through stamps the body
        let s = fleet_base::test_util::calls::Script::new();
        s.ok("pr-edit-body", "");
        assert_eq!(l.stamp_item(), Ok(()));
        assert!(has_item(&l.c.body, "ship"), "{}", l.c.body);
        assert_eq!(s.count("pr-edit-body"), 1);
    }

    #[test]
    fn the_first_item_line_names_the_item() {
        assert_eq!(named_item("a\r\nItem:  ship now\r\nItem: other"), "ship");
        assert_eq!(named_item("Items: x"), "");
        assert!(has_item("x\r\nItem: ship\r\n", "ship") && !has_item("Item: ship it", "ship"));
    }

    #[test]
    fn a_superseded_pr_leaves_with_its_merge() {
        let mut it = json::parse(r#"{"pr":"o/r#1 o/s#2","merged":"aa bb"}"#).unwrap();
        without(&mut it, ["o/r#1", "1"]);
        assert_eq!((it.str_at("pr"), it.str_at("merged")), ("o/s#2", "bb"));
        let mut it = json::parse(r#"{"pr":"o/r#1 o/s#2","merged":"aa"}"#).unwrap();
        without(&mut it, ["o/r#1", "1"]);
        assert_eq!(it.str_at("pr"), "o/r#1 o/s#2"); // out of step: settle_prior stops on it
    }
}

#[cfg(test)]
mod gates;
#[cfg(test)]
mod named;
#[cfg(test)]
mod place;
#[cfg(test)]
mod record;
