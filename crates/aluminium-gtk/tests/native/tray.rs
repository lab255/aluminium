//! A StatusNotifierWatcher with a host registered, as KDE's or the GNOME
//! AppIndicator extension's, on the suite's private session bus (see
//! `harness::ensure_session_bus`): it owns
//! `org.kde.StatusNotifierWatcher`, says a host is registered, and records
//! every item registered with it.
//!
//! It runs on a thread of its own with its own main context: the backend
//! asks it synchronously at startup, from the main thread, which a watcher
//! served by the main loop could not answer.

use gtk4::gio;
use gtk4::glib;
use gtk4::glib::prelude::*;
use std::rc::Rc;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const XML: &str = r#"<node>
  <interface name="org.kde.StatusNotifierWatcher">
    <method name="RegisterStatusNotifierItem"><arg name="service" type="s" direction="in"/></method>
    <method name="RegisterStatusNotifierHost"><arg name="service" type="s" direction="in"/></method>
    <signal name="StatusNotifierItemRegistered"><arg type="s"/></signal>
    <signal name="StatusNotifierItemUnregistered"><arg type="s"/></signal>
    <signal name="StatusNotifierHostRegistered"/>
    <property name="RegisteredStatusNotifierItems" type="as" access="read"/>
    <property name="IsStatusNotifierHostRegistered" type="b" access="read"/>
    <property name="ProtocolVersion" type="i" access="read"/>
  </interface>
</node>"#;

pub struct Watcher {
    registered: Arc<Mutex<Vec<String>>>,
    /// The bus it is on, when not the session bus.
    address: Option<String>,
    main_loop: Option<glib::MainLoop>,
    thread: Option<JoinHandle<()>>,
}

impl Watcher {
    /// Start the watcher on the session bus and wait until it owns its
    /// name.
    pub fn start() -> Watcher {
        Watcher::start_on(None)
    }

    /// Start the watcher on the bus at `address` (the session bus when
    /// `None`) and wait until it owns its name.
    pub fn start_on(address: Option<String>) -> Watcher {
        let registered: Arc<Mutex<Vec<String>>> = Arc::default();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<glib::MainLoop, String>>();
        let reg = registered.clone();
        let on = address.clone();
        let thread = std::thread::spawn(move || {
            let context = glib::MainContext::new();
            let _guard = context.acquire().expect("the watcher's context");
            context
                .with_thread_default(|| {
                    let main_loop = glib::MainLoop::new(Some(&context), false);
                    // A connection of its own: the process's shared session
                    // connection dispatches on the main thread's context.
                    let address = address.unwrap_or_else(|| {
                        gio::dbus_address_get_for_bus_sync(
                            gio::BusType::Session,
                            None::<&gio::Cancellable>,
                        )
                        .expect("the session bus address")
                        .to_string()
                    });
                    let bus = gio::DBusConnection::for_address_sync(
                        &address,
                        gio::DBusConnectionFlags::AUTHENTICATION_CLIENT
                            | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION,
                        None,
                        None::<&gio::Cancellable>,
                    )
                    .expect("a session bus connection");
                    let info = gio::DBusNodeInfo::for_xml(XML)
                        .expect("valid XML")
                        .lookup_interface("org.kde.StatusNotifierWatcher")
                        .expect("the interface");
                    let r = reg.clone();
                    let r2 = reg.clone();
                    let registration = bus
                        .register_object("/StatusNotifierWatcher", &info)
                        .method_call(move |conn, sender, _, _, method, params, invocation| {
                            if method == "RegisterStatusNotifierItem" {
                                let service =
                                    params.child_value(0).get::<String>().unwrap_or_default();
                                let full = if service.starts_with('/') {
                                    format!("{}{service}", sender.unwrap_or_default())
                                } else {
                                    service
                                };
                                r.lock().unwrap().push(full.clone());
                                let _ = conn.emit_signal(
                                    None,
                                    "/StatusNotifierWatcher",
                                    "org.kde.StatusNotifierWatcher",
                                    "StatusNotifierItemRegistered",
                                    Some(&(full,).to_variant()),
                                );
                            }
                            invocation.return_value(None);
                        })
                        .property(move |_, _, _, _, name| match name {
                            "RegisteredStatusNotifierItems" => {
                                r2.lock().unwrap().clone().to_variant()
                            }
                            "IsStatusNotifierHostRegistered" => true.to_variant(),
                            _ => 0i32.to_variant(),
                        })
                        .build()
                        .expect("the watcher object");
                    let ready = Rc::new(std::cell::Cell::new(Some((ready_tx, main_loop.clone()))));
                    let lost = ready.clone();
                    // Never `REPLACE`: on the suite's private bus nothing
                    // else owns the name, and another owner is a failure.
                    let owner = gio::bus_own_name_on_connection(
                        &bus,
                        "org.kde.StatusNotifierWatcher",
                        gio::BusNameOwnerFlags::DO_NOT_QUEUE,
                        move |_, _| {
                            if let Some((tx, ml)) = ready.take() {
                                let _ = tx.send(Ok(ml));
                            }
                        },
                        move |_, _| {
                            if let Some((tx, ml)) = lost.take() {
                                let _ = tx.send(Err("another process owns the name".into()));
                                ml.quit();
                            }
                        },
                    );
                    main_loop.run();
                    gio::bus_unown_name(owner);
                    let _ = bus.unregister_object(registration);
                    let _ = bus.close_sync(None::<&gio::Cancellable>);
                })
                .expect("the watcher's thread-default context");
        });
        let main_loop = ready_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("the watcher answers")
            .unwrap_or_else(|why| panic!("the watcher could not own its name: {why}"));
        Watcher {
            registered,
            address: on,
            main_loop: Some(main_loop),
            thread: Some(thread),
        }
    }

    /// Every item registered so far (`<bus name>` or `<sender><path>`).
    pub fn registered(&self) -> Vec<String> {
        self.registered.lock().unwrap().clone()
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        if let Some(main_loop) = self.main_loop.take() {
            main_loop.quit();
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        if self.address.is_some() {
            return;
        }
        // Wait until the bus no longer lists the name, so the next
        // instance's startup probe sees no watcher.
        let bus = gio::bus_get_sync(gio::BusType::Session, None::<&gio::Cancellable>).ok();
        let start = Instant::now();
        while let Some(bus) = &bus {
            let owned = bus
                .call_sync(
                    Some("org.freedesktop.DBus"),
                    "/org/freedesktop/DBus",
                    "org.freedesktop.DBus",
                    "NameHasOwner",
                    Some(&("org.kde.StatusNotifierWatcher",).to_variant()),
                    None,
                    gio::DBusCallFlags::NONE,
                    1000,
                    None::<&gio::Cancellable>,
                )
                .ok()
                .and_then(|v| v.get::<(bool,)>())
                .is_some_and(|(o,)| o);
            if !owned || start.elapsed() > Duration::from_secs(3) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Whether `name` has an owner on the session bus.
pub fn name_has_owner(name: &str) -> bool {
    let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, None::<&gio::Cancellable>) else {
        return false;
    };
    bus.call_sync(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "NameHasOwner",
        Some(&(name,).to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        1000,
        None::<&gio::Cancellable>,
    )
    .ok()
    .and_then(|v| v.get::<(bool,)>())
    .is_some_and(|(o,)| o)
}
