//! Every published wire tag, pinned: an enum variant encodes as its index in
//! declaration order. Each `index` function is an exhaustive match, so a new
//! variant does not compile until it is listed here, and moving one fails
//! the test. Generated from the enum declarations; keep them in step.

use super::super::composite::*;
use super::super::*;
use super::encode;
use crate::protocol::*;
use crate::style::Style;

/// The tag postcard writes for a value: the byte after the version.
fn tag<T: serde::Serialize>(value: &T) -> u8 {
    encode(value).unwrap()[1]
}

pub(super) fn index_op(value: &Op) -> u8 {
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
        Op::SetCompositeProp { .. } => 12,
        Op::InsertSlotChild { .. } => 13,
        Op::SetTheme { .. } => 14,
        Op::ShowAlert { .. } => 15,
        Op::ShowFileDialog { .. } => 16,
        Op::ShowDialog { .. } => 17,
        Op::CloseDialog { .. } => 18,
        Op::ShowToast { .. } => 19,
        Op::SetCommands { .. } => 20,
        Op::SetCommandState { .. } => 21,
        Op::SetToolbar { .. } => 22,
        Op::SetContextMenu { .. } => 23,
        Op::SetWindowTitle { .. } => 24,
        Op::SetWindowAppearance { .. } => 25,
        Op::FocusWindow { .. } => 26,
        Op::UpdateCells { .. } => 27,
        Op::AttachCell { .. } => 28,
        Op::RegisterFont { .. } => 29,
        Op::AnswerDownload { .. } => 30,
        Op::CancelDownload { .. } => 31,
        Op::EndDownloads => 32,
        Op::Announce { .. } => 33,
        Op::Batch { .. } => 34,
        Op::SetRecord { .. } => 35,
        Op::Unreadable { .. } => 36,
        Op::RemoveChildren { .. } => 37,
    }
}

pub(super) fn index_app_event(value: &AppEvent) -> u8 {
    match value {
        AppEvent::Node { .. } => 0,
        AppEvent::Window { .. } => 1,
        AppEvent::Timer { .. } => 2,
        AppEvent::Rejected { .. } => 3,
        AppEvent::Alert { .. } => 4,
        AppEvent::FileDialog { .. } => 5,
        AppEvent::Dialog { .. } => 6,
        AppEvent::Command { .. } => 7,
        AppEvent::CallbacksRetired { .. } => 8,
        AppEvent::ToolbarSearch { .. } => 9,
        AppEvent::ToolbarChoice { .. } => 10,
        AppEvent::ToastAction { .. } => 11,
        AppEvent::Undeliverable { .. } => 12,
    }
}

pub(super) fn index_node_event_kind(value: &NodeEventKind) -> u8 {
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
        NodeEventKind::Invoked => 9,
        NodeEventKind::Selected(..) => 10,
        NodeEventKind::Activated(..) => 11,
        NodeEventKind::Dismissed => 12,
        NodeEventKind::SplitChanged(..) => 13,
        NodeEventKind::Navigated(..) => 14,
        NodeEventKind::TitleChanged(..) => 15,
        NodeEventKind::Message(..) => 16,
        NodeEventKind::LoadFailed { .. } => 17,
        NodeEventKind::Pointer(..) => 18,
        NodeEventKind::DateChanged(..) => 19,
        NodeEventKind::ColorChanged { .. } => 20,
        NodeEventKind::SortRequested { .. } => 21,
        NodeEventKind::ColumnsChanged(..) => 22,
        NodeEventKind::CellsWanted(..) => 23,
        NodeEventKind::CellsReleased(..) => 24,
        NodeEventKind::CellInput(..) => 25,
        NodeEventKind::CellsResized { .. } => 26,
        NodeEventKind::CellsCleared => 27,
        NodeEventKind::AccessibilityAdjusted(..) => 28,
        NodeEventKind::RowMenuShown(..) => 29,
        NodeEventKind::DownloadRequested(..) => 30,
        NodeEventKind::DownloadChanged { .. } => 31,
        NodeEventKind::DownloadsMissed(..) => 32,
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

pub(super) fn index_op_error(value: &OpError) -> u8 {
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
        OpError::UnknownComposite(..) => 13,
        OpError::NotAComposite(..) => 14,
        OpError::UnknownProp { .. } => 15,
        OpError::BadPropValue { .. } => 16,
        OpError::UnknownSlot { .. } => 17,
        OpError::NeedsRuntime(..) => 18,
        OpError::UnknownCommand(..) => 19,
        OpError::DuplicateRequest(..) => 20,
        OpError::WrongKind { .. } => 21,
        OpError::Unsupported(..) => 22,
        OpError::Font { .. } => 23,
        OpError::BadBatch(..) => 24,
        OpError::BadRecord(..) => 25,
        OpError::Unreadable(..) => 26,
        OpError::WindowKept(..) => 27,
    }
}

pub(super) fn index_node_kind(value: &NodeKind) -> u8 {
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
        NodeKind::Shape => 19,
        NodeKind::Composite(..) => 20,
        NodeKind::CellGrid => 21,
    }
}

pub(super) fn index_mutation(value: &Mutation) -> u8 {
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
        Mutation::SetMenuBar { .. } => 15,
        Mutation::SetMenuItemState { .. } => 16,
        Mutation::ShowContextMenu { .. } => 17,
        Mutation::CloseContextMenu { .. } => 18,
        Mutation::ShowAlert { .. } => 19,
        Mutation::Transaction { .. } => 20,
        Mutation::SetWindowSubtitle { .. } => 21,
        Mutation::SetToolbar { .. } => 22,
        Mutation::SetToolbarItemState { .. } => 23,
        Mutation::DecideNavigation { .. } => 24,
        Mutation::PostWebMessage { .. } => 25,
        Mutation::AppendText { .. } => 26,
        Mutation::SetStatusItem { .. } => 27,
        Mutation::SetActivationPolicy { .. } => 28,
        Mutation::SetClipboardText { .. } => 29,
        Mutation::OpenUrl { .. } => 30,
        Mutation::ScrollToVisible { .. } => 31,
        Mutation::Announce { .. } => 32,
        Mutation::SetWindowBackground { .. } => 33,
        Mutation::SetToolbarSearchText { .. } => 34,
        Mutation::FocusToolbarItem { .. } => 35,
        Mutation::FocusWindow { .. } => 36,
        Mutation::ShowAppAlert { .. } => 37,
        Mutation::ReloadWebView { .. } => 38,
        Mutation::SetStandardMenuBar { .. } => 39,
        Mutation::EditRows { .. } => 40,
        Mutation::PutRows { .. } => 41,
        Mutation::ReleaseRows { .. } => 42,
        Mutation::ForgetRowHeights { .. } => 43,
        Mutation::SelectRows { .. } => 44,
        Mutation::ScrollToRow { .. } => 45,
        Mutation::RowLocated { .. } => 46,
        Mutation::UpdateCells { .. } => 47,
        Mutation::PasteCells { .. } => 48,
        Mutation::AnswerWebDownload { .. } => 49,
        Mutation::CancelWebDownload { .. } => 50,
        Mutation::DownloadNavigation { .. } => 51,
    }
}

pub(super) fn index_event(value: &Event) -> u8 {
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
        Event::MenuAction { .. } => 17,
        Event::ContextMenuRequested { .. } => 18,
        Event::ContextMenuClosed { .. } => 19,
        Event::AlertCompleted { .. } => 20,
        Event::FileDialogFinished(..) => 21,
        Event::Pointer(..) => 22,
        Event::EnvironmentChanged(..) => 23,
        Event::Wake => 24,
        Event::WindowInsetsChanged { .. } => 25,
        Event::ToolbarAction { .. } => 26,
        Event::ToolbarSearchChanged { .. } => 27,
        Event::SplitChanged(..) => 28,
        Event::NavigationRequested(..) => 29,
        Event::WebViewNavigated { .. } => 30,
        Event::WebViewTitleChanged { .. } => 31,
        Event::WebViewMessage { .. } => 32,
        Event::StatusItemClicked { .. } => 33,
        Event::Reopen { .. } => 34,
        Event::QuitRequested => 35,
        Event::StatusMenuShown { .. } => 36,
        Event::MenuBarShown { .. } => 37,
        Event::WebViewLoadFailed(..) => 38,
        Event::ToolbarOverflowShown { .. } => 39,
        Event::RowsVisible { .. } => 40,
        Event::RowWanted { .. } => 41,
        Event::RowSelectionChanged { .. } => 42,
        Event::RowSelectIntent { .. } => 43,
        Event::RowsActivated { .. } => 44,
        Event::LocateRow { .. } => 45,
        Event::RowMenuRequested { .. } => 46,
        Event::RowHeld { .. } => 47,
        Event::TableTypeSelect { .. } => 48,
        Event::ColumnResized { .. } => 49,
        Event::ColumnMoved { .. } => 50,
        Event::SortRequested { .. } => 51,
        Event::DateChanged { .. } => 52,
        Event::ColorChanged { .. } => 53,
        Event::AccessibilityAdjusted { .. } => 54,
        Event::CellText { .. } => 55,
        Event::CellComposition { .. } => 56,
        Event::CellPaste { .. } => 57,
        Event::CellScrolled { .. } => 58,
        Event::CellSnapshotRequested { .. } => 59,
        Event::CellSelectRequested { .. } => 60,
        Event::WebDownloadRequested(..) => 61,
        Event::WebDownloadChanged(..) => 62,
        Event::WebDownloadsMissed { .. } => 63,
        Event::AccessibilityAction { .. } => 64,
        Event::RowPressed { .. } => 65,
    }
}

pub(super) fn index_prop(value: &Prop) -> u8 {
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
        Prop::ContextMenu(..) => 42,
        Prop::PointerEvents(..) => 43,
        Prop::Cursor(..) => 44,
        Prop::Shadow(..) => 45,
        Prop::Opacity(..) => 46,
        Prop::CornerRadii(..) => 47,
        Prop::Path(..) => 48,
        Prop::Fill(..) => 49,
        Prop::Stroke(..) => 50,
        Prop::FontWeight(..) => 51,
        Prop::LineHeight(..) => 52,
        Prop::Icon(..) => 53,
        Prop::SurfaceRole(..) => 54,
        Prop::SplitPanes(..) => 55,
        Prop::SplitAutosave(..) => 56,
        Prop::Url(..) => 57,
        Prop::MaxLines(..) => 58,
        Prop::FollowTail(..) => 59,
        Prop::AccessibilitySelected(..) => 60,
        Prop::AccessibilityRequired(..) => 61,
        Prop::Backdrop(..) => 62,
        Prop::Modal(..) => 63,
        Prop::FieldChrome(..) => 64,
        Prop::Borderless(..) => 65,
        Prop::MaxRestarts(..) => 66,
        Prop::ScrollBars(..) => 67,
        Prop::TableModel(..) => 68,
        Prop::TableLook(..) => 69,
        Prop::TableActivates(..) => 70,
        Prop::DateValue(..) => 71,
        Prop::DateLimits { .. } => 72,
        Prop::DateParts(..) => 73,
        Prop::DateStyle(..) => 74,
        Prop::WellColor(..) => 75,
        Prop::WellAlpha(..) => 76,
        Prop::WellUpdate(..) => 77,
        Prop::Gradient(..) => 78,
        Prop::AccessibilityRange(..) => 79,
        Prop::CellMetrics(..) => 80,
        Prop::CellInput(..) => 81,
        Prop::OptionAsMeta(..) => 82,
        Prop::Figures(..) => 83,
        Prop::TextTabKey(..) => 84,
        Prop::ModalToolbar(..) => 85,
        Prop::AccessibilityActions(..) => 86,
        Prop::FocusRing(..) => 87,
        Prop::WebKeys(..) => 88,
    }
}

pub(super) fn index_widget_kind(value: &WidgetKind) -> u8 {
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
        WidgetKind::Shape => 16,
        WidgetKind::SplitView => 17,
        WidgetKind::WebView => 18,
        WidgetKind::LogView => 19,
        WidgetKind::Table => 20,
        WidgetKind::DatePicker => 21,
        WidgetKind::ColorWell => 22,
        WidgetKind::CellGrid => 23,
    }
}

pub(super) fn index_native_parent(value: &NativeParent) -> u8 {
    match value {
        NativeParent::Window(..) => 0,
        NativeParent::ScrollContent(..) => 1,
        NativeParent::SurfaceContent(..) => 2,
        NativeParent::SplitPane { .. } => 3,
        NativeParent::TableCell(..) => 4,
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
        Key::Insert => 16,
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
        SystemColor::TextOnAccent => 10,
        SystemColor::SelectedContentText => 11,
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
        FontFamily::Named(..) => 3,
    }
}

fn index_figures(value: &Figures) -> u8 {
    match value {
        Figures::Proportional => 0,
        Figures::Tabular => 1,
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
        AccessibilityRole::WebArea => 20,
        AccessibilityRole::Log => 21,
        AccessibilityRole::SplitGroup => 22,
        AccessibilityRole::RadioButton => 23,
        AccessibilityRole::Status => 24,
        AccessibilityRole::Table => 25,
        AccessibilityRole::Row => 26,
        AccessibilityRole::Cell => 27,
        AccessibilityRole::ColumnHeader => 28,
        AccessibilityRole::Terminal => 29,
        AccessibilityRole::Calendar => 30,
        AccessibilityRole::ColorWell => 31,
    }
}

fn index_menu_role(value: &MenuRole) -> u8 {
    match value {
        MenuRole::About => 0,
        MenuRole::Settings => 1,
        MenuRole::Quit => 2,
        MenuRole::Hide => 3,
        MenuRole::HideOthers => 4,
        MenuRole::ShowAll => 5,
        MenuRole::Services => 6,
        MenuRole::Undo => 7,
        MenuRole::Redo => 8,
        MenuRole::Cut => 9,
        MenuRole::Copy => 10,
        MenuRole::Paste => 11,
        MenuRole::Delete => 12,
        MenuRole::SelectAll => 13,
        MenuRole::CloseWindow => 14,
        MenuRole::Minimize => 15,
        MenuRole::Zoom => 16,
        MenuRole::BringAllToFront => 17,
    }
}

fn index_submenu_role(value: &SubmenuRole) -> u8 {
    match value {
        SubmenuRole::Window => 0,
        SubmenuRole::Help => 1,
    }
}

fn index_native_menu_entry(value: &NativeMenuEntry) -> u8 {
    match value {
        NativeMenuEntry::Item(..) => 0,
        NativeMenuEntry::Submenu(..) => 1,
        NativeMenuEntry::Separator => 2,
    }
}

fn index_alert_style(value: &AlertStyle) -> u8 {
    match value {
        AlertStyle::Informational => 0,
        AlertStyle::Warning => 1,
        AlertStyle::Critical => 2,
    }
}

fn index_alert_behavior(value: &AlertBehavior) -> u8 {
    match value {
        AlertBehavior::Block => 0,
        AlertBehavior::BlockApp => 1,
        AlertBehavior::NonBlocking => 2,
    }
}

fn index_window_activation(value: &WindowActivation) -> u8 {
    match value {
        WindowActivation::Auto => 0,
        WindowActivation::Always => 1,
        WindowActivation::Never => 2,
    }
}

fn index_dialog_presentation(value: &DialogPresentation) -> u8 {
    match value {
        DialogPresentation::Modal => 0,
        DialogPresentation::Sheet => 1,
    }
}

fn index_pointer_phase(value: &PointerPhase) -> u8 {
    match value {
        PointerPhase::Down => 0,
        PointerPhase::Move => 1,
        PointerPhase::Up => 2,
        PointerPhase::Cancel => 3,
    }
}

fn index_pointer_button(value: &PointerButton) -> u8 {
    match value {
        PointerButton::Primary => 0,
        PointerButton::Secondary => 1,
        PointerButton::Middle => 2,
    }
}

fn index_cursor_kind(value: &CursorKind) -> u8 {
    match value {
        CursorKind::Default => 0,
        CursorKind::PointingHand => 1,
        CursorKind::Text => 2,
        CursorKind::Crosshair => 3,
        CursorKind::Move => 4,
        CursorKind::Grab => 5,
        CursorKind::Grabbing => 6,
        CursorKind::ResizeHorizontal => 7,
        CursorKind::ResizeVertical => 8,
        CursorKind::NotAllowed => 9,
    }
}

fn index_path_command(value: &PathCommand) -> u8 {
    match value {
        PathCommand::MoveTo { .. } => 0,
        PathCommand::LineTo { .. } => 1,
        PathCommand::QuadTo { .. } => 2,
        PathCommand::CubicTo { .. } => 3,
        PathCommand::Close => 4,
    }
}

fn index_fill_rule(value: &FillRule) -> u8 {
    match value {
        FillRule::NonZero => 0,
        FillRule::EvenOdd => 1,
    }
}

fn index_line_cap(value: &LineCap) -> u8 {
    match value {
        LineCap::Butt => 0,
        LineCap::Round => 1,
        LineCap::Square => 2,
    }
}

fn index_line_join(value: &LineJoin) -> u8 {
    match value {
        LineJoin::Miter => 0,
        LineJoin::Round => 1,
        LineJoin::Bevel => 2,
    }
}

fn index_animation_curve(value: &AnimationCurve) -> u8 {
    match value {
        AnimationCurve::Linear => 0,
        AnimationCurve::EaseIn => 1,
        AnimationCurve::EaseOut => 2,
        AnimationCurve::EaseInOut => 3,
    }
}

fn index_window_style(value: &WindowStyle) -> u8 {
    match value {
        WindowStyle::Plain => 0,
        WindowStyle::Unified => 1,
        WindowStyle::FullSizeContent => 2,
    }
}

fn index_pane_role(value: &PaneRole) -> u8 {
    match value {
        PaneRole::Content => 0,
        PaneRole::Sidebar => 1,
        PaneRole::Inspector => 2,
    }
}

fn index_toolbar_placement(value: &ToolbarPlacement) -> u8 {
    match value {
        ToolbarPlacement::Navigation => 0,
        ToolbarPlacement::Primary => 1,
        ToolbarPlacement::Secondary => 2,
        ToolbarPlacement::Principal => 3,
        ToolbarPlacement::Search => 4,
    }
}

fn index_toolbar_item_kind(value: &ToolbarItemKind) -> u8 {
    match value {
        ToolbarItemKind::Button => 0,
        ToolbarItemKind::Search { .. } => 1,
        ToolbarItemKind::FlexibleSpace => 2,
        ToolbarItemKind::Separator => 3,
    }
}

fn index_surface_role(value: &SurfaceRole) -> u8 {
    match value {
        SurfaceRole::Group => 0,
        SurfaceRole::Sidebar => 1,
        SurfaceRole::Toolbar => 2,
        SurfaceRole::Card => 3,
        SurfaceRole::Banner => 4,
        SurfaceRole::Popover => 5,
    }
}

fn index_navigation_kind(value: &NavigationKind) -> u8 {
    match value {
        NavigationKind::LinkActivated => 0,
        NavigationKind::FormSubmitted => 1,
        NavigationKind::BackForward => 2,
        NavigationKind::Reload => 3,
        NavigationKind::Redirect => 4,
        NavigationKind::Other => 5,
    }
}

fn index_activation_policy(value: &ActivationPolicy) -> u8 {
    match value {
        ActivationPolicy::Regular => 0,
        ActivationPolicy::Accessory => 1,
        ActivationPolicy::Prohibited => 2,
    }
}

fn index_window_placement(value: &WindowPlacement) -> u8 {
    match value {
        WindowPlacement::Auto => 0,
        WindowPlacement::Centered => 1,
        WindowPlacement::At { .. } => 2,
        WindowPlacement::StatusItem { .. } => 3,
    }
}

fn index_alert_presentation(value: &AlertPresentation) -> u8 {
    match value {
        AlertPresentation::Auto => 0,
        AlertPresentation::Native => 1,
        AlertPresentation::InWindow => 2,
    }
}

fn index_web_view_failure_reason(value: &WebViewFailureReason) -> u8 {
    match value {
        WebViewFailureReason::HostNotFound => 0,
        WebViewFailureReason::Unreachable => 1,
        WebViewFailureReason::TimedOut => 2,
        WebViewFailureReason::Certificate => 3,
        WebViewFailureReason::ProcessEnded => 4,
        WebViewFailureReason::EngineUnavailable => 5,
        WebViewFailureReason::Other => 6,
    }
}

fn index_standard_menu_bar(value: &StandardMenuBar) -> u8 {
    match value {
        StandardMenuBar::Auto => 0,
        StandardMenuBar::None => 1,
    }
}

fn index_text_tab_key(value: &TextTabKey) -> u8 {
    match value {
        TextTabKey::MovesFocus => 0,
        TextTabKey::InsertsTab => 1,
        TextTabKey::Unknown => 2,
    }
}

fn index_accessibility_action(value: &AccessibilityAction) -> u8 {
    match value {
        AccessibilityAction::Press => 0,
        AccessibilityAction::Select => 1,
        AccessibilityAction::AddToSelection => 2,
        AccessibilityAction::RemoveFromSelection => 3,
        AccessibilityAction::Unknown => 4,
    }
}

fn index_focus_ring_visibility(value: &FocusRingVisibility) -> u8 {
    match value {
        FocusRingVisibility::Platform => 0,
        FocusRingVisibility::Shown => 1,
        FocusRingVisibility::Hidden => 2,
        FocusRingVisibility::Unknown => 3,
    }
}

fn index_web_keys(value: &WebKeys) -> u8 {
    match value {
        WebKeys::AppFirst => 0,
        WebKeys::PageFirst => 1,
        WebKeys::Unknown => 2,
    }
}

fn index_modal_toolbar(value: &ModalToolbar) -> u8 {
    match value {
        ModalToolbar::Blocked => 0,
        ModalToolbar::Active => 1,
        ModalToolbar::Unknown => 2,
    }
}

fn index_scroll_bars(value: &ScrollBars) -> u8 {
    match value {
        ScrollBars::Auto => 0,
        ScrollBars::Overlay => 1,
        ScrollBars::Classic => 2,
        ScrollBars::Unknown => 3,
    }
}

fn index_menu_item_style(value: &MenuItemStyle) -> u8 {
    match value {
        MenuItemStyle::Normal => 0,
        MenuItemStyle::Destructive => 1,
        MenuItemStyle::Unknown => 2,
    }
}

fn index_menu_presentation(value: &MenuPresentation) -> u8 {
    match value {
        MenuPresentation::Auto => 0,
        MenuPresentation::Drawn => 1,
        MenuPresentation::Native => 2,
        MenuPresentation::Unknown => 3,
    }
}

/// `Icon` has too many variants to list twice: its tags must follow
/// `Icon::ALL`, which a protocol test keeps in declaration order.
#[test]
fn every_icon_encodes_as_its_index_in_all() {
    for (i, icon) in Icon::ALL.iter().enumerate() {
        assert_eq!(tag(icon) as usize, i, "Icon tag of {icon:?}");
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
        Op::SetCompositeProp {
            id: NodeId(1),
            name: String::new(),
            value: Value::Null,
        },
        Op::InsertSlotChild {
            parent: NodeId(1),
            slot: String::new(),
            child: NodeId(1),
            before: None,
        },
        Op::SetTheme {
            target: ThemeTarget::App,
            theme: ThemeSpec::Inherit,
        },
        Op::ShowAlert {
            id: 0,
            window: None,
            options: AlertOptions::default(),
        },
        Op::ShowFileDialog {
            id: 0,
            window: WindowId(1),
            kind: FileDialogKind::Open,
            options: FileDialogOptions::default(),
        },
        Op::ShowDialog {
            id: 0,
            window: WindowId(1),
            dialog: DialogSpec::new("", Vec::new()),
            content: NodeId(1),
        },
        Op::CloseDialog { id: 0 },
        Op::ShowToast {
            window: WindowId(1),
            toast: ToastSpec::new("", ""),
        },
        Op::SetCommands {
            commands: Vec::new(),
            groups: Vec::new(),
            standard: StandardCommandsSpec::NONE,
        },
        Op::SetCommandState {
            command: String::new(),
            enabled: true,
            checked: None,
        },
        Op::SetToolbar {
            window: WindowId(1),
            items: Vec::new(),
        },
        Op::SetContextMenu {
            id: NodeId(1),
            entries: Vec::new(),
        },
        Op::SetWindowTitle {
            window: WindowId(1),
            title: String::new(),
        },
        Op::SetWindowAppearance {
            window: WindowId(1),
            appearance: WindowAppearance::System,
        },
        Op::FocusWindow {
            window: WindowId(1),
        },
        Op::UpdateCells {
            id: NodeId(1),
            frame: CellFrame::default(),
        },
        Op::AttachCell {
            cell: cell_key(),
            content: NodeId(1),
        },
        Op::RegisterFont {
            family: String::new(),
            source: crate::fonts::FontSource::path(""),
            figures: None,
        },
        Op::AnswerDownload {
            id: NodeId(1),
            download: 1,
            answer: crate::protocol::DownloadAnswer::Refuse,
        },
        Op::CancelDownload {
            id: NodeId(1),
            download: 1,
        },
        Op::EndDownloads,
        Op::Announce {
            window: None,
            message: String::new(),
            priority: AnnouncementPriority::Polite,
        },
        Op::Batch {
            id: BatchId {
                generation: 1,
                number: 1,
            },
        },
        Op::SetRecord {
            id: NodeId(1),
            subject: 0,
            maybe: false,
            props: Vec::new(),
            menu: Vec::new(),
        },
        Op::Unreadable {
            op: String::new(),
            prop: None,
            node: None,
            window: None,
            request: None,
            error: String::new(),
        },
        Op::RemoveChildren {
            id: NodeId(1),
            also: Vec::new(),
        },
    ];
    assert_eq!(samples.len(), 38, "one sample per variant of Op");
    let names = crate::tree::OP_NAMES;
    for value in &samples {
        // The variant's name is the one in JSON, as no variant is renamed.
        let debug = format!("{value:?}");
        let key = debug.split([' ', '{', '(']).next().unwrap();
        let name = value.name();
        assert!(names.contains(&key), "{key}");
        assert_eq!(name.strip_prefix("Op::"), Some(key));
    }
    assert_eq!(names.len(), samples.len());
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
            subject: 0,
            kind: NodeEventKind::Clicked,
        },
        AppEvent::Window {
            window: WindowId(1),
            kind: WindowEventKind::CloseRequested,
        },
        AppEvent::Timer { id: 0 },
        AppEvent::Rejected {
            error: OpError::ZeroDuration,
            batch: None,
            op: 0,
            node: None,
            request: None,
            lost: 0,
            stale: Vec::new(),
            name: String::new(),
        },
        AppEvent::Alert {
            id: 0,
            button: None,
            suppressed: false,
        },
        AppEvent::FileDialog {
            id: 0,
            paths: Vec::new(),
        },
        AppEvent::Dialog {
            id: 0,
            action: None,
        },
        AppEvent::Command {
            id: String::new(),
            callback: CallbackId(0),
            window: None,
            row_menu: None,
        },
        AppEvent::CallbacksRetired {
            callbacks: Vec::new(),
        },
        AppEvent::ToolbarSearch {
            window: WindowId(1),
            item: String::new(),
            text: String::new(),
        },
        AppEvent::ToolbarChoice {
            window: WindowId(1),
            item: String::new(),
            selected: 0,
        },
        AppEvent::ToastAction {
            window: WindowId(1),
            id: String::new(),
            callback: CallbackId(0),
        },
        AppEvent::Undeliverable {
            event: String::new(),
            error: String::new(),
        },
    ];
    assert_eq!(samples.len(), 13, "one sample per variant of AppEvent");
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
        NodeEventKind::Invoked,
        NodeEventKind::Selected(Vec::new()),
        NodeEventKind::Activated(Vec::new()),
        NodeEventKind::Dismissed,
        NodeEventKind::SplitChanged(SplitChange::new(WidgetId(1), Vec::new(), Vec::new())),
        NodeEventKind::Navigated(String::new()),
        NodeEventKind::TitleChanged(String::new()),
        NodeEventKind::Message(String::new()),
        NodeEventKind::LoadFailed {
            url: String::new(),
            reason: WebViewFailureReason::Other,
            detail: String::new(),
        },
        NodeEventKind::Pointer(PointerEvent::new(WidgetId(1), PointerPhase::Down, 0.0, 0.0)),
        NodeEventKind::DateChanged(date_time()),
        NodeEventKind::ColorChanged {
            color: Rgba::rgb(0, 0, 0),
            committed: false,
        },
        NodeEventKind::SortRequested {
            column: String::new(),
            direction: SortDirection::Ascending,
        },
        NodeEventKind::ColumnsChanged(Vec::new()),
        NodeEventKind::CellsWanted(Vec::new()),
        NodeEventKind::CellsReleased(Vec::new()),
        NodeEventKind::CellInput(CellInput::Focus(true)),
        NodeEventKind::CellsResized {
            columns: 0,
            rows: 0,
        },
        NodeEventKind::CellsCleared,
        NodeEventKind::AccessibilityAdjusted(0.0),
        NodeEventKind::RowMenuShown(Vec::new()),
        NodeEventKind::DownloadRequested(Box::new(DownloadInfo {
            download: 1,
            url: "u".into(),
            name: "a".into(),
            mime: "".into(),
            size: None,
            origin: None,
            trusted: false,
            user_initiated: None,
        })),
        NodeEventKind::DownloadChanged {
            download: 1,
            state: WebDownloadState::Cancelled,
        },
        NodeEventKind::DownloadsMissed(Box::new(downloads_missed())),
    ];
    assert_eq!(samples.len(), 33, "one sample per variant of NodeEventKind");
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
        OpError::UnknownComposite(CompositeKind(0)),
        OpError::NotAComposite(NodeId(1)),
        OpError::UnknownProp {
            id: NodeId(1),
            name: String::new(),
        },
        OpError::BadPropValue {
            id: NodeId(1),
            name: String::new(),
        },
        OpError::UnknownSlot {
            id: NodeId(1),
            slot: String::new(),
        },
        OpError::NeedsRuntime(NodeId(1)),
        OpError::UnknownCommand(String::new()),
        OpError::DuplicateRequest(0),
        OpError::WrongKind {
            id: NodeId(1),
            expected: NodeKind::CellGrid,
        },
        OpError::Unsupported(String::new()),
        OpError::Font {
            family: String::new(),
            reason: String::new(),
        },
        OpError::BadBatch(String::new()),
        OpError::BadRecord(String::new()),
        OpError::Unreadable(String::new()),
        OpError::WindowKept(WindowId(0)),
    ];
    assert_eq!(samples.len(), 28, "one sample per variant of OpError");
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
        NodeKind::Shape,
        NodeKind::Composite(CompositeKind(0)),
        NodeKind::CellGrid,
    ];
    assert_eq!(samples.len(), 22, "one sample per variant of NodeKind");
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
            style: WindowStyle::Plain,
            subtitle: String::new(),
            autosave: String::new(),
            activation: WindowActivation::Auto,
            controls: WindowControls::ALL,
            placement: WindowPlacement::Auto,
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
        Mutation::SetMenuBar {
            menus: None,
            presentation: MenuPresentation::Drawn,
        },
        Mutation::SetMenuItemState {
            item: MenuItemId(1),
            enabled: true,
            checked: None,
        },
        Mutation::ShowContextMenu {
            id: WidgetId(1),
            menu: NativeMenu::new(""),
            x: 0.0,
            y: 0.0,
            opening: 1,
        },
        Mutation::CloseContextMenu {
            id: WidgetId(1),
            opening: 1,
        },
        Mutation::ShowAlert {
            id: 1,
            window: WindowId(1),
            style: AlertStyle::Informational,
            title: String::new(),
            message: String::new(),
            buttons: Vec::new(),
            behavior: AlertBehavior::Block,
            presentation: AlertPresentation::Native,
            suppression: None,
        },
        Mutation::Transaction {
            duration_ms: 1,
            curve: AnimationCurve::Linear,
        },
        Mutation::SetWindowSubtitle {
            window: WindowId(1),
            subtitle: String::new(),
        },
        Mutation::SetToolbar {
            window: WindowId(1),
            toolbar: None,
        },
        Mutation::SetToolbarItemState {
            window: WindowId(1),
            item: ToolbarItemId(1),
            enabled: true,
            checked: None,
        },
        Mutation::DecideNavigation {
            id: WidgetId(1),
            navigation: 1,
            allow: true,
        },
        Mutation::PostWebMessage {
            id: WidgetId(1),
            message: String::new(),
        },
        Mutation::AppendText {
            id: WidgetId(1),
            text: String::new(),
        },
        Mutation::SetStatusItem {
            id: StatusItemId(1),
            item: None,
        },
        Mutation::SetActivationPolicy {
            policy: ActivationPolicy::Regular,
        },
        Mutation::SetClipboardText {
            text: String::new(),
        },
        Mutation::OpenUrl { url: String::new() },
        Mutation::ScrollToVisible { id: WidgetId(1) },
        Mutation::Announce {
            window: None,
            message: String::new(),
            priority: AnnouncementPriority::Polite,
        },
        Mutation::SetWindowBackground {
            window: WindowId(1),
            background: WindowBackground::Default,
        },
        Mutation::SetToolbarSearchText {
            window: WindowId(1),
            item: ToolbarItemId(1),
            text: String::new(),
        },
        Mutation::FocusToolbarItem {
            window: WindowId(1),
            item: ToolbarItemId(1),
        },
        Mutation::FocusWindow {
            window: WindowId(1),
        },
        Mutation::ShowAppAlert {
            id: 1,
            style: AlertStyle::Informational,
            title: String::new(),
            message: String::new(),
            buttons: Vec::new(),
            behavior: AlertBehavior::Block,
            suppression: None,
        },
        Mutation::ReloadWebView { id: WidgetId(1) },
        Mutation::SetStandardMenuBar {
            bar: StandardMenuBar::None,
        },
        Mutation::EditRows {
            id: WidgetId(1),
            revision: 0,
            edit: RowEdit::Splice {
                at: 0,
                removed: 0,
                inserted: 0,
            },
            anchor: AnchorRule::KeepTop,
        },
        Mutation::PutRows {
            id: WidgetId(1),
            rows: Vec::new(),
        },
        Mutation::ReleaseRows {
            id: WidgetId(1),
            rows: Vec::new(),
        },
        Mutation::ForgetRowHeights { id: WidgetId(1) },
        Mutation::SelectRows {
            id: WidgetId(1),
            ranges: Vec::new(),
            lead: None,
        },
        Mutation::ScrollToRow {
            id: WidgetId(1),
            index: 0,
            align: RowAlign::Nearest,
        },
        Mutation::RowLocated {
            id: WidgetId(1),
            request: 0,
            revision: 0,
            row: None,
        },
        Mutation::UpdateCells {
            id: WidgetId(1),
            patch: Box::new(CellPatch::new(0, None, (0, 0), 0)),
        },
        Mutation::PasteCells { id: WidgetId(1) },
        Mutation::AnswerWebDownload {
            id: WidgetId(1),
            download: 1,
            answer: WebDownloadAnswer::Refuse,
        },
        Mutation::CancelWebDownload {
            id: WidgetId(1),
            download: 1,
        },
        Mutation::DownloadNavigation {
            id: WidgetId(1),
            navigation: 1,
        },
    ];
    assert_eq!(samples.len(), 52, "one sample per variant of Mutation");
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
        Event::MenuAction {
            item: MenuItemId(1),
            window: None,
        },
        Event::ContextMenuRequested {
            id: WidgetId(1),
            x: 0.0,
            y: 0.0,
        },
        Event::ContextMenuClosed {
            id: WidgetId(1),
            opening: 1,
        },
        Event::AlertCompleted {
            id: 1,
            button: None,
            suppressed: false,
        },
        Event::FileDialogFinished(FileDialogResult::cancelled(1)),
        Event::Pointer(PointerEvent::new(WidgetId(1), PointerPhase::Down, 0.0, 0.0)),
        Event::EnvironmentChanged(Environment::default()),
        Event::Wake,
        Event::WindowInsetsChanged {
            window: WindowId(1),
            insets: WindowInsets::ZERO,
        },
        Event::ToolbarAction {
            window: WindowId(1),
            item: ToolbarItemId(1),
        },
        Event::ToolbarSearchChanged {
            window: WindowId(1),
            item: ToolbarItemId(1),
            text: String::new(),
        },
        Event::SplitChanged(SplitChange::new(WidgetId(1), Vec::new(), Vec::new())),
        Event::NavigationRequested(NavigationRequest::new(WidgetId(1), 1, "")),
        Event::WebViewNavigated {
            id: WidgetId(1),
            url: String::new(),
        },
        Event::WebViewTitleChanged {
            id: WidgetId(1),
            title: String::new(),
        },
        Event::WebViewMessage {
            id: WidgetId(1),
            message: String::new(),
        },
        Event::StatusItemClicked {
            id: StatusItemId(1),
            button: PointerButton::Primary,
        },
        Event::Reopen {
            has_visible_windows: false,
        },
        Event::QuitRequested,
        Event::StatusMenuShown {
            id: StatusItemId(1),
            item: MenuItemId(1),
        },
        Event::MenuBarShown {
            item: MenuItemId(1),
        },
        Event::WebViewLoadFailed(WebViewFailure::new(
            WidgetId(1),
            "",
            WebViewFailureReason::Other,
        )),
        Event::ToolbarOverflowShown {
            window: WindowId(1),
            open: true,
        },
        Event::RowsVisible {
            id: WidgetId(1),
            revision: 0,
            rows: RowRange::new(0, 0).unwrap(),
        },
        Event::RowWanted {
            id: WidgetId(1),
            revision: 0,
            index: 0,
        },
        Event::RowSelectionChanged {
            id: WidgetId(1),
            revision: 0,
            ranges: Vec::new(),
            lead: None,
        },
        Event::RowSelectIntent {
            id: WidgetId(1),
            intent: SelectIntent::All,
        },
        Event::RowsActivated {
            id: WidgetId(1),
            revision: 0,
            targets: ActivationTargets::Ranges(Vec::new()),
        },
        Event::LocateRow {
            id: WidgetId(1),
            request: 0,
            query: RowQuery::Id(RowId(0)),
        },
        Event::RowMenuRequested {
            id: WidgetId(1),
            revision: 0,
            row: None,
            x: 0.0,
            y: 0.0,
        },
        Event::RowHeld {
            id: WidgetId(1),
            row: RowId(0),
            held: false,
        },
        Event::TableTypeSelect {
            id: WidgetId(1),
            text: String::new(),
        },
        Event::ColumnResized {
            id: WidgetId(1),
            column: ColumnId(0),
            width: 0.0,
        },
        Event::ColumnMoved {
            id: WidgetId(1),
            column: ColumnId(0),
            to: 0,
        },
        Event::SortRequested {
            id: WidgetId(1),
            column: ColumnId(0),
        },
        Event::DateChanged {
            id: WidgetId(1),
            value: date_time(),
        },
        Event::ColorChanged {
            id: WidgetId(1),
            color: Rgba::rgb(0, 0, 0),
            committed: false,
        },
        Event::AccessibilityAdjusted {
            id: WidgetId(1),
            value: 0.0,
        },
        Event::CellText {
            id: WidgetId(1),
            text: String::new(),
        },
        Event::CellComposition {
            id: WidgetId(1),
            text: String::new(),
            caret: 0,
        },
        Event::CellPaste {
            id: WidgetId(1),
            text: String::new(),
        },
        Event::CellScrolled {
            id: WidgetId(1),
            line: 0.0,
        },
        Event::CellSnapshotRequested {
            id: WidgetId(1),
            have: None,
        },
        Event::CellSelectRequested {
            id: WidgetId(1),
            start: TextPoint::new(0, 0),
            end: TextPoint::new(0, 0),
        },
        Event::WebDownloadRequested(Box::new(WebDownloadRequest {
            id: WidgetId(1),
            download: 1,
            url: "u".into(),
            name: "a".into(),
            mime: "".into(),
            size: None,
            origin: None,
            trusted: false,
            user_initiated: None,
        })),
        Event::WebDownloadChanged(WebDownloadChange {
            id: WidgetId(1),
            download: 1,
            state: WebDownloadState::Cancelled,
        }),
        Event::WebDownloadsMissed {
            id: WidgetId(1),
            missed: Box::new(downloads_missed()),
        },
        Event::AccessibilityAction {
            id: WidgetId(1),
            action: AccessibilityAction::Press,
        },
        Event::RowPressed {
            id: WidgetId(1),
            revision: 0,
            row: RowRef::new(0, None),
        },
    ];
    assert_eq!(samples.len(), 66, "one sample per variant of Event");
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
        Prop::ContextMenu(false),
        Prop::PointerEvents(PointerMask::NONE),
        Prop::Cursor(CursorKind::Default),
        Prop::Shadow(None),
        Prop::Opacity(1.0),
        Prop::CornerRadii(CornerRadii::all(0.0)),
        Prop::Path(ShapePath::new(
            Size::new(1.0, 1.0),
            vec![PathCommand::MoveTo { x: 0.0, y: 0.0 }],
        )),
        Prop::Fill(None),
        Prop::Stroke(None),
        Prop::FontWeight(FontWeight::REGULAR),
        Prop::LineHeight(None),
        Prop::Icon(None),
        Prop::SurfaceRole(None),
        Prop::SplitPanes(Vec::new()),
        Prop::SplitAutosave(String::new()),
        Prop::Url(String::new()),
        Prop::MaxLines(0),
        Prop::FollowTail(false),
        Prop::AccessibilitySelected(false),
        Prop::AccessibilityRequired(false),
        Prop::Backdrop(false),
        Prop::Modal(false),
        Prop::FieldChrome(false),
        Prop::Borderless(false),
        Prop::MaxRestarts(0),
        Prop::ScrollBars(ScrollBars::Auto),
        Prop::TableModel(Box::new(TableModel::new(Vec::new(), 0.0))),
        Prop::TableLook(None),
        Prop::TableActivates(false),
        Prop::DateValue(date_time()),
        Prop::DateLimits {
            min: None,
            max: None,
        },
        Prop::DateParts(DateParts::Date),
        Prop::DateStyle(DateStyle::Field),
        Prop::WellColor(Rgba::rgb(0, 0, 0)),
        Prop::WellAlpha(false),
        Prop::WellUpdate(ColorUpdate::Live),
        Prop::Gradient(None),
        Prop::AccessibilityRange(None),
        Prop::CellMetrics(CellMetrics::default()),
        Prop::CellInput(false),
        Prop::OptionAsMeta(false),
        Prop::Figures(Figures::Proportional),
        Prop::TextTabKey(TextTabKey::MovesFocus),
        Prop::ModalToolbar(ModalToolbar::Blocked),
        Prop::AccessibilityActions(AccessibilityActions::NONE),
        Prop::FocusRing(FocusRingVisibility::Platform),
        Prop::WebKeys(WebKeys::AppFirst),
    ];
    assert_eq!(samples.len(), 89, "one sample per variant of Prop");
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
        WidgetKind::Shape,
        WidgetKind::SplitView,
        WidgetKind::WebView,
        WidgetKind::LogView,
        WidgetKind::Table,
        WidgetKind::DatePicker,
        WidgetKind::ColorWell,
        WidgetKind::CellGrid,
    ];
    assert_eq!(samples.len(), 24, "one sample per variant of WidgetKind");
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
        NativeParent::SplitPane {
            split: WidgetId(1),
            pane: 0,
        },
        NativeParent::TableCell(cell_key()),
    ];
    assert_eq!(samples.len(), 5, "one sample per variant of NativeParent");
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
        Key::Insert,
    ];
    assert_eq!(samples.len(), 17, "one sample per variant of Key");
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
        SystemColor::TextOnAccent,
        SystemColor::SelectedContentText,
    ];
    assert_eq!(samples.len(), 12, "one sample per variant of SystemColor");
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
    let samples: Vec<FontFamily> = vec![
        FontFamily::System,
        FontFamily::Mono,
        FontFamily::MonoDigits,
        FontFamily::named(crate::fonts::fixture::FAMILY),
    ];
    assert_eq!(samples.len(), 4, "one sample per variant of FontFamily");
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
    let samples: Vec<Figures> = vec![Figures::Proportional, Figures::Tabular];
    assert_eq!(samples.len(), 2, "one sample per variant of Figures");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_figures(value) as usize,
            i,
            "Figures samples are in declaration order"
        );
        assert_eq!(tag(value), index_figures(value), "Figures tag of {value:?}");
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
        AccessibilityRole::WebArea,
        AccessibilityRole::Log,
        AccessibilityRole::SplitGroup,
        AccessibilityRole::RadioButton,
        AccessibilityRole::Status,
        AccessibilityRole::Table,
        AccessibilityRole::Row,
        AccessibilityRole::Cell,
        AccessibilityRole::ColumnHeader,
        AccessibilityRole::Terminal,
        AccessibilityRole::Calendar,
        AccessibilityRole::ColorWell,
    ];
    assert_eq!(
        samples.len(),
        32,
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
    let samples: Vec<MenuRole> = vec![
        MenuRole::About,
        MenuRole::Settings,
        MenuRole::Quit,
        MenuRole::Hide,
        MenuRole::HideOthers,
        MenuRole::ShowAll,
        MenuRole::Services,
        MenuRole::Undo,
        MenuRole::Redo,
        MenuRole::Cut,
        MenuRole::Copy,
        MenuRole::Paste,
        MenuRole::Delete,
        MenuRole::SelectAll,
        MenuRole::CloseWindow,
        MenuRole::Minimize,
        MenuRole::Zoom,
        MenuRole::BringAllToFront,
    ];
    assert_eq!(samples.len(), 18, "one sample per variant of MenuRole");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_menu_role(value) as usize,
            i,
            "MenuRole samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_menu_role(value),
            "MenuRole tag of {value:?}"
        );
    }
    let samples: Vec<SubmenuRole> = vec![SubmenuRole::Window, SubmenuRole::Help];
    assert_eq!(samples.len(), 2, "one sample per variant of SubmenuRole");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_submenu_role(value) as usize,
            i,
            "SubmenuRole samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_submenu_role(value),
            "SubmenuRole tag of {value:?}"
        );
    }
    let samples: Vec<NativeMenuEntry> = vec![
        NativeMenuEntry::Item(NativeMenuItem::new(MenuItemId(1), "")),
        NativeMenuEntry::Submenu(NativeMenu::new("")),
        NativeMenuEntry::Separator,
    ];
    assert_eq!(
        samples.len(),
        3,
        "one sample per variant of NativeMenuEntry"
    );
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_native_menu_entry(value) as usize,
            i,
            "NativeMenuEntry samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_native_menu_entry(value),
            "NativeMenuEntry tag of {value:?}"
        );
    }
    let samples: Vec<AlertStyle> = vec![
        AlertStyle::Informational,
        AlertStyle::Warning,
        AlertStyle::Critical,
    ];
    assert_eq!(samples.len(), 3, "one sample per variant of AlertStyle");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_alert_style(value) as usize,
            i,
            "AlertStyle samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_alert_style(value),
            "AlertStyle tag of {value:?}"
        );
    }
    let samples: Vec<AlertBehavior> = vec![
        AlertBehavior::Block,
        AlertBehavior::BlockApp,
        AlertBehavior::NonBlocking,
    ];
    assert_eq!(samples.len(), 3, "one sample per variant of AlertBehavior");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_alert_behavior(value) as usize,
            i,
            "AlertBehavior samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_alert_behavior(value),
            "AlertBehavior tag of {value:?}"
        );
    }
    let samples: Vec<WindowActivation> = vec![
        WindowActivation::Auto,
        WindowActivation::Always,
        WindowActivation::Never,
    ];
    assert_eq!(
        samples.len(),
        3,
        "one sample per variant of WindowActivation"
    );
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_window_activation(value) as usize,
            i,
            "WindowActivation samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_window_activation(value),
            "WindowActivation tag of {value:?}"
        );
    }
    let samples: Vec<DialogPresentation> =
        vec![DialogPresentation::Modal, DialogPresentation::Sheet];
    assert_eq!(
        samples.len(),
        2,
        "one sample per variant of DialogPresentation"
    );
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_dialog_presentation(value) as usize,
            i,
            "DialogPresentation samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_dialog_presentation(value),
            "DialogPresentation tag of {value:?}"
        );
    }
    let samples: Vec<PointerPhase> = vec![
        PointerPhase::Down,
        PointerPhase::Move,
        PointerPhase::Up,
        PointerPhase::Cancel,
    ];
    assert_eq!(samples.len(), 4, "one sample per variant of PointerPhase");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_pointer_phase(value) as usize,
            i,
            "PointerPhase samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_pointer_phase(value),
            "PointerPhase tag of {value:?}"
        );
    }
    let samples: Vec<PointerButton> = vec![
        PointerButton::Primary,
        PointerButton::Secondary,
        PointerButton::Middle,
    ];
    assert_eq!(samples.len(), 3, "one sample per variant of PointerButton");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_pointer_button(value) as usize,
            i,
            "PointerButton samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_pointer_button(value),
            "PointerButton tag of {value:?}"
        );
    }
    let samples: Vec<CursorKind> = vec![
        CursorKind::Default,
        CursorKind::PointingHand,
        CursorKind::Text,
        CursorKind::Crosshair,
        CursorKind::Move,
        CursorKind::Grab,
        CursorKind::Grabbing,
        CursorKind::ResizeHorizontal,
        CursorKind::ResizeVertical,
        CursorKind::NotAllowed,
    ];
    assert_eq!(samples.len(), 10, "one sample per variant of CursorKind");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_cursor_kind(value) as usize,
            i,
            "CursorKind samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_cursor_kind(value),
            "CursorKind tag of {value:?}"
        );
    }
    let samples: Vec<PathCommand> = vec![
        PathCommand::MoveTo { x: 0.0, y: 0.0 },
        PathCommand::LineTo { x: 0.0, y: 0.0 },
        PathCommand::QuadTo {
            cx: 0.0,
            cy: 0.0,
            x: 0.0,
            y: 0.0,
        },
        PathCommand::CubicTo {
            c1x: 0.0,
            c1y: 0.0,
            c2x: 0.0,
            c2y: 0.0,
            x: 0.0,
            y: 0.0,
        },
        PathCommand::Close,
    ];
    assert_eq!(samples.len(), 5, "one sample per variant of PathCommand");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_path_command(value) as usize,
            i,
            "PathCommand samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_path_command(value),
            "PathCommand tag of {value:?}"
        );
    }
    let samples: Vec<FillRule> = vec![FillRule::NonZero, FillRule::EvenOdd];
    assert_eq!(samples.len(), 2, "one sample per variant of FillRule");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_fill_rule(value) as usize,
            i,
            "FillRule samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_fill_rule(value),
            "FillRule tag of {value:?}"
        );
    }
    let samples: Vec<LineCap> = vec![LineCap::Butt, LineCap::Round, LineCap::Square];
    assert_eq!(samples.len(), 3, "one sample per variant of LineCap");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_line_cap(value) as usize,
            i,
            "LineCap samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_line_cap(value),
            "LineCap tag of {value:?}"
        );
    }
    let samples: Vec<LineJoin> = vec![LineJoin::Miter, LineJoin::Round, LineJoin::Bevel];
    assert_eq!(samples.len(), 3, "one sample per variant of LineJoin");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_line_join(value) as usize,
            i,
            "LineJoin samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_line_join(value),
            "LineJoin tag of {value:?}"
        );
    }
    let samples: Vec<AnimationCurve> = vec![
        AnimationCurve::Linear,
        AnimationCurve::EaseIn,
        AnimationCurve::EaseOut,
        AnimationCurve::EaseInOut,
    ];
    assert_eq!(samples.len(), 4, "one sample per variant of AnimationCurve");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_animation_curve(value) as usize,
            i,
            "AnimationCurve samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_animation_curve(value),
            "AnimationCurve tag of {value:?}"
        );
    }
    let samples: Vec<WindowStyle> = vec![
        WindowStyle::Plain,
        WindowStyle::Unified,
        WindowStyle::FullSizeContent,
    ];
    assert_eq!(samples.len(), 3, "one sample per variant of WindowStyle");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_window_style(value) as usize,
            i,
            "WindowStyle samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_window_style(value),
            "WindowStyle tag of {value:?}"
        );
    }
    let samples: Vec<PaneRole> = vec![PaneRole::Content, PaneRole::Sidebar, PaneRole::Inspector];
    assert_eq!(samples.len(), 3, "one sample per variant of PaneRole");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_pane_role(value) as usize,
            i,
            "PaneRole samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_pane_role(value),
            "PaneRole tag of {value:?}"
        );
    }
    let samples: Vec<ToolbarPlacement> = vec![
        ToolbarPlacement::Navigation,
        ToolbarPlacement::Primary,
        ToolbarPlacement::Secondary,
        ToolbarPlacement::Principal,
        ToolbarPlacement::Search,
    ];
    assert_eq!(
        samples.len(),
        5,
        "one sample per variant of ToolbarPlacement"
    );
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_toolbar_placement(value) as usize,
            i,
            "ToolbarPlacement samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_toolbar_placement(value),
            "ToolbarPlacement tag of {value:?}"
        );
    }
    let samples: Vec<ToolbarItemKind> = vec![
        ToolbarItemKind::Button,
        ToolbarItemKind::Search {
            placeholder: String::new(),
        },
        ToolbarItemKind::FlexibleSpace,
        ToolbarItemKind::Separator,
    ];
    assert_eq!(
        samples.len(),
        4,
        "one sample per variant of ToolbarItemKind"
    );
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_toolbar_item_kind(value) as usize,
            i,
            "ToolbarItemKind samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_toolbar_item_kind(value),
            "ToolbarItemKind tag of {value:?}"
        );
    }
    let samples: Vec<SurfaceRole> = vec![
        SurfaceRole::Group,
        SurfaceRole::Sidebar,
        SurfaceRole::Toolbar,
        SurfaceRole::Card,
        SurfaceRole::Banner,
        SurfaceRole::Popover,
    ];
    assert_eq!(samples.len(), 6, "one sample per variant of SurfaceRole");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_surface_role(value) as usize,
            i,
            "SurfaceRole samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_surface_role(value),
            "SurfaceRole tag of {value:?}"
        );
    }
    let samples: Vec<WindowPlacement> = vec![
        WindowPlacement::Auto,
        WindowPlacement::Centered,
        WindowPlacement::At { x: 0.0, y: 0.0 },
        WindowPlacement::StatusItem {
            id: StatusItemId(1),
        },
    ];
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(index_window_placement(value) as usize, i);
        assert_eq!(tag(value), index_window_placement(value), "{value:?}");
    }
    let samples: Vec<AlertPresentation> = vec![
        AlertPresentation::Auto,
        AlertPresentation::Native,
        AlertPresentation::InWindow,
    ];
    assert_eq!(
        samples.len(),
        3,
        "one sample per variant of AlertPresentation"
    );
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_alert_presentation(value) as usize,
            i,
            "AlertPresentation samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_alert_presentation(value),
            "AlertPresentation tag of {value:?}"
        );
    }
    let samples: Vec<WebViewFailureReason> = vec![
        WebViewFailureReason::HostNotFound,
        WebViewFailureReason::Unreachable,
        WebViewFailureReason::TimedOut,
        WebViewFailureReason::Certificate,
        WebViewFailureReason::ProcessEnded,
        WebViewFailureReason::EngineUnavailable,
        WebViewFailureReason::Other,
    ];
    assert_eq!(
        samples.len(),
        7,
        "one sample per variant of WebViewFailureReason"
    );
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_web_view_failure_reason(value) as usize,
            i,
            "WebViewFailureReason samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_web_view_failure_reason(value),
            "WebViewFailureReason tag of {value:?}"
        );
    }
    let samples: Vec<MenuItemStyle> = vec![
        MenuItemStyle::Normal,
        MenuItemStyle::Destructive,
        MenuItemStyle::Unknown,
    ];
    assert_eq!(samples.len(), 3, "one sample per variant of MenuItemStyle");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_menu_item_style(value) as usize,
            i,
            "MenuItemStyle samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_menu_item_style(value),
            "MenuItemStyle tag of {value:?}"
        );
    }
    let samples: Vec<MenuPresentation> = vec![
        MenuPresentation::Auto,
        MenuPresentation::Drawn,
        MenuPresentation::Native,
        MenuPresentation::Unknown,
    ];
    assert_eq!(
        samples.len(),
        4,
        "one sample per variant of MenuPresentation"
    );
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_menu_presentation(value) as usize,
            i,
            "MenuPresentation samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_menu_presentation(value),
            "MenuPresentation tag of {value:?}"
        );
    }
    let samples: Vec<TextTabKey> = vec![
        TextTabKey::MovesFocus,
        TextTabKey::InsertsTab,
        TextTabKey::Unknown,
    ];
    assert_eq!(samples.len(), 3, "one sample per variant of TextTabKey");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_text_tab_key(value) as usize,
            i,
            "TextTabKey samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_text_tab_key(value),
            "TextTabKey tag of {value:?}"
        );
    }
    let samples: Vec<AccessibilityAction> = vec![
        AccessibilityAction::Press,
        AccessibilityAction::Select,
        AccessibilityAction::AddToSelection,
        AccessibilityAction::RemoveFromSelection,
        AccessibilityAction::Unknown,
    ];
    assert_eq!(
        samples.len(),
        5,
        "one sample per variant of AccessibilityAction"
    );
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_accessibility_action(value) as usize,
            i,
            "AccessibilityAction samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_accessibility_action(value),
            "AccessibilityAction tag of {value:?}"
        );
    }
    let samples: Vec<FocusRingVisibility> = vec![
        FocusRingVisibility::Platform,
        FocusRingVisibility::Shown,
        FocusRingVisibility::Hidden,
        FocusRingVisibility::Unknown,
    ];
    assert_eq!(
        samples.len(),
        4,
        "one sample per variant of FocusRingVisibility"
    );
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_focus_ring_visibility(value) as usize,
            i,
            "FocusRingVisibility samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_focus_ring_visibility(value),
            "FocusRingVisibility tag of {value:?}"
        );
    }
    let samples: Vec<WebKeys> = vec![WebKeys::AppFirst, WebKeys::PageFirst, WebKeys::Unknown];
    assert_eq!(samples.len(), 3, "one sample per variant of WebKeys");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_web_keys(value) as usize,
            i,
            "WebKeys samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_web_keys(value),
            "WebKeys tag of {value:?}"
        );
    }
    let samples: Vec<ModalToolbar> = vec![
        ModalToolbar::Blocked,
        ModalToolbar::Active,
        ModalToolbar::Unknown,
    ];
    assert_eq!(samples.len(), 3, "one sample per variant of ModalToolbar");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_modal_toolbar(value) as usize,
            i,
            "ModalToolbar samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_modal_toolbar(value),
            "ModalToolbar tag of {value:?}"
        );
    }
    let samples: Vec<ScrollBars> = vec![
        ScrollBars::Auto,
        ScrollBars::Overlay,
        ScrollBars::Classic,
        ScrollBars::Unknown,
    ];
    assert_eq!(samples.len(), 4, "one sample per variant of ScrollBars");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_scroll_bars(value) as usize,
            i,
            "ScrollBars samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_scroll_bars(value),
            "ScrollBars tag of {value:?}"
        );
    }
    let samples: Vec<StandardMenuBar> = vec![StandardMenuBar::Auto, StandardMenuBar::None];
    assert_eq!(
        samples.len(),
        2,
        "one sample per variant of StandardMenuBar"
    );
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_standard_menu_bar(value) as usize,
            i,
            "StandardMenuBar samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_standard_menu_bar(value),
            "StandardMenuBar tag of {value:?}"
        );
    }
    let samples: Vec<NavigationKind> = vec![
        NavigationKind::LinkActivated,
        NavigationKind::FormSubmitted,
        NavigationKind::BackForward,
        NavigationKind::Reload,
        NavigationKind::Redirect,
        NavigationKind::Other,
    ];
    assert_eq!(samples.len(), 6, "one sample per variant of NavigationKind");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_navigation_kind(value) as usize,
            i,
            "NavigationKind samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_navigation_kind(value),
            "NavigationKind tag of {value:?}"
        );
    }
    let samples: Vec<ActivationPolicy> = vec![
        ActivationPolicy::Regular,
        ActivationPolicy::Accessory,
        ActivationPolicy::Prohibited,
    ];
    assert_eq!(
        samples.len(),
        3,
        "one sample per variant of ActivationPolicy"
    );
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index_activation_policy(value) as usize,
            i,
            "ActivationPolicy samples are in declaration order"
        );
        assert_eq!(
            tag(value),
            index_activation_policy(value),
            "ActivationPolicy tag of {value:?}"
        );
    }
}

fn index_value(value: &Value) -> u8 {
    match value {
        Value::Null => 0,
        Value::Bool(..) => 1,
        Value::Int(..) => 2,
        Value::Number(..) => 3,
        Value::Text(..) => 4,
        Value::Color(..) => 5,
        Value::Length(..) => 6,
        Value::List(..) => 7,
        Value::Record(..) => 8,
    }
}

fn index_color_spec(value: &ColorSpec) -> u8 {
    match value {
        ColorSpec::Rgba(..) => 0,
        ColorSpec::Token(..) => 1,
        ColorSpec::System(..) => 2,
        ColorSpec::Adaptive { .. } => 3,
    }
}

fn index_length_spec(value: &LengthSpec) -> u8 {
    match value {
        LengthSpec::Points(..) => 0,
        LengthSpec::Space(..) => 1,
        LengthSpec::Metric(..) => 2,
    }
}

fn index_theme_target(value: &ThemeTarget) -> u8 {
    match value {
        ThemeTarget::App => 0,
        ThemeTarget::Window(..) => 1,
        ThemeTarget::Node(..) => 2,
    }
}

fn index_theme_spec(value: &ThemeSpec) -> u8 {
    match value {
        ThemeSpec::Inherit => 0,
        ThemeSpec::System => 1,
        ThemeSpec::Preset(..) => 2,
        ThemeSpec::Kit(..) => 3,
    }
}

fn index_theme_preset(value: &ThemePreset) -> u8 {
    match value {
        ThemePreset::Macos => 0,
        ThemePreset::Fluent => 1,
        ThemePreset::Adwaita => 2,
        ThemePreset::Aluminium => 3,
    }
}

/// Check `samples` are one per variant, in declaration order, and encode
/// as their index.
fn check<T: serde::Serialize + std::fmt::Debug>(
    name: &str,
    count: usize,
    samples: &[T],
    index: fn(&T) -> u8,
) {
    assert_eq!(samples.len(), count, "one sample per variant of {name}");
    for (i, value) in samples.iter().enumerate() {
        assert_eq!(
            index(value) as usize,
            i,
            "{name} samples are in declaration order"
        );
        assert_eq!(tag(value), index(value), "{name} tag of {value:?}");
    }
}

#[test]
fn every_composite_variant_encodes_as_its_declaration_index() {
    let rgba = Rgba::rgb(0, 0, 0);
    check(
        "Value",
        9,
        &[
            Value::Null,
            Value::Bool(false),
            Value::Int(0),
            Value::Number(0.0),
            Value::Text(String::new()),
            Value::Color(ColorSpec::Rgba(rgba)),
            Value::Length(LengthSpec::Points(0.0)),
            Value::List(Vec::new()),
            Value::Record(Vec::new()),
        ],
        index_value,
    );
    check(
        "ColorSpec",
        4,
        &[
            ColorSpec::Rgba(rgba),
            ColorSpec::Token(String::new()),
            ColorSpec::System(SystemColor::Label),
            ColorSpec::Adaptive {
                light: rgba,
                dark: rgba,
            },
        ],
        index_color_spec,
    );
    check(
        "LengthSpec",
        3,
        &[
            LengthSpec::Points(0.0),
            LengthSpec::Space(String::new(), 1.0),
            LengthSpec::Metric(String::new(), 1.0),
        ],
        index_length_spec,
    );
    check(
        "ThemeTarget",
        3,
        &[
            ThemeTarget::App,
            ThemeTarget::Window(WindowId(1)),
            ThemeTarget::Node(NodeId(1)),
        ],
        index_theme_target,
    );
    check(
        "ThemeSpec",
        4,
        &[
            ThemeSpec::Inherit,
            ThemeSpec::System,
            ThemeSpec::Preset(ThemePreset::Macos),
            ThemeSpec::Kit(Box::default()),
        ],
        index_theme_spec,
    );
    check(
        "ThemePreset",
        4,
        &[
            ThemePreset::Macos,
            ThemePreset::Fluent,
            ThemePreset::Adwaita,
            ThemePreset::Aluminium,
        ],
        index_theme_preset,
    );
}

// Wave 6 (protocol version 16).

fn cell_key() -> CellKey {
    CellKey::new(WidgetId(1), RowId(0), ColumnId(0), 0)
}

fn date_time() -> DateTime {
    DateTime::new(Date::new(2026, 1, 15).unwrap(), Time::default())
}

fn index_table_semantics(value: &TableSemantics) -> u8 {
    match value {
        TableSemantics::List => 0,
        TableSemantics::Table => 1,
    }
}

fn index_table_selection(value: &TableSelection) -> u8 {
    match value {
        TableSelection::None => 0,
        TableSelection::Single => 1,
        TableSelection::Multiple => 2,
    }
}

fn index_row_activation(value: &RowActivation) -> u8 {
    match value {
        RowActivation::DoubleClick => 0,
        RowActivation::SingleClick => 1,
    }
}

fn index_table_style(value: &TableStyle) -> u8 {
    match value {
        TableStyle::Plain => 0,
        TableStyle::Sidebar => 1,
        TableStyle::Pane => 2,
    }
}

fn index_row_separators(value: &RowSeparators) -> u8 {
    match value {
        RowSeparators::None => 0,
        RowSeparators::Lines => 1,
        RowSeparators::Alternating => 2,
    }
}

fn index_sort_direction(value: &SortDirection) -> u8 {
    match value {
        SortDirection::Ascending => 0,
        SortDirection::Descending => 1,
    }
}

fn index_table_icon(value: &TableIcon) -> u8 {
    match value {
        TableIcon::Icon(..) => 0,
        TableIcon::Symbol(..) => 1,
    }
}

fn index_cell_tone(value: &CellTone) -> u8 {
    match value {
        CellTone::Primary => 0,
        CellTone::Secondary => 1,
    }
}

fn index_hosted_placement(value: &HostedPlacement) -> u8 {
    match value {
        HostedPlacement::Trailing => 0,
        HostedPlacement::Fill => 1,
    }
}

fn index_row_edit(value: &RowEdit) -> u8 {
    match value {
        RowEdit::Splice { .. } => 0,
        RowEdit::Move { .. } => 1,
        RowEdit::Reset { .. } => 2,
    }
}

fn index_anchor_rule(value: &AnchorRule) -> u8 {
    match value {
        AnchorRule::KeepTop => 0,
        AnchorRule::KeepRow(..) => 1,
        AnchorRule::KeepOffset => 2,
        AnchorRule::Start => 3,
        AnchorRule::StartIfAtStart => 4,
    }
}

fn index_row_align(value: &RowAlign) -> u8 {
    match value {
        RowAlign::Nearest => 0,
        RowAlign::Start => 1,
        RowAlign::Center => 2,
        RowAlign::End => 3,
    }
}

fn index_row_step(value: &RowStep) -> u8 {
    match value {
        RowStep::Up => 0,
        RowStep::Down => 1,
        RowStep::PageUp(..) => 2,
        RowStep::PageDown(..) => 3,
        RowStep::Home => 4,
        RowStep::End => 5,
    }
}

fn index_select_intent(value: &SelectIntent) -> u8 {
    match value {
        SelectIntent::All => 0,
        SelectIntent::Move { .. } => 1,
        SelectIntent::ToggleLead => 2,
    }
}

fn index_activation_targets(value: &ActivationTargets) -> u8 {
    match value {
        ActivationTargets::Row(..) => 0,
        ActivationTargets::Ranges(..) => 1,
    }
}

fn index_row_query(value: &RowQuery) -> u8 {
    match value {
        RowQuery::Id(..) => 0,
        RowQuery::Name { .. } => 1,
        RowQuery::Identifier { .. } => 2,
    }
}

fn index_date_parts(value: &DateParts) -> u8 {
    match value {
        DateParts::Date => 0,
        DateParts::Time => 1,
        DateParts::TimeWithSeconds => 2,
        DateParts::DateAndTime => 3,
    }
}

fn index_date_style(value: &DateStyle) -> u8 {
    match value {
        DateStyle::Field => 0,
        DateStyle::Calendar => 1,
    }
}

fn index_color_update(value: &ColorUpdate) -> u8 {
    match value {
        ColorUpdate::Live => 0,
        ColorUpdate::OnCommit => 1,
    }
}

fn index_run_shape(value: &RunShape) -> u8 {
    match value {
        RunShape::Single => 0,
        RunShape::Wide => 1,
        RunShape::Cluster { .. } => 2,
    }
}

fn index_cursor_shape(value: &CursorShape) -> u8 {
    match value {
        CursorShape::Block => 0,
        CursorShape::Bar => 1,
        CursorShape::Underline => 2,
    }
}

fn index_cursor_patch(value: &CursorPatch) -> u8 {
    match value {
        CursorPatch::Unchanged => 0,
        CursorPatch::Hidden => 1,
        CursorPatch::At(..) => 2,
    }
}

fn index_underline(value: &Underline) -> u8 {
    match value {
        Underline::None => 0,
        Underline::Single => 1,
        Underline::Double => 2,
        Underline::Curly => 3,
    }
}

fn index_ansi(value: &Ansi) -> u8 {
    match value {
        Ansi::Black => 0,
        Ansi::Red => 1,
        Ansi::Green => 2,
        Ansi::Yellow => 3,
        Ansi::Blue => 4,
        Ansi::Magenta => 5,
        Ansi::Cyan => 6,
        Ansi::White => 7,
        Ansi::BrightBlack => 8,
        Ansi::BrightRed => 9,
        Ansi::BrightGreen => 10,
        Ansi::BrightYellow => 11,
        Ansi::BrightBlue => 12,
        Ansi::BrightMagenta => 13,
        Ansi::BrightCyan => 14,
        Ansi::BrightWhite => 15,
    }
}

fn index_cell_color(value: &CellColor) -> u8 {
    match value {
        CellColor::Default => 0,
        CellColor::Ansi(..) => 1,
        CellColor::Indexed(..) => 2,
        CellColor::Rgba(..) => 3,
    }
}

fn index_cell_edit(value: &CellEdit) -> u8 {
    match value {
        CellEdit::Put { .. } => 0,
        CellEdit::Clear { .. } => 1,
        CellEdit::Scroll { .. } => 2,
        CellEdit::Wrapped { .. } => 3,
        CellEdit::Resize { .. } => 4,
        CellEdit::Cursor(..) => 5,
        CellEdit::ClearAll => 6,
        CellEdit::ClearHistory => 7,
        CellEdit::ReplaceHistory(..) => 8,
        CellEdit::Title(..) => 9,
        CellEdit::Echo => 10,
    }
}

fn index_cell_pointer_action(value: &CellPointerAction) -> u8 {
    match value {
        CellPointerAction::Press(..) => 0,
        CellPointerAction::Release(..) => 1,
        CellPointerAction::Move { .. } => 2,
    }
}

fn index_cell_input(value: &CellInput) -> u8 {
    match value {
        CellInput::Text(..) => 0,
        CellInput::Key { .. } => 1,
        CellInput::Paste(..) => 2,
        CellInput::Pointer(..) => 3,
        CellInput::Focus(..) => 4,
    }
}

fn index_command_role_spec(value: &CommandRoleSpec) -> u8 {
    match value {
        CommandRoleSpec::Normal => 0,
        CommandRoleSpec::Destructive => 1,
        CommandRoleSpec::About => 2,
        CommandRoleSpec::Settings => 3,
        CommandRoleSpec::Quit => 4,
    }
}

fn index_command_group_spec(value: &CommandGroupSpec) -> u8 {
    match value {
        CommandGroupSpec::App => 0,
        CommandGroupSpec::File => 1,
        CommandGroupSpec::Edit => 2,
        CommandGroupSpec::View => 3,
        CommandGroupSpec::Window => 4,
        CommandGroupSpec::Help => 5,
        CommandGroupSpec::Custom(..) => 6,
    }
}

fn index_menu_entry_spec(value: &MenuEntrySpec) -> u8 {
    match value {
        MenuEntrySpec::Command(..) => 0,
        MenuEntrySpec::Separator => 1,
        MenuEntrySpec::Submenu { .. } => 2,
    }
}

fn index_toolbar_item_role_spec(value: &ToolbarItemRoleSpec) -> u8 {
    match value {
        ToolbarItemRoleSpec::Command(..) => 0,
        ToolbarItemRoleSpec::Search { .. } => 1,
        ToolbarItemRoleSpec::FlexibleSpace => 2,
        ToolbarItemRoleSpec::Separator => 3,
        ToolbarItemRoleSpec::Choice { .. } => 4,
    }
}

fn index_dismissal_spec(value: &DismissalSpec) -> u8 {
    match value {
        DismissalSpec::OutsideOrEscape => 0,
        DismissalSpec::EscapeOnly => 1,
        DismissalSpec::Explicit => 2,
    }
}

#[test]
fn every_wave6_variant_encodes_as_its_declaration_index() {
    check(
        "TableSemantics",
        2,
        &[TableSemantics::List, TableSemantics::Table],
        index_table_semantics,
    );
    check(
        "TableSelection",
        3,
        &[
            TableSelection::None,
            TableSelection::Single,
            TableSelection::Multiple,
        ],
        index_table_selection,
    );
    check(
        "RowActivation",
        2,
        &[RowActivation::DoubleClick, RowActivation::SingleClick],
        index_row_activation,
    );
    check(
        "TableStyle",
        3,
        &[TableStyle::Plain, TableStyle::Sidebar, TableStyle::Pane],
        index_table_style,
    );
    check(
        "RowSeparators",
        3,
        &[
            RowSeparators::None,
            RowSeparators::Lines,
            RowSeparators::Alternating,
        ],
        index_row_separators,
    );
    check(
        "SortDirection",
        2,
        &[SortDirection::Ascending, SortDirection::Descending],
        index_sort_direction,
    );
    check(
        "TableIcon",
        2,
        &[
            TableIcon::Icon(Icon::ALL[0]),
            TableIcon::Symbol(String::new()),
        ],
        index_table_icon,
    );
    check(
        "CellTone",
        2,
        &[CellTone::Primary, CellTone::Secondary],
        index_cell_tone,
    );
    check(
        "HostedPlacement",
        2,
        &[HostedPlacement::Trailing, HostedPlacement::Fill],
        index_hosted_placement,
    );
    check(
        "RowEdit",
        3,
        &[
            RowEdit::Splice {
                at: 0,
                removed: 0,
                inserted: 0,
            },
            RowEdit::Move {
                from: 0,
                count: 0,
                to: 0,
            },
            RowEdit::Reset {
                count: 0,
                held: Vec::new(),
            },
        ],
        index_row_edit,
    );
    check(
        "AnchorRule",
        5,
        &[
            AnchorRule::KeepTop,
            AnchorRule::KeepRow(RowId(0)),
            AnchorRule::KeepOffset,
            AnchorRule::Start,
            AnchorRule::StartIfAtStart,
        ],
        index_anchor_rule,
    );
    check(
        "RowAlign",
        4,
        &[
            RowAlign::Nearest,
            RowAlign::Start,
            RowAlign::Center,
            RowAlign::End,
        ],
        index_row_align,
    );
    check(
        "RowStep",
        6,
        &[
            RowStep::Up,
            RowStep::Down,
            RowStep::PageUp(1),
            RowStep::PageDown(1),
            RowStep::Home,
            RowStep::End,
        ],
        index_row_step,
    );
    check(
        "SelectIntent",
        3,
        &[
            SelectIntent::All,
            SelectIntent::Move {
                step: RowStep::Up,
                extend: false,
            },
            SelectIntent::ToggleLead,
        ],
        index_select_intent,
    );
    check(
        "ActivationTargets",
        2,
        &[
            ActivationTargets::Row(RowRef::new(0, None)),
            ActivationTargets::Ranges(Vec::new()),
        ],
        index_activation_targets,
    );
    check(
        "RowQuery",
        3,
        &[
            RowQuery::Id(RowId(0)),
            RowQuery::Name {
                text: String::new(),
                after: None,
            },
            RowQuery::Identifier {
                text: String::new(),
                after: None,
            },
        ],
        index_row_query,
    );
    check(
        "DateParts",
        4,
        &[
            DateParts::Date,
            DateParts::Time,
            DateParts::TimeWithSeconds,
            DateParts::DateAndTime,
        ],
        index_date_parts,
    );
    check(
        "DateStyle",
        2,
        &[DateStyle::Field, DateStyle::Calendar],
        index_date_style,
    );
    check(
        "ColorUpdate",
        2,
        &[ColorUpdate::Live, ColorUpdate::OnCommit],
        index_color_update,
    );
    check(
        "RunShape",
        3,
        &[
            RunShape::Single,
            RunShape::Wide,
            RunShape::Cluster { occupied: 1 },
        ],
        index_run_shape,
    );
    check(
        "CursorShape",
        3,
        &[CursorShape::Block, CursorShape::Bar, CursorShape::Underline],
        index_cursor_shape,
    );
    check(
        "CursorPatch",
        3,
        &[
            CursorPatch::Unchanged,
            CursorPatch::Hidden,
            CursorPatch::At(CellCursor::new(0, 0)),
        ],
        index_cursor_patch,
    );
    check(
        "Underline",
        4,
        &[
            Underline::None,
            Underline::Single,
            Underline::Double,
            Underline::Curly,
        ],
        index_underline,
    );
    check(
        "Ansi",
        16,
        &[
            Ansi::Black,
            Ansi::Red,
            Ansi::Green,
            Ansi::Yellow,
            Ansi::Blue,
            Ansi::Magenta,
            Ansi::Cyan,
            Ansi::White,
            Ansi::BrightBlack,
            Ansi::BrightRed,
            Ansi::BrightGreen,
            Ansi::BrightYellow,
            Ansi::BrightBlue,
            Ansi::BrightMagenta,
            Ansi::BrightCyan,
            Ansi::BrightWhite,
        ],
        index_ansi,
    );
    check(
        "CellColor",
        4,
        &[
            CellColor::Default,
            CellColor::Ansi(Ansi::Red),
            CellColor::Indexed(0),
            CellColor::Rgba(Rgba::rgb(0, 0, 0)),
        ],
        index_cell_color,
    );
    check(
        "CellEdit",
        11,
        &[
            CellEdit::Put {
                row: 0,
                column: 0,
                text: String::new(),
                style: CellStyle::new(),
            },
            CellEdit::Clear {
                row: 0,
                first: 0,
                end: 0,
            },
            CellEdit::Scroll {
                top: 0,
                bottom: 0,
                by: 0,
            },
            CellEdit::Wrapped {
                row: 0,
                wrapped: false,
            },
            CellEdit::Resize {
                columns: 0,
                rows: 0,
            },
            CellEdit::Cursor(None),
            CellEdit::ClearAll,
            CellEdit::ClearHistory,
            CellEdit::ReplaceHistory(Vec::new()),
            CellEdit::Title(String::new()),
            CellEdit::Echo,
        ],
        index_cell_edit,
    );
    check(
        "CellPointerAction",
        3,
        &[
            CellPointerAction::Press(PointerButton::Primary),
            CellPointerAction::Release(PointerButton::Primary),
            CellPointerAction::Move { held: None },
        ],
        index_cell_pointer_action,
    );
    check(
        "CellInput",
        5,
        &[
            CellInput::Text(String::new()),
            CellInput::Key {
                key: Key::Enter,
                modifiers: Modifiers::NONE,
            },
            CellInput::Paste(String::new()),
            CellInput::Pointer(CellPointer::new(
                CellPointerAction::Move { held: None },
                0,
                0,
                Modifiers::NONE,
            )),
            CellInput::Focus(true),
        ],
        index_cell_input,
    );
    check(
        "CommandRoleSpec",
        5,
        &[
            CommandRoleSpec::Normal,
            CommandRoleSpec::Destructive,
            CommandRoleSpec::About,
            CommandRoleSpec::Settings,
            CommandRoleSpec::Quit,
        ],
        index_command_role_spec,
    );
    check(
        "CommandGroupSpec",
        7,
        &[
            CommandGroupSpec::App,
            CommandGroupSpec::File,
            CommandGroupSpec::Edit,
            CommandGroupSpec::View,
            CommandGroupSpec::Window,
            CommandGroupSpec::Help,
            CommandGroupSpec::Custom(String::new()),
        ],
        index_command_group_spec,
    );
    check(
        "MenuEntrySpec",
        3,
        &[
            MenuEntrySpec::Command(String::new()),
            MenuEntrySpec::Separator,
            MenuEntrySpec::Submenu {
                title: String::new(),
                entries: Vec::new(),
            },
        ],
        index_menu_entry_spec,
    );
    check(
        "ToolbarItemRoleSpec",
        5,
        &[
            ToolbarItemRoleSpec::Command(String::new()),
            ToolbarItemRoleSpec::Search {
                id: String::new(),
                placeholder: String::new(),
                text: String::new(),
            },
            ToolbarItemRoleSpec::FlexibleSpace,
            ToolbarItemRoleSpec::Separator,
            ToolbarItemRoleSpec::Choice {
                id: String::new(),
                options: Vec::new(),
                selected: 0,
            },
        ],
        index_toolbar_item_role_spec,
    );
    check(
        "DismissalSpec",
        3,
        &[
            DismissalSpec::OutsideOrEscape,
            DismissalSpec::EscapeOnly,
            DismissalSpec::Explicit,
        ],
        index_dismissal_spec,
    );
}

#[test]
fn download_payloads() {
    fn check<T>(value: T, bytes: &[u8])
    where
        T: serde::Serialize + serde::de::DeserializeOwned,
    {
        let encoded = encode(&value).unwrap();
        assert_eq!(encoded, bytes);
        assert_eq!(encode(&super::decode::<T>(bytes).unwrap()).unwrap(), bytes);
    }
    let path = NativePath::Utf8("x".into());
    let id = WidgetId(2);
    check(
        Event::WebDownloadRequested(Box::new(WebDownloadRequest {
            id,
            download: 3,
            url: "u".into(),
            name: "n".into(),
            mime: "m".into(),
            size: Some(4),
            origin: Some("o".into()),
            trusted: true,
            user_initiated: Some(false),
        })),
        &[
            36, 61, 2, 3, 1, b'u', 1, b'n', 1, b'm', 1, 4, 1, 1, b'o', 1, 1, 0,
        ],
    );
    check(
        Event::WebDownloadChanged(WebDownloadChange {
            id,
            download: 3,
            state: WebDownloadState::Running {
                received: 4,
                total: Some(5),
            },
        }),
        &[36, 62, 2, 3, 0, 4, 1, 5],
    );
    check(
        Mutation::AnswerWebDownload {
            id,
            download: 3,
            answer: WebDownloadAnswer::Save {
                path: path.clone(),
                overwrite: true,
            },
        },
        &[36, 49, 2, 3, 0, 0, 1, b'x', 1],
    );
    check(
        Mutation::CancelWebDownload { id, download: 3 },
        &[36, 50, 2, 3],
    );
    check(
        Mutation::DownloadNavigation { id, navigation: 4 },
        &[36, 51, 2, 4],
    );
    check(WebDownloadAnswer::Export, &[36, 1]);
    check(WebDownloadAnswer::Refuse, &[36, 2]);
    check(
        WebDownloadState::Finished { path: path.clone() },
        &[36, 1, 0, 1, b'x'],
    );
    check(
        WebDownloadState::Failed {
            reason: WebDownloadFailure::Interrupted,
            detail: "!".into(),
        },
        &[36, 2, 4, 1, b'!'],
    );
    check(WebDownloadState::Cancelled, &[36, 3]);
    use WebDownloadFailure::*;
    for (index, reason) in [Exists, NotWritable, NoSpace, Network, Interrupted, Other]
        .into_iter()
        .enumerate()
    {
        check(reason, &[36, index as u8]);
    }
    let id = NodeId(2);
    check(
        Op::AnswerDownload {
            id,
            download: 3,
            answer: DownloadAnswer::Ask {
                name: Some("n".into()),
            },
        },
        &[36, 30, 2, 3, 1, 1, 1, b'n'],
    );
    check(
        DownloadAnswer::Save {
            path,
            overwrite: false,
        },
        &[36, 0, 0, 1, b'x', 0],
    );
    check(DownloadAnswer::Refuse, &[36, 2]);
    check(Op::CancelDownload { id, download: 3 }, &[36, 31, 2, 3]);
    check(Op::EndDownloads, &[36, 32]);
    check(
        Op::Announce {
            window: Some(WindowId(2)),
            message: "m".into(),
            priority: AnnouncementPriority::Assertive,
        },
        &[36, 33, 1, 2, 1, b'm', 1],
    );
    let batch = BatchId {
        generation: 2,
        number: 300,
    };
    check(Op::Batch { id: batch }, &[36, 34, 2, 0xac, 2]);
    check(
        Op::SetRecord {
            id,
            subject: 300,
            maybe: true,
            props: vec![("p".into(), Value::Bool(true))],
            menu: vec![MenuEntrySpec::Separator],
        },
        &[36, 35, 2, 172, 2, 1, 1, 1, 112, 1, 1, 1, 1],
    );
    check(
        Op::Unreadable {
            op: "o".into(),
            prop: Some("p".into()),
            node: Some(id),
            window: Some(WindowId(3)),
            request: Some(4),
            error: "e".into(),
        },
        &[36, 36, 1, b'o', 1, 1, b'p', 1, 2, 1, 3, 1, 4, 1, b'e'],
    );
    check(
        Op::RemoveChildren {
            id,
            also: vec![NodeId(3), NodeId(300)],
        },
        &[36, 37, 2, 2, 3, 0xac, 2],
    );
    check(
        AppEvent::Rejected {
            error: OpError::BadBatch("w".into()),
            batch: Some(batch),
            op: 5,
            node: Some(id),
            request: Some(6),
            lost: 7,
            stale: vec![id, NodeId(3)],
            name: "n".into(),
        },
        &[
            36, 3, 24, 1, b'w', 1, 2, 0xac, 2, 5, 1, 2, 1, 6, 7, 2, 2, 3, 1, b'n',
        ],
    );
    for (error, bytes) in [
        (OpError::BadRecord("w".into()), [25, 1, b'w'].as_slice()),
        (OpError::Unreadable("w".into()), &[26, 1, b'w']),
        (OpError::WindowKept(WindowId(9)), &[27, 9]),
    ] {
        check(error, &[&[36], bytes].concat());
    }
    check(
        Mutation::Announce {
            window: None,
            message: "m".into(),
            priority: AnnouncementPriority::Polite,
        },
        &[36, 32, 0, 1, b'm', 0],
    );
    check(
        NodeEventKind::DownloadRequested(Box::new(DownloadInfo {
            download: 3,
            url: "u".into(),
            name: "n".into(),
            mime: "m".into(),
            size: Some(4),
            origin: Some("o".into()),
            trusted: false,
            user_initiated: Some(true),
        })),
        &[
            36, 30, 3, 1, b'u', 1, b'n', 1, b'm', 1, 4, 1, 1, b'o', 0, 1, 1,
        ],
    );
    check(
        NodeEventKind::DownloadChanged {
            download: 3,
            state: WebDownloadState::Cancelled,
        },
        &[36, 31, 3, 3],
    );
    check(
        Event::WebDownloadsMissed {
            id: WidgetId(2),
            missed: Box::new(downloads_missed()),
        },
        &[36, 63, 2, 1, 49, 1, b'u', 1, 1, b'o', 1],
    );
    check(
        NodeEventKind::DownloadsMissed(Box::new(DownloadsMissed {
            reason: DownloadsMissedReason::Limit,
            origin: None,
            trusted: false,
            ..downloads_missed()
        })),
        &[36, 32, 0, 49, 1, b'u', 0, 0],
    );
}

fn downloads_missed() -> DownloadsMissed {
    DownloadsMissed {
        reason: DownloadsMissedReason::Dropped,
        count: 49,
        url: "u".into(),
        origin: Some("o".into()),
        trusted: true,
    }
}
