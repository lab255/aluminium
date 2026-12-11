//! Text measurement backed by AppKit's `NSString` drawing APIs, so that the
//! core's layout matches what AppKit will actually render.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use aluminium_core::protocol::{FontFamily, Size, TextMeasurer, TextStyle};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::AnyThread;
use objc2_app_kit::{
    NSAttributedStringAppKitAdditions, NSFont, NSFontAttributeName, NSFontWeightBold,
    NSFontWeightRegular, NSStringDrawingOptions, NSStringNSExtendedStringDrawing,
};
use objc2_foundation::{NSAttributedString, NSDictionary, NSNotFound, NSRange, NSSize, NSString};

/// Width constraint used when the text may not wrap. Large enough for any
/// real label, small enough to stay numerically safe as a `CGFloat`.
const UNBOUNDED: f64 = 1.0e6;

/// Families this backend renders. The widget controller skips the setter
/// for any other family, and the measurer reports it unsupported so the core
/// keeps measuring with the family still on screen.
pub(crate) fn supports_family(family: FontFamily) -> bool {
    matches!(
        family,
        FontFamily::System | FontFamily::Mono | FontFamily::MonoDigits
    )
}

/// The system UI font at `size`, bold or regular. Shared by the measurer and
/// the widget controller so measured and rendered text use identical fonts.
pub(crate) fn system_font(size: f32, bold: bool, family: FontFamily) -> Retained<NSFont> {
    // SAFETY: The `NSFontWeight*` statics are plain CGFloat constants
    // exported by AppKit; reading them has no side effects.
    let weight = if bold {
        unsafe { NSFontWeightBold }
    } else {
        unsafe { NSFontWeightRegular }
    };
    match family {
        FontFamily::System => NSFont::systemFontOfSize_weight(f64::from(size), weight),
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

/// Font-identity key: (size bits, bold, family).
type FontKey = (u32, bool, FontFamily);

/// What the measurer knows about one string in one font.
struct TextEntry {
    /// The unconstrained size: every line at its natural width.
    natural: Size,
    /// The width of the widest run that cannot break across lines (see
    /// [`unbreakable_runs`]); measured the first time a wrap width narrower
    /// than `natural` is asked for.
    longest_run: Option<f32>,
    /// Wrapped sizes keyed by the whole-point width they were measured at,
    /// most recent last. Live resize asks for a new width on every tick, so
    /// this holds only the last few.
    wrapped: Vec<(u32, Size)>,
}

/// Wrapped sizes remembered per string. A window being resized asks for
/// one width per tick, so older widths are rarely asked for again.
const WRAPPED_PER_TEXT: usize = 8;

/// `boundingRectWithSize` dominates layout cost (~9µs a call); taffy's own
/// cache is keyed on available space and misses during live resize even when
/// the result cannot change. Strings remembered before the memo resets
/// wholesale — a full window of text re-measures in single-digit
/// milliseconds, so a rare clear beats tracking recency.
const TEXT_CACHE_CAP: usize = 4096;

/// The AppKit [`TextMeasurer`]: measures with `boundingRectWithSize:
/// options:attributes:context:` in the fonts the widgets render with, so the
/// core's layout matches what AppKit draws.
///
/// Fonts and results are cached. A repeat measure of a string is a pair of
/// hash lookups by `&str` and allocates nothing. A wrapping measure returns
/// the natural size when the text already fits, never measures narrower
/// than the widest unbreakable run (so a min-content probe at width 1 gets
/// the longest word, not one character per line), and caches each result
/// under the whole-point width it was actually measured at.
pub struct MacTextMeasurer {
    fonts: RefCell<HashMap<FontKey, Retained<NSFont>>>,
    texts: RefCell<HashMap<FontKey, HashMap<String, TextEntry>>>,
    /// Strings across all fonts in `texts`.
    text_count: Cell<usize>,
    /// Empty text measures as (0, line-height); memoized per font so the
    /// "Ag" probe runs once, not on every empty label.
    line_heights: RefCell<HashMap<FontKey, f32>>,
}

impl MacTextMeasurer {
    /// A measurer with empty caches.
    pub fn new() -> Self {
        Self {
            fonts: RefCell::new(HashMap::new()),
            texts: RefCell::new(HashMap::new()),
            text_count: Cell::new(0),
            line_heights: RefCell::new(HashMap::new()),
        }
    }

    fn font(&self, style: &TextStyle) -> Retained<NSFont> {
        self.fonts
            .borrow_mut()
            .entry(font_key(style))
            .or_insert_with(|| system_font(style.size, style.bold, style.family))
            .clone()
    }

    fn attrs(&self, style: &TextStyle) -> Retained<NSDictionary<NSString, AnyObject>> {
        let font = self.font(style);
        // SAFETY: `NSFontAttributeName` is a constant NSString exported by
        // AppKit; reading the static has no side effects.
        let key: &NSString = unsafe { NSFontAttributeName };
        let font_obj: &AnyObject = &font;
        NSDictionary::from_slices(&[key], &[font_obj])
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
        {
            let mut texts = self.texts.borrow_mut();
            if let Some(entry) = texts
                .get_mut(&key)
                .and_then(|by_text| by_text.get_mut(text))
            {
                return f(entry);
            }
        }
        let natural = bounding_size(text, &self.attrs(style), None);
        let mut texts = self.texts.borrow_mut();
        if self.text_count.get() >= TEXT_CACHE_CAP {
            texts.clear();
            self.text_count.set(0);
        }
        self.text_count.set(self.text_count.get() + 1);
        let entry = texts
            .entry(key)
            .or_default()
            .entry(text.to_owned())
            .or_insert(TextEntry {
                natural,
                longest_run: None,
                wrapped: Vec::new(),
            });
        f(entry)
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

    /// Strings currently cached, across fonts.
    #[cfg(test)]
    fn cached_texts(&self) -> usize {
        self.texts.borrow().values().map(HashMap::len).sum()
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

    fn measure(&self, text: &str, style: &TextStyle, max_width: Option<f32>) -> Size {
        if text.is_empty() {
            // Contract: empty text measures as (0, line-height).
            let font_key = font_key(style);
            if let Some(&height) = self.line_heights.borrow().get(&font_key) {
                return Size::new(0.0, height);
            }
            let line = bounding_size("Ag", &self.attrs(style), None);
            self.line_heights.borrow_mut().insert(font_key, line.height);
            return Size::new(0.0, line.height);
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
            entry
                .wrapped
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, size)| *size)
        }) {
            return size;
        }
        let size = bounding_size(text, &self.attrs(style), Some(width));
        self.with_entry(text, style, |entry| {
            if entry.wrapped.len() >= WRAPPED_PER_TEXT {
                entry.wrapped.remove(0);
            }
            entry.wrapped.push((key, size));
        });
        size
    }
}

fn font_key(style: &TextStyle) -> FontKey {
    (style.size.to_bits(), style.bold, style.family)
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
        let attributed = NSAttributedString::initWithString(NSAttributedString::alloc(), &slice);
        // Take each break this window gives with enough context before it.
        let mut local_end = end - from;
        loop {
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

    /// Counts this thread's heap allocations, so a test can assert that a
    /// code path allocates nothing without seeing other tests' threads.
    struct CountingAllocator;

    thread_local! {
        static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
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
        let texts = m.texts.borrow();
        let entry = &texts[&font_key(&style)]["Hello"];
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
        let texts = m.texts.borrow();
        assert_eq!(
            texts[&font_key(&style)][SENTENCE].wrapped.len(),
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

    /// The cold longest-run floor for `words` repetitions of "word ", the
    /// fastest of three runs, each with a fresh measurer.
    /// The fastest of three cold floors (a new measurer each time) for
    /// `text` repeated `count` times. Only the floor: the wrapped layout at
    /// that width is AppKit's own.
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

    /// Finding the floor is one pass over the text, in every script: four
    /// times the text takes about four times as long, not sixteen.
    #[test]
    fn the_longest_run_floor_scales_linearly() {
        for script in SCRIPTS {
            let small = cold_floor_time(script, 2048);
            let large = cold_floor_time(script, 8192);
            let ratio = large.as_secs_f64() / small.as_secs_f64();
            println!("{script:?} ×2048: {small:?}, ×8192: {large:?}, ratio {ratio:.1}");
            assert!(
                ratio < 8.0,
                "{script:?}: {small:?} for 2048 but {large:?} for 8192"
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
}
