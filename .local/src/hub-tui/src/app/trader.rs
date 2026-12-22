//! The Trader card's read: Prometheus has no file to watch, so it is polled (`Polls::trader`).
use super::*;

impl App {
    /// While a card page is shown, the tick re-reads the Trader card once `TRADER_REFRESH` has
    /// passed; entering one reads it with the rest (`read_cards_all`).
    pub(super) fn read_trader_due(&mut self, tab: Tab) {
        if tab.cards() && self.polls.trader.due(TRADER_REFRESH) {
            self.read_trader();
        }
    }

    /// The paper accounts since local midnight (`hub_core::money::trader_today`).
    pub fn read_trader(&mut self) {
        if self.polls.trader.read.want() {
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let t = hub_core::money::trader_today_from_prom(jobs::now());
                let _ = tx.send(Msg::Trader(t));
            });
        }
    }
}
