use crate::reactive::on_cleanup;
use crate::runtime::{register_timer, TimerError, TimerRegistration};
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
    /// Mark the timer as background work, or not (the default): a
    /// background timer still ticks, but does not keep the app from being
    /// idle, so [`HeadlessUi::run_until_idle`](crate::headless::HeadlessUi::run_until_idle)
    /// returns while it runs. For housekeeping that fires rarely and is not
    /// the app's own work, such as a calendar moving its Today mark at
    /// midnight.
    pub fn set_background(&self, background: bool) {
        self.registration.set_background(background);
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

/// Run `f` every `ms` milliseconds on the UI thread until the returned
/// handle, or the reactive scope it was created in, is dropped. A timer
/// ticks with the window that was current when it was created. One created
/// outside any reactive scope (in an event handler, say) also stops when
/// that window closes.
///
/// Once the app is quitting or has quit (from a cleanup during teardown,
/// say) this does nothing and returns a handle for no timer.
///
/// # Panics
///
/// When `ms` is zero, or outside a window build and outside event handling
/// (see [`try_interval`]).
pub fn interval(ms: u64, f: impl FnMut() + 'static) -> IntervalHandle {
    match try_interval(ms, f) {
        Ok(handle) => handle,
        // After the app quit (from a cleanup, say) nothing would ever tick.
        Err(TimerError::Quitting) => IntervalHandle {
            registration: Rc::new(TimerRegistration::inert()),
        },
        Err(e) => panic!("{e}"),
    }
}

/// [`interval`], returning an error instead of panicking.
pub fn try_interval(ms: u64, f: impl FnMut() + 'static) -> Result<IntervalHandle, TimerError> {
    let registration = Rc::new(register_timer(ms, f)?);
    let cleanup = registration.clone();
    on_cleanup(move || cleanup.cancel());
    Ok(IntervalHandle { registration })
}
