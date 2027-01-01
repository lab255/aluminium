//! Work that nothing can stop, with a limit to how long it is waited for.

use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::Duration;

/// Do `work` here. If it takes longer than `limit`, `late` is called once on
/// another thread, and the work goes on.
pub(crate) fn within<R>(
    limit: Duration,
    late: impl FnOnce() + Send + 'static,
    work: impl FnOnce() -> R,
) -> R {
    let (working, done) = channel::<()>();
    std::thread::spawn(move || {
        // The other end goes when the work is done, or panics.
        if done.recv_timeout(limit) == Err(RecvTimeoutError::Timeout) {
            late();
        }
    });
    let _working = working;
    work()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_that_hangs_is_told_from_another_thread() {
        let (send, told) = channel();
        // It ends only when `late` was called: without that, never.
        let done = within(
            Duration::from_millis(20),
            move || send.send(std::thread::current().id()).unwrap(),
            || told.recv_timeout(Duration::from_secs(30)),
        );
        assert_ne!(done.unwrap(), std::thread::current().id());
    }

    #[test]
    fn work_that_is_done_in_time_is_not_told() {
        let (send, told) = channel::<()>();
        let late = move || send.send(()).unwrap();
        assert_eq!(within(Duration::from_secs(30), late, || 7), 7);
        // `late` goes without a call, and its sender with it, long before.
        let gone = told.recv_timeout(Duration::from_secs(20));
        assert_eq!(gone, Err(RecvTimeoutError::Disconnected));
    }
}
