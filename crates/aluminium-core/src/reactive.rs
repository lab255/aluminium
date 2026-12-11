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
use std::rc::Rc;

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
    children: Vec<ScopeKey>,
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
pub struct Signal<T> {
    key: SignalKey,
    _marker: PhantomData<fn() -> T>,
}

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

    /// Read the value if the signal is still alive (its scope not disposed).
    pub fn try_get(&self) -> Option<T>
    where
        T: Clone,
    {
        let value = with_rt(|rt| rt.signals.get(self.key).map(|s| s.value.clone()))?;
        let borrowed = value.borrow();
        Some(borrowed.downcast_ref::<T>()?.clone())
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
}

/// A derived reactive value with equality cutoff: dependents re-run only when
/// the computed value actually changes.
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

/// Run `f` without dependency tracking (reads inside don't subscribe).
pub fn untrack<R>(f: impl FnOnce() -> R) -> R {
    let prev = with_rt(|rt| rt.observer.take());
    let out = f();
    with_rt(|rt| rt.observer = prev);
    out
}

/// Group multiple writes: subscribers run once, after `f` returns.
pub fn batch<R>(f: impl FnOnce() -> R) -> R {
    with_rt(|rt| rt.batch_depth += 1);
    let out = f();
    let should_flush = with_rt(|rt| {
        rt.batch_depth -= 1;
        rt.batch_depth == 0 && !rt.flushing
    });
    if should_flush {
        flush();
    }
    out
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
        let key = rt.scopes.insert(ScopeState {
            parent,
            ..Default::default()
        });
        if let Some(parent) = parent {
            rt.scopes[parent].children.push(key);
        }
        rt.current_scope = Some(key);
        key
    });
    let out = f();
    with_rt(|rt| {
        rt.current_scope = rt.scopes.get(key).and_then(|s| s.parent);
    });
    (Scope(key), out)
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

/// Whether the current scope itself (not an ancestor) provides a `T`.
pub(crate) fn provides_context_here<T: 'static>() -> bool {
    with_rt(|rt| {
        let id = TypeId::of::<T>();
        rt.current_scope
            .and_then(|s| rt.scopes.get(s))
            .is_some_and(|state| state.contexts.iter().any(|(t, _)| *t == id))
    })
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
    let out = f();
    with_rt(|rt| rt.current_scope = prev);
    out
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
                stack.extend(state.children.iter().copied());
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
    untrack(|| {
        for cleanup in cleanups {
            cleanup();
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
                    retired.push(Box::new(signal.value));
                }
            }
            if let Some(parent) = state.parent {
                if let Some(pstate) = rt.scopes.get_mut(parent) {
                    pstate.children.retain(|c| *c != key);
                }
            }
        }
        if rt.current_scope == Some(scope.0) {
            rt.current_scope = None;
        }
    });
    drop_retired(retired);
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
        // A nested effect run can interleave stamps and let an outer effect
        // subscribe twice; that's harmless (the back-index bookkeeping keeps
        // every entry individually consistent, and `queued` dedups notify).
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
    // O(1) per dep: `swap_remove` at the recorded index, then re-point the
    // back-index of whichever subscription got moved into the hole — which
    // may be another entry of this very effect (its deps were taken above,
    // so patch the local list).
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
                &mut deps
            } else if let Some(eff) = rt.effects.get_mut(moved) {
                &mut eff.deps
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
    guard();
    drop(guard);
    with_rt(|rt| {
        rt.observer = prev_observer;
        rt.current_scope = prev_scope;
    });
}

const FLUSH_LIMIT: usize = 100_000;

fn flush() {
    let already = with_rt(|rt| std::mem::replace(&mut rt.flushing, true));
    if already {
        return;
    }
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
                rt.pending.clear();
                rt.flushing = false;
            });
            panic!(
                "reactive flush exceeded {FLUSH_LIMIT} effect runs — \
                 an effect is writing to a signal it depends on"
            );
        }
    }
    with_rt(|rt| rt.flushing = false);
}

/// Test/embedding hook: true when nothing is scheduled.
pub fn is_quiescent() -> bool {
    with_rt(|rt| rt.pending.is_empty() && !rt.flushing)
}

/// The scope new signals/effects would currently be owned by.
pub(crate) fn current_scope() -> Option<Scope> {
    with_rt(|rt| rt.current_scope.map(Scope))
}

/// Whether `scope` has not been disposed.
pub(crate) fn scope_is_alive(scope: Scope) -> bool {
    with_rt(|rt| rt.scopes.contains_key(scope.0))
}

/// The scope `scope` is a child of, if any.
pub(crate) fn parent_scope(scope: Scope) -> Option<Scope> {
    with_rt(|rt| rt.scopes.get(scope.0).and_then(|s| s.parent).map(Scope))
}

/// Move `scope` (with everything it owns) under `parent`, or to the top
/// level, so that it is disposed with its new parent. Does nothing if
/// `scope` is dead or if `parent` is `scope` itself or one of its
/// descendants; a dead `parent` means the top level.
pub(crate) fn adopt_scope(scope: Scope, parent: Option<Scope>) {
    with_rt(|rt| {
        if !rt.scopes.contains_key(scope.0) {
            return;
        }
        let parent = parent.map(|p| p.0).filter(|p| rt.scopes.contains_key(*p));
        let mut ancestor = parent;
        while let Some(key) = ancestor {
            if key == scope.0 {
                return;
            }
            ancestor = rt.scopes[key].parent;
        }
        if let Some(old) = rt.scopes[scope.0].parent {
            if let Some(state) = rt.scopes.get_mut(old) {
                state.children.retain(|c| *c != scope.0);
            }
        }
        rt.scopes[scope.0].parent = parent;
        if let Some(parent) = parent {
            rt.scopes[parent].children.push(scope.0);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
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
    fn an_adopted_scope_is_disposed_with_its_new_parent() {
        let tick = signal(0);
        let runs = Rc::new(Cell::new(0));
        let (orphan, ()) = create_scope(|| {
            let runs = runs.clone();
            effect(move || {
                tick.get();
                runs.set(runs.get() + 1);
            });
        });
        let (home, ()) = create_scope(|| ());
        adopt_scope(orphan, Some(home));
        assert_eq!(parent_scope(orphan), Some(home));
        // Adopting into its own descendant would make a cycle: ignored.
        adopt_scope(home, Some(orphan));
        assert_eq!(parent_scope(home), None);
        dispose_scope(home);
        assert!(!scope_is_alive(orphan));
        tick.set(1);
        assert_eq!(runs.get(), 1);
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
}
