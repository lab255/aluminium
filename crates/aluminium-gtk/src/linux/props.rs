//! Prop application. Every function here runs while `suppress` is set, so
//! the change notifications GTK emits for programmatic sets never reach the
//! core.

use super::animate::{self, Channel};
use super::canvas::{ShadowStyle, SurfaceStyle};
use super::native::{self, Native};
use super::shape::StrokeStyle;
use super::{dispatch, pointer, Shared, WidgetEntry};
use aluminium_core::protocol::{
    ButtonRole, ButtonStyle, ColorValue, ControlSize, Event, FontFamily, FontWeight, ImageFit,
    PointerMask, Prop, Rect, Rgba, TextAlign, TextTabKey, Truncation, WidgetId, WidgetKind,
};
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use std::rc::Rc;
use std::time::Duration;

/// Stop every running marquee where it is about to start: GTK keeps a pulsing
/// bar moving between pulses, at the pace of the last two, so holding the
/// next pulse alone leaves it moving. Restarted from one pulse, it has no
/// pace and stands still until the timer pulses it again.
pub(super) fn hold_marquees(shared: &super::Shared) {
    let state = shared.state.borrow();
    for entry in state.widgets.values() {
        if let Native::Progress {
            bar,
            pulse: Some(_),
            ..
        } = &entry.native
        {
            bar.set_fraction(0.0);
            bar.pulse();
        }
    }
}

/// Resolve a protocol colour to sRGB: system colours from the GTK theme,
/// for the appearance the windows render (see [`super::palette`]).
pub(super) fn resolve_color(color: ColorValue) -> Rgba {
    match color {
        ColorValue::Rgba(rgba) => rgba,
        ColorValue::System(system) => super::palette::resolve(system),
        other => {
            aluminium_core::unhandled!("gtk", "ColorValue", &other);
            other.placeholder_rgba()
        }
    }
}

pub(super) fn gdk_rgba(color: Rgba) -> gdk::RGBA {
    gdk::RGBA::new(
        f32::from(color.r) / 255.0,
        f32::from(color.g) / 255.0,
        f32::from(color.b) / 255.0,
        f32::from(color.a) / 255.0,
    )
}

/// Apply one prop. Props that don't apply to the widget's kind are ignored,
/// as the contract requires.
pub(super) fn apply(shared: &Rc<Shared>, id: WidgetId, entry: &mut WidgetEntry, prop: Prop) {
    if super::a11y::apply(entry, &prop) {
        sync_pass_through(entry);
        return;
    }
    track_system_color(entry, &prop);
    if matches!(entry.native, Native::Spin(_)) && !matches!(prop, Prop::Value(_)) {
        super::number::changed(shared, id);
    }
    if super::cell_grid::apply_prop(entry, &prop) {
        return;
    }
    if super::pickers::apply_prop(entry, &prop) {
        return;
    }
    if let Native::Table(table) = &entry.native {
        let table = table.clone();
        if super::table::apply_prop(&table, &prop) {
            return;
        }
    }
    match prop {
        // Contract: a programmatic `Text` is held while the input method
        // has marked text in the input.
        Prop::Text(_)
            if matches!(
                entry.native,
                Native::Entry(_) | Native::Password(_) | Native::TextArea { .. }
            ) && super::ime::hold_text(shared, id) => {}
        Prop::Text(text) => match &entry.native {
            Native::Label(label) => {
                label.set_text(&text);
                // GTK keeps a label's text where the app's name is.
                if let Some(name) = &entry.state.a11y_label {
                    label.update_property(&[gtk4::accessible::Property::Label(name)]);
                }
            }
            Native::Button { label, .. } | Native::Check { label, .. } => label.set_text(&text),
            // Controlled-input rule: writing the value the widget already
            // holds would reset the caret, so do nothing.
            Native::Entry(input) => {
                if input.text().as_str() != text {
                    input.set_text(&text);
                }
            }
            Native::Password(input) => {
                if input.text().as_str() != text {
                    input.set_text(&text);
                }
            }
            Native::TextArea { view, .. } => {
                let buffer = view.buffer();
                let (start, end) = buffer.bounds();
                if buffer.text(&start, &end, true).as_str() != text {
                    buffer.set_text(&text);
                }
            }
            // A log's `Text` replaces everything it shows.
            Native::Log(log) => log.set_text(&text),
            _ => {}
        },
        Prop::Placeholder(placeholder) => match &entry.native {
            Native::Entry(input) => input.set_placeholder_text(Some(&placeholder)),
            Native::Password(input) => input.set_placeholder_text(Some(&placeholder)),
            _ => {}
        },
        Prop::Checked(checked) => match &entry.native {
            Native::Check { check, .. } => check.set_active(checked),
            // `set_active` keeps the underlying `state` in sync by default.
            Native::Switch { switch, .. } => switch.set_active(checked),
            _ => {}
        },
        Prop::Value(value) => match &mut entry.native {
            Native::Scale { scale, steps, .. } => {
                // Shown as it is, on a step or not.
                steps.applying.set(true);
                scale.set_value(value);
                steps.applying.set(false);
            }
            // GTK clamps to the adjustment's range, matching the headless
            // reference.
            Native::Spin(field) => field.set_value(value),
            Native::Progress {
                bar,
                value: last,
                min,
                max,
                pulse,
            } => {
                *last = value;
                // While indeterminate the value is only remembered.
                if pulse.is_none() {
                    bar.set_fraction(fraction(*min, *max, value));
                }
            }
            _ => {}
        },
        Prop::Range { min, max } => match &mut entry.native {
            Native::Scale { scale, steps, .. } => {
                // A narrowed range moves the value as the app's own change.
                steps.applying.set(true);
                scale.set_range(min, max);
                steps.applying.set(false);
                // Arrow keys move 1% and Page keys 10% of the real range.
                let span = max - min;
                if span > 0.0 {
                    scale.set_increments(span / 100.0, span / 10.0);
                }
            }
            Native::Progress {
                bar,
                value,
                min: lo,
                max: hi,
                pulse,
            } => {
                *lo = min;
                *hi = max;
                if pulse.is_none() {
                    bar.set_fraction(fraction(min, max, *value));
                }
            }
            // Re-clamps the current value into the new range, silently.
            Native::Spin(field) => field.set_range(min, max),
            _ => {}
        },
        Prop::Enabled(enabled) => {
            entry.state.disabled = !enabled;
            if !enabled {
                pointer::end_on(shared, id);
            }
            if matches!(entry.native, Native::Button { .. }) {
                shared.defaults_dirty.set(true);
            }
            // A calendar's day keeps the keyboard while it cannot be
            // chosen; every other disabled widget gives up focus and keeps
            // its children's values.
            let keeps = matches!(entry.native, Native::Surface { .. })
                && reachable(&entry.state, entry.state.focusable);
            if !enabled && !keeps {
                // A disabled widget cannot keep focus; the loss is
                // reported when the batch ends.
                super::focus::clear_inside(&entry.native.root());
                // Its value is kept from the end of the batch on.
                shared.any_disabled.set(true);
            }
            apply_enabled(entry, enabled)
        }
        Prop::Hidden(hidden) => {
            entry.state.hidden = hidden;
            // A hidden default button is no longer the default; a hidden
            // surface may hold one.
            shared.defaults_dirty.set(true);
            let root = entry.native.root();
            if hidden {
                super::focus::clear_inside(&root);
            }
            // Hides everything parented to it too; nothing is destroyed.
            root.set_visible(!hidden);
        }
        Prop::Tooltip(text) => {
            let root = entry.native.root();
            root.set_tooltip_text((!text.is_empty()).then_some(text.as_str()));
            sync_pass_through(entry);
        }
        Prop::Focusable(on) => {
            if let Native::Surface { canvas, .. } = &entry.native {
                entry.state.focusable = on;
                sync_surface_enabled(canvas, !entry.state.disabled, reachable(&entry.state, on));
                super::a11y::sync_disabled(canvas.upcast_ref());
                canvas.set_focusable(on);
                canvas.set_focus_on_click(on);
                if !on {
                    super::focus::clear_inside(canvas.upcast_ref());
                }
            }
            sync_pass_through(entry);
        }
        Prop::KeyEquivalent(shortcut) => {
            // On a surface: `Capabilities::surface_key_equivalents`.
            if matches!(entry.native, Native::Button { .. } | Native::Surface { .. }) {
                entry.state.key_equivalent = Some(shortcut);
            }
        }
        Prop::ButtonRole(role) => match entry.native {
            Native::Button { .. } => {
                entry.state.button_role = role;
                update_button_classes(entry);
                // Which button is the window's default may have changed.
                super::keys::refresh_default_later(shared, &entry.native.root());
            }
            // `Capabilities::surface_button_roles`: plain Return or Escape
            // clicks it (see `keys`).
            Native::Surface { .. } => entry.state.button_role = role,
            _ => {}
        },
        Prop::ButtonStyle(style) => {
            if matches!(entry.native, Native::Button { .. }) {
                entry.state.button_style = style;
                update_button_classes(entry);
            }
        }
        Prop::ControlSize(size) => {
            entry.state.control_size = size;
            let root = entry.native.root();
            for class in [SMALL_CLASS, LARGE_CLASS] {
                root.remove_css_class(class);
            }
            match size {
                ControlSize::Small => root.add_css_class(SMALL_CLASS),
                ControlSize::Large => root.add_css_class(LARGE_CLASS),
                _ => {}
            }
        }
        Prop::LineLimit(lines) => {
            entry.state.line_limit = lines;
            update_label_layout(entry);
        }
        Prop::Truncation(truncation) => {
            entry.state.truncation = Some(truncation);
            update_label_layout(entry);
        }
        Prop::Selectable(selectable) => {
            if let Native::Label(label) = &entry.native {
                label.set_selectable(selectable);
            }
        }
        Prop::FontSize(size) => {
            entry.font.size = size;
            refresh_font(shared, entry);
        }
        Prop::Bold(bold) => {
            entry.font.weight = if bold {
                FontWeight::BOLD
            } else {
                FontWeight::REGULAR
            };
            refresh_font(shared, entry);
        }
        Prop::FontWeight(weight) => {
            entry.font.weight = weight;
            refresh_font(shared, entry);
        }
        Prop::LineHeight(factor) => {
            entry.font.line_height = factor;
            refresh_font(shared, entry);
        }
        Prop::FontFamily(family) => {
            // An unknown family keeps the current font; the core keeps
            // measuring with it too (`supports_family`).
            if super::font::supports_family(family) {
                entry.font.family = family;
                // A registered family is sent again when it gains a face
                // (`fonts::generation`): what it resolves to may have
                // changed though the prop did not.
                if matches!(family, FontFamily::Named(_)) {
                    entry.font_applied = None;
                }
                refresh_font(shared, entry);
            } else {
                aluminium_core::unhandled!("gtk", "FontFamily", &family);
            }
        }
        Prop::Figures(figures) => {
            entry.font.figures = figures;
            refresh_font(shared, entry);
        }
        Prop::TextColor(color) => {
            // Contract: TextColor applies to labels only; `None` restores
            // the theme colour (the attribute is simply left out).
            if matches!(entry.native, Native::Label(_)) {
                entry.font.color = color.map(resolve_color);
                refresh_font(shared, entry);
            }
        }
        Prop::Wrap(wrap) => {
            if let Native::Label(label) = &entry.native {
                label.set_wrap(wrap);
                entry.state.wrap = wrap;
                update_label_layout(entry);
            }
            if let Native::Log(log) = &entry.native {
                log.set_wrap(wrap);
            }
        }
        Prop::Align(align) => {
            if let Native::Label(label) = &entry.native {
                // `xalign` places a single line inside the allocation;
                // `justify` aligns the lines of a wrapped block. Both are
                // needed for both cases to work.
                let (xalign, justify) = match align {
                    TextAlign::Start => (0.0, gtk4::Justification::Left),
                    TextAlign::Center => (0.5, gtk4::Justification::Center),
                    TextAlign::End => (1.0, gtk4::Justification::Right),
                };
                label.set_xalign(xalign);
                label.set_justify(justify);
            }
        }
        Prop::Source(source) => {
            if let Native::Picture(picture) = &entry.native {
                // Contract: a source that fails to load renders empty and
                // never panics. A file that exists but does not decode gets
                // the same result from GTK itself (with a warning).
                if std::path::Path::new(&source).exists() {
                    picture.set_filename(Some(&source));
                } else {
                    eprintln!("aluminium-gtk: image source not found: {source}");
                    picture.set_filename(None::<&std::path::Path>);
                }
            }
        }
        Prop::Symbol(_) => {
            // SF Symbols are Apple-only: render empty, keep the layout.
            // `Capabilities::symbol_images` stays false.
            if let Native::Picture(picture) = &entry.native {
                picture.set_filename(None::<&std::path::Path>);
            }
        }
        // `Capabilities::icons`: a semantic icon, tinted by `ImageTint`
        // (symbols, which GTK renders empty, ignore the tint;
        // `Capabilities::image_tint` stays false).
        Prop::Icon(icon) => {
            entry.state.icon = icon;
            if let Native::Picture(picture) = &entry.native {
                super::icons::show(picture, icon, entry.state.icon_tint);
            }
        }
        Prop::ImageTint(tint) => {
            let tint = resolve_color(tint);
            entry.state.icon_tint = Some(tint);
            if let (Native::Picture(picture), Some(icon)) = (&entry.native, entry.state.icon) {
                super::icons::show(picture, Some(icon), Some(tint));
            }
        }
        Prop::Fit(fit) => {
            if let Native::Picture(picture) = &entry.native {
                let content_fit = match fit {
                    ImageFit::Contain => gtk4::ContentFit::Contain,
                    ImageFit::Cover => gtk4::ContentFit::Cover,
                    ImageFit::Stretch => gtk4::ContentFit::Fill,
                    other => {
                        aluminium_core::unhandled!("gtk", "ImageFit", &other);
                        return;
                    }
                };
                picture.set_content_fit(content_fit);
            }
        }
        Prop::Indeterminate(on) => {
            if let Native::Progress {
                bar,
                value,
                min,
                max,
                pulse,
            } = &mut entry.native
            {
                if on {
                    if pulse.is_none() {
                        // Pulse once so the marquee shows this frame, then
                        // keep it moving from a timer.
                        bar.pulse();
                        let bar = bar.clone();
                        let weak = Rc::downgrade(shared);
                        *pulse = Some(glib::timeout_add_local(
                            Duration::from_millis(100),
                            move || {
                                // Held for a capture: the marquee stays
                                // where the first pulse put it.
                                if !weak.upgrade().is_some_and(|s| s.timers_held.get()) {
                                    bar.pulse();
                                }
                                glib::ControlFlow::Continue
                            },
                        ));
                    }
                } else if let Some(source) = pulse.take() {
                    source.remove();
                    // Pulsing made GTK forget the fraction; restore it.
                    bar.set_fraction(fraction(*min, *max, *value));
                }
            }
        }
        Prop::Items(items) => {
            if matches!(entry.native, Native::Radio { .. }) {
                rebuild_radio_rows(shared, id, entry, &items);
            } else if let Native::Select {
                drop_down, model, ..
            } = &entry.native
            {
                // Neither the splice's notifications nor the `set_selected`
                // below reach the core (we are under `suppress`), so the
                // clamping is silent, per contract.
                let previous = match drop_down.selected() {
                    // Previously empty: fall back to the first item, like
                    // the headless reference implementation.
                    gtk4::INVALID_LIST_POSITION => 0,
                    position => position,
                };
                let strings: Vec<&str> = items.iter().map(String::as_str).collect();
                model.splice(0, model.n_items(), &strings);
                match strings.len() as u32 {
                    0 => drop_down.set_selected(gtk4::INVALID_LIST_POSITION),
                    count => drop_down.set_selected(previous.min(count - 1)),
                }
            }
        }
        Prop::Selected(index) => match &entry.native {
            Native::Select {
                drop_down, model, ..
            } => {
                let count = model.n_items();
                if count > 0 {
                    drop_down.set_selected(index.min(count as usize - 1) as u32);
                }
            }
            Native::Radio { rows, .. } => {
                // Same silent clamping; the group turns the previously
                // active row off by itself.
                if let Some((row, _)) = rows.get(index.min(rows.len().saturating_sub(1))) {
                    row.set_active(true);
                }
            }
            _ => {}
        },
        Prop::Step(step) => match &entry.native {
            Native::Spin(field) => {
                // Arrows and arrow keys move one step, Page keys ten; the
                // step also sizes the field (see `number`).
                field.set_step(step);
            }
            // Applying it moves nothing (`native::ScaleSteps`).
            Native::Scale { steps, .. } => {
                steps.step.set(if step.is_finite() && step > 0.0 {
                    step
                } else {
                    0.0
                });
            }
            _ => {}
        },
        Prop::Background(value) => update_surface(shared, id, entry, |style| {
            style.background = Some(gdk_rgba(resolve_color(value)))
        }),
        Prop::BorderColor(value) => update_surface(shared, id, entry, |style| {
            style.border = Some(gdk_rgba(resolve_color(value)))
        }),
        Prop::BorderWidth(value) => {
            update_surface(shared, id, entry, |style| style.border_width = value)
        }
        // A later `CornerRadius(r)` means all four corners at `r`.
        Prop::CornerRadius(value) => {
            update_surface(shared, id, entry, |style| style.radii = [value; 4])
        }
        Prop::CornerRadii(radii) => update_surface(shared, id, entry, |style| {
            style.radii = [
                radii.top_left,
                radii.top_right,
                radii.bottom_right,
                radii.bottom_left,
            ]
        }),
        Prop::Shadow(shadow) => update_surface(shared, id, entry, |style| {
            style.shadow = shadow.map(|shadow| ShadowStyle {
                color: gdk_rgba(resolve_color(shadow.color)),
                dx: shadow.offset_x,
                dy: shadow.offset_y,
                blur: shadow.blur,
            })
        }),
        Prop::Opacity(opacity) => {
            if matches!(entry.kind, WidgetKind::Surface | WidgetKind::Shape) {
                let root = entry.native.root();
                let from = root.opacity() as f32;
                let to = opacity.clamp(0.0, 1.0);
                let widget = root.clone();
                animate::change(shared, id, Channel::Opacity, &root, true, move |t| {
                    widget.set_opacity(f64::from(animate::lerp_f32(from, to, t)));
                });
            }
        }
        Prop::Path(path) => {
            if let Native::Shape { shape, .. } = &entry.native {
                shape.set_path(path);
            }
        }
        Prop::Fill(fill) => update_paint(shared, id, entry, |paint| {
            paint.fill = fill.map(|c| gdk_rgba(resolve_color(c)))
        }),
        Prop::Gradient(gradient) => {
            if let Some(bad) = gradient.as_ref().filter(|g| !g.is_valid()) {
                aluminium_core::unhandled!("gtk", "invalid Gradient", bad);
            } else if let Native::Shape { shape, .. } = &entry.native {
                shape.set_gradient(gradient);
            }
        }
        Prop::Stroke(stroke) => update_paint(shared, id, entry, |paint| {
            paint.stroke = stroke.map(|stroke| StrokeStyle {
                color: gdk_rgba(resolve_color(stroke.color)),
                width: stroke.width,
                cap: stroke.cap,
                join: stroke.join,
            })
        }),
        Prop::PointerEvents(mask) => {
            let was = std::mem::replace(&mut entry.state.pointer_mask, mask);
            let pressed = was.contains(PointerMask::PRESS) && !mask.contains(PointerMask::PRESS);
            if pressed || !was.is_empty() && mask.is_empty() {
                pointer::end_on(shared, id);
            }
            refresh_pointer(shared, id, entry);
        }
        Prop::Cursor(cursor) => {
            entry
                .native
                .root()
                .set_cursor_from_name(pointer::cursor_name(cursor));
            entry.state.cursor = Some(cursor);
            sync_pass_through(entry);
        }
        Prop::ContextMenu(on) => {
            set_context_menu(shared, id, entry, on);
            sync_pass_through(entry);
        }
        Prop::Material(_) => {
            // GTK has no blur material; the surface keeps its solid
            // background. `Capabilities::materials` stays false.
        }
        Prop::Clickable(on) => {
            entry.state.clickable = on;
            if !on {
                match entry.state.pointer_mask.contains(PointerMask::PRESS) {
                    true => pointer::unclick(shared, id),
                    false => pointer::end_on(shared, id),
                }
            }
            refresh_pointer(shared, id, entry);
        }
        Prop::AccessibilityActions(actions) => {
            if let Native::Surface { canvas, .. } = &entry.native {
                let weak = Rc::downgrade(shared);
                let ask = move |action| {
                    if let Some(shared) = weak.upgrade() {
                        dispatch(&shared, Event::AccessibilityAction { id, action });
                    }
                };
                canvas.set_actions(actions, Rc::new(ask));
            }
        }
        Prop::Hoverable(on) => {
            set_hoverable(shared, id, entry, on);
            sync_pass_through(entry);
        }
        // Sibling order already draws a backdrop below the later siblings
        // over it (GTK draws children in order).
        Prop::Backdrop(_) => {}
        // `Capabilities::modal_surfaces`: keyboard dispatch stays inside
        // the topmost visible one (see `keys`).
        Prop::Modal(modal) => {
            if let Native::Surface { canvas, .. } = &entry.native {
                canvas.set_modal(modal);
                entry.state.modal = modal;
                // The window's default button may now be behind it.
                super::keys::refresh_default_later(shared, &entry.native.root());
            }
        }
        Prop::ModalToolbar(toolbar) => entry.state.modal_toolbar = toolbar,
        Prop::SurfaceRole(role) => {
            // Declared with libadwaita only, whose stylesheet paints them.
            if let Native::Surface { canvas, .. } = &entry.native {
                for class in super::adw::ROLE_CLASSES {
                    canvas.remove_css_class(class);
                }
                if let Some(class) = role.and_then(super::adw::role_class) {
                    canvas.add_css_class(class);
                }
                // Nothing inside covers the rounded corners of a card or a
                // popover, as in GTK's own.
                let raised = super::adw::casts_own_shadow(canvas.upcast_ref());
                canvas.set_overflow(match raised {
                    true => gtk4::Overflow::Hidden,
                    false => gtk4::Overflow::Visible,
                });
            }
        }
        Prop::SplitPanes(panes) => {
            if let Native::Split(split) = &entry.native {
                split.set_panes(shared, id, panes);
            }
        }
        // GNOME has no per-window divider persistence; the app keeps the
        // positions it is told through `SplitChanged`.
        Prop::SplitAutosave(_) => {}
        // A themed field draws the frame and the focus of the editor in it,
        // which draws neither (`css`).
        Prop::FieldChrome(chrome) => {
            if let Native::Surface { canvas, .. } = &entry.native {
                if chrome {
                    canvas.add_css_class("alu-field-chrome");
                } else {
                    canvas.remove_css_class("alu-field-chrome");
                }
            }
        }
        Prop::Borderless(borderless) => {
            // A flat entry (the theme's `.flat`: no frame or background,
            // its focus outline kept); a text area with no frame whose
            // view paints no background (`alu-plain`, see `css.rs`).
            let flat = |w: &gtk4::Widget| {
                if borderless {
                    w.add_css_class("flat");
                } else {
                    w.remove_css_class("flat");
                }
            };
            match &entry.native {
                Native::Entry(input) => flat(input.upcast_ref()),
                Native::Password(input) => flat(input.upcast_ref()),
                Native::TextArea { scrolled, view, .. } => {
                    scrolled.set_has_frame(!borderless);
                    if borderless {
                        view.add_css_class("alu-plain");
                    } else {
                        view.remove_css_class("alu-plain");
                    }
                }
                _ => {}
            }
        }
        Prop::TextTabKey(tab) => {
            entry.state.tab_key = tab.known();
            if let Native::TextArea { view, .. } = &entry.native {
                view.set_accepts_tab(entry.state.tab_key == TextTabKey::InsertsTab);
            }
        }
        // WS-6E: web and log views.
        Prop::Url(url) => {
            #[cfg(feature = "webkit")]
            if let Native::Web(web) = &entry.native {
                web.load(&url);
            }
            let _ = url;
        }
        Prop::MaxRestarts(max) => {
            #[cfg(feature = "webkit")]
            if let Native::Web(web) = &entry.native {
                web.set_max_restarts(max);
            }
            let _ = max;
        }
        Prop::MaxLines(max) => {
            if let Native::Log(log) = &entry.native {
                log.set_max_lines(max);
            }
        }
        Prop::FollowTail(follow) => {
            if let Native::Log(log) = &entry.native {
                log.set_follow_tail(follow);
            }
        }
        other => aluminium_core::unhandled!("gtk", "Prop", &other),
    }
}

/// `Enabled` on the native control.
fn apply_enabled(entry: &WidgetEntry, enabled: bool) {
    if super::pickers::set_enabled(&entry.native, enabled) {
        return;
    }
    match &entry.native {
        // For `Radio`, the canvas's insensitivity propagates to every
        // row, including rows rebuilt by a later `Items`.
        Native::Button { .. }
        | Native::Entry(_)
        | Native::Password(_)
        | Native::Check { .. }
        | Native::Scale { .. }
        | Native::Select { .. }
        | Native::Switch { .. }
        | Native::Radio { .. }
        | Native::Spin(_) => super::pointer::set_sensitive(&entry.native.root(), enabled),
        // A themed composite (a segmented control drawn as surfaces) is
        // disabled on its surfaces: insensitive, so it takes no input and
        // assistive technology reports it disabled. Its look is the
        // core's (the themed tier draws the disabled colours).
        // A calendar's day stays sensitive to keep the keyboard (the
        // arrows reach it), and is reported disabled all the same.
        Native::Surface { canvas, .. } => {
            sync_surface_enabled(
                canvas,
                enabled,
                reachable(&entry.state, entry.state.focusable),
            );
        }
        Native::TextArea { view, .. } => {
            // Not `set_sensitive` on the scrolled window: that would
            // freeze scrolling too. A disabled area is read-only and
            // skipped by focus traversal; its content stays visible
            // and scrollable.
            view.set_editable(enabled);
            view.set_can_focus(enabled);
            view.set_cursor_visible(enabled);
        }
        _ => {}
    }
    super::a11y::sync_disabled(&entry.native.root());
}

/// Whether a surface keeps the keyboard while disabled: a calendar's
/// focusable day, so the arrows pass through one that cannot be chosen.
/// Every other disabled surface is insensitive and takes no focus.
fn reachable(state: &super::WidgetState, focusable: bool) -> bool {
    focusable && state.a11y_role == Some(aluminium_core::AccessibilityRole::Cell)
}

/// A surface's sensitivity again, once its role is known.
pub(super) fn resync_surface_enabled(entry: &super::WidgetEntry) {
    if let Native::Surface { canvas, .. } = &entry.native {
        let reachable = reachable(&entry.state, entry.state.focusable);
        sync_surface_enabled(canvas, !entry.state.disabled, reachable);
    }
}

/// A surface's sensitivity: insensitive while disabled, unless it is
/// `reachable`; disabled to assistive technology either way.
fn sync_surface_enabled(canvas: &super::canvas::Canvas, enabled: bool, reachable: bool) {
    canvas.set_disabled(!enabled);
    super::pointer::set_sensitive(canvas, enabled || reachable);
}

/// The CSS classes `ControlSize` selects (`css::BASE_RULES` styles them).
pub(super) const SMALL_CLASS: &str = "alu-size-small";
pub(super) const LARGE_CLASS: &str = "alu-size-large";

/// A button's style classes, from its `ButtonStyle` and `ButtonRole`
/// together: the default button and a prominent one are `suggested-action`
/// (GTK's accent-filled button), a destructive one `destructive-action`, a
/// plain one `flat` and a link-styled one `link`.
fn update_button_classes(entry: &WidgetEntry) {
    let Native::Button { button, .. } = &entry.native else {
        return;
    };
    let state = &entry.state;
    let wanted = [
        (
            "suggested-action",
            state.button_style == ButtonStyle::Prominent
                || state.button_role == ButtonRole::Default,
        ),
        (
            "destructive-action",
            state.button_role == ButtonRole::Destructive,
        ),
        // Marks the style itself, which `suggested-action` (also the
        // default button's) cannot tell apart.
        (
            "alu-prominent",
            state.button_style == ButtonStyle::Prominent,
        ),
        ("flat", state.button_style == ButtonStyle::Plain),
        ("link", state.button_style == ButtonStyle::Link),
    ];
    for (class, on) in wanted {
        if on {
            button.add_css_class(class);
        } else {
            button.remove_css_class(class);
        }
    }
}

/// A label's line limit and ellipsizing, from `Wrap`, `LineLimit` and
/// `Truncation` together. Without a `Truncation` prop text that does not
/// fit is clipped at the frame (the protocol default, `Truncation::None`),
/// except that a wrapping label with a line limit ends its last line in
/// "…"; an explicit `Truncation` decides. GTK applies a line limit only to
/// an ellipsizing label; a non-truncating one is clipped by its frame,
/// which the core sized for that many lines.
fn update_label_layout(entry: &WidgetEntry) {
    let Native::Label(label) = &entry.native else {
        return;
    };
    let state = &entry.state;
    use gtk4::pango::EllipsizeMode;
    let ellipsize = match state.truncation {
        Some(Truncation::None) => EllipsizeMode::None,
        Some(Truncation::Middle) => EllipsizeMode::Middle,
        Some(_) => EllipsizeMode::End,
        // The contract's default, `Truncation::None`: text that does not
        // fit is clipped. GTK only honours `lines` while ellipsizing, so
        // the canvas clips a line-limited label after its last line
        // (`canvas::paint_height`).
        None => EllipsizeMode::None,
    };
    label.set_ellipsize(ellipsize);
    // GTK centres the whole layout vertically. A label whose line limit
    // the canvas enforces (no ellipsizing) lays out every line, so centred
    // in a frame sized for its limit its first lines would sit above the
    // frame and be clipped away: it starts at the top instead.
    let clipped = state.wrap && state.line_limit > 0 && ellipsize == EllipsizeMode::None;
    label.set_yalign(if clipped { 0.0 } else { 0.5 });
    label.set_lines(if state.line_limit == 0 {
        -1
    } else {
        state.line_limit.min(i32::MAX as u32) as i32
    });
}

/// Change a surface's style, animated inside a transaction from the style
/// on screen.
fn update_surface(
    shared: &Rc<Shared>,
    id: WidgetId,
    entry: &mut WidgetEntry,
    change: impl FnOnce(&mut SurfaceStyle),
) {
    if let Native::Surface { canvas, style, .. } = &mut entry.native {
        change(style);
        let to = *style;
        let from = canvas.surface_style().unwrap_or(to);
        let target = canvas.clone();
        animate::change(
            shared,
            id,
            Channel::Style,
            canvas.upcast_ref(),
            true,
            move |t| {
                target.set_surface_style(animate::lerp_style(from, to, t));
            },
        );
    }
}

/// Change a shape's fill or stroke, animated inside a transaction.
fn update_paint(
    shared: &Rc<Shared>,
    id: WidgetId,
    entry: &mut WidgetEntry,
    change: impl FnOnce(&mut super::shape::ShapePaint),
) {
    if let Native::Shape { shape, paint } = &mut entry.native {
        change(paint);
        let to = *paint;
        let from = shape.paint();
        let target = shape.clone();
        animate::change(
            shared,
            id,
            Channel::Paint,
            shape.upcast_ref(),
            true,
            move |t| {
                target.set_paint(animate::lerp_paint(from, to, t));
            },
        );
    }
}

/// Pointer handling for a surface or shape after its mask or clickability
/// changed: a widget with a mask gets the pointer controller (which also
/// reports a clickable surface's `Clicked`); a clickable one without a
/// mask keeps the plain click gesture.
fn refresh_pointer(shared: &Rc<Shared>, id: WidgetId, entry: &mut WidgetEntry) {
    if !matches!(entry.kind, WidgetKind::Surface | WidgetKind::Shape) {
        return;
    }
    let mask = entry.state.pointer_mask;
    let clickable = entry.state.clickable && entry.kind == WidgetKind::Surface;
    let root = entry.native.root();
    if mask.is_empty() {
        if let Some(old) = entry.pointer.take() {
            old.remove();
        }
    } else {
        match &entry.pointer {
            Some(existing) => {
                existing.set_mask(mask);
                existing.set_clickable(clickable);
            }
            None => {
                entry.pointer = Some(pointer::Pointer::install(
                    shared, id, &root, mask, clickable,
                ))
            }
        }
    }
    // A shape takes pointer input only while it reports pointer events.
    if entry.kind == WidgetKind::Shape {
        root.set_can_target(mask != PointerMask::NONE || entry.state.context_menu);
    }
    if entry.kind == WidgetKind::Surface {
        set_clickable(shared, id, entry, clickable, mask.is_empty());
        sync_pass_through(entry);
    }
}

/// A surface with no use for the pointer is none of its targets: what is
/// beneath gets it, as the contract has it for a press ("Hit testing"). One
/// that has another use for it (a hover handler, a tooltip) stays one, and
/// its presses are handed on (`pointer::watch_window`). So does one with a
/// name of its own: a screen reader finds what the pointer is over by the
/// same search.
fn sync_pass_through(entry: &WidgetEntry) {
    let Native::Surface { canvas, motion, .. } = &entry.native else {
        return;
    };
    let state = &entry.state;
    let wants = state.clickable
        || !state.pointer_mask.is_empty()
        || state.focusable
        || state.context_menu
        || state.a11y_label.is_some()
        || state
            .cursor
            .is_some_and(|c| pointer::cursor_name(c).is_some())
        || motion.is_some()
        || canvas.has_tooltip();
    canvas.set_pass_through(!wants);
}

/// Object data marking a widget's native root as having a context menu.
const CONTEXT_MENU_KEY: &str = "alu-context-menu";

/// Whether a widget inside `root` (not `root` itself) under `(x, y)` has a
/// context menu of its own: the innermost menu wins.
fn inner_context_menu(root: &gtk4::Widget, x: f64, y: f64) -> bool {
    let mut current = root.pick(x, y, gtk4::PickFlags::DEFAULT);
    while let Some(widget) = current {
        if &widget == root {
            return false;
        }
        if has_context_menu(&widget) {
            return true;
        }
        current = widget.parent();
    }
    false
}

/// Whether `widget` is the native root of a widget with a context menu.
pub(super) fn has_context_menu(widget: &gtk4::Widget) -> bool {
    // SAFETY: the key only ever holds a `bool`.
    unsafe { widget.data::<bool>(CONTEXT_MENU_KEY) }.is_some_and(|p| unsafe { *p.as_ref() })
}

/// `Prop::ContextMenu`: a secondary click (or a touch long press) asks the
/// core for the widget's menu, in place of any menu GTK would show. The
/// gesture runs in the capture phase and claims the press, so a control's
/// own context menu (an entry's) never opens; it leaves the press to a
/// widget inside with a menu of its own, so the innermost menu wins.
fn set_context_menu(shared: &Rc<Shared>, id: WidgetId, entry: &mut WidgetEntry, on: bool) {
    entry.state.context_menu = on;
    let root = entry.native.root();
    // SAFETY: the key only ever holds a `bool`.
    unsafe { root.set_data(CONTEXT_MENU_KEY, on) };
    if entry.kind == WidgetKind::Shape {
        // A shape is not a target by default (see `shape`).
        root.set_can_target(on || entry.state.pointer_mask != PointerMask::NONE);
    }
    // A table asks for its rows' menu itself (`RowMenuRequested`, from its
    // own press handler): the core selects the row first and shows the
    // menu for it. The key above still marks it, so a container's menu
    // leaves its clicks to it.
    if entry.kind == WidgetKind::Table {
        return;
    }
    match (on, entry.context_gesture.take()) {
        (true, Some(existing)) => entry.context_gesture = Some(existing),
        (true, None) => {
            let click = gtk4::GestureClick::new();
            click.set_button(gdk::BUTTON_SECONDARY);
            click.set_propagation_phase(gtk4::PropagationPhase::Capture);
            let weak = Rc::downgrade(shared);
            click.connect_pressed(move |gesture, _, x, y| {
                let inner = gesture
                    .widget()
                    .is_some_and(|w| inner_context_menu(&w, x, y));
                if inner {
                    gesture.set_state(gtk4::EventSequenceState::Denied);
                    return;
                }
                gesture.set_state(gtk4::EventSequenceState::Claimed);
                if let Some(shared) = weak.upgrade() {
                    dispatch(
                        &shared,
                        Event::ContextMenuRequested {
                            id,
                            x: x as f32,
                            y: y as f32,
                        },
                    );
                }
            });
            let press = gtk4::GestureLongPress::new();
            press.set_touch_only(true);
            press.set_propagation_phase(gtk4::PropagationPhase::Capture);
            let weak = Rc::downgrade(shared);
            press.connect_pressed(move |gesture, x, y| {
                let inner = gesture
                    .widget()
                    .is_some_and(|w| inner_context_menu(&w, x, y));
                let shared = weak.upgrade();
                let over = shared.is_some_and(|s| super::touch::is_ended(&s, gesture));
                if inner || over {
                    gesture.set_state(gtk4::EventSequenceState::Denied);
                    return;
                }
                gesture.set_state(gtk4::EventSequenceState::Claimed);
                if let Some(shared) = weak.upgrade() {
                    dispatch(
                        &shared,
                        Event::ContextMenuRequested {
                            id,
                            x: x as f32,
                            y: y as f32,
                        },
                    );
                }
            });
            root.add_controller(press.clone());
            root.add_controller(click.clone());
            entry.context_gesture = Some((click, press));
        }
        (false, Some((click, press))) => {
            root.remove_controller(&click);
            root.remove_controller(&press);
        }
        (false, None) => {}
    }
}

/// A clickable surface reports `Clicked` for every primary-button press and
/// release inside its bounds, including the second press of a double
/// click (which GTK counts as press 2 of one sequence).
fn set_clickable(
    shared: &Rc<Shared>,
    id: WidgetId,
    entry: &mut WidgetEntry,
    on: bool,
    use_gesture: bool,
) {
    let Native::Surface { canvas, click, .. } = &mut entry.native else {
        return;
    };
    // The accessible press action exists whenever the surface is
    // clickable, whoever reports the pointer's clicks.
    if on {
        let weak = Rc::downgrade(shared);
        canvas.set_press_handler(Some(Rc::new(move || {
            if let Some(shared) = weak.upgrade() {
                dispatch(&shared, Event::Clicked { id });
            }
        })));
    } else {
        canvas.set_press_handler(None);
    }
    // With pointer events, the pointer controller reports the clicks.
    let on = on && use_gesture;
    match (on, click.take()) {
        (true, Some(existing)) => *click = Some(existing),
        (true, None) => {
            let gesture = gtk4::GestureClick::new();
            gesture.set_button(gdk::BUTTON_PRIMARY);
            // A finger's tap comes from `touch.rs`, and while a finger presses
            // something in the window the mouse does not.
            let input: Rc<std::cell::RefCell<Option<_>>> = Rc::default();
            // That press ended before: GTK tells of the release last.
            let ended = Rc::new(std::cell::Cell::new(false));
            let (weak, pressed) = (Rc::downgrade(shared), input.clone());
            gesture.connect_begin(move |gesture, finger| {
                let on = weak.upgrade().zip(gesture.widget());
                let its = on.filter(|_| finger.is_none()).and_then(|(shared, on)| {
                    let its = shared.held.input(&on);
                    pointer::take(&shared, &its, id, &on, pointer::Of::Clicks).then_some(its)
                });
                match its {
                    Some(its) => drop(pressed.replace(Some(its))),
                    None => {
                        gesture.set_state(gtk4::EventSequenceState::Denied);
                        // It is still the finger's for GTK, which would let
                        // the mouse press nothing here till that lifts.
                        let gesture = gesture.clone();
                        glib::idle_add_local_full(glib::Priority::HIGH, move || {
                            gesture.reset();
                            glib::ControlFlow::Break
                        });
                    }
                }
            });
            let weak = Rc::downgrade(shared);
            let over = ended.clone();
            gesture.connect_end(move |_, _| {
                let its = input.take();
                over.set(its.as_ref().is_some_and(|its| !its.may_click(id)));
                if let (Some(shared), Some(its)) = (weak.upgrade(), its) {
                    shared.held.give(&its, id);
                }
            });
            let weak = Rc::downgrade(shared);
            gesture.connect_released(move |gesture, _presses, x, y| {
                let inside = gesture.widget().is_some_and(|widget| {
                    x >= 0.0
                        && y >= 0.0
                        && x < f64::from(widget.width())
                        && y < f64::from(widget.height())
                });
                if inside && !ended.get() {
                    if let Some(shared) = weak.upgrade() {
                        dispatch(&shared, Event::Clicked { id });
                    }
                }
            });
            canvas.add_controller(gesture.clone());
            *click = Some(gesture);
        }
        (false, Some(existing)) => {
            canvas.remove_controller(&existing);
        }
        (false, None) => {}
    }
}

/// A hoverable surface reports `HoverChanged` as the pointer enters and
/// leaves it.
fn set_hoverable(shared: &Rc<Shared>, id: WidgetId, entry: &mut WidgetEntry, on: bool) {
    let Native::Surface { canvas, motion, .. } = &mut entry.native else {
        return;
    };
    match (on, motion.take()) {
        (true, Some(existing)) => *motion = Some(existing),
        (true, None) => {
            let controller = gtk4::EventControllerMotion::new();
            let weak = Rc::downgrade(shared);
            controller.connect_enter(move |_, _, _| {
                if let Some(shared) = weak.upgrade() {
                    dispatch(&shared, Event::HoverChanged { id, hovered: true });
                }
            });
            let weak = Rc::downgrade(shared);
            controller.connect_leave(move |_| {
                if let Some(shared) = weak.upgrade() {
                    dispatch(&shared, Event::HoverChanged { id, hovered: false });
                }
            });
            canvas.add_controller(controller.clone());
            *motion = Some(controller);
        }
        (false, Some(existing)) => canvas.remove_controller(&existing),
        (false, None) => {}
    }
}

/// (Re)build a radio group's rows for a new item list. Keeps the current
/// selection while its index is still in range, otherwise clamps to the
/// last item (the first when the group was empty), and never emits
/// `SelectionChanged`.
fn rebuild_radio_rows(
    shared: &Rc<Shared>,
    id: WidgetId,
    entry: &mut WidgetEntry,
    items: &[String],
) {
    let Native::Radio {
        canvas,
        anchor,
        rows,
    } = &mut entry.native
    else {
        return;
    };
    let previous = rows
        .iter()
        .position(|(row, _)| row.is_active())
        .unwrap_or(0);
    for (row, _) in rows.drain(..) {
        canvas.remove(&row);
    }
    for (index, item) in items.iter().enumerate() {
        let label = gtk4::Label::new(Some(item));
        label.set_xalign(0.0);
        let row = gtk4::CheckButton::new();
        row.set_child(Some(&label));
        // Membership in the hidden anchor's group renders (and toggles)
        // the row radio-style.
        row.set_group(Some(anchor));
        let weak = Rc::downgrade(shared);
        row.connect_toggled(move |row| {
            // The row being turned off emits `toggled` too; only the newly
            // active one reports the pick.
            if !row.is_active() {
                return;
            }
            if let Some(shared) = weak.upgrade() {
                dispatch(&shared, Event::SelectionChanged { id, index });
            }
        });
        canvas.put(&row, Rect::default());
        rows.push((row, label));
    }
    if let Some((row, _)) = rows.get(previous.min(items.len().saturating_sub(1))) {
        row.set_active(true);
    }
    // The fresh labels need the font, then their natural sizes are known.
    entry.font_applied = None;
    refresh_font(shared, entry);
    native::place_radio_rows(shared, entry);
    super::a11y::sync_disabled(&entry.native.root());
}

/// Apply the widget's [`FontState`](super::font::FontState) if it changed:
/// Pango attributes where GTK has an attribute API, a shared CSS font class
/// otherwise.
pub(super) fn refresh_font(shared: &Shared, entry: &mut WidgetEntry) {
    if entry.font_applied == Some(entry.font) {
        return;
    }
    entry.font_applied = Some(entry.font);
    let attrs = entry.font.attrs();
    match &mut entry.native {
        Native::Label(label) => label.set_attributes(Some(&attrs)),
        Native::Button { label, .. } | Native::Check { label, .. } => {
            label.set_attributes(Some(&attrs))
        }
        Native::Radio { rows, .. } => {
            for (_, label) in rows.iter() {
                label.set_attributes(Some(&attrs));
            }
        }
        Native::Entry(input) => set_text_attributes(input, &attrs),
        Native::Password(input) => set_text_attributes(input, &attrs),
        Native::Spin(field) => {
            set_text_attributes(field.widget(), &attrs);
            field.set_font(&attrs);
        }
        Native::TextArea {
            view, font_class, ..
        } => set_font_class(shared, view, font_class, &entry.font),
        Native::Select {
            drop_down,
            font_class,
            ..
        } => set_font_class(shared, drop_down, font_class, &entry.font),
        // The app's size and weight, always monospaced.
        Native::Log(log) => {
            let font = super::log_view::LogView::font(&entry.font);
            set_font_class(shared, &log.view, &mut log.font_class, &font);
        }
        _ => {}
    }
}

/// Set attributes on the `GtkText` inside an editable (entries, password
/// entries and spin buttons all delegate to one).
fn set_text_attributes(editable: &impl IsA<gtk4::Editable>, attrs: &gtk4::pango::AttrList) {
    if let Some(text) = editable
        .delegate()
        .and_then(|delegate| delegate.downcast::<gtk4::Text>().ok())
    {
        text.set_attributes(Some(attrs));
    }
}

fn set_font_class(
    shared: &Shared,
    widget: &impl IsA<gtk4::Widget>,
    current: &mut Option<String>,
    font: &super::font::FontState,
) {
    let class = font.css_class();
    if current.as_deref() == Some(class.as_str()) {
        return;
    }
    shared.css.ensure_class(&class, || font.css_declarations());
    if let Some(old) = current.take() {
        widget.remove_css_class(&old);
    }
    widget.add_css_class(&class);
    *current = Some(class);
}

/// Normalized, clamped progress fraction. An empty or inverted range has no
/// meaningful position: show an empty bar rather than divide by zero.
fn fraction(min: f64, max: f64, value: f64) -> f64 {
    let span = max - min;
    if span <= 0.0 {
        return 0.0;
    }
    ((value - min) / span).clamp(0.0, 1.0)
}

/// Most decimals a step sizes the field for (GtkSpinButton treats values
/// closer than 1e-10 as equal).
pub(super) const MAX_DIGITS: u32 = 10;

/// The decimals needed to show every multiple of `step` (0.5 → 1, 0.25 →
/// 2, 1 → 0, 1e-7 → 7), capped at [`MAX_DIGITS`]. Only a width hint for
/// GTK: the display itself shows each value exactly ([`format_number`]).
pub(super) fn step_digits(step: f64) -> u32 {
    let step = step.abs();
    if step == 0.0 || !step.is_finite() {
        return 0;
    }
    (0..MAX_DIGITS)
        .find(|&digits| {
            // A whole number of units at this many decimals, within an
            // absolute tolerance (a relative one grows with the scale until
            // it accepts any remainder, as for 1/3 at 9 digits).
            let scaled = step * 10f64.powi(digits as i32);
            scaled.round() >= 1.0 && (scaled - scaled.round()).abs() < 1e-6
        })
        .unwrap_or(MAX_DIGITS)
}

/// A number-input value as the contract displays it: a plain decimal
/// without trailing zeros (`5`, `2.5`). This is `f64`'s shortest round-trip
/// `Display` (never exponent form), so the text parses back to exactly the
/// stored value: what is shown is what a commit keeps. Negative zero shows
/// as `0`.
pub(super) fn format_number(value: f64) -> String {
    if value == 0.0 {
        return "0".to_owned();
    }
    value.to_string()
}

/// Decimal places in `x`'s shortest round-trip representation (`1` → 0,
/// `0.25` → 2, `1e-10` → 10).
fn decimals(x: f64) -> usize {
    if !x.is_finite() {
        return 0;
    }
    x.abs()
        .to_string()
        .split_once('.')
        .map_or(0, |(_, fraction)| fraction.len())
}

/// The value an arrow or key step moves a number input to: `value ± step`
/// (`delta` steps), clamped to the range, without the binary noise of the
/// sum. It is rounded to the most decimals either operand has, which is
/// exactly the decimal sum (0.2 + 0.1 gives 0.3, not 0.30000000000000004),
/// and never moves a value onto the step grid (0.25 + 1 is 1.25). The same
/// rule as the Win32 backend; the reference backend keeps the noise.
pub(super) fn step_number(value: f64, step: f64, delta: i32, min: f64, max: f64) -> f64 {
    let raw = value + f64::from(delta) * step;
    let digits = decimals(value).max(decimals(step));
    let denoised = if raw.is_finite() {
        format!("{raw:.digits$}").parse().unwrap_or(raw)
    } else {
        raw
    };
    if max > min {
        denoised.max(min).min(max)
    } else {
        min
    }
}

/// Parse typed number-input text. Accepts a decimal point or, when there is
/// no point, a decimal comma; anything else (or a non-finite result) is
/// unparseable.
pub(super) fn parse_number(text: &str) -> Option<f64> {
    let text = text.trim();
    let normalized = if text.contains('.') {
        text.to_owned()
    } else {
        text.replacen(',', ".", 1)
    };
    normalized.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Keep `prop` if it paints a system colour (replacing the last prop of its
/// kind), or forget the last of its kind if it no longer does.
fn track_system_color(entry: &mut WidgetEntry, prop: &Prop) {
    let kind = std::mem::discriminant(prop);
    let props = &mut entry.state.system_props;
    props.retain(|p| std::mem::discriminant(p) != kind);
    if super::palette::uses_system(prop) {
        props.push(prop.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_digits_follow_the_step() {
        assert_eq!(step_digits(1.0), 0);
        assert_eq!(step_digits(10.0), 0);
        assert_eq!(step_digits(0.5), 1);
        assert_eq!(step_digits(0.1), 1);
        assert_eq!(step_digits(0.25), 2);
        assert_eq!(step_digits(0.001), 3);
        assert_eq!(step_digits(0.0000001), 7);
        assert_eq!(step_digits(1.0 / 3.0), MAX_DIGITS);
    }

    #[test]
    fn numbers_display_exactly_without_trailing_zeros() {
        assert_eq!(format_number(5.0), "5");
        assert_eq!(format_number(2.5), "2.5");
        assert_eq!(format_number(-0.0), "0");
        assert_eq!(format_number(-1.25), "-1.25");
        assert_eq!(format_number(0.1234567), "0.1234567");
        assert_eq!(format_number(0.000_000_000_5), "0.0000000005");
        assert_eq!(format_number(1_000_000_000.25), "1000000000.25");
        for value in [0.1 + 0.2, 2.555, 1e-10, 123456.789] {
            assert_eq!(format_number(value).parse::<f64>(), Ok(value));
        }
    }

    #[test]
    fn steps_move_by_the_step_without_binary_noise() {
        assert_eq!(step_number(0.2, 0.1, 1, 0.0, 10.0), 0.3);
        assert_eq!(step_number(0.25, 1.0, 1, 0.0, 10.0), 1.25);
        assert_eq!(step_number(0.75, 1.0, 1, 0.25, 0.75), 0.75);
        assert_eq!(step_number(7.25, 0.5, -1, 0.0, 10.0), 6.75);
        assert_eq!(step_number(0.000_000_000_5, 1e-10, 1, 0.0, 1.0), 6e-10);
    }

    #[test]
    fn typed_numbers_accept_a_point_or_a_comma() {
        assert_eq!(parse_number(" 2.5 "), Some(2.5));
        assert_eq!(parse_number("2,5"), Some(2.5));
        assert_eq!(parse_number("-3"), Some(-3.0));
        assert_eq!(parse_number("abc"), None);
        assert_eq!(parse_number(""), None);
        assert_eq!(parse_number("inf"), None);
        assert_eq!(parse_number("1,000.5"), None);
    }
}
