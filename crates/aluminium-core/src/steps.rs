//! Counts what a rebuild looks at, for the tests that pin how that grows
//! with the length of a list. Nothing outside tests.

#[cfg(test)]
thread_local! {
    static STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Count `n` siblings looked at (or moved up in a list by a search).
#[inline(always)]
pub(crate) fn count(n: usize) {
    #[cfg(test)]
    STEPS.with(|steps| steps.set(steps.get() + n));
    #[cfg(not(test))]
    let _ = n;
}

/// The steps `f` takes.
#[cfg(test)]
pub(crate) fn of(f: impl FnOnce()) -> usize {
    STEPS.with(|steps| steps.set(0));
    f();
    STEPS.with(std::cell::Cell::get)
}
