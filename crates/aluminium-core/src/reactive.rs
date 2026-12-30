//! Fine-grained reactivity: signals, memos, effects, and ownership scopes.
//!
//! The runtime is thread-local and single-threaded by design — UI toolkits on
//! every platform we target require main-thread access, so the reactive graph
//! lives on the main thread too. Handles ([`Signal`], [`Memo`]) are `Copy`,
//! which keeps closures ergonomic: no clone-dance before every `move`.
//!
//! Dependency tracking is automatic: reading a signal inside an [`effect`] (or
//! [`memo`]) subscribes that effect to the signal. Writing a signal schedules
//! its subscribers; the queue is flushed synchronously once the outermost
//! write (or [`batch`]) completes.
//!
//! Ownership: every signal and effect is owned by the [`Scope`] that was
//! current when it was created. Disposing a scope disposes everything created
//! within it, recursively. The widget runtime uses this to tear down reactive
//! state when a `Dyn` view rebuilds.
//!
//! Context: [`provide_context`] stores a value on the current scope and
//! [`use_context`] finds the nearest one by walking up the scope's parents.
//! An effect re-runs with its owning scope current, so context lookups (and
//! anything it creates) inside an effect resolve the same way on every run.

use slotmap::{new_key_type, SlotMap};
use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt;
use std::marker::PhantomData;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

new_key_type! {
    pub(crate) struct SignalKey;
    pub(crate) struct EffectKey;
    pub(crate) struct ScopeKey;
}

/// An opaque handle to a reactive ownership scope. See [`create_scope`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Scope(pub(crate) ScopeKey);

struct SignalState {
    value: Rc<RefCell<dyn Any>>,
    /// Effects that read this signal during their last run. Unordered: an
    /// unsubscribe is a `swap_remove`, with each entry's position mirrored by
    /// the owning effect's `deps` back-index.
    subscribers: Vec<EffectKey>,
    /// The last (effect, run generation) that tracked this signal, so the
    /// common repeat-read within one run dedups in O(1) instead of a linear
    /// `contains` scan over `subscribers`.
    last_tracked: Option<(EffectKey, u64)>,
    /// Cleared when the signal is disposed. Created on demand for a
    /// [`SignalSetter`](crate::runtime::handle::SignalSetter), which reads it
    /// from other threads to refuse posts to a signal that is gone.
    alive: Option<Arc<AtomicBool>>,
}

struct EffectState {
    f: Rc<RefCell<dyn FnMut()>>,
    /// Signals read during the last run (for unsubscribe-before-rerun), each
    /// paired with this effect's index in that signal's `subscribers`.
    deps: Vec<(SignalKey, usize)>,
    alive: bool,
    /// Present in the `pending` queue (avoids a linear `contains` there).
    queued: bool,
    /// Monotonic creation index; the flush queue runs in this order so that
    /// parents (created earlier) run before children they may destroy.
    order: u64,
    /// Bumped at the start of every run; pairs with
    /// [`SignalState::last_tracked`] so stale stamps never dedup a re-read.
    generation: u64,
    /// The scope that was current when the effect was created. Every run
    /// makes it current again, so `use_context` inside the effect resolves
    /// from where the effect lives rather than from wherever the flush that
    /// re-runs it happened to start.
    owner: Option<ScopeKey>,
}

#[derive(Default)]
struct ScopeState {
    parent: Option<ScopeKey>,
    /// With when each was made, which is their order.
    children: Vec<(u64, ScopeKey)>,
    made: u64,
    signals: Vec<SignalKey>,
    effects: Vec<EffectKey>,
    cleanups: Vec<Box<dyn FnOnce()>>,
    /// Values provided with [`provide_context`], at most one per type.
    contexts: Vec<(TypeId, Rc<dyn Any>)>,
    /// An in-flight [`dispose_scope`] call owns this scope: its cleanups are
    /// taken and its state will be removed when that call reaches phase 3.
    /// A re-entrant dispose (a cleanup disposing an ancestor or itself) must
    /// skip flagged scopes entirely, or it would destroy signals the outer
    /// call's remaining cleanups still need.
    disposing: bool,
}

#[derive(Default)]
struct Runtime {
    /// How many scopes there have been.
    scopes_made: u64,
    signals: SlotMap<SignalKey, SignalState>,
    effects: SlotMap<EffectKey, EffectState>,
    scopes: SlotMap<ScopeKey, ScopeState>,
    /// Innermost currently-running effect (dependency collection target).
    observer: Option<EffectKey>,
    /// Scope that newly created signals/effects are owned by.
    current_scope: Option<ScopeKey>,
    /// Effects scheduled to re-run, keyed on creation order so the flush pops
    /// the earliest-created pending effect in O(log n).
    pending: BTreeMap<u64, EffectKey>,
    /// Depth of nested writes/batches; flush happens when it returns to zero.
    batch_depth: u32,
    flushing: bool,
    next_order: u64,
}

thread_local! {
    static RT: RefCell<Runtime> = RefCell::new(Runtime::default());
}

fn with_rt<R>(f: impl FnOnce(&mut Runtime) -> R) -> R {
    RT.with(|rt| f(&mut rt.borrow_mut()))
}

/// A reactive value. `Copy` handle; the value lives in the thread-local
/// runtime and is dropped when the owning scope is disposed.
///
/// A signal belongs to the thread that created it, so it is neither `Send`
/// nor `Sync`: moving one to another thread would index that thread's
/// separate runtime. Use [`UiHandle`](crate::runtime::handle::UiHandle) to
/// reach the UI thread from elsewhere.
///
/// ```compile_fail
/// fn assert_send<T: Send>(_: T) {}
/// assert_send(aluminium_core::signal(0));
/// ```
pub struct Signal<T> {
    key: SignalKey,
    _marker: PhantomData<(fn() -> T, NotSend)>,
}

/// Makes a handle `!Send` and `!Sync` while keeping it `Copy`.
type NotSend = *const ();

/// Static assertion (H11): signal and memo handles are neither `Send` nor
/// `Sync`. Each `ambiguous_if_*` call below is ambiguous, and fails to
/// compile, exactly when the type implements the trait.
#[allow(dead_code)]
mod not_send {
    use super::{Memo, Signal};

    trait AmbiguousIfSend<A> {
        fn check() {}
    }
    impl<T: ?Sized> AmbiguousIfSend<()> for T {}
    impl<T: ?Sized + Send> AmbiguousIfSend<u8> for T {}

    trait AmbiguousIfSync<A> {
        fn check() {}
    }
    impl<T: ?Sized> AmbiguousIfSync<()> for T {}
    impl<T: ?Sized + Sync> AmbiguousIfSync<u8> for T {}

    const _: fn() = || {
        <Signal<i32> as AmbiguousIfSend<_>>::check();
        <Signal<i32> as AmbiguousIfSync<_>>::check();
        <Memo<i32> as AmbiguousIfSend<_>>::check();
        <Memo<i32> as AmbiguousIfSync<_>>::check();
    };
}

/// Why a `try_` signal access failed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub enum SignalError {
    /// The signal's scope was disposed.
    Disposed,
    /// The value is borrowed by an enclosing access to the same signal (for
    /// example, a write from inside its own `with`).
    Borrowed,
}

impl fmt::Display for SignalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            SignalError::Disposed => "signal used after its scope was disposed",
            SignalError::Borrowed => "signal value is already borrowed",
        })
    }
}

impl std::error::Error for SignalError {}

impl<T> Clone for Signal<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Signal<T> {}

impl<T> fmt::Debug for Signal<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Signal({:?})", self.key)
    }
}

impl<T> PartialEq for Signal<T> {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}
impl<T> Eq for Signal<T> {}

/// Create a new signal owned by the current scope.
pub fn signal<T: 'static>(value: T) -> Signal<T> {
    let key = with_rt(|rt| {
        let key = rt.signals.insert(SignalState {
            value: Rc::new(RefCell::new(value)),
            subscribers: Vec::new(),
            last_tracked: None,
            alive: None,
        });
        if let Some(scope) = rt.current_scope {
            if let Some(state) = rt.scopes.get_mut(scope) {
                state.signals.push(key);
            }
        }
        key
    });
    Signal {
        key,
        _marker: PhantomData,
    }
}

impl<T: 'static> Signal<T> {
    /// Read the value, subscribing the current effect (if any).
    pub fn get(&self) -> T
    where
        T: Clone,
    {
        self.with(T::clone)
    }

    /// Read without subscribing.
    pub fn get_untracked(&self) -> T
    where
        T: Clone,
    {
        self.with_untracked(T::clone)
    }

    /// Read by reference, subscribing the current effect (if any).
    pub fn with<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        track(self.key);
        self.with_untracked(f)
    }

    /// Read by reference without subscribing.
    pub fn with_untracked<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        let value = with_rt(|rt| {
            let state = rt
                .signals
                .get(self.key)
                .unwrap_or_else(|| panic!("signal read after its scope was disposed"));
            state.value.clone()
        });
        let borrowed = value.borrow();
        f(borrowed
            .downcast_ref::<T>()
            .expect("signal type mismatch (internal error)"))
    }

    /// Read the value if the signal is still alive (its scope not disposed)
    /// and not being written. Does not subscribe the current effect, so it
    /// doubles as a liveness check anywhere; use [`Signal::try_with`] for a
    /// tracked read.
    pub fn try_get(&self) -> Option<T>
    where
        T: Clone,
    {
        untrack(|| self.try_with(T::clone)).ok()
    }

    /// Read by reference, subscribing the current effect (if any), or report
    /// why the signal cannot be read.
    pub fn try_with<R>(&self, f: impl FnOnce(&T) -> R) -> Result<R, SignalError> {
        let value = with_rt(|rt| rt.signals.get(self.key).map(|s| s.value.clone()))
            .ok_or(SignalError::Disposed)?;
        track(self.key);
        let borrowed = value.try_borrow().map_err(|_| SignalError::Borrowed)?;
        Ok(f(borrowed
            .downcast_ref::<T>()
            .expect("signal type mismatch (internal error)")))
    }

    /// Replace the value and notify subscribers, or report why the signal
    /// cannot be written (it was disposed, or the write would re-enter an
    /// access to it).
    pub fn try_set(&self, value: T) -> Result<(), SignalError> {
        self.try_update(|v| *v = value)
    }

    /// Mutate the value in place and notify subscribers, or report why the
    /// signal cannot be written. `f` is not called on failure.
    pub fn try_update(&self, f: impl FnOnce(&mut T)) -> Result<(), SignalError> {
        let value = with_rt(|rt| rt.signals.get(self.key).map(|s| s.value.clone()))
            .ok_or(SignalError::Disposed)?;
        {
            let mut borrowed = value.try_borrow_mut().map_err(|_| SignalError::Borrowed)?;
            f(borrowed
                .downcast_mut::<T>()
                .expect("signal type mismatch (internal error)"));
        }
        notify(self.key);
        Ok(())
    }

    /// Replace the value and notify subscribers.
    pub fn set(&self, value: T) {
        self.update(|v| *v = value);
    }

    /// Mutate the value in place and notify subscribers.
    pub fn update(&self, f: impl FnOnce(&mut T)) {
        let value = with_rt(|rt| {
            let state = rt
                .signals
                .get(self.key)
                .unwrap_or_else(|| panic!("signal written after its scope was disposed"));
            state.value.clone()
        });
        {
            let mut borrowed = value.borrow_mut();
            f(borrowed
                .downcast_mut::<T>()
                .expect("signal type mismatch (internal error)"));
        }
        notify(self.key);
    }

    /// Write without notifying subscribers. Rarely what you want; used by the
    /// widget runtime to reconcile echoed native-input state.
    pub fn set_untracked(&self, value: T) {
        let holder = with_rt(|rt| rt.signals.get(self.key).map(|s| s.value.clone()));
        if let Some(holder) = holder {
            *holder
                .borrow_mut()
                .downcast_mut::<T>()
                .expect("signal type mismatch (internal error)") = value;
        }
    }

    /// The flag a [`SignalSetter`](crate::runtime::handle::SignalSetter)
    /// shares with other threads: true until the signal is disposed. `None`
    /// once it already is.
    pub(crate) fn key(&self) -> SignalKey {
        self.key
    }

    /// The handle for `key`, which must have come from a `Signal<T>` (of
    /// this `T`) created on this thread.
    pub(crate) fn from_key(key: SignalKey) -> Self {
        Signal {
            key,
            _marker: PhantomData,
        }
    }

    pub(crate) fn liveness(&self) -> Option<Arc<AtomicBool>> {
        with_rt(|rt| {
            let state = rt.signals.get_mut(self.key)?;
            Some(
                state
                    .alive
                    .get_or_insert_with(|| Arc::new(AtomicBool::new(true)))
                    .clone(),
            )
        })
    }
}

/// A derived reactive value with equality cutoff: dependents re-run only when
/// the computed value actually changes.
///
/// Like [`Signal`], a memo belongs to its creating thread:
///
/// ```compile_fail
/// fn assert_send<T: Send>(_: T) {}
/// assert_send(aluminium_core::memo(|| 0));
/// ```
pub struct Memo<T> {
    /// Backing storage; `None` only before the first computation, which
    /// completes inside [`memo`] before the handle is returned.
    inner: Signal<Option<T>>,
}

impl<T> Clone for Memo<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Memo<T> {}

impl<T: 'static> Memo<T> {
    /// A memo backed by `inner`, which the caller keeps current (writing it
    /// only when the value changes, as [`memo`] does). `None` must never be
    /// observable: set it to `Some` before handing the memo out.
    pub(crate) fn from_signal(inner: Signal<Option<T>>) -> Self {
        Memo { inner }
    }

    pub fn get(&self) -> T
    where
        T: Clone,
    {
        self.with(T::clone)
    }

    pub fn get_untracked(&self) -> T
    where
        T: Clone,
    {
        self.inner
            .with_untracked(|opt| opt.clone().expect("memo read before first computation"))
    }

    pub fn with<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        self.inner
            .with(|opt| f(opt.as_ref().expect("memo read before first computation")))
    }

    /// Read the value if the memo is still alive (its scope not disposed),
    /// without subscribing, like [`Signal::try_get`].
    pub fn try_get(&self) -> Option<T>
    where
        T: Clone,
    {
        untrack(|| self.try_with(T::clone)).ok()
    }

    /// Read by reference, or report why the memo cannot be read.
    pub fn try_with<R>(&self, f: impl FnOnce(&T) -> R) -> Result<R, SignalError> {
        self.inner
            .try_with(|opt| f(opt.as_ref().expect("memo read before first computation")))
    }
}

/// Create a memo: `f` runs immediately and re-runs when its dependencies
/// change; reads of the memo subscribe to the *result*, and are only notified
/// when the result is `!=` the previous one.
pub fn memo<T: PartialEq + 'static>(mut f: impl FnMut() -> T + 'static) -> Memo<T> {
    let out = signal(None::<T>);
    effect(move || {
        let next = f();
        let changed = out.with_untracked(|cur| cur.as_ref() != Some(&next));
        if changed {
            out.set(Some(next));
        }
    });
    Memo { inner: out }
}

/// Register a side effect. `f` runs once immediately, tracking its reactive
/// reads; it re-runs whenever a dependency changes. Owned by the current
/// scope.
pub fn effect(f: impl FnMut() + 'static) {
    let key = with_rt(|rt| {
        let order = rt.next_order;
        rt.next_order += 1;
        let key = rt.effects.insert(EffectState {
            f: Rc::new(RefCell::new(f)),
            deps: Vec::new(),
            alive: true,
            queued: false,
            order,
            generation: 0,
            owner: rt.current_scope,
        });
        if let Some(scope) = rt.current_scope {
            if let Some(state) = rt.scopes.get_mut(scope) {
                state.effects.push(key);
            }
        }
        key
    });
    // The first run executes inside an implicit batch so that a write to a
    // signal the effect itself just read schedules a clean re-run afterward
    // (the same semantics such a write has during a flush) instead of
    // attempting a re-entrant run.
    batch(|| run_effect(key));
}

/// Reads collected outside an effect's run: each [`Tracker::track`] call
/// subscribes the tracker to what it reads, and the first change among them
/// calls `on_change` (untracked) and forgets them all, until the next
/// `track`. Owned by the current scope, as an effect is. For a source read
/// on demand in pieces (a table's rows, built as they scroll into view).
pub(crate) struct Tracker(EffectKey);

/// A [`Tracker`] that calls `on_change` when something it tracked changes.
pub(crate) fn tracker(mut on_change: impl FnMut() + 'static) -> Tracker {
    let key = with_rt(|rt| {
        let order = rt.next_order;
        rt.next_order += 1;
        let key = rt.effects.insert(EffectState {
            // Runs only on a change: nothing is read here, so the tracker
            // listens again only to what the next `track` reads.
            f: Rc::new(RefCell::new(move || untrack(&mut on_change))),
            deps: Vec::new(),
            alive: true,
            queued: false,
            order,
            generation: 0,
            owner: rt.current_scope,
        });
        if let Some(scope) = rt.current_scope {
            if let Some(state) = rt.scopes.get_mut(scope) {
                state.effects.push(key);
            }
        }
        key
    });
    Tracker(key)
}

impl Tracker {
    /// Run `f`, subscribing the tracker to what it reads.
    pub(crate) fn track<R>(&self, f: impl FnOnce() -> R) -> R {
        let key = self.0;
        let prev = with_rt(|rt| rt.observer.replace(key));
        let _restore = Restore(move |rt: &mut Runtime| rt.observer = prev);
        f()
    }
}

/// Run `f` without dependency tracking (reads inside don't subscribe).
pub fn untrack<R>(f: impl FnOnce() -> R) -> R {
    let prev = with_rt(|rt| rt.observer.take());
    let _restore = Restore(move |rt: &mut Runtime| rt.observer = prev);
    f()
}

/// Group multiple writes: subscribers run once, after `f` returns.
pub fn batch<R>(f: impl FnOnce() -> R) -> R {
    with_rt(|rt| rt.batch_depth += 1);
    // On unwind the depth still drops, so a caught panic does not leave
    // every later write deferred forever. Effects queued by the abandoned
    // batch stay queued and run with the next flush.
    let restore = Restore(|rt: &mut Runtime| rt.batch_depth = rt.batch_depth.saturating_sub(1));
    let out = f();
    drop(restore);
    let should_flush = with_rt(|rt| rt.batch_depth == 0 && !rt.flushing);
    if should_flush {
        flush();
    }
    out
}

/// Runs its closure on the runtime when dropped: on return and on unwind.
/// The undo half of every piece of state the runtime sets around a call
/// (batch depth, the flushing flag, the observer, the current scope), so a
/// panic caught by an embedder leaves the runtime as it was before the call.
struct Restore<F: FnMut(&mut Runtime)>(F);

impl<F: FnMut(&mut Runtime)> Drop for Restore<F> {
    fn drop(&mut self) {
        // A panic raised while the runtime was borrowed has already
        // released the borrow by the time this runs; never panic again.
        let _ = RT.try_with(|rt| {
            if let Ok(mut rt) = rt.try_borrow_mut() {
                (self.0)(&mut rt);
            }
        });
    }
}

/// Register a cleanup on the current scope, run when the scope is disposed.
pub fn on_cleanup(f: impl FnOnce() + 'static) {
    with_rt(|rt| {
        if let Some(scope) = rt.current_scope {
            if let Some(state) = rt.scopes.get_mut(scope) {
                state.cleanups.push(Box::new(f));
            }
        }
        // With no scope (top level), the cleanup can never run; drop it.
    });
}

/// Create a child scope of the current scope and run `f` inside it.
/// Returns the scope handle for later disposal alongside `f`'s result.
pub fn create_scope<R>(f: impl FnOnce() -> R) -> (Scope, R) {
    let key = with_rt(|rt| {
        // A dead current scope (disposed while a survivor still references
        // it) degrades to "no parent" rather than corrupting the tree.
        let parent = rt.current_scope.filter(|p| rt.scopes.contains_key(*p));
        rt.scopes_made += 1;
        let made = rt.scopes_made;
        let key = rt.scopes.insert(ScopeState {
            parent,
            made,
            ..Default::default()
        });
        if let Some(parent) = parent {
            rt.scopes[parent].children.push((made, key));
        }
        rt.current_scope = Some(key);
        key
    });
    // Restored on unwind too, so a caught panic inside `f` does not leave
    // the abandoned scope current (and its context visible to the caller).
    let _restore = RestoreScope::Parent(key);
    (Scope(key), f())
}

/// Puts the current scope back when dropped: on return and on unwind.
enum RestoreScope {
    /// The parent of this scope (as `create_scope` leaves it).
    Parent(ScopeKey),
    /// Exactly this scope (or none).
    To(Option<ScopeKey>),
}

impl Drop for RestoreScope {
    fn drop(&mut self) {
        let restore = |rt: &mut Runtime| {
            rt.current_scope = match *self {
                RestoreScope::Parent(key) => rt.scopes.get(key).and_then(|s| s.parent),
                RestoreScope::To(scope) => scope,
            };
        };
        // A panic raised while the runtime was borrowed has already
        // released the borrow by the time this runs; never panic again.
        let _ = RT.try_with(|rt| {
            if let Ok(mut rt) = rt.try_borrow_mut() {
                restore(&mut rt);
            }
        });
    }
}

/// Provide `value` to the current scope and everything below it.
///
/// [`use_context`] called in this scope or any descendant scope (including
/// the scopes `Dyn` rebuilds create, and effects owned by them) finds it,
/// unless a nearer scope provides its own value of the same type. Providing
/// a second value of the same type in the same scope replaces the first.
/// Outside any scope there is nowhere to store the value, so it is dropped.
pub fn provide_context<T: 'static>(value: T) {
    let id = TypeId::of::<T>();
    let value: Rc<dyn Any> = Rc::new(value);
    // Whatever is retired (a replaced value, or the new one when there is
    // no scope) is dropped only after the runtime borrow is released: its
    // destructor may itself read or write signals.
    let retired = with_rt(|rt| {
        let Some(state) = rt.current_scope.and_then(|s| rt.scopes.get_mut(s)) else {
            return Some(value);
        };
        match state.contexts.iter_mut().find(|(t, _)| *t == id) {
            Some(slot) => Some(std::mem::replace(&mut slot.1, value)),
            None => {
                state.contexts.push((id, value));
                None
            }
        }
    });
    drop_retired(retired);
}

/// The nearest value of type `T` provided with [`provide_context`] in the
/// current scope or one of its ancestors, or `None` if there is none.
///
/// Context lookup is not reactive: replacing a context value does not re-run
/// readers. Provide a [`Signal`] (or a type holding one) for values that
/// change.
pub fn use_context<T: Clone + 'static>() -> Option<T> {
    let found = with_rt(|rt| {
        let id = TypeId::of::<T>();
        let mut scope = rt.current_scope;
        while let Some(key) = scope {
            let state = rt.scopes.get(key)?;
            if let Some((_, value)) = state.contexts.iter().find(|(t, _)| *t == id) {
                return Some(value.clone());
            }
            scope = state.parent;
        }
        None
    })?;
    found.downcast_ref::<T>().cloned()
}

/// Run `f` with `scope` as the current scope (without creating a new one).
pub fn run_in_scope<R>(scope: Scope, f: impl FnOnce() -> R) -> R {
    let prev = with_rt(|rt| rt.current_scope.replace(scope.0));
    let _restore = RestoreScope::To(prev);
    f()
}

/// Run `f` with no current scope: scopes, signals and effects it creates
/// have no owner (scopes are roots).
pub(crate) fn without_scope<R>(f: impl FnOnce() -> R) -> R {
    let prev = with_rt(|rt| rt.current_scope.take());
    let _restore = RestoreScope::To(prev);
    f()
}

/// Dispose a scope: run cleanups, kill and unsubscribe its effects, drop its
/// signals, and recurse into child scopes.
///
/// Order matters: cleanups run *while the subtree's signals still exist* (so
/// `on_cleanup(move || draft.get())` works), but *after* the subtree's
/// effects are marked dead (so a cleanup-time write cannot re-trigger a
/// dying effect). Only then is the subtree's state actually removed.
pub fn dispose_scope(scope: Scope) {
    // Phase 1: collect the subtree deepest-first, take cleanups, and kill
    // the effects — all under one short borrow. Scopes already owned by an
    // outer in-flight dispose are skipped (not collected, not descended
    // into): that call has their cleanups and will remove their state.
    let (order, cleanups) = with_rt(|rt| {
        let mut stack = vec![scope.0];
        let mut all = Vec::new();
        while let Some(key) = stack.pop() {
            if let Some(state) = rt.scopes.get(key) {
                if state.disposing {
                    continue;
                }
                stack.extend(state.children.iter().map(|(_, child)| *child));
                all.push(key);
            }
        }
        all.reverse(); // deepest-first: child cleanups run before parents'
        let mut cleanups: Vec<Box<dyn FnOnce()>> = Vec::new();
        for key in &all {
            let Some(state) = rt.scopes.get_mut(*key) else {
                continue;
            };
            state.disposing = true;
            cleanups.append(&mut state.cleanups);
            let effects = state.effects.clone();
            for ekey in effects {
                if let Some(eff) = rt.effects.get_mut(ekey) {
                    eff.alive = false;
                }
            }
        }
        (all, cleanups)
    });

    // Phase 2: run cleanups outside the runtime borrow — signals are still
    // alive, so reads and writes inside cleanups work. Untracked: disposal
    // often happens inside a running effect (a `Dyn` rebuild), and a
    // cleanup's reads must not subscribe that effect to dying signals.
    //
    // A panicking cleanup must not skip the others, nor phase 3: the
    // subtree would stay flagged `disposing` forever (every later dispose
    // skips it) with its signals alive. Each cleanup runs under its own
    // `catch_unwind`; the first panic is raised again once the subtree is
    // gone.
    let mut panicked: Option<Box<dyn Any + Send>> = None;
    untrack(|| {
        for cleanup in cleanups {
            if let Err(payload) = catch_unwind(AssertUnwindSafe(cleanup)) {
                panicked.get_or_insert(payload);
            }
        }
    });

    // Phase 3: remove the subtree's state. Tolerates entries a re-entrant
    // cleanup may already have disposed. Removed values (context values,
    // signal values, effect closures and what they capture) are collected
    // and dropped after the runtime borrow is released, because a
    // destructor may itself read or write signals.
    let mut retired: Vec<Box<dyn Any>> = Vec::new();
    with_rt(|rt| {
        for key in order {
            let Some(mut state) = rt.scopes.remove(key) else {
                continue;
            };
            retired.push(Box::new(std::mem::take(&mut state.contexts)));
            for ekey in std::mem::take(&mut state.effects) {
                remove_effect_subscriptions(rt, ekey);
                if let Some(effect) = rt.effects.remove(ekey) {
                    retired.push(Box::new(effect.f));
                }
            }
            for skey in std::mem::take(&mut state.signals) {
                if let Some(signal) = rt.signals.remove(skey) {
                    if let Some(alive) = &signal.alive {
                        alive.store(false, Ordering::Release);
                    }
                    retired.push(Box::new(signal.value));
                }
            }
            // The parents of the others go with them.
            let parent = state.parent.filter(|_| key == scope.0);
            if let Some(parent) = parent.and_then(|parent| rt.scopes.get_mut(parent)) {
                let made = |(made, _): &(u64, ScopeKey)| *made;
                crate::steps::count(parent.children.len().checked_ilog2().unwrap_or(0) as usize);
                if let Ok(at) = parent.children.binary_search_by_key(&state.made, made) {
                    parent.children.remove(at);
                }
            }
        }
        if rt.current_scope == Some(scope.0) {
            rt.current_scope = None;
        }
    });
    drop_retired(retired);
    if let Some(payload) = panicked {
        resume_unwind(payload);
    }
}

/// Drop values a scope or context no longer holds. Their destructors may
/// read and write signals, so this runs outside the runtime borrow and,
/// like cleanups, untracked: a read must not subscribe whichever effect is
/// disposing (a `Dyn` rebuilding would otherwise depend on, and re-trigger
/// itself through, a signal its old subtree's destructor touched).
fn drop_retired<T>(retired: T) {
    untrack(|| drop(retired));
}

fn track(key: SignalKey) {
    with_rt(|rt| {
        let Some(observer) = rt.observer else { return };
        // An effect removed mid-run (its own scope disposed) must not leave a
        // dangling subscriber entry, so check it before touching the signal.
        let Some(eff) = rt.effects.get_mut(observer) else {
            return;
        };
        let generation = eff.generation;
        let Some(sig) = rt.signals.get_mut(key) else {
            return;
        };
        if sig.last_tracked == Some((observer, generation)) {
            return;
        }
        sig.last_tracked = Some((observer, generation));
        // A nested effect that reads the signal takes the stamp, so an outer
        // one that reads around it subscribes again each time. Each entry
        // then has a back-index of its own, which
        // `remove_effect_subscriptions` has to tell apart; `notify` queues
        // the effect once.
        eff.deps.push((key, sig.subscribers.len()));
        sig.subscribers.push(observer);
    });
}

fn notify(key: SignalKey) {
    let should_flush = with_rt(|rt| {
        let Runtime {
            signals,
            effects,
            pending,
            ..
        } = rt;
        let Some(sig) = signals.get(key) else {
            return false;
        };
        for &ekey in &sig.subscribers {
            if let Some(eff) = effects.get_mut(ekey) {
                if eff.alive && !eff.queued {
                    eff.queued = true;
                    pending.insert(eff.order, ekey);
                }
            }
        }
        rt.batch_depth == 0 && !rt.flushing && !rt.pending.is_empty()
    });
    if should_flush {
        flush();
    }
}

fn remove_effect_subscriptions(rt: &mut Runtime, ekey: EffectKey) {
    let mut deps = match rt.effects.get_mut(ekey) {
        Some(eff) => std::mem::take(&mut eff.deps),
        None => return,
    };
    // Per dep a `swap_remove` at the recorded index, then re-point the
    // back-index of whichever subscription got moved into the hole. That
    // may be another entry of this very effect: its deps were taken above,
    // so patch the local list, and only what is still to come. An entry
    // that is done keeps its old index, which can be the one looked for.
    let mut i = 0;
    while i < deps.len() {
        let (skey, idx) = deps[i];
        i += 1;
        let Some(sig) = rt.signals.get_mut(skey) else {
            continue;
        };
        debug_assert_eq!(sig.subscribers.get(idx), Some(&ekey));
        sig.subscribers.swap_remove(idx);
        if let Some(&moved) = sig.subscribers.get(idx) {
            let old_index = sig.subscribers.len();
            let moved_deps = if moved == ekey {
                &mut deps[i..]
            } else if let Some(eff) = rt.effects.get_mut(moved) {
                &mut eff.deps[..]
            } else {
                continue;
            };
            if let Some(entry) = moved_deps
                .iter_mut()
                .find(|(s, j)| *s == skey && *j == old_index)
            {
                entry.1 = idx;
            }
        }
    }
}

fn run_effect(key: EffectKey) {
    let f = with_rt(|rt| {
        if !rt.effects.get(key).is_some_and(|e| e.alive) {
            return None;
        }
        Some(rt.effects[key].f.clone())
    });
    let Some(f) = f else { return };
    // Re-entrancy guard: if this effect is already running (its closure is
    // borrowed), skip — and crucially, skip BEFORE clearing its
    // subscriptions, or a re-entrant call would permanently unsubscribe the
    // outer run's dependencies.
    let Ok(mut guard) = f.try_borrow_mut() else {
        return;
    };
    with_rt(|rt| {
        remove_effect_subscriptions(rt, key);
        // Invalidate previous-run dedup stamps before re-collecting deps.
        if let Some(eff) = rt.effects.get_mut(key) {
            eff.generation += 1;
        }
    });
    // Run with the effect's owner as the current scope (see
    // `EffectState::owner`). An owner that has since been disposed degrades
    // to "no scope", as `create_scope` does for a dead parent.
    let (prev_observer, prev_scope) = with_rt(|rt| {
        let owner = rt
            .effects
            .get(key)
            .and_then(|e| e.owner)
            .filter(|s| rt.scopes.contains_key(*s));
        (
            rt.observer.replace(key),
            std::mem::replace(&mut rt.current_scope, owner),
        )
    });
    let _restore = Restore(move |rt: &mut Runtime| {
        rt.observer = prev_observer;
        rt.current_scope = prev_scope;
    });
    guard();
}

const FLUSH_LIMIT: usize = 100_000;

fn flush() {
    let already = with_rt(|rt| std::mem::replace(&mut rt.flushing, true));
    if already {
        return;
    }
    // Cleared on unwind too: an effect that panics must not leave the
    // runtime believing a flush is still running, which would stop every
    // later write from running its subscribers.
    let _restore = Restore(|rt: &mut Runtime| rt.flushing = false);
    let mut iterations = 0usize;
    loop {
        // Run the earliest-created pending effect first: parent Dyn views are
        // created before their children, and a parent rebuild disposes the
        // children — running parents first avoids wasted or stale child runs.
        // Effects that died while queued are skipped.
        let next = with_rt(|rt| {
            while let Some((_, ekey)) = rt.pending.pop_first() {
                if let Some(eff) = rt.effects.get_mut(ekey) {
                    eff.queued = false;
                    if eff.alive {
                        return Some(ekey);
                    }
                }
            }
            None
        });
        let Some(key) = next else { break };
        run_effect(key);
        iterations += 1;
        if iterations > FLUSH_LIMIT {
            with_rt(|rt| {
                for (_, ekey) in std::mem::take(&mut rt.pending) {
                    if let Some(eff) = rt.effects.get_mut(ekey) {
                        eff.queued = false;
                    }
                }
            });
            panic!(
                "reactive flush exceeded {FLUSH_LIMIT} effect runs — \
                 an effect is writing to a signal it depends on"
            );
        }
    }
}

/// Run effects a flush abandoned. A panicking effect unwinds out of the
/// flush that ran it and leaves the effects queued after it pending; they
/// would otherwise wait for some unrelated write. The core calls this when
/// it is next entered (H10). Does nothing inside a batch or a flush.
pub(crate) fn flush_pending() {
    let should_flush = with_rt(|rt| rt.batch_depth == 0 && !rt.flushing && !rt.pending.is_empty());
    if should_flush {
        flush();
    }
}

/// Run the effects queued so far now, even inside a batch: for a write
/// that bypasses effects (a handle's direct mutation), so what the effects
/// of earlier writes send goes out first, in program order. Does nothing
/// inside a flush (an effect's own writes are already ordered by it).
pub(crate) fn flush_queued() {
    let should_flush = with_rt(|rt| !rt.flushing && !rt.pending.is_empty());
    if should_flush {
        flush();
    }
}

/// Forget queued effects that have died (their scope was disposed) without
/// running anything: after a contained panic the core tears down, and the
/// effects its abandoned flush left queued are dead.
pub(crate) fn discard_dead_pending() {
    with_rt(|rt| {
        let Runtime {
            effects, pending, ..
        } = rt;
        pending.retain(|_, ekey| match effects.get_mut(*ekey) {
            Some(eff) if eff.alive => true,
            Some(eff) => {
                eff.queued = false;
                false
            }
            None => false,
        });
    });
}

/// Test/embedding hook: true when nothing is scheduled.
pub fn is_quiescent() -> bool {
    with_rt(|rt| rt.pending.is_empty() && !rt.flushing)
}

/// The per-call state of this thread's runtime, for tests that check a
/// caught panic left nothing behind: (batch depth, flushing, an observer is
/// set, current scope).
#[cfg(test)]
pub(crate) fn call_state() -> (u32, bool, bool, Option<Scope>) {
    with_rt(|rt| {
        (
            rt.batch_depth,
            rt.flushing,
            rt.observer.is_some(),
            rt.current_scope.map(Scope),
        )
    })
}

/// How many signals, effects and scopes are alive on this thread, for
/// tests that check nothing accumulates.
#[cfg(test)]
pub(crate) fn live_counts() -> (usize, usize, usize) {
    with_rt(|rt| (rt.signals.len(), rt.effects.len(), rt.scopes.len()))
}

/// The scope new signals/effects would currently be owned by.
pub(crate) fn current_scope() -> Option<Scope> {
    with_rt(|rt| rt.current_scope.map(Scope))
}

/// Whether the runtime can be used now: false while the thread's locals
/// are being torn down, or inside a runtime borrow. For a destructor that
/// disposes what it owns and must never panic.
pub(crate) fn runtime_available() -> bool {
    RT.try_with(|rt| rt.try_borrow_mut().is_ok())
        .unwrap_or(false)
}

/// Whether `scope` has not been disposed.
pub(crate) fn scope_is_alive(scope: Scope) -> bool {
    with_rt(|rt| rt.scopes.contains_key(scope.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tracker hears a change to what a `track` call read, once, and
    /// then only what the next `track` reads; it ends with its scope.
    #[test]
    fn a_tracker_hears_what_track_read_once_and_ends_with_its_scope() {
        let (a, b) = (signal(0), signal(0));
        let heard = Rc::new(Cell::new(0));
        let h = heard.clone();
        let (scope, t) = create_scope(|| tracker(move || h.set(h.get() + 1)));
        assert_eq!(t.track(|| a.get() + b.get()), 0);
        a.set(1);
        assert_eq!(heard.get(), 1);
        b.set(1);
        assert_eq!(heard.get(), 1, "forgotten after the change");
        t.track(|| b.get());
        a.set(2);
        assert_eq!(heard.get(), 1, "a is no longer tracked");
        b.set(2);
        assert_eq!(heard.get(), 2);
        t.track(|| a.get());
        dispose_scope(scope);
        a.set(3);
        assert_eq!(heard.get(), 2, "disposed with its scope");
    }
    use std::cell::Cell;

    #[test]
    fn a_rebuild_does_not_subscribe_to_signals_its_old_values_touch_when_dropped() {
        struct Bump(Signal<u32>);
        impl Drop for Bump {
            fn drop(&mut self) {
                self.0.set(self.0.get() + 1);
            }
        }
        let counter = signal(0u32);
        let trigger = signal(0u32);
        let runs = Rc::new(Cell::new(0));
        let old: Rc<Cell<Option<Scope>>> = Rc::default();
        {
            let (runs, old) = (runs.clone(), old.clone());
            // A `Dyn`-style rebuild: dispose the last subtree, build anew.
            effect(move || {
                trigger.get();
                runs.set(runs.get() + 1);
                if let Some(scope) = old.take() {
                    dispose_scope(scope);
                }
                let (scope, ()) = create_scope(|| {
                    provide_context(Bump(counter));
                    let _held = signal(Some(Bump(counter)));
                });
                old.set(Some(scope));
            });
        }
        trigger.set(1);
        assert_eq!(runs.get(), 2, "one click, one rebuild");
        assert_eq!(
            counter.get(),
            2,
            "the context and the signal value dropped once"
        );
        // Replacing a context drops the old value untracked too.
        let (scope, ()) = create_scope(|| ());
        let replaced = Rc::new(Cell::new(0));
        {
            let replaced = replaced.clone();
            effect(move || {
                replaced.set(replaced.get() + 1);
                run_in_scope(scope, || provide_context(Bump(counter)));
            });
        }
        let before = replaced.get();
        counter.set(100);
        assert_eq!(
            replaced.get(),
            before,
            "not subscribed to the dropped value's reads"
        );
        // Drop what is left while the runtime is alive.
        dispose_scope(scope);
        dispose_scope(old.take().unwrap());
    }

    #[test]
    fn a_caught_panic_in_a_scope_leaves_the_caller_in_its_own_scope() {
        use std::panic::{catch_unwind, AssertUnwindSafe};
        let (outer, ()) = create_scope(|| {
            provide_context("outer");
            let caught = catch_unwind(AssertUnwindSafe(|| {
                create_scope(|| {
                    provide_context("abandoned");
                    panic!("builder failed");
                })
            }));
            assert!(caught.is_err());
            assert_eq!(use_context::<&str>(), Some("outer"));
            let (inner, ()) = create_scope(|| ());
            let caught = catch_unwind(AssertUnwindSafe(|| {
                run_in_scope(inner, || {
                    provide_context("abandoned");
                    panic!("builder failed");
                })
            }));
            assert!(caught.is_err());
            assert_eq!(use_context::<&str>(), Some("outer"));
        });
        dispose_scope(outer);
    }

    #[test]
    fn try_accessors_report_disposed_and_reentrant_signals() {
        let (scope, s) = create_scope(|| signal(1));
        let runs = Rc::new(Cell::new(0));
        {
            let runs = runs.clone();
            effect(move || {
                let _ = s.try_with(|_| ());
                runs.set(runs.get() + 1);
            });
        }
        assert_eq!(s.try_set(2), Ok(()));
        assert_eq!(runs.get(), 2, "try_set notifies and try_with tracks");
        assert_eq!(s.try_update(|v| *v += 1), Ok(()));
        assert_eq!(s.try_with(|v| *v), Ok(3));
        // A write from inside a read of the same signal is refused rather
        // than panicking on the RefCell, and leaves the value alone.
        let inner = s.with(|_| s.try_set(10));
        assert_eq!(inner, Err(SignalError::Borrowed));
        assert_eq!(s.get(), 3);
        let m = memo(move || s.get() * 2);
        assert_eq!(m.try_get(), Some(6));
        dispose_scope(scope);
        assert_eq!(s.try_get(), None);
        assert_eq!(s.try_set(4), Err(SignalError::Disposed));
        assert_eq!(s.try_update(|_| unreachable!()), Err(SignalError::Disposed));
        assert_eq!(s.try_with(|_| ()), Err(SignalError::Disposed));
    }

    /// `try_get` keeps its original, untracked meaning: `aluminium-js`
    /// checks a signal is alive with it inside an effect that then writes
    /// the signal, which would loop forever if the check subscribed.
    #[test]
    fn try_get_does_not_subscribe() {
        let s = signal(0);
        let m = memo(move || s.get());
        let runs = Rc::new(Cell::new(0));
        {
            let runs = runs.clone();
            effect(move || {
                if s.try_get().is_some() && m.try_get().is_some() {
                    s.set(runs.get());
                }
                runs.set(runs.get() + 1);
            });
        }
        assert_eq!(runs.get(), 1);
        s.set(5);
        assert_eq!(runs.get(), 1, "neither try_get subscribed the effect");
    }

    #[test]
    fn signal_get_set() {
        let s = signal(1);
        assert_eq!(s.get(), 1);
        s.set(2);
        assert_eq!(s.get(), 2);
        s.update(|v| *v += 40);
        assert_eq!(s.get(), 42);
    }

    #[test]
    fn effect_tracks_and_reruns() {
        let s = signal(0);
        let runs = Rc::new(Cell::new(0));
        let seen = Rc::new(Cell::new(-1));
        {
            let runs = runs.clone();
            let seen = seen.clone();
            effect(move || {
                runs.set(runs.get() + 1);
                seen.set(s.get());
            });
        }
        assert_eq!(runs.get(), 1);
        assert_eq!(seen.get(), 0);
        s.set(7);
        assert_eq!(runs.get(), 2);
        assert_eq!(seen.get(), 7);
        // Unrelated signal writes don't re-run.
        let other = signal(0);
        other.set(1);
        assert_eq!(runs.get(), 2);
    }

    #[test]
    fn dynamic_dependencies() {
        let cond = signal(true);
        let a = signal(0);
        let b = signal(0);
        let runs = Rc::new(Cell::new(0));
        {
            let runs = runs.clone();
            effect(move || {
                runs.set(runs.get() + 1);
                if cond.get() {
                    a.get();
                } else {
                    b.get();
                }
            });
        }
        assert_eq!(runs.get(), 1);
        b.set(1); // not a dep yet
        assert_eq!(runs.get(), 1);
        cond.set(false); // now depends on b
        assert_eq!(runs.get(), 2);
        a.set(1); // no longer a dep
        assert_eq!(runs.get(), 2);
        b.set(2);
        assert_eq!(runs.get(), 3);
    }

    #[test]
    fn memo_cutoff() {
        let s = signal(1);
        let even = memo(move || s.get() % 2 == 0);
        let runs = Rc::new(Cell::new(0));
        {
            let runs = runs.clone();
            effect(move || {
                even.get();
                runs.set(runs.get() + 1);
            });
        }
        assert_eq!(runs.get(), 1);
        assert!(!even.get());
        s.set(3); // still odd → no notify
        assert_eq!(runs.get(), 1);
        s.set(4); // now even → notify
        assert_eq!(runs.get(), 2);
        assert!(even.get());
    }

    #[test]
    fn batch_coalesces() {
        let a = signal(0);
        let b = signal(0);
        let runs = Rc::new(Cell::new(0));
        {
            let runs = runs.clone();
            effect(move || {
                a.get();
                b.get();
                runs.set(runs.get() + 1);
            });
        }
        assert_eq!(runs.get(), 1);
        batch(|| {
            a.set(1);
            b.set(1);
        });
        assert_eq!(runs.get(), 2);
    }

    #[test]
    fn untrack_does_not_subscribe() {
        let s = signal(0);
        let runs = Rc::new(Cell::new(0));
        {
            let runs = runs.clone();
            effect(move || {
                untrack(|| s.get());
                runs.set(runs.get() + 1);
            });
        }
        s.set(1);
        assert_eq!(runs.get(), 1);
    }

    #[test]
    fn scope_disposal_stops_effects() {
        let s = signal(0);
        let runs = Rc::new(Cell::new(0));
        let (scope, _) = create_scope(|| {
            let runs = runs.clone();
            effect(move || {
                s.get();
                runs.set(runs.get() + 1);
            });
        });
        assert_eq!(runs.get(), 1);
        s.set(1);
        assert_eq!(runs.get(), 2);
        dispose_scope(scope);
        s.set(2);
        assert_eq!(runs.get(), 2);
    }

    #[test]
    fn scope_disposal_drops_signals_and_runs_cleanups() {
        let cleaned = Rc::new(Cell::new(false));
        let (scope, inner) = create_scope(|| {
            let cleaned = cleaned.clone();
            on_cleanup(move || cleaned.set(true));
            signal(123)
        });
        assert_eq!(inner.try_get(), Some(123));
        dispose_scope(scope);
        assert!(cleaned.get());
        assert_eq!(inner.try_get(), None);
    }

    #[test]
    fn nested_scope_disposal() {
        let s = signal(0);
        let inner_runs = Rc::new(Cell::new(0));
        let (outer, _) = create_scope(|| {
            let inner_runs = inner_runs.clone();
            let (_inner, _) = create_scope(move || {
                effect(move || {
                    s.get();
                    inner_runs.set(inner_runs.get() + 1);
                });
            });
        });
        s.set(1);
        assert_eq!(inner_runs.get(), 2);
        dispose_scope(outer); // disposes inner transitively
        s.set(2);
        assert_eq!(inner_runs.get(), 2);
    }

    #[test]
    fn write_during_flush_settles() {
        let a = signal(0);
        let b = signal(0);
        {
            effect(move || {
                let v = a.get();
                if b.get_untracked() != v {
                    b.set(v);
                }
            });
        }
        let seen = Rc::new(Cell::new(0));
        {
            let seen = seen.clone();
            effect(move || seen.set(b.get()));
        }
        a.set(5);
        assert_eq!(seen.get(), 5);
    }

    #[test]
    fn cleanup_disposing_ancestor_keeps_later_cleanups_safe() {
        // B's first cleanup disposes ancestor A; B's second cleanup must
        // still be able to read B-owned state (re-entrant dispose skips
        // scopes the outer call already owns).
        let seen = Rc::new(Cell::new(0));
        let (a, (b, sig)) = create_scope(|| create_scope(|| signal(7)));
        let seen2 = seen.clone();
        run_in_scope(b, || {
            on_cleanup(move || dispose_scope(a));
            on_cleanup(move || seen2.set(sig.get_untracked()));
        });
        dispose_scope(b);
        assert_eq!(seen.get(), 7, "second cleanup lost its signal");
        assert_eq!(sig.try_get(), None, "signal must be gone afterwards");
    }

    #[test]
    fn cleanup_disposing_own_scope_is_a_no_op() {
        let seen = Rc::new(Cell::new(0));
        let (b, sig) = create_scope(|| signal(9));
        let seen2 = seen.clone();
        run_in_scope(b, || {
            on_cleanup(move || dispose_scope(b));
            on_cleanup(move || seen2.set(sig.get_untracked()));
        });
        dispose_scope(b);
        assert_eq!(seen.get(), 9);
        assert_eq!(sig.try_get(), None);
    }

    #[test]
    fn set_untracked_does_not_notify() {
        let s = signal(0);
        let runs = Rc::new(Cell::new(0));
        {
            let runs = runs.clone();
            effect(move || {
                s.get();
                runs.set(runs.get() + 1);
            });
        }
        s.set_untracked(9);
        assert_eq!(runs.get(), 1);
        assert_eq!(s.get_untracked(), 9);
    }

    #[test]
    fn context_resolves_through_parent_scopes_and_nearest_wins() {
        let (_, (outer, inner, sibling)) = create_scope(|| {
            provide_context(1_u32);
            provide_context("outer");
            let (_, inner) = create_scope(|| {
                provide_context(2_u32);
                create_scope(|| (use_context::<u32>(), use_context::<&str>())).1
            });
            let sibling = create_scope(use_context::<u32>).1;
            (use_context::<u32>(), inner, sibling)
        });
        assert_eq!(outer, Some(1));
        assert_eq!(inner, (Some(2), Some("outer")));
        assert_eq!(sibling, Some(1), "an override must not leak to siblings");
        assert_eq!(use_context::<u32>(), None, "no scope, no context");
        assert_eq!(use_context::<i64>(), None);
    }

    #[test]
    fn providing_twice_in_one_scope_replaces() {
        let (_, seen) = create_scope(|| {
            provide_context(1_u8);
            provide_context(5_u8);
            use_context::<u8>()
        });
        assert_eq!(seen, Some(5));
    }

    #[test]
    fn effect_reruns_resolve_context_from_their_owner() {
        let trigger = signal(0);
        let seen = Rc::new(Cell::new(0_u32));
        let (scope, _) = create_scope(|| {
            provide_context(7_u32);
            let seen = seen.clone();
            effect(move || {
                trigger.get();
                seen.set(use_context::<u32>().unwrap_or(0));
            });
        });
        assert_eq!(seen.get(), 7);
        seen.set(0);
        // The write happens with no scope current; the re-run must still see
        // the context of the scope that owns the effect.
        trigger.set(1);
        assert_eq!(seen.get(), 7);
        // And under an unrelated scope that provides its own value.
        let (_, ()) = create_scope(|| {
            provide_context(9_u32);
            trigger.set(2);
        });
        assert_eq!(seen.get(), 7);
        assert_eq!(current_scope(), None, "the ambient scope is restored");
        dispose_scope(scope);
    }

    #[test]
    fn disposed_scope_drops_its_context() {
        let (scope, ()) = create_scope(|| provide_context(Rc::new(3_u32)));
        let probe = run_in_scope(scope, use_context::<Rc<u32>>).unwrap();
        assert_eq!(Rc::strong_count(&probe), 2);
        dispose_scope(scope);
        assert_eq!(Rc::strong_count(&probe), 1, "context value leaked");
    }

    /// A context value whose destructor writes to a live signal: dropping it
    /// must not happen while the runtime is borrowed.
    struct WritesOnDrop(Signal<u32>);
    impl Drop for WritesOnDrop {
        fn drop(&mut self) {
            self.0.update(|n| *n += 1);
        }
    }

    #[test]
    fn replacing_a_context_drops_the_old_value_outside_the_runtime() {
        let drops = signal(0_u32);
        let (scope, ()) = create_scope(|| {
            provide_context(WritesOnDrop(drops));
            provide_context(WritesOnDrop(drops));
        });
        assert_eq!(drops.get(), 1, "the replaced value was dropped");
        dispose_scope(scope);
        assert_eq!(drops.get(), 2);
        // With no scope the value is dropped straight away, also safely.
        provide_context(WritesOnDrop(drops));
        assert_eq!(drops.get(), 3);
    }

    #[test]
    fn disposing_drops_contexts_signals_and_effects_outside_the_runtime() {
        let drops = signal(0_u32);
        let (scope, ()) = create_scope(|| {
            provide_context(WritesOnDrop(drops));
            let _held = signal(WritesOnDrop(drops));
            let captured = WritesOnDrop(drops);
            effect(move || {
                let _ = &captured;
            });
        });
        assert_eq!(drops.get(), 0);
        dispose_scope(scope);
        assert_eq!(drops.get(), 3, "context, signal value and effect closure");
    }

    /// A popover shown with no current window (a windowless status-item
    /// app) is a logged no-op whose closed handle owns no signal: showing
    /// and dropping many leaves the runtime as it was.
    #[test]
    fn a_windowless_popover_no_op_allocates_no_signal() {
        let before = with_rt(|rt| rt.signals.len());
        for _ in 0..100 {
            let handle = crate::Popover::new(|| crate::Text::new("contents").into()).show();
            assert!(!handle.is_open());
        }
        let after = with_rt(|rt| rt.signals.len());
        assert_eq!(after, before, "live signal slots after 100 closed handles");
    }

    /// An effect that reads one signal around each of several nested effects
    /// that read it too holds several subscriptions to it.
    #[test]
    fn an_effect_with_many_subscriptions_to_one_signal_is_disposed() {
        for nested in 0..12 {
            let runs = Rc::new(Cell::new(0));
            let seen = runs.clone();
            let theme = signal(0);
            let (scope, ()) = create_scope(|| {
                effect(move || {
                    seen.set(seen.get() + 1);
                    for _ in 0..nested {
                        theme.get();
                        create_scope(|| effect(move || theme.with(|_| ())));
                    }
                    theme.get();
                });
            });
            theme.set(1);
            assert_eq!(runs.get(), 2, "once a write, however often it reads");
            dispose_scope(scope);
            theme.set(2);
            assert_eq!(runs.get(), 2);
            check_subscriptions();
        }
    }

    /// Every subscription is known at both ends, each to the other.
    fn check_subscriptions() {
        with_rt(|rt| {
            let mut held = 0;
            for (ekey, effect) in &rt.effects {
                let mut seen = std::collections::HashSet::new();
                for &(skey, at) in &effect.deps {
                    // A signal that is gone took its list along.
                    let Some(signal) = rt.signals.get(skey) else {
                        continue;
                    };
                    assert_eq!(signal.subscribers.get(at), Some(&ekey));
                    assert!(seen.insert((skey, at)), "two for one entry");
                    held += 1;
                }
            }
            let listed: usize = rt.signals.values().map(|s| s.subscribers.len()).sum();
            assert_eq!(held, listed, "an entry that no effect knows");
        });
    }

    /// What an effect does in a run, or a test inside a `track` call.
    enum Step {
        Read(usize),
        /// Make an effect, in a scope of its own.
        Nest(Rc<Vec<Step>>),
        /// Dispose one of those made here, if there are any.
        Drop(usize),
    }

    fn random_steps(below: &mut impl FnMut(usize) -> usize, depth: usize) -> Rc<Vec<Step>> {
        let steps = (0..below(9)).map(|_| match below(6) {
            0 | 1 if depth < 3 => Step::Nest(random_steps(below, depth + 1)),
            2 => Step::Drop(below(8)),
            _ => Step::Read(below(SIGNALS)),
        });
        Rc::new(steps.collect())
    }

    const SIGNALS: usize = 4;

    /// The runtime, doing the steps.
    #[derive(Default)]
    struct Real {
        signals: RefCell<Vec<(Scope, Signal<u32>)>>,
        made: Cell<usize>,
        ran: RefCell<Vec<usize>>,
    }

    type Made = Rc<RefCell<Vec<Scope>>>;

    impl Real {
        fn signal() -> (Scope, Signal<u32>) {
            create_scope(|| signal(0))
        }

        fn number(&self) -> usize {
            self.made.replace(self.made.get() + 1)
        }

        fn effect(self: &Rc<Self>, steps: &Rc<Vec<Step>>) -> Scope {
            let (real, steps, made) = (self.clone(), steps.clone(), Made::default());
            let number = self.number();
            let run = move || {
                real.ran.borrow_mut().push(number);
                // As a `Dyn` does; the order is no promise.
                let mut old = std::mem::take(&mut *made.borrow_mut());
                if number.is_multiple_of(2) {
                    old.reverse();
                }
                old.into_iter().for_each(dispose_scope);
                real.steps(&steps, &made);
            };
            create_scope(|| effect(run)).0
        }

        fn tracker(self: &Rc<Self>) -> (Scope, Tracker, Made) {
            let (real, number) = (self.clone(), self.number());
            let heard = move || real.ran.borrow_mut().push(number);
            let (scope, tracker) = create_scope(|| tracker(heard));
            (scope, tracker, Made::default())
        }

        fn steps(self: &Rc<Self>, steps: &[Step], made: &Made) {
            for step in steps {
                match step {
                    Step::Read(at) => {
                        let (_, signal) = self.signals.borrow()[*at];
                        signal.with(|_| ());
                    }
                    Step::Nest(steps) => {
                        let scope = self.effect(steps);
                        made.borrow_mut().push(scope);
                    }
                    Step::Drop(at) => {
                        let mut made = made.borrow_mut();
                        if !made.is_empty() {
                            let at = at % made.len();
                            dispose_scope(made.remove(at));
                        }
                    }
                }
                check_subscriptions();
            }
        }
    }

    /// The same without a runtime: an effect hears the signals it has read.
    #[derive(Default)]
    struct Model {
        signals: Vec<usize>,
        made: usize,
        ran: Vec<usize>,
        effects: BTreeMap<usize, ModelEffect>,
    }

    #[derive(Default)]
    struct ModelEffect {
        /// `None` for a tracker.
        steps: Option<Rc<Vec<Step>>>,
        reads: std::collections::BTreeSet<usize>,
        made: Vec<usize>,
    }

    impl Model {
        fn effect(&mut self, steps: Option<Rc<Vec<Step>>>) -> usize {
            let number = self.made;
            self.made += 1;
            let runs = steps.is_some();
            let effect = ModelEffect {
                steps,
                ..Default::default()
            };
            self.effects.insert(number, effect);
            if runs {
                self.run(number);
            }
            number
        }

        fn run(&mut self, number: usize) {
            self.ran.push(number);
            let effect = self.effects.get_mut(&number).unwrap();
            effect.reads.clear();
            if let Some(steps) = effect.steps.clone() {
                for old in std::mem::take(&mut effect.made) {
                    self.dispose(old);
                }
                self.steps(number, &steps);
            }
        }

        fn steps(&mut self, number: usize, steps: &[Step]) {
            for step in steps {
                let made = match step {
                    Step::Nest(steps) => Some(self.effect(Some(steps.clone()))),
                    _ => None,
                };
                let effect = self.effects.get_mut(&number).unwrap();
                effect.made.extend(made);
                match step {
                    Step::Read(at) => drop(effect.reads.insert(self.signals[*at])),
                    Step::Drop(at) if !effect.made.is_empty() => {
                        let old = effect.made.remove(at % effect.made.len());
                        self.dispose(old);
                    }
                    _ => {}
                }
            }
        }

        fn dispose(&mut self, number: usize) {
            for made in self.effects.remove(&number).unwrap().made {
                self.dispose(made);
            }
        }

        fn write(&mut self, signals: &[usize]) {
            let written: Vec<usize> = signals.iter().map(|at| self.signals[*at]).collect();
            let hears =
                |(_, e): &(&usize, &ModelEffect)| written.iter().any(|s| e.reads.contains(s));
            let queue: Vec<usize> = self.effects.iter().filter(hears).map(|(n, _)| *n).collect();
            for number in queue {
                if self.effects.contains_key(&number) {
                    self.run(number);
                }
            }
        }
    }

    /// Effects in effects, trackers, writes and disposals in any order: the
    /// same ones run as in the model, as often and in the same order, and no
    /// subscription is ever wrong.
    #[test]
    fn random_effects_run_as_in_a_plain_model() {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut below = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        let mut most = 0;
        for round in 0..200 {
            let (real, mut model) = (Rc::new(Real::default()), Model::default());
            real.signals
                .borrow_mut()
                .extend((0..SIGNALS).map(|_| Real::signal()));
            model.signals.extend(0..SIGNALS);
            let mut effects: Vec<(Scope, usize)> = Vec::new();
            let mut trackers: Vec<(Scope, Tracker, Made, usize)> = Vec::new();
            for step in 0..30 {
                match below(8) {
                    0 | 1 => {
                        let steps = random_steps(&mut below, 0);
                        effects.push((real.effect(&steps), model.effect(Some(steps))));
                    }
                    2 => {
                        let (scope, tracker, made) = real.tracker();
                        trackers.push((scope, tracker, made, model.effect(None)));
                    }
                    3 | 4 if !trackers.is_empty() => {
                        let steps = random_steps(&mut below, 1);
                        let (scope, tracker, made, number) = &trackers[below(trackers.len())];
                        run_in_scope(*scope, || tracker.track(|| real.steps(&steps, made)));
                        model.steps(*number, &steps);
                    }
                    5 if !effects.is_empty() => {
                        let (scope, number) = effects.remove(below(effects.len()));
                        dispose_scope(scope);
                        model.dispose(number);
                    }
                    6 if !trackers.is_empty() && below(2) == 0 => {
                        let (scope, _, _, number) = trackers.remove(below(trackers.len()));
                        dispose_scope(scope);
                        model.dispose(number);
                    }
                    6 => {
                        // A signal goes while effects still hold it.
                        let at = below(SIGNALS);
                        let old =
                            std::mem::replace(&mut real.signals.borrow_mut()[at], Real::signal());
                        dispose_scope(old.0);
                        model.signals[at] = SIGNALS + round * 30 + step;
                    }
                    _ => {
                        let written: Vec<usize> = (0..=below(2)).map(|_| below(SIGNALS)).collect();
                        batch(|| {
                            for at in &written {
                                let (_, signal) = real.signals.borrow()[*at];
                                signal.set(0);
                            }
                        });
                        model.write(&written);
                    }
                }
                check_subscriptions();
                assert_eq!(*real.ran.borrow(), model.ran, "round {round}, step {step}");
                most = most.max(most_to_one_signal());
            }
            while !effects.is_empty() {
                dispose_scope(effects.remove(below(effects.len())).0);
                check_subscriptions();
            }
            for (scope, ..) in trackers {
                dispose_scope(scope);
                check_subscriptions();
            }
            for (scope, _) in real.signals.take() {
                dispose_scope(scope);
            }
            assert_eq!(live_counts(), (0, 0, 0));
        }
        assert!(most > 4, "the case this is for: {most}");
    }

    /// The most subscriptions that one effect has to one signal.
    fn most_to_one_signal() -> usize {
        with_rt(|rt| {
            let of = |deps: &[(SignalKey, usize)]| {
                let count =
                    |(s, _): &(SignalKey, usize)| deps.iter().filter(|(t, _)| t == s).count();
                deps.iter().map(count).max().unwrap_or(0)
            };
            rt.effects.values().map(|e| of(&e.deps)).max().unwrap_or(0)
        })
    }
}
