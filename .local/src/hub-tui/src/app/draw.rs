//! Drawing: the tab bar, hints and each tab body.

use super::*;

impl App {
    pub fn draw(&mut self, f: &mut Frame) {
        let [bar, body, foot] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Min(1),
            Constraint::Length(1),
        ])
        .areas(f.area());
        f.render_widget(Paragraph::new(self.tab_bar(bar.width as usize)), bar);
        let body = self.split_preview(f, body);
        self.page = body.height.saturating_sub(2) as usize;
        if self.tab == Tab::Infra && self.infra_open == Some(Opened::Jobs) {
            self.draw_jobs(f, body);
        } else if self.tab == Tab::Infra && self.infra_open == Some(Opened::Runs) {
            self.draw_runs(f, body, "Runs");
        } else if self.tab == Tab::Schedules {
            self.draw_schedules(f, body);
        } else if self.tab == Tab::Releases {
            self.draw_releases(f, body);
        } else if self.tab == Tab::Home && self.prv.open {
            self.draw_proposals(f, body);
        } else if !self.draw_history(f, body) {
            self.draw_scrolled(f, body);
        }
        f.render_widget(
            Paragraph::new(Line::styled(self.hints(), self.p.dim())),
            foot,
        );
    }

    /// One project's rows get the selected row in full underneath, under a rule, in at most a
    /// third of the window; a short window keeps every line for the rows. The area left for the body.
    fn split_preview(&mut self, f: &mut Frame, body: Rect) -> Rect {
        let preview = self.preview(body.width as usize);
        match preview {
            Some(lines) if body.height >= PREVIEW_MIN_HEIGHT => {
                let h = (lines.len() as u16 + 1).min(body.height / 3);
                let [list, pane] =
                    Layout::vertical([Constraint::Min(1), Constraint::Length(h)]).areas(body);
                let mut l = vec![Line::styled("-".repeat(pane.width as usize), self.p.dim())];
                l.extend(lines);
                f.render_widget(Paragraph::new(l), pane);
                list
            }
            _ => body,
        }
    }

    /// The scrolling body: clamped, the selected card or row kept in view, a wanted section sought.
    fn draw_scrolled(&mut self, f: &mut Frame, body: Rect) {
        let (lines, sections) = self.body(
            body.width as usize,
            Some((self.scroll, body.height as usize)),
        );
        // Clamped first, so a jump to the end (G) is the last page before the selection is
        // kept in view on it.
        let max = lines.len().saturating_sub(body.height as usize);
        self.scroll = self.scroll.min(max);
        // Projects', Tasks' and Flow's one section is the selected card or row, kept in view.
        if let (Tab::Projects | Tab::Tasks | Tab::Flow, Some(&(_, at))) =
            (self.tab, sections.first())
        {
            let h = (body.height as usize).max(1);
            if at < self.scroll {
                self.scroll = at.saturating_sub(2);
            } else if at >= self.scroll + h {
                self.scroll = at + 1 - h;
            }
        }
        // The selected row (Alerts, Infra) is kept in view after a key moved it, and is no
        // section for n/N.
        let mut sections = sections;
        let pick = match self.tab {
            Tab::Alerts => Some((crate::datatable::ROW, &mut self.av.follow)),
            Tab::Infra => Some((crate::datatable::ROW, &mut self.itab.follow)),
            Tab::Sessions if self.sessions_inner == "runners" => {
                Some((crate::datatable::ROW, &mut self.fleet_follow))
            }
            _ => None,
        };
        if let Some((row, follow)) = pick {
            if let Some(i) = sections.iter().position(|s| s.0 == row) {
                let (_, at) = sections.remove(i);
                let h = (body.height as usize).max(1);
                if std::mem::take(follow) {
                    if at < self.scroll {
                        self.scroll = at.saturating_sub(2);
                    } else if at >= self.scroll + h {
                        self.scroll = (at + 1 - h).min(max);
                    }
                }
            }
        }
        // A section asked for (`hub --tab ci`, a fold opened) is scrolled to once the page has it.
        if let Some(want) = self.seek {
            if let Some((_, at)) = sections.iter().find(|s| s.0 == want) {
                self.scroll = *at;
                self.seek = None;
            }
        }
        self.sections = sections;
        self.scroll = self.scroll.min(max);
        f.render_widget(Paragraph::new(lines).scroll((self.scroll as u16, 0)), body);
    }

    pub(super) fn tab_bar(&self, w: usize) -> Line<'static> {
        let mut s = vec![Span::styled(" HUB ", self.p.head())];
        // Too narrow for every title, the tabs not shown keep their digit, so none is cut off.
        let full: usize = Tab::SHOWN.iter().map(|t| t.title().len() + 4).sum();
        let tight = " HUB ".len() + full > w;
        for t in Tab::SHOWN.iter() {
            // A tab with no digit shows its title alone.
            let label = match t.digit() {
                ' ' => format!(" {} ", t.title()),
                d if tight && *t != self.tab => format!(" {d} "),
                d => format!(" {d} {} ", t.title()),
            };
            s.push(if *t == self.tab {
                Span::styled(label, self.p.sel())
            } else {
                Span::raw(label)
            });
        }
        let now = self.now();
        if let Some(i) = &self.infra {
            s.push(Span::raw("   "));
            if i.ok {
                let v = i
                    .get("cc")
                    .iter()
                    .find(|x| x.label("__name__") == "cc:overall_status")
                    .and_then(|x| x.value);
                let (style, word) = self.p.status(v);
                s.push(Span::styled(format!(" {word} "), style));
            } else {
                s.push(Span::styled(" QUERY FAILED ", self.p.status(Some(2.0)).0));
            }
            s.push(Span::styled(
                format!("  read {}", clock(i.at as i64, now)),
                self.p.dim(),
            ));
        }
        s.push(Span::raw(format!("  {}", clock(now, now))));
        if let Some(why) = &self.watch_failed {
            s.push(Span::styled(
                format!("  no file watch ({why}): files re-read every 60s"),
                self.p.warn(),
            ));
        }
        if let Some(why) = &self.tab_failed {
            s.push(Span::styled(
                format!("  hub tab cannot reach this hub ({why})"),
                self.p.warn(),
            ));
        }
        Line::from(s)
    }

    /// The Projects tab's hint line: the focused inner tab's keys, else the open project's; on
    /// Tasks the row keys.
    /// Alerts' keys: a query being typed, Firing's table, or the other inner tabs' pages.
    fn alerts_hint(&self, tabs: &str) -> String {
        if self.av.table.typing.is_some() {
            return QUERY_HINT.into();
        }
        if self.av.on() == "firing" {
            return format!(
                "<-/-> view  j/k move  Enter open  o fix PR  i its item  w watches  / query  f state  s sort  S asc/desc  x clear  r refresh  {tabs} tabs  q quit"
            );
        }
        format!("<-/-> view  j/k PgUp/PgDn scroll  w watches  r refresh  {tabs} tabs  q quit")
    }

    pub(super) fn projects_hint(&self) -> String {
        let tabs = "0-9";
        match () {
        _ if self.tv.typing()
                || self.pv.table.typing.is_some()
                || self.pv.dv.typing.is_some()
                || self.pv.bv.typing.is_some()
                || self.pv.lv.typing.is_some()
                || self.pv.cv.typing.is_some()
                || self.pv.rv.typing.is_some() =>
        {
            "type, Enter submits, Esc cancels".into()
        }
        _ if self.tab == Tab::Tasks => format!(
            "j/k pick  / search  f chip  c sort  S flip  a add  s start  d done  D unverified  x drop  X dup  m move  e edit  t/T tag  +/- release  o open  Esc clear  r refresh  {tabs} tabs  q quit"
        ),
        _ if self.pv.sfocus && !self.pv.open => format!(
            "<- -> inner tabs  Esc back  r refresh  {tabs} tabs  q quit"
        ),
        _ if self.pv.lfocus && self.pv.cfocus && !self.pv.open => format!(
            "<- -> inner tabs  j/k pick  Enter open the product's page  t other table  / search  f chip  s sort  S flip  x clear  Esc back  r refresh  {tabs} tabs  q quit"
        ),
        _ if self.pv.lfocus && !self.pv.open => format!(
            "<- -> inner tabs  j/k pick  Enter the project's Stage  t other table  / search  f chip  s sort  S flip  x clear  Esc back  r refresh  {tabs} tabs  q quit"
        ),
        _ if self.pv.dfocus && !self.pv.open => format!(
            "<- -> inner tabs  j/k pick  Enter open the epic's project  / search  f chip  s sort  S flip  x clear  d/Esc back to projects  r refresh  {tabs} tabs  q quit"
        ),
        _ if self.pv.open && !self.pv.rows_shown(&self.tv) => format!(
            "<- -> inner tabs  {}r refresh  {tabs} tabs  q quit",
            match self.pv.inner {
                "overview" => "j/k pick a system  Enter its epics  F lists Needs you  Esc back  ",
                "deliverables" => "j/k pick  Enter the epic's rows  / search  f chip  s sort  S flip  x clear  Esc clear, back  ",
                "changelog" => "[ older  ] newer  j/k scroll  Esc back  ",
                "departments" => "[ ] pick a department  j/k scroll  Esc back  ",
                _ => "j/k scroll  Esc back  ",
            }
        ),
        _ if self.pv.open => format!(
            "<- -> inner tabs  j/k pick  / search  f chip  c sort  S flip  a add  s start  d done  D unverified  x drop  X dup  m move  e edit  t/T tag  +/- release  o open  Esc clear, back  r refresh  {tabs} tabs  q quit"
        ),
        _ => format!(
            "<- -> inner tabs  j/k pick  Enter open  d deliverables  / search  f chip  s sort  S flip  x clear  P focus  I intake  r refresh  {tabs} tabs  q quit"
        ),
        }
    }

    /// The Overview's keys; `o` opens Grafana on the vitals it draws.
    fn root_hint(&self, tabs: &str) -> String {
        format!("j/k scroll  r refresh  o Grafana  {tabs} tabs  q quit")
    }

    /// Home's keys: a query being typed, the proposals' record open, or the page's own.
    fn home_hint(&self, tabs: &str) -> String {
        if self.hv.typing() || self.prv.table.typing.is_some() {
            return QUERY_HINT.into();
        }
        if self.prv.open {
            return format!(
                "a accept  d reject  Enter record  / query  f state  s sort  S asc/desc  x clear  Esc back  r refresh  {tabs} tabs  q quit"
            );
        }
        format!(
            "/ query  f state  s/S sort  x clear  F fix  {}{tabs} pages  j/k scroll  r refresh  o Grafana  q quit",
            if open_rows(&self.proposals).is_empty() { "" } else { "Enter proposals  " }
        )
    }

    /// The Sessions tab's key line: its inner tab's, else the list's, its query or a confirm.
    fn sessions_hints(&self, tabs: &str) -> String {
        match self.sessions_inner {
            "runners" if self.fleet_table.typing.is_some() => {
                "type a query (kind:lead state:failed -who:x), Enter applies, Esc drops it".into()
            }
            "runners" if self.fleet_page.is_some() => format!(
                "[ ] runner  Esc all runners  j/k PgUp/PgDn scroll  r refresh  {tabs}/Tab pages  q quit"
            ),
            "runners" => format!(
                "<-/-> view  j/k pick  Enter open  / query  f state  s/S sort  x clear  PgUp/PgDn scroll  r refresh  {tabs}/Tab pages  q quit"
            ),
            "lanes" if self.polls.lanes_table.typing.is_some() => {
                "type a query (harness:codex -model:x), Enter applies, Esc drops it"
                    .into()
            }
            "lanes" => format!(
                "<-/-> view  / query  f state  s/S sort  x clear  PgUp/PgDn scroll  r refresh  {tabs} tabs  q quit"
            ),
            "shepherd" => format!(
                "<-/-> view  j/k PgUp/PgDn scroll  r refresh  {tabs} tabs  q quit"
            ),
            _ if self.controls.table.typing.is_some() => {
                "type a query (word, key:value, -key:value), Enter applies, Esc clears".into()
            }
            _ if self.controls.menu.is_some() => crate::actmenu::HINT.into(),
            _ => format!(
                "<-/-> view  j/k pick  Enter detail  / query  f state  s sort  S asc/desc  Esc clear  i p u m x c a act  T start timer  PgUp/PgDn scroll  r refresh  {tabs} tabs  q quit"
            ),
        }
    }

    /// Log's keys: the open day list's, else each inner tab's own only where they act (the day's
    /// on Day, a table's on Work and Actions).
    fn log_hint(&self, tabs: &str) -> String {
        if self.log.days {
            return format!("j/k pick a day  Enter open it  Esc back  {tabs} tabs  q quit");
        }
        let day = match (self.log_shows("day"), self.day.is_some()) {
            (true, true) => "[ ] day  t today  ",
            (true, false) => "[ ] day  ",
            _ => "",
        };
        let table = if self.log_shows("work") || self.log_shows("actions") {
            "Enter table  "
        } else {
            ""
        };
        format!("<-/-> view  {day}h days  {table}W work  A actions  a c go to  n/N section  j/k PgUp/PgDn ^d/^u scroll  r refresh  {tabs} tabs  q quit")
    }

    pub(super) fn hints(&self) -> String {
        let tabs = "0-9";
        let runs = self.infra_open == Some(Opened::Runs);
        match self.tab {
            Tab::Alerts => self.alerts_hint(tabs),
            Tab::Infra if self.infra_page.is_some() && self.infra_open != Some(Opened::Jobs) => format!(
                "Esc {}  o Grafana  <-/-> view  j/k PgUp/PgDn ^d/^u scroll  r refresh  {tabs} tabs  q quit",
                self.infra_page.as_ref().map_or(String::new(), InfraPage::back)
            ),
            Tab::Infra if runs && self.ci.table.typing.is_some() => QUERY_HINT.into(),
            Tab::Infra if runs && self.ci.log.is_some() => {
                "Esc close  [ ] scroll jobs  J/K PgUp/PgDn scroll log  j/k move  o open run  q quit".into()
            }
            Tab::Infra if runs => format!(
                "Enter log  / query  f state  s sort  S asc/desc  x clear  o open run  Esc back  r refresh  {tabs} tabs  q quit"
            ),
            Tab::Infra if self.infra_open.is_none() && self.infra_inner == "runs" => format!(
                "<-/-> view  Enter runs table  j/k PgUp/PgDn ^d/^u scroll  r refresh  o Grafana  {tabs} tabs  q quit"
            ),
            Tab::Infra
                if self.infra_open.is_none()
                    && self.infra_inner == "pipelines"
                    && self.plv.table.typing.is_some() =>
            {
                QUERY_HINT.into()
            }
            Tab::Infra if self.infra_open.is_none() && self.infra_inner == "pipelines" => format!(
                "<-/-> view  j/k pick  Enter detail  / query  f state  s sort  S asc/desc  x clear  Esc close  PgUp/PgDn ^d/^u scroll  r refresh  {tabs} tabs  q quit"
            ),
            Tab::Infra
                if self.infra_open != Some(Opened::Jobs)
                    && crate::infratables::InfraTables::picks(self.infra_inner) =>
            {
                format!(
                    "<-/-> view  n/N section  j/k pick  Enter open  / f s S x table  c next table  PgUp/PgDn ^d/^u scroll  r refresh  o Grafana  {tabs} tabs  q quit"
                )
            }
            Tab::Infra if self.infra_open != Some(Opened::Jobs) => format!(
                "<-/-> view  n/N section  Enter jobs table  j/k PgUp/PgDn ^d/^u scroll  r refresh  o Grafana  {tabs} tabs  q quit"
            ),
            Tab::Infra if self.jv.table.typing.is_some() => QUERY_HINT.into(),
            Tab::Log
                if (self.log.actions && self.actions_table.typing.is_some())
                    || (self.log.work && self.work_table.typing.is_some()) =>
            {
                QUERY_HINT.into()
            }
            Tab::Log if self.log.work => format!(
                "/ query  f state  s sort  S asc/desc  x clear  d window  Esc back  j/k PgUp/PgDn ^d/^u scroll  {tabs} tabs  q quit"
            ),
            Tab::Log if self.log.actions => format!(
                "/ query  f state  s sort  S asc/desc  x clear  Esc back  j/k PgUp/PgDn ^d/^u scroll  {tabs} tabs  q quit"
            ),
            Tab::Infra if self.jv.log.is_some() => {
                "Esc close log  J/K PgUp/PgDn scroll log  j/k move  o open url  q quit".into()
            }
            Tab::Infra => format!(
                "Enter log  / query  f state  s sort  S asc/desc  x clear  h history  o open url  Esc back  r refresh  {tabs} tabs  q quit"
            ),
            Tab::Releases if self.rv.table.typing.is_some() => QUERY_HINT.into(),
            Tab::Releases if self.rv.on() != "apps" => releases::hint(self.rv.on(), tabs),
            Tab::Releases if self.rv.open => {
                "Esc close  F other envs  J/K scroll pane  [ ] older/newer tag  j/k move  <-/-> view  q quit".into()
            },
            Tab::Releases => format!(
                "<-/-> view  Enter open  / query  f state  s sort  S asc/desc  x clear  r refresh  {tabs} tabs  q quit"
            ),
            Tab::Settings => self.on.tables.footer(self.on.settings, tabs),
            Tab::Schedules if self.sv.table.typing.is_some() => QUERY_HINT.into(),
            Tab::Schedules if self.sv.open => {
                "Esc close  J/K scroll pane  j/k move  o open newest run  q quit".into()
            }
            Tab::Schedules => format!(
                "Enter open  / query  f state  s sort  S asc/desc  x clear  o open newest run  r refresh  {tabs} tabs  q quit"
            ),
            Tab::Sessions => self.sessions_hints(tabs),
            Tab::Costs if self.cv.typing.is_some() => QUERY_HINT.into(),
            Tab::Costs => format!(
                "<-/-> view  b/B cut  w window  / query  s sort  S asc/desc  K keys  y spend  g cut  V open group  v row  , / . day  u tokens  U day/7d  l langfuse  e sections  t/T sort them  x clear  o Grafana  j/k PgUp/PgDn scroll  r refresh  {tabs} tabs  q quit"
            ),
            Tab::Scorecard => format!(
                "n/N section  j/k PgUp/PgDn ^d/^u scroll  r refresh  Tab pages  {tabs} tabs  q quit"
            ),
            Tab::Reports => format!("<-/-> Today/Archive/Rundowns  j/k scroll  r refresh  {tabs} tabs  q quit"),
            Tab::Daily if self.daily_outbox => {
                "Enter edit in $EDITOR  o/Esc the note  j/k PgUp/PgDn ^d/^u scroll  r refresh  Tab pages  q quit".into()
            }
            Tab::Daily => format!(
                "[ ] day  {}o outbox  j/k PgUp/PgDn ^d/^u scroll  r refresh  Tab pages  q quit",
                if self.focus_day.is_some() { "t today  " } else { "" }
            ),
            Tab::Log => self.log_hint(tabs),
            Tab::Flow if self.qv.menu.is_some() => crate::actmenu::HINT.into(),
            Tab::Flow if self.qv.table.typing.is_some() => QUERY_HINT.into(),
            Tab::Flow if self.qv.detail => format!(
                "j/k another row  l link, Enter opens it  a actions  c cancel  +/- priority  Esc close  o Grafana  r refresh  {tabs} tabs  q quit"
            ),
            Tab::Flow => format!(
                "j/k PgUp/PgDn ^d/^u pick  Enter detail  [ ] entry  {{ }} problem  H stage hold  / f s S x table  a actions  c cancel  +/- priority  C candidates  p promote  I inbox  m approve  ? legend  o Grafana  r refresh  {tabs} tabs  q quit"
            ),
            Tab::Projects | Tab::Tasks => self.projects_hint(),
            Tab::Overview => self.root_hint(tabs),
            Tab::Home => self.home_hint(tabs),
        }
    }

    /// The selected row in full, when one project's rows are open on Projects, or every
    /// project's on Tasks.
    pub(super) fn preview(&self, w: usize) -> Option<Vec<Line<'static>>> {
        if !self.tab.rows() || !self.pv.open || !self.pv.rows_shown(&self.tv) {
            return None;
        }
        let Some(Ok(f)) = &self.tasks else {
            return None;
        };
        self.tv.selected(f).map(|r| tasktab::preview(r, self.p, w))
    }

    /// Infra's Jobs section: the jobs line and the first rows; Enter opens the whole table.
    pub(super) fn jobs_section(&self, w: usize) -> Vec<Line<'static>> {
        let Some(js) = &self.jobs else {
            return vec![
                Line::styled("JOBS", self.p.head()),
                Line::styled("Reading jobs...", self.p.dim()),
            ];
        };
        let page = self.jv.drawn(js, self.p, w, false);
        let rows = page.list.len().saturating_sub(1);
        let mut out = page.top;
        out.extend(page.list.into_iter().take(1 + JOBS_SHOWN));
        out.push(crate::fit::clip_line(
            Line::styled(
                format!(
                    "  {} rows; Enter opens the table (/ search, s source, f state, h history, Enter log)",
                    rows
                ),
                self.p.dim(),
            ),
            w,
        ));
        out
    }

    /// Infra's sections needing a look, for the strip's counts: the CI lines `hub_core::ci`
    /// judged red (a queued job no online runner can take), a red run of the last day, and a
    /// provider not known to be up. The TUI reads no tests run, so Tests carries no count here.
    pub(super) fn infra_flagged(&self, i: Option<&hub_core::infra::Infra>) -> Vec<&'static str> {
        let mut out = vec![];
        if i.is_some_and(|i| !i.ci.red.is_empty()) {
            out.push("ci");
        }
        if self.pipes.as_ref().is_some_and(|p| p.red > 0) {
            out.push("pipelines");
        }
        if self
            .polls
            .providers
            .data
            .as_ref()
            .is_some_and(|p| !p.level().calm())
        {
            out.push("providers");
        }
        if self
            .builds
            .as_ref()
            .is_some_and(|b| b.needs_look(Scope::All))
        {
            out.push("runs");
        }
        out
    }

    /// Infra's CI Runs section: the runs line and the first rows; Enter opens the whole table.
    pub(super) fn runs_section(&self, w: usize) -> Vec<Line<'static>> {
        let Some(b) = &self.builds else {
            return vec![
                Line::styled("RUNS", self.p.head()),
                Line::styled("Reading runs...", self.p.dim()),
            ];
        };
        let now = self.now();
        let mut out = self.ci.drawn("RUNS", b, self.p, w, false, now).top;
        let (table, rows) = self.ci.preview(b, JOBS_SHOWN, self.p, w, now);
        out.extend(table);
        out.push(crate::fit::clip_line(
            Line::styled(
                format!("  {rows} rows; Enter opens the table (/ search, f state, Enter log)"),
                self.p.dim(),
            ),
            w,
        ));
        out
    }

    /// A page as lines (or what is being waited for), and where its sections start.
    /// `win` is the scroll and the body's height when drawing a frame: a page that can run to
    /// thousands of lines (Queue) formats only what can show. None is the whole page.
    pub fn body(
        &self,
        w: usize,
        win: Option<(usize, usize)>,
    ) -> (Vec<Line<'static>>, Vec<(&'static str, usize)>) {
        let now = self.now();
        let (lines, sections) = match (self.tab, &self.boards, &self.infra) {
            // What needs you; the machinery is Infra's.
            (Tab::Overview, _, i) => self.root_page(i.as_ref(), w),
            (Tab::Home, ..) => self.home_page(now, w),
            (Tab::Projects, ..) if !self.pv.open => self.projects_page(w),
            // One project's card stays on top of its rows. Only Rows reads the board, so the
            // other inner tabs draw while it is read or failed.
            (Tab::Projects | Tab::Tasks, ..) => self.project_open_page(w),
            (Tab::Flow, ..) => self.queue_page(now, w, win),
            (Tab::Sessions, b, _) => self.sessions_inner_page(b.as_ref(), now, w),
            _ => self.reads_body(now, w),
        };
        (lines, sections)
    }

    /// The Sessions inner tab shown, under its strip: Runners, Shepherd, Lanes, else Sessions.
    fn sessions_inner_page(
        &self,
        b: Option<&Boards>,
        now: i64,
        w: usize,
    ) -> (Vec<Line<'static>>, Vec<(&'static str, usize)>) {
        match self.sessions_inner {
            // Runners: the runners' table, or one runner's page, under the strip.
            "runners" => {
                let (mut l, at) = match (&self.fleet_page, &self.fleet) {
                    (Some(name), _) => (
                        fleettab::runner_page(name, self.fleet_runner.as_ref(), self.p, now, w),
                        vec![],
                    ),
                    (None, None) => self.reading("the runners"),
                    (None, Some(f)) => {
                        let (l, sel) = fleettab::page(f, &self.fleet_table, self.p, now, w);
                        let row = sel.map(|at| (crate::datatable::ROW, at));
                        (l, [("fleet", 0)].into_iter().chain(row).collect())
                    }
                };
                // Every line the page names sits one lower, under the strip.
                l.insert(0, self.sessions_strip(w));
                (l, at.into_iter().map(|(s, i)| (s, i + 1)).collect())
            }
            // Shepherd: what the shepherd's pass owes and who holds its lease, under the strip.
            "shepherd" => {
                let (mut l, at) = match &self.shepherd {
                    None => self.reading("the shepherd's ledger"),
                    Some(d) => (
                        fleettab::shepherd_page(
                            d,
                            self.shepherd_pass.data.as_ref(),
                            self.p,
                            now,
                            w,
                        ),
                        vec![("shepherd", 1)],
                    ),
                };
                l.insert(0, self.sessions_strip(w));
                (l, at)
            }
            // Lanes: each harness and model's real work, under the strip.
            "lanes" => {
                let mut l = crate::lanestab::page(
                    self.polls.lanes.data.as_ref(),
                    &self.polls.lanes_table,
                    self.p,
                    w,
                );
                l.insert(0, self.sessions_strip(w));
                (l, vec![("lanes", 1)])
            }
            // One row per session (its controls, stage and ETA), the selected one's detail and
            // the asks, under the strip; the changes are Log's.
            _ => self.sessions_page(b, now, w),
        }
    }

    /// "Reading <what>..." as a page with no sections, while the read it waits for is out.
    fn reading(&self, what: &str) -> (Vec<Line<'static>>, Vec<(&'static str, usize)>) {
        (
            vec![Line::styled(format!("Reading {what}..."), self.p.dim())],
            vec![],
        )
    }

    /// The Overview: every site's headline cards, the vitals and the Directory (`overviewtab::page`).
    fn root_page(
        &self,
        i: Option<&Infra>,
        w: usize,
    ) -> (Vec<Line<'static>>, Vec<(&'static str, usize)>) {
        let cards = self.widget_cards();
        (crate::overviewtab::page(i, cards, self.p, w), vec![])
    }

    /// Home: what needs you, the night shift and the open proposals on one page.
    fn home_page(&self, now: i64, w: usize) -> (Vec<Line<'static>>, Vec<(&'static str, usize)>) {
        let mut home = self.home_build();
        match &self.proposals {
            Some(open) => home.set_proposals(open),
            None => home.proposals_unread = true,
        }
        let night = hometab::NightView {
            night: self.night.as_ref(),
            fixes: &self.fixes,
        };
        let chain = self
            .queue
            .as_ref()
            .map(|q| hub_core::chain::Chain::strip(&self.rail(q, now), &self.line.stages, q, now));
        let l = hometab::page(&home, chain.as_ref(), &self.hv, &night, self.p, now, w);
        (l, vec![])
    }

    /// Projects with no project open: every project's card.
    fn projects_page(&self, w: usize) -> (Vec<Line<'static>>, Vec<(&'static str, usize)>) {
        if let Some(menu) = &self.pv.menu {
            return (menu.lines(self.p, w), vec![]);
        }
        match &self.projects {
            None => self.reading("notes projects"),
            Some(_) => {
                let (l, at) = projtab::page(
                    &self.cards(),
                    self.feed(),
                    self.deliverables.as_ref(),
                    self.coverage.as_ref(),
                    self.ladder.as_ref(),
                    &self.pv,
                    self.p,
                    w,
                );
                (l, at.map(|a| ("", a)).into_iter().collect())
            }
        }
    }

    /// Projects with one open: its card, then the board's rows; Tasks: every project's rows.
    fn project_open_page(&self, w: usize) -> (Vec<Line<'static>>, Vec<(&'static str, usize)>) {
        let mut l = vec![];
        if let Some((profile, name)) = &self.tv.project {
            let cards = self.cards().cards;
            if let Some(c) = cards
                .iter()
                .find(|c| c.profile == *profile && c.project == *name)
            {
                let pg = self.proj_page.as_ref().filter(|pg| pg.project == c.project);
                let (page, at) = projtab::open_lines(
                    c,
                    pg,
                    self.coverage.as_ref(),
                    self.feed(),
                    &self.pv,
                    self.p,
                    w,
                );
                if !self.pv.rows_shown(&self.tv) {
                    return (page, at.map(|a| ("", a)).into_iter().collect());
                }
                l = page;
            }
        }
        match &self.tasks {
            None => {
                l.extend(self.reading("notes board").0);
                (l, vec![])
            }
            Some(Err(e)) => {
                l.push(Line::styled(e.clone(), self.p.warn()));
                (l, vec![])
            }
            Some(Ok(f)) => {
                let top = l.len();
                let (rows, at) = tasktab::page(f, &self.tv, self.p, w);
                l.extend(rows);
                (l, at.map(|a| ("", a + top)).into_iter().collect())
            }
        }
    }

    /// Queue: the queue's rows under the flow rail, only the window `win` formatted.
    fn queue_page(
        &self,
        now: i64,
        w: usize,
        win: Option<(usize, usize)>,
    ) -> (Vec<Line<'static>>, Vec<(&'static str, usize)>) {
        match &self.queue {
            None => self.reading("agent-queue"),
            Some(q) => {
                let rail = self.rail(q, now);
                let (mut l, at) = queuetab::page(
                    q,
                    &self.qv,
                    self.candidates.as_ref(),
                    (
                        &rail,
                        self.infra.as_ref().is_some_and(|i| i.grafana.is_some()),
                        self.boards.as_ref().and_then(|b| b.today.as_ref()),
                    ),
                    self.p,
                    now,
                    w,
                    win,
                );
                l.extend(queuetab::stats(&self.flow_stats(q, now), self.p, w));
                (l, at.map(|a| ("", a)).into_iter().collect())
            }
        }
    }

    /// `body` for the tabs after Sessions, in its order; Infra's arms last take every tab not
    /// named before them.
    fn reads_body(&self, now: i64, w: usize) -> (Vec<Line<'static>>, Vec<(&'static str, usize)>) {
        match (self.tab, &self.boards, &self.infra) {
            (Tab::Settings, ..) => (self.settings_page(w), vec![]),
            (Tab::Scorecard, ..) => self.scorecard_page(w),
            // Every dollar, cut nine ways (coststab.rs, the same board agent-web draws).
            (Tab::Costs, ..) => match &self.costs {
                None => self.reading("the costs"),
                Some(c) => self.cv.lines(c, self.p, w),
            },
            // Daily's outbox view: the outbox and today's intake steps (outboxtab.rs); Enter
            // edits the file.
            (Tab::Daily, ..) if self.daily_outbox => (
                outboxtab::lines(self.outbox.as_ref(), self.outbox_said.as_ref(), self.p, w),
                vec![],
            ),
            (Tab::Reports, b, _) => (self.reports_page(b.as_ref(), w), vec![]),
            // The daily note's Focus lanes, read-only (focustab.rs).
            (Tab::Daily, ..) => match &self.focus {
                None => self.reading("the daily note"),
                Some(Err(e)) => (vec![Line::styled(e.clone(), self.p.warn())], vec![]),
                Some(Ok(v)) => (focustab::page(v, self.p, w), vec![]),
            },
            (Tab::Log, None, _) => self.reading("the board files"),
            (Tab::Log, Some(b), _) if self.log.days => (self.days_lines(b, w), vec![]),
            (Tab::Log, Some(b), _) => self.log_page(b, now, w),
            // A failed Prometheus read is the join's own error line, so only the first read waits.
            (Tab::Alerts, _, _) => match &self.alerts {
                Some(a) => self.av.page(a, self.p, now, w),
                None => self.reading("Prometheus and fleet-bench reds"),
            },
            // A machine's or a pool's page in place of the Machines tables, under the strip.
            (Tab::Infra, ..)
                if self.infra_page.is_some() && self.infra_open != Some(Opened::Jobs) =>
            {
                self.infra_page_lines(now, w)
            }
            // Infra: the strip first, while Prometheus is read too, then the inner tab shown, each section in hub_core::layout order with a blank line
            // between them.
            (_, _, None) => self.infra_reading(w),
            (_, _, Some(i)) => self.infra_body(i, now, w),
        }
    }

    /// Every operator-tunable value and where it came from (settingstab.rs, the same read
    /// agent-web draws).
    fn settings_page(&self, w: usize) -> Vec<Line<'static>> {
        let s = self.polls.settings.data.as_ref();
        crate::settingstab::lines(s, self.on.settings, &self.on.tables, self.p, w)
    }

    /// The scorecard, hub_core::scorecard's page as both hubs and the briefing draw it.
    fn scorecard_page(&self, w: usize) -> (Vec<Line<'static>>, Vec<(&'static str, usize)>) {
        match &self.polls.scorecard.data {
            None => self.reading("the scorecard"),
            Some(c) => crate::pagedraw::Draw::plain(self.p, w).page(&hub_core::scorecard::page(c)),
        }
    }

    /// Reports' inner tab shown: Rundowns lists the board files' read, Today and Archive the
    /// reports'.
    fn reports_page(&self, b: Option<&Boards>, w: usize) -> Vec<Line<'static>> {
        if self.on.reports == "rundowns" {
            let kept = b.map(|b| (&b.rundowns[..], b.rundowns_total));
            return reportstab::rundowns(self.reports.as_ref(), kept, self.p, w);
        }
        reportstab::lines(self.reports.as_ref(), self.on.reports, self.p, w)
    }

    /// Infra with a machine's or a pool's page open: the strip, then that page.
    fn infra_page_lines(
        &self,
        now: i64,
        w: usize,
    ) -> (Vec<Line<'static>>, Vec<(&'static str, usize)>) {
        let strip = innertabs::strip(
            innertabs::of("infra"),
            self.infra_inner,
            &self.infra_flagged(self.infra.as_ref()),
            self.p,
            w,
        );
        let mut l = vec![strip];
        if let Some(page) = &self.infra_page {
            l.extend(page.lines(self.p, now, w));
        }
        (l, vec![])
    }

    /// Infra before Prometheus is read: the strip over the reading line.
    fn infra_reading(&self, w: usize) -> (Vec<Line<'static>>, Vec<(&'static str, usize)>) {
        let tab = innertabs::of("infra");
        let strip = innertabs::strip(tab, self.infra_inner, &self.infra_flagged(None), self.p, w);
        let (mut l, at) = self.reading("Prometheus");
        l.insert(0, strip);
        (l, at)
    }

    /// Infra read: the strip, then the shown inner tab's sections in layout order, each after a
    /// blank line, and the selected row.
    fn infra_body(
        &self,
        i: &Infra,
        now: i64,
        w: usize,
    ) -> (Vec<Line<'static>>, Vec<(&'static str, usize)>) {
        let tab = innertabs::of("infra");
        let shown = if self.infra_all {
            tab.sections
        } else {
            hub_core::layout::inner_tab(tab, Some(self.infra_inner)).map_or(&[][..], |i| i.sections)
        };
        let mut secs = self.infra_secs(i, shown, now, w);
        let strip = innertabs::strip(
            tab,
            self.infra_inner,
            &self.infra_flagged(Some(i)),
            self.p,
            w,
        );
        let (mut l, mut at) = (vec![strip], vec![]);
        let mut put = |name: &'static str, l: &mut Vec<Line<'static>>| {
            if let Some((_, lines)) = secs.iter_mut().find(|s| s.0 == name) {
                if l.len() > 1 {
                    l.push(Line::raw(""));
                }
                at.push((name, l.len()));
                l.append(lines);
            }
        };
        for name in shown {
            put(name, &mut l);
        }
        // The selected row of the table with the keys, kept in view after a key moves it.
        if let Some(r) = l.iter().position(|x| x.style == self.p.sel()) {
            at.push((crate::datatable::ROW, r));
        }
        (l, at)
    }

    /// Infra's sections by name: board::infra's, then each of jobs, runs, pipelines and tests
    /// that `shown` names.
    fn infra_secs(&self, i: &Infra, shown: &[&str], now: i64, w: usize) -> Vec<board::Section> {
        let failed = self.builds.as_ref().map(|b| b.counts.recent_red);
        let mut secs = board::infra(i, self.p, now, w, &self.itab, self.infra_inner, failed);
        // Jobs is read on its own, and built only on the inner tab that shows it: the
        // jobs table walks every job in the window on each draw.
        if shown.contains(&"jobs") {
            secs.push(("jobs", self.jobs_section(w)));
        }
        if shown.contains(&"runs") {
            secs.push(("runs", self.runs_section(w)));
        }
        if shown.contains(&"pipelines") {
            let on = self.infra_inner == "pipelines";
            let mut l = self.plv.lines(self.pipes.as_ref(), self.p, w);
            // The selection is drawn only where the keys are.
            if !on {
                for x in &mut l {
                    if x.style == self.p.sel() {
                        x.style = ratatui::style::Style::default();
                    }
                }
            }
            secs.push(("pipelines", l));
        }
        if shown.contains(&"providers") {
            secs.push((
                "providers",
                board::providers(self.polls.providers.data.as_ref(), self.p, w),
            ));
        }
        if shown.contains(&"tests") {
            let mut tests = bv::tests_note(self.p, w);
            if let Some(b) = &self.builds {
                tests.extend(bv::quarantine(b, self.p, w, JOBS_SHOWN));
            }
            secs.push(("tests", tests));
        }
        secs
    }

    /// Log's Work table under its heading: a past day in the stepper is its window, as on the web,
    /// and `d` picks among the rest. The whole list only while it has the keys.
    pub(super) fn work_lines(&self, w: usize) -> Vec<Line<'static>> {
        let asked = self
            .day
            .as_deref()
            .unwrap_or(logtab::WORK_WINDOWS[self.work_window]);
        let keys = if self.log.work {
            "d window, Esc back"
        } else {
            "W filters it"
        };
        let title = format!(
            "WORK ({})  {keys}",
            if asked.is_empty() { "7d" } else { asked }
        );
        let mut l = vec![crate::fit::clip_line(Line::styled(title, self.p.head()), w)];
        let Some(g) = &self.work else {
            l.push(Line::styled("  Reading the work...", self.p.dim()));
            return l;
        };
        // An epoch second is always in chrono's range, so the default never shows.
        let today = chrono::DateTime::from_timestamp(self.now(), 0)
            .unwrap_or_default()
            .with_timezone(&chrono::Local)
            .date_naive();
        let cap = if self.log.work {
            WORK_FOCUSED_ROWS
        } else {
            hub_core::layout::FOLD_ROWS
        };
        let day = today.format("%Y-%m-%d").to_string();
        let window = hub_core::worklog::Window::parse(asked, today);
        l.extend(logtab::work(
            g,
            &window,
            &self.work_table,
            cap,
            &day,
            self.p,
            w,
        ));
        l
    }

    /// Sessions: the strip, one row per session and the selected one's detail and the asks; the
    /// section marks where the detail starts when it is open.
    fn sessions_page(
        &self,
        b: Option<&Boards>,
        now: i64,
        w: usize,
    ) -> (Vec<Line<'static>>, Vec<(&'static str, usize)>) {
        let table = self.controls.lines(self.p, w);
        let mut l = vec![self.sessions_strip(w)];
        match b {
            None => {
                l.push(Line::styled("Reading the board files...", self.p.dim()));
                l.extend(table);
            }
            Some(b) => l.extend(fleet::page(&b.watch, table, self.p, now)),
        }
        // From the status line, two above, so an armed action's confirm stays on screen.
        let at = self.controls.open.then(|| {
            l.iter()
                .position(|x| crate::fit::plain(x).starts_with(crate::controls::DETAIL_HEAD))
        });
        let at = at.flatten().map(|at| (DETAIL, at.saturating_sub(2)));
        (l, at.into_iter().collect())
    }

    /// Log: the inner tab strip, then the shown inner tab's sections in layout order (Work, the
    /// day and its history, or a `FOLDS` section, a heading with its count when it is known and
    /// its rows); the section names are hub_core::layout's.
    pub(super) fn log_page(
        &self,
        b: &Boards,
        now: i64,
        w: usize,
    ) -> (Vec<Line<'static>>, Vec<(&'static str, usize)>) {
        let d = crate::pagedraw::Draw::plain(self.p, w);
        let mut l = vec![innertabs::strip(
            innertabs::of("log"),
            self.log_inner,
            &[],
            self.p,
            w,
        )];
        let mut at: Vec<(&'static str, usize)> = vec![];
        let shown = hub_core::layout::inner_tab(innertabs::of("log"), Some(self.log_inner));
        for name in shown.map_or(&[][..], |i| i.sections) {
            l.push(Line::raw(""));
            at.push((name, l.len()));
            match *name {
                "work" => l.extend(self.work_lines(w)),
                "day" => {
                    let base = l.len();
                    let grid = boards::merges_by_hour(
                        b.rec.as_ref().unwrap_or(&serde_json::Value::Null),
                        &chrono::Local,
                    );
                    let (lines, secs) = d.page(&hub_core::day::day(b.rec.as_ref(), &grid, now));
                    at.extend(secs.into_iter().skip(1).map(|(_, s)| ("", s + base)));
                    l.extend(lines);
                }
                "history" => l.push(crate::fit::clip_line(
                    Line::styled(
                        format!("HISTORY ({})  h lists the days", b.hist.len()),
                        self.p.head(),
                    ),
                    w,
                )),
                _ => l.extend(self.log_fold(name, b, now, w)),
            }
        }
        (l, at)
    }

    /// One of Log's `FOLDS` sections: its heading, with its count when it is known, and its rows.
    pub(super) fn log_fold(
        &self,
        name: &str,
        b: &Boards,
        now: i64,
        w: usize,
    ) -> Vec<Line<'static>> {
        let Some(&(_, _, title)) = FOLDS.iter().find(|f| f.0 == name) else {
            return vec![];
        };
        let count = match name {
            "actions" => self.actions.as_ref().map(|g| g.actions.len()),
            "changes" => Some(logtab::changes_count(&b.watch, self.log.noisy, now)),
            _ => None,
        };
        let count = count.map_or(String::new(), |n| format!(" ({n})"));
        let keys = match name {
            "actions" => "  Enter filters",
            _ => "",
        };
        let mut l = vec![crate::fit::clip_line(
            Line::styled(format!("{title}{count}{keys}"), self.p.head()),
            w,
        )];
        let reading = |what: &str| vec![Line::styled(format!("  Reading {what}..."), self.p.dim())];
        l.extend(match name {
            "actions" => match &self.actions {
                None => reading("the actions"),
                Some(g) => logtab::actions(g, &self.actions_table, self.p, now, w),
            },
            "changes" => logtab::changes(&b.watch, self.log.noisy, self.p, now, w),
            _ => vec![],
        });
        l
    }

    pub fn page_lines(&self, w: usize) -> Vec<Line<'static>> {
        self.body(w, None).0
    }

    /// The day list, its header then a row a day, the picked one highlighted.
    fn days_lines(&self, b: &Boards, w: usize) -> Vec<Line<'static>> {
        let d = crate::pagedraw::Draw::plain(self.p, w);
        let mut l = d.own_grid(&hub_core::day::days_table(&b.hist));
        if let Some(x) = l.get_mut(self.log.day_sel + 1) {
            x.style = self.p.sel();
        }
        l
    }

    /// Log's open day list: it keeps its header and scrolls its rows to keep the selection in
    /// view. False, with nothing drawn, when it is not open.
    fn draw_history(&mut self, f: &mut Frame, area: Rect) -> bool {
        if self.tab != Tab::Log || !self.log.days || self.boards.is_none() {
            return false;
        }
        let lines = self.page_lines(area.width as usize);
        let h = (area.height as usize).saturating_sub(1).max(1);
        let n = lines.len().saturating_sub(1);
        self.log.day_sel = self.log.day_sel.min(n.saturating_sub(1));
        if self.log.day_sel < self.scroll {
            self.scroll = self.log.day_sel;
        } else if self.log.day_sel >= self.scroll + h {
            self.scroll = self.log.day_sel + 1 - h;
        }
        let mut out: Vec<Line> = lines.iter().take(1).cloned().collect();
        out.extend(lines.into_iter().skip(1 + self.scroll).take(h));
        f.render_widget(Paragraph::new(out), area);
        true
    }

    pub(super) fn draw_schedules(&mut self, f: &mut Frame, area: Rect) {
        let Some(s) = &self.schedules else {
            f.render_widget(
                Paragraph::new(Line::styled("Reading schedules...", self.p.dim())),
                area,
            );
            return;
        };
        let (list, pane) = if self.sv.open {
            let [a, b] = Layout::vertical([Constraint::Percentage(50), Constraint::Percentage(50)])
                .areas(area);
            (a, Some(b))
        } else {
            (area, None)
        };
        let drawn = self.sv.drawn(s, self.p, list.width as usize, true);
        let h = (list.height as usize)
            .saturating_sub(drawn.top.len() + 1)
            .max(1);
        self.page = h;
        let mut lines = drawn.top;
        lines.extend(self.sv.table.window(drawn.list, h));
        f.render_widget(Paragraph::new(lines), list);
        if let Some(area) = pane.filter(|_| !drawn.detail.is_empty()) {
            let max = drawn.detail.len().saturating_sub(area.height as usize);
            self.sv.down = self.sv.down.min(max);
            let shown: Vec<Line> = drawn.detail.into_iter().skip(self.sv.down).collect();
            f.render_widget(Paragraph::new(shown), area);
        }
    }

    pub(super) fn draw_releases(&mut self, f: &mut Frame, area: Rect) {
        let Some(s) = &self.releases else {
            f.render_widget(
                Paragraph::new(Line::styled("Reading releases...", self.p.dim())),
                area,
            );
            return;
        };
        let (on, now) = (self.rv.on(), self.now());
        let w = area.width as usize;
        let flagged = releases::flagged(s);
        let strip = innertabs::strip(innertabs::of("releases"), on, &flagged, self.p, w);
        if on == "flags" {
            let lines = [vec![strip], releases::flags_page(self.p, w)].concat();
            f.render_widget(Paragraph::new(lines), area);
            return;
        }
        if on == "flow" {
            let b = self.builds.as_ref();
            let (lines, h) = releases_flow(&mut self.rv, b, s, strip, self.p, area, now);
            self.page = h;
            f.render_widget(Paragraph::new(lines), area);
            return;
        }
        // The strip, then the apps, the app's pane under them when it is open.
        let (list, pane) = if self.rv.open {
            let [a, b] = Layout::vertical([Constraint::Percentage(50), Constraint::Percentage(50)])
                .areas(area);
            (a, Some(b))
        } else {
            (area, None)
        };
        self.draw_release_apps(f, list, strip, now);
        let Some(area) = pane else { return };
        if let Some(lines) = self.release_pane_lines(area.width as usize, now) {
            let max = lines.len().saturating_sub(area.height as usize);
            self.rv.down = self.rv.down.min(max);
            let shown: Vec<Line> = lines.into_iter().skip(self.rv.down).collect();
            f.render_widget(Paragraph::new(shown), area);
        }
    }

    /// The strip, then the apps table (`h` rows under its header) in `list`.
    fn draw_release_apps(&mut self, f: &mut Frame, list: Rect, strip: Line<'static>, now: i64) {
        let Some(s) = &self.releases else { return };
        let w = list.width as usize;
        let mut lines = vec![strip];
        let [top, grid, under] = self
            .rv
            .apps(s, self.builds.as_ref(), self.p, (w, now, true));
        let h = (list.height as usize)
            .saturating_sub(lines.len() + top.len() + under.len() + 1)
            .max(1);
        self.page = h.saturating_sub(1).max(1);
        lines.extend(top);
        lines.extend(self.rv.table.window(grid, h));
        lines.extend(under);
        f.render_widget(Paragraph::new(lines), list);
    }

    /// The selected app's pane: its release page and version page when they are its own, then
    /// its detail. None when no app is selected.
    fn release_pane_lines(&self, w: usize, now: i64) -> Option<Vec<Line<'static>>> {
        let r = self
            .rv
            .shown(self.releases.as_ref()?)
            .get(self.rv.table.sel)
            .copied()?;
        let cl = self
            .rv
            .cl
            .read
            .as_ref()
            .filter(|_| self.rv.cl.project == r.project);
        let st = self
            .rv
            .st
            .read
            .as_ref()
            .filter(|_| self.rv.st.project == r.project);
        let mut lines = match hub_core::release_page::split(&self.rv.rel.project) {
            Some((app, _)) if app == r.project => {
                releases::release(&self.rv.rel.project, self.rv.rel.read.as_ref(), self.p, w)
            }
            _ => Vec::new(),
        };
        if let Some((project, _)) = hub_core::release_page::split(&self.rv.ver.project) {
            if project == r.owner() {
                let mut ver =
                    releases::version(&self.rv.ver.project, self.rv.ver.read.as_ref(), self.p, w);
                ver.append(&mut lines);
                lines = ver;
            }
        }
        lines.extend(releases::detail(r, self.rv.others, self.p, now, w, cl, st));
        Some(lines)
    }

    /// Infra's runs table (`runs`) under its `title`, with the opened run's detail and log in a
    /// pane under it.
    pub(super) fn draw_runs(&mut self, f: &mut Frame, area: Rect, title: &str) {
        let now = self.now();
        let v = &mut self.ci;
        let b = self.builds.as_ref();
        let Some(b) = b else {
            f.render_widget(
                Paragraph::new(Line::styled("Reading runs...", self.p.dim())),
                area,
            );
            return;
        };
        let pane = v.log.is_some();
        let (list, pane) = if pane {
            let [a, b] = Layout::vertical([Constraint::Percentage(50), Constraint::Percentage(50)])
                .areas(area);
            (a, Some(b))
        } else {
            (area, None)
        };
        let w = list.width as usize;
        let page = v.drawn(title, b, self.p, w, true, now);
        let (head, table) = (page.top, page.list);
        let h = (list.height as usize).saturating_sub(head.len() + 1).max(1);
        self.page = h.saturating_sub(1).max(1);
        let mut lines = head;
        lines.extend(v.table.window(table, h));
        f.render_widget(Paragraph::new(lines), list);
        let Some(area) = pane else { return };
        let (w, h) = (area.width as usize, area.height as usize);
        // The run's detail on top, as tall as it is up to all but the log's few lines.
        let mut rest = area;
        if let Some(d) = &mut v.detail {
            let lines = bv::detail_pane(d, b, self.p, w, h.saturating_sub(BUILD_LOG_MIN));
            let [top, bottom] =
                Layout::vertical([Constraint::Length(lines.len() as u16), Constraint::Min(0)])
                    .areas(area);
            f.render_widget(Paragraph::new(lines), top);
            rest = bottom;
        }
        if let Some(l) = &mut v.log {
            let lines = log_lines(l, rest.width as usize, rest.height as usize, self.p);
            f.render_widget(Paragraph::new(lines), rest);
        }
    }

    pub(super) fn draw_proposals(&mut self, f: &mut Frame, area: Rect) {
        let rows = open_rows(&self.proposals);
        let w = area.width as usize;
        let mut lines = self.prv.status(rows, self.p);
        let record = if self.prv.detail {
            self.prv.record(rows, self.p, w)
        } else {
            vec![]
        };
        let table = self.prv.lines(rows, self.p, self.now(), w);
        let h = (area.height as usize)
            .saturating_sub(lines.len() + 1 + record.len())
            .max(1);
        self.page = h;
        lines.extend(self.prv.table.window(table, h));
        lines.extend(record);
        f.render_widget(Paragraph::new(lines), area);
    }

    pub(super) fn draw_jobs(&mut self, f: &mut Frame, area: Rect) {
        let Some(js) = &self.jobs else {
            f.render_widget(
                Paragraph::new(Line::styled("Reading jobs...", self.p.dim())),
                area,
            );
            return;
        };
        let (list, log) = if self.jv.log.is_some() {
            let [a, b] = Layout::vertical([Constraint::Percentage(50), Constraint::Percentage(50)])
                .areas(area);
            (a, Some(b))
        } else {
            (area, None)
        };
        let page = self.jv.drawn(js, self.p, list.width as usize, true);
        let h = (list.height as usize)
            .saturating_sub(page.top.len() + 1)
            .max(1);
        self.page = h;
        let mut lines = page.top;
        lines.extend(self.jv.table.window(page.list, h));
        f.render_widget(Paragraph::new(lines), list);
        if let (Some(area), Some(l)) = (log, &mut self.jv.log) {
            let lines = log_lines(l, area.width as usize, area.height as usize, self.p);
            f.render_widget(Paragraph::new(lines), area);
        }
    }
}

/// Releases' Timeline inner tab: the strip, then the lanes under it, scrolled by `flow_down`; with the
/// page height the keys step by.
fn releases_flow(
    rv: &mut ReleasesView,
    builds: Option<&Builds>,
    s: &Releases,
    strip: Line<'static>,
    p: Palette,
    area: Rect,
    now: i64,
) -> (Vec<Line<'static>>, usize) {
    let mut lines = vec![strip];
    match builds {
        None => lines.push(Line::styled("Reading runs...", p.dim())),
        Some(b) => {
            let flow = rv.flow(b, s, now);
            lines.extend(releases::flow_page(flow, p, now, area.width as usize));
        }
    }
    let h = (area.height as usize).saturating_sub(1).max(1);
    rv.flow_down = rv.flow_down.min(lines.len().saturating_sub(h + 1));
    // The strip stays; the lines under it scroll.
    let rest = lines.split_off(1).into_iter().skip(rv.flow_down);
    lines.extend(rest);
    (lines, h)
}
