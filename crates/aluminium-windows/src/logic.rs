//! Platform-independent arithmetic used by the Win32 backend.
//!
//! None of this touches the `windows` crate, so it compiles and is unit
//! tested on every host, not only on Windows.

use aluminium_core::protocol::{
    ButtonRole, CornerRadii, Key, Modifiers, Rgba, Shortcut, WidgetId, WidgetKind,
};
use aluminium_core::theme::{Band, FocusRingBands, ThemeMetrics};

/// `USER_TIMER_MAXIMUM` from WinUser.h: the longest interval `SetTimer`
/// accepts, in milliseconds.
pub(crate) const USER_TIMER_MAXIMUM: u32 = 0x7FFF_FFFF;

/// `WHEEL_DELTA` from WinUser.h: one wheel notch.
pub(crate) const WHEEL_DELTA: i32 = 120;

/// Logical points -> device pixels at `dpi`.
pub(crate) fn to_px(v: f32, dpi: u32) -> i32 {
    (v * dpi as f32 / 96.0).round() as i32
}

/// Fluent's body size for a system message font whose em is `em` points.
///
/// Fluent's body text is 14px (WinUI's `BodyTextBlockStyle`, 14/20), the
/// size Windows 11's own apps use in place of the 9pt (12px) message font.
/// It is scaled by how far the message font is from that stock 12px, so a
/// larger system text size still enlarges it, and rounded to whole points.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn fluent_body(em: f32) -> f32 {
    const STOCK_MESSAGE_EM: f32 = 12.0;
    const FLUENT_BODY: f32 = 14.0;
    (FLUENT_BODY * em / STOCK_MESSAGE_EM).round()
}

/// Device pixels at `dpi` -> logical points.
pub(crate) fn to_pt(px: i32, dpi: u32) -> f32 {
    px as f32 * 96.0 / dpi.max(1) as f32
}

/// A GDI font height in pixels for a font size in logical points: the
/// contract puts font sizes in the same units as geometry, so this is the
/// same `dpi / 96` conversion as [`to_px`] (never the typographic
/// `dpi / 72`). Negative, so GDI matches the character (em) height rather
/// than the cell height.
pub(crate) fn font_height_px(size_pt: f32, dpi: u32) -> i32 {
    -to_px(size_pt, dpi).max(1)
}

/// The interval to pass to `SetTimer` for a protocol interval of `ms`.
/// Saturates at `USER_TIMER_MAXIMUM` instead of wrapping: a plain `as u32`
/// turns 2^32 ms into 0 (the fastest timer) and other huge values into
/// arbitrary short ones.
pub(crate) fn timer_interval(ms: u64) -> u32 {
    ms.min(u64::from(USER_TIMER_MAXIMUM)) as u32
}

/// Decimal places in `x`'s shortest round-trip decimal representation
/// (what `Display` prints, never in exponent form): `1` → 0, `0.25` → 2,
/// `1e-10` → 10, `0.1 + 0.2` → 17. Exact: no tolerance.
fn decimals(x: f64) -> usize {
    if !x.is_finite() {
        return 0;
    }
    let text = x.abs().to_string();
    text.split_once('.')
        .map_or(0, |(_, fraction)| fraction.len())
}

/// A `NumberInput` value range-clamped as the reference backend does
/// (`f64::clamp` in `headless.rs`); a range with `max <= min` pins the value
/// to `min` instead of panicking.
pub fn clamp_range(value: f64, min: f64, max: f64) -> f64 {
    if max > min {
        value.max(min).min(max)
    } else {
        min
    }
}

/// Display text for a `NumberInput` value, per the contract: a plain
/// decimal without trailing zeros (`5`, `2.5`). This is `f64`'s shortest
/// round-trip `Display` (no exponent form), so the text parses back to
/// exactly the stored value: what is shown is what a commit keeps. Only
/// negative zero is normalised (`0`).
pub fn format_number(value: f64) -> String {
    if value == 0.0 {
        return "0".into();
    }
    value.to_string()
}

/// The value a typed `NumberInput` commit stores and emits: clamped to the
/// range, exactly as the reference backend's `commit_number`, and never
/// rounded to the step grid (a typed 2.555 with step 0.01 stays 2.555; a
/// bound of 0.25 with step 1 stays 0.25).
pub(crate) fn commit_number(value: f64, min: f64, max: f64) -> f64 {
    clamp_range(value, min, max)
}

/// The value an arrow click (`delta` steps) moves a `NumberInput` to: the
/// reference backend's `spin` — `value + delta × step`, clamped to the
/// range — minus binary floating-point stepping noise. The sum is rounded
/// to the most decimals either operand has, which is exactly the decimal
/// sum (0.2 + 0.1 gives 0.3, not 0.30000000000000004); it never moves a
/// value onto the step grid (0.25 + 1 is 1.25, then clamped).
pub fn step_number(value: f64, step: f64, delta: i32, min: f64, max: f64) -> f64 {
    let raw = value + f64::from(delta) * step;
    let digits = decimals(value).max(decimals(step));
    let denoised = if raw.is_finite() {
        format!("{raw:.digits$}").parse().unwrap_or(raw)
    } else {
        raw
    };
    clamp_range(denoised, min, max)
}

/// Accumulates wheel deltas so that high-resolution wheels and precision
/// touchpads, which send deltas far smaller than one notch, still scroll:
/// the sub-pixel remainder carries over to the next message instead of
/// being dropped by integer division.
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WheelAccumulator {
    /// Carried-over scroll, in pixels × `WHEEL_DELTA`. Its sign is the
    /// direction it was accumulated in.
    remainder: i64,
}

impl WheelAccumulator {
    /// The change in scroll offset, in pixels, for one wheel message:
    /// `delta` is the raw signed wheel delta (positive = away from the
    /// user, which scrolls towards the start), `lines` the lines per notch
    /// and `line_px` one line in pixels. Reversing direction discards the
    /// remainder from the other direction.
    pub(crate) fn offset_change(&mut self, delta: i32, lines: u32, line_px: i32) -> i32 {
        if delta == 0 {
            return 0;
        }
        let movement = -i64::from(delta) * i64::from(lines) * i64::from(line_px);
        if movement.signum() == -self.remainder.signum() {
            self.remainder = 0;
        }
        let total = self.remainder + movement;
        let px = total / i64::from(WHEEL_DELTA);
        self.remainder = total % i64::from(WHEEL_DELTA);
        px.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
    }
}

/// Clamp an edit control's selection (UTF-16 offsets) to a new text
/// length, keeping the caret where it was when the text still reaches it.
pub(crate) fn clamp_selection(start: u32, end: u32, len: u32) -> (u32, u32) {
    (start.min(len), end.min(len))
}

/// Pixel rectangles `(x, y, width, height)` for a radio group's rows,
/// relative to the group container, per the contract's row placement: row
/// `i` starts at `i × (row_h + gap)` from the top (computed in logical
/// points and rounded once, so rows never drift onto fractional pitches);
/// each control has its natural size `natural_px`, clamped to the frame
/// width and to the row height (a control's ideal size can include focus
/// padding beyond the text line the core measured; it must not spill out of
/// its row, nor above the container's top edge), is left-aligned, and is
/// centred in its row on an integer offset. A frame taller than the rows
/// leaves the slack at the bottom.
pub(crate) fn radio_row_rects(
    natural_px: &[(i32, i32)],
    row_h_pt: f32,
    gap_pt: f32,
    frame_width_px: i32,
    dpi: u32,
) -> Vec<(i32, i32, i32, i32)> {
    let row_h_px = to_px(row_h_pt, dpi);
    natural_px
        .iter()
        .enumerate()
        .map(|(i, &(w, h))| {
            let top = to_px(i as f32 * (row_h_pt + gap_pt), dpi);
            let h = h.min(row_h_px).max(0);
            let offset = (row_h_px - h) / 2;
            (0, top + offset, w.min(frame_width_px).max(0), h)
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Keyboard dispatch
// ---------------------------------------------------------------------------

// Exercised on macOS only by the reference comparison, which runs off Apple
// platforms (Apple editing keys differ).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
/// What the focused widget does with a key (step 2 of the contract's
/// keyboard dispatch). Off Apple platforms only: the primary modifier is
/// Control and there are no Control text bindings.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FocusedKey {
    /// The control handles the key; nothing else happens.
    Consumed,
    /// The control acts on it (a text input submits on Return, a number
    /// input commits), then dispatch goes on to key equivalents and
    /// button roles.
    ThenContinue,
    /// The control ignores it; dispatch goes on.
    Continue,
}

// Exercised on macOS only by the reference comparison, which runs off Apple
// platforms (Apple editing keys differ).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
/// How the focused widget of `kind` treats `key` with `modifiers`, per the
/// contract's keyboard dispatch (and `HeadlessUi::press_key`). Focusable
/// surfaces are handled separately: they report every key.
pub fn focused_key(kind: WidgetKind, key: Key, modifiers: Modifiers) -> FocusedKey {
    use FocusedKey::*;
    let plain = modifiers.is_empty();
    let text_entry = matches!(
        kind,
        WidgetKind::TextInput
            | WidgetKind::SecureInput
            | WidgetKind::TextArea
            | WidgetKind::NumberInput
    );
    if text_entry && is_editing_key(key, modifiers) {
        return Consumed;
    }
    match kind {
        WidgetKind::TextArea if key == Key::Enter && !modifiers.has_control_or_meta() => Consumed,
        WidgetKind::TextInput | WidgetKind::SecureInput if key == Key::Enter && plain => {
            ThenContinue
        }
        // The EDIT commits its typed value on Return; the reference has no
        // event for that, and dispatch continues.
        WidgetKind::NumberInput if key == Key::Enter && plain => ThenContinue,
        WidgetKind::Button | WidgetKind::Checkbox | WidgetKind::Switch
            if key == Key::Space && plain =>
        {
            Consumed
        }
        WidgetKind::Slider | WidgetKind::Select | WidgetKind::RadioGroup
            if matches!(
                key,
                Key::ArrowLeft
                    | Key::ArrowRight
                    | Key::ArrowUp
                    | Key::ArrowDown
                    | Key::Home
                    | Key::End
                    | Key::PageUp
                    | Key::PageDown
                    | Key::Space
            ) =>
        {
            Consumed
        }
        _ => Continue,
    }
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
/// Whether the page with the focus has `key` before the window does: what one
/// types and edits with, Space and Return. It does not say whether it used them.
pub fn page_owns(key: Key, modifiers: Modifiers) -> bool {
    let edits = focused_key(WidgetKind::TextArea, key, modifiers) == FocusedKey::Consumed;
    let presses = matches!(key, Key::Enter | Key::Space);
    edits || (presses && (modifiers | Modifiers::SHIFT) == Modifiers::SHIFT)
}

/// F6 goes to the next part of a window, and with Shift to the one before.
/// Whether it goes back, if `key` is that.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn next_part(key: Key, modifiers: Modifiers) -> Option<bool> {
    match modifiers {
        _ if key != Key::F(6) => None,
        Modifiers::NONE => Some(false),
        Modifiers::SHIFT => Some(true),
        _ => None,
    }
}

// Exercised on macOS only by the reference comparison, which runs off Apple
// platforms (Apple editing keys differ).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
/// Keys a focused text-entry control consumes, off Apple platforms: plain
/// or shifted characters and Space; caret movement and deletion with any
/// modifiers; Control+A, C, V, X, Z and Y, with or without Shift; Control+Insert and
/// Shift+Insert, which copy and paste.
fn is_editing_key(key: Key, modifiers: Modifiers) -> bool {
    let shift_only = (modifiers | Modifiers::SHIFT) == Modifiers::SHIFT;
    match key {
        Key::Character(_) if shift_only => true,
        Key::Character(c) => {
            let primary = Modifiers::CONTROL;
            (modifiers == primary || modifiers == (primary | Modifiers::SHIFT))
                && matches!(c, 'a' | 'c' | 'v' | 'x' | 'z' | 'y')
        }
        Key::Insert => modifiers == Modifiers::CONTROL || modifiers == Modifiers::SHIFT,
        Key::Space => shift_only,
        Key::Backspace
        | Key::Delete
        | Key::ArrowLeft
        | Key::ArrowRight
        | Key::ArrowUp
        | Key::ArrowDown
        | Key::Home
        | Key::End
        | Key::PageUp
        | Key::PageDown => true,
        _ => false,
    }
}

/// The platform's multi-click count for pointer presses: a press counts on
/// from the previous one when it is of the same button, within the
/// double-click time (`GetDoubleClickTime`) and within the double-click
/// rectangle (`SM_CXDOUBLECLK` by `SM_CYDOUBLECLK`) centred on it.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ClickCounter {
    last: Option<LastPress>,
}

#[derive(Clone, Copy, Debug)]
struct LastPress {
    time: u32,
    x: i32,
    y: i32,
    button: u8,
    count: u32,
}

impl ClickCounter {
    /// Count a press of `button` at device pixel `(x, y)` at message time
    /// `time` (milliseconds, wrapping). `limits` is the double-click time
    /// and rectangle size.
    pub(crate) fn press(
        &mut self,
        time: u32,
        (x, y): (i32, i32),
        button: u8,
        (max_ms, width, height): (u32, i32, i32),
    ) -> u32 {
        let count = match self.last {
            Some(last)
                if last.button == button
                    && time.wrapping_sub(last.time) <= max_ms
                    && (x - last.x).abs() <= width / 2
                    && (y - last.y).abs() <= height / 2 =>
            {
                last.count + 1
            }
            _ => 1,
        };
        self.last = Some(LastPress {
            time,
            x,
            y,
            button,
            count,
        });
        count
    }

    /// The count of the press in progress (its `Up` repeats it).
    pub(crate) fn current(&self) -> u32 {
        self.last.map_or(1, |l| l.count)
    }
}

/// A push button as keyboard dispatch sees it, native or drawn on a surface:
/// visible and enabled ones only, in document order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct KeyButton {
    pub id: WidgetId,
    pub equivalent: Option<Shortcut>,
    pub role: ButtonRole,
    /// Hidden from assistive technology: no button to a user, but the surface
    /// that has a popover's Escape.
    pub unseen: bool,
}

/// WCAG relative luminance of an opaque colour.
fn luminance(c: aluminium_core::protocol::Rgba) -> f64 {
    let ch = |v: u8| {
        let v = f64::from(v) / 255.0;
        if v <= 0.039_28 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * ch(c.r) + 0.7152 * ch(c.g) + 0.0722 * ch(c.b)
}

/// The WCAG contrast ratio of two opaque colours.
pub(crate) fn contrast_ratio(
    a: aluminium_core::protocol::Rgba,
    b: aluminium_core::protocol::Rgba,
) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// Text on an accent fill (Fluent's `TextOnAccentFillColorPrimary`):
/// white, or black where the fill is too light for white to reach 4.5:1
/// and black contrasts more.
pub(crate) fn text_on(fill: aluminium_core::protocol::Rgba) -> aluminium_core::protocol::Rgba {
    use aluminium_core::protocol::Rgba;
    let (white, black) = (Rgba::rgb(255, 255, 255), Rgba::rgb(0, 0, 0));
    if contrast_ratio(white, fill) >= 4.5
        || contrast_ratio(white, fill) >= contrast_ratio(black, fill)
    {
        white
    } else {
        black
    }
}

/// The first of `colors` that stands out from `fill` as a line has to
/// (3:1), or the one that does most. A translucent one counts as it looks
/// on the fill.
pub fn readable_on<const N: usize>(fill: Rgba, colors: [Rgba; N]) -> Rgba {
    let ratio = |c: &Rgba| {
        let over = |c: u8, under: u8, a: u8| {
            let a = f32::from(a) / 255.0;
            (f32::from(c) * a + f32::from(under) * (1.0 - a)).round() as u8
        };
        let shown = Rgba::rgb(
            over(c.r, fill.r, c.a),
            over(c.g, fill.g, c.a),
            over(c.b, fill.b, c.a),
        );
        contrast_ratio(shown, fill)
    };
    let most = colors.iter().max_by(|a, b| ratio(a).total_cmp(&ratio(b)));
    *colors
        .iter()
        .find(|c| ratio(c) >= 3.0)
        .or(most)
        .unwrap_or(&fill)
}

/// An alert's default button (Return), as an index into `roles` (the
/// buttons as sent): the `Default` button, or none, and Return then
/// presses nothing and the alert stays up (the contract's "Alerts"), not
/// even the `Cancel` button. A `Destructive` button is never the default.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn alert_default(roles: &[ButtonRole]) -> Option<usize> {
    roles.iter().position(|r| *r == ButtonRole::Default)
}

/// The button a key activates after the focused widget passed on it
/// (steps 3 and 4): the first button whose key equivalent matches exactly,
/// else, for plain Return or Escape, the first `Default` or `Cancel`
/// button. (Keyboard dispatch puts the menu-shortcut step between the
/// two halves, [`equivalent_button`] and [`role_button`].)
#[cfg(test)]
pub(crate) fn activated_button(
    buttons: &[KeyButton],
    key: Key,
    modifiers: Modifiers,
) -> Option<WidgetId> {
    equivalent_button(buttons, key, modifiers).or_else(|| role_button(buttons, key, modifiers))
}

/// Step 3: the first button whose `KeyEquivalent` is exactly the key.
pub fn equivalent_button(
    buttons: &[KeyButton],
    key: Key,
    modifiers: Modifiers,
) -> Option<WidgetId> {
    let shortcut = Shortcut::new(key, modifiers);
    buttons
        .iter()
        .find(|b| b.equivalent == Some(shortcut))
        .map(|b| b.id)
}

/// Step 4: plain Return activates the `Default` button, plain Escape the
/// `Cancel` button.
pub fn role_button(buttons: &[KeyButton], key: Key, modifiers: Modifiers) -> Option<WidgetId> {
    let role = match (key, modifiers.is_empty()) {
        (Key::Enter, true) => ButtonRole::Default,
        (Key::Escape, true) => ButtonRole::Cancel,
        _ => return None,
    };
    let mut with_role = buttons.iter().filter(|b| b.role == role);
    let unseen = with_role.clone().rev().find(|b| b.unseen);
    unseen.or_else(|| with_role.next()).map(|b| b.id)
}

/// The protocol key for a Win32 virtual-key code. `mapped` is the
/// unshifted character the keyboard layout gives the key
/// (`MapVirtualKeyW(vk, MAPVK_VK_TO_CHAR)`), used for keys that are not
/// letters, digits or named keys. Letters are lower case, per the protocol.
pub(crate) fn key_from_vk(vk: u16, mapped: Option<char>) -> Option<Key> {
    Some(match vk {
        0x0D => Key::Enter,
        0x09 => Key::Tab,
        0x20 => Key::Space,
        0x1B => Key::Escape,
        0x08 => Key::Backspace,
        0x2D => Key::Insert,
        0x2E => Key::Delete,
        0x25 => Key::ArrowLeft,
        0x27 => Key::ArrowRight,
        0x26 => Key::ArrowUp,
        0x28 => Key::ArrowDown,
        0x24 => Key::Home,
        0x23 => Key::End,
        0x21 => Key::PageUp,
        0x22 => Key::PageDown,
        0x70..=0x87 => Key::F((vk - 0x70 + 1) as u8),
        0x41..=0x5A => Key::Character(char::from(vk as u8).to_ascii_lowercase()),
        0x30..=0x39 => Key::Character(char::from(vk as u8)),
        // Modifier keys themselves, and keys with no character.
        _ => {
            let c = mapped.filter(|c| !c.is_control() && *c != ' ')?;
            Key::Character(c.to_lowercase().next().unwrap_or(c))
        }
    })
}

/// A theme's focus ring in whole pixels at `scale`: the core's bands
/// (`FocusRingBands::within`), each at least a pixel wide, the keyline as
/// far from the ring as the theme has it. Its `depth()` is what a control
/// keeps clear at its edge.
pub(crate) fn ring_px(metrics: &ThemeMetrics, scale: f32) -> FocusRingBands {
    let mut bands = FocusRingBands::within(metrics);
    let px = |v: f32| (v * scale).round();
    let snapped = |from: f32, band: Band| Band::new(from, from + px(band.width()).max(1.0));
    let ring = snapped(px(bands.ring.outer), bands.ring);
    bands.keyline = bands
        .keyline
        .map(|k| snapped(ring.inner + px(k.outer - bands.ring.inner), k));
    bands.ring = ring;
    bands
}

/// The pixels a ring in a box of `(w, h)` with corners of `radii` touches,
/// from `band.outer` to `band.inner` in from the edge: left, top, width and
/// height, by runs of rows. The window a ring is painted in has this shape,
/// so that it covers nothing else.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn ring_cover(
    (w, h): (i32, i32),
    radii: CornerRadii,
    band: Band,
) -> Vec<(i32, i32, i32, i32)> {
    // How far in a corner's arc is at `off` from the edge it starts at.
    let arc = |radius: f32, off: f32| match radius - off {
        dy if dy > 0.0 => radius - (radius * radius - dy * dy).max(0.0).sqrt(),
        _ => 0.0,
    };
    // The columns inside the outline `by` in from the edge, of what lies
    // between `above` and `below` the two edges.
    let across = |by: f32, above: f32, below: f32| {
        let r = |radius: f32| (radius - by).max(0.0);
        let left = arc(r(radii.top_left), above).max(arc(r(radii.bottom_left), below));
        let right = arc(r(radii.top_right), above).max(arc(r(radii.bottom_right), below));
        (by + left, w as f32 - by - right)
    };
    let row = |y: i32| {
        let (top, bottom) = (y as f32, (y + 1) as f32);
        let from = |by: f32| (top - by, h as f32 - by - bottom);
        // Touched: where the outer outline is widest in this row.
        let (above, below) = from(band.outer);
        if above <= -1.0 || below <= -1.0 {
            return [(0, 0); 2];
        }
        let (l, r) = across(band.outer, above + 1.0, below + 1.0);
        let (l, r) = (l.floor().max(0.0) as i32, (r.ceil() as i32).min(w));
        // Clear of it: where the inner one is narrowest.
        let (above, below) = from(band.inner);
        let (il, ir) = across(band.inner, above, below);
        let (il, ir) = (il.ceil() as i32, ir.floor() as i32);
        match above >= 0.0 && below >= 0.0 && il < ir {
            true => [(l, il), (ir, r)],
            false => [(l, r), (0, 0)],
        }
    };
    let mut cover = Vec::new();
    let mut y = 0;
    while y < h {
        let now = row(y);
        let rows = (y..h).take_while(|y| row(*y) == now).count() as i32;
        let runs = now.into_iter().filter(|(from, to)| from < to);
        cover.extend(runs.map(|(from, to)| (from, y, to - from, rows)));
        y += rows;
    }
    cover
}

/// `radii` in pixels.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn radii_px(radii: CornerRadii, scale: f32) -> CornerRadii {
    CornerRadii::new(
        radii.top_left * scale,
        radii.top_right * scale,
        radii.bottom_right * scale,
        radii.bottom_left * scale,
    )
}

/// How a wide shadow fades: a stop's place, 0 at the centre of a corner's
/// arc `radius` pixels inside the shape's edge and 1 at `spread` outside
/// it, and its opacity. As opaque as `alpha` allows `spread` inside the
/// edge, half of it at the edge, nothing at the end, with no step between.
pub(crate) fn shadow_ramp(radius: f32, spread: f32, alpha: f32) -> Vec<(f32, f32)> {
    const STOPS: u8 = 16;
    let (length, inside) = (radius + spread, radius.min(spread));
    (0..=STOPS)
        .map(|i| {
            // The distance outside the edge.
            let d = -inside + (inside + spread) * f32::from(i) / f32::from(STOPS);
            let t = ((spread - d) / (2.0 * spread)).clamp(0.0, 1.0);
            ((d + radius) / length, alpha * t * t * (3.0 - 2.0 * t))
        })
        .collect()
}

/// The rounded rectangles that approximate a shadow blurred by `blur`
/// (pixels) at opacity `alpha`: `(spread, alpha)` per layer, each the
/// shape grown by `spread` (negative shrinks it) and filled at that alpha
/// over the layers before it. The layers stack to `alpha` in the middle,
/// about half of it at the shape's edge, and fade out `blur / 2` beyond it,
/// as a Gaussian of deviation `blur / 2` does. No blur is one layer.
pub(crate) fn shadow_layers(blur: f32, alpha: f32) -> Vec<(f32, f32)> {
    let alpha = alpha.clamp(0.0, 1.0);
    if !(blur.is_finite() && blur >= 1.0) {
        return vec![(0.0, alpha)];
    }
    let count = (blur.round() as usize).clamp(2, 16);
    // Each layer's alpha so that `count` of them stack to `alpha`.
    let each = 1.0 - (1.0 - alpha).powf(1.0 / count as f32);
    (0..count)
        .map(|i| {
            let t = (i as f32 + 0.5) / count as f32;
            (blur * (0.5 - t), each)
        })
        .collect()
}

/// The progress (0 to 1) of an animation along `curve` at time fraction
/// `t` (0 to 1): the CSS cubic Béziers `ease-in` (0.42, 0, 1, 1),
/// `ease-out` (0, 0, 0.58, 1) and `ease-in-out` (0.42, 0, 0.58, 1), which
/// Core Animation's named timing functions also use.
pub(crate) fn curve_progress(curve: aluminium_core::protocol::AnimationCurve, t: f32) -> f32 {
    use aluminium_core::protocol::AnimationCurve as C;
    let t = if t.is_finite() {
        t.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let (x1, y1, x2, y2) = match curve {
        C::Linear => return t,
        C::EaseIn => (0.42, 0.0, 1.0, 1.0),
        C::EaseOut => (0.0, 0.0, 0.58, 1.0),
        _ => (0.42, 0.0, 0.58, 1.0),
    };
    let bezier = |a: f32, b: f32, s: f32| {
        let r = 1.0 - s;
        3.0 * r * r * s * a + 3.0 * r * s * s * b + s * s * s
    };
    // x(s) is increasing on [0, 1]: bisect for the s where x(s) = t.
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..30 {
        let mid = (lo + hi) / 2.0;
        if bezier(x1, x2, mid) < t {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    bezier(y1, y2, (lo + hi) / 2.0)
}

/// `a` to `b` at progress `p`.
pub(crate) fn lerp(a: f32, b: f32, p: f32) -> f32 {
    a + (b - a) * p
}

/// One 8-bit channel from `a` to `b` at progress `p`, rounded.
pub(crate) fn lerp_u8(a: u8, b: u8, p: f32) -> u8 {
    lerp(f32::from(a), f32::from(b), p)
        .round()
        .clamp(0.0, 255.0) as u8
}

/// A new window's measuring DPI and the backing scale its creation still
/// owes the core, given the DPI it was created at and the one it has once
/// placed. A placement on a display of another DPI already reported its
/// scale (`WM_DPICHANGED`, during the placement): the window measures at
/// the display's DPI and nothing older is reported after it. Otherwise a
/// scale other than 1 is reported once, as the contract asks.
pub(crate) fn creation_scale(created_dpi: u32, placed_dpi: u32) -> (u32, Option<f32>) {
    let report =
        (placed_dpi == created_dpi && placed_dpi != 96).then_some(placed_dpi as f32 / 96.0);
    (placed_dpi, report)
}

/// Whether text is measured at `dpi` from now on, with a window's content
/// placed at it: at the first place it has, and when its scale is another than
/// it was placed at `last`. A window that is only resized does not take the
/// measuring from the one that had it last.
pub(crate) fn takes_scale(last: Option<u32>, dpi: u32) -> bool {
    last != Some(dpi)
}

/// The top of a window's visible frame after it grew to `height` (its menu
/// bar attached), given its top before and the work area's `(top,
/// bottom)`: where it was, unless it was inside the work area and now
/// reaches past its bottom; then up by as much, never above its top.
pub(crate) fn grown_top(top: i32, bottom_before: i32, height: i32, work: (i32, i32)) -> i32 {
    let (work_top, work_bottom) = work;
    if bottom_before > work_bottom || top + height <= work_bottom {
        return top;
    }
    (work_bottom - height).max(work_top).min(top)
}

/// A rectangle in screen pixels: `(left, top, right, bottom)`.
pub(crate) type PxRect = (i32, i32, i32, i32);

/// Where a status item's popover window's visible frame goes, `size`
/// pixels, for the tray icon at `icon` on a monitor whose whole area is
/// `monitor` and whose work area is `work`: its left edge at the icon's,
/// above the icon when the icon is in the monitor's lower half (a taskbar
/// at the bottom), below it otherwise, and then inside the work area (a
/// window larger than it keeps its top-left corner there). A taskbar at
/// the left or right edge puts the window beside it, by the same clamp.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn status_popover_origin(
    icon: PxRect,
    size: (i32, i32),
    monitor: PxRect,
    work: PxRect,
) -> (i32, i32) {
    let (w, h) = size;
    let lower_half = icon.1 + icon.3 > monitor.1 + monitor.3;
    let y = if lower_half { icon.1 - h } else { icon.3 };
    let x = icon.0.min(work.2 - w).max(work.0);
    let y = y.min(work.3 - h).max(work.1);
    (x, y)
}

/// `NumberInput` cases shared by the reference-backend comparisons here and
/// in the native tests: a typed value, the range and the step.
#[cfg(test)]
pub(crate) const NUMBER_CASES: [(f64, f64, f64, f64); 10] = [
    (0.25, 0.25, 0.75, 1.0),
    (0.75, 0.25, 0.75, 1.0),
    (0.5, 0.25, 0.75, 1.0),
    (1_000_000_000.25, 0.0, 2e9, 1.0),
    (0.2, 0.0, 10.0, 0.1),
    (0.000_000_000_5, 0.0, 1.0, 0.000_000_000_1),
    (2.555, 0.0, 10.0, 0.01),
    (-3.0, -5.0, 5.0, 2.5),
    (12.0, 0.0, 10.0, 1.0),
    (-1.0, 0.0, 10.0, 0.5),
];

#[cfg(test)]
mod tests {
    /// A status item's popover sits on the taskbar's side of the work area,
    /// its left edge at the icon's, wherever the taskbar is.
    #[test]
    fn a_status_popover_hangs_from_its_tray_icon_inside_the_work_area() {
        use super::status_popover_origin as origin;
        let monitor = (0, 0, 1920, 1080);
        let size = (320, 240);
        // Taskbar at the bottom, 48 px: above the icon, at the work area's
        // bottom edge.
        let work = (0, 0, 1920, 1032);
        assert_eq!(
            origin((1500, 1040, 1524, 1064), size, monitor, work),
            (1500, 792)
        );
        // An icon near the right edge: kept inside.
        assert_eq!(
            origin((1880, 1040, 1904, 1064), size, monitor, work),
            (1600, 792)
        );
        // Taskbar at the top: below the icon.
        let work = (0, 48, 1920, 1080);
        assert_eq!(
            origin((1500, 12, 1524, 36), size, monitor, work),
            (1500, 48)
        );
        // Taskbar at the right edge: beside it, at the icon's height.
        let work = (0, 0, 1872, 1080);
        assert_eq!(
            origin((1884, 900, 1908, 924), size, monitor, work),
            (1552, 660)
        );
        assert_eq!(
            origin((1884, 100, 1908, 124), size, monitor, work),
            (1552, 124)
        );
        // A second monitor to the left, with negative coordinates.
        let (monitor, work) = ((-1280, 0, 0, 1024), (-1280, 0, 0, 976));
        assert_eq!(
            origin((-200, 984, -176, 1008), size, monitor, work),
            (-320, 736)
        );
        // A window larger than the work area keeps its top-left corner in.
        let work = (0, 0, 1920, 1032);
        assert_eq!(
            origin(
                (1500, 1040, 1524, 1064),
                (2000, 1200),
                monitor_of(work),
                work
            ),
            (0, 0)
        );
    }

    fn monitor_of(work: super::PxRect) -> super::PxRect {
        (work.0, work.1, work.2, work.3 + 48)
    }

    /// Placed on a display of another DPI during creation: the scale the
    /// placement reported is the last word, and the window measures at
    /// the display's DPI (not the DPI it was created at).
    #[test]
    fn a_window_placed_on_another_dpi_keeps_the_placed_scale() {
        use super::creation_scale;
        assert_eq!(creation_scale(144, 96), (96, None), "150% to 100%");
        assert_eq!(creation_scale(96, 144), (144, None), "100% to 150%");
        assert_eq!(creation_scale(120, 144), (144, None), "125% to 150%");
        assert_eq!(
            creation_scale(144, 144),
            (144, Some(1.5)),
            "stayed: reported"
        );
        assert_eq!(creation_scale(96, 96), (96, None), "1: nothing to report");
    }

    /// Text is measured at the scale of the window that opened or was rescaled
    /// last; one that is only resized does not take that over.
    #[test]
    fn text_is_measured_at_the_scale_that_changed_last() {
        use super::takes_scale;
        assert!(takes_scale(None, 96), "its first place");
        assert!(takes_scale(Some(96), 144), "another scale");
        assert!(!takes_scale(Some(96), 96), "resized");
    }

    /// A window placed flush with the work area's bottom stays inside it
    /// when its menu bar attaches after it was placed (startup).
    #[test]
    fn a_window_growing_for_its_menu_bar_stays_in_the_work_area() {
        use super::grown_top;
        let work = (0, 1000);
        // Flush at the bottom, 300 tall; the bar adds 20.
        assert_eq!(grown_top(700, 1000, 320, work), 680);
        // Room below: where it was.
        assert_eq!(grown_top(100, 400, 320, work), 100);
        // Already past the bottom (the user's own doing): left alone.
        assert_eq!(grown_top(800, 1100, 320, work), 800);
        // Taller than the work area: its top at the work area's.
        assert_eq!(grown_top(0, 990, 1200, work), 0);
    }

    #[test]
    fn a_destructive_alert_button_is_never_the_default() {
        use aluminium_core::protocol::ButtonRole::{Cancel, Default, Destructive, Normal};
        // [Delete, Cancel]: neither (Escape answers Cancel).
        assert_eq!(super::alert_default(&[Destructive, Cancel]), None);
        // An explicit Default wins.
        assert_eq!(
            super::alert_default(&[Destructive, Default, Cancel]),
            Some(1)
        );
        // No Default: none, even with a Normal button after a
        // Destructive one (the task dialog would default to the first).
        assert_eq!(super::alert_default(&[Destructive, Normal]), None);
        assert_eq!(super::alert_default(&[Destructive]), None);
    }

    #[test]
    fn the_body_font_is_fluents_14_scaled_by_the_message_font() {
        assert_eq!(super::fluent_body(12.0), 14.0);
        // 150% text size: an 18px message font.
        assert_eq!(super::fluent_body(18.0), 21.0);
        // An odd user font still lands on whole points.
        assert_eq!(super::fluent_body(13.0), 15.0);
    }

    use super::*;
    use aluminium_core::theme::Theme;

    #[test]
    fn curves_start_at_zero_end_at_one_and_bend_as_named() {
        use aluminium_core::protocol::AnimationCurve as C;
        for curve in [C::Linear, C::EaseIn, C::EaseOut, C::EaseInOut] {
            assert!(curve_progress(curve, 0.0).abs() < 1e-3, "{curve:?}");
            assert!((curve_progress(curve, 1.0) - 1.0).abs() < 1e-3, "{curve:?}");
            // Monotonic.
            let mut last = 0.0;
            for i in 0..=20 {
                let p = curve_progress(curve, i as f32 / 20.0);
                assert!(p + 1e-4 >= last, "{curve:?} goes back at {i}");
                last = p;
            }
        }
        assert_eq!(curve_progress(C::Linear, 0.25), 0.25);
        // Ease-in starts slow, ease-out starts fast, ease-in-out is
        // symmetric about the middle.
        assert!(curve_progress(C::EaseIn, 0.25) < 0.25);
        assert!(curve_progress(C::EaseOut, 0.25) > 0.25);
        assert!((curve_progress(C::EaseInOut, 0.5) - 0.5).abs() < 1e-3);
        // CSS ease-in-out at t = 0.25 is about 0.129.
        assert!((curve_progress(C::EaseInOut, 0.25) - 0.129).abs() < 0.01);
        // Out of range and NaN clamp.
        assert_eq!(
            curve_progress(C::EaseIn, 2.0),
            curve_progress(C::EaseIn, 1.0)
        );
        assert_eq!(curve_progress(C::Linear, f32::NAN), 1.0);
    }

    #[test]
    fn channels_interpolate_and_round() {
        assert_eq!(lerp(10.0, 20.0, 0.25), 12.5);
        assert_eq!(lerp_u8(0, 255, 0.5), 128);
        assert_eq!(lerp_u8(200, 100, 1.0), 100);
    }

    #[test]
    fn radii_shrink_together_when_a_side_is_too_short() {
        let all = CornerRadii::all;
        assert_eq!(all(4.0).fitted(100.0, 50.0), all(4.0));
        // 60 + 60 on a 100-wide side: everything scales by 100/120.
        let fitted = CornerRadii::new(60.0, 60.0, 0.0, 0.0).fitted(100.0, 200.0);
        assert!((fitted.top_left - 50.0).abs() < 1e-4 && (fitted.top_right - 50.0).abs() < 1e-4);
        // A pill: radii of half the height.
        assert_eq!(all(100.0).fitted(200.0, 40.0), all(20.0));
        assert_eq!(
            CornerRadii::new(-1.0, f32::NAN, 2.0, 0.0).fitted(10.0, 10.0),
            CornerRadii::new(0.0, 0.0, 2.0, 0.0)
        );
    }

    /// By hand, for each scale: where the ring and its keyline begin and
    /// end. They meet, and neither is thinner than a pixel.
    #[test]
    fn a_focus_ring_is_whole_pixels() {
        let fluent = Theme::fluent().metrics;
        for (scale, ring, keyline) in [
            (1.0, (0.0, 2.0), (2.0, 3.0)),
            (1.25, (0.0, 3.0), (3.0, 4.0)),
            (1.5, (0.0, 3.0), (3.0, 5.0)),
            (2.0, (0.0, 4.0), (4.0, 6.0)),
        ] {
            let bands = ring_px(&fluent, scale);
            assert_eq!(bands.ring, Band::new(ring.0, ring.1), "at {scale}");
            let expected = Band::new(keyline.0, keyline.1);
            assert_eq!(bands.keyline, Some(expected), "at {scale}");
            assert_eq!(bands.depth(), keyline.1, "at {scale}");
        }
        // One stroke, further in, and a hairline.
        let mut one = Theme::adwaita().metrics;
        assert_eq!(ring_px(&one, 1.5).ring, Band::new(0.0, 3.0));
        assert_eq!(ring_px(&one, 1.5).keyline, None);
        one.focus_ring_offset = -5.0;
        assert_eq!(ring_px(&one, 1.0).ring, Band::new(3.0, 5.0));
        one.focus_ring_width = 0.25;
        assert_eq!(ring_px(&one, 1.0).ring.width(), 1.0);
    }

    #[test]
    fn a_rings_window_covers_the_ring_and_nothing_inside_it() {
        let (w, h) = (40, 24);
        let band = Band::new(0.0, 3.0);
        for radius in [0.0, 4.0, 9.0, 12.0] {
            let cover = ring_cover((w, h), CornerRadii::all(radius), band);
            // How far in from the outline a point is.
            let depth = |x: f32, y: f32| {
                let (dx, dy) = (x.min(w as f32 - x), y.min(h as f32 - y));
                match dx < radius && dy < radius {
                    true => radius - (radius - dx).hypot(radius - dy),
                    false => dx.min(dy),
                }
            };
            for y in 0..h {
                for x in 0..w {
                    let hits = |r: &&(i32, i32, i32, i32)| {
                        r.0 <= x && x < r.0 + r.2 && r.1 <= y && y < r.1 + r.3
                    };
                    let hits = cover.iter().filter(hits).count();
                    let middle = depth(x as f32 + 0.5, y as f32 + 0.5);
                    let at = format!("({x}, {y}), radius {radius}: {middle}");
                    // Half a diagonal and what the arc bends in a pixel.
                    if middle > 0.0 && middle < 3.0 {
                        assert_eq!(hits, 1, "{at}");
                    } else if !(-0.8..=3.8).contains(&middle) {
                        assert_eq!(hits, 0, "{at}");
                    }
                }
            }
        }
        // Too small for a hole.
        let cover = ring_cover((6, 5), CornerRadii::default(), band);
        assert_eq!(cover, [(0, 0, 6, 5)]);
    }

    #[test]
    fn a_ring_without_a_keyline_has_a_colour_that_reads_on_its_fill() {
        let (black, white) = (Rgba::rgb(0, 0, 0), Rgba::rgb(255, 255, 255));
        let blue = Rgba::rgb(58, 91, 217);
        // The theme's own where it reads, a faint one or the fill's not.
        assert_eq!(readable_on(white, [blue, black]), blue);
        assert_eq!(readable_on(blue, [blue, white]), white);
        let faint = Rgba::new(0, 0, 0, 20);
        assert_eq!(readable_on(white, [faint, black]), black);
        // None reads: the best there is.
        let (grey, near) = (Rgba::rgb(128, 128, 128), Rgba::rgb(120, 120, 120));
        let best = Rgba::rgb(160, 160, 160);
        assert_eq!(readable_on(grey, [near, best]), best);
    }

    /// A dialog's shadow, 64 pixels of blur at 100%: opaque inside, half at
    /// the edge, gone at the end, and never a step anyone could see.
    #[test]
    fn a_wide_shadow_fades_without_steps() {
        for (radius, spread) in [(32.0, 32.0), (40.0, 32.0), (20.0, 64.0)] {
            let ramp = shadow_ramp(radius, spread, 0.25);
            let at = |i: usize| ramp[i];
            let last = ramp.len() - 1;
            assert_eq!(at(last), (1.0, 0.0));
            let inside = f32::min(radius, spread);
            assert!((at(0).0 * (radius + spread) - (radius - inside)).abs() < 1e-3);
            if radius >= spread {
                assert_eq!(at(0).1, 0.25);
                let edge = ramp
                    .iter()
                    .find(|(p, _)| (p * (radius + spread) - radius).abs() < 0.1);
                assert!((edge.expect("a stop at the edge").1 - 0.125).abs() < 1e-3);
            }
            // Between two pixels, less than two of 255 levels.
            for pair in ramp.windows(2) {
                let pixels = (pair[1].0 - pair[0].0) * (radius + spread);
                let step = (pair[0].1 - pair[1].1) / pixels * 255.0;
                assert!((0.0..2.0).contains(&step), "{step} levels a pixel");
            }
        }
    }

    #[test]
    fn shadow_layers_stack_to_the_shadow_alpha_and_spread_around_the_edge() {
        assert_eq!(shadow_layers(0.0, 0.5), vec![(0.0, 0.5)]);
        let layers = shadow_layers(8.0, 0.5);
        assert_eq!(layers.len(), 8);
        let stacked = 1.0 - layers.iter().fold(1.0, |rest, (_, a)| rest * (1.0 - a));
        assert!((stacked - 0.5).abs() < 1e-4, "{stacked}");
        // From the outermost (largest spread) inwards, symmetric about the
        // edge, within half the blur.
        assert!(layers[0].0 > 0.0 && layers[7].0 < 0.0);
        assert!((layers[0].0 + layers[7].0).abs() < 1e-4);
        assert!(layers.iter().all(|(spread, _)| spread.abs() <= 4.0));
    }

    #[test]
    fn font_height_uses_geometry_units() {
        // Acceptance: size 13 at 144 DPI is 20 px (19.5 rounded), not the
        // 26 px that the typographic dpi / 72 conversion gives.
        assert_eq!(font_height_px(13.0, 144), -20);
        assert_eq!(font_height_px(13.0, 96), -13);
        assert_eq!(font_height_px(12.0, 120), -15);
        // Never zero (GDI reads a zero height as "default size").
        assert_eq!(font_height_px(0.1, 96), -1);
    }

    #[test]
    fn timer_interval_saturates_instead_of_wrapping() {
        assert_eq!(timer_interval(0), 0);
        assert_eq!(timer_interval(16), 16);
        assert_eq!(
            timer_interval(u64::from(USER_TIMER_MAXIMUM)),
            USER_TIMER_MAXIMUM
        );
        assert_eq!(timer_interval(1 << 31), USER_TIMER_MAXIMUM);
        // 2^32 used to wrap to 0, and 2^32 + 5 to 5.
        assert_eq!(timer_interval(1 << 32), USER_TIMER_MAXIMUM);
        assert_eq!(timer_interval((1 << 32) + 5), USER_TIMER_MAXIMUM);
        assert_eq!(timer_interval(u64::MAX), USER_TIMER_MAXIMUM);
    }

    #[test]
    fn number_display_is_the_plain_shortest_decimal() {
        assert_eq!(format_number(5.0), "5");
        assert_eq!(format_number(2.5), "2.5");
        assert_eq!(format_number(-1.5), "-1.5");
        assert_eq!(format_number(-0.0), "0");
        assert_eq!(format_number(1e6), "1000000");
        assert_eq!(format_number(1_000_000_000.25), "1000000000.25");
        assert_eq!(format_number(0.000_000_000_5), "0.0000000005");
        assert_eq!(format_number(0.25), "0.25");
        // What is shown parses back to exactly the stored value.
        for v in [0.1 + 0.2, 2.555, 1e-300, 123_456.789, -7.5e-5, 1e21] {
            assert_eq!(format_number(v).parse::<f64>().unwrap(), v, "{v}");
        }
    }

    #[test]
    fn number_steps_drop_only_floating_point_noise() {
        let mut v = 0.0;
        for i in 1..=1000 {
            v = step_number(v, 0.01, 1, 0.0, 100.0);
            assert_eq!(v, f64::from(i) / 100.0);
            assert!(format_number(v).len() <= 5, "{v}");
        }
        assert_eq!(step_number(0.2, 0.1, 1, 0.0, 1.0), 0.3);
        assert_eq!(step_number(0.0, 0.1, 3, 0.0, 1.0), 0.3);
        // Never onto the step grid; bounds are kept as they are.
        assert_eq!(step_number(0.25, 1.0, 1, 0.0, 10.0), 1.25);
        assert_eq!(step_number(0.25, 1.0, 1, 0.25, 0.75), 0.75);
        assert_eq!(step_number(0.75, 1.0, -1, 0.25, 0.75), 0.25);
        assert_eq!(step_number(2.555, 0.01, 1, 0.0, 10.0), 2.565);
        assert_eq!(
            step_number(1_000_000_000.25, 1.0, 1, 0.0, 2e9),
            1_000_000_001.25
        );
        assert_eq!(step_number(5e-10, 1e-10, 1, 0.0, 1.0), 6e-10);
    }

    /// The same commit and arrow clicks on the reference backend
    /// (`HeadlessUi`) and through this backend's logic: commits are equal,
    /// steps equal up to the stepping noise only the reference keeps.
    #[test]
    fn number_commits_and_steps_match_the_reference_backend() {
        use aluminium_core::headless::HeadlessUi;
        use aluminium_core::prelude::*;
        use aluminium_core::protocol::WidgetKind;

        let app =
            App::new().window(Window::new("Numbers", || {
                Column::new()
                    .children(NUMBER_CASES.iter().map(|&(_, min, max, step)| {
                        View::from(NumberInput::new(min, max).step(step))
                    }))
                    .into()
            }));
        let mut ui = HeadlessUi::new(app);
        let mut ids: Vec<_> = ui
            .widgets
            .iter()
            .filter(|(_, w)| w.kind == WidgetKind::NumberInput)
            .map(|(id, _)| *id)
            .collect();
        ids.sort();
        let close = |ours: f64, reference: f64| {
            ours == reference || (ours - reference).abs() <= 1e-12 * reference.abs().max(1.0)
        };
        for (&(typed, min, max, step), id) in NUMBER_CASES.iter().zip(ids) {
            ui.commit_number(id, typed);
            let reference = ui.widget(id).value;
            let ours = commit_number(typed, min, max);
            assert_eq!(ours, reference, "commit {typed} in [{min}, {max}]");
            assert_eq!(format_number(ours).parse::<f64>().unwrap(), ours);
            for up in [true, true, false, false, false] {
                let before = ui.widget(id).value;
                ui.spin(id, up);
                let reference = ui.widget(id).value;
                let ours = step_number(before, step, if up { 1 } else { -1 }, min, max);
                assert!(
                    close(ours, reference),
                    "step {} from {before} (step {step}, [{min}, {max}]): {ours} vs {reference}",
                    if up { "up" } else { "down" }
                );
                // Continue from our value, as this backend would.
                if ours != reference {
                    ui.commit_number(id, ours);
                }
            }
        }
    }

    #[test]
    fn small_wheel_deltas_accumulate() {
        // Before: offset - delta * 3 * 20 / 120 dropped every delta below
        // 2 (0 px each).
        let mut wheel = WheelAccumulator::default();
        let moved: i32 = (0..120).map(|_| wheel.offset_change(1, 3, 20)).sum();
        // 120 one-unit deltas are one notch: 3 lines of 20 px, upwards.
        assert_eq!(moved, -60);
        // A whole notch at once is the same.
        let mut wheel = WheelAccumulator::default();
        assert_eq!(wheel.offset_change(WHEEL_DELTA, 3, 20), -60);
        assert_eq!(wheel.offset_change(-WHEEL_DELTA, 3, 20), 60);
    }

    #[test]
    fn wheel_reversal_drops_the_other_directions_remainder() {
        let mut wheel = WheelAccumulator::default();
        assert_eq!(wheel.offset_change(1, 3, 20), 0); // 60/120 px pending up
        assert_eq!(wheel.offset_change(-1, 3, 20), 0); // reversed: starts over
        assert_eq!(wheel.offset_change(-1, 3, 20), 1); // 120/120 px down
        assert_eq!(wheel.offset_change(0, 3, 20), 0);
    }

    #[test]
    fn selection_is_clamped_to_new_text() {
        assert_eq!(clamp_selection(3, 5, 10), (3, 5));
        assert_eq!(clamp_selection(3, 5, 4), (3, 4));
        assert_eq!(clamp_selection(8, 8, 2), (2, 2));
    }

    #[test]
    fn radio_rows_sit_on_the_measured_pitch_top_aligned() {
        // Three rows, 16 pt text line, 8 pt gap, at 96 DPI: tops 0, 24, 48.
        let rows = radio_row_rects(&[(80, 16), (60, 16), (200, 16)], 16.0, 8.0, 120, 96);
        assert_eq!(
            rows,
            vec![(0, 0, 80, 16), (0, 24, 60, 16), (0, 48, 120, 16)]
        );
        // A control shorter than the line is centred on an integer offset.
        let rows = radio_row_rects(&[(40, 13), (40, 13)], 16.0, 8.0, 100, 96);
        assert_eq!(rows, vec![(0, 1, 40, 13), (0, 25, 40, 13)]);
        // At 150%: the pitch is rounded from logical points per row, so
        // rows do not accumulate rounding drift (24 pt -> 36 px exactly).
        // A control taller than the line (BCM_GETIDEALSIZE includes focus
        // padding) is clamped to its row: never above the container's top.
        let rows = radio_row_rects(&[(50, 19), (50, 19)], 16.0, 8.0, 100, 96);
        assert_eq!(rows, vec![(0, 0, 50, 16), (0, 24, 50, 16)]);
        let rows = radio_row_rects(&[(10, 24); 4], 16.0, 8.0, 100, 144);
        let tops: Vec<i32> = rows.iter().map(|r| r.1).collect();
        assert_eq!(tops, vec![0, 36, 72, 108]);
    }

    #[test]
    fn point_pixel_round_trip() {
        assert_eq!(to_px(10.0, 96), 10);
        assert_eq!(to_px(10.0, 144), 15);
        assert_eq!(to_pt(15, 144), 10.0);
        assert_eq!(to_pt(15, 0), 1440.0); // dpi 0 is treated as 1
    }

    #[test]
    fn virtual_keys_map_to_protocol_keys() {
        assert_eq!(key_from_vk(0x2D, None), Some(Key::Insert));
        assert_eq!(key_from_vk(0x41, Some('a')), Some(Key::Character('a')));
        assert_eq!(key_from_vk(0x53, None), Some(Key::Character('s')));
        assert_eq!(key_from_vk(0x37, Some('7')), Some(Key::Character('7')));
        assert_eq!(key_from_vk(0x0D, None), Some(Key::Enter));
        assert_eq!(key_from_vk(0x1B, None), Some(Key::Escape));
        assert_eq!(key_from_vk(0x20, Some(' ')), Some(Key::Space));
        assert_eq!(key_from_vk(0x74, None), Some(Key::F(5)));
        assert_eq!(key_from_vk(0x87, None), Some(Key::F(24)));
        assert_eq!(key_from_vk(0x22, None), Some(Key::PageDown));
        // OEM keys take the layout's unshifted character, lower-cased.
        assert_eq!(key_from_vk(0xBC, Some(',')), Some(Key::Character(',')));
        assert_eq!(key_from_vk(0xDE, Some('Ä')), Some(Key::Character('ä')));
        // Shift, Control and keys with no character are no protocol key.
        assert_eq!(key_from_vk(0x10, None), None);
        assert_eq!(key_from_vk(0x11, None), None);
    }

    #[test]
    fn key_equivalents_beat_button_roles_and_roles_need_a_plain_key() {
        let b = |id: u64, equivalent: Option<Shortcut>, role: ButtonRole| KeyButton {
            id: WidgetId(id),
            equivalent,
            role,
            unseen: false,
        };
        let buttons = [
            b(1, None, ButtonRole::Cancel),
            b(
                2,
                Some(Shortcut::new(Key::Enter, Modifiers::NONE)),
                ButtonRole::Normal,
            ),
            b(3, None, ButtonRole::Default),
            b(
                4,
                Some(Shortcut::new(Key::Character('s'), Modifiers::CONTROL)),
                ButtonRole::Normal,
            ),
            b(5, None, ButtonRole::Default),
        ];
        // A popover's surface, and one over it, come before all buttons.
        let unseen = |id| KeyButton {
            unseen: true,
            ..b(id, None, ButtonRole::Default)
        };
        let with_popovers = [buttons[2], unseen(6), unseen(7), buttons[4]];
        assert_eq!(
            activated_button(&with_popovers, Key::Enter, Modifiers::NONE),
            Some(WidgetId(7))
        );
        assert_eq!(
            activated_button(&buttons, Key::Enter, Modifiers::NONE),
            Some(WidgetId(2))
        );
        assert_eq!(
            activated_button(&buttons[2..], Key::Enter, Modifiers::NONE),
            Some(WidgetId(3))
        );
        assert_eq!(
            activated_button(&buttons, Key::Escape, Modifiers::NONE),
            Some(WidgetId(1))
        );
        assert_eq!(
            activated_button(&buttons, Key::Escape, Modifiers::SHIFT),
            None
        );
        assert_eq!(
            activated_button(&buttons[2..], Key::Enter, Modifiers::CONTROL),
            None
        );
        assert_eq!(
            activated_button(&buttons, Key::Character('s'), Modifiers::CONTROL),
            Some(WidgetId(4))
        );
        assert_eq!(
            activated_button(&buttons, Key::Character('s'), Modifiers::NONE),
            None
        );
    }

    /// `focused_key` against the reference dispatch (`HeadlessUi::press_key`)
    /// for every focusable native kind and a matrix of keys and modifiers:
    /// a key the focused widget passes on reaches a button whose key
    /// equivalent is that key; a key it consumes does not. The reference
    /// follows Apple rules on Apple hosts, so this runs elsewhere (Linux
    /// and Windows CI).
    #[cfg(not(any(target_os = "macos", target_os = "ios")))]
    #[test]
    fn focused_key_matches_the_reference_dispatch() {
        use aluminium_core::headless::HeadlessUi;
        use aluminium_core::prelude::*;

        let kinds = [
            WidgetKind::TextInput,
            WidgetKind::SecureInput,
            WidgetKind::TextArea,
            WidgetKind::NumberInput,
            WidgetKind::Button,
            WidgetKind::Checkbox,
            WidgetKind::Switch,
            WidgetKind::Slider,
            WidgetKind::Select,
            WidgetKind::RadioGroup,
        ];
        let mut keys: Vec<Key> = "acvxzys1,".chars().map(Key::Character).collect();
        keys.extend([
            Key::Space,
            Key::Enter,
            Key::Escape,
            Key::Backspace,
            Key::Delete,
            Key::ArrowLeft,
            Key::ArrowUp,
            Key::Home,
            Key::End,
            Key::PageUp,
            Key::F(5),
        ]);
        let mods = [
            Modifiers::NONE,
            Modifiers::SHIFT,
            Modifiers::CONTROL,
            Modifiers::CONTROL | Modifiers::SHIFT,
            Modifiers::ALT,
            Modifiers::META,
        ];
        let mut mismatches = Vec::new();
        for kind in kinds {
            for &key in &keys {
                for &modifiers in &mods {
                    let shortcut = Shortcut::new(key, modifiers);
                    let app = App::new().window(Window::new("keys", move || {
                        let focused: View = match kind {
                            WidgetKind::TextInput => TextInput::new().into(),
                            WidgetKind::SecureInput => SecureInput::new().into(),
                            WidgetKind::TextArea => TextArea::new().into(),
                            WidgetKind::NumberInput => NumberInput::new(0.0, 10.0).into(),
                            WidgetKind::Button => Button::new("focused").into(),
                            WidgetKind::Checkbox => Checkbox::new("check").into(),
                            WidgetKind::Switch => Switch::new().into(),
                            WidgetKind::Slider => Slider::new(0.0, 1.0).into(),
                            WidgetKind::Select => Select::new(["a", "b"]).into(),
                            _ => RadioGroup::new(["a", "b"]).into(),
                        };
                        Column::new()
                            .child(focused)
                            .child(Button::new("target").shortcut(shortcut))
                            .into()
                    }));
                    // The reference with Windows' keyboard (headless
                    // answers with macOS' by default).
                    let core = aluminium_core::UiCore::new(app);
                    core.set_keyboard_platform(aluminium_core::Platform::Windows);
                    let mut ui = HeadlessUi::from_core(
                        core,
                        aluminium_core::headless::headless_capabilities(),
                    );
                    let batch = ui.core().init();
                    ui.apply_mutations(batch);
                    let mut ids: Vec<_> = ui.widgets.keys().copied().collect();
                    ids.sort();
                    let focused = ids
                        .iter()
                        .copied()
                        .find(|id| ui.widget(*id).kind == kind)
                        .expect("the focused widget");
                    let target = ids
                        .iter()
                        .copied()
                        .find(|id| ui.widget(*id).kind == WidgetKind::Button && *id != focused)
                        .expect("the target button");
                    ui.focus(focused);
                    let reached = ui.key_down(focused, key, modifiers) == Some(target);
                    let ours = focused_key(kind, key, modifiers) != FocusedKey::Consumed;
                    if reached != ours {
                        mismatches.push(format!(
                            "{kind:?} {key:?} {modifiers:?}: reference {}, ours {}",
                            if reached { "passes on" } else { "consumes" },
                            if ours { "passes on" } else { "consumes" },
                        ));
                    }
                }
            }
        }
        assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
    }

    #[test]
    fn clicks_count_on_within_time_and_distance_for_the_same_button() {
        let limits = (500, 4, 4);
        let mut c = ClickCounter::default();
        assert_eq!(c.press(1000, (10, 10), 0, limits), 1);
        assert_eq!(c.press(1300, (11, 9), 0, limits), 2);
        assert_eq!(c.current(), 2);
        assert_eq!(c.press(1700, (11, 9), 0, limits), 3);
        // Too late, too far, another button: a new click.
        assert_eq!(c.press(2300, (11, 9), 0, limits), 1);
        assert_eq!(c.press(2400, (20, 9), 0, limits), 1);
        assert_eq!(c.press(2500, (20, 9), 1, limits), 1);
        // The message clock wraps.
        let mut w = ClickCounter::default();
        assert_eq!(w.press(u32::MAX - 100, (0, 0), 0, limits), 1);
        assert_eq!(w.press(100, (0, 0), 0, limits), 2);
    }
}

/// The scroll offset (pixels) that brings the span `top..bottom` of a
/// scroll view's content into its `viewport` from `offset`, moving the
/// least distance: unchanged when it is already in view; a span taller
/// than the viewport shows its top.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn reveal_offset(offset: i32, viewport: i32, top: i32, bottom: i32) -> i32 {
    if top < offset || bottom - top > viewport {
        top
    } else if bottom > offset + viewport {
        bottom - viewport
    } else {
        offset
    }
}

/// Whether the pointer is held on a window, on one that it is in, or on one in it
/// (a row of a radio group that the press gives the focus). `around` lists the
/// window and those it is in, from the inside out, and `held` the same of the window
/// that has the capture, if any. What gets the focus then stays where it is, under
/// the pointer.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn held_on<W: PartialEq>(
    held: impl IntoIterator<Item = W>,
    around: impl IntoIterator<Item = W>,
) -> bool {
    let (mut held, mut around) = (held.into_iter(), around.into_iter());
    let (Some(capture), Some(window)) = (held.next(), around.next()) else {
        return false;
    };
    capture == window || held.any(|w| w == window) || around.any(|w| w == capture)
}

#[cfg(test)]
mod reveal_tests {
    use super::{contrast_ratio, held_on, reveal_offset, text_on};

    #[test]
    fn a_held_pointer_keeps_what_it_is_on_in_place() {
        // A slider in a draggable square in a scroll view in a window.
        let around = ["slider", "square", "scroll", "window"];
        // Held on it, or on what it is in, at every message of a drag.
        assert!(held_on(around, around));
        assert!(held_on(["square", "scroll", "window"], around));
        // Held on a part of it.
        assert!(held_on(
            ["thumb", "slider", "square", "scroll", "window"],
            around
        ));
        // Not held, or let go of: a release, a cancellation and a lost
        // capture all leave no window with it.
        assert!(!held_on([], around));
        // Held on something else.
        assert!(!held_on(["button", "scroll", "window"], around));
    }

    #[test]
    fn reveal_moves_the_least_distance() {
        // In view: unchanged.
        assert_eq!(reveal_offset(100, 200, 150, 250), 100);
        // Below: its bottom meets the viewport's.
        assert_eq!(reveal_offset(0, 200, 300, 340), 140);
        // Above: its top meets the viewport's.
        assert_eq!(reveal_offset(300, 200, 120, 160), 120);
        // Taller than the viewport: its top.
        assert_eq!(reveal_offset(0, 100, 50, 400), 50);
    }

    #[test]
    fn text_on_an_accent_reaches_4_5_to_1() {
        use aluminium_core::protocol::Rgba;
        // Windows' default accent, a light accent and a dark one.
        for fill in [
            Rgba::rgb(0, 95, 184),
            Rgba::rgb(153, 235, 255),
            Rgba::rgb(32, 32, 32),
        ] {
            let text = text_on(fill);
            assert!(contrast_ratio(text, fill) >= 4.5, "{fill:?} -> {text:?}");
        }
        assert_eq!(text_on(Rgba::rgb(0, 95, 184)), Rgba::rgb(255, 255, 255));
        assert_eq!(text_on(Rgba::rgb(153, 235, 255)), Rgba::rgb(0, 0, 0));
    }
}
