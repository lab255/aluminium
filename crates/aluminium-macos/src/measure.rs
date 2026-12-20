//! Text measurement backed by AppKit's `NSString` drawing APIs, so that the
//! core's layout matches what AppKit will actually render.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use aluminium_core::protocol::{
    Figures, FontFamily, FontMetrics, FontWeight, Size, TextMeasurer, TextStyle,
};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::AnyThread;
use objc2_app_kit::{
    NSAttributedStringAppKitAdditions, NSFont, NSFontAttributeName, NSFontWeightBlack,
    NSFontWeightBold, NSFontWeightHeavy, NSFontWeightLight, NSFontWeightMedium,
    NSFontWeightRegular, NSFontWeightSemibold, NSFontWeightThin, NSFontWeightUltraLight,
    NSMutableParagraphStyle, NSParagraphStyleAttributeName, NSStringDrawingOptions,
    NSStringNSExtendedStringDrawing,
};
use objc2_foundation::{NSAttributedString, NSDictionary, NSNotFound, NSRange, NSSize, NSString};

/// Width constraint used when the text may not wrap. Large enough for any
/// real label, small enough to stay numerically safe as a `CGFloat`.
const UNBOUNDED: f64 = 1.0e6;

/// Families this backend renders. The widget controller skips the setter
/// for any other family, and the measurer reports it unsupported so the core
/// keeps measuring with the family still on screen. Every registered-by-name
/// family is rendered: one with no readable face draws (and measures) in
/// the system font.
pub(crate) fn supports_family(family: FontFamily) -> bool {
    matches!(
        family,
        FontFamily::System | FontFamily::Mono | FontFamily::MonoDigits | FontFamily::Named(_)
    )
}

/// AppKit's font weight for a numeric weight: the nearest of its nine
/// (100 ultra-light to 900 black, 400 regular, 700 bold).
pub(crate) fn ns_font_weight(weight: FontWeight) -> f64 {
    let step = ((f32::from(weight.0) / 100.0).round() as i32).clamp(1, 9);
    // SAFETY: The `NSFontWeight*` statics are plain CGFloat constants
    // exported by AppKit; reading them has no side effects.
    unsafe {
        match step {
            1 => NSFontWeightUltraLight,
            2 => NSFontWeightThin,
            3 => NSFontWeightLight,
            4 => NSFontWeightRegular,
            5 => NSFontWeightMedium,
            6 => NSFontWeightSemibold,
            7 => NSFontWeightBold,
            8 => NSFontWeightHeavy,
            _ => NSFontWeightBlack,
        }
    }
}

/// A paragraph style whose lines are `multiple` times the font's natural
/// line height, as a label with `LineHeight` draws and is measured.
pub(crate) fn line_height_style(multiple: f32) -> Retained<NSMutableParagraphStyle> {
    let style = NSMutableParagraphStyle::new();
    style.setLineHeightMultiple(f64::from(multiple));
    style
}

/// The font of `family` at `size`, `weight` and `figures`: the system UI
/// font, or a registered family's face (`crate::fonts`). Shared by the
/// measurer and the widget controller so measured and rendered text use
/// identical fonts. A registered family with nothing readable registered
/// under it is the system font, measured as such.
pub(crate) fn system_font(
    size: f32,
    weight: FontWeight,
    family: FontFamily,
    figures: Figures,
) -> Retained<NSFont> {
    if let FontFamily::Named(id) = family {
        if let Some(font) = crate::fonts::registered_font(id, size, weight, figures) {
            return font;
        }
    }
    let tabular = figures == Figures::Tabular;
    let weight = ns_font_weight(weight);
    match family {
        FontFamily::System | FontFamily::Named(_) if tabular => {
            NSFont::monospacedDigitSystemFontOfSize_weight(f64::from(size), weight)
        }
        FontFamily::System | FontFamily::Named(_) => {
            NSFont::systemFontOfSize_weight(f64::from(size), weight)
        }
        FontFamily::Mono => NSFont::monospacedSystemFontOfSize_weight(f64::from(size), weight),
        FontFamily::MonoDigits => {
            NSFont::monospacedDigitSystemFontOfSize_weight(f64::from(size), weight)
        }
        other => {
            aluminium_core::unhandled!("appkit", "FontFamily", &other);
            NSFont::systemFontOfSize_weight(f64::from(size), weight)
        }
    }
}

/// Font-identity key: (size bits, weight, family, line-height multiple
/// bits, 0 for the natural height, figures).
type FontKey = (u32, u16, FontFamily, u32, Figures);

/// What the measurer knows about one string in one font.
struct TextEntry {
    /// The unconstrained size: every line at its natural width.
    natural: Size,
    /// The width of the widest run that cannot break across lines (see
    /// [`unbreakable_runs`]); measured the first time a wrap width narrower
    /// than `natural` is asked for.
    longest_run: Option<f32>,
    /// Wrapped sizes keyed by the whole-point width they were measured at,
    /// least recently used first. Live resize asks for a new width on every
    /// tick, so this holds only the few in use.
    wrapped: Vec<(u32, Size)>,
    /// The cache clock when this entry was last read or written; the
    /// least recently used entries are evicted first.
    last_used: u64,
}

/// Wrapped sizes remembered per string. A window being resized asks for
/// one width per tick, so older widths are rarely asked for again; a hit
/// moves its width to the back, so the widths a layout keeps asking for
/// (its min-content floor and its allocated width) survive a resize.
const WRAPPED_PER_TEXT: usize = 8;

/// Beyond this many lines (its natural width over the width asked for), a
/// wrapped paragraph's height is estimated rather than laid out
/// (`MacTextMeasurer::estimate_wrapped`). `boundingRectWithSize` costs
/// more than linearly in the lines it lays out: 8,192 × "ภาษาไทย" takes
/// about 9 s at the 31 pt min-content width the core probes, a freeze of
/// the main thread, for a size no real layout shows. Below this the
/// measurement is exact.
const MAX_EXACT_LINES: f32 = 1000.0;

/// The budget of the text cache, in bytes: each string's UTF-8 length plus
/// [`ENTRY_OVERHEAD`]. 4 MiB holds every label of a large window many times
/// over, and also the long paragraphs whose measurement is expensive.
const TEXT_CACHE_BUDGET: usize = 4 << 20;

/// The most one string may cost and still be cached: a sixteenth of the
/// budget. A bigger one is measured but not kept; caching it would evict
/// everything else, and a string larger than the budget would overrun it.
const MAX_ENTRY_COST: usize = TEXT_CACHE_BUDGET / 16;

/// What one cached string costs on top of its text: the map slot, the
/// entry and its wrapped widths, rounded up.
const ENTRY_OVERHEAD: usize = 192;

/// The strings measured so far, per font, with what was measured for each.
///
/// `boundingRectWithSize` dominates layout cost: about 9 µs for a short
/// label, but far more for a long paragraph, and it grows faster than the
/// text (about 1.5 s for 2,048 × "ภาษาไทย" wrapped, about 22 s for 8,192).
/// Taffy's own cache is keyed on available space and misses whenever a
/// relayout passes a different space even though the result cannot change,
/// so every relayout would pay that again. This cache is keyed on (font,
/// string, whole-point width) and bounded in bytes. When it is full it
/// evicts the least recently used strings, never wholesale, so a paragraph
/// that is still on screen keeps its expensive measurements while short
/// strings come and go around it.
#[derive(Default)]
struct TextCache {
    by_font: HashMap<FontKey, HashMap<String, TextEntry>>,
    /// Bytes charged against [`TEXT_CACHE_BUDGET`].
    bytes: usize,
    /// Strings across all fonts.
    count: usize,
    /// Bumped on every access; stamps `TextEntry::last_used`.
    clock: u64,
}

impl TextCache {
    fn cost(text: &str) -> usize {
        text.len() + ENTRY_OVERHEAD
    }

    /// Whether `text` is small enough to cache (see [`MAX_ENTRY_COST`]).
    fn admits(text: &str) -> bool {
        Self::cost(text) <= MAX_ENTRY_COST
    }

    /// The entry for `text` in `font`, marked as just used. Allocates
    /// nothing.
    fn get(&mut self, font: &FontKey, text: &str) -> Option<&mut TextEntry> {
        self.clock += 1;
        let clock = self.clock;
        let entry = self.by_font.get_mut(font)?.get_mut(text)?;
        entry.last_used = clock;
        Some(entry)
    }

    /// Insert `text`, evicting the least recently used strings first if it
    /// would not fit the budget.
    fn insert(&mut self, font: FontKey, text: &str, natural: Size) -> &mut TextEntry {
        let cost = Self::cost(text);
        if self.bytes + cost > TEXT_CACHE_BUDGET {
            // Down to three quarters, so a run of new strings does not
            // evict on every insert: the sort is paid once per quarter of
            // the budget.
            self.evict_to(TEXT_CACHE_BUDGET * 3 / 4 - cost.min(TEXT_CACHE_BUDGET * 3 / 4));
        }
        self.clock += 1;
        self.bytes += cost;
        self.count += 1;
        let last_used = self.clock;
        self.by_font
            .entry(font)
            .or_default()
            .entry(text.to_owned())
            .or_insert(TextEntry {
                natural,
                longest_run: None,
                wrapped: Vec::new(),
                last_used,
            })
    }

    /// Drop every string cached for a font `stale` picks.
    fn forget(&mut self, stale: impl Fn(&FontKey) -> bool) {
        self.by_font.retain(|font, texts| {
            if !stale(font) {
                return true;
            }
            self.count -= texts.len();
            self.bytes -= texts.keys().map(|t| Self::cost(t)).sum::<usize>();
            false
        });
    }

    /// Evict the least recently used strings until at most `target` bytes
    /// remain.
    fn evict_to(&mut self, target: usize) {
        let mut by_age: Vec<(u64, FontKey, usize)> = self
            .by_font
            .iter()
            .flat_map(|(font, texts)| {
                texts
                    .iter()
                    .map(|(text, entry)| (entry.last_used, *font, Self::cost(text)))
            })
            .collect();
        by_age.sort_unstable_by_key(|(used, ..)| *used);
        let mut cutoff = None;
        let mut bytes = self.bytes;
        for (used, _, cost) in &by_age {
            if bytes <= target {
                break;
            }
            bytes -= cost;
            cutoff = Some(*used);
        }
        let Some(cutoff) = cutoff else { return };
        for texts in self.by_font.values_mut() {
            texts.retain(|text, entry| {
                let keep = entry.last_used > cutoff;
                if !keep {
                    self.bytes -= Self::cost(text);
                    self.count -= 1;
                }
                keep
            });
        }
        self.by_font.retain(|_, texts| !texts.is_empty());
    }
}

/// The AppKit [`TextMeasurer`]: measures with `boundingRectWithSize:
/// options:attributes:context:` in the fonts the widgets render with, so the
/// core's layout matches what AppKit draws.
///
/// Fonts and results are cached (in a bounded `TextCache`). A repeat measure of a
/// string is a pair of hash lookups by `&str` and allocates nothing. A
/// wrapping measure returns the natural size when the text already fits,
/// never measures narrower than the widest unbreakable run (so a min-content
/// probe at width 1 gets the longest word, not one character per line), and
/// caches each result under the whole-point width it was actually measured
/// at.
///
/// A clone shares the caches: the backend keeps one to clear when the
/// system's fonts change, while the core measures with the other.
#[derive(Clone)]
pub struct MacTextMeasurer {
    caches: Rc<Caches>,
}

struct Caches {
    fonts: RefCell<HashMap<FontKey, Retained<NSFont>>>,
    texts: RefCell<TextCache>,
    /// Empty text measures as (0, line-height); memoized per font so the
    /// "Ag" probe runs once, not on every empty label.
    line_heights: RefCell<HashMap<FontKey, f32>>,
    /// The font registry's generation the caches were filled at: a
    /// registration can change what a registered family's key draws with.
    fonts_generation: std::cell::Cell<u64>,
}

impl MacTextMeasurer {
    /// A measurer with empty caches.
    pub fn new() -> Self {
        Self {
            caches: Rc::new(Caches {
                fonts: RefCell::new(HashMap::new()),
                texts: RefCell::new(TextCache::default()),
                line_heights: RefCell::new(HashMap::new()),
                fonts_generation: std::cell::Cell::new(aluminium_core::fonts::generation()),
            }),
        }
    }

    /// Forget what is cached for the families that gained a face since
    /// the caches were filled (a family that was the system font may now
    /// draw in its own face). Other fonts' entries stay.
    fn follow_registrations(&self) {
        let since = self.caches.fonts_generation.get();
        if aluminium_core::fonts::generation() == since {
            return;
        }
        let (now, changed) = aluminium_core::fonts::changed_since(since);
        self.caches.fonts_generation.set(now);
        let stale = |key: &FontKey| matches!(key.2, FontFamily::Named(id) if changed.contains(&id));
        self.caches.fonts.borrow_mut().retain(|key, _| !stale(key));
        self.caches
            .line_heights
            .borrow_mut()
            .retain(|key, _| !stale(key));
        self.caches.texts.borrow_mut().forget(stale);
    }

    /// Forget every cached font and measurement, in this measurer and its
    /// clones. The backend calls it when the system's fonts change, since a
    /// cached font or size may no longer be what AppKit draws.
    pub fn clear(&self) {
        self.caches.fonts.borrow_mut().clear();
        *self.caches.texts.borrow_mut() = TextCache::default();
        self.caches.line_heights.borrow_mut().clear();
    }

    /// How many fonts, strings and line heights are cached.
    pub(crate) fn cached_entries(&self) -> usize {
        self.caches.fonts.borrow().len()
            + self.caches.texts.borrow().count
            + self.caches.line_heights.borrow().len()
    }

    fn font(&self, style: &TextStyle) -> Retained<NSFont> {
        self.caches
            .fonts
            .borrow_mut()
            .entry(font_key(style))
            .or_insert_with(|| system_font(style.size, style.weight, style.family, style.figures))
            .clone()
    }

    fn attrs(&self, style: &TextStyle) -> Retained<NSDictionary<NSString, AnyObject>> {
        let font = self.font(style);
        // SAFETY: `NSFontAttributeName` is a constant NSString exported by
        // AppKit; reading the static has no side effects.
        let key: &NSString = unsafe { NSFontAttributeName };
        let font_obj: &AnyObject = &font;
        match style.line_height {
            Some(multiple) => {
                let paragraph = line_height_style(multiple);
                // SAFETY: as above, AppKit's attribute-name constant.
                let paragraph_key: &NSString = unsafe { NSParagraphStyleAttributeName };
                NSDictionary::from_slices(
                    &[key, paragraph_key],
                    &[font_obj, &*paragraph as &AnyObject],
                )
            }
            None => NSDictionary::from_slices(&[key], &[font_obj]),
        }
    }

    /// Run `f` on the entry for `text`, measuring its natural size first if
    /// it is not cached yet. Only a miss allocates (the key and the
    /// attribute dictionary).
    fn with_entry<R>(
        &self,
        text: &str,
        style: &TextStyle,
        f: impl FnOnce(&mut TextEntry) -> R,
    ) -> R {
        let key = font_key(style);
        if let Some(entry) = self.caches.texts.borrow_mut().get(&key, text) {
            return f(entry);
        }
        let natural = bounding_size(text, &self.attrs(style), None);
        if !TextCache::admits(text) {
            // Measured, not cached: a scratch entry for this call only.
            return f(&mut TextEntry {
                natural,
                longest_run: None,
                wrapped: Vec::new(),
                last_used: 0,
            });
        }
        f(self.caches.texts.borrow_mut().insert(key, text, natural))
    }

    /// The width of the widest unbreakable run of `text`.
    fn longest_run(&self, text: &str, style: &TextStyle) -> f32 {
        if let Some(width) = self.with_entry(text, style, |entry| entry.longest_run) {
            return width;
        }
        let attrs = self.attrs(style);
        // Each distinct run once: text repeats its words.
        let runs: std::collections::HashSet<String> = unbreakable_runs(text).into_iter().collect();
        let width = runs
            .iter()
            .map(|run| bounding_size(run, &attrs, None).width)
            .fold(0.0f32, f32::max);
        self.with_entry(text, style, |entry| entry.longest_run = Some(width));
        width
    }

    /// The height of one line of `style`'s font (measured once per font).
    fn line_height(&self, style: &TextStyle) -> f32 {
        let font_key = font_key(style);
        if let Some(&height) = self.caches.line_heights.borrow().get(&font_key) {
            return height;
        }
        let line = bounding_size("Ag", &self.attrs(style), None);
        self.caches
            .line_heights
            .borrow_mut()
            .insert(font_key, line.height);
        line.height
    }

    /// An estimate of `text` wrapped at `width`, without laying it out:
    /// each paragraph (between hard line breaks) fills lines greedily with
    /// its unbreakable runs, separated by the paragraph's average gap
    /// (its natural width less its runs' widths, shared between them); an
    /// empty paragraph is one line. The height is the line count times one
    /// line's height.
    ///
    /// See [`MAX_EXACT_LINES`].
    fn estimate_wrapped(&self, text: &str, style: &TextStyle, width: f32) -> Size {
        let attrs = self.attrs(style);
        let mut widths: HashMap<String, f32> = HashMap::new();
        let (mut lines, mut widest) = (0u32, 0.0f32);
        for paragraph in paragraphs(text) {
            lines += 1;
            if paragraph.is_empty() {
                continue;
            }
            let run_widths: Vec<f32> = unbreakable_runs(paragraph)
                .into_iter()
                .map(|run| {
                    *widths
                        .entry(run)
                        .or_insert_with_key(|run| bounding_size(run, &attrs, None).width)
                })
                .collect();
            if run_widths.is_empty() {
                continue; // only spaces
            }
            let natural = bounding_size(paragraph, &attrs, None).width;
            let total: f32 = run_widths.iter().sum();
            let gap = if run_widths.len() > 1 {
                ((natural - total) / (run_widths.len() - 1) as f32).max(0.0)
            } else {
                0.0
            };
            let mut line = 0.0f32;
            for run in run_widths {
                if line > 0.0 && line + gap + run > width {
                    widest = widest.max(line);
                    lines += 1;
                    line = run;
                } else {
                    line += if line > 0.0 { gap + run } else { run };
                }
            }
            widest = widest.max(line);
        }
        Size::new(
            widest.ceil().min(width),
            lines.max(1) as f32 * self.line_height(style),
        )
    }

    /// Strings currently cached, across fonts.
    #[cfg(test)]
    fn cached_texts(&self) -> usize {
        self.caches.texts.borrow().count
    }
}

impl Default for MacTextMeasurer {
    fn default() -> Self {
        Self::new()
    }
}

impl TextMeasurer for MacTextMeasurer {
    fn supports_family(&self, family: FontFamily) -> bool {
        supports_family(family)
    }

    /// The font's own ascender and descender. A `LineHeight` multiple
    /// changes AppKit's line at its top: a taller line puts the extra above
    /// the glyphs, so the first baseline moves down by it, and a compressed
    /// one (below 1) takes the cut off above them, so the baseline moves up
    /// (the glyphs overflow the line's top). The ascent takes the change,
    /// never below zero, and the line gap is what is left of the measured
    /// line, so the three add up to the line height `measure` reports.
    fn font_metrics(&self, style: &TextStyle) -> FontMetrics {
        self.follow_registrations();
        let font = self.font(style);
        let ascender = font.ascender() as f32;
        let descent = (-font.descender()) as f32;
        let natural = ascender + descent + font.leading() as f32;
        let change = style
            .line_height
            .map_or(0.0, |multiple| (multiple - 1.0) * natural);
        let line = self.line_height(style);
        let ascent = (ascender + change).max(0.0);
        FontMetrics {
            ascent,
            descent,
            line_gap: (line - ascent - descent).max(0.0),
        }
    }

    fn measure(&self, text: &str, style: &TextStyle, max_width: Option<f32>) -> Size {
        self.follow_registrations();
        if text.is_empty() {
            // Contract: empty text measures as (0, line-height).
            return Size::new(0.0, self.line_height(style));
        }
        let natural = self.with_entry(text, style, |entry| entry.natural);
        let Some(max_width) = max_width else {
            return natural;
        };
        // Text that already fits is its natural size; caching it again
        // under this width would only crowd out useful entries.
        if natural.width <= max_width {
            return natural;
        }
        // Words don't break: never wrap narrower than the widest run that
        // cannot break. The core probes min-content with a 1pt width and
        // relies on this floor.
        let floor = self.longest_run(text, style);
        // Measure at a whole-point width and key the result by that same
        // width, so every lookup returns a value computed at its key. Round
        // down: the result then fits the width that was asked for. The
        // floor is already whole (measured sizes are rounded up).
        let width = max_width.max(floor).floor();
        if width >= natural.width {
            return natural;
        }
        let key = width as u32;
        if let Some(size) = self.with_entry(text, style, |entry| {
            let i = entry.wrapped.iter().position(|(k, _)| *k == key)?;
            // Least recently used first: a hit moves to the back.
            let hit = entry.wrapped.remove(i);
            entry.wrapped.push(hit);
            Some(hit.1)
        }) {
            return size;
        }
        let size = if natural.width / width > MAX_EXACT_LINES {
            self.estimate_wrapped(text, style, width)
        } else {
            bounding_size(text, &self.attrs(style), Some(width))
        };
        self.with_entry(text, style, |entry| {
            if entry.wrapped.len() >= WRAPPED_PER_TEXT {
                entry.wrapped.remove(0);
            }
            entry.wrapped.push((key, size));
        });
        size
    }
}

/// The paragraphs of `text`, between the hard line breaks AppKit honours
/// (line feed, carriage return, CR LF, next line, and the Unicode line and
/// paragraph separators). A trailing break ends one more, empty, paragraph,
/// which AppKit lays out as a line.
fn paragraphs(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if matches!(c, '\n' | '\r' | '\u{85}' | '\u{2028}' | '\u{2029}') {
            out.push(&text[start..i]);
            let mut end = i + c.len_utf8();
            if c == '\r' {
                if let Some(&(j, '\n')) = chars.peek() {
                    chars.next();
                    end = j + 1;
                }
            }
            start = end;
        }
    }
    out.push(&text[start..]);
    out
}

fn font_key(style: &TextStyle) -> FontKey {
    (
        style.size.to_bits(),
        style.weight.0,
        style.family,
        style.line_height.map_or(0, f32::to_bits),
        style.figures,
    )
}

/// The runs of `text` that AppKit's word wrapping keeps on one line, found
/// with the text system's own line breaking
/// (`-[NSAttributedString lineBreakBeforeIndex:withinRange:]`): Unicode
/// line-break rules, dictionary-based word boundaries for Thai and similar
/// scripts, explicit zero-width spaces, per-character breaks in Chinese and
/// Japanese except where punctuation must stay with its neighbour, and
/// breaks after hyphens. Trailing whitespace hangs past the line's end, and
/// a zero-width space has no width, so both are trimmed from each run.
fn unbreakable_runs(text: &str) -> Vec<String> {
    let ns = NSString::from_str(text);
    let length = ns.length();
    // Walk the break opportunities from the end: each answer is where a
    // line would start if the character before `end` did not fit. Each
    // search sees only a window of text before `end`, as a string of its
    // own: the text system analyses what it is given from its start (and,
    // for Thai and similar scripts, prepares the whole string), so the
    // walk stays linear. A break near the window's start may lack context
    // (a Thai word cut in half), so it only counts past a margin, or at
    // the very start of the text; otherwise the window doubles, which only
    // long unbreakable runs need.
    const WINDOW: usize = 32;
    const MARGIN: usize = 12;
    let mut starts = Vec::new();
    let mut end = length;
    let mut window = WINDOW;
    while end > 0 {
        let from = end.saturating_sub(window);
        let slice = ns.substringWithRange(NSRange::new(from, end - from));
        #[cfg(test)]
        tests::ANALYSED.with(|n| n.set(n.get() + (end - from)));
        let attributed = NSAttributedString::initWithString(NSAttributedString::alloc(), &slice);
        // Take each break this window gives with enough context before it.
        let mut local_end = end - from;
        loop {
            #[cfg(test)]
            tests::ANALYSED.with(|n| n.set(n.get() + local_end));
            let found =
                attributed.lineBreakBeforeIndex_withinRange(local_end, NSRange::new(0, local_end));
            let valid = found != NSNotFound as usize && found > 0 && found < local_end;
            if !valid || (from > 0 && found < MARGIN) {
                break;
            }
            starts.push(from + found);
            local_end = found;
        }
        if from == 0 {
            break;
        }
        if local_end < end - from {
            end = from + local_end;
            window = WINDOW;
        } else {
            // A run longer than the window: look further back.
            window *= 2;
        }
    }
    starts.push(0);
    starts.reverse();
    starts.push(length);
    starts
        .windows(2)
        .map(|pair| {
            ns.substringWithRange(NSRange::new(pair[0], pair[1] - pair[0]))
                .to_string()
        })
        .map(|run| {
            run.trim_end_matches(|c: char| c.is_whitespace() || c == '\u{200b}')
                .to_owned()
        })
        .filter(|run| !run.is_empty())
        .collect()
}

/// Measure `text` with the given attributes, wrapping to `max_width` when
/// given. Returns logical points, rounded up so text is never clipped.
fn bounding_size(
    text: &str,
    attrs: &NSDictionary<NSString, AnyObject>,
    max_width: Option<f32>,
) -> Size {
    #[cfg(test)]
    tests::BOUNDING.with(|n| n.set(n.get() + 1));
    let ns = NSString::from_str(text);
    let constraint = NSSize::new(max_width.map_or(UNBOUNDED, f64::from), UNBOUNDED);
    // SAFETY: `attrs` maps NSAttributedStringKey to valid attribute values
    // (NSFontAttributeName -> NSFont), which is what the method requires.
    let rect = unsafe {
        ns.boundingRectWithSize_options_attributes_context(
            constraint,
            NSStringDrawingOptions::UsesLineFragmentOrigin,
            Some(attrs),
            None,
        )
    };
    Size::new(
        rect.size.width.ceil() as f32,
        rect.size.height.ceil() as f32,
    )
}

#[cfg(test)]
mod tests {
    //! `NSFont` and the `NSString` drawing methods are thread-safe, so these
    //! run on libtest's worker threads. Tests that need AppKit controls live
    //! in the main-thread `native` test target.

    use super::*;
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;

    /// Counts this thread's heap allocations, so a test can assert that a
    /// code path allocates nothing without seeing other tests' threads.
    struct CountingAllocator;

    thread_local! {
        static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
        pub(super) static BOUNDING: Cell<usize> = const { Cell::new(0) };
        /// UTF-16 units handed to the text system's line breaking on this
        /// thread: each string a search is given, and each search's range.
        pub(super) static ANALYSED: Cell<usize> = const { Cell::new(0) };
    }

    /// `boundingRectWithSize` calls on this thread so far.
    fn measurements() -> usize {
        BOUNDING.with(Cell::get)
    }

    /// A measurer the test keeps a handle to after the core takes it.
    struct Shared(std::rc::Rc<MacTextMeasurer>);

    impl TextMeasurer for Shared {
        fn measure(&self, text: &str, style: &TextStyle, max_width: Option<f32>) -> Size {
            self.0.measure(text, style, max_width)
        }
    }

    /// A long Thai paragraph (no spaces, so every break comes from the text
    /// system's dictionary, the expensive case) in a wrapping label: the
    /// first layout at a width measures it, and laying out again at a
    /// width seen before measures nothing, even after many other strings
    /// have passed through the cache in between.
    #[test]
    fn a_repeated_layout_of_a_long_label_does_not_re_measure() {
        use aluminium_core::prelude::*;
        use aluminium_core::{Event, UiCore, WindowId};
        let paragraph = "ภาษาไทย".repeat(512);
        let core = UiCore::new(
            App::new().window(
                Window::new("t", move || {
                    Column::new()
                        .child(Text::new(paragraph.clone()).wrap())
                        .into()
                })
                .size(400.0, 300.0),
            ),
        );
        let measurer = std::rc::Rc::new(MacTextMeasurer::new());
        core.set_measurer(Shared(measurer.clone()));
        let before = measurements();
        core.init();
        assert!(measurements() > before, "the first layout measures");
        let layout_at = |width: f32| {
            let before = measurements();
            core.handle_event(Event::WindowResized {
                window: WindowId(1),
                width,
                height: 300.0,
            });
            measurements() - before
        };
        assert!(layout_at(520.0) > 0, "a new width is measured");
        for round in 0..4 {
            // Other text came and went since the last round: screenfuls of
            // short labels, 8,000 strings in all by the last round.
            for width in [400.0, 520.0] {
                assert_eq!(layout_at(width), 0, "round {round}: {width} re-measured");
            }
            for i in 0..2_000 {
                measurer.measure(&format!("label {round} {i}"), &style(), None);
            }
        }
    }

    /// The cache is bounded in bytes. When it is full, the least recently
    /// used strings go first: a paragraph still being laid out survives a
    /// stream of other strings many times the budget.
    #[test]
    fn the_cache_stays_within_its_budget_and_keeps_what_is_in_use() {
        let m = MacTextMeasurer::new();
        let style = style();
        let paragraph = "ภาษาไทย".repeat(64);
        let wrapped = m.measure(&paragraph, &style, Some(120.0));
        let filler = "x".repeat(1_000);
        let mut max_bytes = 0;
        for i in 0..20_000 {
            m.measure(&format!("{filler}{i}"), &style, None);
            max_bytes = max_bytes.max(m.caches.texts.borrow().bytes);
            if i % 500 == 0 {
                // Still on screen: the next layout asks for it again.
                let before = measurements();
                assert_eq!(m.measure(&paragraph, &style, Some(120.0)), wrapped);
                assert_eq!(measurements(), before, "the paragraph was evicted at {i}");
            }
        }
        assert!(
            max_bytes <= TEXT_CACHE_BUDGET,
            "{max_bytes} bytes cached, over the {TEXT_CACHE_BUDGET} budget"
        );
        assert!(m.cached_texts() < 20_000 / 4, "old strings were evicted");
        let cache = m.caches.texts.borrow();
        let charged: usize = cache
            .by_font
            .values()
            .flat_map(|texts| texts.keys())
            .map(|text| TextCache::cost(text))
            .sum();
        assert_eq!(cache.bytes, charged, "the byte count matches the entries");
    }

    /// A width a layout keeps asking for survives a resize that asks for
    /// many others in between.
    #[test]
    fn a_string_too_big_to_cache_is_measured_but_not_kept() {
        let m = MacTextMeasurer::new();
        let style = style();
        m.measure("Short", &style, None);
        let before = m.caches.texts.borrow().bytes;
        // One string larger than the whole budget, and one just over the
        // per-entry limit.
        for len in [TEXT_CACHE_BUDGET + 1, MAX_ENTRY_COST - ENTRY_OVERHEAD + 1] {
            let big = "a".repeat(len);
            let size = m.measure(&big, &style, None);
            assert!(size.width > 0.0, "measured");
            assert_eq!(m.measure(&big, &style, None), size, "the same again");
            let cache = m.caches.texts.borrow();
            assert_eq!(cache.bytes, before, "not charged: {len} bytes");
            assert!(cache.bytes <= TEXT_CACHE_BUDGET);
            assert_eq!(cache.count, 1, "only the short string is cached");
        }
        // At the limit it is cached.
        let fits = "b".repeat(MAX_ENTRY_COST - ENTRY_OVERHEAD);
        m.measure(&fits, &style, None);
        assert_eq!(m.caches.texts.borrow().count, 2);
    }

    #[test]
    fn a_width_in_use_survives_a_live_resize() {
        let m = MacTextMeasurer::new();
        let style = style();
        let floor = m.measure(SENTENCE, &style, Some(1.0));
        for i in 0..50 {
            m.measure(SENTENCE, &style, Some(100.0 + i as f32));
            let before = measurements();
            assert_eq!(m.measure(SENTENCE, &style, Some(1.0)), floor);
            assert_eq!(measurements(), before, "the floor was re-measured at {i}");
        }
    }

    #[test]
    fn clear_forgets_every_measurement() {
        let m = MacTextMeasurer::new();
        m.measure(SENTENCE, &style(), Some(80.0));
        m.clear();
        assert_eq!(m.cached_texts(), 0);
        let before = measurements();
        m.measure(SENTENCE, &style(), Some(80.0));
        assert!(measurements() > before, "measured again after clear");
    }

    // SAFETY: defers to the system allocator; the counter is a const-init
    // thread-local `Cell`, which never allocates.
    unsafe impl GlobalAlloc for CountingAllocator {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            let _ = ALLOCATIONS.try_with(|n| n.set(n.get() + 1));
            // SAFETY: the caller's contract is forwarded unchanged.
            unsafe { System.alloc(layout) }
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            // SAFETY: the caller's contract is forwarded unchanged.
            unsafe { System.dealloc(ptr, layout) }
        }
    }

    #[global_allocator]
    static GLOBAL: CountingAllocator = CountingAllocator;

    fn allocations_during(f: impl FnOnce()) -> usize {
        let before = ALLOCATIONS.with(Cell::get);
        f();
        ALLOCATIONS.with(Cell::get) - before
    }

    fn style() -> TextStyle {
        TextStyle::default()
    }

    const SENTENCE: &str = "The quick brown fox jumps over the lazy dog";

    #[test]
    fn a_cache_hit_allocates_nothing() {
        let m = MacTextMeasurer::new();
        let style = style();
        let natural = m.measure(SENTENCE, &style, None);
        let wrapped = m.measure(SENTENCE, &style, Some(80.0));
        let fits = m.measure(SENTENCE, &style, Some(1000.0));
        let empty = m.measure("", &style, None);
        let allocations = allocations_during(|| {
            assert_eq!(m.measure(SENTENCE, &style, None), natural);
            assert_eq!(m.measure(SENTENCE, &style, Some(80.0)), wrapped);
            assert_eq!(m.measure(SENTENCE, &style, Some(80.4)), wrapped);
            assert_eq!(m.measure(SENTENCE, &style, Some(1000.0)), fits);
            assert_eq!(m.measure("", &style, None), empty);
        });
        assert_eq!(allocations, 0, "cache hits must not allocate");
    }

    #[test]
    fn text_that_fits_is_its_natural_size_and_adds_no_entry() {
        let m = MacTextMeasurer::new();
        let style = style();
        let natural = m.measure("Hello", &style, None);
        for width in [natural.width, natural.width + 0.5, 500.0] {
            assert_eq!(m.measure("Hello", &style, Some(width)), natural);
        }
        assert_eq!(m.cached_texts(), 1);
        let texts = m.caches.texts.borrow();
        let entry = &texts.by_font[&font_key(&style)]["Hello"];
        assert!(
            entry.wrapped.is_empty(),
            "no wrapped entry for fitting text"
        );
        assert_eq!(entry.longest_run, None, "no run measured for fitting text");
    }

    #[test]
    fn wrapping_never_goes_below_the_longest_word() {
        let m = MacTextMeasurer::new();
        let style = style();
        let longest = m
            .measure("jumps", &style, None)
            .width
            .max(m.measure("quick", &style, None).width);
        for width in [1.0, 5.0, 20.0, longest - 1.0] {
            let size = m.measure(SENTENCE, &style, Some(width));
            assert!(
                size.width >= longest - 1.0,
                "at {width}: {size:?} is narrower than the longest word ({longest})"
            );
        }
    }

    #[test]
    fn cached_results_equal_fresh_measurements() {
        // Every width maps to a whole-point key and is measured at exactly
        // that key, so a warm cache answers what a cold measurer would.
        let warm = MacTextMeasurer::new();
        let style = style();
        let widths: Vec<f32> = (0..400).map(|i| 40.0 + i as f32 * 0.25).collect();
        for &w in widths.iter().chain(widths.iter().rev()) {
            let cold = MacTextMeasurer::new().measure(SENTENCE, &style, Some(w));
            assert_eq!(
                warm.measure(SENTENCE, &style, Some(w)),
                cold,
                "at width {w}"
            );
        }
    }

    #[test]
    fn wrapped_results_fit_the_requested_width() {
        let m = MacTextMeasurer::new();
        let style = style();
        let natural = m.measure(SENTENCE, &style, None);
        let mut w = 60.0;
        while w < natural.width {
            let size = m.measure(SENTENCE, &style, Some(w));
            assert!(
                size.width <= w,
                "at {w}: {size:?} is wider than the constraint"
            );
            assert!(
                size.height > natural.height,
                "at {w}: {size:?} did not wrap"
            );
            w += 3.3;
        }
    }

    #[test]
    fn live_resize_keeps_a_bounded_number_of_widths_per_text() {
        let m = MacTextMeasurer::new();
        let style = style();
        for i in 0..100 {
            m.measure(SENTENCE, &style, Some(60.0 + i as f32));
        }
        let texts = m.caches.texts.borrow();
        assert_eq!(
            texts.by_font[&font_key(&style)][SENTENCE].wrapped.len(),
            WRAPPED_PER_TEXT
        );
    }

    #[test]
    fn unbreakable_runs_follow_appkit_line_breaking() {
        let cases: [(&str, &[&str]); 6] = [
            // Spaces and tabs separate words; AppKit also breaks after a
            // hyphen. Chinese and Japanese break between characters, but a
            // comma stays with the character before it.
            (
                "  well-known  words\tand 日本語テキスト, ok ",
                &[
                    "well-", "known", "words", "and", "日", "本", "語", "テ", "キ", "ス", "ト,",
                    "ok",
                ],
            ),
            // Korean wraps at spaces.
            ("한국어 문장", &["한국어", "문장"]),
            // Thai has no spaces between words; the text system finds the
            // word boundaries.
            ("ภาษาไทยภาษาไทย", &["ภาษา", "ไทย", "ภาษา", "ไทย"]),
            // Explicit zero-width break opportunities.
            ("one\u{200b}two\u{200b}three", &["one", "two", "three"]),
            // No line starts with an ideographic comma or full stop.
            (
                "日本語テキスト、です。",
                &["日", "本", "語", "テ", "キ", "ス", "ト、", "で", "す。"],
            ),
            // A long word has no break opportunity at all.
            (
                "Supercalifragilisticexpialidocious",
                &["Supercalifragilisticexpialidocious"],
            ),
        ];
        for (text, expected) in cases {
            assert_eq!(unbreakable_runs(text), expected, "{text:?}");
        }
    }

    /// The fastest of three cold floors (a new measurer each time) for
    /// `text` repeated `count` times. Only the floor: the wrapped layout at
    /// that width is AppKit's own.
    #[cfg(not(debug_assertions))]
    fn cold_floor_time(text: &str, count: usize) -> std::time::Duration {
        let text = text.repeat(count);
        let style = TextStyle::default();
        (0..3)
            .map(|_| {
                let measurer = MacTextMeasurer::new();
                let start = std::time::Instant::now();
                let _ = measurer.longest_run(&text, &style);
                start.elapsed()
            })
            .min()
            .expect("three runs")
    }

    /// English words, Thai words with no spaces between them, and Japanese,
    /// which breaks between most characters.
    const SCRIPTS: [&str; 3] = ["word ", "ภาษาไทย", "日本語です。"];

    /// The text the cold floor hands the text system's line breaking for
    /// `count` copies of `text`, in UTF-16 units (see `ANALYSED`).
    fn cold_floor_work(text: &str, count: usize) -> usize {
        let text = text.repeat(count);
        let measurer = MacTextMeasurer::new();
        let before = ANALYSED.with(Cell::get);
        let _ = measurer.longest_run(&text, &TextStyle::default());
        ANALYSED.with(Cell::get) - before
    }

    /// Finding the floor is one pass over the text, in every script: four
    /// times the text is about four times the work handed to the text
    /// system, not sixteen. Counted, not timed, so a busy machine cannot
    /// fail it. Searching each break from the start of the text, or giving
    /// each search the whole string, makes the work grow with the square of
    /// the text.
    #[test]
    fn the_longest_run_floor_scales_linearly() {
        for script in SCRIPTS {
            let small = cold_floor_work(script, 2048);
            let large = cold_floor_work(script, 8192);
            let units = script.encode_utf16().count() * 8192;
            let ratio = large as f64 / small as f64;
            println!("{script:?} ×2048: {small}, ×8192: {large} ({units} units), ratio {ratio:.2}");
            assert!(
                ratio < 4.5,
                "{script:?}: {small} units analysed for 2048 copies but {large} for 8192"
            );
            assert!(
                large < units * 32,
                "{script:?}: {large} units analysed for a text of {units}"
            );
        }
    }

    /// In a release build, the cold floor for 8192 words stays within a
    /// frame budget's order of magnitude, in every script. It ran 2.4 s for
    /// English when each break was searched from the start of the text, and
    /// 1.4 s for 2048 × "ภาษาไทย" when each search was given the whole
    /// string. The cost is per break opportunity (each is one call into the
    /// text system, about 1–2 µs), so each script gets 8192 of them: "ภาษาไทย"
    /// is two words, and "日本語です。" breaks five times.
    #[cfg(not(debug_assertions))]
    #[test]
    fn the_cold_floor_for_8192_words_takes_under_50_ms() {
        for (script, words) in SCRIPTS.into_iter().zip([1, 2, 5]) {
            let time = cold_floor_time(script, 8192 / words);
            println!("{script:?} ×{}: {time:?}", 8192 / words);
            assert!(time.as_millis() < 50, "{script:?}: {time:?}");
        }
    }

    /// The runs a walk over the whole text finds: each search is given the
    /// entire text before the break, so it has all the context there is.
    fn runs_with_full_context(text: &str) -> Vec<String> {
        let ns = NSString::from_str(text);
        let attributed = NSAttributedString::initWithString(NSAttributedString::alloc(), &ns);
        let mut bounds = vec![ns.length()];
        let mut end = ns.length();
        while end > 0 {
            let start = attributed.lineBreakBeforeIndex_withinRange(end, NSRange::new(0, end));
            if start == NSNotFound as usize || start == 0 || start >= end {
                break;
            }
            bounds.push(start);
            end = start;
        }
        bounds.push(0);
        bounds.reverse();
        bounds
            .windows(2)
            .map(|pair| {
                ns.substringWithRange(NSRange::new(pair[0], pair[1] - pair[0]))
                    .to_string()
            })
            .map(|run| {
                run.trim_end_matches(|c: char| c.is_whitespace() || c == '\u{200b}')
                    .to_owned()
            })
            .filter(|run| !run.is_empty())
            .collect()
    }

    /// Searching only a window before each break finds the same runs as
    /// searching with the whole text, in texts much longer than the window:
    /// Thai, whose word boundaries need context, Japanese, and a mix with
    /// a run longer than the window.
    #[test]
    fn windowed_runs_match_runs_found_with_the_whole_text() {
        let long_word = "x".repeat(300);
        for text in [
            "ภาษาไทยเป็นภาษาที่ไม่มีการเว้นวรรคระหว่างคำ ".repeat(20),
            "日本語のテキストは、文字と文字の間で改行できます。".repeat(20),
            format!("short words {long_word} then ภาษาไทย and 日本語、です。 ").repeat(5),
        ] {
            assert_eq!(
                unbreakable_runs(&text),
                runs_with_full_context(&text),
                "{text:?}"
            );
        }
    }

    /// Past `MAX_EXACT_LINES`, the estimate stays close to AppKit's own
    /// layout: within 3% for Thai (dictionary breaks) and Latin (spaces).
    #[test]
    fn the_wrapped_estimate_is_close_to_the_layout() {
        let measurer = MacTextMeasurer::new();
        let style = TextStyle::default();
        for text in ["ภาษาไทย".repeat(1500), "lorem ipsum dolor ".repeat(1200)] {
            for width in [60.0f32, 120.0] {
                let exact = bounding_size(&text, &measurer.attrs(&style), Some(width));
                let estimate = measurer.estimate_wrapped(&text, &style, width);
                let error = (estimate.height - exact.height).abs() / exact.height;
                assert!(error < 0.03, "{estimate:?} vs {exact:?} at {width}");
                assert!(estimate.width <= width);
            }
        }
    }

    /// Hard line breaks end paragraphs, each estimated on its own and each
    /// line one line high: a long paragraph followed by thirty short lines
    /// estimates close to AppKit's layout (it was once each line times the
    /// whole string's natural height, thirty-one times too tall). Through
    /// `measure`, where the paragraph is past `MAX_EXACT_LINES`.
    #[test]
    fn the_wrapped_estimate_counts_hard_breaks_as_lines() {
        let measurer = MacTextMeasurer::new();
        let style = TextStyle::default();
        let cases = [
            "word ".repeat(6000) + &"\nx".repeat(30),
            "word ".repeat(3000) + "\r\n\n" + &"word ".repeat(3000) + "\u{2029}end\n",
        ];
        for text in cases {
            let width = 40.0;
            let exact = bounding_size(&text, &measurer.attrs(&style), Some(width));
            let size = measurer.measure(&text, &style, Some(width));
            let ratio = size.height / exact.height;
            assert!((0.97..1.03).contains(&ratio), "{size:?} vs {exact:?}");
        }
    }

    #[test]
    fn paragraphs_split_at_every_hard_break() {
        assert_eq!(paragraphs("a"), ["a"]);
        assert_eq!(paragraphs("a\nb"), ["a", "b"]);
        assert_eq!(paragraphs("a\r\nb\rc"), ["a", "b", "c"]);
        assert_eq!(paragraphs("a\u{2028}b\u{2029}\u{85}"), ["a", "b", "", ""]);
        assert_eq!(paragraphs("a\n"), ["a", ""]);
        assert_eq!(paragraphs("\n\n"), ["", "", ""]);
    }

    /// The core's min-content probe of a very long paragraph, which would
    /// lay out thousands of lines, takes bounded time. The bound catches a
    /// pathological layout (tens of seconds), not a slow shared CI runner
    /// (3.5 s seen with 2 s).
    #[test]
    fn a_very_long_paragraph_measures_at_min_content_in_bounded_time() {
        let measurer = MacTextMeasurer::new();
        let style = TextStyle::default();
        let text = "ภาษาไทย".repeat(8192);
        let started = std::time::Instant::now();
        let size = measurer.measure(&text, &style, Some(1.0));
        let elapsed = started.elapsed();
        assert!(size.height > 100_000.0, "{size:?}");
        assert!(elapsed < std::time::Duration::from_secs(10), "{elapsed:?}");
    }
}
