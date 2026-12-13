//! The state of the Appliance kinds (WS-5 Phase E), kept apart from the
//! controller's own maps: web views (`web_view.rs`), log views
//! (`log_view.rs`), tray icons (`tray.rs`) and the app services
//! (`services.rs`). Each part has its own `RefCell`, so one module's
//! borrow never blocks another's while a callback re-enters.

use std::cell::RefCell;

/// Every Appliance part of one session.
#[derive(Default)]
pub(super) struct Appliance {
    pub(super) web: RefCell<super::web_view::WebViews>,
    pub(super) logs: RefCell<super::log_view::Logs>,
    pub(super) tray: RefCell<super::tray::Tray>,
    pub(super) services: RefCell<super::services::Services>,
}
