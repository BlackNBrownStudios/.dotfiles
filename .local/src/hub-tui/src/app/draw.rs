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
        // One project's rows get the selected row in full underneath, under a rule, in at
        // most a third of the window; a short window keeps every line for the rows.
        let preview = self.preview(body.width as usize);
        let body = match preview {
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
        };
        self.page = body.height.saturating_sub(2) as usize;
        if self.tab == Tab::Infra && self.infra_open == Some(Opened::Jobs) {
            self.draw_jobs(f, body);
        } else if self.tab == Tab::Infra && self.infra_open == Some(Opened::Runs) {
            self.draw_runs(f, body, "Runs");
        } else if self.tab == Tab::Schedules {
            self.draw_schedules(f, body);
        } else if self.tab == Tab::Stack {
            self.draw_stack(f, body);
        } else if self.tab == Tab::Releases {
            self.draw_releases(f, body);
        } else if self.tab == Tab::Home && self.prv.open {
            self.draw_proposals(f, body);
        } else if self.tab == Tab::Log && self.log_days && self.boards.is_some() {
            self.draw_history(f, body);
        } else {
            let (lines, sections) = self.body(
                body.width as usize,
                Some((self.scroll, body.height as usize)),
            );
            // Clamped first, so a jump to the end (G) is the last page before the selection is
            // kept in view on it.
            let max = lines.len().saturating_sub(body.height as usize);
            self.scroll = self.scroll.min(max);
            // The Projects and Flow tabs' one section is the selected card or row, kept in view.
            if let (Tab::Projects | Tab::Flow, Some(&(_, at))) = (self.tab, sections.first()) {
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
        f.render_widget(
            Paragraph::new(Line::styled(self.hints(), self.p.dim())),
            foot,
        );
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
        let now = jobs::now();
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

    /// The Projects tab's hint line: the focused inner tab's keys, else the open project's.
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
        _ if self.pv.sfocus && !self.pv.open => format!(
            "<- -> inner tabs  Esc back  r refresh  {tabs} tabs  q quit"
        ),
        _ if self.pv.lfocus && !self.pv.open => format!(
            "<- -> inner tabs  j/k pick  Enter the project's Stage  t other table  / search  f chip  s sort  S flip  x clear  Esc back  r refresh  {tabs} tabs  q quit"
        ),
        _ if self.pv.cfocus && !self.pv.open => format!(
            "<- -> inner tabs  j/k pick  Enter open the product's page  / search  f chip  s sort  S flip  x clear  Esc back  r refresh  {tabs} tabs  q quit"
        ),
        _ if self.pv.dfocus && !self.pv.open => format!(
            "<- -> inner tabs  j/k pick  Enter open the epic's project  / search  f chip  s sort  S flip  x clear  d/Esc back to projects  r refresh  {tabs} tabs  q quit"
        ),
        _ if self.pv.open && !self.pv.rows_shown(&self.tv) => format!(
            "<- -> inner tabs  {}r refresh  {tabs} tabs  q quit",
            match self.pv.inner {
                "overview" => "j/k pick a system  Enter its epics  F lists Needs you  Esc back  ",
                "deliverables" => "j/k pick  Enter the epic's rows  / search  f chip  s sort  S flip  x clear  Esc clear, back  ",
                "departments" => "[ ] pick a department  j/k scroll  Esc back  ",
                _ => "j/k scroll  Esc back  ",
            }
        ),
        _ if self.pv.open => format!(
            "<- -> inner tabs  j/k pick  / search  f chip  c sort  S flip  a add  s start  d done  D unverified  x drop  X dup  m move  e edit  t/T tag  +/- release  o open  Esc clear, back  r refresh  {tabs} tabs  q quit"
        ),
        _ => format!(
            "<- -> inner tabs  j/k pick  Enter open  a board  d deliverables  / search  f chip  s sort  S flip  x clear  P focus  I intake  r refresh  {tabs} tabs  q quit"
        ),
        }
    }

    /// Home's keys: a query being typed, the proposals' record open, or the page's own.
    /// The root pages' keys; `o` opens Grafana on the Overview and Agents, which draw vitals.
    fn root_hint(&self, tabs: &str) -> String {
        let grafana = if self.tab == Tab::Ops {
            ""
        } else {
            "o Grafana  "
        };
        format!("j/k scroll  r refresh  {grafana}{tabs} tabs  q quit")
    }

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

    pub(super) fn hints(&self) -> String {
        let tabs = "0-9";
        let runs = self.infra_open == Some(Opened::Runs);
        match self.tab {
            Tab::Alerts if self.av.table.typing.is_some() => QUERY_HINT.into(),
            Tab::Alerts if self.av.on() == "firing" => format!(
                "<-/-> view  j/k move  Enter open  o fix PR  i its item  w ok watches  / query  f state  s sort  S asc/desc  x clear  r refresh  {tabs} tabs  q quit"
            ),
            Tab::Alerts => format!(
                "<-/-> view  j/k PgUp/PgDn scroll  w ok watches  r refresh  {tabs} tabs  q quit"
            ),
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
                if (self.log_actions && self.actions_table.typing.is_some())
                    || (self.log_work && self.work_table.typing.is_some()) =>
            {
                QUERY_HINT.into()
            }
            Tab::Log if self.log_work => format!(
                "/ query  f state  s sort  S asc/desc  x clear  d window  Esc back  j/k PgUp/PgDn ^d/^u scroll  {tabs} tabs  q quit"
            ),
            Tab::Log if self.log_actions => format!(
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
            Tab::Settings if self.stt.typing(self.on.settings) => QUERY_HINT.into(),
            Tab::Settings if crate::settingstab::Tables::has(self.on.settings) => format!(
                "<-/-> part  / query  f state  s sort  S asc/desc  x clear  j/k PgUp/PgDn scroll  r refresh  {tabs}/Tab pages  q quit"
            ),
            Tab::Settings => format!("<-/-> part  j/k PgUp/PgDn scroll  r refresh  {tabs}/Tab pages  q quit"),
            Tab::Stack if self.stv.typing() => QUERY_HINT.into(),
            Tab::Stack if self.stv.open => {
                "Esc close  J/K scroll pane  j/k move  <-/-> view  q quit".into()
            }
            Tab::Stack => format!(
                "<-/-> view  Enter open  / query  f state  s sort  S asc/desc  x clear  r refresh  {tabs}/Tab pages  q quit"
            ),
            Tab::Schedules if self.sv.table.typing.is_some() => QUERY_HINT.into(),
            Tab::Schedules if self.sv.open => {
                "Esc close  J/K scroll pane  j/k move  o open newest run  q quit".into()
            }
            Tab::Schedules => format!(
                "Enter open  / query  f state  s sort  S asc/desc  x clear  o open newest run  r refresh  {tabs} tabs  q quit"
            ),
            Tab::Sessions if self.sessions_inner == "runners" && self.fleet_table.typing.is_some() => {
                "type a query (kind:lead state:failed -who:x), Enter applies, Esc drops it".into()
            }
            Tab::Sessions if self.sessions_inner == "runners" && self.fleet_page.is_some() => format!(
                "[ ] runner  Esc all runners  j/k PgUp/PgDn scroll  r refresh  {tabs}/Tab pages  q quit"
            ),
            Tab::Sessions if self.sessions_inner == "runners" => format!(
                "<-/-> view  j/k pick  Enter open  / query  f state  s/S sort  x clear  PgUp/PgDn scroll  r refresh  {tabs}/Tab pages  q quit"
            ),
            Tab::Sessions if self.sessions_inner == "shepherd" => format!(
                "<-/-> view  j/k PgUp/PgDn scroll  r refresh  {tabs} tabs  q quit"
            ),
            Tab::Sessions if self.controls.table.typing.is_some() => {
                "type a query (word, key:value, -key:value), Enter applies, Esc clears".into()
            }
            Tab::Sessions if self.controls.starting.is_some() => "y/Enter yes  n/Esc no".into(),
            Tab::Sessions if self.controls.confirm.is_some() => {
                "y/Enter yes  n/Esc no  Left/Right account (move)".into()
            }
            Tab::Sessions => format!(
                "<-/-> view  j/k pick  Enter detail  / query  f state  s sort  S asc/desc  Esc clear  i p u m x c a act  T start timer  PgUp/PgDn scroll  r refresh  {tabs} tabs  q quit"
            ),
            Tab::Costs if self.cv.typing.is_some() => QUERY_HINT.into(),
            Tab::Costs => format!(
                "<-/-> view  b/B cut  w window  / query  s sort  S asc/desc  K keys  y spend  g cut  V open group  v row  , / . day  u tokens  U day/7d  l langfuse  e sections  t/T sort them  x clear  o Grafana  j/k PgUp/PgDn scroll  r refresh  {tabs} tabs  q quit"
            ),
            Tab::Reports => format!("<-/-> Today/Archive  j/k scroll  r refresh  {tabs} tabs  q quit"),
            Tab::Daily if self.daily_outbox => {
                "Enter edit in $EDITOR  o/Esc the note  j/k PgUp/PgDn ^d/^u scroll  r refresh  Tab pages  q quit".into()
            }
            Tab::Daily => format!(
                "[ ] day  {}o outbox  j/k PgUp/PgDn ^d/^u scroll  r refresh  Tab pages  q quit",
                if self.focus_day.is_some() { "t today  " } else { "" }
            ),
            Tab::Log if self.log_days => {
                format!("j/k pick a day  Enter open it  Esc back  {tabs} tabs  q quit")
            }
            // Each inner tab's own keys only where they act: the day's on Day, a table's on
            // Work and Actions, the verdict filter on Judges.
            Tab::Log => format!(
                "<-/-> view  {}h days  {}W work  A actions  a c s v w f go to  {}n/N section  j/k PgUp/PgDn ^d/^u scroll  r refresh  {tabs} tabs  q quit",
                match (self.log_shows("day"), self.day.is_some()) {
                    (true, true) => "[ ] day  t today  ",
                    (true, false) => "[ ] day  ",
                    _ => "",
                },
                if self.log_shows("work") || self.log_shows("actions") { "Enter table  " } else { "" },
                if self.log_shows("verdicts") { "V verdict filter  " } else { "" },
            ),
            Tab::Flow if self.qv.menu.is_some() => crate::actmenu::HINT.into(),
            Tab::Flow if self.qv.table.typing.is_some() => QUERY_HINT.into(),
            Tab::Flow if self.qv.detail => format!(
                "j/k another row  l link, Enter opens it  a actions  c cancel  +/- priority  Esc close  o Grafana  r refresh  {tabs} tabs  q quit"
            ),
            Tab::Flow => format!(
                "j/k PgUp/PgDn ^d/^u pick  Enter detail  [ ] entry  {{ }} problem  H stage hold  / f s S x table  a actions  c cancel  +/- priority  C candidates  p promote  I inbox  m approve  ? legend  o Grafana  r refresh  {tabs} tabs  q quit"
            ),
            Tab::Projects | Tab::Tasks => self.projects_hint(),
            Tab::Overview | Tab::Agents | Tab::Ops => self.root_hint(tabs),
            Tab::Home => self.home_hint(tabs),
        }
    }

    /// The selected row in full, when one project's rows (or All) are open on Projects.
    pub(super) fn preview(&self, w: usize) -> Option<Vec<Line<'static>>> {
        if self.tab != Tab::Projects || !self.pv.open || !self.pv.rows_shown(&self.tv) {
            return None;
        }
        let Some(Ok(f)) = &self.tasks else {
            return None;
        };
        self.tv.selected(f).map(|r| tasktab::preview(r, self.p, w))
    }

    /// Infra's Jobs section: the jobs line and the first rows; Enter opens the whole table.
    pub(super) fn jobs_section(&self, w: usize) -> Vec<Line<'static>> {
        let mut out = vec![Line::styled("JOBS", self.p.head())];
        let Some(js) = &self.jobs else {
            out.push(Line::styled("Reading jobs...", self.p.dim()));
            return out;
        };
        out.extend(self.jv.status(js, self.p));
        let table = self.jv.table(js, self.p, w, false);
        let rows = table.len().saturating_sub(1);
        out.extend(table.into_iter().take(1 + JOBS_SHOWN));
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
        let now = jobs::now();
        let mut out = self.ci.status("RUNS", b, self.p, now);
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
        let now = jobs::now();
        let (lines, sections) = match (self.tab, &self.boards, &self.infra) {
            // What needs you; the machinery is Infra's.
            (Tab::Overview | Tab::Agents | Tab::Ops, _, i) => self.root_page(i.as_ref(), w),
            (Tab::Home, _, i) => self.home_page(i.as_ref(), now, w),
            (Tab::Projects, ..) if !self.pv.open => self.projects_page(w),
            // One project's card stays on top of its rows; Board has the tab's strip. Only
            // Rows reads the board, so the other inner tabs draw while it is read or failed.
            (Tab::Projects, ..) => self.project_open_page(w),
            (Tab::Flow, ..) => self.queue_page(now, w, win),
            // Runners: the runners' table, or one runner's page, under the strip.
            (Tab::Sessions, ..) if self.sessions_inner == "runners" => {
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
            (Tab::Sessions, ..) if self.sessions_inner == "shepherd" => {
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
            // One row per session (its controls, stage and ETA), the selected one's detail and
            // the asks, under the strip; the changes, the forecast and the ranked sessions are
            // Log's.
            (Tab::Sessions, b, _) => self.sessions_page(b.as_ref(), now, w),
            _ => self.reads_body(now, w),
        };
        (lines, sections)
    }

    /// "Reading <what>..." as a page with no sections, while the read it waits for is out.
    fn reading(&self, what: &str) -> (Vec<Line<'static>>, Vec<(&'static str, usize)>) {
        (
            vec![Line::styled(format!("Reading {what}..."), self.p.dim())],
            vec![],
        )
    }

    /// Home: the cards, the night shift and the open proposals on one page.
    /// The Overview, or the Agents or Ops root: that site's cards (`overviewtab::site_page`).
    fn root_page(
        &self,
        i: Option<&Infra>,
        w: usize,
    ) -> (Vec<Line<'static>>, Vec<(&'static str, usize)>) {
        let cards = self.widget_cards();
        match self.tab {
            Tab::Agents => crate::overviewtab::site_page("agents", i, cards, self.p, w),
            Tab::Ops => crate::overviewtab::site_page("ops", i, cards, self.p, w),
            _ => (crate::overviewtab::page(i, cards, self.p, w), vec![]),
        }
    }

    fn home_page(
        &self,
        i: Option<&Infra>,
        now: i64,
        w: usize,
    ) -> (Vec<Line<'static>>, Vec<(&'static str, usize)>) {
        let mut home = self.home_build();
        match &self.proposals {
            Some(open) => home.set_proposals(open),
            None => home.proposals_unread = true,
        }
        let night = hometab::NightView {
            night: self.night.as_ref(),
            fixes: &self.fixes,
        };
        // Only the work site's cards; the rest are the Overview's (`cards::site`).
        let grid = hub_core::cards::site(&self.home_cards(&home, i), "work");
        let chain = self
            .queue
            .as_ref()
            .map(|q| hub_core::chain::Chain::strip(&self.rail(q, now), &self.line.stages, q, now));
        let l = hometab::page(
            &home,
            (chain.as_ref(), &grid),
            &self.hv,
            &night,
            self.p,
            now,
            w,
        );
        (l, vec![])
    }

    /// Projects with no project open: every project's card.
    fn projects_page(&self, w: usize) -> (Vec<Line<'static>>, Vec<(&'static str, usize)>) {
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

    /// Projects with one open: its card (or the tab's strip for all), then the board's rows.
    fn project_open_page(&self, w: usize) -> (Vec<Line<'static>>, Vec<(&'static str, usize)>) {
        let mut l = vec![];
        if self.tv.project.is_none() {
            l.push(projtab::top_strip(
                self.feed(),
                self.deliverables.as_ref(),
                self.coverage.as_ref(),
                self.ladder.as_ref(),
                "all",
                self.p,
                w,
            ));
            l.push(Line::raw(""));
        }
        if let Some((profile, name)) = &self.tv.project {
            let cards = self.cards().cards;
            if let Some(c) = cards
                .iter()
                .find(|c| c.profile == *profile && c.name == *name)
            {
                let pg = self.proj_page.as_ref().filter(|pg| pg.project == c.name);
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
                let (l, at) = queuetab::page(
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
                (l, at.map(|a| ("", a)).into_iter().collect())
            }
        }
    }

    /// `body` for the tabs after Sessions, in its order; Infra's arms last take every tab not
    /// named before them.
    fn reads_body(&self, now: i64, w: usize) -> (Vec<Line<'static>>, Vec<(&'static str, usize)>) {
        match (self.tab, &self.boards, &self.infra) {
            // Every operator-tunable value and where it came from (settingstab.rs, the same read
            // agent-web draws).
            (Tab::Settings, ..) => (
                crate::settingstab::lines(
                    self.polls.settings.data.as_ref(),
                    self.on.settings,
                    &self.stt,
                    self.p,
                    w,
                ),
                vec![],
            ),
            // Every dollar, cut eight ways (coststab.rs, the same board agent-web draws).
            (Tab::Costs, ..) => match &self.costs {
                None => self.reading("the costs"),
                Some(c) => self.cv.lines(c, self.p, now, w),
            },
            // Daily's outbox view: the outbox and today's intake steps (outboxtab.rs); Enter
            // edits the file.
            (Tab::Daily, ..) if self.daily_outbox => (
                outboxtab::lines(self.outbox.as_ref(), self.outbox_said.as_ref(), self.p, w),
                vec![],
            ),
            (Tab::Reports, ..) => (
                reportstab::lines(self.reports.as_ref(), self.on.reports, self.p, w),
                vec![],
            ),
            // The daily note's Focus lanes, read-only (focustab.rs).
            (Tab::Daily, ..) => match &self.focus {
                None => self.reading("the daily note"),
                Some(Err(e)) => (vec![Line::styled(e.clone(), self.p.warn())], vec![]),
                Some(Ok(v)) => (focustab::page(v, self.p, w), vec![]),
            },
            (Tab::Log, None, _) => self.reading("the board files"),
            (Tab::Log, Some(b), _) if self.log_days => {
                (day::history(&b.hist, self.hist_sel, self.p, w), vec![])
            }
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
        let keys = if self.log_work {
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
        let today = chrono::Local::now().date_naive();
        let cap = if self.log_work {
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
        let table = self.controls.lines(self.p, now, w);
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
        let head = |t: String| crate::fit::clip_line(Line::styled(t, self.p.head()), w);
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
                    let pg = day::today(b.rec.as_ref(), self.p, now, w);
                    at.extend(
                        pg.sections
                            .into_iter()
                            .filter(|s| *s > 0)
                            .map(|s| ("", s + base)),
                    );
                    l.extend(pg.lines);
                }
                "history" => l.push(head(format!(
                    "HISTORY ({})  h lists the days",
                    b.hist.len()
                ))),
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
            "changes" => Some(b.watch.transitions.len()),
            "rundowns" => Some(b.rundowns_total),
            "ranked" => match &self.ranked {
                Some(Ok(r)) => Some(r.len()),
                _ => None,
            },
            _ => None,
        };
        let count = count.map_or(String::new(), |n| format!(" ({n})"));
        let keys = match name {
            "actions" => "  Enter filters",
            "verdicts" => "  V filters",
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
            "changes" => fleet::changes(&b.watch, self.p, now, w),
            "intake" => logtab::intake_note(self.p, w),
            "rundowns" => logtab::rundowns(&b.rundowns, b.rundowns_total, self.p, w),
            "verdicts" => match &self.fleet {
                None => reading("the fleet"),
                Some(f) => fleettab::verdicts(f, ASK_FILTERS[self.ask_filter], self.p, now, w),
            },
            "forecast" => match &self.forecast {
                None => reading("fleet-bench forecast"),
                Some(f) => forecast::page(f, self.p, now, w),
            },
            _ => self.ranked_lines(w),
        });
        l
    }

    pub fn page_lines(&self, w: usize) -> Vec<Line<'static>> {
        self.body(w, None).0
    }

    /// The day list keeps its header and scrolls its rows to keep the selection in view.
    pub(super) fn draw_history(&mut self, f: &mut Frame, area: Rect) {
        let lines = self.page_lines(area.width as usize);
        let h = (area.height as usize).saturating_sub(1).max(1);
        let n = lines.len().saturating_sub(1);
        self.hist_sel = self.hist_sel.min(n.saturating_sub(1));
        if self.hist_sel < self.scroll {
            self.scroll = self.hist_sel;
        } else if self.hist_sel >= self.scroll + h {
            self.scroll = self.hist_sel + 1 - h;
        }
        let mut out: Vec<Line> = lines.iter().take(1).cloned().collect();
        out.extend(lines.into_iter().skip(1 + self.scroll).take(h));
        f.render_widget(Paragraph::new(out), area);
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
        let status = self.sv.status(s, self.p);
        let table = self.sv.table(s, self.p, list.width as usize, true);
        let h = (list.height as usize)
            .saturating_sub(status.len() + 1)
            .max(1);
        self.page = h;
        let mut lines = status;
        lines.extend(self.sv.table.window(table, h));
        f.render_widget(Paragraph::new(lines), list);
        let row = self.sv.shown(s).get(self.sv.table.sel).copied();
        if let (Some(area), Some(r)) = (pane, row) {
            let lines = schedules::detail(r, self.p, s.at, area.width as usize);
            let max = lines.len().saturating_sub(area.height as usize);
            self.sv.down = self.sv.down.min(max);
            let shown: Vec<Line> = lines.into_iter().skip(self.sv.down).collect();
            f.render_widget(Paragraph::new(shown), area);
        }
    }

    /// The strip, the open inner tab's status and table, and the selected row's pane under it
    /// when open (stacktab.rs; agent-web's Stack draws the same read).
    pub(super) fn draw_stack(&mut self, f: &mut Frame, area: Rect) {
        let w = area.width as usize;
        let mut lines = vec![self.stv.strip(self.polls.stack.data.as_ref(), self.p, w)];
        let Some(s) = &self.polls.stack.data else {
            lines.push(Line::styled("Reading the stack...", self.p.dim()));
            f.render_widget(Paragraph::new(lines), area);
            return;
        };
        let (list, pane) = if self.stv.open {
            let [a, b] = Layout::vertical([Constraint::Percentage(60), Constraint::Percentage(40)])
                .areas(area);
            (a, Some(b))
        } else {
            (area, None)
        };
        let (status, table) = self.stv.page(s, self.p, w);
        lines.extend(status);
        let h = (list.height as usize)
            .saturating_sub(lines.len() + 1)
            .max(1);
        self.page = h;
        lines.extend(self.stv.table().window(table, h));
        f.render_widget(Paragraph::new(lines), list);
        if let Some(area) = pane {
            let mut l = vec![Line::styled("-".repeat(area.width as usize), self.p.dim())];
            l.extend(self.stv.detail(s, self.p, area.width as usize));
            let max = l.len().saturating_sub(area.height as usize);
            self.stv.down = self.stv.down.min(max);
            let shown: Vec<Line> = l.into_iter().skip(self.stv.down).collect();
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
        let on = self.rv.on();
        let w = area.width as usize;
        let flagged = releases::flagged(s);
        let strip = innertabs::strip(innertabs::of("releases"), on, &flagged, self.p, w);
        if on == "flags" {
            let lines = releases::flags_page(strip, self.p, w);
            f.render_widget(Paragraph::new(lines), area);
            return;
        }
        if on == "flow" {
            let (lines, h) =
                releases_flow(&mut self.rv, self.builds.as_ref(), s, strip, self.p, area);
            self.page = h;
            f.render_widget(Paragraph::new(lines), area);
            return;
        }
        // The strip, then the apps, with the app's pane under them when it is open.
        let (list, pane) = if self.rv.open {
            let [a, b] = Layout::vertical([Constraint::Percentage(50), Constraint::Percentage(50)])
                .areas(area);
            (a, Some(b))
        } else {
            (area, None)
        };
        let now = jobs::now();
        let mut lines = vec![strip];
        let head = self.rv.status(s, self.p, now);
        let table = self.rv.table(s, self.p, w, true);
        // The rows under the table's header line.
        let h = (list.height as usize)
            .saturating_sub(lines.len() + head.len() + 2)
            .max(1);
        self.page = h.saturating_sub(1).max(1);
        lines.extend(head);
        lines.extend(self.rv.table.window(table, h));
        lines.push(releases::footer(self.builds.as_ref(), self.p));
        f.render_widget(Paragraph::new(lines), list);
        let Some(area) = pane else { return };
        if let Some(r) = self.rv.shown(s).get(self.rv.table.sel).copied() {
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
                Some((app, _)) if app == r.project => releases::release(
                    &self.rv.rel.project,
                    self.rv.rel.read.as_ref(),
                    self.p,
                    area.width as usize,
                ),
                _ => Vec::new(),
            };
            if let Some((project, _)) = hub_core::release_page::split(&self.rv.ver.project) {
                if project == r.owner() {
                    let mut ver = releases::version(
                        &self.rv.ver.project,
                        self.rv.ver.read.as_ref(),
                        self.p,
                        area.width as usize,
                    );
                    ver.append(&mut lines);
                    lines = ver;
                }
            }
            lines.extend(releases::detail(
                r,
                self.rv.others,
                self.p,
                now,
                area.width as usize,
                cl,
                st,
            ));
            let max = lines.len().saturating_sub(area.height as usize);
            self.rv.down = self.rv.down.min(max);
            let shown: Vec<Line> = lines.into_iter().skip(self.rv.down).collect();
            f.render_widget(Paragraph::new(shown), area);
        }
    }

    /// Infra's runs table (`runs`) under its `title`, with the opened run's detail and log in a
    /// pane under it.
    pub(super) fn draw_runs(&mut self, f: &mut Frame, area: Rect, title: &str) {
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
        let now = jobs::now();
        let w = list.width as usize;
        let head = v.status(title, b, self.p, now);
        let table = v.table(b, self.p, w, true, now);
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
            let lines = bv::detail_pane(d, self.p, w, h.saturating_sub(BUILD_LOG_MIN));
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
        let table = self.prv.lines(rows, self.p, jobs::now(), w);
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
        let status = self.jv.status(js, self.p);
        let table = self.jv.table(js, self.p, list.width as usize, true);
        let head = status.len() + 1;
        let h = (list.height as usize).saturating_sub(head).max(1);
        self.page = h;
        let mut lines = status;
        lines.extend(self.jv.table.window(table, h));
        f.render_widget(Paragraph::new(lines), list);
        if let (Some(area), Some(l)) = (log, &mut self.jv.log) {
            let lines = log_lines(l, area.width as usize, area.height as usize, self.p);
            f.render_widget(Paragraph::new(lines), area);
        }
    }
}

/// Releases' Flow inner tab: the strip, then the lanes under it, scrolled by `flow_down`; with the
/// page height the keys step by.
fn releases_flow(
    rv: &mut ReleasesView,
    builds: Option<&Builds>,
    s: &Releases,
    strip: Line<'static>,
    p: Palette,
    area: Rect,
) -> (Vec<Line<'static>>, usize) {
    let mut lines = vec![strip];
    match builds {
        None => lines.push(Line::styled("Reading runs...", p.dim())),
        Some(b) => {
            let now = jobs::now();
            let flow = rv.flow(b, s, now);
            lines.extend(releases::flow_lines(&flow, p, now, area.width as usize));
        }
    }
    let h = (area.height as usize).saturating_sub(1).max(1);
    rv.flow_down = rv.flow_down.min(lines.len().saturating_sub(h + 1));
    // The strip stays; the lines under it scroll.
    let rest = lines.split_off(1).into_iter().skip(rv.flow_down);
    lines.extend(rest);
    (lines, h)
}
