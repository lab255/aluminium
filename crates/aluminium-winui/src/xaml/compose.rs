//! Classes of ours that derive from a XAML class.
//!
//! `windows-core` makes the object (`#[compose]`) but keeps the base to
//! itself, so a method of ours could not call the base's. [`composed`] hands
//! it out.

use std::cell::Cell;
use std::rc::Rc;

use windows_core::{Compose, IInspectable, Interface};

use super::local::OneThread;
use super::Result;
use crate::bindings::{Grid, IGridFactory};

/// The base object of a composed class, which the class holds. Empty until
/// [`composed`] has made the object.
///
/// Only the class's own methods may ask it: the base is a part of the object
/// and ends with it.
pub struct Base(OneThread<Rc<Cell<*const Option<IInspectable>>>>);

impl Clone for Base {
    fn clone(&self) -> Self {
        Self(OneThread::new(self.0.get().clone()))
    }
}

impl Default for Base {
    fn default() -> Self {
        Self(OneThread::new(Rc::new(Cell::new(std::ptr::null()))))
    }
}

impl Base {
    pub fn new() -> Self {
        Self::default()
    }

    /// The base's own `T`: its methods, not the overrides of ours.
    ///
    /// # Safety
    ///
    /// The object is alive, as it is in its own methods.
    pub unsafe fn get<T: Interface>(&self) -> Result<T> {
        // SAFETY: the object is alive, and its base in its place.
        match unsafe { self.0.get().get().as_ref() } {
            Some(Some(base)) => base.cast(),
            _ => Err(windows_core::Error::from_hresult(windows_core::HRESULT(
                windows::Win32::Foundation::E_POINTER.0,
            ))),
        }
    }
}

pub struct WithBase<T>(T, Base);

/// Make an object of `class`, which holds `base`:
/// `composed(class, &base, |c| Panel::compose(c))`.
pub fn composed<T: Compose, R>(
    class: T,
    base: &Base,
    make: impl FnOnce(WithBase<T>) -> Result<R>,
) -> Result<R> {
    make(WithBase(class, base.clone()))
}

impl<T: Compose> Compose for WithBase<T> {
    unsafe fn compose<'a>(this: Self) -> (IInspectable, &'a mut Option<IInspectable>) {
        // SAFETY: the caller's promises are passed on.
        let (object, slot) = unsafe { T::compose(this.0) };
        this.1 .0.get().set(slot);
        (object, slot)
    }
}

/// XAML's own `Grid`. A class that ours derive from loses its `new` in the
/// bindings.
pub fn grid() -> Result<Grid> {
    let factory = windows_core::factory::<Grid, IGridFactory>()?;
    let mut base = None::<IInspectable>;
    let mut grid = std::ptr::null_mut();
    // SAFETY: the factory's contract: nobody derives from it, so it has no
    // outer object, and what it gives back is ours.
    unsafe {
        (Interface::vtable(&factory).CreateInstance)(
            Interface::as_raw(&factory),
            std::ptr::null_mut(),
            (&raw mut base).cast(),
            &mut grid,
        )
        .ok()?;
        Ok(Grid::from_raw(grid))
    }
}
