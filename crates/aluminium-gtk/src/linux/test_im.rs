//! The test driver's input method.
//!
//! The driver's composition hooks need exact preedit text ("draftか"), which
//! no key sequence produces through GTK's built-in input method. So the
//! driver installs this one, as GTK's input method module for the process:
//! a `GtkIMContextSimple` (so keys compose exactly as before, Ctrl+Shift+U
//! included) whose preedit, commits and cancels the hooks can also drive.
//! It emits the same `GtkIMContext` signals an input method such as IBus
//! does, and each text widget's `GtkIMMulticontext` forwards them to the
//! widget as usual; nothing in the backend knows about it.

use gtk4::gdk;
use gtk4::glib;
use gtk4::pango;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use std::cell::{Cell, RefCell};

/// The module name the driver selects with the `gtk-im-module` setting.
const MODULE: &str = "aluminium-test";

glib::wrapper! {
    /// `GtkIMContextSimple` as a parent class (gtk4-rs has no subclassing
    /// support for it; its instance and class structs are public).
    pub struct SimpleBase(Object<gtk4::ffi::GtkIMContextSimple, gtk4::ffi::GtkIMContextSimpleClass>)
        @extends gtk4::IMContext;

    match fn {
        type_ => || gtk4::ffi::gtk_im_context_simple_get_type(),
    }
}

// SAFETY: the subclass's virtual methods chain up to `GtkIMContextSimple`'s
// through `IMContextImpl`'s `parent_*` defaults, whose parent class is
// this type's class.
unsafe impl<T: IMContextImpl> IsSubclassable<T> for SimpleBase {}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct TestIm {
        /// Preedit set by the driver; empty when it has none.
        pub(super) preedit: RefCell<String>,
        pub(super) client: glib::WeakRef<gtk4::Widget>,
        /// Inside `cancel`, so the `reset` it may cause is not a second one.
        pub(super) ending: Cell<bool>,
        /// W6-H: a test's script, which sees each key press first and says
        /// whether the input method took it (see [`super::Script`]).
        pub(super) script: RefCell<Option<super::Script>>,
        /// A reset commits the marked text, as Hangul engines do.
        pub(super) commits_on_reset: Cell<bool>,
        /// W6-H: how many times the input method was reset.
        pub(super) resets: Cell<u32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for TestIm {
        const NAME: &'static str = "AluminiumTestIm";
        type Type = super::TestIm;
        type ParentType = super::SimpleBase;

        fn class_init(class: &mut Self::Class) {
            // gtk4-rs's trampoline writes through every out-pointer, but
            // GTK passes NULL for the ones it does not want.
            let class = class as *mut Self::Class as *mut gtk4::ffi::GtkIMContextClass;
            // SAFETY: the class struct starts with `GtkIMContextClass`.
            unsafe { (*class).get_preedit_string = Some(get_preedit_string) };
        }
    }

    unsafe extern "C" fn get_preedit_string(
        context: *mut gtk4::ffi::GtkIMContext,
        text: *mut *mut std::ffi::c_char,
        attrs: *mut *mut pango::ffi::PangoAttrList,
        cursor: *mut std::ffi::c_int,
    ) {
        use glib::translate::IntoGlibPtr;
        // SAFETY: GTK calls this with an instance of this class.
        let instance = unsafe { &*(context as *mut <TestIm as ObjectSubclass>::Instance) };
        let (preedit, list, index) = instance.imp().preedit_string();
        // SAFETY: each out-pointer is NULL or valid; ownership of the
        // string and the list passes to the caller.
        unsafe {
            if !text.is_null() {
                *text = preedit.into_glib_ptr();
            }
            if !attrs.is_null() {
                *attrs = list.into_glib_ptr();
            }
            if !cursor.is_null() {
                *cursor = index;
            }
        }
    }

    impl ObjectImpl for TestIm {
        fn constructed(&self) {
            self.parent_constructed();
            INSTANCES.with(|all| {
                let mut all = all.borrow_mut();
                all.retain(|weak| weak.upgrade().is_some());
                all.push(self.obj().downgrade());
            });
        }
    }

    impl IMContextImpl for TestIm {
        fn set_client_widget<P: IsA<gtk4::Widget>>(&self, widget: Option<&P>) {
            self.client.set(widget.map(|w| w.upcast_ref()));
            self.parent_set_client_widget(widget);
        }

        fn preedit_string(&self) -> (glib::GString, pango::AttrList, i32) {
            let preedit = self.preedit.borrow();
            if preedit.is_empty() {
                return self.parent_preedit_string();
            }
            let attrs = pango::AttrList::new();
            let mut underline = pango::AttrInt::new_underline(pango::Underline::Single);
            underline.set_start_index(0);
            underline.set_end_index(preedit.len() as u32);
            attrs.insert(underline);
            (
                preedit.as_str().into(),
                attrs,
                preedit.chars().count() as i32,
            )
        }

        /// With marked text from the driver, every key belongs to the input
        /// method, as with IBus: Return commits the marked text, Escape
        /// cancels it, and other keys are taken without effect.
        fn filter_keypress(&self, event: &gdk::Event) -> bool {
            let script = self.script.borrow().clone();
            if let Some(script) = script {
                // A scripted input method takes only the presses its
                // script takes.
                let Some(key) = event.downcast_ref::<gdk::KeyEvent>() else {
                    return false;
                };
                if event.event_type() != gdk::EventType::KeyPress {
                    return false;
                }
                return script(&self.obj(), key.keyval(), key.modifier_state());
            }
            let preedit = self.preedit.borrow().clone();
            if preedit.is_empty() {
                return self.parent_filter_keypress(event);
            }
            if event.event_type() == gdk::EventType::KeyPress {
                let key = event
                    .downcast_ref::<gdk::KeyEvent>()
                    .map(|key| key.keyval());
                let obj = self.obj().clone();
                match key {
                    Some(gdk::Key::Return | gdk::Key::KP_Enter) => obj.commit(&preedit, false),
                    Some(gdk::Key::Escape) => obj.cancel(),
                    _ => {}
                }
            }
            true
        }

        /// Like `GtkIMContextSimple` (and most IBus engines), a reset
        /// abandons the composition.
        fn reset(&self) {
            self.resets.set(self.resets.get() + 1);
            let preedit = self.preedit.borrow().clone();
            if !self.ending.get() && !preedit.is_empty() {
                match self.commits_on_reset.get() {
                    true => self.obj().commit(&preedit, false),
                    false => self.obj().cancel(),
                }
            }
            self.parent_reset();
        }
    }
}

glib::wrapper! {
    pub struct TestIm(ObjectSubclass<imp::TestIm>)
        @extends SimpleBase, gtk4::IMContext;
}

thread_local! {
    static INSTANCES: RefCell<Vec<glib::WeakRef<TestIm>>> = const { RefCell::new(Vec::new()) };
}

/// W6-H: a script for the driver's input method: given the input method,
/// a key press's key and its modifiers, it acts as an input method would
/// ([`TestIm::set_preedit`], [`TestIm::commit`], nothing) and returns
/// whether the input method took the press.
pub(crate) type Script = std::rc::Rc<dyn Fn(&TestIm, gdk::Key, gdk::ModifierType) -> bool>;

impl TestIm {
    /// W6-H: run `script` on every key press instead of
    /// `GtkIMContextSimple`'s handling; `None` goes back to it.
    pub(crate) fn set_script(&self, script: Option<Script>) {
        self.imp().script.replace(script);
    }

    /// W6-H: how many times the input method was reset.
    pub(crate) fn resets(&self) -> u32 {
        self.imp().resets.get()
    }

    /// Whether a reset commits the marked text instead of dropping it.
    pub(crate) fn commit_on_reset(&self, commit: bool) {
        self.imp().commits_on_reset.set(commit);
    }

    /// The context whose client is `widget` (a `GtkText` or `GtkTextView`).
    /// GTK creates it when the widget first takes focus.
    pub(crate) fn for_widget(widget: &gtk4::Widget) -> Option<TestIm> {
        INSTANCES.with(|all| {
            all.borrow()
                .iter()
                .filter_map(|weak| weak.upgrade())
                .find(|im| im.imp().client.upgrade().as_ref() == Some(widget))
        })
    }

    pub(crate) fn preedit(&self) -> String {
        self.imp().preedit.borrow().clone()
    }

    /// Show `preedit` as the marked text, starting a composition if there
    /// is none.
    pub(crate) fn set_preedit(&self, preedit: &str) {
        let starting = self.imp().preedit.replace(preedit.to_string()).is_empty();
        if starting {
            self.emit_by_name::<()>("preedit-start", &[]);
        }
        self.emit_by_name::<()>("preedit-changed", &[]);
    }

    /// Commit `text`, ending the composition. `GtkIMContextSimple` clears
    /// the preedit before it commits; IBus usually commits first
    /// (`commit_first`).
    pub(crate) fn commit(&self, text: &str, commit_first: bool) {
        if commit_first {
            self.emit_by_name::<()>("commit", &[&text]);
            self.end();
        } else {
            self.end();
            self.emit_by_name::<()>("commit", &[&text]);
        }
    }

    /// Cancel the composition: the preedit goes and nothing is committed.
    pub(crate) fn cancel(&self) {
        self.end();
    }

    fn end(&self) {
        let imp = self.imp();
        let was = imp.ending.replace(true);
        imp.preedit.borrow_mut().clear();
        self.emit_by_name::<()>("preedit-changed", &[]);
        self.emit_by_name::<()>("preedit-end", &[]);
        imp.ending.set(was);
    }
}

/// Make this the input method of every text widget created afterwards in
/// the process. Idempotent. Call after GTK is initialized.
pub(super) fn install() {
    thread_local! {
        static INSTALLED: Cell<bool> = const { Cell::new(false) };
    }
    if INSTALLED.with(|i| i.replace(true)) {
        return;
    }
    // `GtkIMContextSimple` registers itself at priority 0 under the same
    // extension point; the setting selects this one by name.
    let _ =
        gtk4::gio::IOExtensionPoint::implement("gtk-im-module", TestIm::static_type(), MODULE, 0);
    if let Some(settings) = gtk4::Settings::default() {
        settings.set_gtk_im_module(Some(MODULE));
    }
}
