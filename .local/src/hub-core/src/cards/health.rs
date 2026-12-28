//! The Health card: machines, System domains and vitals (`health`), split from cards.rs at its file cap.

use super::*;

/// Health: the machines Prometheus reads, the System domains (`cc:domain_status`,
/// `Infra::domains`) the waybar health chip and the phone's System line show, and fleet-bench's
/// vitals. CI is its own card (`ci`). It opens the Infra tab.
pub fn health(i: &crate::infra::Infra) -> Card {
    const COUNTED: &str = "machines with a reading and the cc:domain_status domains from \
         Prometheus, a domain down turning the card red; vitals are fleet-bench's KPIs against their targets";
    if !i.ok {
        return Card::failed(
            "health",
            "Health",
            COUNTED,
            i.error
                .as_ref()
                .map_or("Prometheus did not answer", Shown::full),
        );
    }
    let (d_down, d_warn, d_up) = i.domains();
    let mut c = machines_up(Card::new("health", "Health", COUNTED), &i.machines)
        .part("Domains down", d_down, lvl(d_down, Level::Red))
        .part("Domains warn", d_warn, lvl(d_warn, Level::Warn))
        .part("Domains up", d_up, Level::Ok);
    if let Some(v) = crate::vitals::read(i) {
        let level = if v.rows.is_empty() {
            Level::Nodata
        } else if v.all_ok {
            Level::Ok
        } else {
            Level::Warn
        };
        c = c.part("Vitals", v.tally(), level);
        if level == Level::Warn && c.level == Level::Ok {
            c.level = Level::Warn;
        }
    }
    if d_down > 0 {
        c.level = Level::Red;
    }
    let machines = i.machines.iter().filter(|m| m.state != "up").map(|m| {
        let level = if m.state == NO_DATA {
            Level::Red
        } else {
            Level::Warn
        };
        row(
            m.host.clone(),
            m.state.clone(),
            level,
            Some(Link::to(crate::links::Kind::Machine, m.host.clone())),
        )
    });
    let domains = i
        .health()
        .into_iter()
        .filter(|d| d.level == Level::Red)
        .map(|d| row(d.domain, "domain down", Level::Red, None));
    c.first(machines.chain(domains).collect::<Vec<_>>())
}

/// Health's Fleet part: ON, PARTLY or PAUSED, the bar's fleet chip's word. It never moves the card's
/// level, since a deliberate pause is no fault.
pub(super) fn with_fleet(c: Card, fleet: Option<&crate::fleet_switch::FleetSwitch>) -> Card {
    let Some((word, level)) = fleet.map(crate::fleet_switch::FleetSwitch::word) else {
        return c;
    };
    c.part("Fleet", word, level.into())
}

/// Health's machines: the bar, the big "N of M" machines up, and Machines up and Machines total as
/// parts, since the big is no figure (`widget_doc::figure_value`): health_machines_up and
/// health_machines_total, which the waybar fleet chip's hover reads (fleet_pulse.sh).
fn machines_up(c: Card, machines: &[crate::machines::Machine]) -> Card {
    let up = machines.iter().filter(|m| m.state == "up").count();
    let unread = machines.iter().filter(|m| m.state == NO_DATA).count();
    let mut c = c
        .bar(up, machines.len() - up - unread, unread)
        .part("Machines up", up, lvl(machines.len() - up, Level::Warn))
        .part("Machines total", machines.len(), Level::Ok);
    c.big = Shown::note(&format!("{up} of {}", machines.len()));
    c.unit = "machines up".into();
    c
}
