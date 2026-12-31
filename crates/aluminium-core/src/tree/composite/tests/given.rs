//! What a client gives a control or a text itself: the font, the pointer,
//! a menu, a shortcut, the space around a stack's children. What is given
//! wins over the theme, part by part, and the theme's is back without it.

use super::rows::menu_of;
use super::*;
use crate::protocol::{CursorKind, Figures, FontFamily, FontWeight, Key, Modifiers};
use crate::WidgetId;

const W: WindowId = WindowId(1);

/// A kit whose text is semibold and in a family of its own.
fn lettered() -> DesignKit {
    let mut kit = kit();
    kit.type_scale.family = FontFamily::named("Kit Sans");
    kit.type_scale.regular = FontWeight::SEMIBOLD;
    kit
}

fn themes() -> [ThemeSpec; 2] {
    [ThemeSpec::System, ThemeSpec::Kit(Box::new(lettered()))]
}

/// Node 1, a `kind` that shows "Go", in a window under `theme`.
fn one(theme: &ThemeSpec, kind: &str) -> HeadlessUi {
    let mut ops = vec![app_theme(theme.clone()), create(1, kind)];
    ops.extend(match kind {
        "Text" | "TextInput" | "SecureInput" | "SearchField" => {
            vec![prop(1, "text", text("Go"))]
        }
        "Button" | "Checkbox" => vec![prop(1, "label", text("Go"))],
        "RadioGroup" | "Select" => {
            vec![prop(
                1,
                "items",
                Value::List(vec![text("Go"), text("Stay")]),
            )]
        }
        // One that is pressed takes the focus.
        "Surface" => vec![Op::Listen {
            id: NodeId(1),
            events: EventMask::INVOKED,
        }],
        _ => vec![],
    });
    ops.extend([create(100, "VStack"), slot(100, "children", 1), open(100)]);
    client(&ops)
}

fn give(ui: &mut HeadlessUi, name: &str, value: Value) {
    ui.core().apply_ops(&[prop(1, name, value)]).unwrap();
    ui.flush();
}

/// The widget that shows the text of node 1.
fn shown(ui: &HeadlessUi) -> WidgetId {
    let mut ids: Vec<_> = ui.widgets.keys().copied().collect();
    ids.sort_unstable();
    let words = |id: &WidgetId| ui.widget(*id).text == "Go";
    let choice = |id: &WidgetId| ui.widget(*id).items.first().is_some_and(|i| i == "Go");
    let number = |id: &WidgetId| ui.widget(*id).kind == WidgetKind::NumberInput;
    let first = |is: &dyn Fn(&WidgetId) -> bool| ids.iter().copied().find(|id| is(id));
    first(&words)
        .or_else(|| first(&choice))
        .or_else(|| first(&number))
        .unwrap_or_else(|| panic!("nothing shows it: {}", dump(ui)))
}

type Font = (Option<f32>, FontFamily, Figures);

fn font(ui: &HeadlessUi) -> Font {
    let w = ui.widget(shown(ui));
    (w.font_size, w.font_family, w.figures)
}

const LETTERED: [&str; 7] = [
    "Text",
    "Button",
    "TextInput",
    "SecureInput",
    "Checkbox",
    "RadioGroup",
    "NumberInput",
];

#[test]
fn a_given_font_wins_part_by_part_and_the_themes_comes_back() {
    for theme in themes() {
        for kind in LETTERED {
            let mut ui = one(&theme, kind);
            let at = format!("{kind} under {}", tier(&theme));
            let own = font(&ui);
            give(&mut ui, "fontSize", Value::Number(31.0));
            assert_eq!(font(&ui), (Some(31.0), own.1, own.2), "{at}: size");
            give(&mut ui, "fontFamily", text("Own"));
            let named = FontFamily::named("Own");
            assert_eq!(font(&ui), (Some(31.0), named, own.2), "{at}: family");
            give(&mut ui, "figures", text("Tabular"));
            let all = (Some(31.0), named, Figures::Tabular);
            assert_eq!(font(&ui), all, "{at}: figures");
            give(&mut ui, "fontSize", Value::Null);
            assert_eq!(font(&ui), (own.0, named, Figures::Tabular), "{at}");
            give(&mut ui, "fontFamily", Value::Null);
            assert_eq!(font(&ui), (own.0, own.1, Figures::Tabular), "{at}");
            give(&mut ui, "figures", Value::Null);
            assert_eq!(font(&ui), own, "{at}: all as before");
            // Nothing is no size and no family.
            give(&mut ui, "fontSize", Value::Number(0.0));
            give(&mut ui, "fontFamily", text(" "));
            assert_eq!(font(&ui), own, "{at}: nothing given");
        }
    }
}

#[test]
fn a_size_wins_over_a_role_and_a_control_size_in_any_order() {
    for theme in themes() {
        for size_first in [true, false] {
            let given = [("fontSize", Value::Number(31.0)), ("role", text("Title1"))];
            let mut ui = one(&theme, "Text");
            let mut both = given.to_vec();
            if !size_first {
                both.reverse();
            }
            for (name, value) in both {
                give(&mut ui, name, value);
            }
            assert_eq!(font(&ui).0, Some(31.0));
            let mut ui = one(&theme, "Button");
            for name in ["fontSize", "controlSize", "fontSize"] {
                match name {
                    "fontSize" => give(&mut ui, name, Value::Number(31.0)),
                    _ => give(&mut ui, name, text("Large")),
                }
            }
            assert_eq!(font(&ui).0, Some(31.0));
        }
    }
}

/// The platform's names mean the theme's fonts, where it has them.
#[test]
fn mono_is_the_themes_font_for_code() {
    let mut theme = crate::theme::Theme::aluminium();
    let (sans, mono) = (FontFamily::named("Kit Sans"), FontFamily::named("Kit Mono"));
    theme.type_scale.fonts = crate::theme::FontSlots::new(sans, mono);
    for (kind, name) in [("Text", "text"), ("Button", "label")] {
        let core = UiCore::new(App::new().theme(theme.clone()));
        let mut ui = HeadlessUi::from_core(core, headless_capabilities());
        let ops = [create(1, kind), prop(1, name, text("Go")), open(1)];
        ui.core().apply_ops(&ops).unwrap();
        ui.flush();
        for (given, family, figures) in [
            ("mono", mono, Figures::Proportional),
            ("system", sans, Figures::Proportional),
            ("monoDigits", sans, Figures::Tabular),
            ("Own", FontFamily::named("Own"), Figures::Proportional),
        ] {
            give(&mut ui, "fontFamily", text(given));
            let (_, shown, digits) = font(&ui);
            assert_eq!((shown, digits), (family, figures), "{kind}: {given}");
        }
        // Its digits are tabular by its name, whatever the figures say.
        give(&mut ui, "fontFamily", text("monoDigits"));
        for figures in ["Proportional", "Tabular"] {
            give(&mut ui, "figures", text(figures));
            let (_, shown, digits) = font(&ui);
            assert_eq!(
                (shown, digits),
                (sans, Figures::Tabular),
                "{kind}: {figures}"
            );
        }
        let mut ui = one(&ThemeSpec::System, kind);
        give(&mut ui, "fontFamily", text("mono"));
        assert_eq!(font(&ui).1, FontFamily::Mono, "{kind}");
    }
}

#[test]
fn a_text_has_a_line_height() {
    for theme in themes() {
        let mut ui = one(&theme, "Text");
        let height = |ui: &HeadlessUi| ui.widget(shown(ui)).frame.height;
        let own = height(&ui);
        give(&mut ui, "lineHeight", Value::Number(3.0));
        assert!(height(&ui) > own * 1.5, "{} of {own}", height(&ui));
        give(&mut ui, "lineHeight", Value::Null);
        assert_eq!(height(&ui), own);
    }
}

const POINTED: [&str; 14] = [
    "Text",
    "Button",
    "TextInput",
    "SecureInput",
    "SearchField",
    "Checkbox",
    "RadioGroup",
    "NumberInput",
    "Slider",
    "Switch",
    "Select",
    "ProgressBar",
    "Divider",
    "Surface",
];

/// How many widgets have the pointer `cursor`.
fn pointers(ui: &HeadlessUi, cursor: CursorKind) -> usize {
    ui.widgets.values().filter(|w| w.cursor == cursor).count()
}

#[test]
fn a_cursor_is_given_and_taken_back() {
    for theme in themes() {
        // A surface has no pointer to give.
        for kind in POINTED.into_iter().filter(|kind| *kind != "Surface") {
            let mut ui = one(&theme, kind);
            let at = format!("{kind} under {}", tier(&theme));
            assert_eq!(pointers(&ui, CursorKind::Grab), 0, "{at}");
            give(&mut ui, "cursor", text("Grab"));
            assert!(pointers(&ui, CursorKind::Grab) >= 1, "{at}");
            give(&mut ui, "cursor", Value::Null);
            assert_eq!(pointers(&ui, CursorKind::Grab), 0, "{at}");
        }
    }
}

#[test]
fn a_menu_opens_on_every_control_that_takes_one() {
    for theme in themes() {
        for spec in registry() {
            if !POINTED.contains(&spec.name) || !spec.context_menu {
                continue;
            }
            let mut ui = one(&theme, spec.name);
            let at = format!("{} under {}", spec.name, tier(&theme));
            let having = |ui: &HeadlessUi| {
                let has = ui.widgets.iter().filter(|(_, w)| w.context_menu);
                has.map(|(id, _)| *id).collect::<Vec<_>>()
            };
            assert_eq!(having(&ui), [], "{at}");
            ui.core()
                .apply_ops(&[
                    rows::commands(vec![rows::command("copy", 900)]),
                    menu_of(1, &["copy"]),
                ])
                .unwrap();
            ui.flush();
            let on = having(&ui);
            assert!(!on.is_empty(), "{at}: no menu");
            assert!(ui.request_context_menu(on[0], 1.0, 1.0), "{at}");
            assert!(ui.context_menu.is_some(), "{at}: it does not open");
            ui.dismiss_context_menu();
            ui.core().apply_ops(&[menu_of(1, &[])]).unwrap();
            ui.flush();
            assert_eq!(having(&ui), [], "{at}: taken away");
        }
    }
    let with: Vec<_> = registry()
        .iter()
        .filter(|s| POINTED.contains(&s.name) && s.context_menu)
        .map(|s| s.name)
        .collect();
    assert_eq!(with.len(), 10, "{with:?}");
}

#[test]
fn a_control_reports_the_focus_that_comes_and_goes() {
    for theme in themes() {
        for kind in POINTED {
            let reports = registry()
                .iter()
                .find(|s| s.name == kind)
                .is_some_and(|s| s.events.contains(&"FocusChanged"));
            if !reports {
                assert!(["Text", "ProgressBar", "Divider"].contains(&kind), "{kind}");
                continue;
            }
            let mut ui = one(&theme, kind);
            let listen = Op::Listen {
                id: NodeId(1),
                events: EventMask::FOCUS,
            };
            ui.core().apply_ops(&[listen]).unwrap();
            ui.flush();
            ui.tab(W, true);
            assert!(ui.focused().is_some(), "{kind}: nothing to focus");
            ui.blur();
            ui.flush();
            let events = ui.core().take_app_events();
            let told: Vec<bool> = events
                .into_iter()
                .filter_map(|e| match e {
                    AppEvent::Node {
                        id: NodeId(1),
                        kind: NodeEventKind::FocusChanged(on),
                        ..
                    } => Some(on),
                    _ => None,
                })
                .collect();
            assert_eq!(told, [true, false], "{kind} under {}", tier(&theme));
        }
    }
}

/// Nothing is looked up for a client that listens to no focus, and a listener
/// may come and go while the control is shown.
#[test]
fn focus_looks_nothing_up_without_a_listener() {
    let lookups = || host::FOCUS_LOOKUPS.with(|n| n.replace(0));
    for theme in themes() {
        for kind in POINTED {
            let spec = registry().iter().find(|s| s.name == kind).unwrap();
            if !spec.events.contains(&"FocusChanged") {
                continue;
            }
            let at = format!("{kind} under {}", tier(&theme));
            let mut ui = one(&theme, kind);
            let mut told = |events: Option<EventMask>| {
                if let Some(events) = events {
                    let id = NodeId(1);
                    ui.core().apply_ops(&[Op::Listen { id, events }]).unwrap();
                    ui.flush();
                }
                lookups();
                ui.tab(W, true);
                assert!(ui.focused().is_some(), "{at}: nothing to focus");
                ui.blur();
                ui.flush();
                let events = ui.core().take_app_events();
                let ours = |e: &&AppEvent| {
                    matches!(
                        e,
                        AppEvent::Node {
                            kind: NodeEventKind::FocusChanged(_),
                            ..
                        }
                    )
                };
                (events.iter().filter(ours).count(), lookups())
            };
            assert_eq!(told(None), (0, 0), "{at}: no listener yet");
            assert_eq!(told(Some(EventMask::FOCUS)), (2, 2), "{at}: listened");
            assert_eq!(told(Some(EventMask::NONE)), (0, 0), "{at}: taken away");
            assert_eq!(told(Some(EventMask::FOCUS)), (2, 2), "{at}: again");
        }
    }
}

/// A wrong text is said by what it was given to, and the rest goes on.
#[test]
fn a_shortcut_that_names_no_key_is_said() {
    use crate::tree::composite::keys::LINES;
    LINES.take();
    let mut ui = one(&ThemeSpec::System, "Button");
    give(&mut ui, "shortcut", text("primary+arrow-left"));
    assert_eq!(LINES.take(), Vec::<String>::new());
    give(&mut ui, "shortcut", text("primary+nada"));
    give(&mut ui, "label", text("Again"));
    let said = LINES.take();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].contains("Button's shortcut \"primary+nada\""),
        "{said:?}"
    );

    let keys = Value::List(vec![text("ctrl+nada"), text("ctrl+page-up")]);
    client(&[create(1, "CellGrid"), prop(1, "passThrough", keys), open(1)]);
    let said = LINES.take();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].contains("CellGrid's passThrough \"ctrl+nada\""),
        "{said:?}"
    );
}

#[test]
fn a_shortcut_presses_the_button_until_it_is_taken_away() {
    for theme in themes() {
        let mut ui = one(&theme, "Button");
        let listen = Op::Listen {
            id: NodeId(1),
            events: EventMask::INVOKED,
        };
        ui.core().apply_ops(&[listen]).unwrap();
        ui.flush();
        let pressed = |ui: &mut HeadlessUi, key: char| {
            ui.press_key(W, Key::Character(key), Modifiers::PRIMARY);
            ui.flush();
            let events = ui.core().take_app_events();
            let ours = |e: &&AppEvent| {
                matches!(
                    e,
                    AppEvent::Node {
                        id: NodeId(1),
                        kind: NodeEventKind::Invoked,
                        ..
                    }
                )
            };
            events.iter().filter(ours).count()
        };
        assert_eq!(pressed(&mut ui, 's'), 0);
        give(&mut ui, "shortcut", text("primary+s"));
        assert_eq!(pressed(&mut ui, 's'), 1, "{}", tier(&theme));
        give(&mut ui, "shortcut", text("primary+d"));
        assert_eq!((pressed(&mut ui, 's'), pressed(&mut ui, 'd')), (0, 1));
        // A name that is no key is none.
        give(&mut ui, "shortcut", text("primary+nope"));
        assert_eq!(pressed(&mut ui, 'd'), 0);
        give(&mut ui, "shortcut", Value::Null);
        assert_eq!(pressed(&mut ui, 'd'), 0);
    }
}

/// Where a label that is alone in a `kind` is, in it.
fn inset(kind: &str, padding: Value) -> (f32, f32) {
    let mut ops = vec![create(1, kind), create(2, "Text")];
    ops.extend([prop(2, "text", text("In")), slot(1, "children", 2)]);
    ops.extend([prop(1, "padding", padding), open(1)]);
    let ui = client(&ops);
    let at = ui.widget(ui.find_by_text("In").unwrap()).frame;
    (at.x, at.y)
}

#[test]
fn padding_is_one_length_or_one_for_each_edge() {
    let edges = |of: &[(&str, Value)]| {
        Value::Record(of.iter().map(|(n, v)| (n.to_string(), v.clone())).collect())
    };
    let token = Value::Length(LengthSpec::Space("Related".into(), 2.0));
    for kind in ["VStack", "HStack", "Grid"] {
        let (x, y) = inset(kind, Value::Null);
        let by = |padding: Value| {
            let at = inset(kind, padding);
            (at.0 - x, at.1 - y)
        };
        assert_eq!(by(Value::Number(12.0)), (12.0, 12.0), "{kind}");
        let two = [("left", Value::Number(5.0)), ("top", Value::Number(9.0))];
        assert_eq!(by(edges(&two)), (5.0, 9.0), "{kind}");
        assert_eq!(by(edges(&two[..1])), (5.0, 0.0), "{kind}");
        let related = by(token.clone());
        assert!(related.0 > 0.0 && related.0 == related.1, "{related:?}");
        let mixed = edges(&[("left", token.clone()), ("top", Value::Number(1.0))]);
        assert_eq!(by(mixed), (related.0, 1.0), "{kind}");
    }
}

/// A frame is a thing of the widget's birth on Windows: another widget, with
/// what was typed in it.
#[test]
fn a_field_without_a_frame_is_another_widget_with_its_text() {
    for theme in themes() {
        for kind in ["TextInput", "SecureInput"] {
            let mut ui = one(&theme, kind);
            let at = format!("{kind} under {}", tier(&theme));
            let first = shown(&ui);
            ui.type_text(first, "typed");
            ui.flush();
            let field = |ui: &HeadlessUi| {
                let mut all = ui.widgets.iter().filter(|(_, w)| w.text == "typed");
                *all.next().expect("the text").0
            };
            let dump_before = dump(&ui);
            give(&mut ui, "borderless", Value::Bool(true));
            let bare = field(&ui);
            if theme == ThemeSpec::System {
                assert_ne!(bare, first, "{at}");
            }
            give(&mut ui, "borderless", Value::Bool(false));
            assert_eq!(ui.widget(field(&ui)).text, "typed", "{at}");
            assert_eq!(dump(&ui), dump_before, "{at}");
        }
    }
}
