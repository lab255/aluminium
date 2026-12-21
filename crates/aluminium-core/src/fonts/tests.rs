//! The registry, the sfnt reader and the headless measurer, against the
//! interim Typable Sans build vendored under `tests/fonts/`.

use super::*;
use crate::protocol::{FontFamily, Mutation, Prop, TextMeasurer, WidgetKind, WindowId};
use crate::tree::{NodeId, NodeKind, Op, OpError, Ui, WindowOptions};
use crate::HeuristicMeasurer;

macro_rules! font {
    ($file:literal) => {
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fonts/typable-sans-interim/",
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
            line_gap: 0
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
    // The interim build is kerned (README); among the classic pairs at
    // least some must be, and none may be positive.
    let pairs = ["AV", "To", "Ty", "LT", "Yo", "VA", "Te", "P."];
    let kerned: Vec<(&str, i32)> = pairs
        .iter()
        .map(|p| {
            let mut c = p.chars();
            let (l, r) = (c.next().unwrap(), c.next().unwrap());
            (*p, face.glyphs.kerning(g(l), g(r)))
        })
        .filter(|(_, k)| *k != 0)
        .collect();
    assert!(kerned.len() >= 3, "kerned pairs: {kerned:?}");
    assert!(kerned.iter().all(|(_, k)| *k < 0), "{kerned:?}");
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
        "/../../tests/fonts/typable-sans-interim/TypableSans-Bold.ttf"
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
    // A static stack takes the nearest static.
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
    assert_eq!(pick(600, T, S), (700, false, true), "the nearest tabular");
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
    assert_eq!(typable.width, face.line_width(text, 13.0).ceil());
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
fn an_unknown_family_measures_as_the_system_font_and_warns_once() {
    let unknown = FontFamily::named("Nobody Registered This Sans");
    let m = HeuristicMeasurer;
    let style = TextStyle::new(13.0);
    assert_eq!(
        m.measure("Fallback", &style.clone().family(unknown), None),
        m.measure("Fallback", &style, None)
    );
    let FontFamily::Named(id) = unknown else {
        unreachable!()
    };
    assert!(!warned(id));
    note_use(unknown);
    assert_eq!(warned(id), cfg!(debug_assertions));
    // A registered family is never warned about.
    let known = family_with("Known Sans", &[REGULAR]);
    note_use(FontFamily::Named(known));
    assert!(!warned(known));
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
