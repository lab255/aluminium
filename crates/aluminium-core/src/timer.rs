use crate::reactive::on_cleanup;
use crate::runtime::{register_timer, TimerRegistration};
use std::rc::Rc;

/// A repeating main-loop timer. Dropping it or its reactive scope cancels it.
pub struct IntervalHandle {
    registration: Rc<TimerRegistration>,
}
impl IntervalHandle {
    pub fn cancel(&self) {
        self.registration.cancel();
    }
    pub fn id(&self) -> u64 {
        self.registration.id
    }
    /// Keep the interval alive until its owning reactive scope is disposed.
    /// This consumes the handle without leaking its registration.
    pub fn detach(self) {
        std::mem::forget(self);
    }
}
impl Drop for IntervalHandle {
    fn drop(&mut self) {
        self.cancel();
    }
}

pub fn interval(ms: u64, f: impl FnMut() + 'static) -> IntervalHandle {
    let registration = Rc::new(register_timer(ms, f));
    let cleanup = registration.clone();
    on_cleanup(move || cleanup.cancel());
    IntervalHandle { registration }
}
