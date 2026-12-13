//! StatusBar: shown on macOS and Windows, not under GNOME.

use super::{mount, tagged, Caps, PLATFORMS};
use crate::components::shell::{tags, StatusBar};
use crate::reactive::signal;
use crate::theme::Platform;
use crate::view::{Column, Text};
use crate::{App, Window};

#[test]
fn a_status_bar_shows_everywhere_but_gnome() {
    for (name, platform) in PLATFORMS {
        let shown = signal(None::<bool>);
        let app = App::new().window(Window::new("Notes", move || {
            shown.set(Some(StatusBar::shown()));
            Column::new()
                .child(Text::new("Body"))
                .child(StatusBar::new().text("12 notes"))
                .into()
        }));
        let ui = mount(app, platform, Caps::Full);
        let want = platform != Platform::Linux;
        assert_eq!(shown.get(), Some(want), "{name}: StatusBar::shown");
        // `tagged` finds visible widgets only.
        let bars = tagged(&ui, tags::STATUS_BAR).len();
        assert_eq!(bars, usize::from(want), "{name}: the bar");
        let text = ui
            .widgets
            .iter()
            .find(|(_, w)| w.text == "12 notes")
            .map(|(id, _)| *id)
            .expect("the status text");
        assert_eq!(!ui.is_hidden(text), want, "{name}: its text");
    }
}
