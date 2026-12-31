//! The app of the proof, the same for both Windows backends: a menu bar, a
//! text field, a button, a checkbox, a list of 1,000 rows and a dialog. Each
//! handler prints a line for the driver.

use aluminium::components::content::{BuildRows, ListStyle};
use aluminium::prelude::*;
use aluminium::protocol::{AlertButton, AlertOptions, ButtonRole};

fn say(what: impl std::fmt::Display) {
    println!("APP {what}");
}

fn about() {
    let options = AlertOptions::new("Remove the note?")
        .message("It cannot be brought back.")
        .button(AlertButton::new("Cancel").role(ButtonRole::Cancel))
        .button(AlertButton::new("Remove").role(ButtonRole::Default));
    show_alert(options, |button| say(format!("dialog answered {button:?}")));
}

pub fn app() -> App {
    let appearance = match std::env::var("PROOF_APPEARANCE").as_deref() {
        Ok("dark") => WindowAppearance::Dark,
        Ok("light") => WindowAppearance::Light,
        _ => WindowAppearance::System,
    };
    App::new()
        .menu_bar(|| {
            MenuBar::new()
                .menu(
                    Menu::new("File")
                        .item(
                            MenuItem::new("New", || say("menu New"))
                                .shortcut(Shortcut::primary('n')),
                        )
                        .item(MenuItem::new("Remove…", about).shortcut(Shortcut::primary('r'))),
                )
                .menu(Menu::new("View").item(MenuItem::new("Refresh", || say("menu Refresh"))))
        })
        .window(
            Window::new("Proof", ui)
                .size(520.0, 460.0)
                .min_size(360.0, 300.0)
                .appearance(appearance),
        )
}

fn ui() -> View {
    let text = signal(String::new());
    let checked = signal(false);
    let selected = signal(Some(2usize));
    let focus = |name: &'static str| move |on| say(format!("focus {name} {on}"));
    Column::new()
        .padding(16.0)
        .spacing(12.0)
        .child(Text::dynamic(move || {
            format!("{} characters", text.get().chars().count())
        }))
        .child(
            Row::new()
                .spacing(8.0)
                .child(
                    TextInput::new()
                        .bind(text)
                        .placeholder("A note")
                        .on_submit(move || say(format!("submitted {:?}", text.get())))
                        .on_focus(focus("field"))
                        .test_id("field")
                        .grow(),
                )
                .child(
                    Button::new("Clear")
                        .on_click(move || {
                            say(format!("clear {:?}", text.get()));
                            text.set(String::new());
                        })
                        .on_focus(focus("clear"))
                        .test_id("clear"),
                )
                .child(
                    Button::new("Panic")
                        .on_click(|| panic!("asked for"))
                        .test_id("panic"),
                ),
        )
        .child(
            Checkbox::new("Keep a copy")
                .bind(checked)
                .on_focus(focus("check"))
                .test_id("check"),
        )
        .child(Text::dynamic(move || {
            say(format!("checked {}", checked.get()));
            say(format!("selected {:?}", selected.get()));
            format!("Row {:?}, copy: {}", selected.get(), checked.get())
        }))
        .child(
            Column::new().grow().min_height(120.0).child(
                List::new(
                    || (0..1000usize).collect::<Vec<_>>(),
                    |i| *i,
                    |i| ListRow::new(format!("Row {i}")),
                )
                .style(ListStyle::Sidebar)
                .label("Rows")
                .build_rows(BuildRows::Visible)
                .selection(selected),
            ),
        )
        .into()
}
