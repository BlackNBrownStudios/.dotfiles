//! Message handling, key dispatch and the open_* views.

use super::*;

impl App {
    pub fn handle(&mut self, m: Msg) {
        // What Home is built from beside the board feed, which `tasks_in` takes.
        let homes = matches!(
            m,
            Msg::Boards(_) | Msg::Watch(_) | Msg::Infra(_) | Msg::Queue(_)
        );
        self.take(m);
        if homes {
            let was = self.task_selected();
            self.needs_in(was);
        }
    }

    fn take(&mut self, m: Msg) {
        match m {
            Msg::Input(Event::Key(k)) if k.kind != KeyEventKind::Release => self.key(k),
            Msg::Input(_) => {}
            Msg::Tick => self.on_tick(),
            Msg::Files | Msg::JobDir(_) => {
                self.read_jobs();
                if self.tab == Tab::Sessions && self.sessions_inner == "runners" {
                    self.read_fleet_shown();
                }
            }
            Msg::TokenFiles if self.tab == Tab::Costs => self.read_costs(),
            Msg::TokenFiles => {}
            Msg::ReleaseFile if self.tab == Tab::Releases || self.tab.cards() => {
                self.read_releases()
            }
            Msg::ReleaseFile => {}
            Msg::BuildFile if reads_runs(self.tab) => self.read_builds(),
            Msg::BuildFile => {}
            Msg::BoardFiles => self.boards_changed(),
            Msg::FleetFiles => self.fleet_changed(),
            Msg::ProposalFiles => self.read_proposals(),
            Msg::SessionFiles if self.tab.home_reads() => self.read_watch(),
            Msg::SessionFiles => {}
            Msg::Tab(t, q) => {
                self.go(t);
                self.open_query(q);
            }
            Msg::WatchFiles => {
                if self.tab == Tab::Alerts {
                    self.read_alerts();
                }
            }
            Msg::StagesFile if self.ladder_shown() => self.read_ladder(),
            Msg::StagesFile => {}
            Msg::ShepherdFiles => {
                if self.tab == Tab::Sessions && self.sessions_inner == "shepherd" {
                    self.read_shepherd();
                }
            }
            Msg::QueueFiles => self.queue_files(),
            Msg::QueueDue => {
                self.queue_read.armed = false;
                self.queue_files();
            }
            m => self.handle_boards(m),
        }
    }

    /// The timer: each tab's reads that are due, and the board files when no watch is on.
    fn on_tick(&mut self) {
        self.read_infra();
        self.read_jobs();
        if self.tab == Tab::Releases {
            self.sync_changelog();
        }
        // The cards read each tab's reads at that tab's own cadence.
        let cards = self.tab.cards();
        if (cards || self.tab == Tab::Alerts)
            && self.reds_at.is_none_or(|t| t.elapsed() >= REDS_REFRESH)
        {
            self.read_reds();
        }
        self.read_deliverables_due();
        if (cards || self.tab == Tab::Costs)
            && self.costs_at.is_none_or(|t| t.elapsed() >= COSTS_REFRESH)
        {
            self.read_costs();
        }
        self.read_polled(self.tab, true);
        // With no file watch, the board files are only read here.
        if self.watch_failed.is_some() {
            self.boards_changed();
            self.read_queue();
            if cards || self.tab == Tab::Releases {
                self.read_releases();
            }
            if reads_runs(self.tab) {
                self.read_builds();
            }
        }
        if self.tab == Tab::Sessions {
            self.read_sessions_shown();
        } else if cards {
            self.read_sessions();
        }
        if (cards || self.tab == Tab::Schedules) && self.schedules_due() {
            self.read_schedules();
        }
        if self.tab == Tab::Flow {
            self.read_rail();
        }
        if self.tab == Tab::Log {
            self.read_log_tab();
        }
        self.read_dated();
        if self.tab.rows() {
            self.read_projects();
        }
        if self.tab.home_reads() {
            self.read_home();
        }
        if cards {
            self.read_cards();
        }
    }

    /// The polled reads: the result lands, and the next read starts while its tab is open.
    fn handle_polled(&mut self, m: Msg) {
        match m {
            Msg::Settings(s) => {
                self.polls.settings.got(*s);
                if self.polls.settings.read.done() && self.tab == Tab::Settings {
                    self.read_settings();
                }
            }
            Msg::Scorecard(c) => {
                self.polls.scorecard.got(*c);
                if self.polls.scorecard.read.done() && self.tab == Tab::Scorecard {
                    self.read_scorecard();
                }
            }
            Msg::Trader(t) => {
                self.polls.trader.got(t);
                if self.polls.trader.read.done() && self.tab.cards() {
                    self.read_trader();
                }
            }
            // Read beside each Infra read, and while Sessions > Lanes is shown: no re-read here.
            Msg::Providers(p) => {
                self.polls.providers.got(*p);
                self.polls.providers.read.done();
            }
            Msg::Lanes(l) => {
                self.polls.lanes.got(*l);
                self.polls.lanes.read.done();
            }
            _ => {}
        }
    }

    /// The board, costs, settings and schedules reads; the rest go on to
    /// `handle_alerts`.
    fn handle_boards(&mut self, m: Msg) {
        match m {
            Msg::Boards(b) => {
                self.controls.read(&b.watch.state);
                self.boards = Some(*b);
                if self.board_reads.full.done() {
                    self.read_boards();
                }
            }
            Msg::Watch(w) => {
                self.controls.read(&w.state);
                if let Some(b) = self.boards.as_mut() {
                    b.watch = *w;
                }
                if self.board_reads.watch.done() {
                    self.read_watch();
                }
            }
            Msg::WatchDue => {
                self.board_reads.watch.armed = false;
                self.read_watch();
            }
            Msg::Costs(c) => {
                self.costs = Some(*c);
                self.costs_at = Some(std::time::Instant::now());
                if self.costs_read.done() && (self.tab == Tab::Costs || self.tab.cards()) {
                    self.read_costs();
                }
            }
            m @ (Msg::Settings(_)
            | Msg::Trader(_)
            | Msg::Providers(_)
            | Msg::Lanes(_)
            | Msg::Scorecard(_)) => self.handle_polled(m),
            Msg::Schedules(s) => {
                let id = self.selected_schedule().map(schedules::row_id);
                self.schedules = Some(*s);
                self.schedules_at = Some(std::time::Instant::now());
                if let Some(s) = &self.schedules {
                    self.sv.reselect(s, id);
                }
                if self.schedules_read.done() && (self.tab == Tab::Schedules || self.tab.cards()) {
                    self.read_schedules();
                }
            }
            m => self.handle_alerts(m),
        }
    }

    /// The reds, alerts and infra reads; the rest go on to `handle_projects`.
    fn handle_alerts(&mut self, m: Msg) {
        match m {
            Msg::Reds(r) => {
                self.reds = Some(r);
                self.reds_at = Some(std::time::Instant::now());
                if self.reds_read.done() && (self.tab == Tab::Alerts || self.tab.cards()) {
                    self.read_reds();
                }
                if self.tab == Tab::Alerts || self.tab.cards() {
                    self.read_alerts();
                }
            }
            Msg::Alerts(a) => {
                let id = self
                    .alerts
                    .as_ref()
                    .and_then(|old| self.av.selected(old))
                    .map(alertstab::row_id);
                self.av.reselect(&a, id);
                self.alerts = Some(*a);
                if self.alerts_read.done() && (self.tab == Tab::Alerts || self.tab.cards()) {
                    self.read_alerts();
                }
                if self
                    .infra_page
                    .as_ref()
                    .is_some_and(InfraPage::reads_alerts)
                {
                    self.read_infra_page();
                }
            }
            Msg::InfraPage(b) => {
                // A late answer for another page does not land on this one.
                if let Some(open) = self.infra_page.as_mut().filter(|p| p.is(&b)) {
                    *open = *b;
                }
                if self.infra_page_read.done() {
                    self.read_infra_page();
                }
            }
            Msg::Infra(i) => {
                self.infra = Some(*i);
                if self.infra_read.done() {
                    self.read_infra();
                }
                if self.infra_page.is_some() {
                    self.read_infra_page();
                }
                if self.tab == Tab::Alerts || self.tab.cards() {
                    self.read_alerts();
                }
            }
            m => self.handle_projects(m),
        }
    }

    /// The Projects tab's reads (ladder, coverage, sprint, deliverables, tasks, projects); the
    /// rest go on to `handle_builds`.
    fn handle_projects(&mut self, m: Msg) {
        match m {
            Msg::Ladder(l) => {
                self.ladder = Some(*l);
                if self.ladder_read.done() && self.ladder_shown() {
                    self.read_ladder();
                }
            }
            Msg::Coverage(c) => {
                self.coverage = Some(*c);
                self.coverage_at = Some(std::time::Instant::now());
                if self.coverage_read.done() && self.coverage_shown() {
                    self.read_coverage();
                }
            }
            Msg::SprintPage(version, r) => self.sprint_page_in(version, *r),
            Msg::SprintAcross(scope, a) => self.sprint_across_in(&scope, *a),
            Msg::Deliverables(r) => {
                self.deliverables = Some(r);
                self.deliverables_at = Some(std::time::Instant::now());
                if self.deliverables_read.done()
                    && self.tab == Tab::Projects
                    && self.pv.deliverables_shown()
                {
                    self.read_deliverables();
                }
            }
            Msg::Tasks(f) => self.tasks_in(*f),
            Msg::TasksActed(r) => {
                self.tv.running = None;
                self.tv.said = Some(r);
                self.read_projects();
            }
            Msg::Projects(l) => {
                self.projects = Some(*l);
                self.open_wanted();
                self.want_proj_page();
                if self.projects_read.done() {
                    self.read_cards();
                }
            }
            Msg::ProjPage(pg) => {
                self.proj_page = Some(*pg);
                if self.proj_page_read.done() {
                    self.read_proj_page();
                }
            }
            m => self.handle_builds(m),
        }
    }

    /// The releases, changelog, builds and pipelines reads; the rest go on to `handle_fleet`.
    fn handle_builds(&mut self, m: Msg) {
        match m {
            Msg::Releases(s) => {
                let id = self.selected_release().map(releases::row_id);
                self.releases = Some(*s);
                self.put_builds();
                if let Some(s) = &self.releases {
                    self.rv.reselect(s, id);
                }
                self.sync_changelog();
                if self.releases_read.done() && (self.tab == Tab::Releases || self.tab.cards()) {
                    self.read_releases();
                }
            }
            Msg::Changelog(r) => {
                self.rv.cl.busy = false;
                self.rv.cl.read = Some(r);
                self.sync_changelog();
            }
            Msg::ProjChangelog(want, r) => self.pv.cl.answer(&want, r),
            Msg::AppStatus(project, r) => {
                self.rv.st.answer(&project, *r);
                self.sync_changelog();
            }
            Msg::Page(r) => self.rv.answer(r),
            Msg::Builds(b) => {
                let key = |v: &bv::BuildsView| {
                    self.builds
                        .as_ref()
                        .and_then(|b| v.selected(b))
                        .map(hub_core::builds::Run::key)
                };
                let ci = key(&self.ci);
                self.ci.reselect(&b, ci);
                self.builds = Some(*b);
                self.put_builds();
                self.build_pipes();
                self.open_wanted_run();
                self.sync_changelog();
                if self.builds_read.done() && reads_runs(self.tab) {
                    self.read_builds();
                }
            }
            Msg::Pipes(s) => {
                self.pipe_src = Some(*s);
                self.build_pipes();
            }
            Msg::BuildDetail(generation, d) => {
                if let Some(p) = self
                    .ci
                    .detail
                    .as_mut()
                    .filter(|p| p.generation == generation)
                {
                    p.read = Some(*d);
                }
            }
            m => self.handle_fleet(m),
        }
    }

    /// The runners, shepherd, pipeline and night shift reads; the rest go on to `handle_daily`.
    fn handle_fleet(&mut self, m: Msg) {
        match m {
            Msg::Fleet(f) => {
                self.fleet = Some(*f);
                if self.fleet_read.done() {
                    self.read_fleet();
                }
            }
            Msg::Shepherd(d) => self.took_shepherd(*d),
            Msg::Runner(b) => {
                let (name, r) = *b;
                if self.fleet_page.as_deref() == Some(name.as_str()) {
                    self.fleet_runner = Some(r);
                }
                if self.fleet_runner_read.done() {
                    self.read_runner();
                }
            }
            Msg::Stages(s) => self.line.stages = *s,
            Msg::Merges(m) => self.line.merges = Some(m),
            Msg::Pipeline(r) => {
                self.line.pipeline = Some(r);
                if self.pipeline_read.done() {
                    self.read_pipeline();
                }
            }
            Msg::Night(n) => {
                if self.night.as_ref().is_some_and(|o| o.since != n.since) {
                    self.fixes.clear();
                }
                self.night = Some(*n);
                self.night_at = Some(std::time::Instant::now());
                if self.night_read.done() && self.tab == Tab::Home {
                    self.read_night();
                }
            }
            Msg::FixQueued(name, r) => {
                self.fixes.insert(name, Some(r));
            }
            m => self.handle_daily(m),
        }
    }

    /// The actions, work, focus, outbox and reports reads; the rest go on to `handle_sessions`.
    fn handle_daily(&mut self, m: Msg) {
        match m {
            Msg::Actions(g) => {
                self.actions = Some(*g);
                if self.actions_read.done() {
                    self.read_actions();
                }
            }
            Msg::Work(g) => {
                self.work = Some(*g);
                if self.work_read.done() {
                    self.read_work();
                }
            }
            Msg::Focus(v) => {
                self.focus = Some(*v);
                if self.focus_read.done() {
                    self.read_focus();
                }
            }
            Msg::Outbox(v) => {
                self.outbox = Some(*v);
                if self.outbox_read.done() {
                    self.read_outbox();
                }
            }
            Msg::Reports(v) => self.got_reports(*v),
            m => self.handle_sessions(m),
        }
    }

    /// The jobs, logs and sessions reads and acts; the rest go on to `handle_queue`.
    fn handle_sessions(&mut self, m: Msg) {
        match m {
            Msg::Jobs(j) => {
                let id = self.selected().map(hub_core::jobs::page::key);
                self.jobs = Some(*j);
                if let Some(js) = &self.jobs {
                    self.jv.reselect(js, id);
                }
                // An open log follows its run: a refresh means the run wrote or ended.
                if self.jv.log.as_ref().is_some_and(|l| l.back == 0) {
                    if let Some(r) = self.selected().and_then(|j| j.log.clone()) {
                        self.read_log(r);
                    }
                }
                if self.jobs_read.done() {
                    self.read_jobs();
                }
            }
            Msg::Log(generation, text) => {
                let logs = [self.jv.log.as_mut(), self.ci.log.as_mut()];
                if let Some(l) = logs
                    .into_iter()
                    .flatten()
                    .find(|l| l.generation == generation)
                {
                    l.text = Some(text);
                }
            }
            Msg::SessionFeed(f) => {
                self.controls.read_feed(*f);
                // A wanted session the feed does not have yet stays wanted until the page moves.
                if let Some(id) = self.session_want.clone() {
                    if self.tab == Tab::Sessions && self.show_session(&id) {
                        self.session_want = None;
                    }
                }
                self.read_page();
            }
            Msg::SessionPage(p) => self.controls.read_page(p.0, p.1),
            Msg::Capacity(c) => {
                self.controls.capacity = Some(*c);
                if self.feed_read.done() {
                    self.read_sessions();
                }
            }
            Msg::Sessions(s) => {
                self.controls.set(*s);
                if self.sessions_read.done() {
                    self.read_sessions();
                }
            }
            Msg::Acted(r) => {
                self.controls.running = None;
                self.controls.said = Some(r);
                self.read_sessions();
                self.read_queue();
            }
            m => self.handle_queue(m),
        }
    }

    /// The queue, candidates and proposals reads and acts, the last of `handle`'s steps.
    fn handle_queue(&mut self, m: Msg) {
        match m {
            Msg::Queue(q) => {
                let now = self.now();
                let was = self
                    .queue
                    .as_ref()
                    .and_then(|old| self.qv.selected(old, now))
                    .map(|i| i.slug.clone());
                self.qv.reselect(was, &q, cands_of(&self.candidates), now);
                let first = self.queue.replace(*q).is_none();
                self.read_history();
                if first {
                    self.read_queue_joins();
                }
                if self.queue_read.done() {
                    self.read_queue();
                }
            }
            Msg::QueueActed(r) => {
                self.qv.running = None;
                self.qv.said = Some(r);
                self.read_queue();
                self.read_folds();
            }
            Msg::Inbox(r) => self.got_inbox(*r),
            Msg::Gates(link, g) => self.got_gates(link, *g),
            Msg::Factory(f) => self.got_factory(*f),
            Msg::ItemHistory(h) => self.qv.read_history(h.0, h.1),
            Msg::Candidates(c) => {
                self.candidates = Some(c);
                if let Some(q) = &self.queue {
                    let now = self.now();
                    let was = self.qv.selected(q, now).map(|i| i.slug.clone());
                    self.qv.reselect(was, q, cands_of(&self.candidates), now);
                }
                if self.candidates_read.done() {
                    self.read_candidates();
                }
            }
            Msg::Proposals(r) => {
                self.proposals = Some(*r);
                let n = self.prv.shown(open_rows(&self.proposals)).len();
                self.prv.table.clamp(n);
                if self.proposals_read.done() {
                    self.read_proposals();
                }
            }
            Msg::ProposalActed(r) => {
                self.prv.said = Some(r);
                self.read_proposals();
                self.read_queue();
            }
            // Every other variant has its arm in an earlier step of the chain.
            _ => {}
        }
    }

    pub(super) fn selected(&self) -> Option<&hub_core::jobs::Job> {
        let js = self.jobs.as_ref()?;
        self.jv.shown(js).get(self.jv.table.sel).copied()
    }

    pub(super) fn key(&mut self, k: KeyEvent) {
        if k.code == KeyCode::Char('c') && k.modifiers.contains(KeyModifiers::CONTROL) {
            self.quit = true;
            return;
        }
        // The reader is using the page, so a project named at launch no longer opens over it. `r`
        // only asks for the reads that open is waiting on.
        if k.code != KeyCode::Char('r') {
            self.pv.want = None;
        }
        if self.half_page_key(k) || self.tab_key(k) {
            return;
        }
        // A Ctrl or Alt chord is never one of the tab's letters, nor text for its query.
        if self.tab == Tab::Costs
            && !k
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
            && self.costs_key(k)
        {
            return;
        }
        self.global_key(k);
    }

    /// Ctrl-d/Ctrl-u, true when `k` is one of them.
    fn half_page_key(&mut self, k: KeyEvent) -> bool {
        // Ctrl-d/Ctrl-u: vim's half page, ahead of every tab's own keys so a tab's plain d or u
        // (a Sessions action) never sees them. Queue moves its selection.
        if k.modifiers.contains(KeyModifiers::CONTROL) && matches!(k.code, KeyCode::Char('d' | 'u'))
        {
            let half = (self.page / 2).max(1);
            if self.tab == Tab::Flow {
                self.queue_key(k);
                self.read_history();
            } else if k.code == KeyCode::Char('d') {
                self.scroll += half;
            } else {
                self.scroll = self.scroll.saturating_sub(half);
            }
            return true;
        }
        false
    }

    /// The shown tab's own keys, true when the tab took `k`.
    fn tab_key(&mut self, k: KeyEvent) -> bool {
        if self.tab == Tab::Home && self.home_key(k) {
            return true;
        }
        if self.tab == Tab::Infra && self.infra_key(k) {
            return true;
        }
        if self.tab == Tab::Alerts && self.alerts_key(k) {
            return true;
        }
        if self.tab == Tab::Log && self.log_key(k) {
            return true;
        }
        if self.tab == Tab::Settings && self.settings_key(k) {
            return true;
        }
        // The scorecard's sections, one after another.
        if self.tab == Tab::Scorecard && matches!(k.code, KeyCode::Char('n' | 'N')) {
            self.next_section(k.code == KeyCode::Char('n'));
            return true;
        }
        if self.tab == Tab::Daily && self.daily_key(k) || self.inner_key(k) {
            return true;
        }
        if self.tab == Tab::Sessions && self.sessions_key(k) {
            return true;
        }
        if self.tab == Tab::Flow {
            let took = self.queue_key(k);
            self.read_history();
            if took {
                return true;
            }
        }
        // Tasks is every project's rows alone: the row keys, and Esc only clears the view.
        if self.tab == Tab::Tasks && self.board_key(k) {
            return true;
        }
        if self.tab == Tab::Projects && self.projects_key(k) {
            self.want_proj_page();
            self.read_deliverables_due();
            self.read_ladder_due();
            self.read_coverage_due();
            return true;
        }
        if self.tab == Tab::Schedules && self.schedules_key(k) {
            return true;
        }
        self.tab == Tab::Releases && self.releases_key(k)
    }

    /// Costs' fold and inner tab keys, true when they took `k`.
    fn costs_key(&mut self, k: KeyEvent) -> bool {
        let c = self.costs.as_ref();
        let t = c.and_then(|c| c.tokens.as_ref());
        // Only `K` needs the Consumers level, so only `K` builds the section for it.
        let level = (k.code == KeyCode::Char('K'))
            .then(|| c.map(|c| hub_core::costs::consumers(c, Default::default()).level))
            .flatten();
        let was = self.cv.inner;
        if let Some(seek) = self.cv.fold(k.code, t, level) {
            self.seek = seek;
            // Another inner tab is another page: it opens at its top, not at this offset.
            if self.cv.inner != was {
                self.scroll = 0;
            }
            return true;
        }
        if self.cv.key(k.code) {
            self.scroll = 0;
            self.seek = crate::coststab::key_section(k.code);
            return true;
        }
        false
    }

    /// The keys every tab shares: quit, tab moves, refresh, Grafana and scrolling.
    fn global_key(&mut self, k: KeyEvent) {
        let n = self.page.max(1);
        match k.code {
            KeyCode::Char('q') => self.quit = true,
            // Every tab's own Esc (a pane, filter, prompt or table) ran above and kept the key.
            KeyCode::Esc if self.popup => self.quit = true,
            // A digit opens the tab it numbers on the tab bar.
            KeyCode::Char(c) if Tab::by_digit(c).is_some() => {
                if let Some(t) = Tab::by_digit(c) {
                    self.go(t);
                }
            }
            // Tab and Shift-Tab step through the tabs in layout order, those past the tenth digit too.
            KeyCode::Tab => self.go(self.tab.step(false)),
            KeyCode::BackTab => self.go(self.tab.step(true)),
            KeyCode::Char('r') => self.refresh_all(),
            KeyCode::Char('o') => {
                let i = self.infra.as_ref();
                if let Some(u) = self.tab.dashboard().and_then(|d| i?.board(d)) {
                    open(&u);
                }
            }
            KeyCode::Char('j') | KeyCode::Down => self.scroll += 1,
            KeyCode::Char('k') | KeyCode::Up => self.scroll = self.scroll.saturating_sub(1),
            KeyCode::PageDown | KeyCode::Char(' ') => self.scroll += n,
            KeyCode::PageUp => self.scroll = self.scroll.saturating_sub(n),
            KeyCode::Char('g') | KeyCode::Home => self.scroll = 0,
            KeyCode::Char('G') | KeyCode::End => self.scroll = usize::MAX / 2,
            _ => {}
        }
    }

    /// `r`: every read the shown tab draws from, now.
    fn refresh_all(&mut self) {
        self.read_infra();
        self.read_jobs();
        self.read_boards();
        queuedue::forget_memo(self.runner.as_ref());
        self.read_queue();
        if self.tab == Tab::Alerts {
            self.read_reds();
            self.read_alerts();
        }
        if self.tab == Tab::Projects && self.pv.deliverables_shown() {
            self.read_deliverables();
        }
        if self.ladder_shown() {
            self.read_ladder();
        }
        if self.coverage_shown() {
            self.read_coverage();
        }
        if self.tab == Tab::Schedules {
            self.read_schedules();
        }
        self.read_polled(self.tab, false);
        if self.tab == Tab::Releases {
            self.read_releases();
        }
        if reads_runs(self.tab) {
            self.read_builds();
        }
        if self.tab == Tab::Costs {
            self.read_costs();
        }
        if self.tab == Tab::Flow {
            self.read_folds();
            self.read_rail();
        }
        if self.tab == Tab::Sessions {
            self.reread_sessions_shown();
        }
        if self.tab == Tab::Log {
            self.read_log_tab();
        }
        if self.tab == Tab::Home {
            self.night_at = None;
        }
        self.read_home_and_cards(self.tab);
        self.read_dated();
        if self.tab.rows() {
            self.read_projects();
        }
        if self.tab == Tab::Projects {
            self.read_proj_page();
            self.pv.cl = Default::default();
            self.read_proj_changelog();
        }
    }

    /// The runner rows as shown, by name: what `[ ]` step through on a runner's page.
    pub(super) fn fleet_runners(&self) -> Vec<String> {
        self.fleet.as_ref().map_or(vec![], |f| {
            fleettab::shown(f, &self.fleet_table)
                .iter()
                .map(|r| r.who.clone())
                .collect()
        })
    }

    /// Open what a link names, as `hub tab` would (`hub_core::links`): a record's tab and the
    /// word it opens there, or a page outside the hub in the browser. A runner or a session opens
    /// by its id directly, so one named like a Sessions inner tab or a moved tab still opens.
    pub fn follow(&mut self, l: &Link) {
        if let Some(page) = InfraPage::from_link(l) {
            return self.open_infra_page(page);
        }
        match (l, l.tab_args()) {
            (Link::Url(u), _) => open(u),
            (Link::To(Kind::Runner, id), _) => self.open_runner(id),
            (Link::To(Kind::Session, id), _) => self.open_session(id),
            (Link::To(Kind::Row, id), _) => self.open_row(id),
            (_, Some((tab, arg))) => {
                if let Some((t, q)) = crate::tabreq::parse(&format!("{tab} {arg}")) {
                    self.go(t);
                    self.open_query(q);
                }
            }
            (Link::To(..), None) => {}
        }
    }

    /// What `q` names on the Sessions tab: an inner tab or a section (`runners`, `fleet`,
    /// `shepherd`), the table under a query after `sessions` (a lane's link: `sessions
    /// harness:=codex model:=sol`), else the session to open.
    fn open_sessions(&mut self, q: &str) {
        if let Some(id) = innertabs::named(innertabs::of("sessions"), q) {
            return self.sessions_go(id);
        }
        let Some(query) = q.strip_prefix("sessions ") else {
            return self.open_session(q);
        };
        self.controls.open = false;
        self.controls.table.clear();
        self.controls.table.view.q = query.trim().to_string();
        self.controls.table.view.state = hub_core::links::SESSIONS_VIEW_STATE.into();
        self.sessions_go("sessions");
    }

    /// Open the session `target` on the Sessions tab, as a click on a session's link does on the
    /// web: now, or once the sessions feed has it.
    pub(super) fn open_session(&mut self, target: &str) {
        self.sessions_inner = "sessions";
        self.go(Tab::Sessions);
        if !self.show_session(target) {
            self.session_want = Some(target.to_string());
        }
    }

    /// Select the session `target` and open its page, when the feed has it.
    pub(super) fn show_session(&mut self, target: &str) -> bool {
        let Some(i) = self.controls.position(target) else {
            return false;
        };
        self.controls.table.sel = i;
        self.controls.open = true;
        self.seek = Some(DETAIL);
        true
    }

    /// `hub tab 'flow <word>'`: the Flow table under that word; an item's slug also selects
    /// the item and opens its record, as `#queue/<slug>` does on the web.
    pub(super) fn open_queue(&mut self, q: &str) {
        self.qv.open(q);
        let slug = q.trim();
        let at = self.queue.as_ref().and_then(|queue| {
            self.qv
                .shown(queue, self.now())
                .iter()
                .position(|r| r.item.slug == slug)
        });
        if let Some(i) = at {
            self.qv.table.sel = i;
            self.qv.detail = true;
        }
        self.read_history();
    }

    /// Sessions' Runners keys; false leaves the key to the page's defaults. On a runner's page
    /// `[ ]` step to the previous or next runner and Esc goes back to the table; on the table the
    /// table keys (`/ f s S x`), j/k pick a row and Enter opens its runner's page.
    pub(super) fn fleet_key(&mut self, k: KeyEvent) -> bool {
        if let Some(page) = self.fleet_page.clone() {
            let names = self.fleet_runners();
            match k.code {
                KeyCode::Esc => {
                    self.fleet_page = None;
                    self.fleet_runner = None;
                    self.scroll = 0;
                    self.read_fleet();
                }
                KeyCode::Char(c @ ('[' | ']')) if !names.is_empty() => {
                    let n = names.len();
                    // A scheduled runner's page, opened from Schedules, is not in this list.
                    let Some(at) = names.iter().position(|x| *x == page) else {
                        return true;
                    };
                    let next = if c == '[' {
                        (at + n - 1) % n
                    } else {
                        (at + 1) % n
                    };
                    let name = names[next].clone();
                    self.open_runner(&name);
                }
                _ => return false,
            }
            return true;
        }
        if self.fleet_table.key::<Who>(k.code) != Took::No {
            return true;
        }
        let rows = self
            .fleet
            .as_ref()
            .map_or(0, |f| fleettab::shown(f, &self.fleet_table).len());
        // The selection back in range of the rows for Enter: a re-read can leave fewer.
        self.fleet_table.clamp(rows);
        if self.fleet_table.moves(k, rows, self.page) {
            self.fleet_follow = true;
            return true;
        }
        let sel = self.fleet_table.sel;
        match k.code {
            KeyCode::Enter => {
                let l = self.fleet.as_ref().and_then(|f| {
                    fleettab::shown(f, &self.fleet_table)
                        .get(sel)
                        .and_then(|r| DataTable::opens(*r))
                });
                if let Some(l) = l {
                    self.follow(&l);
                }
            }
            KeyCode::Esc if !self.fleet_table.is_default() => self.fleet_table.clear(),
            _ => return false,
        }
        self.fleet_follow = true;
        true
    }

    /// A request's query: the outbox on Daily, a section on Infra and Log, else a project name.
    pub fn open_query(&mut self, q: Option<String>) {
        // `hub tab 'infra machines/<host>'` and each other record's page (links::PAGES).
        let tab = self.tab.title();
        if let Some((kind, id)) = q.as_deref().and_then(|q| hub_core::links::page_of(tab, q)) {
            return self.open_page(kind, id);
        }
        match (self.tab, q) {
            (Tab::Daily, q) => {
                if q.is_some_and(|q| q.trim().eq_ignore_ascii_case("outbox")) {
                    self.show_outbox(true);
                }
            }
            // `hub --tab 'reports archive'` or a day's date, `hub tab 'settings switches'`.
            (Tab::Reports | Tab::Settings, Some(q)) => self.name_inner(&q),
            // `hub tab 'infra runs pr:=o/r#7'`: the runs table under that query (a PR's CI runs).
            (Tab::Infra, Some(q)) if q.trim().starts_with("runs ") => {
                self.open_runs(q.trim()["runs ".len()..].trim().to_string());
            }
            // `hub tab 'infra jobs source:unity result:fail'`: the jobs table under that query (the
            // Local Unity tile's list).
            (Tab::Infra, Some(q)) if q.trim().starts_with("jobs ") => {
                self.open_jobs();
                self.jv.table.clear();
                self.jv.table.view.q = q.trim()["jobs ".len()..].trim().to_string();
                self.jv.history = None;
                self.read_jobs();
            }
            (Tab::Alerts | Tab::Infra | Tab::Log, Some(q)) => {
                let secs = hub_core::layout::sections(self.tab.title());
                if let Some(sec) = secs.iter().find(|s| s.eq_ignore_ascii_case(q.trim())) {
                    self.open_section(sec);
                } else if let (Tab::Log, Some(id)) =
                    (self.tab, innertabs::named(innertabs::of("log"), &q))
                {
                    // `hub --tab 'log judges'`: an inner tab's own name opens it at its top.
                    self.log_go(id);
                } else if let (Tab::Infra, Some(id)) =
                    (self.tab, innertabs::named(innertabs::of("infra"), &q))
                {
                    // `hub --tab 'infra reds'`: an inner tab's own name opens it at its top.
                    self.infra_inner = id;
                    self.infra_open = None;
                    self.scroll = 0;
                } else if let Some((table, chip)) = hub_core::layout::moved_chip("infra", &q) {
                    // `hub --tab 'infra cloud'`: the table it moved into, under its chip.
                    if let Some(t) = self.itab.view(table) {
                        t.clear();
                        t.view.state = chip.into();
                    }
                    self.open_section(table);
                }
            }
            // A section's name opens its fold and scrolls to it; other words set the view.
            (Tab::Costs, Some(q)) => {
                self.cv.open(&q);
                let secs = hub_core::layout::sections(self.tab.title());
                if let Some(sec) = secs.iter().find(|s| s.eq_ignore_ascii_case(q.trim())) {
                    self.seek = Some(sec);
                }
            }
            (Tab::Flow, Some(q)) => self.open_queue(&q),
            (Tab::Sessions, Some(q)) => self.open_sessions(q.trim()),
            // An inner tab's or a section's name shows that inner tab, `flow` with the project
            // and window after it (`flow trader 24h`); any other word is the query.
            (Tab::Releases, Some(q)) => match innertabs::named(innertabs::of("releases"), &q) {
                Some(id) => self.rv.show(id),
                None => match q.trim().split_once(' ') {
                    Some((w, rest))
                        if innertabs::named(innertabs::of("releases"), w) == Some("flow") =>
                    {
                        self.rv.flow_ask(rest)
                    }
                    _ => self.rv.open_view(q),
                },
            },
            // `hub tab 'tasks id:=ar-1'`, a row's link, or `tasks open`, a flow target's chip.
            (Tab::Tasks, q) => self.pv.open_rows(&mut self.tv, q.as_deref().unwrap_or("")),
            (_, q) => self.open_project(q),
        }
    }

    /// A record's page on its tab (`links::PAGES`): a machine's or a pool's page (`InfraPage`),
    /// a CI run's record (the runs table narrowed to it, its newest attempt opened with its jobs
    /// and log, now or once the ledger is read), or every run of one job, as `h` on its row lists.
    pub(super) fn open_page(&mut self, kind: Kind, id: &str) {
        if let Some(page) = InfraPage::new(kind, id) {
            return self.open_infra_page(page);
        }
        match kind {
            Kind::CiRun => {
                self.open_runs(hub_core::builds::run_query(id));
                self.run_want = Some(id.to_string());
                self.open_wanted_run();
            }
            Kind::Job => {
                self.open_jobs();
                self.jobs_history(Some(id.to_string()));
            }
            Kind::App => {
                self.rv.open_app(self.releases.as_ref(), id);
                self.sync_changelog();
            }
            Kind::Version => {
                self.rv.open_version(self.releases.as_ref(), id);
                self.sync_changelog();
            }
            Kind::Runner => self.open_runner(id),
            Kind::Session => self.open_session(id),
            Kind::Row => self.open_row(id),
            _ => {}
        }
    }

    /// A row's page (`#projects/rows/<id>` on the web): the Tasks table searched to exactly that
    /// id, on the default chip, which lists an open epic it names too (hub-core `Row::PIN`).
    fn open_row(&mut self, id: &str) {
        self.go(Tab::Tasks);
        self.pv.open_rows(&mut self.tv, &format!("id:={id}"));
    }

    /// The runs table under one query, from its top, with no run open.
    pub(super) fn open_runs(&mut self, q: String) {
        self.open_section("runs");
        let v = &mut self.ci;
        v.table.clear();
        v.table.view.q = q;
        (v.log, v.detail) = (None, None);
    }

    pub(super) fn open_wanted_run(&mut self) {
        if self.run_want.is_none() || self.builds.is_none() || self.tab != Tab::Infra {
            return;
        }
        // The runs table narrowed to the run: its first row is its newest attempt, once read.
        self.ci.table.sel = 0;
        if self.selected_build().is_some() {
            self.run_want = None;
            self.open_build_log();
        }
    }

    /// Show one section of the tab: Infra's Jobs opens the jobs table and its Runs the runs
    /// table, Log's History its day list and a Log fold opens; any other scrolls to its heading
    /// at the next draw.
    pub(super) fn open_section(&mut self, sec: &'static str) {
        self.infra_open = match sec {
            "jobs" => Some(Opened::Jobs),
            "runs" if self.tab == Tab::Infra => Some(Opened::Runs),
            _ => None,
        };
        // A section on another inner tab switches to it.
        if self.tab == Tab::Infra {
            if let Some(id) = innertabs::named(innertabs::of("infra"), sec) {
                self.infra_inner = id;
            }
        }
        if self.tab == Tab::Alerts {
            if let Some(id) = innertabs::named(innertabs::of("alerts"), sec) {
                self.av.inner = id;
            }
        }
        if self.tab == Tab::Log {
            if let Some(id) = innertabs::named(innertabs::of("log"), sec) {
                self.log_go(id);
            }
        }
        self.log.days = self.tab == Tab::Log && sec == "history";
        if self.infra_open.is_none() && !self.log.days {
            self.seek = Some(sec);
        }
    }

    /// `hub tab projects <name>`: open that project's rows (or All searched for the name)
    /// once its reads are in, and ask for its page; None leaves the tab as it is.
    fn open_project(&mut self, q: Option<String>) {
        self.open_named(q);
        self.want_proj_page();
    }

    /// `open_project` with no page asked for: `--once` reads the page itself.
    pub fn open_named(&mut self, q: Option<String>) {
        if let Some(q) = q.filter(|q| !q.trim().is_empty()) {
            self.pv.want = Some(q.trim().to_string());
            self.open_wanted();
        }
    }
}
