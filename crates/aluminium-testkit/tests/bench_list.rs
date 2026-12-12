//! The `list` bench's app frees what a mount allocates: its 1,000-row
//! signal is disposed with the mount, so criterion's repeated mounts do
//! not accumulate rows for the thread's lifetime.

#[path = "../benches/support/list_app.rs"]
#[allow(dead_code)]
mod list_app;

#[test]
fn a_dropped_mount_disposes_its_rows() {
    let mounted = list_app::mount();
    let list = mounted.list;
    assert_eq!(
        list.try_get().map(|l| l.len()),
        Some(list_app::ROWS as usize)
    );
    drop(mounted);
    assert!(list.try_get().is_none(), "the rows outlived the mount");
}
