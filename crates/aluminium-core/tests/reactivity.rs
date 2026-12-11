//! End-to-end core tests: views → mutations → fake native tree → events.
//! These exercise exactly the protocol a real backend sees, with contract
//! validation on every batch.
//!
//! Reactive props, `Dyn`/`show` rebuilds, effects and scope disposal.

mod common;
use common::*;

#[test]
fn initial_create_carries_dynamic_props() {
    // Dynamic props evaluated at mount must be merged into the Create (the
    // headless applier would panic on SetProp-before-Create otherwise; here
    // we just confirm the visible result).
    let ui = app(|| {
        let name = signal("world".to_string());
        Column::new()
            .child(Text::dynamic(move || format!("hello {}", name.get())))
            .into()
    });
    assert!(ui.has_text("hello world"));
}

#[test]
fn dyn_list_add_and_remove() {
    let items = signal(vec!["alpha".to_string(), "beta".to_string()]);
    let mut ui = app(move || {
        Column::new()
            .child(list(
                move || items.get(),
                |_, item| Text::new(item.clone()).into(),
            ))
            .child(Button::new("add").on_click(move || {
                items.update(|v| v.push("gamma".to_string()));
            }))
            .child(Button::new("pop").on_click(move || {
                items.update(|v| {
                    v.pop();
                });
            }))
            .into()
    });
    assert!(ui.has_text("alpha"));
    assert!(ui.has_text("beta"));
    assert!(!ui.has_text("gamma"));

    ui.click("add");
    assert!(ui.has_text("gamma"), "texts: {:?}", ui.texts());

    ui.click("pop");
    assert!(!ui.has_text("gamma"));
    ui.click("pop");
    assert!(!ui.has_text("beta"));
    assert!(ui.has_text("alpha"));
}

#[test]
fn dyn_rebuild_disposes_nested_state() {
    // A signal created inside a Dyn builder must die with the rebuild; the
    // rebuilt view starts fresh.
    let generation = signal(0);
    let mut ui = app(move || {
        Column::new()
            .child(Dyn::new(move || {
                let local = signal(format!("gen {}", generation.get()));
                Column::new()
                    .child(Text::dynamic(move || local.get()))
                    .into()
            }))
            .child(Button::new("bump").on_click(move || generation.update(|g| *g += 1)))
            .into()
    });
    assert!(ui.has_text("gen 0"));
    ui.click("bump");
    assert!(ui.has_text("gen 1"), "texts: {:?}", ui.texts());
    assert!(!ui.has_text("gen 0"));
}

#[test]
fn show_toggles_subtree() {
    let visible = signal(false);
    let mut ui = app(move || {
        Column::new()
            .child(show(move || visible.get(), || Text::new("secret").into()))
            .child(Button::new("toggle").on_click(move || visible.update(|v| *v = !*v)))
            .into()
    });
    assert!(!ui.has_text("secret"));
    ui.click("toggle");
    assert!(ui.has_text("secret"));
    ui.click("toggle");
    assert!(!ui.has_text("secret"));
}

#[test]
fn memo_in_view_avoids_rebuild_churn() {
    // The Dyn depends on the memo, not the raw signal: bumping within the
    // same parity must not recreate the subtree (checked via widget count
    // stability and text identity).
    let n = signal(0);
    let mut ui = app(move || {
        let parity = memo(move || n.get() % 2 == 0);
        Column::new()
            .child(Dyn::new(move || {
                Text::new(if parity.get() { "even" } else { "odd" }).into()
            }))
            .child(Button::new("bump2").on_click(move || n.update(|v| *v += 2)))
            .into()
    });
    assert!(ui.has_text("even"));
    let id_before = ui.find_by_text("even").unwrap();
    ui.click("bump2"); // parity unchanged → no rebuild
    let id_after = ui.find_by_text("even").unwrap();
    assert_eq!(id_before, id_after, "subtree must not have been rebuilt");
}

#[test]
fn nested_dyn_effects_die_with_outer_rebuild() {
    use std::cell::Cell;
    use std::rc::Rc;

    // Tracks how often the inner dynamic-text closure runs.
    let reads = Rc::new(Cell::new(0));
    let outer_dep = signal(0);
    let inner_dep = signal(0);
    let leaked_probe = signal(0);

    let reads2 = reads.clone();
    let mut ui = app(move || {
        let reads3 = reads2.clone();
        Column::new()
            .child(Dyn::new(move || {
                let _ = outer_dep.get(); // outer rebuild dependency
                let reads4 = reads3.clone();
                Column::new()
                    .child(Dyn::new(move || {
                        let _ = inner_dep.get(); // inner rebuild dependency
                        let reads5 = reads4.clone();
                        Text::dynamic(move || {
                            reads5.set(reads5.get() + 1);
                            format!("probe {}", leaked_probe.get())
                        })
                        .into()
                    }))
                    .into()
            }))
            .child(Button::new("inner").on_click(move || inner_dep.update(|v| *v += 1)))
            .child(Button::new("outer").on_click(move || outer_dep.update(|v| *v += 1)))
            .into()
    });

    assert!(ui.has_text("probe 0"));
    // Rebuild the inner Dyn: its new subtree scope must still be owned by
    // the outer subtree's scope chain.
    ui.click("inner");
    // Rebuild the outer Dyn: everything inner must be disposed.
    ui.click("outer");
    let reads_after_outer = reads.get();
    // Poke the signal only the (possibly leaked) old text closure reads.
    leaked_probe.set(1);
    // One live closure (the freshly rebuilt one) may legitimately re-run;
    // the STALE one from before the outer rebuild must not. So the count can
    // grow by at most 1.
    assert!(
        reads.get() <= reads_after_outer + 1,
        "stale dynamic-prop effects survived an outer Dyn rebuild: {} extra runs",
        reads.get() - reads_after_outer
    );
}

#[test]
fn dyn_inside_scroll_keeps_scroll_parenting_after_rebuild() {
    let items = signal(vec!["a".to_string()]);
    let mut ui = app(move || {
        Scroll::new(list(
            move || items.get(),
            |_, s| Text::new(s.clone()).into(),
        ))
        .into()
    });
    let scroll = ui.only(WidgetKind::Scroll);
    ui.click_id(scroll); // no-op event; just proves unknown handlers are safe
    let add = move || items.update(|v| v.push("b".to_string()));
    add();
    // Trigger the flush through a real event path: resize (any event works).
    ui.resize(WindowId(1), 401.0, 300.0);
    for (id, w) in &ui.widgets {
        if w.kind == WidgetKind::Label {
            assert_eq!(
                w.parent,
                aluminium_core::NativeParent::ScrollContent(scroll),
                "label {id} lost scroll parenting after rebuild"
            );
        }
    }
    assert!(ui.has_text("b"), "texts: {:?}", ui.texts());
}

#[test]
fn cleanup_can_touch_own_scope_state() {
    use std::cell::Cell;
    use std::rc::Rc;

    let observed = Rc::new(Cell::new(-1i32));
    let generation = signal(0);
    let obs = observed.clone();
    let mut ui = app(move || {
        let obs = obs.clone();
        Column::new()
            .child(Dyn::new(move || {
                let _ = generation.get();
                // State created inside the Dyn's scope…
                let local = signal(42);
                let obs = obs.clone();
                // …must still be readable (and writable) in the cleanup.
                on_cleanup(move || {
                    obs.set(local.get());
                    local.set(0);
                });
                Text::new("body").into()
            }))
            .child(Button::new("rebuild").on_click(move || generation.update(|g| *g += 1)))
            .into()
    });
    assert_eq!(observed.get(), -1);
    ui.click("rebuild"); // rebuild disposes the old scope -> cleanup runs
    assert_eq!(
        observed.get(),
        42,
        "cleanup could not read own-scope signal"
    );
    ui.request_close(WindowId(1)); // window close disposes the new scope
    assert_eq!(observed.get(), 42);
}

#[test]
fn effect_writing_own_dependency_settles_and_stays_subscribed() {
    use std::cell::Cell;
    use std::rc::Rc;

    let s = signal(1);
    let runs = Rc::new(Cell::new(0));
    {
        let runs = runs.clone();
        // Clamp-style effect: writes the signal it reads, from its FIRST run
        // (outside any flush).
        effect(move || {
            runs.set(runs.get() + 1);
            let v = s.get();
            if v > 0 {
                s.set(0);
            }
        });
    }
    // First run wrote 1 -> 0; the queued re-run observed 0. Still subscribed:
    assert_eq!(s.get_untracked(), 0);
    let after_init = runs.get();
    assert!(after_init >= 2, "self-write re-run did not happen");
    s.set(5); // must still be subscribed and clamp again
    assert_eq!(s.get_untracked(), 0);
    assert!(runs.get() > after_init, "effect lost its subscription");
}

#[test]
fn identical_dynamic_text_refire_is_free() {
    use std::cell::Cell;
    use std::rc::Rc;

    /// Counts measure calls; sizes come from the standard heuristic.
    struct CountingMeasurer(Rc<Cell<usize>>);
    impl aluminium_core::TextMeasurer for CountingMeasurer {
        fn measure(
            &self,
            text: &str,
            style: &aluminium_core::TextStyle,
            max_width: Option<f32>,
        ) -> aluminium_core::Size {
            self.0.set(self.0.get() + 1);
            aluminium_core::HeuristicMeasurer.measure(text, style, max_width)
        }
    }

    let ticks = signal(0_u32);
    let core = UiCore::new(App::new().window(Window::new("static", move || {
        interval(10, move || ticks.update(|n| *n += 1)).detach();
        Text::dynamic(move || {
            ticks.get(); // dependency: the closure re-fires every tick
            "unchanging".to_string()
        })
        .into()
    })));
    let measures = Rc::new(Cell::new(0));
    core.set_measurer(CountingMeasurer(measures.clone()));
    let timer = core
        .init()
        .into_iter()
        .find_map(|mutation| match mutation {
            Mutation::StartTimer { id, .. } => Some(id),
            _ => None,
        })
        .unwrap();

    // The closure re-fires with an identical string: no mutations may be
    // emitted and no re-measure may happen.
    let baseline = measures.get();
    let batch = core.handle_event(Event::Tick { id: timer });
    assert_eq!(batch, Vec::new());
    assert_eq!(measures.get(), baseline, "identical text was re-measured");
}
