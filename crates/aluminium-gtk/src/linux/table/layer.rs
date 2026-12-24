//! The hosts' layer (`WAVE6.md` §2.1, "Hosted cells"): a canvas over the
//! list view that holds one host per `CellKey`, clipped to the rows' area,
//! and takes no pointer input outside its children, so a click between
//! hosted views reaches the row under it. A host is a layer of its own
//! too: a hosted view takes the clicks on itself, and the rest of its cell
//! is the row's.
//!
//! A host is never a child of a recycled list item: moving a widget
//! between parents would end its focus and its composition. A host whose
//! row is out of view stays mapped and is moved outside the clip; hiding a
//! focused widget would drop its focus.

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;

use super::super::canvas::{Canvas, CanvasImpl};

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct HostLayer;

    #[glib::object_subclass]
    impl ObjectSubclass for HostLayer {
        const NAME: &'static str = "AluminiumTableHosts";
        type Type = super::HostLayer;
        type ParentType = Canvas;
    }

    impl ObjectImpl for HostLayer {}

    impl WidgetImpl for HostLayer {
        /// Only its children take the pointer.
        fn contains(&self, _x: f64, _y: f64) -> bool {
            false
        }
    }

    impl CanvasImpl for HostLayer {}
}

glib::wrapper! {
    /// See the module documentation.
    pub struct HostLayer(ObjectSubclass<imp::HostLayer>)
        @extends Canvas, gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Default for HostLayer {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl HostLayer {
    /// The layer as the canvas it is.
    pub(crate) fn canvas(&self) -> &Canvas {
        self.upcast_ref()
    }
}
