//! The App's data reads: each tab's refresh, read and sync.

use super::*;

impl App {
    /// Whether the page shown draws a Boards read: Home and Projects (the fleet state), Log (its
    /// days, history and rundowns), and Sessions' Sessions inner tab (the table's states); Runners
    /// and Shepherd read their own (rule 10).
    pub(super) fn boards_shown(&self) -> bool {
        match self.tab {
            Tab::Home | Tab::Overview | Tab::Projects | Tab::Log => true,
            Tab::Sessions => self.sessions_inner == "sessions",
            _ => false,
        }
    }

    /// A board file changed: read it now when the page shown draws it, else once one does.
    pub(super) fn boards_changed(&mut self) {
        if self.boards_shown() {
            self.read_boards();
        } else {
            self.boards_stale = true;
        }
    }

    /// The page now shown draws the boards: read them if a change came while none did.
    pub(super) fn boards_catch_up(&mut self) {
        if self.boards_stale && self.boards_shown() {
            self.read_boards();
        }
    }

    pub fn read_boards(&mut self) {
        self.boards_stale = false;
        if self.boards_read.want() {
            let tx = self.tx.clone();
            let f = self.files.clone();
            let day = self.day.clone();
            std::thread::spawn(move || {
                let _ = tx.send(Msg::Boards(Box::new(Boards::read(&f, day.as_deref()))));
            });
        }
    }

    /// fleet-bench writes no file to watch, so the Sessions tab reads it on the tick, and only
    /// while it is shown: each read is three jq passes over the progress history.
    pub fn read_forecast(&mut self) {
        if self.forecast_read.want() {
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(Msg::Forecast(Box::new(Forecast::read())));
            });
        }
    }

    /// The outcome rows change once a night, so the ranked list is read only when its fold
    /// opens and on `r` while it is open.
    pub fn read_ranked(&mut self) {
        if self.ranked_read.want() {
            let (tx, runner) = (self.tx.clone(), self.runner.clone());
            std::thread::spawn(move || {
                let _ = tx.send(Msg::Ranked(outcomes::ranked(runner.as_ref())));
            });
        }
    }

    /// The Costs tab reads on entering, on `r`, on a new token snapshot (`Msg::TokenFiles`) and
    /// on the tick while it is shown, at most every `COSTS_REFRESH`: its other sources have no
    /// file to watch.
    pub fn read_costs(&mut self) {
        if self.costs_read.want() {
            let (tx, runner) = (self.tx.clone(), self.runner.clone());
            std::thread::spawn(move || {
                let paths = hub_core::costs::Paths::from_env();
                let c = hub_core::costs::read(runner.as_ref(), &paths, jobs::now());
                let _ = tx.send(Msg::Costs(Box::new(c)));
            });
        }
    }

    /// The Stack tab reads on entering, on `r`, and on the tick while it is shown once
    /// `STACK_REFRESH` has passed: its stores (skills, hooks, rules) have no one file to watch.
    pub fn read_stack(&mut self) {
        if self.polls.stack.read.want() {
            let (tx, runner) = (self.tx.clone(), self.runner.clone());
            std::thread::spawn(move || {
                let paths = hub_core::stack::Paths::from_env();
                let s = hub_core::stack::read(&paths, runner.as_ref(), jobs::now());
                let _ = tx.send(Msg::Stack(Box::new(s)));
            });
        }
    }

    /// The tabs no file feeds read on entering and on `r`, and on the tick only once their refresh
    /// has passed.
    pub fn read_polled(&mut self, tab: Tab, tick: bool) {
        match tab {
            Tab::Stack if !tick || self.polls.stack.due(STACK_REFRESH) => self.read_stack(),
            Tab::Settings if !tick || self.polls.settings.due(SETTINGS_REFRESH) => {
                self.read_settings()
            }
            _ => {}
        }
    }

    /// The Settings tab reads on entering, on `r`, and on the tick while it is shown once
    /// `SETTINGS_REFRESH` has passed: a setting is changed by hand and no file is watched.
    pub fn read_settings(&mut self) {
        if self.polls.settings.read.want() {
            let (tx, runner) = (self.tx.clone(), self.runner.clone());
            std::thread::spawn(move || {
                let _ = tx.send(Msg::Settings(Box::new(crate::settingstab::read(
                    runner.as_ref(),
                ))));
            });
        }
    }

    /// fleet-bench reds writes no file to watch, so Alerts reads it on entering, on `r` and on
    /// the tick while it is shown, at most every `REDS_REFRESH`.
    pub fn read_reds(&mut self) {
        if self.reds_read.want() {
            let (tx, runner) = (self.tx.clone(), self.runner.clone());
            std::thread::spawn(move || {
                let _ = tx.send(Msg::Reds(hub_core::reds::read(runner.as_ref())));
            });
        }
    }

    /// The Alerts join, once Prometheus and the reds have answered: on entering, on `r`, on each
    /// Prometheus or reds answer and on a watch's state file changing while the tab is shown.
    /// The watch files and the agent-notify ledger are read in the join, off the draw thread.
    pub fn read_alerts(&mut self) {
        let (Some(infra), Some(reds)) = (&self.infra, &self.reds) else {
            return;
        };
        if self.alerts_read.want() {
            let (tx, infra, reds) = (self.tx.clone(), infra.clone(), reds.clone());
            std::thread::spawn(move || {
                let a = hub_core::alerts::read(&infra, reds, jobs::now());
                let _ = tx.send(Msg::Alerts(Box::new(a)));
            });
        }
    }

    /// `fleet-bench epics` writes no file to watch, so Deliverables reads it when it comes into
    /// view and on the tick while it shows, at most every `DELIVERABLES_REFRESH`, and on `r`.
    pub(super) fn read_deliverables_due(&mut self) {
        if self.tab == Tab::Projects
            && self.pv.deliverables_shown(&self.tv)
            && self
                .deliverables_at
                .is_none_or(|t| t.elapsed() >= DELIVERABLES_REFRESH)
        {
            self.read_deliverables();
        }
    }

    /// An opened sprint page reads once, when Enter or a link opens it (or `[`/`]` step to the
    /// next version): the notes read behind it has no file to watch, and the rows of a window
    /// that is not the one running do not move.
    pub(super) fn read_sprint_due(&mut self) {
        let Some((profile, project)) = self.tv.project.clone() else {
            return;
        };
        if self.tab != Tab::Projects || !self.pv.open || self.pv.inner != "sprint" {
            return;
        }
        let Some(so) = self.pv.sprint.as_mut() else {
            self.read_across_due(profile, project);
            return;
        };
        if so.page.is_some() || so.busy {
            return;
        }
        so.busy = true;
        let version = so.version.clone();
        let windows: Vec<String> = self
            .feed()
            .map(|f| {
                f.sprint_rows(
                    Some((&profile, &project)),
                    chrono::Local::now().naive_local(),
                )
                .into_iter()
                .map(|r| r.version)
                .collect()
            })
            .unwrap_or_default();
        let (tx, runner) = (self.tx.clone(), self.runner.clone());
        std::thread::spawn(move || {
            let r = hub_core::sprint_page::read(
                runner.as_ref(),
                hub_core::areas::Areas::load(),
                &profile,
                &project,
                &version,
                &windows,
            );
            let _ = tx.send(Msg::SprintPage(version, Box::new(r)));
        });
    }

    /// The Sprint tab's By area across sprints reads once per opened project, once the board
    /// feed has answered which window is open (a feed that failed is said in its errors): as with
    /// a page, the notes reads behind it have no file to watch.
    pub(super) fn read_across_due(&mut self, profile: String, project: String) {
        if self.pv.across.is_some() {
            return;
        }
        let now = chrono::Local::now().naive_local();
        let (open, note) = match &self.tasks {
            None => return,
            Some(Ok(f)) => (
                hub_core::sprint_page::open_windows(f, &profile, &project, now),
                None,
            ),
            Some(Err(e)) => (Vec::new(), Some(format!("board: {e}"))),
        };
        let scope = format!("{profile}/{project}");
        self.pv.across = Some(crate::projtab::AcrossRead {
            scope: scope.clone(),
            table: None,
        });
        let (tx, runner) = (self.tx.clone(), self.runner.clone());
        std::thread::spawn(move || {
            let mut a = hub_core::sprint_page::read_across(
                runner.as_ref(),
                hub_core::areas::Areas::load(),
                &profile,
                &project,
                &open,
            );
            a.errors.extend(note);
            let _ = tx.send(Msg::SprintAcross(scope, Box::new(a)));
        });
    }

    /// A By area across sprints read came back: kept only for the `<profile>/<project>` it was
    /// asked for, since one opened after it starts its own.
    pub(super) fn sprint_across_in(&mut self, scope: &str, a: hub_core::sprint_page::Across) {
        if let Some(r) = self.pv.across.as_mut().filter(|r| r.scope == scope) {
            r.table = Some(a);
        }
    }

    /// A sprint page's read came back: kept only when it is still the version the view wants. A
    /// stale answer leaves `busy` alone, since the read for the version now shown is still out.
    pub(super) fn sprint_page_in(
        &mut self,
        version: String,
        r: Result<hub_core::sprint_page::Page, String>,
    ) {
        if let Some(so) = self.pv.sprint.as_mut() {
            if so.version == version {
                so.busy = false;
                so.page = Some(r);
            }
        }
        self.read_sprint_due();
    }

    /// The Ladder reads when it comes into view, on `r`, and on a new stages.json while it shows;
    /// its Requirements are stages.md read live, which nothing watches, so a visit reads them.
    pub(super) fn read_ladder_due(&mut self) {
        let shown = self.ladder_shown();
        if shown && !self.ladder_seen {
            self.read_ladder();
        }
        self.ladder_seen = shown;
    }

    pub fn ladder_shown(&self) -> bool {
        self.tab == Tab::Projects && self.pv.ladder_shown(&self.tv)
    }

    /// One `hub_core::stages::read` in a worker, unless one is already out.
    pub fn read_ladder(&mut self) {
        if self.ladder_read.want() {
            let (tx, runner) = (self.tx.clone(), self.runner.clone());
            std::thread::spawn(move || {
                let l = hub_core::stages::read(
                    runner.as_ref(),
                    &hub_core::stages::Paths::from_env(),
                    chrono::Local::now(),
                );
                let _ = tx.send(Msg::Ladder(Box::new(l)));
            });
        }
    }

    /// Coverage reads when it or a department tab shows, unless a read is out or the last is
    /// newer than `COVERAGE_REFRESH`, and on `r`: its stores (notes, stages.md, VictoriaMetrics,
    /// URL probes) have no one file to watch.
    pub(super) fn read_coverage_due(&mut self) {
        if self.coverage_shown()
            && !self.coverage_read.busy
            && self
                .coverage_at
                .is_none_or(|t| t.elapsed() >= COVERAGE_REFRESH)
        {
            self.read_coverage();
        }
    }

    pub fn coverage_shown(&self) -> bool {
        self.tab == Tab::Projects && self.pv.coverage_shown(&self.tv)
    }

    /// One `hub_core::departments::read` in a worker, unless one is already out.
    pub fn read_coverage(&mut self) {
        if self.coverage_read.want() {
            let (tx, runner) = (self.tx.clone(), self.runner.clone());
            std::thread::spawn(move || {
                let c = hub_core::departments::read(
                    runner.as_ref(),
                    &hub_core::departments::Paths::from_env(),
                );
                let _ = tx.send(Msg::Coverage(Box::new(c)));
            });
        }
    }

    /// One `fleet-bench epics` read in a worker, unless one is already out.
    pub fn read_deliverables(&mut self) {
        if self.deliverables_read.want() {
            let (tx, runner) = (self.tx.clone(), self.runner.clone());
            std::thread::spawn(move || {
                let _ = tx.send(Msg::Deliverables(hub_core::deliverables::read(
                    runner.as_ref(),
                )));
            });
        }
    }

    /// Schedules come from systemd, Prometheus and files with no one thing to watch, so the tab
    /// reads on entering, on `r`, and on the tick while it is shown once `SCHEDULES_REFRESH` has
    /// passed.
    pub fn read_schedules(&mut self) {
        if self.schedules_read.want() {
            let (tx, runner) = (self.tx.clone(), self.runner.clone());
            std::thread::spawn(move || {
                let paths = hub_core::fleet::Paths::from_env();
                let s = hub_core::schedules::read(&paths, runner.as_ref());
                let _ = tx.send(Msg::Schedules(Box::new(s)));
            });
        }
    }

    /// `release-state` replaces one file, so the tab reads on entering, on `r` and on that file's
    /// event; the snapshot's age is worked out as it is drawn. It joins the queue the hub holds
    /// (read on start), so each release's ROWS cell names its PRs' rows.
    pub fn read_releases(&mut self) {
        if self.releases_read.want() {
            let (tx, runner) = (self.tx.clone(), self.runner.clone());
            let items = self.queue_items();
            std::thread::spawn(move || {
                let mut s = hub_core::releases::read(runner.as_ref(), &items);
                let now = jobs::now();
                s.with_checks(&hub_core::app_status::badges(
                    runner.as_ref(),
                    &s.check_groups(),
                    now,
                ));
                let _ = tx.send(Msg::Releases(Box::new(s)));
            });
        }
    }

    /// Read the changelog of the selected app, at `tag` or its newest release, in a
    /// worker. One read at a time: while it runs a new ask waits, and `sync_changelog` makes it
    /// when the answer lands.
    pub(super) fn read_changelog(&mut self, tag: Option<String>) {
        let Some(project) = self.selected_release().map(|r| r.project.clone()) else {
            return;
        };
        if self.rv.cl.busy {
            return;
        }
        self.rv.cl.busy = true;
        self.rv.cl.project = project.clone();
        self.rv.cl.read = None;
        self.rv.down = 0;
        let (tx, runner) = (self.tx.clone(), self.runner.clone());
        std::thread::spawn(move || {
            let r = hub_core::releases::changelog(runner.as_ref(), &project, tag.as_deref());
            let _ = tx.send(Msg::Changelog(r));
        });
    }

    /// With the pane open, the changelog and the checks are the selected app's: read each when
    /// the selection came to rest on another (a key, a re-sort, a new snapshot, an answer that
    /// landed), and the checks again each `APP_STATUS_REFRESH`, keeping the last read meanwhile.
    pub(super) fn sync_changelog(&mut self) {
        let Some(project) = self.selected_release().map(|r| r.project.clone()) else {
            return;
        };
        if !self.rv.open {
            return;
        }
        if project != self.rv.cl.project {
            // Another app's pane starts open and at its top.
            self.rv.others = true;
            self.read_changelog(None);
        }
        let other = project != self.rv.st.project;
        let due = self
            .rv
            .st
            .at
            .is_some_and(|t| t.elapsed() >= APP_STATUS_REFRESH);
        self.sync_release(&project);
        self.sync_version();
        if (other || due) && !self.rv.st.busy {
            self.rv.st.busy = true;
            if other {
                self.rv.st.project = project.clone();
                self.rv.st.read = None;
                self.rv.st.at = None;
            }
            let (tx, runner) = (self.tx.clone(), self.runner.clone());
            std::thread::spawn(move || {
                let now = chrono::Utc::now().timestamp();
                let r = hub_core::app_status::read(runner.as_ref(), &project, now);
                let _ = tx.send(Msg::AppStatus(project, Box::new(r)));
            });
        }
    }

    /// The release page a link named (`rv.rel`), while its app is the one selected: read once
    /// the runs are, and again each `APP_STATUS_REFRESH`. Selecting another app drops it.
    pub(super) fn sync_release(&mut self, project: &str) {
        let want = self.rv.rel.project.clone();
        let Some((app, version)) = hub_core::release_page::split(&want) else {
            return;
        };
        if app != project {
            self.rv.rel = releases::PaneRead::default();
            return;
        }
        let due = self.rv.rel.due(APP_STATUS_REFRESH);
        let (Some(a), Some(b)) = (self.selected_release(), &self.builds) else {
            return;
        };
        if !due || self.rv.rel.busy {
            return;
        }
        let (a, runs, version) = (a.clone(), b.rows.clone(), version.to_string());
        self.rv.rel.busy = true;
        let jobs = self.files.builds.jobs.clone();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let keys = hub_core::release_page::run_keys(&a, &runs, &version);
            let records = hub_core::release_page::records(&jobs, &keys);
            let r = hub_core::release_page::build(&a, &runs, &records, &version)
                .ok_or_else(|| format!("{} has no tag of version {version}", a.project));
            let _ = tx.send(Msg::Page(Box::new(releases::PageRead::Release(want, r))));
        });
    }

    /// The version page a link named (`rv.ver`), while the app selected is one its project owns:
    /// read once the runs are, and again each `APP_STATUS_REFRESH`. Selecting an app of another
    /// project drops it.
    pub(super) fn sync_version(&mut self) {
        let want = self.rv.ver.project.clone();
        let Some((project, version)) = hub_core::release_page::split(&want) else {
            return;
        };
        let Some(owner) = self.selected_release().map(ReleaseApp::owner) else {
            return;
        };
        if owner != project {
            self.rv.ver = releases::PaneRead::default();
            return;
        }
        let due = self.rv.ver.due(APP_STATUS_REFRESH);
        let (Some(rel), Some(b)) = (&self.releases, &self.builds) else {
            return;
        };
        if !due || self.rv.ver.busy {
            return;
        }
        let rel = hub_core::releases::Releases {
            apps: hub_core::version_page::owned(rel, project)
                .into_iter()
                .cloned()
                .collect(),
            ..Default::default()
        };
        let (runs, items) = (b.rows.clone(), self.queue_items());
        let (project, version) = (project.to_string(), version.to_string());
        self.rv.ver.busy = true;
        let (paths, tx, runner) = (
            self.files.builds.clone(),
            self.tx.clone(),
            self.runner.clone(),
        );
        std::thread::spawn(move || {
            let r = hub_core::version_page::read(
                runner.as_ref(),
                &rel,
                &runs,
                &items,
                &paths,
                &project,
                &version,
            )
            .ok_or_else(|| {
                format!("{project} has no cut of version {version} and no row names it")
            });
            let _ = tx.send(Msg::Page(Box::new(releases::PageRead::Version(want, r))));
        });
    }

    /// The ledger is appended to by schedules-sync every ten minutes: read on entering the tab,
    /// on `r` and on that file's event. Each run's PRs, owner and release are the graph's join
    /// over the PR store, the queue the hub holds and the releases snapshot.
    pub fn read_builds(&mut self) {
        if self.builds_read.want() {
            let (tx, runner) = (self.tx.clone(), self.runner.clone());
            let paths = self.files.builds.clone();
            let items = self.queue_items();
            // Only Infra draws Pipelines, and its sources list systemd's timers.
            let pipes = self.tab == Tab::Infra;
            std::thread::spawn(move || {
                let join = builds::Join {
                    runner: runner.as_ref(),
                    items: &items,
                };
                let b = builds::read(&paths, Some(join), jobs::now());
                let _ = tx.send(Msg::Builds(Box::new(b)));
                if pipes {
                    let s = hub_core::pipelines::sources(runner.as_ref());
                    let _ = tx.send(Msg::Pipes(Box::new(s)));
                }
            });
        }
    }

    /// Pipelines over the sources and runs last read, the same row kept selected and an opened
    /// row's detail rebuilt from them.
    pub(super) fn build_pipes(&mut self) {
        let (Some(s), Some(b)) = (&self.pipe_src, &self.builds) else {
            return;
        };
        let p = hub_core::pipelines::pipelines(s, &b.rows);
        let id = self
            .pipes
            .as_ref()
            .and_then(|old| self.plv.selected(old))
            .map(crate::pipetab::row_id);
        self.plv.reselect(&p, id);
        if let Some(d) = &self.plv.open {
            self.plv.open = hub_core::pipelines::detail(s, &b.rows, &d.row.repo, &d.row.file);
        }
        self.pipes = Some(p);
    }

    /// The Pipelines inner tab's keys: its table's, j/k on its rows, Enter the selected row's
    /// detail (again, closes it) and Esc closes the detail, then clears the view. False for the
    /// rest, the page's keys.
    pub(super) fn pipes_key(&mut self, k: KeyEvent) -> bool {
        let Some(p) = &self.pipes else {
            return false;
        };
        // Esc is the table's only while a query is typed.
        if self.plv.table.key::<hub_core::pipelines::Pipeline>(k.code) != Took::No {
            return true;
        }
        let n = self.plv.shown(p).len();
        if !k
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
            && self.plv.table.moves(k, n, self.page)
        {
            return true;
        }
        match k.code {
            KeyCode::Enter => {
                let id = self.plv.selected(p).map(crate::pipetab::row_id);
                let same = self
                    .plv
                    .open
                    .as_ref()
                    .map(|d| crate::pipetab::row_id(&d.row))
                    == id;
                self.plv.open = match (&self.pipe_src, &self.builds, id) {
                    (Some(s), Some(b), Some((repo, file))) if !same => {
                        hub_core::pipelines::detail(s, &b.rows, &repo, &file)
                    }
                    _ => None,
                };
            }
            KeyCode::Esc if self.plv.open.is_some() => self.plv.open = None,
            KeyCode::Esc if !self.plv.table.is_default() => self.plv.table.clear(),
            _ => return false,
        }
        true
    }

    /// Each app's build runs are the builds read's rows: put them on whichever read lands last.
    pub(super) fn put_builds(&mut self) {
        if let (Some(r), Some(b)) = (&mut self.releases, &self.builds) {
            r.with_builds(&b.rows);
        }
    }

    /// The agent board's feed as last read; none before the first read lands or when it failed.
    pub(super) fn feed(&self) -> Option<&hub_core::tasks::Feed> {
        match &self.tasks {
            Some(Ok(f)) => Some(f),
            _ => None,
        }
    }

    /// The queue's items as last read, none before the first read lands.
    pub(super) fn queue_items(&self) -> Vec<hub_core::queue::Item> {
        self.queue
            .as_ref()
            .map(|q| q.items.clone())
            .unwrap_or_default()
    }

    /// A read still going is not due: asking now would queue a second one behind it.
    pub(super) fn schedules_due(&self) -> bool {
        !self.schedules_read.busy
            && self
                .schedules_at
                .is_none_or(|t| t.elapsed() >= SCHEDULES_REFRESH)
    }

    /// The actions ledger has no one file to watch, so Log's Actions section reads it when it
    /// opens, on `r` and on the tick while it is open, as agent-web's feed does.
    pub fn read_actions(&mut self) {
        if self.actions_read.want() {
            // The Alerts tab's reds while under `REDS_REFRESH` old: else the read runs
            // `fleet-bench reds` for the trips' triage.
            let fresh = self.reds_at.is_some_and(|t| t.elapsed() < REDS_REFRESH);
            let reds = self.reds.clone().filter(|_| fresh);
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let since = jobs::now() - logtab::ACTIONS_HOURS * 3600;
                let g = hub_core::actions::read(since, reds.map(hub_core::actions::all_reds));
                let _ = tx.send(Msg::Actions(Box::new(g)));
            });
        }
    }

    /// The Work table loops over the queue's item files, so it reads on a worker, as Actions does.
    pub fn read_work(&mut self) {
        if self.work_read.want() {
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let g = hub_core::worklog::read(&hub_core::session_actions::System);
                let _ = tx.send(Msg::Work(Box::new(g)));
            });
        }
    }

    /// Log reads only what its shown inner tab draws (dashboards rule 10; the day, changes and
    /// rundowns come with the board files).
    pub(super) fn read_log_tab(&mut self) {
        let shown = hub_core::layout::inner_tab(log_tab(), Some(self.log_inner));
        for name in shown.map_or(&[][..], |i| i.sections) {
            match *name {
                "work" => self.read_work(),
                "actions" => self.read_actions(),
                "verdicts" => self.read_fleet(),
                "forecast" => self.read_forecast(),
                "ranked" => self.read_ranked(),
                _ => {}
            }
        }
    }

    /// Whether Log shows the inner tab holding section `sec`.
    pub(super) fn log_shows(&self, sec: &str) -> bool {
        crate::innertabs::named(log_tab(), sec) == Some(self.log_inner)
    }

    /// Show Log's inner tab `id` at its top, and read what it draws. The tables give their keys
    /// back: they are on another page now.
    pub(super) fn log_go(&mut self, id: &'static str) {
        if self.log_inner != id {
            self.scroll = 0;
        }
        self.log_inner = id;
        self.log_work = false;
        self.log_actions = false;
        self.log_days = false;
        self.read_log_tab();
    }

    /// Sessions' Runners reads agentctl's ledger and the dispatch and ask files, so it reads on
    /// showing, on `r`, on the tick and on an agentctl file event while it is shown.
    pub fn read_fleet(&mut self) {
        if self.fleet_read.want() {
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let f = hub_core::fleet::files(&hub_core::fleet::Paths::from_env());
                let _ = tx.send(Msg::Fleet(Box::new(f)));
            });
        }
    }

    /// A runner's page is read only when it opens (dashboards rule 10), then on `r`, the tick and
    /// an agentctl file event while it is shown, as the tab is.
    pub fn read_runner(&mut self) {
        let Some(name) = self.fleet_page.clone() else {
            return;
        };
        if self.fleet_runner_read.want() {
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let r = hub_core::fleet::runner::read(&hub_core::fleet::Paths::from_env(), &name);
                let _ = tx.send(Msg::Runner(Box::new((name, r))));
            });
        }
    }

    /// Open `name`'s page in place of Sessions' Runners table.
    pub fn open_runner(&mut self, name: &str) {
        self.sessions_inner = "runners";
        if self.fleet_page.as_deref() != Some(name) {
            self.fleet_runner = None;
        }
        self.fleet_page = Some(name.to_string());
        if self.tab == Tab::Sessions {
            self.scroll = 0;
            self.read_runner();
        } else {
            self.go(Tab::Sessions);
        }
    }

    /// The open page's read, from the Infra rows last read: it waits for the first Prometheus
    /// read, and a later one reads it again.
    pub fn read_infra_page(&mut self) {
        let (Some(page), Some(infra)) = (self.infra_page.as_ref(), self.infra.clone()) else {
            return;
        };
        // Its history is three range queries, so a page left open behind another tab is not read,
        // and a page that reads the alerts waits for them (`Msg::Alerts` reads it) rather than
        // run twice.
        let ready = self.alerts.is_some() || !page.reads_alerts();
        if self.tab == Tab::Infra && ready && self.infra_page_read.want() {
            let tx = self.tx.clone();
            let firing = (self.alerts.as_ref())
                .filter(|_| page.reads_alerts())
                .map(|a| a.pages().cloned().collect::<Vec<_>>());
            let jobs = self.files.builds.jobs.clone();
            let page = page.unread();
            std::thread::spawn(move || {
                let now = jobs::now().max(0) as u64;
                let r = page.read(&infra, firing.as_deref(), &jobs, now);
                let _ = tx.send(Msg::InfraPage(Box::new(r)));
            });
        }
    }

    /// The reds and the Alerts join read on this thread, unless read already: a printed page has
    /// no next frame to receive them on.
    pub fn read_alerts_now(&mut self) {
        if self.alerts.is_some() {
            return;
        }
        let reds = hub_core::reds::read(self.runner.as_ref());
        let now = jobs::now();
        self.alerts = (self.infra.as_ref()).map(|i| hub_core::alerts::read(i, reds.clone(), now));
        self.reds = Some(reds);
    }

    /// The open page read on this thread, after the alerts it joins: a printed page has no next
    /// frame to receive it on.
    pub fn read_infra_page_now(&mut self) {
        if self.infra_page.as_ref().is_some_and(|p| p.reads_alerts()) {
            self.read_alerts_now();
        }
        let (Some(page), Some(infra)) = (self.infra_page.as_ref(), self.infra.as_ref()) else {
            return;
        };
        let firing = (self.alerts.as_ref())
            .filter(|_| page.reads_alerts())
            .map(|a| a.pages().cloned().collect::<Vec<_>>());
        let now = jobs::now().max(0) as u64;
        let read = page.read(infra, firing.as_deref(), &self.files.builds.jobs, now);
        self.infra_page = Some(read);
    }

    /// Open `page` in place of Infra's tables, on the inner tab its link names; the same page
    /// already open keeps its last read while it reads again.
    pub fn open_infra_page(&mut self, page: InfraPage) {
        if !self.infra_page.as_ref().is_some_and(|p| p.is(&page)) {
            self.infra_page = Some(page);
        }
        let Some(page) = &self.infra_page else { return };
        let (inner, alerts) = (page.inner(), page.reads_alerts());
        self.scroll = 0;
        self.go(Tab::Infra);
        self.infra_inner = inner;
        if self.infra_open == Some(Opened::Runs) {
            self.infra_open = None;
        }
        self.read_reds();
        if alerts {
            self.read_alerts();
        }
        self.read_infra_page();
    }

    /// Back from a page to the tab.
    pub(super) fn close_infra_page(&mut self) {
        self.infra_page = None;
        self.scroll = 0;
    }

    /// The tab's read, or the open page's.
    pub(super) fn read_fleet_shown(&mut self) {
        if self.fleet_page.is_some() {
            self.read_runner();
        } else {
            self.read_fleet();
        }
    }

    /// Shepherd reads `fleet-shepherd`'s ledger only while it is shown (dashboards rule 10).
    pub fn read_shepherd(&mut self) {
        if self.shepherd_read.want() {
            let tx = self.tx.clone();
            let dir = self.files.shepherd.clone();
            std::thread::spawn(move || {
                let _ = tx.send(Msg::Shepherd(Box::new(shepherd_read(&dir))));
            });
        }
    }

    pub(super) fn took_shepherd(&mut self, (due, pass): ShepherdRead) {
        self.shepherd = Some(due);
        self.shepherd_pass = pass;
        if self.shepherd_read.done() {
            self.read_shepherd();
        }
    }

    /// The shown Sessions inner tab's read, and only its: the sessions and their forecast, the
    /// runners (or the open runner's page), or the shepherd's ledger.
    pub fn read_sessions_shown(&mut self) {
        match self.sessions_inner {
            "runners" => self.read_fleet_shown(),
            "shepherd" => self.read_shepherd(),
            _ => {
                self.read_forecast();
                self.read_sessions();
            }
        }
    }

    /// Show the Sessions inner tab `id` from its top, and read it.
    pub(super) fn sessions_go(&mut self, id: &'static str) {
        self.sessions_inner = id;
        self.scroll = 0;
        self.seek = None;
        self.read_sessions_shown();
        self.boards_catch_up();
    }

    /// Sessions' inner tab strip, the tab's first line.
    pub(super) fn sessions_strip(&self, w: usize) -> Line<'static> {
        crate::innertabs::strip(sessions_tab(), self.sessions_inner, &[], self.p, w)
    }

    /// `hub --once --tab sessions [word]`: the inner tab or runner page `q` names, read now.
    pub fn sessions_once(&mut self, q: Option<&str>) {
        let paths = hub_core::fleet::Paths::from_env();
        if let Some((Kind::Runner, name)) =
            q.and_then(|q| hub_core::links::page_of(Tab::Sessions.title(), q))
        {
            self.sessions_inner = "runners";
            self.fleet_page = Some(name.to_string());
            self.fleet_runner = Some(hub_core::fleet::runner::read(&paths, name));
            return;
        }
        self.sessions_inner = q
            .and_then(|q| crate::innertabs::named(sessions_tab(), q))
            .unwrap_or(self.sessions_inner);
        match self.sessions_inner {
            "runners" => self.fleet = Some(hub_core::fleet::files(&paths)),
            "shepherd" => {
                let (due, pass) = shepherd_read(&self.files.shepherd);
                self.shepherd = Some(due);
                self.shepherd_pass = pass;
            }
            _ => {}
        }
    }

    /// The flow strip's inbox and agent backlog are fleet-bench's snapshot, a file with no watch on it: read
    /// on entering Home or Queue, on `r` and on the tick while one is shown, with the stages and their holds.
    pub fn read_pipeline(&mut self) {
        if self.pipeline_read.want() {
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let stages = hub_core::stage_switch::Stages::read();
                let _ = tx.send(Msg::Stages(Box::new(stages)));
                let _ = tx.send(Msg::Pipeline(hub_core::pipeline::read()));
            });
        }
    }

    /// Nothing here watches the vault (`notes` is its writer), so the Daily tab reads its day
    /// on entering, on a day key, on `r` and on the tick while it is shown.
    pub fn read_focus(&mut self) {
        if self.focus_read.want() {
            let tx = self.tx.clone();
            let runner = self.runner.clone();
            let target = self
                .focus_day
                .as_ref()
                .map_or("daily".to_string(), |d| format!("daily:{d}"));
            std::thread::spawn(move || {
                let _ = tx.send(Msg::Focus(Box::new(hub_core::focus::read(
                    runner.as_ref(),
                    &target,
                ))));
            });
        }
    }

    /// The Daily tab's view: the note, or the outbox when `o` shows it.
    pub fn read_daily(&mut self) {
        if self.daily_outbox {
            self.read_outbox();
        } else {
            self.read_focus();
        }
    }

    /// The outbox has no watch here: Daily reads it on showing it, on `r` and on the tick.
    pub fn read_outbox(&mut self) {
        if self.outbox_read.want() {
            let tx = self.tx.clone();
            let runner = self.runner.clone();
            let today = chrono::Local::now().format("%Y-%m-%d").to_string();
            std::thread::spawn(move || {
                let _ = tx.send(Msg::Outbox(Box::new(hub_core::outbox::read(
                    runner.as_ref(),
                    &today,
                ))));
            });
        }
    }

    /// The pages the daily note and the reports hold read on the tick and `r` while shown.
    pub(super) fn read_dated(&mut self) {
        match self.tab {
            Tab::Daily => self.read_daily(),
            Tab::Reports => self.read_reports(),
            _ => {}
        }
    }

    /// A finished reports read: keep it, and read again if a refresh came in while it ran.
    pub(super) fn got_reports(&mut self, v: Result<hub_core::reports::View, String>) {
        self.reports = Some(v);
        if self.reports_read.done() {
            self.read_reports();
        }
    }

    /// `notes report list` has no watch here (`notes` is the writer), so the Reports tab reads on
    /// entering, on `r` and on the tick while it is shown.
    pub fn read_reports(&mut self) {
        if self.reports_read.want() {
            let tx = self.tx.clone();
            let runner = self.runner.clone();
            let today = chrono::Local::now().format("%Y-%m-%d").to_string();
            std::thread::spawn(move || {
                let _ = tx.send(Msg::Reports(Box::new(hub_core::reports::read(
                    runner.as_ref(),
                    &today,
                ))));
            });
        }
    }

    /// The session list has no one file to watch (tmux, `~/.claude/sessions`, the park
    /// ledger, agent-queue), so the Sessions tab reads it on entering, on `r`, after an action
    /// and on the 60s tick while it is shown.
    pub fn read_sessions(&mut self) {
        if self.sessions_read.want() {
            let tx = self.tx.clone();
            let (runner, gather) = (self.runner.clone(), self.gather);
            std::thread::spawn(move || {
                let _ = tx.send(Msg::Sessions(Box::new(gather(runner.as_ref()))));
            });
        }
        if self.feed_read.want() {
            let tx = self.tx.clone();
            let runner = self.runner.clone();
            std::thread::spawn(move || {
                use hub_core::{capacity, session_table as table};
                let feed = table::feed(runner.as_ref(), &table::registry());
                let _ = tx.send(Msg::SessionFeed(Box::new(feed)));
                let cap = capacity::read_fleet(runner.as_ref());
                let _ = tx.send(Msg::Capacity(Box::new(cap)));
            });
        }
    }

    /// Read the page of the session whose detail is open, in a worker.
    pub(super) fn read_page(&mut self) {
        let Some((id, rows, state)) = self.controls.wants_page() else {
            return;
        };
        let tx = self.tx.clone();
        let runner = self.runner.clone();
        std::thread::spawn(move || {
            use hub_core::{boards, session_page};
            let ledger = boards::shepherd_dir();
            let page = session_page::read(
                runner.as_ref(),
                &ledger,
                &id,
                &rows,
                &state,
                &hub_core::session_table::registry(),
            );
            let _ = tx.send(Msg::SessionPage(Box::new((id, page))));
        });
    }

    /// Read the history of the queue item whose detail is open, in a worker, once per item.
    pub(super) fn read_history(&mut self) {
        let Some(slug) = self.qv.wants_history(self.queue.as_ref(), jobs::now()) else {
            return;
        };
        let tx = self.tx.clone();
        let runner = self.runner.clone();
        std::thread::spawn(move || {
            let h = hub_core::item_history::read(runner.as_ref(), &slug);
            let _ = tx.send(Msg::ItemHistory(Box::new((slug, h))));
        });
    }

    /// What `read_sessions` reads in its workers, here and now, for `--once`.
    pub fn read_sessions_now(&mut self) {
        use hub_core::{capacity, session_table as table};
        let runner = self.runner.clone();
        self.controls.set((self.gather)(runner.as_ref()));
        self.controls
            .read_feed(table::feed(runner.as_ref(), &table::registry()));
        self.controls.capacity = Some(capacity::read_fleet(runner.as_ref()));
    }

    /// Run the action-table row a stopped timer's part offers (its Reload), confirmed; the
    /// re-read shows the timer on.
    pub(super) fn start_timer(&mut self, name: String) {
        self.controls.running = Some(name.clone());
        self.controls.said = None;
        let tx = self.tx.clone();
        let (runner, gather) = (self.runner.clone(), self.gather);
        std::thread::spawn(move || {
            let ctx = action_table::Ctx {
                gather,
                ..action_table::Ctx::new(runner.as_ref())
            };
            let def = action_table::find(&name);
            let r = def
                .as_ref()
                .ok_or_else(|| format!("no action {name}"))
                .and_then(|d| action_table::run(d, &action_table::Args::new(), true, &ctx));
            let action = def.map_or_else(
                || "action.refused".into(),
                |d| action_table::audit_action(&d),
            );
            audited(entry(&action, ""), &r);
            let _ = tx.send(Msg::Acted(said(&name, r)));
        });
    }

    /// Run a confirmed action in a worker: re-read the sessions, so the target and account are
    /// checked against now and not the list on screen, then plan and execute through hub-core.
    pub(super) fn act(&mut self, target: String, a: Action, account: Option<String>) {
        let label = format!("{} {target}", a.name());
        self.controls.running = Some(label.clone());
        self.controls.said = None;
        let tx = self.tx.clone();
        let (runner, gather) = (self.runner.clone(), self.gather);
        std::thread::spawn(move || {
            let ctx = action_table::Ctx {
                gather,
                ..action_table::Ctx::new(runner.as_ref())
            };
            let mut args = action_table::Args::new();
            args.insert("target".into(), target.clone());
            args.extend(account.clone().map(|a| ("account".to_string(), a)));
            let r = action_table::find(a.name())
                .ok_or_else(|| format!("no action {}", a.name()))
                .and_then(|def| action_table::run(&def, &args, true, &ctx));
            let action = format!("session.{}", hub_core::audit::past(a.name()));
            audited(
                entry(&action, &target).to(serde_json::json!({ "account": account })),
                &r,
            );
            let r = said(&label, r);
            let _ = tx.send(Msg::Acted(r));
        });
    }

    /// The queue is read through agent-queue (hub_core::queue), never from its files: on
    /// start (Home counts it), on a write under the queue dir, on `r`, after an action,
    /// and on the tick when there is no file watch.
    pub fn read_queue(&mut self) {
        if self.queue_read.want() {
            let tx = self.tx.clone();
            let runner = self.runner.clone();
            std::thread::spawn(move || {
                let _ = tx.send(Msg::Queue(Box::new(Queue::read(runner.as_ref()))));
            });
        }
    }

    /// The candidates are fleet-dispatch's snapshot, read in a worker on entering the Flow tab,
    /// on `r` there and after a queue action (a promote takes its row out of the file).
    pub fn read_candidates(&mut self) {
        if self.candidates_read.want() {
            let (tx, path) = (self.tx.clone(), self.files.candidates.clone());
            std::thread::spawn(move || {
                let _ = tx.send(Msg::Candidates(hub_core::queue::candidates(&path)));
            });
        }
    }

    /// The open Inbox fold's read (`hub_core::intake_review`), in a worker: when it opens, on
    /// entering the Flow tab and on `r` there, and after a Flow action. A shut fold reads nothing.
    pub fn read_inbox(&mut self) {
        if self.qv.inbox_open && self.inbox_read.want() {
            let tx = self.tx.clone();
            let runner = self.runner.clone();
            std::thread::spawn(move || {
                let r = hub_core::intake_review::read(runner.as_ref());
                let _ = tx.send(Msg::Inbox(Box::new(r)));
            });
        }
    }

    /// Run what the Flow tab's action menu took, through the write its agent-web button makes:
    /// an action-table row (a session row on the live session holding the item, found now), a
    /// board write, or a project switch. Each is audited as the web audits it.
    pub(super) fn run_menu(&mut self, label: String, run: crate::actmenu::Run) {
        use crate::actmenu::Run;
        let gather = self.gather;
        match run {
            Run::Table { name, args } => {
                let def = action_table::find(name);
                let target = args.get("target").cloned().unwrap_or_default();
                let action = def.as_ref().map_or_else(
                    || "action.refused".into(),
                    action_table::audit_action,
                );
                let e = entry(&action, &target).to(serde_json::json!(args));
                self.queue_act(label, e, move |r| {
                    let def = def.ok_or_else(|| format!("no action {name}"))?;
                    let mut args = args;
                    if def.on == action_table::Record::Session {
                        let at = crate::queuetab::acts::session_of(&gather(r), &target)?;
                        args.insert("target".into(), at);
                    }
                    let ctx = action_table::Ctx {
                        gather,
                        ..action_table::Ctx::new(r)
                    };
                    action_table::run(&def, &args, true, &ctx)
                });
            }
            Run::Board(w) => {
                let e = w.audit_entry(&hub_core::audit::local_actor(), "hub");
                self.queue_act(label, e, move |r| hub_core::tasks::apply(r, &w));
            }
            Run::Switch {
                profile,
                project,
                field,
                value,
            } => {
                let e = entry("settings.project-set", &project).to(
                    serde_json::json!({ "profile": profile, "field": field, "value": value }),
                );
                self.queue_act(label, e, move |r| {
                    hub_core::projects::set_switch(r, &profile, &project, field, value)
                });
            }
        }
    }

    /// Run a queue bump, a promote or a menu's write in a worker; the answer comes back as
    /// Msg::QueueActed.
    pub(super) fn queue_act(
        &mut self,
        label: String,
        e: hub_core::audit::Entry,
        f: impl FnOnce(&dyn Runner) -> Result<String, String> + Send + 'static,
    ) {
        self.qv.running = Some(label.clone());
        self.qv.said = None;
        let tx = self.tx.clone();
        let runner = self.runner.clone();
        std::thread::spawn(move || {
            let r = f(runner.as_ref());
            audited(e, &r);
            let r = said(&label, r);
            let _ = tx.send(Msg::QueueActed(r));
        });
    }

    /// The board feed came back: the selection follows its row, and a Sprint tab opened before
    /// the first feed reads its across table now that the open window is known.
    pub(super) fn tasks_in(&mut self, f: Result<Feed, String>) {
        if let Ok(new) = f.as_ref() {
            let was = match &self.tasks {
                Some(Ok(old)) => self.tv.selected(old).cloned(),
                _ => None,
            };
            self.tv.reselect(was, new);
        }
        self.tasks = Some(f);
        if self.tasks_read.done() {
            self.read_tasks();
        }
        self.read_sprint_due();
    }

    /// The rows and the cards are read through `notes board --json` (hub_core::tasks) and
    /// `notes projects --stats --json` (hub_core::projects), never from the sheets: on entering
    /// the Projects tab, on `r`, after a write, and on the tick while shown. Home reads the rows
    /// too, for NEEDS YOU's sheet rows. The vault has no
    /// watch here; `notes` is its writer.
    pub fn read_tasks(&mut self) {
        if self.tasks_read.want() {
            let tx = self.tx.clone();
            let runner = self.runner.clone();
            std::thread::spawn(move || {
                let _ = tx.send(Msg::Tasks(Box::new(hub_core::sheet_view::feed(
                    runner.as_ref(),
                ))));
            });
        }
    }

    /// Home's reads beside the fleet state: the human-sheet rows, the proposals and, at most
    /// every `briefing::NIGHT_REFRESH`, Since last night.
    pub fn read_home(&mut self) {
        self.read_tasks();
        self.read_proposals();
        self.read_night();
        self.read_pipeline();
    }

    /// Since last night over the fleet state, queue and Home this App already holds, so only
    /// what Home does not read is read again. Before the fleet state has loaded it waits: the
    /// tick asks again, and Sessions is never worded from an empty state.
    pub(super) fn read_night(&mut self) {
        let due = self
            .night_at
            .is_none_or(|t| t.elapsed() >= hub_core::briefing::NIGHT_REFRESH);
        let Some(state) = self
            .boards
            .as_ref()
            .filter(|_| due)
            .map(|b| b.watch.state.clone())
        else {
            return;
        };
        if !self.night_read.want() {
            return;
        }
        let home = hub_core::home::build(
            Some(&state),
            self.queue.as_ref(),
            self.tasks.as_ref(),
            self.infra.as_ref(),
            hub_core::jobs::now(),
        );
        let queue = self.queue.clone();
        let (tx, runner) = (self.tx.clone(), self.runner.clone());
        std::thread::spawn(move || {
            let now = jobs::now();
            let queue = queue.unwrap_or_else(|| hub_core::queue::Queue::read(runner.as_ref()));
            let n = hub_core::briefing::since_last_night(now, state, queue, home);
            let _ = tx.send(Msg::Night(Box::new(n)));
        });
    }

    /// Queue a fix for the first bad area not queued yet (`hometab::next_fix`), through the
    /// same `agent-queue add` agent-web's Queue a fix posts to.
    pub(super) fn queue_fix(&mut self) {
        let Some((name, fix)) = self
            .night
            .as_ref()
            .and_then(|n| hometab::next_fix(n, &self.fixes))
            .map(|(name, fix)| (name.to_string(), fix.clone()))
        else {
            return;
        };
        self.fixes.insert(name.clone(), None);
        let (tx, runner) = (self.tx.clone(), self.runner.clone());
        std::thread::spawn(move || {
            let add = hub_core::queue::Add {
                project: fix.project.into(),
                task: fix.task,
                ..Default::default()
            };
            let r = hub_core::queue::add(runner.as_ref(), &add).map(|o| o.trim().to_string());
            audited(
                entry("queue.added", &add.project).to(serde_json::json!({ "task": add.task })),
                &r,
            );
            let _ = tx.send(Msg::FixQueued(name, r));
        });
    }

    pub(super) fn read_proposals(&mut self) {
        if self.proposals_read.want() {
            let tx = self.tx.clone();
            let runner = self.runner.clone();
            std::thread::spawn(move || {
                let _ = tx.send(Msg::Proposals(Box::new(proposals::read(runner.as_ref()))));
            });
        }
    }

    /// Accept or reject the selected proposal in a worker; the answer comes back as
    /// Msg::ProposalActed.
    pub(super) fn decide_proposal(&mut self, accept: bool) {
        let rows = open_rows(&self.proposals);
        let Some(id) = self.prv.selected(rows).map(|p| p.id.clone()) else {
            return;
        };
        let tx = self.tx.clone();
        let runner = self.runner.clone();
        std::thread::spawn(move || {
            let (r, action) = if accept {
                (proposals::accept(runner.as_ref(), &id), "proposal.accepted")
            } else {
                (proposals::reject(runner.as_ref(), &id), "proposal.rejected")
            };
            audited(entry(action, &id), &r);
            let _ = tx.send(Msg::ProposalActed(said("proposal", r)));
        });
    }

    /// Both of the Projects tab's reads: the rows and the cards.
    pub fn read_projects(&mut self) {
        self.read_tasks();
        self.read_cards();
    }

    /// The open card's name and stage; None on the list or with All open.
    pub fn open_card(&self) -> Option<(String, String)> {
        opened(&self.pv, &self.tv, self.cards().cards)
    }

    /// The card `hub tab projects <q>` would open, resolved over scratch views: the real open
    /// waits for the queue, which orders the cards and lists the sprint windows (ar-1140).
    pub fn card_for(&self, q: &str) -> Option<(String, String)> {
        let cards = self.cards().cards;
        let (mut pv, mut tv) = (ProjView::default(), TaskView::default());
        pv.go(&mut tv, &cards, q.trim());
        opened(&pv, &tv, cards)
    }

    /// Read the open card's page in a worker; it comes back as Msg::ProjPage.
    pub(super) fn read_proj_page(&mut self) {
        let Some((name, stage)) = self.open_card() else {
            return;
        };
        self.proj_page_for = Some(name.clone());
        if self.proj_page_read.want() {
            let tx = self.tx.clone();
            let runner = self.runner.clone();
            std::thread::spawn(move || {
                let now = jobs::now();
                let mut pg = hub_core::page::read(runner.as_ref(), &name, &stage, now);
                pg.read_checks(runner.as_ref(), now);
                let _ = tx.send(Msg::ProjPage(Box::new(pg)));
            });
        }
    }

    /// One card's page read here and now, for `--once`, which runs it beside its other reads.
    pub fn proj_page_now(
        runner: &(dyn Runner + Sync),
        name: &str,
        stage: &str,
    ) -> hub_core::page::Page {
        let now = jobs::now();
        let mut pg = hub_core::page::read(runner, name, stage, now);
        pg.read_checks(runner, now);
        pg
    }

    /// Read the page when the open card is not the one last asked for.
    pub(super) fn want_proj_page(&mut self) {
        if let Some((name, _)) = self.open_card() {
            if self.proj_page_for.as_deref() != Some(name.as_str()) {
                self.read_proj_page();
            }
        }
    }

    pub(super) fn read_cards(&mut self) {
        if self.projects_read.want() {
            let tx = self.tx.clone();
            let runner = self.runner.clone();
            std::thread::spawn(move || {
                let _ = tx.send(Msg::Projects(Box::new(projtab::load(runner.as_ref()))));
            });
        }
    }

    /// The cards, joined from the last reads (hub_core::projects::build).
    pub fn cards(&self) -> hub_core::projects::Projects {
        let Some(l) = &self.projects else {
            return Default::default();
        };
        let stats = match &l.stats {
            Ok(s) => s.as_slice(),
            Err(e) => {
                return hub_core::projects::Projects {
                    errors: vec![e.clone()],
                    ..Default::default()
                }
            }
        };
        let feed = match &self.tasks {
            Some(Ok(f)) => Some(f),
            _ => None,
        };
        let null = serde_json::Value::Null;
        let state = self.boards.as_ref().map_or(&null, |b| &b.watch.state);
        hub_core::projects::build(stats, feed, state, self.queue.as_ref(), chrono::Utc::now())
    }

    /// Open the project a `hub tab projects <name>` named, once the cards are read.
    pub(super) fn open_wanted(&mut self) {
        if self.projects.is_none() {
            return;
        }
        if let Some(name) = self.pv.want.take() {
            let cards = self.cards().cards;
            self.pv.go(&mut self.tv, &cards, &name);
            self.scroll = 0;
            self.read_deliverables_due();
            self.read_ladder_due();
            self.read_coverage_due();
            self.read_sprint_due();
        }
    }

    /// Run one board write in a worker; the answer comes back as Msg::TasksActed.
    pub(super) fn tasks_act(&mut self, label: String, w: hub_core::tasks::Write) {
        self.tv.running = Some(label.clone());
        self.tv.said = None;
        let tx = self.tx.clone();
        let runner = self.runner.clone();
        std::thread::spawn(move || {
            let e = w.audit_entry(&hub_core::audit::local_actor(), "hub");
            let r = hub_core::tasks::apply(runner.as_ref(), &w);
            audited(e, &r);
            let _ = tx.send(Msg::TasksActed(said(&label, r)));
        });
    }

    /// Toggle one project's focus in a worker; the answer comes back like a board write.
    pub(super) fn prio_act(&mut self, profile: String, name: String, value: &'static str) {
        let label = format!("{name} prio {value}");
        self.tv.running = Some(label.clone());
        self.tv.said = None;
        let tx = self.tx.clone();
        let runner = self.runner.clone();
        std::thread::spawn(move || {
            let r = hub_core::projects::set_prio(runner.as_ref(), &profile, &name, value, None);
            audited(
                entry("project.prio-set", &name).to(serde_json::json!({ "prio": value })),
                &r,
            );
            let _ = tx.send(Msg::TasksActed(said(&label, r)));
        });
    }

    /// Pause or reopen one project's intake in a worker; the answer comes back like a board write.
    pub(super) fn intake_act(&mut self, profile: String, name: String, value: &'static str) {
        let label = format!("{name} intake {value}");
        self.tv.running = Some(label.clone());
        self.tv.said = None;
        let tx = self.tx.clone();
        let runner = self.runner.clone();
        std::thread::spawn(move || {
            let r =
                hub_core::projects::set_switch(runner.as_ref(), &profile, &name, "intake", value);
            audited(
                entry("settings.project-set", &name).to(
                    serde_json::json!({ "profile": profile, "field": "intake", "value": value }),
                ),
                &r,
            );
            let _ = tx.send(Msg::TasksActed(said(&label, r)));
        });
    }

    pub fn read_infra(&mut self) {
        if self.infra_read.want() {
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(Msg::Infra(Box::new(hub_core::infra::gather())));
            });
        }
        // Apart from the gather, so a slow status feed never holds the Prometheus numbers; the
        // answer is kept for `providers::KEEP_SECS`, so most of these reads are a file read.
        if self.polls.providers.read.want() {
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(Msg::Providers(Box::new(hub_core::providers::read())));
            });
        }
    }
    pub fn read_jobs(&mut self) {
        if self.jobs_read.want() {
            let tx = self.tx.clone();
            let paths = self.paths.clone();
            let opts = Opts {
                name: self.jv.history.clone(),
                ..Default::default()
            };
            std::thread::spawn(move || {
                let _ = tx.send(Msg::Jobs(Box::new(jobs::collect(&paths, &opts))));
            });
        }
    }
    pub(super) fn read_log(&mut self, r: LogRef) {
        let tx = self.tx.clone();
        let paths = self.paths.clone();
        let gen = self.log_gen;
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Log(gen, jobs::read_log(&paths, &r)));
        });
    }
}
