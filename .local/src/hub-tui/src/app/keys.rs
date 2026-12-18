//! Navigation and the per-tab key handlers.

use super::*;

impl App {
    pub(super) fn go(&mut self, t: Tab) {
        self.tab = t;
        self.scroll = 0;
        self.infra_open = None;
        self.log_days = false;
        self.log_actions = false;
        self.log_work = false;
        self.seek = None;
        self.run_want = None;
        self.session_want = None;
        self.boards_catch_up();
        if t == Tab::Log {
            self.read_log_tab();
        }
        if t == Tab::Sessions {
            self.read_sessions_shown();
        }
        if t == Tab::Alerts {
            self.read_reds();
            self.read_alerts();
        }
        if t == Tab::Schedules {
            self.read_schedules();
        }
        self.read_polled(t, false);
        if t == Tab::Releases {
            self.read_releases();
        }
        if reads_runs(t) {
            self.read_builds();
        }
        if t == Tab::Costs {
            self.read_costs();
        }
        if t == Tab::Daily {
            self.daily_outbox = false;
            self.read_focus();
        }
        if t == Tab::Reports {
            self.read_reports();
        }
        if t == Tab::Flow {
            self.read_queue();
            self.read_folds();
            self.read_pipeline();
        }
        // Every project's rows are Tasks', so Projects shows its list or a project's page.
        let every = self.pv.open && self.tv.project.is_none();
        if t == Tab::Projects {
            if every {
                self.pv.close(&mut self.tv);
            }
            self.read_projects();
            self.read_deliverables_due();
        }
        if t == Tab::Tasks {
            if !every {
                self.pv.open(&mut self.tv, None);
            }
            self.read_projects();
        }
        self.read_ladder_due();
        self.read_coverage_due();
        // The Overview's sections are Home's cards, so it reads what Home reads.
        if t.cards() {
            self.read_home();
            self.read_home_cards();
        }
    }

    /// Whether no search, filter or ladder box on the Projects list is taking typed keys, so a
    /// capital letter is a command (P focus, I intake).
    fn list_keys_free(&self) -> bool {
        self.pv.table.typing.is_none()
            && !self.pv.sfocus
            && !self.pv.dfocus
            && !self.pv.cfocus
            && !self.pv.lfocus
    }

    /// The Projects tab's keys: the list's (projtab.rs), or with the rows open theirs
    /// (tasktab.rs), where Esc clears a filter first and then, like Backspace, goes back.
    pub(super) fn projects_key(&mut self, k: KeyEvent) -> bool {
        // The tab's own inner tabs (the list, Sprints, Deliverables): Left/Right switch them.
        let typing = self.tv.typing()
            || self.pv.table.typing.is_some()
            || self.pv.dv.typing.is_some()
            || self.pv.lv.typing.is_some()
            || self.pv.cv.typing.is_some()
            || self.pv.rv.typing.is_some();
        if let (KeyCode::Left | KeyCode::Right, false) = (k.code, typing) {
            if self.pv.step_top(&mut self.tv, k.code == KeyCode::Left) {
                self.scroll = 0;
                return true;
            }
        }
        if !self.pv.open {
            let cards = self.cards().cards;
            if let (KeyCode::Char(key @ ('P' | 'I')), true) = (k.code, self.list_keys_free()) {
                if let Some(c) = self.pv.selected(&cards) {
                    let (profile, name) = (c.profile.clone(), c.project.clone());
                    if key == 'P' {
                        self.prio_act(profile, name, hub_core::projects::next_prio(&c.prio));
                    } else {
                        self.intake_act(profile, name, hub_core::projects::next_intake(&c.intake));
                    }
                }
                return true;
            }
            // The Ladder before its read says it is reading; Esc goes back.
            if self.pv.lfocus {
                if let Some(l) = &self.ladder {
                    return self.pv.lkey(&mut self.tv, k, &cards, l, self.page);
                }
                if k.code == KeyCode::Esc {
                    self.pv.lfocus = false;
                    return true;
                }
                return false;
            }
            // Coverage before its read says it is reading; Esc goes back.
            if self.pv.cfocus {
                if let Some(c) = &self.coverage {
                    return self.pv.ckey(&mut self.tv, k, &cards, c, self.page);
                }
                if k.code == KeyCode::Esc {
                    self.pv.cfocus = false;
                    return true;
                }
                return false;
            }
            // Deliverables before its read says it is reading, or why it failed; d/Esc go back.
            if self.pv.dfocus {
                if let Some(Ok(d)) = &self.deliverables {
                    return self.pv.dkey(&mut self.tv, k, &cards, d, self.page);
                }
                if let KeyCode::Esc | KeyCode::Char('d') = k.code {
                    self.pv.dfocus = false;
                    return true;
                }
                return false;
            }
            // Sprints takes no key of its own: Esc goes back to the list.
            if self.pv.sfocus {
                if k.code == KeyCode::Esc {
                    self.pv.sfocus = false;
                    return true;
                }
                return false;
            }
            return self.pv.key(&mut self.tv, k, &cards, self.page);
        }
        // An opened project's inner tabs: Left/Right switch them, and every inner tab but Rows
        // takes its own keys (projtab.rs `page_key`); the row keys are Rows' alone.
        if !self.tv.typing() && self.tv.project.is_some() {
            let name = self.tv.project.as_ref().map(|(_, n)| n.clone());
            let pg = self
                .proj_page
                .as_ref()
                .filter(|pg| Some(&pg.project) == name.as_ref());
            let feed = self.tasks.as_ref().and_then(|t| t.as_ref().ok());
            if self.pv.page_key(&mut self.tv, k, pg, feed, self.page) {
                self.scroll = 0;
                self.read_sprint_due();
                return true;
            }
        }
        if let (false, KeyCode::Char('R'), Some((_, name))) =
            (self.tv.typing(), k.code, self.tv.project.clone())
        {
            self.open_releases(&name);
            return true;
        }
        if let (false, KeyCode::Char('A'), Some((_, name))) =
            (self.tv.typing(), k.code, self.tv.project.clone())
        {
            self.open_alerts(&name);
            return true;
        }
        if !self.tv.typing() {
            let v = &self.tv;
            let filtered = self.pv.rows_shown(v) && (!v.table.is_default() || v.said.is_some());
            if k.code == KeyCode::Backspace || (k.code == KeyCode::Esc && !filtered) {
                self.pv.close(&mut self.tv);
                self.scroll = 0;
                return true;
            }
        }
        // With no rows read there is nothing to clear: Esc still goes back.
        if self.pv.rows_shown(&self.tv) && self.board_key(k) {
            return true;
        }
        if k.code == KeyCode::Esc && !self.tv.typing() {
            self.pv.close(&mut self.tv);
            return true;
        }
        false
    }

    /// The Tasks tab's keys: every project's rows take the row keys alone, and Esc only clears
    /// the view (there is no list to go back to).
    pub(super) fn tasks_key(&mut self, k: KeyEvent) -> bool {
        self.board_key(k)
    }

    /// The rows' own keys (tasktab.rs). With a prompt open every key is its; the page keeps the selected row in view (draw).
    pub(super) fn board_key(&mut self, k: KeyEvent) -> bool {
        let feed = match &self.tasks {
            Some(Ok(f)) => Some(f),
            _ => None,
        };
        match self.tv.key(k, feed, self.page) {
            tasktab::Ask::Pass => false,
            tasktab::Ask::Done => true,
            tasktab::Ask::Write(label, w) => {
                self.tasks_act(label, w);
                true
            }
            tasktab::Ask::Open(sheet, line) => {
                self.tv.said = Some(edit_in_tmux(&sheet, line));
                true
            }
        }
    }

    /// The Flow tab's own keys (queuetab.rs): j/k, PgUp/PgDn, space, g/G and Ctrl-d/Ctrl-u
    /// pick a row, a candidate or an inbox line, `/ f s S x` are the shared table's, Enter opens
    /// a row's detail and Esc closes it or clears the view, +/- move the priority of an active
    /// item, C folds or opens the candidates (open at first) and p promotes one, I folds or opens
    /// the inbox and m approves a line's kept answer. `a` opens the action menu on the selection
    /// (`queuetab::acts`), `c` opens it at an item's Cancel and `H` opens the picked rail stage's
    /// switch; while it is open every key is the menu's. The draw keeps the selected row in view.
    pub(super) fn queue_key(&mut self, k: KeyEvent) -> bool {
        // g and G take the page to its very top (the headings) and bottom (the Candidates fold),
        // which keeping the selected row in view alone would stop short of.
        let typing = self.qv.table.typing.is_some() || self.qv.menu.is_some();
        match k.code {
            _ if typing => {}
            KeyCode::Char('g') | KeyCode::Home => self.scroll = 0,
            KeyCode::Char('G') | KeyCode::End => self.scroll = usize::MAX / 2,
            _ => {}
        }
        let took = (!typing && self.rail_key(k))
            || match self.qv.key(
                k,
                self.queue.as_ref(),
                cands_of(&self.candidates),
                self.page,
                jobs::now(),
            ) {
                queuetab::Ask::Pass => false,
                queuetab::Ask::Done => true,
                queuetab::Ask::Menu(arm) => {
                    self.open_menu(arm);
                    true
                }
                queuetab::Ask::Switch => {
                    self.open_switch();
                    true
                }
                queuetab::Ask::Run(label, run) => {
                    self.run_menu(label, run);
                    true
                }
                queuetab::Ask::Bump(slug, prio) => {
                    let e =
                        entry("queue.bumped", &slug).to(serde_json::json!({ "priority": prio }));
                    self.queue_act(format!("bump {slug} to {prio}"), e, move |r| {
                        hub_core::queue::bump(r, &slug, prio)
                    });
                    true
                }
                queuetab::Ask::Promote(label, w) => {
                    let e = w.audit_entry(&hub_core::audit::local_actor(), "hub");
                    self.queue_act(label, e, move |r| hub_core::tasks::apply(r, &w));
                    true
                }
                queuetab::Ask::Follow(l) => {
                    self.follow(&l);
                    true
                }
            };
        self.inbox_opened();
        self.gates_opened();
        took
    }

    /// The action menu on the Flow selection: an item's from its state's flow.json actions (at
    /// `arm`'s confirm for `c`), a candidate's, or, on an inbox line or with the open inbox below
    /// nothing, the inbox's.
    fn open_menu(&mut self, arm: Option<&'static str>) {
        let Some(q) = self.queue.as_ref() else {
            return;
        };
        let now = jobs::now();
        let cands = cands_of(&self.candidates);
        let rail = self.rail(q, now);
        // With the rail on the inbox, `a` off an inbox line is the inbox's own menu (Propose,
        // Apply, the switches), which an item or candidate row would otherwise shadow.
        let on_inbox = matches!(self.qv.line.picked(&rail), Some(hub_core::flow::Pick::Node(n))
            if n.table.as_ref().is_some_and(|t| t.section == hub_core::flow::INBOX_TABLE));
        let line = self.qv.selected_line(q, cands, now);
        let inbox = self.qv.inbox.as_ref().filter(|_| self.qv.inbox_open);
        let m = if let Some(r) = inbox.filter(|_| arm.is_none() && (line.is_some() || on_inbox)) {
            Ok(queuetab::acts::inbox(r, line, &self.qv.approved))
        } else if let Some(i) = self.qv.selected(q, now) {
            let acts = queuetab::acts::actions_of(&rail, i);
            match arm {
                Some(_) => queuetab::acts::cancel(i, &acts),
                None => Ok(queuetab::acts::item(i, &acts)),
            }
        } else if let Some(c) = self.qv.selected_cand(q, cands, now) {
            Ok(queuetab::acts::candidate(c))
        } else if let Some(r) = inbox {
            Ok(queuetab::acts::inbox(r, None, &self.qv.approved))
        } else {
            Err("j/k onto a row, a candidate or an inbox line (I opens the inbox)".into())
        };
        match m {
            Ok(m) => self.qv.menu = Some(m),
            Err(e) => self.qv.said = Some(Err(e)),
        }
    }

    /// The hold switch of the stage picked on the rail (`[ ]`), as its switch on agent-web's rail.
    fn open_switch(&mut self) {
        let Some(q) = self.queue.as_ref() else {
            return;
        };
        let rail = self.rail(q, jobs::now());
        let m = match self.qv.line.picked(&rail) {
            Some(hub_core::flow::Pick::Link(l)) => queuetab::acts::link(l),
            _ => Err("[ ] onto a stage of the rail to switch its hold".into()),
        };
        match m {
            Ok(m) => self.qv.menu = Some(m),
            Err(e) => self.qv.said = Some(Err(e)),
        }
    }

    /// The rail's keys over the Flow table (flowline.rs): `[ ] { }` move the pick, Enter opens
    /// the marked problem's item and Esc unmarks it. A new pick on the rail picks the table's state
    /// with it.
    fn rail_key(&mut self, k: KeyEvent) -> bool {
        let line_key = matches!(
            k.code,
            KeyCode::Char('[' | ']' | '{' | '}') | KeyCode::Esc | KeyCode::Enter
        );
        let Some(q) = self.queue.as_ref().filter(|_| line_key) else {
            return false;
        };
        if k.modifiers.contains(KeyModifiers::CONTROL) {
            return false;
        }
        let rail = self.rail(q, jobs::now());
        let was = self.qv.line.picked(&rail).map(|e| e.key().to_string());
        match self.qv.line.key(k.code, &rail) {
            flowline::Took::No => false,
            flowline::Took::Moved => {
                if let Some(e) = self.qv.line.picked(&rail) {
                    if was.as_deref() != Some(e.key()) {
                        self.qv.follow(e);
                    }
                }
                true
            }
            flowline::Took::Open(slug) => {
                self.open_queue(&slug);
                self.scroll = 0;
                true
            }
        }
    }

    /// The Sessions tab's keys (controls.rs): j/k pick a session, a letter arms an action's
    /// confirm, and with one armed every key is the confirm's; `/ f s S` are the shared table's
    /// and Esc clears its view; T reloads the runners when a timer is stopped; Enter opens the selected session's
    /// detail and goes to it. The page scrolls with PgUp/PgDn, space and g/G, and keeps
    /// the selected row in view while no detail is open.
    pub(super) fn sessions_key(&mut self, k: KeyEvent) -> bool {
        let armed = |c: &Controls| c.confirm.is_some() || c.starting.is_some();
        // Left/Right step the inner tabs from a list only: not while a query is typed, a confirm
        // wants an account, or a session's detail or a runner's page is open.
        let typing = self.controls.table.typing.is_some() || self.fleet_table.typing.is_some();
        let list = !self.controls.open && self.fleet_page.is_none();
        if list
            && !typing
            && !armed(&self.controls)
            && matches!(k.code, KeyCode::Left | KeyCode::Right)
        {
            let to = innertabs::step_key("sessions", self.sessions_inner, k.code);
            self.sessions_go(to);
            return true;
        }
        match self.sessions_inner {
            "runners" => return self.fleet_key(k),
            "shepherd" => return false,
            _ => {}
        }
        let was = (
            self.controls.open,
            self.controls.table.sel,
            armed(&self.controls),
        );
        match self.controls.key(k) {
            Ask::Pass => return false,
            Ask::Done => {}
            Ask::Run(t, a, acct) => self.act(t, a, acct),
            Ask::Start(name) => self.start_timer(name),
        }
        self.read_page();
        // The detail draws under the whole table, so the view goes to it when it opens, changes
        // row or a confirm is armed, and otherwise stays where the reader scrolled it.
        if self.controls.open {
            let now_armed = armed(&self.controls);
            if !was.0 || was.1 != self.controls.table.sel || (now_armed && !was.2) {
                self.seek = Some(DETAIL);
            }
            return true;
        }
        self.seek = None;
        // The strip and the stage counts line, then the table's own header.
        let at = 2 + self.controls.above() + self.controls.table.sel;
        let h = self.page.max(1);
        if at < self.scroll {
            self.scroll = at;
        } else if at >= self.scroll + h {
            self.scroll = at + 1 - h;
        }
        true
    }

    /// Log's ranked sessions: the last `outcomes::DAYS` days' sessions worst first, one line
    /// each, and the command that prints any one's full card.
    pub(super) fn ranked_lines(&self, w: usize) -> Vec<Line<'static>> {
        let clip = |t: String, st| crate::fit::clip_line(Line::styled(t, st), w);
        let mut l = vec![];
        match &self.ranked {
            None => l.push(clip(
                "Reading agentctl-session-outcomes worst.".into(),
                self.p.dim(),
            )),
            Some(Err(e)) => l.push(clip(format!("No ranking: {e}"), self.p.warn())),
            Some(Ok(rows)) if rows.is_empty() => l.push(clip(
                "No session with friction this week.".into(),
                self.p.dim(),
            )),
            Some(Ok(rows)) => {
                l.extend(
                    rows.iter()
                        .map(|r| clip(r.line(), ratatui::style::Style::default())),
                );
                l.push(clip(
                    "  a full card: agentctl-session-outcomes card <id>".into(),
                    self.p.dim(),
                ));
            }
        }
        l
    }

    /// Log's keys. With the day list open (h): j/k pick a day, Enter opens it, Esc, Backspace
    /// or h go back. Otherwise Left/Right step the inner tabs, h opens the day list, a `FOLDS`
    /// key opens the inner tab holding its section, and the day's keys.
    pub(super) fn log_key(&mut self, k: KeyEvent) -> bool {
        if self.log_days {
            if matches!(
                k.code,
                KeyCode::Esc | KeyCode::Backspace | KeyCode::Char('h')
            ) {
                self.log_days = false;
                self.scroll = 0;
                return true;
            }
            return self.history_key(k);
        }
        if self.log_work && self.work_key(k) {
            return true;
        }
        if self.log_actions && self.actions_key(k) {
            return true;
        }
        match k.code {
            KeyCode::Left | KeyCode::Right => {
                let to = innertabs::step_key("log", self.log_inner, k.code);
                self.log_go(to);
            }
            // `W` and `A` open Work's or Actions' inner tab and give its table the keys.
            KeyCode::Char('W') => {
                self.log_go("work");
                self.log_work = true;
            }
            KeyCode::Char('A') => {
                self.log_go("actions");
                self.log_actions = true;
            }
            // Enter and `/` are the table of the inner tab shown, Work's or Actions'.
            KeyCode::Enter | KeyCode::Char('/')
                if !self.log_actions && !self.log_work && self.log_shows("work") =>
            {
                self.log_work = true;
                return k.code == KeyCode::Enter || self.work_key(k);
            }
            KeyCode::Enter | KeyCode::Char('/')
                if !self.log_actions && !self.log_work && self.log_shows("actions") =>
            {
                self.log_actions = true;
                return k.code == KeyCode::Enter || self.actions_key(k);
            }
            KeyCode::Char('h') => {
                self.log_go("day");
                self.log_days = true;
                self.scroll = 0;
            }
            KeyCode::Char(c) if FOLDS.iter().any(|f| f.1 == c) => {
                let Some(&(name, ..)) = FOLDS.iter().find(|f| f.1 == c) else {
                    return true;
                };
                if let Some(id) = innertabs::named(innertabs::of("log"), name) {
                    self.log_go(id);
                    self.seek = Some(name);
                }
            }
            KeyCode::Char('V') if self.log_shows("verdicts") => {
                self.ask_filter = (self.ask_filter + 1) % ASK_FILTERS.len();
            }
            // The day's keys step the day Day shows; on another inner tab they are not Log's.
            KeyCode::Char('[' | ']' | 't') if !self.log_shows("day") => return false,
            _ => return self.today_key(k),
        }
        true
    }

    pub(super) fn actions_key(&mut self, k: KeyEvent) -> bool {
        log_table_key::<hub_core::actions::Action>(
            &mut self.actions_table,
            &mut self.log_actions,
            k,
        )
    }

    /// The Work table's keys, and `d` to step its window. A past day in the stepper is the
    /// window while it is picked, so the first `d` goes back to the window it replaced.
    pub(super) fn work_key(&mut self, k: KeyEvent) -> bool {
        if self.work_table.typing.is_none() && k.code == KeyCode::Char('d') {
            if self.day.is_some() {
                self.open_day(None);
            } else {
                self.work_window = (self.work_window + 1) % logtab::WORK_WINDOWS.len();
            }
            return true;
        }
        log_table_key::<hub_core::worklog::Work>(&mut self.work_table, &mut self.log_work, k)
    }

    /// The day's keys on Log: `[` and `]` step a day, n and N jump between sections.
    pub(super) fn today_key(&mut self, k: KeyEvent) -> bool {
        let days = self.boards.as_ref().map_or(&[][..], |b| b.days.as_slice());
        let at = match &self.day {
            Some(d) => days.iter().position(|x| x == d),
            None => days.len().checked_sub(1),
        };
        match k.code {
            KeyCode::Char('[') => {
                if let Some(i) = at.filter(|i| *i > 0) {
                    self.open_day(Some(days[i - 1].clone()));
                }
            }
            KeyCode::Char(']') => match at {
                Some(i) if i + 2 < days.len() => self.open_day(Some(days[i + 1].clone())),
                Some(i) if i + 2 == days.len() => self.open_day(None),
                _ => {}
            },
            KeyCode::Char('t') if self.day.is_some() => self.open_day(None),
            KeyCode::Char('n' | 'N') => self.next_section(k.code == KeyCode::Char('n')),
            _ => return false,
        }
        true
    }

    /// Show the outbox on the Daily tab (true) or the note (false), and read what is shown.
    pub(super) fn show_outbox(&mut self, on: bool) {
        self.daily_outbox = on;
        self.outbox_said = None;
        self.scroll = 0;
        self.read_daily();
    }

    /// Daily's own keys: `o` shows the outbox and `o` or Esc goes back to the note; on the
    /// outbox Enter edits it, and on the note `[` and `]` step to the day before or after that
    /// has a note, `t` goes back to today.
    pub(super) fn daily_key(&mut self, k: KeyEvent) -> bool {
        if self.daily_outbox {
            match k.code {
                KeyCode::Char('o') | KeyCode::Esc => self.show_outbox(false),
                KeyCode::Enter => {
                    let path = match &self.outbox {
                        Some(Ok(v)) if !v.doc.path.is_empty() => Some(v.doc.path.clone()),
                        _ => None,
                    };
                    self.outbox_said = Some(match path {
                        Some(p) => edit_in_tmux(&p, 1),
                        None => Err("the outbox has not been read yet: press r".into()),
                    });
                }
                _ => return false,
            }
            return true;
        }
        if k.code == KeyCode::Char('o') {
            self.show_outbox(true);
            return true;
        }
        let note = match &self.focus {
            Some(Ok(v)) => Some(&v.note),
            _ => None,
        };
        let day = match k.code {
            KeyCode::Char('[') => note.and_then(|n| n.prev_target.clone()),
            KeyCode::Char(']') => note.and_then(|n| n.next_target.clone()),
            KeyCode::Char('t') if self.focus_day.is_some() => None,
            _ => return false,
        };
        if k.code != KeyCode::Char('t') && day.is_none() {
            return true;
        }
        // The next day with a note may be today's, which is the live view.
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();
        self.focus_day = day.filter(|d| *d != today);
        self.scroll = 0;
        self.read_focus();
        true
    }

    /// Settings' Fleet and Bars table keys (`settingstab::Tables`); a changed view scrolls to the top.
    pub(super) fn settings_key(&mut self, k: KeyEvent) -> bool {
        let read = self.polls.settings.data.as_ref();
        match self.on.tables.key(self.on.settings, k, read) {
            Took::No => false,
            Took::Typing => true,
            Took::View => {
                self.scroll = 0;
                true
            }
        }
    }

    /// Reports' and Settings' own keys: Left and Right step the inner tab, each from its top.
    pub(super) fn inner_key(&mut self, k: KeyEvent) -> bool {
        let (tab, on) = match self.tab {
            Tab::Reports => (innertabs::of("reports"), &mut self.on.reports),
            Tab::Settings => (innertabs::of("settings"), &mut self.on.settings),
            _ => return false,
        };
        if k.modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
            || !matches!(k.code, KeyCode::Left | KeyCode::Right)
        {
            return false;
        }
        *on = innertabs::step(tab, on, k.code == KeyCode::Left);
        self.scroll = 0;
        true
    }

    /// A request's word on Reports or Settings: the inner tab it names. On Reports a past day is
    /// Archive and any other word Today; on Settings a word naming none leaves it as it is.
    pub(super) fn name_inner(&mut self, q: &str) {
        self.scroll = 0;
        if self.tab == Tab::Reports {
            let today = chrono::Local::now().format("%Y-%m-%d").to_string();
            self.on.reports = reportstab::inner_of(q, &today);
        } else if let Some(id) = innertabs::named(innertabs::of("settings"), q) {
            self.on.settings = id;
        }
    }

    /// Show a day on Log (None: the newest, live one) and read its record.
    pub(super) fn open_day(&mut self, d: Option<String>) {
        self.day = d;
        self.scroll = 0;
        if let Some(b) = self.boards.as_mut() {
            b.rec = boards::record(&self.files.daylog, self.day.as_deref());
        }
    }

    /// Log's day list's keys: j/k pick a day, Enter opens it.
    pub(super) fn history_key(&mut self, k: KeyEvent) -> bool {
        let n = self.boards.as_ref().map_or(0, |b| b.hist.len());
        let last = n.saturating_sub(1);
        let page = self.page.max(1);
        match k.code {
            KeyCode::Char('j') | KeyCode::Down => self.hist_sel = (self.hist_sel + 1).min(last),
            KeyCode::Char('k') | KeyCode::Up => self.hist_sel = self.hist_sel.saturating_sub(1),
            KeyCode::PageDown | KeyCode::Char(' ') => {
                self.hist_sel = (self.hist_sel + page).min(last)
            }
            KeyCode::PageUp => self.hist_sel = self.hist_sel.saturating_sub(page),
            KeyCode::Char('g') | KeyCode::Home => self.hist_sel = 0,
            KeyCode::Char('G') | KeyCode::End => self.hist_sel = last,
            KeyCode::Enter => {
                let Some(b) = &self.boards else { return true };
                // Rows are newest first; the newest is the live day.
                let Some(row) = b.hist.iter().rev().nth(self.hist_sel) else {
                    return true;
                };
                let d = (self.hist_sel > 0 || !row.live).then(|| row.date.clone());
                self.open_day(d);
                self.log_days = false;
            }
            _ => return false,
        }
        true
    }

    /// The Jobs page's own keys; false hands the key to the global ones.
    /// n and N jump to the next or the previous section heading (Log, Infra).
    pub(super) fn next_section(&mut self, forward: bool) {
        let at = self.sections.iter().map(|s| s.1);
        if forward {
            if let Some(s) = at.clone().find(|s| *s > self.scroll) {
                self.scroll = s;
            }
        } else {
            self.scroll = at.rev().find(|s| *s < self.scroll).unwrap_or(0);
        }
    }

    /// Home from the reads held, as the page draws it.
    pub(super) fn home_build(&self) -> hub_core::home::Home {
        hub_core::home::build(
            self.boards.as_ref().map(|b| &b.watch.state),
            self.queue.as_ref(),
            self.tasks.as_ref(),
            self.infra.as_ref(),
            hub_core::jobs::now(),
        )
    }

    /// Home's status grid (hub_core::cards) over each tab's read as this App holds it: a card
    /// says reading until its tab's read answers. `home` is the build the page's Needs you card
    /// takes, so the Sessions card's Need you is the sessions it lists (`Home::waiting_sessions`).
    pub(super) fn home_cards(
        &self,
        home: &hub_core::home::Home,
        infra: Option<&Infra>,
    ) -> Vec<hub_core::cards::Card> {
        let projects = self.projects.as_ref().map(|_| self.cards());
        let waits = home.waiting_sessions();
        // A stat while the day-log record is unchanged (`phone::merged_today` keeps its parse).
        let merged = hub_core::phone::merged_today();
        let now = jobs::now();
        // The Flow card's rail, the Flow tab's (`App::rail`): reading until the queue is in.
        let rail = self.queue.as_ref().map(|q| self.rail(q, now));
        hub_core::cards::grid(&hub_core::cards::Reads {
            sessions: self.controls.all().map(Ok),
            waits: Some(Ok(&waits)),
            silent: &self.controls.silent,
            board: self
                .tasks
                .as_ref()
                .map(|t| t.as_ref().map_err(String::as_str)),
            queue: self.queue.as_ref().map(Ok),
            merged: merged.as_deref(),
            now,
            pipeline: self.line.pipeline.as_ref(),
            alerts: self.alerts.as_ref().map(Ok),
            infra: infra.map(Ok),
            costs: self.costs.as_ref().map(Ok),
            releases: self.releases.as_ref().map(Ok),
            schedules: self.schedules.as_ref().map(Ok),
            projects: projects.as_ref().map(Ok),
            rail: rail.as_ref(),
            needs: Some(home.waiting().count),
            trader: self.polls.trader.data.as_ref().map(Ok),
        })
    }

    /// Every card a widget can name, in Home's order: Needs you and Main red from Home's own
    /// read, then the grid (what agent-web's `/widget.json` serves, and `hub cards --json` prints).
    pub fn widget_cards(&self) -> Vec<hub_core::cards::Card> {
        let mut home = self.home_build();
        match &self.proposals {
            Some(open) => home.set_proposals(open),
            None => home.proposals_unread = true,
        }
        let mut all = vec![
            hub_core::cards::needs(&home),
            hub_core::cards::main_red(&home),
        ];
        all.extend(self.home_cards(&home, self.infra.as_ref()));
        all
    }

    /// The reads Home's cards map beside its own, each its tab's: on entering Home and on `r`.
    /// A tab's tick cadence stays its own; the grid shows the last read until then.
    pub(super) fn read_home_cards(&mut self) {
        self.read_sessions();
        self.read_reds();
        self.read_alerts();
        self.read_costs();
        self.read_trader();
        self.read_schedules();
        self.read_releases();
        self.read_cards();
    }

    /// Every card's read here and now, for `--once`: what the App does not hold yet is read
    /// side by side, so the printed page waits for the slowest read, not their sum.
    pub fn read_home_cards_now(&mut self) {
        if let Some(b) = &self.boards {
            self.controls.read(Some(&b.watch.state), None);
        }
        let runner = self.runner.as_ref();
        let (items, gather) = (self.queue_items(), self.seams.gather);
        let now = jobs::now();
        // One `fleet-bench reds` for Schedules and Alerts: whichever asks second waits for it.
        let reds = std::sync::OnceLock::new();
        let reds = &reds;
        std::thread::scope(|s| {
            let sessions = s.spawn(|| {
                use hub_core::session_table as table;
                (gather(runner), table::feed(runner, &table::registry()))
            });
            let costs = s.spawn(|| {
                hub_core::costs::read_card(runner, &hub_core::costs::Paths::from_env(), now)
            });
            let read_reds = move || reds.get_or_init(|| hub_core::reds::read(runner)).clone();
            let schedules = s.spawn(move || {
                let paths = hub_core::fleet::Paths::from_env();
                hub_core::schedules::read_with(&paths, runner, || read_reds().map(|r| r.open))
            });
            let releases = s.spawn(|| hub_core::releases::read(runner, &items));
            let trader = s.spawn(move || hub_core::money::trader_today_from_prom(now));
            let daylog = &self.files.daylog;
            let projects = s.spawn(move || projtab::load(runner, daylog));
            // `--once` with no tab has read Alerts already; it is not read twice.
            let alerts = self
                .infra
                .as_ref()
                .filter(|_| self.alerts.is_none())
                .map(|i| {
                    s.spawn(move || {
                        let reds = read_reds();
                        (hub_core::alerts::read(i, reds.clone(), now), reds)
                    })
                });
            if let Ok((snap, feed)) = sessions.join() {
                self.controls.set(snap);
                self.controls.read_feed(feed);
            }
            self.costs = costs.join().ok();
            self.schedules = schedules.join().ok();
            self.releases = releases.join().ok();
            if let Ok(t) = trader.join() {
                self.polls.trader.got(t);
            }
            self.projects = projects.join().ok();
            if let Some((a, reds)) = alerts.and_then(|h| h.join().ok()) {
                self.alerts = Some(a);
                self.reds = Some(reds);
            }
        });
    }

    /// Home's own keys. The page: F queues a fix for Since last night's next bad area. Needs you:
    /// its table keys (/ f s S x, Esc clears its view first) and Enter opens the proposals table.
    /// The proposals table: the table keys, j/k, Enter the record, a accept, d reject; Esc steps
    /// back out.
    pub(super) fn home_key(&mut self, k: KeyEvent) -> bool {
        if !self.prv.open {
            if !self.hv.typing() && k.code == KeyCode::Char('F') {
                self.queue_fix();
                return true;
            }
            if self.hv.needs.typing.is_none() {
                if k.code == KeyCode::Enter && !open_rows(&self.proposals).is_empty() {
                    self.prv.open = true;
                    return true;
                }
                if k.code == KeyCode::Esc && !self.hv.needs.is_default() {
                    self.hv.needs.clear();
                    self.scroll = 0;
                    return true;
                }
                // Needs you hides its empty chips, so `f` steps over the ones drawn.
                if k.code == KeyCode::Char('f') {
                    let needs = self.home_build().needs;
                    self.hv.needs.view.cycle_shown(&needs);
                    self.scroll = 0;
                    return true;
                }
            }
            return match self.hv.needs.key::<Need>(k.code) {
                Took::View => {
                    self.scroll = 0;
                    true
                }
                Took::Typing => true,
                Took::No => false,
            };
        }
        if self.prv.table.key::<Proposal>(k.code) != Took::No {
            return true;
        }
        let rows = self.prv.shown(open_rows(&self.proposals)).len();
        let pv = &mut self.prv;
        if pv.table.moves(k, rows, self.page) {
            return true;
        }
        match k.code {
            KeyCode::Enter => pv.detail = !pv.detail,
            KeyCode::Char('a') => self.decide_proposal(true),
            KeyCode::Char('d') => self.decide_proposal(false),
            KeyCode::Esc | KeyCode::Backspace if pv.detail => pv.detail = false,
            KeyCode::Esc if !pv.table.is_default() => pv.table.clear(),
            KeyCode::Esc | KeyCode::Backspace => pv.open = false,
            _ => return false,
        }
        true
    }

    /// Infra's own keys. The summary: Left/Right switch the inner tab, n/N jump between
    /// sections, the table keys (/ f s S x, Esc) go to the inner tab's table that has them and
    /// `c` passes them on (`infratables`); on Runs, Enter opens the runs table; on Pipelines the
    /// table keys and j/k are its table's and Enter opens the selected row's detail; elsewhere
    /// Enter and the jobs keys (/ s f h) open the jobs table. The runs and jobs tables: their
    /// keys, and Esc with nothing to clear goes back to the summary.
    pub(super) fn infra_key(&mut self, k: KeyEvent) -> bool {
        // A page: Esc back to the tables, `o` its Grafana board, Left/Right another inner tab;
        // the rest scroll it.
        if let Some(page) = self
            .infra_page
            .as_ref()
            .filter(|_| self.infra_open != Some(Opened::Jobs))
        {
            match k.code {
                KeyCode::Esc | KeyCode::Backspace => self.close_infra_page(),
                KeyCode::Char('o') => match page.grafana() {
                    Some(u) => open(&u),
                    None => return false,
                },
                KeyCode::Left | KeyCode::Right => {
                    self.close_infra_page();
                    return self.infra_key(k);
                }
                _ => return false,
            }
            return true;
        }
        if self.infra_open == Some(Opened::Runs) {
            let v = &self.ci;
            let root = v.table.is_default() && v.log.is_none();
            if root && matches!(k.code, KeyCode::Esc | KeyCode::Backspace) {
                self.infra_open = None;
                return true;
            }
            return self.builds_key(k);
        }
        if self.infra_open.is_none() {
            if !crate::infratables::InfraTables::on(self.infra_inner).is_empty() {
                // The table first: a `c` typed into its query is the query's.
                if self.itab.key(self.infra.as_ref(), self.infra_inner, k.code) != Took::No {
                    return true;
                }
                if k.code == KeyCode::Char('c') {
                    self.itab.cycle(self.infra_inner);
                    return true;
                }
                // G arrives with SHIFT; Ctrl and Alt keys are the page's.
                if !k
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
                    && self.itab.moves(self.infra.as_ref(), self.infra_inner, k)
                {
                    return true;
                }
                // Enter opens the selected row's record: a machine's page, a pool's.
                if k.code == KeyCode::Enter {
                    if let Some(l) = self.itab.opens(self.infra.as_ref(), self.infra_inner) {
                        self.follow(&l);
                        return true;
                    }
                }
            }
            // The runs table is one key away, as Jobs is from the rest.
            if self.infra_inner == "runs" && k.code == KeyCode::Enter {
                self.infra_open = Some(Opened::Runs);
                return true;
            }
            if self.infra_inner == "pipelines" && self.pipes_key(k) {
                return true;
            }
            match k.code {
                KeyCode::Left | KeyCode::Right => {
                    self.infra_inner = innertabs::step_key("infra", self.infra_inner, k.code);
                    // Another inner tab is another page: it opens at its top.
                    self.scroll = 0;
                }
                KeyCode::Char('n' | 'N') => self.next_section(k.code == KeyCode::Char('n')),
                KeyCode::Enter => self.open_jobs(),
                c if c == KeyCode::Char('h') || DataTable::owns(c) => {
                    self.open_jobs();
                    return self.jobs_key(k);
                }
                _ => return false,
            }
            return true;
        }
        let jv = &self.jv;
        let root = jv.table.is_default() && jv.log.is_none() && jv.history.is_none();
        if root && matches!(k.code, KeyCode::Esc | KeyCode::Backspace) {
            self.infra_open = None;
            return true;
        }
        self.jobs_key(k)
    }

    /// The whole jobs table, from the Jobs inner tab, so Esc comes back to it.
    pub(super) fn open_jobs(&mut self) {
        self.infra_open = Some(Opened::Jobs);
        self.infra_inner = "jobs";
    }

    /// Every run of one job, or with None the folded list again, from its top.
    pub(super) fn jobs_history(&mut self, name: Option<String>) {
        self.jv.history = name;
        self.jv.table.sel = 0;
        self.read_jobs();
    }

    pub(super) fn jobs_key(&mut self, k: KeyEvent) -> bool {
        if self.jv.table.key::<Job>(k.code) != Took::No {
            return true;
        }
        let rows = self.jobs.as_ref().map_or(0, |j| self.jv.shown(j).len());
        let n = self.page.max(1);
        let jv = &mut self.jv;
        match k.code {
            c @ (KeyCode::PageDown | KeyCode::PageUp | KeyCode::Char('J' | 'K'))
                if jv.log.as_mut().is_some_and(|l| l.scroll(c, n)) => {}
            KeyCode::Enter => self.open_log(),
            KeyCode::Esc => {
                if jv.log.is_some() {
                    jv.log = None;
                } else if jv.history.is_some() {
                    jv.history = None;
                    self.read_jobs();
                } else {
                    jv.table.clear();
                }
            }
            KeyCode::Char('h') => {
                let name = self.selected().map(|j| j.job.clone());
                self.jobs_history(name.filter(|_| self.jv.history.is_none()));
            }
            KeyCode::Char('o') => {
                if let Some(u) = self.selected().and_then(|j| j.url.clone()) {
                    open(&u);
                }
            }
            _ => return jv.table.moves(k, rows, n),
        }
        true
    }

    pub(super) fn selected_schedule(&self) -> Option<&Schedule> {
        let s = self.schedules.as_ref()?;
        self.sv.shown(s).get(self.sv.table.sel).copied()
    }

    /// The Schedules table's keys. Enter opens the row's pane, or an agentctl row's runner page,
    /// which already says all the pane would.
    /// The Alerts tab's keys: Left/Right switch the inner tab, `w` shows or folds the ok watches
    /// (on Watches). On
    /// Firing, the table's (/ f s S x; a new view shuts the opened row), j/k and the page keys
    /// move its selection, Enter opens the row under it, `o` its fix PR, `i` its queue item; Esc
    /// shuts the row, then clears the view, then is the global Esc. The other inner tabs scroll.
    pub(super) fn alerts_key(&mut self, k: KeyEvent) -> bool {
        if k.modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            return false;
        }
        let typing = self.av.table.typing.is_some();
        match k.code {
            KeyCode::Left | KeyCode::Right if !typing => {
                let back = k.code == KeyCode::Left;
                self.av.inner = innertabs::step(innertabs::of("alerts"), self.av.on(), back);
                self.scroll = 0;
                self.av.follow = true;
                return true;
            }
            // `w` shows or folds the ok watches, on Watches, which opens at its top.
            KeyCode::Char('w') if !typing => {
                self.av.ok_watches = !self.av.ok_watches || self.av.on() != "watches";
                self.av.inner = "watches";
                self.scroll = 0;
                self.av.follow = true;
                return true;
            }
            _ if self.av.on() != "firing" => return false,
            _ => {}
        }
        match self.av.table.key::<Alert>(k.code) {
            Took::No => {}
            Took::Typing => return true,
            Took::View => {
                self.av.open = false;
                self.av.follow = true;
                return true;
            }
        }
        let rows = self.alerts.as_ref().map_or(0, |a| self.av.shown(a).len());
        if DataTable::is_row_key(k.code) && self.av.table.moves(k, rows, self.page) {
            self.av.follow = true;
            return true;
        }
        let sel = self
            .alerts
            .as_ref()
            .and_then(|a| self.av.selected(a))
            .cloned();
        match k.code {
            KeyCode::Enter if sel.is_some() => {
                self.av.open = !self.av.open;
                self.av.follow = true;
            }
            KeyCode::Esc if self.av.open => self.av.open = false,
            KeyCode::Esc if !self.av.table.is_default() => self.av.table.clear(),
            KeyCode::Char('o') => match sel.and_then(|a| a.pr_url) {
                Some(u) => open(&u),
                None => return false,
            },
            KeyCode::Char('i') => match sel.filter(|a| !a.slug.is_empty()) {
                Some(a) => {
                    self.go(Tab::Flow);
                    self.qv.open(&a.slug);
                }
                None => return false,
            },
            _ => return false,
        }
        true
    }

    pub(super) fn schedules_key(&mut self, k: KeyEvent) -> bool {
        if self.sv.table.key::<Schedule>(k.code) != Took::No {
            return true;
        }
        let rows = self
            .schedules
            .as_ref()
            .map_or(0, |s| self.sv.shown(s).len());
        let before = self.sv.table.sel;
        let sv = &mut self.sv;
        match k.code {
            KeyCode::Char('J') if sv.open => sv.down += 1,
            KeyCode::Char('K') if sv.open => sv.down = sv.down.saturating_sub(1),
            KeyCode::Enter => {
                let page = self.selected_schedule().map(|r| r.page.clone());
                match page.filter(|p| !p.is_empty()) {
                    Some(name) => self.open_runner(&name),
                    None => self.sv.open = !self.sv.open,
                }
            }
            KeyCode::Esc => {
                if sv.open {
                    sv.open = false;
                } else {
                    sv.table.clear();
                }
            }
            KeyCode::Char('o') => {
                let run = self.selected_schedule().and_then(|r| r.runs.first());
                if let Some(u) = run.filter(|u| !u.url.is_empty()) {
                    open(&u.url);
                }
            }
            _ if sv.table.moves(k, rows, self.page) => {}
            _ => return false,
        }
        if self.sv.table.sel != before {
            self.sv.down = 0;
        }
        true
    }

    pub(super) fn selected_release(&self) -> Option<&ReleaseApp> {
        let s = self.releases.as_ref()?;
        self.rv.shown(s).get(self.rv.table.sel).copied()
    }

    /// The Releases tab, on one project's app: where a Projects card's badge leads.
    pub(super) fn open_releases(&mut self, project: &str) {
        self.rv.open_view(format!("project:{project}"));
        self.go(Tab::Releases);
    }

    /// The Alerts tab, on one project's rows: where a Projects card's count line leads.
    pub(super) fn open_alerts(&mut self, project: &str) {
        self.av.table.clear();
        self.av.table.view.q = format!("project:{project}");
        self.av.open = false;
        self.av.follow = true;
        self.go(Tab::Alerts);
    }

    pub(super) fn selected_build(&self) -> Option<&hub_core::builds::Run> {
        self.ci.selected(self.builds.as_ref()?)
    }

    /// Enter on a run: its detail and failed-job log, read now and never before.
    pub(super) fn open_build_log(&mut self) {
        let Some(r) = self.selected_build() else {
            return;
        };
        let (title, key, url) = (bv::log_title(r), r.key(), r.url.clone());
        self.log_gen += 1;
        let gen = self.log_gen;
        let v = &mut self.ci;
        v.log = Some(LogPane {
            title,
            text: None,
            back: 0,
            gen,
        });
        v.detail = Some(bv::DetailPane {
            gen,
            read: None,
            top: 0,
        });
        let (tx, paths, dkey) = (self.tx.clone(), self.files.builds.clone(), key.clone());
        let (joined, cache) = (self.builds.clone(), self.paths.cache.clone());
        std::thread::spawn(move || {
            let d = joined
                .ok_or_else(|| "the runs table has not been read yet".to_string())
                .and_then(|b| builds::open_detail(&b, &paths, &cache, &dkey, jobs::now()));
            let _ = tx.send(Msg::BuildDetail(gen, Box::new(d)));
        });
        let (tx, paths, jobs_paths) = (
            self.tx.clone(),
            self.files.builds.clone(),
            self.paths.clone(),
        );
        std::thread::spawn(move || {
            let text = builds::log(&paths, &jobs_paths, &key, jobs::now()).map_err(|e| {
                if url.is_empty() {
                    e
                } else {
                    format!("{e}; o opens the run in the browser")
                }
            });
            let _ = tx.send(Msg::Log(gen, text));
        });
    }

    /// A runs table's keys while it has them: Enter reads the run's log, `o` opens its page.
    pub(super) fn builds_key(&mut self, k: KeyEvent) -> bool {
        if self.ci.table.key::<hub_core::builds::Run>(k.code) != Took::No {
            return true;
        }
        let rows = self.builds.as_ref().map_or(0, |b| self.ci.shown(b).len());
        let n = self.page.max(1);
        let bv = &mut self.ci;
        match k.code {
            c @ (KeyCode::PageDown | KeyCode::PageUp | KeyCode::Char('J' | 'K'))
                if bv.log.as_mut().is_some_and(|l| l.scroll(c, n)) => {}
            KeyCode::Char(c @ ('[' | ']')) if bv.detail.is_some() => {
                if let Some(d) = bv.detail.as_mut() {
                    d.top = if c == ']' {
                        d.top + n
                    } else {
                        d.top.saturating_sub(n)
                    };
                }
            }
            KeyCode::Enter => self.open_build_log(),
            KeyCode::Esc => {
                if bv.log.is_some() {
                    bv.log = None;
                    bv.detail = None;
                } else {
                    bv.table.clear();
                }
            }
            KeyCode::Char('o') => {
                if let Some(u) = self
                    .selected_build()
                    .map(|r| r.url.clone())
                    .filter(|u| !u.is_empty())
                {
                    open(&u);
                }
            }
            _ => return bv.table.moves(k, rows, n),
        }
        true
    }

    /// Releases > Flow's keys: `[` `]` the project before or after, `w` the next window, j/k
    /// and PgUp/PgDn scroll. The rest are the hub's (`r` refresh, `q` quit).
    pub(super) fn flow_key(&mut self, k: KeyEvent) -> bool {
        let rv = &mut self.rv;
        match k.code {
            KeyCode::Char(c @ ('[' | ']')) => {
                if let (Some(b), Some(s)) = (&self.builds, &self.releases) {
                    let f = rv.flow(b, s, jobs::now());
                    rv.flow_step(&f, if c == '[' { -1 } else { 1 });
                }
            }
            KeyCode::Char('w') => rv.flow_next_window(),
            KeyCode::Char('j') | KeyCode::Down => rv.flow_down += 1,
            KeyCode::Char('k') | KeyCode::Up => rv.flow_down = rv.flow_down.saturating_sub(1),
            KeyCode::PageDown => rv.flow_down += self.page,
            KeyCode::PageUp => rv.flow_down = rv.flow_down.saturating_sub(self.page),
            _ => return false,
        }
        true
    }

    /// The Releases keys: Left/Right switch the inner tab, whose own table takes the rest; on
    /// Apps, Enter opens the app's pane, `F` folds its other envs (open at first), `[` and `]` read an older or
    /// newer tag's changelog in it.
    pub(super) fn releases_key(&mut self, k: KeyEvent) -> bool {
        let typing = self.rv.table.typing.is_some();
        let on = self.rv.on();
        // Left and Right switch the inner tabs (Apps, Flow, Flags); Flags is a pointer with no keys of its own.
        if !typing && matches!(k.code, KeyCode::Left | KeyCode::Right) {
            let to = innertabs::step_key("releases", on, k.code);
            self.rv.show(to);
            return true;
        }
        if matches!(on, "flow" | "flags") {
            return on == "flow" && self.flow_key(k);
        }
        if self.rv.table.key::<ReleaseApp>(k.code) != Took::No {
            self.sync_changelog();
            return true;
        }
        let by = match k.code {
            KeyCode::Char('[') => 1,
            KeyCode::Char(']') => -1,
            _ => 0,
        };
        if by != 0 && self.rv.open {
            if let Some(tag) = self.rv.pick(by) {
                self.rv.down = 0;
                self.read_changelog(Some(tag));
            }
            return true;
        }
        let rows = self.releases.as_ref().map_or(0, |s| self.rv.shown(s).len());
        let before = self.rv.table.sel;
        let rv = &mut self.rv;
        match k.code {
            KeyCode::Char('J') if rv.open => rv.down += 1,
            KeyCode::Char('K') if rv.open => rv.down = rv.down.saturating_sub(1),
            KeyCode::Char('F') if rv.open => rv.others = !rv.others,
            KeyCode::Enter => {
                rv.open = !rv.open;
                rv.others = true;
                // Opening asks for the newest release again, whatever was read before.
                rv.cl.project.clear();
            }
            KeyCode::Esc => {
                if rv.open {
                    rv.open = false;
                } else {
                    rv.table.clear();
                }
            }
            _ if rv.table.moves(k, rows, self.page) => {}
            _ => return false,
        }
        if self.rv.table.sel != before {
            self.rv.down = 0;
        }
        self.sync_changelog();
        true
    }

    pub(super) fn open_log(&mut self) {
        let Some(j) = self.selected() else { return };
        let title = format!("{} {}", j.source.name(), j.job);
        let r = j.log.clone();
        let has_url = j.url.is_some();
        self.log_gen += 1;
        self.jv.log = Some(LogPane {
            title,
            text: if r.is_some() {
                None
            } else {
                Some(Err(if has_url {
                    "no log kept for this row; o opens it in the browser".into()
                } else {
                    "no log kept for this row".into()
                }))
            },
            back: 0,
            gen: self.log_gen,
        });
        if let Some(r) = r {
            self.read_log(r);
        }
    }
}
