//! Every published wire tag, pinned: an enum variant encodes as its index in
//! declaration order. Each `index` function is an exhaustive match, so a new
//! variant does not compile until it is listed here, and moving one fails
//! the test. Generated from the enum declarations; keep them in step.

use super::super::*;
use super::encode;
use crate::protocol::*;
use crate::style::Style;

/// The tag postcard writes for a value: the byte after the version.
fn tag<T: serde::Serialize>(value: &T) -> u8 {
    encode(value).unwrap()[1]
}

fn index_op(value: &Op) -> u8 {
    match value {
        Op::CreateNode { .. } => 0,
        Op::SetProp { .. } => 1,
        Op::SetStyle { .. } => 2,
        Op::InsertChild { .. } => 3,
        Op::RemoveNode { .. } => 4,
        Op::Listen { .. } => 5,
        Op::OpenWindow { .. } => 6,
        Op::CloseWindow { .. } => 7,
        Op::StartTimer { .. } => 8,
        Op::StopTimer { .. } => 9,
        Op::SetText { .. } => 10,
        Op::Focus { .. } => 11,
    }
}

fn index_app_event(value: &AppEvent) -> u8 {
    match value {
        AppEvent::Node { .. } => 0,
        AppEvent::Window { .. } => 1,
        AppEvent::Timer { .. } => 2,
        AppEvent::Rejected { .. } => 3,
    }
}

fn index_node_event_kind(value: &NodeEventKind) -> u8 {
    match value {
        NodeEventKind::Clicked => 0,
        NodeEventKind::TextChanged { .. } => 1,
        NodeEventKind::Submitted => 2,
        NodeEventKind::Toggled(..) => 3,
        NodeEventKind::ValueChanged(..) => 4,
        NodeEventKind::SelectionChanged(..) => 5,
        NodeEventKind::HoverChanged(..) => 6,
        NodeEventKind::FocusChanged(..) => 7,
        NodeEventKind::KeyDown { .. } => 8,
    }
}

fn index_window_event_kind(value: &WindowEventKind) -> u8 {
    match value {
        WindowEventKind::CloseRequested => 0,
        WindowEventKind::Resized { .. } => 1,
        WindowEventKind::AppearanceChanged(..) => 2,
        WindowEventKind::ScaleChanged(..) => 3,
    }
}

fn index_op_error(value: &OpError) -> u8 {
    match value {
        OpError::UnknownNode(..) => 0,
        OpError::DuplicateNode(..) => 1,
        OpError::ReservedId(..) => 2,
        OpError::UnknownWindow(..) => 3,
        OpError::DuplicateWindow(..) => 4,
        OpError::CannotInsert { .. } => 5,
        OpError::NotAChild { .. } => 6,
        OpError::RootNotDetached(..) => 7,
        OpError::IsWindowRoot(..) => 8,
        OpError::ZeroDuration => 9,
        OpError::DuplicateTimer(..) => 10,
        OpError::WindowNotOwned(..) => 11,
        OpError::Quitting => 12,
    }
}

fn index_node_kind(value: &NodeKind) -> u8 {
    match value {
        NodeKind::Column => 0,
        NodeKind::Row => 1,
        NodeKind::Spacer => 2,
        NodeKind::Label => 3,
        NodeKind::Button => 4,
        NodeKind::TextInput => 5,
        NodeKind::Checkbox => 6,
        NodeKind::Slider => 7,
        NodeKind::Scroll => 8,
        NodeKind::TextArea => 9,
        NodeKind::Image => 10,
        NodeKind::ProgressBar => 11,
        NodeKind::Select => 12,
        NodeKind::Switch => 13,
        NodeKind::RadioGroup => 14,
        NodeKind::NumberInput => 15,
        NodeKind::Divider => 16,
        NodeKind::Surface => 17,
        NodeKind::SecureInput => 18,
    }
}

fn index_mutation(value: &Mutation) -> u8 {
    match value {
        Mutation::CreateWindow { .. } => 0,
        Mutation::SetWindowTitle { .. } => 1,
        Mutation::Create { .. } => 2,
        Mutation::SetProp { .. } => 3,
        Mutation::SetFrame { .. } => 4,
        Mutation::SetScrollContentSize { .. } => 5,
        Mutation::Destroy { .. } => 6,
        Mutation::CloseWindow { .. } => 7,
        Mutation::Quit => 8,
        Mutation::SetWindowAppearance { .. } => 9,
        Mutation::StartTimer { .. } => 10,
        Mutation::StopTimer { .. } => 11,
        Mutation::ShowFileDialog { .. } => 12,
        Mutation::Reorder { .. } => 13,
        Mutation::Focus { .. } => 14,
    }
}

fn index_event(value: &Event) -> u8 {
    match value {
        Event::WindowResized { .. } => 0,
        Event::WindowCloseRequested { .. } => 1,
        Event::Clicked { .. } => 2,
        Event::TextChanged { .. } => 3,
        Event::Submitted { .. } => 4,
        Event::Toggled { .. } => 5,
        Event::ValueChanged { .. } => 6,
        Event::SelectionChanged { .. } => 7,
        Event::HoverChanged { .. } => 8,
        Event::AppearanceChanged(..) => 9,
        Event::Tick { .. } => 10,
        Event::WindowAppearanceChanged { .. } => 11,
        Event::FileDialogCompleted { .. } => 12,
        Event::TextEdited(..) => 13,
        Event::FocusChanged { .. } => 14,
        Event::KeyDown { .. } => 15,
        Event::WindowScaleChanged { .. } => 16,
    }
}

fn index_prop(value: &Prop) -> u8 {
    match value {
        Prop::Text(..) => 0,
        Prop::Placeholder(..) => 1,
        Prop::Checked(..) => 2,
        Prop::Value(..) => 3,
        Prop::Range { .. } => 4,
        Prop::Enabled(..) => 5,
        Prop::FontSize(..) => 6,
        Prop::Bold(..) => 7,
        Prop::TextColor(..) => 8,
        Prop::Wrap(..) => 9,
        Prop::Align(..) => 10,
        Prop::Source(..) => 11,
        Prop::Symbol(..) => 12,
        Prop::ImageTint(..) => 13,
        Prop::Fit(..) => 14,
        Prop::Indeterminate(..) => 15,
        Prop::Items(..) => 16,
        Prop::Selected(..) => 17,
        Prop::Step(..) => 18,
        Prop::Background(..) => 19,
        Prop::BorderColor(..) => 20,
        Prop::BorderWidth(..) => 21,
        Prop::CornerRadius(..) => 22,
        Prop::Material(..) => 23,
        Prop::FontFamily(..) => 24,
        Prop::Clickable(..) => 25,
        Prop::Hoverable(..) => 26,
        Prop::AccessibilityLabel(..) => 27,
        Prop::AccessibilityHelp(..) => 28,
        Prop::AccessibilityRole(..) => 29,
        Prop::AccessibilityHidden(..) => 30,
        Prop::AccessibilityIdentifier(..) => 31,
        Prop::Hidden(..) => 32,
        Prop::Focusable(..) => 33,
        Prop::KeyEquivalent(..) => 34,
        Prop::ButtonRole(..) => 35,
        Prop::ButtonStyle(..) => 36,
        Prop::ControlSize(..) => 37,
        Prop::Tooltip(..) => 38,
        Prop::LineLimit(..) => 39,
        Prop::Truncation(..) => 40,
        Prop::Selectable(..) => 41,
    }
}

fn index_widget_kind(value: &WidgetKind) -> u8 {
    match value {
        WidgetKind::Label => 0,
        WidgetKind::Button => 1,
        WidgetKind::TextInput => 2,
        WidgetKind::Checkbox => 3,
        WidgetKind::Slider => 4,
        WidgetKind::Scroll => 5,
        WidgetKind::TextArea => 6,
        WidgetKind::Image => 7,
        WidgetKind::ProgressBar => 8,
        WidgetKind::Select => 9,
        WidgetKind::Switch => 10,
        WidgetKind::RadioGroup => 11,
        WidgetKind::NumberInput => 12,
        WidgetKind::Divider => 13,
        WidgetKind::Surface => 14,
        WidgetKind::SecureInput => 15,
    }
}

fn index_native_parent(value: &NativeParent) -> u8 {
    match value {
        NativeParent::Window(..) => 0,
        NativeParent::ScrollContent(..) => 1,
        NativeParent::SurfaceContent(..) => 2,
    }
}

fn index_key(value: &Key) -> u8 {
    match value {
        Key::Character(..) => 0,
        Key::Enter => 1,
        Key::Tab => 2,
        Key::Space => 3,
        Key::Escape => 4,
        Key::Backspace => 5,
        Key::Delete => 6,
        Key::ArrowLeft => 7,
        Key::ArrowRight => 8,
        Key::ArrowUp => 9,
        Key::ArrowDown => 10,
        Key::Home => 11,
        Key::End => 12,
        Key::PageUp => 13,
        Key::PageDown => 14,
        Key::F(..) => 15,
    }
}

fn index_color_value(value: &ColorValue) -> u8 {
    match value {
        ColorValue::Rgba(..) => 0,
        ColorValue::System(..) => 1,
    }
}

fn index_system_color(value: &SystemColor) -> u8 {
    match value {
        SystemColor::Label => 0,
        SystemColor::SecondaryLabel => 1,
        SystemColor::TertiaryLabel => 2,
        SystemColor::PlaceholderText => 3,
        SystemColor::Link => 4,
        SystemColor::Accent => 5,
        SystemColor::WindowBackground => 6,
        SystemColor::ControlBackground => 7,
        SystemColor::Separator => 8,
        SystemColor::SelectedContentBackground => 9,
    }
}

fn index_material(value: &Material) -> u8 {
    match value {
        Material::Glass => 0,
        Material::Sidebar => 1,
        Material::Popover => 2,
    }
}

fn index_window_background(value: &WindowBackground) -> u8 {
    match value {
        WindowBackground::Default => 0,
        WindowBackground::Solid(..) => 1,
        WindowBackground::Glass => 2,
    }
}

fn index_window_appearance(value: &WindowAppearance) -> u8 {
    match value {
        WindowAppearance::System => 0,
        WindowAppearance::Light => 1,
        WindowAppearance::Dark => 2,
    }
}

fn index_appearance(value: &Appearance) -> u8 {
    match value {
        Appearance::Light => 0,
        Appearance::Dark => 1,
    }
}

fn index_font_family(value: &FontFamily) -> u8 {
    match value {
        FontFamily::System => 0,
        FontFamily::Mono => 1,
        FontFamily::MonoDigits => 2,
    }
}

fn index_image_fit(value: &ImageFit) -> u8 {
    match value {
        ImageFit::Contain => 0,
        ImageFit::Cover => 1,
        ImageFit::Stretch => 2,
    }
}

fn index_file_dialog_kind(value: &FileDialogKind) -> u8 {
    match value {
        FileDialogKind::Open => 0,
        FileDialogKind::Save => 1,
    }
}

fn index_text_align(value: &TextAlign) -> u8 {
    match value {
        TextAlign::Start => 0,
        TextAlign::Center => 1,
        TextAlign::End => 2,
    }
}

fn index_control_size(value: &ControlSize) -> u8 {
    match value {
        ControlSize::Small => 0,
        ControlSize::Regular => 1,
        ControlSize::Large => 2,
    }
}

fn index_button_style(value: &ButtonStyle) -> u8 {
    match value {
        ButtonStyle::Bordered => 0,
        ButtonStyle::Prominent => 1,
        ButtonStyle::Plain => 2,
        ButtonStyle::Link => 3,
    }
}

fn index_button_role(value: &ButtonRole) -> u8 {
    match value {
        ButtonRole::Normal => 0,
        ButtonRole::Default => 1,
        ButtonRole::Cancel => 2,
        ButtonRole::Destructive => 3,
    }
}

fn index_truncation(value: &Truncation) -> u8 {
    match value {
        Truncation::None => 0,
        Truncation::End => 1,
        Truncation::Middle => 2,
    }
}

fn index_accessibility_role(value: &AccessibilityRole) -> u8 {
    match value {
        AccessibilityRole::Group => 0,
        AccessibilityRole::Text => 1,
        AccessibilityRole::Heading => 2,
        AccessibilityRole::Button => 3,
        AccessibilityRole::Link => 4,
        AccessibilityRole::Checkbox => 5,
        AccessibilityRole::Switch => 6,
        AccessibilityRole::RadioGroup => 7,
        AccessibilityRole::Slider => 8,
        AccessibilityRole::ProgressIndicator => 9,
        AccessibilityRole::PopUpButton => 10,
        AccessibilityRole::TextField => 11,
        AccessibilityRole::SecureTextField => 12,
        AccessibilityRole::TextArea => 13,
        AccessibilityRole::SpinButton => 14,
        AccessibilityRole::Image => 15,
        AccessibilityRole::ScrollArea => 16,
        AccessibilityRole::Separator => 17,
        AccessibilityRole::List => 18,
        AccessibilityRole::ListItem => 19,
    }
}

#[test]
fn every_variant_encodes_as_its_declaration_index() {
    let samples: Vec<Op> = vec![
        Op::CreateNode {
            id: NodeId(1),
            kind: NodeKind::Column,
        },
        Op::SetProp {
            id: NodeId(1),
            prop: Prop::Hidden(false),
        },
        Op::SetStyle {
            id: NodeId(1),
            style: Style::default(),
        },
        Op::InsertChild {
            parent: NodeId(1),
            child: NodeId(1),
            before: None,
        },
        Op::RemoveNode { id: NodeId(1) },
        Op::Listen {
            id: NodeId(1),
            events: EventMask::NONE,
        },
        Op::OpenWindow {
            window: WindowId(1),
            options: WindowOptions::new(""),
            root: NodeId(1),
        },
        Op::CloseWindow {
            window: WindowId(1),
        },
        Op::StartTimer {
            id: 0,
            ms: 0,
            repeat: false,
        },
        Op::StopTimer { id: 0 },
        Op::SetText {
            id: NodeId(1),
            text: String::new(),
            seq: 0,
        },
        Op::Focus { id: NodeId(1) },
    ];
    assert_eq!(samples.len(), 12, "one sample per variant of Op");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_op(value) as usize,
            i,
            "Op samples are in declaration order"
        );
        assert_eq!(tag(value), index_op(value), "Op tag of {value:?}");
    }
    let samples: Vec<AppEvent> = vec![
        AppEvent::Node {
            id: NodeId(1),
            seq: 0,
            kind: NodeEventKind::Clicked,
        },
        AppEvent::Window {
            window: WindowId(1),
            kind: WindowEventKind::CloseRequested,
        },
        AppEvent::Timer { id: 0 },
        AppEvent::Rejected {
            error: OpError::ZeroDuration,
        },
    ];
    assert_eq!(samples.len(), 4, "one sample per variant of AppEvent");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_app_event(value) as usize,
            i,
            "AppEvent samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_app_event(value),
            "AppEvent tag of {value:?}"
        );
    }
    let samples: Vec<NodeEventKind> = vec![
        NodeEventKind::Clicked,
        NodeEventKind::TextChanged {
            text: String::new(),
            composing: false,
        },
        NodeEventKind::Submitted,
        NodeEventKind::Toggled(false),
        NodeEventKind::ValueChanged(0.0),
        NodeEventKind::SelectionChanged(0),
        NodeEventKind::HoverChanged(false),
        NodeEventKind::FocusChanged(false),
        NodeEventKind::KeyDown {
            key: Key::Enter,
            modifiers: Modifiers::NONE,
        },
    ];
    assert_eq!(samples.len(), 9, "one sample per variant of NodeEventKind");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_node_event_kind(value) as usize,
            i,
            "NodeEventKind samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_node_event_kind(value),
            "NodeEventKind tag of {value:?}"
        );
    }
    let samples: Vec<WindowEventKind> = vec![
        WindowEventKind::CloseRequested,
        WindowEventKind::Resized {
            width: 0.0,
            height: 0.0,
        },
        WindowEventKind::AppearanceChanged(Appearance::Light),
        WindowEventKind::ScaleChanged(0.0),
    ];
    assert_eq!(
        samples.len(),
        4,
        "one sample per variant of WindowEventKind"
    );
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_window_event_kind(value) as usize,
            i,
            "WindowEventKind samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_window_event_kind(value),
            "WindowEventKind tag of {value:?}"
        );
    }
    let samples: Vec<OpError> = vec![
        OpError::UnknownNode(NodeId(1)),
        OpError::DuplicateNode(NodeId(1)),
        OpError::ReservedId(NodeId(1)),
        OpError::UnknownWindow(WindowId(1)),
        OpError::DuplicateWindow(WindowId(1)),
        OpError::CannotInsert {
            parent: NodeId(1),
            child: NodeId(1),
        },
        OpError::NotAChild {
            parent: NodeId(1),
            child: NodeId(1),
        },
        OpError::RootNotDetached(NodeId(1)),
        OpError::IsWindowRoot(NodeId(1)),
        OpError::ZeroDuration,
        OpError::DuplicateTimer(0),
        OpError::WindowNotOwned(WindowId(1)),
        OpError::Quitting,
    ];
    assert_eq!(samples.len(), 13, "one sample per variant of OpError");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_op_error(value) as usize,
            i,
            "OpError samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_op_error(value),
            "OpError tag of {value:?}"
        );
    }
    let samples: Vec<NodeKind> = vec![
        NodeKind::Column,
        NodeKind::Row,
        NodeKind::Spacer,
        NodeKind::Label,
        NodeKind::Button,
        NodeKind::TextInput,
        NodeKind::Checkbox,
        NodeKind::Slider,
        NodeKind::Scroll,
        NodeKind::TextArea,
        NodeKind::Image,
        NodeKind::ProgressBar,
        NodeKind::Select,
        NodeKind::Switch,
        NodeKind::RadioGroup,
        NodeKind::NumberInput,
        NodeKind::Divider,
        NodeKind::Surface,
        NodeKind::SecureInput,
    ];
    assert_eq!(samples.len(), 19, "one sample per variant of NodeKind");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_node_kind(value) as usize,
            i,
            "NodeKind samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_node_kind(value),
            "NodeKind tag of {value:?}"
        );
    }
    let samples: Vec<Mutation> = vec![
        Mutation::CreateWindow {
            window: WindowId(1),
            title: String::new(),
            width: 0.0,
            height: 0.0,
            min_width: 0.0,
            min_height: 0.0,
            titlebar_transparent: false,
            background: WindowBackground::Default,
            movable_by_background: false,
            appearance: WindowAppearance::System,
        },
        Mutation::SetWindowTitle {
            window: WindowId(1),
            title: String::new(),
        },
        Mutation::Create {
            id: WidgetId(1),
            kind: WidgetKind::Label,
            parent: NativeParent::Window(WindowId(1)),
            props: Vec::new(),
            before: None,
        },
        Mutation::SetProp {
            id: WidgetId(1),
            prop: Prop::Hidden(false),
        },
        Mutation::SetFrame {
            id: WidgetId(1),
            frame: Rect::default(),
        },
        Mutation::SetScrollContentSize {
            id: WidgetId(1),
            width: 0.0,
            height: 0.0,
        },
        Mutation::Destroy { id: WidgetId(1) },
        Mutation::CloseWindow {
            window: WindowId(1),
        },
        Mutation::Quit,
        Mutation::SetWindowAppearance {
            window: WindowId(1),
            appearance: WindowAppearance::System,
        },
        Mutation::StartTimer { id: 0, ms: 0 },
        Mutation::StopTimer { id: 0 },
        Mutation::ShowFileDialog {
            id: 0,
            window: WindowId(1),
            kind: FileDialogKind::Open,
            options: FileDialogOptions::default(),
        },
        Mutation::Reorder {
            id: WidgetId(1),
            before: None,
        },
        Mutation::Focus { id: WidgetId(1) },
    ];
    assert_eq!(samples.len(), 15, "one sample per variant of Mutation");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_mutation(value) as usize,
            i,
            "Mutation samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_mutation(value),
            "Mutation tag of {value:?}"
        );
    }
    let samples: Vec<Event> = vec![
        Event::WindowResized {
            window: WindowId(1),
            width: 0.0,
            height: 0.0,
        },
        Event::WindowCloseRequested {
            window: WindowId(1),
        },
        Event::Clicked { id: WidgetId(1) },
        Event::TextChanged {
            id: WidgetId(1),
            text: String::new(),
        },
        Event::Submitted { id: WidgetId(1) },
        Event::Toggled {
            id: WidgetId(1),
            value: false,
        },
        Event::ValueChanged {
            id: WidgetId(1),
            value: 0.0,
        },
        Event::SelectionChanged {
            id: WidgetId(1),
            index: 0,
        },
        Event::HoverChanged {
            id: WidgetId(1),
            hovered: false,
        },
        Event::AppearanceChanged(Appearance::Light),
        Event::Tick { id: 0 },
        Event::WindowAppearanceChanged {
            window: WindowId(1),
            appearance: Appearance::Light,
        },
        Event::FileDialogCompleted { id: 0, path: None },
        Event::TextEdited(TextEdit::new(WidgetId(1), "")),
        Event::FocusChanged {
            id: WidgetId(1),
            focused: false,
        },
        Event::KeyDown {
            id: WidgetId(1),
            key: Key::Enter,
            modifiers: Modifiers::NONE,
        },
        Event::WindowScaleChanged {
            window: WindowId(1),
            scale: 0.0,
        },
    ];
    assert_eq!(samples.len(), 17, "one sample per variant of Event");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_event(value) as usize,
            i,
            "Event samples are in declaration order"
        );
        assert_eq!(tag(value), index_event(value), "Event tag of {value:?}");
    }
    let samples: Vec<Prop> = vec![
        Prop::Text(String::new()),
        Prop::Placeholder(String::new()),
        Prop::Checked(false),
        Prop::Value(0.0),
        Prop::Range { min: 0.0, max: 0.0 },
        Prop::Enabled(false),
        Prop::FontSize(0.0),
        Prop::Bold(false),
        Prop::TextColor(None),
        Prop::Wrap(false),
        Prop::Align(TextAlign::Start),
        Prop::Source(String::new()),
        Prop::Symbol(String::new()),
        Prop::ImageTint(ColorValue::System(SystemColor::Label)),
        Prop::Fit(ImageFit::Contain),
        Prop::Indeterminate(false),
        Prop::Items(Vec::new()),
        Prop::Selected(0),
        Prop::Step(0.0),
        Prop::Background(ColorValue::System(SystemColor::Label)),
        Prop::BorderColor(ColorValue::System(SystemColor::Label)),
        Prop::BorderWidth(0.0),
        Prop::CornerRadius(0.0),
        Prop::Material(None),
        Prop::FontFamily(FontFamily::System),
        Prop::Clickable(false),
        Prop::Hoverable(false),
        Prop::AccessibilityLabel(String::new()),
        Prop::AccessibilityHelp(String::new()),
        Prop::AccessibilityRole(AccessibilityRole::Group),
        Prop::AccessibilityHidden(false),
        Prop::AccessibilityIdentifier(String::new()),
        Prop::Hidden(false),
        Prop::Focusable(false),
        Prop::KeyEquivalent(Shortcut {
            key: Key::Enter,
            modifiers: Modifiers::NONE,
        }),
        Prop::ButtonRole(ButtonRole::Normal),
        Prop::ButtonStyle(ButtonStyle::Bordered),
        Prop::ControlSize(ControlSize::Regular),
        Prop::Tooltip(String::new()),
        Prop::LineLimit(0),
        Prop::Truncation(Truncation::None),
        Prop::Selectable(false),
    ];
    assert_eq!(samples.len(), 42, "one sample per variant of Prop");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_prop(value) as usize,
            i,
            "Prop samples are in declaration order"
        );
        assert_eq!(tag(value), index_prop(value), "Prop tag of {value:?}");
    }
    let samples: Vec<WidgetKind> = vec![
        WidgetKind::Label,
        WidgetKind::Button,
        WidgetKind::TextInput,
        WidgetKind::Checkbox,
        WidgetKind::Slider,
        WidgetKind::Scroll,
        WidgetKind::TextArea,
        WidgetKind::Image,
        WidgetKind::ProgressBar,
        WidgetKind::Select,
        WidgetKind::Switch,
        WidgetKind::RadioGroup,
        WidgetKind::NumberInput,
        WidgetKind::Divider,
        WidgetKind::Surface,
        WidgetKind::SecureInput,
    ];
    assert_eq!(samples.len(), 16, "one sample per variant of WidgetKind");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_widget_kind(value) as usize,
            i,
            "WidgetKind samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_widget_kind(value),
            "WidgetKind tag of {value:?}"
        );
    }
    let samples: Vec<NativeParent> = vec![
        NativeParent::Window(WindowId(1)),
        NativeParent::ScrollContent(WidgetId(1)),
        NativeParent::SurfaceContent(WidgetId(1)),
    ];
    assert_eq!(samples.len(), 3, "one sample per variant of NativeParent");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_native_parent(value) as usize,
            i,
            "NativeParent samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_native_parent(value),
            "NativeParent tag of {value:?}"
        );
    }
    let samples: Vec<Key> = vec![
        Key::Character('a'),
        Key::Enter,
        Key::Tab,
        Key::Space,
        Key::Escape,
        Key::Backspace,
        Key::Delete,
        Key::ArrowLeft,
        Key::ArrowRight,
        Key::ArrowUp,
        Key::ArrowDown,
        Key::Home,
        Key::End,
        Key::PageUp,
        Key::PageDown,
        Key::F(0),
    ];
    assert_eq!(samples.len(), 16, "one sample per variant of Key");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_key(value) as usize,
            i,
            "Key samples are in declaration order"
        );
        assert_eq!(tag(value), index_key(value), "Key tag of {value:?}");
    }
    let samples: Vec<ColorValue> = vec![
        ColorValue::Rgba(Rgba {
            r: 0,
            g: 0,
            b: 0,
            a: 0,
        }),
        ColorValue::System(SystemColor::Label),
    ];
    assert_eq!(samples.len(), 2, "one sample per variant of ColorValue");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_color_value(value) as usize,
            i,
            "ColorValue samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_color_value(value),
            "ColorValue tag of {value:?}"
        );
    }
    let samples: Vec<SystemColor> = vec![
        SystemColor::Label,
        SystemColor::SecondaryLabel,
        SystemColor::TertiaryLabel,
        SystemColor::PlaceholderText,
        SystemColor::Link,
        SystemColor::Accent,
        SystemColor::WindowBackground,
        SystemColor::ControlBackground,
        SystemColor::Separator,
        SystemColor::SelectedContentBackground,
    ];
    assert_eq!(samples.len(), 10, "one sample per variant of SystemColor");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_system_color(value) as usize,
            i,
            "SystemColor samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_system_color(value),
            "SystemColor tag of {value:?}"
        );
    }
    let samples: Vec<Material> = vec![Material::Glass, Material::Sidebar, Material::Popover];
    assert_eq!(samples.len(), 3, "one sample per variant of Material");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_material(value) as usize,
            i,
            "Material samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_material(value),
            "Material tag of {value:?}"
        );
    }
    let samples: Vec<WindowBackground> = vec![
        WindowBackground::Default,
        WindowBackground::Solid(ColorValue::System(SystemColor::Label)),
        WindowBackground::Glass,
    ];
    assert_eq!(
        samples.len(),
        3,
        "one sample per variant of WindowBackground"
    );
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_window_background(value) as usize,
            i,
            "WindowBackground samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_window_background(value),
            "WindowBackground tag of {value:?}"
        );
    }
    let samples: Vec<WindowAppearance> = vec![
        WindowAppearance::System,
        WindowAppearance::Light,
        WindowAppearance::Dark,
    ];
    assert_eq!(
        samples.len(),
        3,
        "one sample per variant of WindowAppearance"
    );
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_window_appearance(value) as usize,
            i,
            "WindowAppearance samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_window_appearance(value),
            "WindowAppearance tag of {value:?}"
        );
    }
    let samples: Vec<Appearance> = vec![Appearance::Light, Appearance::Dark];
    assert_eq!(samples.len(), 2, "one sample per variant of Appearance");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_appearance(value) as usize,
            i,
            "Appearance samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_appearance(value),
            "Appearance tag of {value:?}"
        );
    }
    let samples: Vec<FontFamily> =
        vec![FontFamily::System, FontFamily::Mono, FontFamily::MonoDigits];
    assert_eq!(samples.len(), 3, "one sample per variant of FontFamily");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_font_family(value) as usize,
            i,
            "FontFamily samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_font_family(value),
            "FontFamily tag of {value:?}"
        );
    }
    let samples: Vec<ImageFit> = vec![ImageFit::Contain, ImageFit::Cover, ImageFit::Stretch];
    assert_eq!(samples.len(), 3, "one sample per variant of ImageFit");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_image_fit(value) as usize,
            i,
            "ImageFit samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_image_fit(value),
            "ImageFit tag of {value:?}"
        );
    }
    let samples: Vec<FileDialogKind> = vec![FileDialogKind::Open, FileDialogKind::Save];
    assert_eq!(samples.len(), 2, "one sample per variant of FileDialogKind");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_file_dialog_kind(value) as usize,
            i,
            "FileDialogKind samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_file_dialog_kind(value),
            "FileDialogKind tag of {value:?}"
        );
    }
    let samples: Vec<TextAlign> = vec![TextAlign::Start, TextAlign::Center, TextAlign::End];
    assert_eq!(samples.len(), 3, "one sample per variant of TextAlign");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_text_align(value) as usize,
            i,
            "TextAlign samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_text_align(value),
            "TextAlign tag of {value:?}"
        );
    }
    let samples: Vec<ControlSize> =
        vec![ControlSize::Small, ControlSize::Regular, ControlSize::Large];
    assert_eq!(samples.len(), 3, "one sample per variant of ControlSize");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_control_size(value) as usize,
            i,
            "ControlSize samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_control_size(value),
            "ControlSize tag of {value:?}"
        );
    }
    let samples: Vec<ButtonStyle> = vec![
        ButtonStyle::Bordered,
        ButtonStyle::Prominent,
        ButtonStyle::Plain,
        ButtonStyle::Link,
    ];
    assert_eq!(samples.len(), 4, "one sample per variant of ButtonStyle");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_button_style(value) as usize,
            i,
            "ButtonStyle samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_button_style(value),
            "ButtonStyle tag of {value:?}"
        );
    }
    let samples: Vec<ButtonRole> = vec![
        ButtonRole::Normal,
        ButtonRole::Default,
        ButtonRole::Cancel,
        ButtonRole::Destructive,
    ];
    assert_eq!(samples.len(), 4, "one sample per variant of ButtonRole");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_button_role(value) as usize,
            i,
            "ButtonRole samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_button_role(value),
            "ButtonRole tag of {value:?}"
        );
    }
    let samples: Vec<Truncation> = vec![Truncation::None, Truncation::End, Truncation::Middle];
    assert_eq!(samples.len(), 3, "one sample per variant of Truncation");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_truncation(value) as usize,
            i,
            "Truncation samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_truncation(value),
            "Truncation tag of {value:?}"
        );
    }
    let samples: Vec<AccessibilityRole> = vec![
        AccessibilityRole::Group,
        AccessibilityRole::Text,
        AccessibilityRole::Heading,
        AccessibilityRole::Button,
        AccessibilityRole::Link,
        AccessibilityRole::Checkbox,
        AccessibilityRole::Switch,
        AccessibilityRole::RadioGroup,
        AccessibilityRole::Slider,
        AccessibilityRole::ProgressIndicator,
        AccessibilityRole::PopUpButton,
        AccessibilityRole::TextField,
        AccessibilityRole::SecureTextField,
        AccessibilityRole::TextArea,
        AccessibilityRole::SpinButton,
        AccessibilityRole::Image,
        AccessibilityRole::ScrollArea,
        AccessibilityRole::Separator,
        AccessibilityRole::List,
        AccessibilityRole::ListItem,
    ];
    assert_eq!(
        samples.len(),
        20,
        "one sample per variant of AccessibilityRole"
    );
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_accessibility_role(value) as usize,
            i,
            "AccessibilityRole samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_accessibility_role(value),
            "AccessibilityRole tag of {value:?}"
        );
    }
}
