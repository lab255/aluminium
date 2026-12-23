//! The registry, the sfnt reader and the headless measurer, against the
//! public Typable Sans 0.301 vendored under `tests/fonts/typable-sans-0.301/`.

use super::*;
use crate::protocol::{FontFamily, Mutation, Prop, TextMeasurer, WidgetKind, WindowId};
use crate::tree::{NodeId, NodeKind, Op, OpError, Ui, WindowOptions};
use crate::{GdiHeuristicMeasurer, HeuristicMeasurer};

macro_rules! font {
    ($file:literal) => {
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fonts/typable-sans-0.301/",
            $file
        ))
    };
}

const REGULAR: &[u8] = font!("TypableSans-Regular.ttf");
const MEDIUM: &[u8] = font!("TypableSans-Medium.ttf");
const SEMIBOLD: &[u8] = font!("TypableSans-SemiBold.ttf");
const BOLD: &[u8] = font!("TypableSans-Bold.ttf");
const VARIABLE: &[u8] = font!("TypableSans[wght,opsz,GRAD].ttf");
const TNUM: &[u8] = font!("TypableSansTnum-Regular.ttf");
const TNUM_BOLD: &[u8] = font!("TypableSansTnum-Bold.ttf");

/// The registry is process-wide and tests run in parallel: each test
/// registers under a family name of its own.
fn family_with(name: &str, files: &[&[u8]]) -> FamilyId {
    let mut id = None;
    for file in files {
        id = Some(register_font(name, FontSource::bytes(file)).expect("registers"));
    }
    id.expect("at least one file")
}

fn parse(bytes: &[u8]) -> sfnt::Face {
    sfnt::parse(bytes).expect("parses")
}

#[test]
fn the_reader_finds_names_weight_and_metrics() {
    let regular = parse(REGULAR);
    assert_eq!(regular.names.family, "Typable Sans");
    assert_eq!(regular.names.typographic_family, "Typable Sans");
    assert_eq!(regular.names.postscript, "TypableSans-Regular");
    assert_eq!(regular.weight, 400);
    assert!(!regular.italic);
    assert!(regular.axes.is_empty());
    assert_eq!(
        regular.metrics,
        sfnt::VMetrics {
            units_per_em: 1000,
            ascender: 975,
            descender: 275,
            line_gap: 0,
            // 0.301's Windows metrics are the typographic ones (0.300's
            // were 1150/450).
            win_ascent: 975,
            win_descent: 275,
        }
    );
    // A static "Medium" is its own legacy family, grouped under the
    // typographic one, as GDI and fontconfig see it.
    let medium = parse(MEDIUM);
    assert_eq!(medium.names.family, "Typable Sans Medium");
    assert_eq!(medium.names.typographic_family, "Typable Sans");
    assert_eq!(medium.names.typographic_subfamily, "Medium");
    assert_eq!(medium.weight, 500);
    assert_eq!(parse(BOLD).weight, 700);
}

#[test]
fn the_reader_finds_the_variable_axes() {
    let face = parse(VARIABLE);
    let tags: Vec<&[u8; 4]> = face.axes.iter().map(|a| &a.tag).collect();
    assert_eq!(tags, [b"wght", b"opsz", b"GRAD"]);
    let wght = face.axes[0];
    assert_eq!((wght.min, wght.default, wght.max), (100.0, 400.0, 900.0));
}

#[test]
fn the_reader_maps_characters_and_advances() {
    let face = parse(REGULAR);
    let a = face.glyphs.glyph('a').expect("a glyph for a");
    assert!(face.glyphs.advance(a) > 0);
    assert!(face.glyphs.glyph('é').is_some());
    // A character the font does not cover.
    assert_eq!(face.glyphs.glyph('漢'), None);
    // Proportional figures: 1 is narrower than 0.
    let one = face.glyphs.glyph('1').unwrap();
    let zero = face.glyphs.glyph('0').unwrap();
    assert!(face.glyphs.advance(one) < face.glyphs.advance(zero));
    // The Tnum static maps the digits to tabular glyphs of one width.
    let tnum = parse(TNUM);
    let widths: Vec<u16> = "0123456789"
        .chars()
        .map(|c| tnum.glyphs.advance(tnum.glyphs.glyph(c).unwrap()))
        .collect();
    assert!(widths.iter().all(|&w| w == widths[0]), "{widths:?}");
}

#[test]
fn the_reader_reads_gpos_pair_kerning() {
    let face = parse(REGULAR);
    let g = |c| face.glyphs.glyph(c).unwrap();
    // Typable Sans is kerned (GPOS `kern`); among the classic pairs at
    // least some must be, and none may be positive.
    let pairs = ["AV", "To", "Ty", "LT", "Yo", "VA", "Te", "P."];
    let kerned: Vec<(&str, f32)> = pairs
        .iter()
        .map(|p| {
            let mut c = p.chars();
            let (l, r) = (c.next().unwrap(), c.next().unwrap());
            (*p, face.glyphs.kerning_at(g(l), g(r), &[]))
        })
        .filter(|(_, k)| *k != 0.0)
        .collect();
    assert!(kerned.len() >= 3, "kerned pairs: {kerned:?}");
    assert!(kerned.iter().all(|(_, k)| *k < 0.0), "{kerned:?}");
}

#[test]
fn woff_and_garbage_are_refused_and_paths_are_read() {
    let woff2 = [b'w', b'O', b'F', b'2', 0, 0, 0, 0];
    assert!(matches!(
        register_font("Refused", FontSource::bytes(woff2)),
        Err(FontError::Unsupported { .. })
    ));
    assert!(matches!(
        register_font("Refused", FontSource::bytes(b"not a font at all")),
        Err(FontError::Unsupported { .. })
    ));
    // A TrueType header whose tables lie outside the file.
    let mut truncated = REGULAR[..64].to_vec();
    truncated.truncate(64);
    assert!(matches!(
        register_font("Refused", FontSource::bytes(&truncated)),
        Err(FontError::Malformed { .. })
    ));
    assert_eq!(
        register_font("  ", FontSource::bytes(REGULAR)),
        Err(FontError::EmptyFamily)
    );
    assert!(matches!(
        register_font("Refused", FontSource::path("/no/such/font.ttf")),
        Err(FontError::Io { .. })
    ));
    assert!(!is_registered(FamilyId::new("Refused")));
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fonts/typable-sans-0.301/TypableSans-Bold.ttf"
    );
    let id = register_font("Read From Disk", FontSource::path(path)).unwrap();
    let faces = faces(id);
    assert_eq!(faces.len(), 1);
    assert_eq!(faces[0].path(), Some(Path::new(path)));
    assert_eq!(faces[0].weight(), FontWeight::BOLD);
}

#[test]
fn registering_interns_by_name_and_is_idempotent() {
    let before = generation();
    let id = register_font("Idempotent Sans", FontSource::bytes(REGULAR)).unwrap();
    let after_first = generation();
    assert!(after_first > before);
    assert_eq!(id, FamilyId::new("idempotent sans"));
    assert_eq!(id.name(), "Idempotent Sans");
    assert_eq!(
        FontFamily::named(" IDEMPOTENT SANS "),
        FontFamily::Named(id)
    );
    let again = register_font("IDEMPOTENT SANS", FontSource::bytes(REGULAR)).unwrap();
    assert_eq!(again, id);
    assert_eq!(faces(id).len(), 1, "the same file twice is one face");
    assert!(is_registered(id));
    assert!(!is_registered(FamilyId::new("Never Registered Sans")));
}

#[test]
fn a_face_named_tnum_is_tabular_unless_told_otherwise() {
    let id = family_with("Tnum Detect", &[REGULAR, TNUM]);
    let faces = faces(id);
    assert_eq!(
        faces.iter().map(|f| f.is_tabular()).collect::<Vec<_>>(),
        [false, true]
    );
    // The typed override wins over the name, both ways.
    let forced = register(
        FontRegistration::new("Tnum Forced", FontSource::bytes(REGULAR)).figures(Figures::Tabular),
    )
    .unwrap();
    assert!(self::faces(forced)[0].is_tabular());
    let plain = register(
        FontRegistration::new("Tnum Plain", FontSource::bytes(TNUM)).figures(Figures::Proportional),
    )
    .unwrap();
    assert!(!self::faces(plain)[0].is_tabular());
    assert!(says_tnum("Typable Sans Tnum"));
    assert!(!says_tnum("Tnumeric Sans"));
}

#[test]
fn faces_are_chosen_by_weight_as_css_does() {
    let id = family_with(
        "Weights Sans",
        &[REGULAR, MEDIUM, SEMIBOLD, BOLD, VARIABLE, TNUM, TNUM_BOLD],
    );
    let pick = |w: u16, figures: Figures, instances: Instances| {
        let face = select_face(id, FontWeight(w), figures, instances).unwrap();
        (face.weight().0, face.is_variable(), face.is_tabular())
    };
    use Figures::{Proportional as P, Tabular as T};
    use Instances::{Static as S, Variable as V};
    // A static stack chooses among the statics.
    assert_eq!(pick(400, P, S), (400, false, false));
    assert_eq!(
        pick(450, P, S),
        (500, false, false),
        "400-500: heavier up to 500"
    );
    assert_eq!(
        pick(300, P, S),
        (400, false, false),
        "below 400: lighter, then heavier"
    );
    assert_eq!(
        pick(650, P, S),
        (700, false, false),
        "above 500: heavier first"
    );
    assert_eq!(pick(900, P, S), (700, false, false), "then lighter");
    // A variable stack draws any weight the axis spans from the variable
    // face.
    assert_eq!(pick(450, P, V), (400, true, false));
    // Tabular figures: GDI draws the Tnum static; the others switch `tnum`
    // on the ordinary face.
    assert_eq!(pick(400, T, S), (400, false, true));
    assert_eq!(pick(700, T, S), (700, false, true));
    assert_eq!(
        pick(600, T, S),
        (700, false, true),
        "the weight rule, among the tabular faces"
    );
    assert_eq!(pick(400, T, V), (400, true, false));
    assert!(select_face(FamilyId::new("No Such Sans"), FontWeight::REGULAR, P, S).is_none());
}

#[test]
fn a_family_of_one_variable_face_serves_a_static_stack_at_its_default() {
    let id = family_with("Only Variable", &[VARIABLE]);
    let face = select_face(
        id,
        FontWeight::BOLD,
        Figures::Proportional,
        Instances::Static,
    )
    .unwrap();
    assert!(face.is_variable());
}

#[test]
fn a_registered_family_measures_with_its_own_advances() {
    let id = family_with("Measured Sans", &[REGULAR]);
    let m = HeuristicMeasurer;
    let text = "Illuminate the minimal";
    let system = m.measure(text, &TextStyle::new(13.0), None);
    let typable = m.measure(
        text,
        &TextStyle::new(13.0).family(FontFamily::Named(id)),
        None,
    );
    assert_ne!(system.width, typable.width);
    // The face's own advances and kerning, scaled to 13 pt, rounded up.
    let face = &faces(id)[0];
    let glyphs = &face.face.glyphs;
    let ids: Vec<u16> = text.chars().map(|c| glyphs.glyph(c).unwrap()).collect();
    let units = ids
        .iter()
        .map(|&g| f32::from(glyphs.advance(g)))
        .sum::<f32>()
        + ids
            .windows(2)
            .map(|p| glyphs.kerning_at(p[0], p[1], &[]))
            .sum::<f32>();
    assert_eq!(typable.width, (units * 13.0 / 1000.0).ceil());
    // Ascender 975 + descender 275 at 1000 units per em: 1.25 em.
    assert_eq!(typable.height, (13.0f32 * 1.25).ceil());
    let metrics = m.font_metrics(&TextStyle::new(13.0).family(FontFamily::Named(id)));
    assert_eq!(
        metrics.ascent + metrics.descent + metrics.line_gap,
        typable.height
    );
    assert!((metrics.descent - 13.0 * 0.275).abs() < 1e-4);
}

#[test]
fn wrapping_a_registered_family_never_breaks_a_word() {
    let id = family_with("Wrapped Sans", &[REGULAR]);
    let style = TextStyle::new(13.0).family(FontFamily::Named(id));
    let m = HeuristicMeasurer;
    let one_line = m.measure("alpha beta gamma delta", &style, None);
    let word = m.measure("gamma", &style, None).width;
    let narrow = m.measure("alpha beta gamma delta", &style, Some(1.0));
    assert_eq!(
        narrow.width,
        word.max(m.measure("alpha", &style, None).width)
            .max(m.measure("delta", &style, None).width)
    );
    assert_eq!(narrow.height, one_line.height * 4.0);
    let three_words = m.measure("alpha beta gamma", &style, None).width;
    let two_lines = m.measure("alpha beta gamma delta", &style, Some(three_words));
    assert_eq!(two_lines.height, one_line.height * 2.0);
}

#[test]
fn an_unknown_family_measures_as_the_system_font() {
    let unknown = FontFamily::named("Nobody Registered This Sans");
    let m = HeuristicMeasurer;
    let style = TextStyle::new(13.0);
    assert_eq!(
        m.measure("Fallback", &style.clone().family(unknown), None),
        m.measure("Fallback", &style, None)
    );
}

/// Set for the copy of this test binary that
/// `the_warning_is_printed_once_per_family` runs.
const WARNING_CHILD: &str = "ALUMINIUM_TEST_FONT_WARNING";

/// What the copy does: use families as mounting text does.
#[test]
fn warning_child() {
    if std::env::var_os(WARNING_CHILD).is_none() {
        return;
    }
    let mut ui = Ui::new();
    label_in(&mut ui, FontFamily::named("Nobody Registered This Sans"));
    note_use(FontFamily::named("Nobody Registered This Sans"));
    note_use(FontFamily::named("Nor This Sans"));
    // Neither a registered family nor the system font is warned about.
    note_use(FontFamily::Named(family_with("Known Sans", &[REGULAR])));
    note_use(FontFamily::System);
    note_use(FontFamily::Named(family_with(
        "Italic Only Sans",
        &[&italic(REGULAR)],
    )));
}

#[test]
fn the_warning_is_printed_once_per_family() {
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "fonts::tests::warning_child", "--nocapture"])
        .env(WARNING_CHILD, "1")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    let warnings: Vec<&str> = stderr
        .lines()
        .filter(|l| l.starts_with("aluminium: font family"))
        .collect();
    let expected: &[&str] = if cfg!(debug_assertions) {
        &[
            "aluminium: font family \"Nobody Registered This Sans\" is not registered; drawing \
             it in the system font (reported once per family)",
            "aluminium: font family \"Nor This Sans\" is not registered; drawing it in the \
             system font (reported once per family)",
            "aluminium: font family \"Italic Only Sans\" has only italic faces, which upright \
             text never uses; drawing it in the system font (reported once per family)",
        ]
    } else {
        &[]
    };
    assert_eq!(warnings, expected);
}

#[test]
fn tabular_figures_measure_with_the_tabular_face() {
    let id = family_with("Figures Sans", &[REGULAR, TNUM]);
    let m = HeuristicMeasurer;
    let style = TextStyle::new(13.0).family(FontFamily::Named(id));
    let tabular = style.clone().figures(Figures::Tabular);
    assert_ne!(
        m.measure("1111", &style, None).width,
        m.measure("0000", &style, None).width
    );
    assert_eq!(
        m.measure("1111", &tabular, None).width,
        m.measure("0000", &tabular, None).width
    );
}

/// A label in a row (natural width) in the family `family`, in a window.
fn label_in(ui: &mut Ui, family: FontFamily) -> Vec<Mutation> {
    ui.apply(&[
        Op::CreateNode {
            id: NodeId(1),
            kind: NodeKind::Row,
        },
        Op::CreateNode {
            id: NodeId(2),
            kind: NodeKind::Label,
        },
        Op::SetProp {
            id: NodeId(2),
            prop: Prop::Text("Illuminate the minimal".into()),
        },
        Op::SetProp {
            id: NodeId(2),
            prop: Prop::FontFamily(family),
        },
        Op::InsertChild {
            parent: NodeId(1),
            child: NodeId(2),
            before: None,
        },
        Op::OpenWindow {
            window: WindowId(1),
            options: WindowOptions::new("Fonts"),
            root: NodeId(1),
        },
    ])
    .unwrap();
    ui.take_mutations()
}

fn label_width(mutations: &[Mutation], widget: crate::protocol::WidgetId) -> Option<f32> {
    mutations.iter().rev().find_map(|m| match m {
        Mutation::SetFrame { id, frame } if *id == widget => Some(frame.width),
        _ => None,
    })
}

#[test]
fn registering_after_mount_re_lays_out_and_re_sends_the_font() {
    let family = FontFamily::named("Late Sans");
    let mut ui = Ui::new();
    let first = label_in(&mut ui, family);
    let label = ui.widget(NodeId(2)).unwrap();
    assert!(first.iter().any(
        |m| matches!(m, Mutation::Create { id, kind: WidgetKind::Label, .. } if *id == label)
    ));
    let system_width = label_width(&first, label).expect("the label is placed");
    let measured = |family| {
        HeuristicMeasurer
            .measure(
                "Illuminate the minimal",
                &TextStyle::new(13.0).family(family),
                None,
            )
            .width
    };
    // Nothing changes while nothing is registered.
    assert!(ui.take_mutations().is_empty());

    ui.apply(&[Op::RegisterFont {
        family: "late sans".into(),
        source: FontSource::bytes(REGULAR),
        figures: None,
    }])
    .unwrap();
    let after = ui.take_mutations();
    assert!(
        after.contains(&Mutation::SetProp {
            id: label,
            prop: Prop::FontFamily(family),
        }),
        "the font is sent again: {after:?}"
    );
    let typable_width = label_width(&after, label).expect("the label is placed again");
    assert_ne!(typable_width, system_width);
    // The frame changed by exactly what the text measures differently
    // (the label's own inset is the same either way).
    assert_eq!(
        typable_width - system_width,
        measured(family) - measured(FontFamily::System)
    );
}

#[test]
fn a_font_op_that_fails_is_rejected_with_the_reason() {
    let mut ui = Ui::new();
    let err = ui
        .apply(&[Op::RegisterFont {
            family: "Broken".into(),
            source: FontSource::bytes(b"wOF2...."),
            figures: None,
        }])
        .unwrap_err();
    let OpError::Font { family, reason } = err else {
        panic!("{err:?}");
    };
    assert_eq!(family, "Broken");
    assert!(reason.contains("WOFF2"), "{reason}");
}

#[test]
fn font_sources_print_without_their_bytes() {
    assert_eq!(
        format!("{:?}", FontSource::bytes(REGULAR)),
        format!("Bytes({} bytes)", REGULAR.len())
    );
}

// ---- Damaged files ---------------------------------------------------------

fn be16(d: &[u8], at: usize) -> usize {
    usize::from(u16::from_be_bytes([d[at], d[at + 1]]))
}

fn be32(d: &[u8], at: usize) -> usize {
    u32::from_be_bytes(d[at..at + 4].try_into().unwrap()) as usize
}

/// Where in `font` the directory record of `tag` is.
fn record_of(font: &[u8], tag: &[u8; 4]) -> usize {
    (0..be16(font, 4))
        .map(|i| 12 + i * 16)
        .find(|&at| &font[at..at + 4] == tag)
        .expect("the font has the table")
}

/// Where in `font` the table `tag` is: offset and length.
fn table_of(font: &[u8], tag: &[u8; 4]) -> (usize, usize) {
    let record = record_of(font, tag);
    (be32(font, record + 8), be32(font, record + 12))
}

fn put16(font: &mut [u8], at: usize, value: u16) {
    font[at..at + 2].copy_from_slice(&value.to_be_bytes());
}

/// `font` with the Windows metrics `ascent` and `descent` (`usWinAscent`,
/// `usWinDescent`).
fn with_win_metrics(font: &[u8], ascent: u16, descent: u16) -> Vec<u8> {
    let mut font = font.to_vec();
    let (os2, _) = table_of(&font, b"OS/2");
    put16(&mut font, os2 + 74, ascent);
    put16(&mut font, os2 + 76, descent);
    font
}

/// `font` with its style bits saying italic.
fn italic(font: &[u8]) -> Vec<u8> {
    let mut font = font.to_vec();
    let (os2, _) = table_of(&font, b"OS/2");
    font[os2 + 63] |= 1;
    font
}

/// `font` without the table `tag`: its record names another one.
fn without(font: &[u8], tag: &[u8; 4]) -> Vec<u8> {
    let mut font = font.to_vec();
    let record = record_of(&font, tag);
    font[record..record + 4].copy_from_slice(b"none");
    font
}

/// The font is refused as an op, naming `table`, and nothing of it is
/// registered.
#[track_caller]
fn refused(font: &[u8], table: &str) {
    let err = Ui::new()
        .apply(&[Op::RegisterFont {
            family: "Damaged Sans".into(),
            source: FontSource::bytes(font),
            figures: None,
        }])
        .unwrap_err();
    let OpError::Font { reason, .. } = err else {
        panic!("{err:?}");
    };
    assert!(reason.contains(table), "{reason}");
    assert!(!is_registered(FamilyId::new("Damaged Sans")));
}

/// The pair subtables of the `kern` feature: (offset in the file, format).
fn pair_subtables(font: &[u8]) -> Vec<(usize, usize)> {
    let (gpos, _) = table_of(font, b"GPOS");
    let lookups = gpos + be16(font, gpos + 8);
    (0..be16(font, lookups))
        .map(|i| lookups + be16(font, lookups + 2 + i * 2))
        .flat_map(|lookup| {
            (0..be16(font, lookup + 4)).filter_map(move |k| {
                let sub = lookup + be16(font, lookup + 6 + k * 2);
                match be16(font, lookup) {
                    2 => Some(sub),
                    9 if be16(font, sub + 2) == 2 => Some(sub + be32(font, sub + 4)),
                    _ => None,
                }
            })
        })
        .map(|sub| (sub, be16(font, sub)))
        .collect()
}

/// A format 4 subtable of `segments` (start, end, idDelta, idRangeOffset)
/// and the terminator, followed by `glyph_ids`.
fn cmap4_subtable(segments: &[(u16, u16, u16, u16)], glyph_ids: &[u16]) -> Vec<u8> {
    let mut segments = segments.to_vec();
    segments.push((0xFFFF, 0xFFFF, 1, 0));
    let n = segments.len() as u16;
    let len = 16 + 8 * n + 2 * glyph_ids.len() as u16;
    let mut sub = Vec::new();
    for v in [4, len, 0, 2 * n, 0, 0, 0] {
        sub.extend_from_slice(&v.to_be_bytes());
    }
    for column in 0..4 {
        if column == 1 {
            sub.extend_from_slice(&[0, 0]); // reservedPad
        }
        for &(start, end, delta, range) in &segments {
            sub.extend_from_slice(&[end, start, delta, range][column].to_be_bytes());
        }
    }
    for g in glyph_ids {
        sub.extend_from_slice(&g.to_be_bytes());
    }
    sub
}

/// A format 12 subtable of `groups` (start, end, first glyph).
fn cmap12_subtable(groups: &[(u32, u32, u32)]) -> Vec<u8> {
    let mut sub = vec![0, 12, 0, 0];
    sub.extend_from_slice(&(16 + 12 * groups.len() as u32).to_be_bytes());
    sub.extend_from_slice(&[0; 4]);
    sub.extend_from_slice(&(groups.len() as u32).to_be_bytes());
    for &(start, end, glyph) in groups {
        for v in [start, end, glyph] {
            sub.extend_from_slice(&v.to_be_bytes());
        }
    }
    sub
}

/// `font` with its `cmap` replaced by `subtables` and `records`
/// (platform, encoding, index of the subtable), put at the end of the file.
/// Records may share a subtable.
fn with_shared_cmap(font: &[u8], subtables: &[Vec<u8>], records: &[(u16, u16, usize)]) -> Vec<u8> {
    let mut offsets = Vec::new();
    let mut at = 4 + 8 * records.len() as u32;
    for sub in subtables {
        offsets.push(at);
        at += sub.len() as u32;
    }
    let mut cmap = vec![0, 0];
    cmap.extend_from_slice(&(records.len() as u16).to_be_bytes());
    for &(platform, encoding, index) in records {
        cmap.extend_from_slice(&platform.to_be_bytes());
        cmap.extend_from_slice(&encoding.to_be_bytes());
        cmap.extend_from_slice(&offsets[index].to_be_bytes());
    }
    for sub in subtables {
        cmap.extend_from_slice(sub);
    }
    let mut font = font.to_vec();
    let start = font.len();
    font.extend_from_slice(&cmap);
    let record = record_of(&font, b"cmap");
    font[record + 8..record + 12].copy_from_slice(&(start as u32).to_be_bytes());
    font[record + 12..record + 16].copy_from_slice(&(cmap.len() as u32).to_be_bytes());
    font
}

/// `font` with its `cmap` replaced by `subtables` (platform, encoding,
/// subtable), one record each.
fn with_cmap(font: &[u8], subtables: &[(u16, u16, Vec<u8>)]) -> Vec<u8> {
    let subs: Vec<Vec<u8>> = subtables.iter().map(|(.., sub)| sub.clone()).collect();
    let records: Vec<(u16, u16, usize)> = subtables
        .iter()
        .enumerate()
        .map(|(i, &(p, e, _))| (p, e, i))
        .collect();
    with_shared_cmap(font, &subs, &records)
}

/// Glyphs of Typable Sans 0.301 Regular with far-apart advances.
const GLYPH_W: u16 = 35;
const GLYPH_I: u16 = 170;
const GLYPH_M: u16 = 180;

/// The idDelta that maps `c` to `glyph`.
fn delta(c: char, glyph: u16) -> u16 {
    glyph.wrapping_sub(c as u16)
}

#[test]
fn the_test_glyphs_are_wide_and_narrow() {
    let face = parse(REGULAR);
    assert_eq!(face.glyphs.glyph('W'), Some(GLYPH_W));
    assert_eq!(face.glyphs.glyph('i'), Some(GLYPH_I));
    assert_eq!(face.glyphs.glyph('m'), Some(GLYPH_M));
}

/// One code point in two segments.
fn overlapping(first: (char, char, u16), second: (char, char, u16)) -> Vec<u8> {
    let seg = |(a, b, d): (char, char, u16)| (a as u16, b as u16, d, 0);
    cmap4_subtable(&[seg(first), seg(second)], &[])
}

/// Format 4 segments that overlap are read differently by the platforms
/// (Core Text and FreeType take the first, HarfBuzz another; Druk Wide
/// Medium Italic, iMovie's, maps U+0394 in two), so the font is refused,
/// naming the first code point two segments cover, even where they agree.
#[test]
fn a_cmap_whose_segments_overlap_is_refused() {
    let d = delta('A', GLYPH_W);
    for (name, sub, at) in [
        // Disagreeing on B.
        (
            "Disagreeing",
            overlapping(('A', 'B', d), ('B', 'B', delta('B', GLYPH_I))),
            "U+0042",
        ),
        // Agreeing on B, at one delta.
        (
            "Agreeing",
            overlapping(('A', 'B', d), ('B', 'C', d)),
            "U+0042",
        ),
        // Agreeing on B, but A is the later segment's only: the
        // platforms do not agree on A.
        (
            "Reaching Left",
            overlapping(('B', 'B', delta('B', GLYPH_W)), ('A', 'C', d)),
            "U+0042",
        ),
    ] {
        let font = with_cmap(REGULAR, &[(3, 1, sub)]);
        let err = register_font(name, FontSource::bytes(&font)).unwrap_err();
        assert!(
            matches!(&err, FontError::Unsupported { reason } if reason.contains(at)),
            "{name}: {err:?}"
        );
        assert!(!is_registered(FamilyId::new(name)));
    }
}

/// The subtable read is the platforms' choice: the first record in
/// HarfBuzz's order, which Core Text and FreeType share, whatever other
/// record names the same subtable, and never another because that one is
/// overlapping or of a format not read here.
#[test]
fn the_cmap_read_is_the_one_the_platforms_choose() {
    let narrow = cmap4_subtable(&[('A' as u16, 'B' as u16, delta('A', GLYPH_I), 0)], &[]);
    let wide = cmap4_subtable(&[('A' as u16, 'B' as u16, delta('A', GLYPH_M), 0)], &[]);
    // (0, 0) names the narrow one; (0, 1) and then (3, 1) the wide one,
    // which (3, 1) ranks first.
    let shared = with_shared_cmap(
        REGULAR,
        &[narrow.clone(), wide.clone()],
        &[(0, 0, 0), (0, 1, 1), (3, 1, 1)],
    );
    assert_eq!(parse(&shared).glyphs.glyph('A'), Some(GLYPH_M));
    // A format 12 comes before every format 4, overlapping or not.
    let ambiguous = overlapping(
        ('A', 'B', delta('A', GLYPH_W)),
        ('B', 'B', delta('B', GLYPH_I)),
    );
    let full = cmap12_subtable(&[('A' as u32, 'B' as u32, u32::from(GLYPH_M))]);
    let face = parse(&with_cmap(
        REGULAR,
        &[(3, 1, ambiguous.clone()), (3, 10, full)],
    ));
    assert_eq!(face.glyphs.glyph('A'), Some(GLYPH_M));
    assert_eq!(face.glyphs.glyph('B'), Some(GLYPH_M + 1));
    // A clean (0, 3) beside an overlapping (3, 1): the platforms read
    // (3, 1), so the font is refused, not read by (0, 3).
    let font = with_cmap(REGULAR, &[(0, 3, narrow.clone()), (3, 1, ambiguous)]);
    assert!(matches!(
        register_font("Clean Below Overlapping", FontSource::bytes(&font)),
        Err(FontError::Unsupported { .. })
    ));
    // The chosen subtable in a format not read here is refused too, not
    // passed over for a format 4.
    // Format 6: length 12, language 0, first code A, one entry.
    let mut format6 = vec![0, 6, 0, 12, 0, 0, 0, b'A', 0, 1];
    format6.extend_from_slice(&GLYPH_W.to_be_bytes());
    let font = with_cmap(REGULAR, &[(3, 1, format6), (0, 3, narrow)]);
    assert!(matches!(
        register_font("Format 6 First", FontSource::bytes(&font)),
        Err(FontError::Unsupported { reason }) if reason.contains("format")
    ));
}

/// OpenType allows each platform and encoding once. Two records of the
/// chosen one naming different subtables are damage: Core Text, HarfBuzz
/// and FreeType each read another (three (3, 1) records, A as W, i and m:
/// 104 headless and on AppKit, 27 on GTK). Records naming one subtable, or
/// of different ranks sharing one, are fine.
#[test]
fn records_of_the_chosen_encoding_naming_different_subtables_are_refused() {
    let one = |glyph| cmap4_subtable(&[('A' as u16, 'A' as u16, delta('A', glyph), 0)], &[]);
    let subs = [one(GLYPH_W), one(GLYPH_I), one(GLYPH_M)];
    let tied = with_shared_cmap(REGULAR, &subs, &[(3, 1, 0), (3, 1, 1), (3, 1, 2)]);
    let err = register_font("Tied Records", FontSource::bytes(&tied)).unwrap_err();
    assert!(
        matches!(&err, FontError::Malformed { reason } if reason.contains("(3, 1)")),
        "{err:?}"
    );
    assert!(!is_registered(FamilyId::new("Tied Records")));
    // Two (3, 1) records naming one subtable.
    let same = with_shared_cmap(REGULAR, &subs, &[(3, 1, 2), (3, 1, 2)]);
    assert_eq!(parse(&same).glyphs.glyph('A'), Some(GLYPH_M));
    // A tie below the chosen rank does not matter.
    let below = with_shared_cmap(REGULAR, &subs, &[(0, 3, 0), (0, 3, 1), (3, 1, 2)]);
    assert_eq!(parse(&below).glyphs.glyph('A'), Some(GLYPH_M));
}

/// A format 4 subtable is read within its own declared length, though the
/// `cmap` table goes on after it.
#[test]
fn a_cmap_subtable_is_read_within_its_declared_length() {
    let mut sub = cmap4_subtable(&[('A' as u16, 'B' as u16, delta('A', GLYPH_W), 0)], &[]);
    let whole = parse(&with_cmap(REGULAR, &[(3, 1, sub.clone())]));
    assert_eq!(whole.glyphs.glyph('A'), Some(GLYPH_W));
    // One word shorter: the terminator's idRangeOffset is outside it.
    let len = u16::from_be_bytes([sub[2], sub[3]]) - 2;
    sub[2..4].copy_from_slice(&len.to_be_bytes());
    refused(&with_cmap(REGULAR, &[(3, 1, sub)]), "cmap");
}

/// Every segment's glyph indices must lie inside the subtable, including
/// those of a segment whose code points another covers too.
#[test]
fn a_covered_segment_with_glyph_indices_outside_the_subtable_is_refused() {
    let sub = cmap4_subtable(
        &[
            ('A' as u16, 'C' as u16, delta('A', GLYPH_W), 0),
            // Inside A–C, its glyph indices far past the end.
            ('B' as u16, 'C' as u16, 0, 0x4000),
        ],
        &[],
    );
    let font = with_cmap(REGULAR, &[(3, 1, sub)]);
    // Damage, not an overlap: the extent is checked first.
    assert!(matches!(
        register_font("Wild Covered Segment", FontSource::bytes(&font)),
        Err(FontError::Malformed { reason }) if reason == "cmap"
    ));
    // Segments out of order by end are damage too.
    let unsorted = cmap4_subtable(
        &[
            ('A' as u16, 'C' as u16, delta('A', GLYPH_W), 0),
            ('A' as u16, 'B' as u16, delta('A', GLYPH_W), 0),
        ],
        &[],
    );
    refused(&with_cmap(REGULAR, &[(3, 1, unsorted)]), "cmap");
}

/// A font file of `tables`, in this order, each padded to four bytes.
fn sfnt(tables: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let n = tables.len() as u16;
    let mut file = vec![0, 1, 0, 0];
    for v in [n, 0, 0, 0] {
        file.extend_from_slice(&v.to_be_bytes());
    }
    let mut at = 12 + 16 * tables.len();
    let mut data = Vec::new();
    for (tag, bytes) in tables {
        file.extend_from_slice(*tag);
        file.extend_from_slice(&[0; 4]);
        file.extend_from_slice(&(at as u32).to_be_bytes());
        file.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
        data.extend_from_slice(bytes);
        data.resize(data.len().next_multiple_of(4), 0);
        at = 12 + 16 * tables.len() + data.len();
    }
    file.extend_from_slice(&data);
    file
}

/// Table `tag` of `font`.
fn table(font: &[u8], tag: &[u8; 4]) -> Vec<u8> {
    let (at, len) = table_of(font, tag);
    font[at..at + len].to_vec()
}

/// An Apple bitmap-only font (NISC18030) has `bhed` where `head` would be,
/// `bdat` and `bloc` for its bitmaps, and no outlines or horizontal metrics:
/// it is not damaged, just not a kind this can measure. A font with
/// outlines and no `head` is damaged, whatever else it has.
#[test]
fn a_bitmap_only_font_is_unsupported_not_malformed() {
    let shared: Vec<(&[u8; 4], Vec<u8>)> = [b"OS/2", b"cmap", b"maxp", b"name", b"post"]
        .into_iter()
        .map(|t| (t, table(REGULAR, t)))
        .collect();
    let with = |extra: &[(&[u8; 4], Vec<u8>)]| {
        let mut tables: Vec<(&[u8; 4], &[u8])> =
            shared.iter().map(|(t, b)| (*t, b.as_slice())).collect();
        tables.extend(extra.iter().map(|(t, b)| (*t, b.as_slice())));
        tables.sort_by_key(|(t, _)| **t);
        sfnt(&tables)
    };
    // The bitmap header is a head; the strike tables need only exist.
    let bitmap_tables = [
        (b"bhed", table(REGULAR, b"head")),
        (b"bdat", vec![0, 2, 0, 0]),
        (b"bloc", vec![0, 2, 0, 0, 0, 0, 0, 0]),
    ];
    let bitmap = with(&bitmap_tables);
    assert!(matches!(
        register_font("Bitmap Only", FontSource::bytes(&bitmap)),
        Err(FontError::Unsupported { reason }) if reason.contains("bitmap-only")
    ));
    assert!(!is_registered(FamilyId::new("Bitmap Only")));
    // With outlines beside the bitmaps, a missing head is damage.
    let mut outlined = bitmap_tables.to_vec();
    outlined.extend([
        (b"glyf", table(REGULAR, b"glyf")),
        (b"loca", table(REGULAR, b"loca")),
    ]);
    refused(&with(&outlined), "head");
    // So it is for an outline font whose head is renamed bhed, or gone.
    let mut renamed = REGULAR.to_vec();
    let record = record_of(&renamed, b"head");
    renamed[record..record + 4].copy_from_slice(b"bhed");
    refused(&renamed, "head");
    refused(&without(REGULAR, b"head"), "head");
}

#[test]
fn a_truncated_gpos_is_refused_not_read_as_a_shorter_one() {
    let (_, len) = table_of(REGULAR, b"GPOS");
    let record = record_of(REGULAR, b"GPOS");
    for keep in [len / 4, len / 2, len * 3 / 4] {
        let mut font = REGULAR.to_vec();
        font[record + 12..record + 16].copy_from_slice(&(keep as u32).to_be_bytes());
        refused(&font, "GPOS");
    }
}

#[test]
fn oversized_class_and_pair_counts_are_refused() {
    let subtables = pair_subtables(REGULAR);
    let (classes, _) = *subtables
        .iter()
        .find(|(_, f)| *f == 2)
        .expect("a class table");
    let mut font = REGULAR.to_vec();
    // 65535 x 65535 cells: 34 GB of value records, were they believed.
    put16(&mut font, classes + 12, u16::MAX);
    put16(&mut font, classes + 14, u16::MAX);
    refused(&font, "GPOS");
    // The same with value records of no size, which "fit" any table.
    put16(&mut font, classes + 4, 0);
    put16(&mut font, classes + 6, 0);
    refused(&font, "GPOS");
    let (pairs, _) = *subtables
        .iter()
        .find(|(_, f)| *f == 1)
        .expect("a pair table");
    let mut font = REGULAR.to_vec();
    put16(&mut font, pairs + 8, u16::MAX);
    refused(&font, "GPOS");
}

#[test]
fn reversed_axis_bounds_are_refused() {
    let (fvar, _) = table_of(VARIABLE, b"fvar");
    let axis = fvar + be16(VARIABLE, fvar + 4);
    assert_eq!(&VARIABLE[axis..axis + 4], b"wght");
    let (min, default, max) = (axis + 4, axis + 8, axis + 12);
    for (a, b) in [(min, max), (min, default), (default, max)] {
        let mut font = VARIABLE.to_vec();
        for i in 0..4 {
            font.swap(a + i, b + i);
        }
        refused(&font, "fvar");
    }
}

/// Every table the reader reads, cut short and with bytes changed: an
/// error or a face that measures, and never a panic. (The time a file may
/// take is `Budget`'s, below.)
#[test]
fn no_damage_to_a_table_makes_the_reader_panic() {
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    let mut random = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed as usize
    };
    let check = |font: &[u8]| {
        let Ok(face) = sfnt::parse(font) else { return };
        let coords = face.normalize(|a| a.max);
        let glyphs: Vec<u16> = "AVATAR 12"
            .chars()
            .filter_map(|c| face.glyphs.glyph(c))
            .map(|g| face.glyphs.tabular(g))
            .collect();
        for g in &glyphs {
            assert!(face.glyphs.advance_at(*g, &coords).is_finite());
        }
        for p in glyphs.windows(2) {
            assert!(face.glyphs.kerning_at(p[0], p[1], &coords).is_finite());
        }
    };
    let unmapped = without(VARIABLE, b"HVAR");
    let read_by_all: &[&[u8; 4]] = &[
        b"head", b"hhea", b"maxp", b"OS/2", b"name", b"hmtx", b"cmap", b"GPOS", b"GSUB",
    ];
    let by_variable: &[&[u8; 4]] = &[b"fvar", b"GDEF", b"HVAR", b"GPOS"];
    let by_gvar: &[&[u8; 4]] = &[b"gvar", b"loca", b"glyf"];
    for (font, tags) in [
        (REGULAR, read_by_all),
        (VARIABLE, by_variable),
        (&unmapped[..], by_gvar),
    ] {
        for tag in tags {
            let (at, len) = table_of(font, tag);
            for _ in 0..4 {
                let mut cut = font.to_vec();
                let keep = (random() % len) as u32;
                let record = record_of(font, tag);
                cut[record + 12..record + 16].copy_from_slice(&keep.to_be_bytes());
                check(&cut);
            }
            for i in 0..12 {
                let mut changed = font.to_vec();
                // Headers and counts are at the front of a table.
                let within = if i % 2 == 0 { len.min(64) } else { len };
                for _ in 0..1 + i % 3 {
                    changed[at + random() % within] = random() as u8;
                }
                check(&changed);
            }
        }
    }
}

/// `font` as the only face of a collection, with `faces` directories of
/// its records and `extra` ones, after everything else.
fn collection(font: &[u8], faces: usize, extra: &[([u8; 4], usize, usize)]) -> Vec<u8> {
    let count = be16(font, 4);
    let mut records = font[12..12 + count * 16].to_vec();
    for (tag, at, len) in extra {
        records.extend_from_slice(tag);
        records.extend_from_slice(&[0; 4]);
        records.extend_from_slice(&(*at as u32).to_be_bytes());
        records.extend_from_slice(&(*len as u32).to_be_bytes());
    }
    let mut file = font.to_vec();
    // Over the old directory: "ttcf", version 1, and the face offsets.
    file[..4].copy_from_slice(b"ttcf");
    file[4..8].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    file[8..12].copy_from_slice(&(faces as u32).to_be_bytes());
    for face in 0..faces {
        let at = file.len() as u32;
        file[12 + face * 4..16 + face * 4].copy_from_slice(&at.to_be_bytes());
        file.extend_from_slice(&font[..4]);
        let count = (count + extra.len()) as u16;
        for v in [count, 0, 0, 0] {
            file.extend_from_slice(&v.to_be_bytes());
        }
        file.extend_from_slice(&records);
    }
    file
}

/// What copies a face's tables one by one (the Win32 backend does) would
/// make a huge file of a small one.
#[test]
fn a_face_whose_tables_overlap_is_refused() {
    let overlap = "overlapping tables";
    let extra: Vec<_> = (0..4000u32)
        .map(|i| {
            let mut tag = i.to_be_bytes();
            tag[0] = b'x';
            (tag, 0, REGULAR.len())
        })
        .collect();
    let small = collection(REGULAR, 1, &extra);
    let total: usize = extra.iter().map(|(.., len)| len).sum();
    assert!(small.len() < 200_000 && total > 300_000_000, "{total}");
    refused(&small, overlap);
    // By a single byte, at either end of another table.
    let (at, len) = table_of(REGULAR, b"glyf");
    for one in [at, at + len - 1] {
        refused(&collection(REGULAR, 1, &[(*b"zzzz", one, 1)]), overlap);
    }
    // One tag, two tables: which is meant?
    refused(
        &collection(REGULAR, 1, &[(*b"head", REGULAR.len(), 0)]),
        "table directory",
    );
    // An empty table is nowhere, and the faces of a collection may share.
    for file in [
        collection(REGULAR, 1, &[(*b"zzzz", at + 1, 0)]),
        collection(REGULAR, 2, &[]),
    ] {
        assert_eq!(parse(&file).names, parse(REGULAR).names);
    }
}

/// Where in `font`'s `gvar` the size of the last tuple of `c`'s glyph is.
fn last_tuple_size(font: &[u8], c: char) -> usize {
    let glyph = usize::from(parse(font).glyphs.glyph(c).unwrap());
    let (gvar, _) = table_of(font, b"gvar");
    let axes = be16(font, gvar + 4);
    let offset = match be16(font, gvar + 14) & 1 {
        1 => be32(font, gvar + 20 + glyph * 4),
        _ => be16(font, gvar + 20 + glyph * 2) * 2,
    };
    let data = gvar + be32(font, gvar + 16) + offset;
    let mut header = data + 4;
    for _ in 1..be16(font, data) & 0x0FFF {
        let index = be16(font, header + 2);
        header += 4;
        header += axes * 2 * usize::from(index & 0x8000 != 0);
        header += axes * 4 * usize::from(index & 0x4000 != 0);
    }
    header
}

/// The y deltas do not matter to a width, but the platform reads them.
#[test]
fn a_gvar_tuple_that_ends_in_its_y_deltas_is_refused() {
    let font = without(VARIABLE, b"HVAR");
    for c in ['A', 'g', '7'] {
        let at = last_tuple_size(&font, c);
        let size = be16(&font, at);
        for keep in [size - 1, size * 3 / 4] {
            let mut cut = font.clone();
            put16(&mut cut, at, keep as u16);
            refused(&cut, "gvar");
        }
    }
}

#[test]
fn many_offsets_to_one_big_table_are_refused() {
    // A lookup of 20,000 subtables that are all the same class table: 40 kB
    // that would be read as 20,000 matrices.
    let count = 20_000u16;
    let mut gpos: Vec<u8> = Vec::new();
    let push = |t: &mut Vec<u8>, values: &[u16]| {
        for v in values {
            t.extend_from_slice(&v.to_be_bytes());
        }
    };
    // Header, then the feature list: `kern`, with lookup 0.
    push(&mut gpos, &[1, 0, 0, 10, 24]);
    push(&mut gpos, &[1]);
    gpos.extend_from_slice(b"kern");
    push(&mut gpos, &[8, 0, 1, 0]);
    // The lookup list, with one lookup.
    push(&mut gpos, &[1, 4, 2, 0, count]);
    let subtable = 6 + count * 2;
    push(&mut gpos, &vec![subtable; usize::from(count)]);
    // Format 2, x advances, 50 x 50 classes, an empty coverage and class
    // definition after the matrix.
    let end = 16 + 2500 * 2;
    push(&mut gpos, &[2, end, 4, 0, end + 4, end + 4, 50, 50]);
    push(&mut gpos, &[0; 2500]);
    push(&mut gpos, &[1, 0, 2, 0]);
    let mut font = REGULAR.to_vec();
    let at = font.len() as u32;
    let record = record_of(&font, b"GPOS");
    font[record + 8..record + 12].copy_from_slice(&at.to_be_bytes());
    font[record + 12..record + 16].copy_from_slice(&(gpos.len() as u32).to_be_bytes());
    font.extend_from_slice(&gpos);
    refused(&font, "GPOS");
}

// ---- One face per slot -----------------------------------------------------

#[test]
fn the_last_registration_for_a_slot_wins_and_frees_the_first() {
    let id = family_with("Replaced Sans", &[REGULAR, BOLD]);
    let first = select_face(
        id,
        FontWeight::REGULAR,
        Figures::Proportional,
        Instances::Static,
    )
    .unwrap();
    let old_bytes = Arc::downgrade(first.data());
    let old_id = first.id();
    drop(first);
    assert!(old_bytes.upgrade().is_some());
    let before = generation();
    // Another file that is also regular, upright and proportional.
    let mut other = REGULAR.to_vec();
    other.push(0);
    family_with("Replaced Sans", &[&other]);
    assert!(changed_since(before).1.contains(&id));
    let weights: Vec<u16> = faces(id).iter().map(|f| f.weight().0).collect();
    assert_eq!(weights, [700, 400], "the bold face stays, one regular");
    let now = select_face(
        id,
        FontWeight::REGULAR,
        Figures::Proportional,
        Instances::Static,
    )
    .unwrap();
    assert_eq!(now.data().len(), other.len());
    assert!(!current_ids().contains(&old_id));
    assert!(current_ids().contains(&now.id()));
    assert!(old_bytes.upgrade().is_none(), "the old bytes are freed");
    // Slots of their own: a variable font, tabular figures, an italic.
    family_with(
        "Replaced Sans",
        &[VARIABLE, TNUM, &italic(REGULAR), &italic(BOLD)],
    );
    assert_eq!(faces(id).len(), 6);
}

#[test]
fn replacing_a_face_re_lays_out_its_text() {
    let id = family_with("Swapped Sans", &[REGULAR]);
    let family = FontFamily::Named(id);
    let mut ui = Ui::new();
    let first = label_in(&mut ui, family);
    let label = ui.widget(NodeId(2)).unwrap();
    // The bold file, in the regular slot.
    let mut heavy = BOLD.to_vec();
    let (os2, _) = table_of(&heavy, b"OS/2");
    put16(&mut heavy, os2 + 4, 400);
    ui.apply(&[Op::RegisterFont {
        family: "Swapped Sans".into(),
        source: FontSource::bytes(&heavy),
        figures: None,
    }])
    .unwrap();
    let after = ui.take_mutations();
    assert!(
        after.contains(&Mutation::SetProp {
            id: label,
            prop: Prop::FontFamily(family),
        }),
        "the font is sent again: {after:?}"
    );
    assert!(label_width(&after, label).unwrap() > label_width(&first, label).unwrap());
}

#[test]
fn an_italic_face_is_never_drawn_for_upright_text() {
    let slanted = italic(REGULAR);
    let id = family_with("Slanted Sans", &[&slanted, BOLD]);
    for instances in [Instances::Static, Instances::Variable] {
        let face = select_face(id, FontWeight::REGULAR, Figures::Proportional, instances).unwrap();
        assert!(!face.is_italic(), "the bold upright face is the only one");
    }
    let only = family_with("Only Slanted Sans", &[&slanted]);
    assert!(select_face(
        only,
        FontWeight::REGULAR,
        Figures::Proportional,
        Instances::Variable
    )
    .is_none());
    let style = TextStyle::new(13.0);
    assert_eq!(
        HeuristicMeasurer.measure(
            "Upright",
            &style.clone().family(FontFamily::Named(only)),
            None
        ),
        HeuristicMeasurer.measure("Upright", &style, None)
    );
}

#[test]
fn weights_match_in_css_order() {
    let order = |want: u16| {
        let mut weights = [100, 300, 400, 450, 500, 600, 900];
        weights.sort_by_key(|&has| css_weight_order(want, has));
        weights
    };
    assert_eq!(order(400), [400, 450, 500, 300, 100, 600, 900]);
    assert_eq!(order(480), [500, 450, 400, 300, 100, 600, 900]);
    assert_eq!(order(350), [300, 100, 400, 450, 500, 600, 900]);
    assert_eq!(order(550), [600, 900, 500, 450, 400, 300, 100]);
    // Unlike "the nearest": 510 is 10 from 500 and 90 from 600.
    assert_eq!(order(510)[0], 600);
    // A variable face matches the weight it can draw nearest to the one
    // asked for, against the statics beside it.
    let mut light_only = VARIABLE.to_vec();
    let (fvar, _) = table_of(&light_only, b"fvar");
    let max = fvar + be16(&light_only, fvar + 4) + 12;
    put16(&mut light_only, max, 450);
    let id = family_with("Narrow Range Sans", &[&light_only, BOLD]);
    let pick = |w: u16| {
        select_face(
            id,
            FontWeight(w),
            Figures::Proportional,
            Instances::Variable,
        )
        .unwrap()
        .is_variable()
    };
    assert!(pick(300) && pick(500));
    assert!(!pick(600) && !pick(700));
}

// ---- Variable instances ----------------------------------------------------

/// Set for its many kerned and tabular pairs.
const SPECIMEN: &str = "WAVE 6 BUNDLES TYPABLE 2048";

/// `SPECIMEN`'s advances without kerning, in units, at (weight, size):
/// from fontTools' instancer, a second implementation (fontTools 4.60,
/// Typable 0.300, whose glyphs 0.301 keeps; the same as the interim build's).
const ADVANCES: [(f32, [(u16, f32); 4]); 3] = [
    (
        8.0,
        [
            (100, 16090.0),
            (400, 16527.0),
            (600, 17069.0),
            (900, 17877.0),
        ],
    ),
    (
        14.0,
        [
            (100, 15225.0),
            (400, 15664.0),
            (600, 16160.0),
            (900, 16918.0),
        ],
    ),
    (
        28.0,
        [
            (100, 14566.0),
            (400, 15256.0),
            (600, 15747.0),
            (900, 16490.0),
        ],
    ),
];

#[test]
fn a_variable_face_has_the_advances_of_the_instance_asked_for() {
    let from_hvar = family_with("Instances HVAR", &[VARIABLE]);
    let from_gvar = family_with("Instances gvar", &[&without(VARIABLE, b"HVAR")]);
    for id in [from_hvar, from_gvar] {
        let face = &faces(id)[0];
        for (size, weights) in ADVANCES {
            for (weight, expected) in weights {
                let style = TextStyle::new(size).weight(FontWeight(weight));
                let coords = face.coordinates(&style, TextStack::Shaping);
                let glyphs = &face.face.glyphs;
                let units: f32 = SPECIMEN
                    .chars()
                    .map(|c| glyphs.advance_at(glyphs.glyph(c).unwrap(), &coords))
                    .sum();
                // Each of the 27 advances is rounded in the reference.
                assert!(
                    (units - expected).abs() < 14.0,
                    "{id:?} {weight} at {size}: {units}, not {expected}"
                );
            }
        }
    }
}

#[test]
fn a_variable_face_kerns_as_the_instance_asked_for() {
    let id = family_with("Instance Kerning", &[VARIABLE]);
    let face = &faces(id)[0];
    // Core Text's widths, kerning included, in units per em (macOS 27,
    // Typable 0.300).
    for (size, weights) in [
        (
            8.0,
            [
                (100, 15956.0),
                (400, 16401.0),
                (600, 16947.0),
                (900, 17767.0),
            ],
        ),
        (
            17.0,
            [
                (100, 14930.0),
                (400, 15429.0),
                (600, 15936.0),
                (900, 16695.0),
            ],
        ),
        (
            28.0,
            [
                (100, 14402.0),
                (400, 15098.0),
                (600, 15598.0),
                (900, 16348.0),
            ],
        ),
    ] {
        for (weight, expected) in weights {
            let style = TextStyle::new(size).weight(FontWeight(weight));
            let coords = face.coordinates(&style, TextStack::Shaping);
            let width = face.line_width_as(SPECIMEN, &style, &coords, TextStack::Shaping);
            let units = width * 1000.0 / size;
            assert!(
                (units - expected).abs() < 16.0,
                "{weight} at {size}: {units}, not {expected}"
            );
        }
    }
}

/// Pairs that kern by a format 1 table, whose variation offsets are from
/// the first glyph's own set of pairs, and one that does by format 2, whose
/// are from the subtable.
#[test]
fn both_formats_of_pair_kerning_vary_with_the_instance() {
    let id = family_with("Pair Formats", &[VARIABLE]);
    let face = &faces(id)[0];
    // Core Text's widths of twelve pairs in points: "Tř", "47", "AV"
    // (macOS 27, Typable 0.300, which kerns "Tř" tighter than the interim
    // build).
    for (size, weight, expected) in [
        (8.0, 100, [90.82, 111.95, 111.46]),
        (8.0, 900, [115.20, 119.91, 139.13]),
        (17.0, 100, [180.29, 226.01, 222.40]),
        (17.0, 600, [205.06, 233.39, 254.29]),
        (17.0, 900, [230.21, 240.94, 279.86]),
        (28.0, 100, [286.65, 359.41, 358.97]),
        (28.0, 900, [370.61, 392.60, 454.17]),
    ] {
        let style = TextStyle::new(size).weight(FontWeight(weight));
        let coords = face.coordinates(&style, TextStack::Shaping);
        for (pair, expected) in ["Tř", "47", "AV"].into_iter().zip(expected) {
            let width = face.line_width_as(&pair.repeat(12), &style, &coords, TextStack::Shaping);
            assert!(
                (width - expected).abs() < 0.25,
                "{pair} {weight} at {size}: {width}, not {expected}"
            );
        }
    }
}

#[test]
fn a_shaping_stack_measures_tabular_figures_by_the_tnum_feature() {
    let id = family_with("Feature Figures", &[REGULAR]);
    let style = TextStyle::new(100.0).family(FontFamily::Named(id));
    let width = |text: &str, figures| {
        HeuristicMeasurer
            .measure(text, &style.clone().figures(figures), None)
            .width
    };
    assert_ne!(
        width("1111", Figures::Proportional),
        width("0000", Figures::Proportional)
    );
    // 664 units each.
    assert_eq!(width("1111", Figures::Tabular), 266.0);
    assert_eq!(width("0000", Figures::Tabular), 266.0);
}

// ---- GDI -------------------------------------------------------------------

#[test]
fn windows_measures_registered_families_as_gdi_draws_them() {
    let id = family_with("Gdi Sans", &[REGULAR, BOLD, VARIABLE, TNUM]);
    let style = |size: f32| TextStyle::new(size).family(FontFamily::Named(id));
    let gdi = GdiHeuristicMeasurer;
    // Measured on Windows: advances and kerning in whole pixels each; no
    // kerning in a font without `GSUB`; lines of round(0.975 em) +
    // round(0.275 em), Typable 0.301's Windows metrics, which are its
    // typographic ones.
    let unshaped = without(REGULAR, b"GSUB");
    let unshaped = FontFamily::Named(family_with("Gdi Unshaped Sans", &[&unshaped]));
    let width = |measurer: &dyn TextMeasurer, family| {
        let style = TextStyle::new(11.0).family(family);
        measurer.measure("AVATAR Toyota WAVE", &style, None).width
    };
    assert_eq!(width(&gdi, FontFamily::Named(id)), 107.0);
    assert_eq!(width(&gdi, unshaped), 113.0);
    let static_only = FontFamily::Named(family_with("Gdi Static Sans", &[REGULAR]));
    assert_eq!(width(&HeuristicMeasurer, static_only), 109.0);
    for (size, line) in [(11.0, 14.0), (13.0, 17.0), (14.0, 18.0)] {
        assert_eq!(gdi.measure("Typable", &style(size), None).height, line);
        let metrics = gdi.font_metrics(&style(size));
        assert_eq!(metrics.ascent + metrics.descent, line);
        assert_eq!(metrics.ascent, (0.975 * size).round());
    }
    // A face whose Windows metrics differ from its typographic ones (0.300's
    // 1150/450) has GDI's lines, each part rounded.
    let tall = with_win_metrics(REGULAR, 1150, 450);
    let tall = FontFamily::Named(family_with("Gdi Tall Sans", &[&tall]));
    for (size, line) in [(11.0, 18.0), (13.0, 21.0), (14.0, 22.0)] {
        let style = TextStyle::new(size).family(tall);
        assert_eq!(gdi.measure("Typable", &style, None).height, line);
        assert_eq!(gdi.font_metrics(&style).ascent, (1.15 * size).round());
        assert_eq!(
            HeuristicMeasurer.measure("Typable", &style, None).height,
            (1.25f32 * size).ceil()
        );
    }
    // Tabular figures are the tabular static's.
    let tabular = style(13.0).figures(Figures::Tabular);
    assert_eq!(
        gdi.measure("1111", &tabular, None),
        gdi.measure("0000", &tabular, None)
    );
    // Another family is measured as ever.
    assert_eq!(
        gdi.measure("Typable", &TextStyle::new(13.0), None),
        HeuristicMeasurer.measure("Typable", &TextStyle::new(13.0), None)
    );
}

#[test]
fn a_headless_ui_with_windows_metrics_lays_out_as_gdi_does() {
    use crate::metrics::{ControlMetrics, DefaultMetrics, PlatformMetrics};
    use crate::protocol::{Appearance, ControlSize, Rgba, SystemColor};
    /// The default metrics, on `0`.
    struct On(crate::Platform);
    impl PlatformMetrics for On {
        fn control_metrics(&self, kind: WidgetKind, size: ControlSize) -> ControlMetrics {
            DefaultMetrics.control_metrics(kind, size)
        }
        fn body_font(&self) -> TextStyle {
            DefaultMetrics.body_font()
        }
        fn system_color(&self, color: SystemColor, appearance: Appearance) -> Rgba {
            DefaultMetrics.system_color(color, appearance)
        }
        fn platform(&self) -> crate::Platform {
            self.0
        }
    }
    // Windows metrics taller than the typographic ones (Typable 0.300's
    // 1150/450; 0.301's are the same as its typographic ones).
    let tall = with_win_metrics(REGULAR, 1150, 450);
    let id = family_with("Preset Sans", &[&tall]);
    let height = |platform| {
        let app = crate::App::new().window(crate::Window::new("Fonts", move || {
            crate::Text::new("Typable")
                .font_family(FontFamily::Named(id))
                .font_size(14.0)
                .into()
        }));
        let ui = crate::headless::HeadlessUi::with_metrics(app, On(platform));
        let label = ui.find_by_text("Typable").unwrap();
        ui.absolute_frame(label).height
    };
    let (windows, others) = (crate::Platform::Windows, crate::Platform::Linux);
    assert_eq!(height(windows), 22.0);
    assert_eq!(height(others), 18.0);
}
