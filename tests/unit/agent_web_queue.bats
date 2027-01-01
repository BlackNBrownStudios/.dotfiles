#!/usr/bin/env bats
# agent-web's Queue, answer, Home and Projects cards, the Daily tab, the Log's hour chart and project groups, the Sessions list and its conversation, the Sessions Runners rows, Infra's Red fixes and the shared table on Infra's Jobs, the Schedules tab, the Costs tab and the tab skeleton they share (tblTab)
# are drawn by the real scripts, so they are tested against them (tests/agent-web/{queue,waiting,home,overview,projects,focus,log,intake,triage,sessions,convo,fleet,alerts,infra,ci,jobs,work,schedules,releases,costs,settings,table,select,heads,look,readers,links,drawn,query,tabs-infra,tabs-ops,tabs-status,tabs-log,tabs-app,text,kit,sites,mutate,busy}.test.mjs); skips where node is absent.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  command -v node >/dev/null 2>&1 || skip "node not installed"
}

@test "agent-web queue.js: node unit tests pass" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/queue.test.mjs"
  assert_success
}

@test "agent-web waiting.js: node unit tests pass" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/waiting.test.mjs"
  assert_success
}

@test "agent-web home.js: node unit tests pass" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/home.test.mjs"
  assert_success
}

@test "agent-web opening.js: node unit tests pass" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/overview.test.mjs"
  assert_success
}

@test "agent-web projects.js: node unit tests pass" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/projects.test.mjs"
  assert_success
}

@test "agent-web focus.js: node unit tests pass" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/focus.test.mjs"
  assert_success
}

@test "agent-web outbox.js: node unit tests pass" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/outbox.test.mjs"
  assert_success
}

@test "agent-web log.js: node unit tests pass" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/log.test.mjs"
  assert_success
}

@test "agent-web Sessions list (app.js, watch.js, shepherd.js): node unit tests pass" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/sessions.test.mjs"
  assert_success
}

@test "agent-web fleet.js runner rows: node unit tests pass" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/fleet.test.mjs"
  assert_success
}

@test "agent-web infra.js the Infra tab: node unit tests pass" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/infra.test.mjs"
  assert_success
}

@test "agent-web alerts.js the Alerts tab: node unit tests pass" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/alerts.test.mjs"
  assert_success
}

@test "agent-web table.js on Infra's Jobs: node unit tests pass" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/jobs.test.mjs"
  assert_success
}

@test "agent-web Log Actions table: node unit tests pass" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/actions.test.mjs"
  assert_success
}

@test "agent-web Flow intake trace: node unit tests pass" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/intake.test.mjs"
  assert_success
}

@test "agent-web triage.js the inbox panel on Flow: node unit tests pass" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/triage.test.mjs"
  assert_success
}

@test "agent-web releases.js the Releases tab: node unit tests pass" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/releases.test.mjs"
  assert_success
}

@test "agent-web schedules.js the Schedules tab: node unit tests pass" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/schedules.test.mjs"
  assert_success
}

@test "agent-web reports.js the Reports tab: node unit tests pass" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/reports.test.mjs"
  assert_success
}

@test "agent-web costs.js: node unit tests pass" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/costs.test.mjs"
  assert_success
}

@test "agent-web ui.js paint: folds recorded on toggle, unchanged html skipped, a select in use holds: node unit tests pass" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/paint.test.mjs"
  assert_success
}

@test "agent-web settings.js: node unit tests pass" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/settings.test.mjs"
  assert_success
}

@test "agent-web convo.js: node unit tests pass" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/convo.test.mjs"
  assert_success
}

@test "agent-web table.js tblTab, the skeleton every shared-table tab draws with: node unit tests pass" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/table.test.mjs"
  assert_success
}

@test "agent-web select.js, row selection with a subtotal on the shared table: node unit tests pass" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/select.test.mjs"
  assert_success
}

@test "agent-web section heads: every head is secHead, its title and count" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/heads.test.mjs"
  assert_success
}

@test "agent-web look: no shadow, stripe, stray uppercase, px font, literal colour or stray radius" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/look.test.mjs"
  assert_success
}

@test "agent-web readers: agent-web/src reads no store itself, only the allowlisted plumbing and phases" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/readers.test.mjs"
  assert_success
}

@test "agent-web links: static/*.js builds no record link by hand beyond the allowlist" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/links.test.mjs"
  assert_success
}

@test "agent-web app.js, the live line by the header dot: node unit tests pass" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/conn.test.mjs"
  assert_success
}

@test "agent-web app.js navigation and the sidebar that lists tabs only: node unit tests pass" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/nav.test.mjs"
  assert_success
}

@test "agent-web ui.js, the drawn mark agent-web-shot waits on: node unit tests pass" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/drawn.test.mjs"
  assert_success
}

@test "agent-web ui.js number formatters read as agent_core::fmt does: node unit tests pass" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/fmt.test.mjs"
  assert_success
}

@test "agent-web Infra's Runs, Pipelines and Tests (ci.js): node unit tests pass" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/ci.test.mjs"
  assert_success
}

@test "agent-web Log's Work part (work.js): node unit tests pass" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/work.test.mjs"
  assert_success
}

@test "agent-web query.js, the read layer: node unit tests pass" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/query.test.mjs"
  assert_success
}

@test "agent-web Infra and its inner tabs read through query.js: kept answers draw at once, one read per show" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/tabs-infra.test.mjs"
  assert_success
}

@test "agent-web Releases, Alerts, Costs, Schedules and Stack read through query.js: kept answers draw at once, one read per show" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/tabs-ops.test.mjs"
  assert_success
}

@test "agent-web Overview, Reports, Settings, Sessions and its parts read through query.js: kept answers draw at once, one read per show" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/tabs-status.test.mjs"
  assert_success
}

@test "agent-web Log, Daily and Projects' Sprints read through query.js: kept answers draw at once, one read per show" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/tabs-log.test.mjs"
  assert_success
}

@test "agent-web Home's waiting, Projects, the Queue, the action bar and the page's own reads read through query.js: kept answers draw at once, one read per show" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/tabs-app.test.mjs"
  assert_success
}

@test "agent-web mutate, the write layer: node unit tests pass" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/mutate.test.mjs"
  assert_success
}

@test "agent-web's tabs: a redraw mid-write keeps each tab's control busy through mutate's pending" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/busy.test.mjs"
  assert_success
}

@test "agent-web's scripts: no hand-built list, error block or fold outside ui.js (ui.md, the display guard)" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/text.test.mjs"
  assert_success
}

@test "web-kit kb-ui.js, ui.css and components.css: the shared renderers, primitives and their rules (ui.md rules 15, 16)" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/kit.test.mjs"
  assert_success
}

@test "agent-web app.js: a site's tab hops to its host at most once, and a bare address stays (ar-7550)" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/sites.test.mjs"
  assert_success
}

@test "agent-web gallery: live pieces, sample states and embedded assets" {
  run node --test "$BATS_TEST_DIRNAME/../agent-web/gallery.test.mjs"
  assert_success
}
