//! What lies behind others, for `content_probe`: `chrome` (the fields that Aluminium
//! draws the box of, and those with none), `backdrop` and `image-role`.

use aluminium::components::layout::{Grid, GridItem};
use aluminium::controls::SearchField;
use aluminium::protocol::AccessibilityRole;
use windows::Win32::UI::Accessibility::*;

use super::*;

const WIDE: f32 = 240.0;

fn fields() -> View {
    let themed = ControlStyle::Themed;
    let (name, secret) = (signal("Hamburg".to_string()), signal(String::new()));
    let (count, asked) = (signal(4.0), signal("Query".to_string()));
    Column::new()
        .padding(20.0)
        .spacing(10.0)
        .child(
            TextInput::new()
                .control_style(ControlStyle::Native)
                .bind(name)
                .width(WIDE)
                .test_id("native"),
        )
        .child(
            TextInput::new()
                .control_style(themed)
                .bind(name)
                .width(WIDE)
                .on_focus(|on| say(format!("focus text {on}")))
                .test_id("text"),
        )
        .child(
            SecureInput::new()
                .control_style(themed)
                .placeholder("Password")
                .bind(secret)
                .width(WIDE)
                .test_id("secret"),
        )
        .child(
            NumberInput::new(0.0, 100.0)
                .control_style(themed)
                .bind(count)
                .width(WIDE)
                .test_id("number"),
        )
        .child(SearchField::new().bind(asked).width(WIDE).test_id("search"))
        .child(
            TextInput::new()
                .control_style(themed)
                .borderless()
                .bind(name)
                .width(WIDE)
                .test_id("bare"),
        )
        .child(
            TextInput::new()
                .control_style(themed)
                .bind(name)
                .enabled(false)
                .width(WIDE)
                .test_id("off"),
        )
        .child(plain("last"))
        .into()
}

pub fn chrome() {
    for dark in [false, true] {
        let (look, drive): (_, fn(&Driver)) = match dark {
            true => (WindowAppearance::Dark, |d| d.see_fields("chrome-dark")),
            false => (WindowAppearance::Light, |d| {
                d.see_fields("chrome-light");
                d.use_fields();
            }),
        };
        let window = Window::new("Content", fields).size(320.0, 420.0);
        let backend = WinUiBackend::new().keep_runtime();
        let done = run(App::new().window(window.appearance(look)), backend, drive);
        check("the app ends well", done.is_ok(), done);
    }
    let ended = Runtime::end();
    check("WinUI ends", ended.is_ok(), ended);
}

impl Driver {
    fn see_fields(&self, name: &str) {
        self.look(name);
        for id in ["text", "secret", "number", "search", "bare"] {
            let r = self.rect(id);
            check(&format!("{id} is there"), r.right > r.left, r);
        }
        self.click("text");
        self.until("the focus", || self.focused() == "text");
        self.settle();
        let _ = desk::capture_screen(&format!("{name}-focus.bmp"));
        check(
            "only that of the search",
            self.clear_buttons() == 1,
            self.clear_buttons(),
        );
    }

    /// How many buttons for clearing a text take room in the window.
    fn clear_buttons(&self) -> usize {
        let (mut found, mut all) = (0, vec![self.root.clone()]);
        // SAFETY: a UI Automation client.
        unsafe {
            // It is no control of its own for assistive technology.
            let walker = self.automation.RawViewWalker().unwrap();
            while let Some(one) = all.pop() {
                let (id, name) = (one.CurrentAutomationId(), one.CurrentName());
                let r = one.CurrentBoundingRectangle().unwrap_or_default();
                let clears = id.is_ok_and(|id| id == "DeleteButton")
                    || name.is_ok_and(|name| name == "Clear");
                found += usize::from(clears && r.right > r.left);
                let mut next = walker.GetFirstChildElement(&one);
                while let Ok(child) = next {
                    next = walker.GetNextSiblingElement(&child);
                    all.push(child);
                }
            }
        }
        found
    }

    fn use_fields(&self) {
        self.click("search");
        self.until("the focus in the search field", || {
            self.focused() == "search"
        });
        self.key(VK_K);
        self.until("a letter in it", || self.text("search").contains('k'));
        let _ = desk::capture_screen("chrome-search.bmp");
        check(
            "one button clears it",
            self.clear_buttons() == 1,
            self.clear_buttons(),
        );
        self.click("text");
        self.until("the focus in the text", || self.focused() == "text");
        self.key(VK_K);
        self.until("and one there", || self.text("text").contains('k'));
        self.until("the other has it too", || self.text("native").contains('k'));
        self.key(VK_TAB);
        self.until("Tab goes on", || self.focused() == "secret");
        self.click("number");
        self.settle();
        check(
            "none in a number",
            self.clear_buttons() == 1,
            self.clear_buttons(),
        );
        let _ = desk::capture_screen("chrome-number.bmp");
        self.click("native");
        self.until("the focus in WinUI's own", || self.focused() == "native");
        self.until("which has one too", || self.clear_buttons() == 2);
    }
}

/// A card with a button in the same cell, which comes later.
fn cards() -> View {
    let card = Surface::new()
        .background(Rgba::rgb(0x40, 0x80, 0xc0))
        .width(240.0)
        .height(100.0)
        .test_id("card");
    Column::new()
        .padding(20.0)
        .child(Grid::new().row([GridItem::new(card).behind(), GridItem::new(plain("over"))]))
        .into()
}

pub fn backdrop() {
    let window = Window::new("Content", cards).size(320.0, 200.0);
    let done = run(App::new().window(window), WinUiBackend::new(), |d| {
        d.look("backdrop");
        let (card, over) = (d.automation.clone(), d.rect("over"));
        let found = desk::find(&card, &d.root, "card").is_ok();
        check("nobody is told of the card", !found, over);
        let at = d.mark();
        d.click("over");
        d.told(
            "the button over it",
            at,
            &["focus over true", "clicked over"],
        );
    });
    check("the app ends well", done.is_ok(), done);
}

fn images() -> View {
    let image = |id: &'static str| {
        Image::new(kinds_cases::picture("role"))
            .width(40.0)
            .height(40.0)
            .a11y_label(id)
            .test_id(id)
    };
    Column::new()
        .padding(20.0)
        .spacing(10.0)
        .child(image("picture"))
        .child(image("press").a11y_role(AccessibilityRole::Button))
        .child(image("title").a11y_role(AccessibilityRole::Heading))
        .into()
}

pub fn image_role() {
    let window = Window::new("Content", images).size(320.0, 260.0);
    let done = run(App::new().window(window), WinUiBackend::new(), |d| {
        for (id, kind, name) in [
            ("picture", UIA_ImageControlTypeId, None),
            ("press", UIA_ButtonControlTypeId, None),
            ("title", UIA_TextControlTypeId, Some("heading")),
        ] {
            let element = d.element(id);
            // SAFETY: plain reads.
            let (is, called, label) = unsafe {
                let text = element.CurrentLocalizedControlType().unwrap_or_default();
                let label = element.CurrentName().unwrap_or_default();
                (
                    element.CurrentControlType(),
                    text.to_string(),
                    label.to_string(),
                )
            };
            check(&format!("the type of {id}"), is == Ok(kind), &is);
            let good = match name {
                Some(name) => called == name,
                None => !called.is_empty(),
            };
            check(&format!("what {id} is called"), good, called);
            check(&format!("the name of {id}"), label == id, label);
        }
    });
    check("the app ends well", done.is_ok(), done);
}
