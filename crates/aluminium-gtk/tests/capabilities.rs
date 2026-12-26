//! What a host reads before the backend starts (`GtkBackend::capabilities`):
//! GTK is not initialised in this process. The native suite compares it
//! with what a started backend declares.

#[cfg(target_os = "linux")]
#[test]
fn they_are_known_before_gtk_starts() {
    let before = aluminium_gtk::GtkBackend::capabilities();
    assert!(before.tables && before.cell_grid && before.toolbars);
    assert!(!before.window_activation && !before.status_items);
}
