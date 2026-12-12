//! `Mutation::Transaction`: the frame and animatable prop changes after it
//! in a batch animate over its duration and curve.
//!
//! Each animated change runs inside its own `NSAnimationContext` group with
//! `allowsImplicitAnimation`, so a layer-backed view's frame and its
//! layer's properties animate implicitly from their on-screen values (an
//! interrupted animation continues from where it is), together with a
//! `CATransaction` carrying the same duration and timing function for the
//! layers AppKit does not manage. Everything else applies at once, as do
//! changes outside a transaction. The transaction ends at the next one or
//! with the batch.

use std::rc::Rc;

use aluminium_core::protocol::{AnimationCurve, Prop, WidgetId};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::NSAnimationContext;
use objc2_foundation::NSString;
use objc2_quartz_core::{
    kCAMediaTimingFunctionEaseIn, kCAMediaTimingFunctionEaseInEaseOut,
    kCAMediaTimingFunctionEaseOut, kCAMediaTimingFunctionLinear, CABasicAnimation, CALayer,
    CAMediaTiming, CAMediaTimingFunction, CATransaction,
};

use super::app::Shared;

/// The transaction in force while a batch is applied.
#[derive(Clone, Copy, Debug)]
pub(super) struct Transaction {
    /// Seconds.
    duration: f64,
    curve: AnimationCurve,
}

/// Whether a change of `prop` animates inside a transaction.
pub(super) fn animates(prop: &Prop) -> bool {
    matches!(
        prop,
        Prop::Opacity(_)
            | Prop::Background(_)
            | Prop::BorderColor(_)
            | Prop::BorderWidth(_)
            | Prop::CornerRadius(_)
            | Prop::CornerRadii(_)
            | Prop::Shadow(_)
            | Prop::Fill(_)
            | Prop::Stroke(_)
    )
}

/// Animate a layer's `keyPath` from `from` to its new value along the
/// transaction being applied, if one is (inside [`Shared::animated`]): for
/// the layers no view owns, whose changes AppKit does not animate on its
/// own (a surface's corner mask).
pub(super) fn animate_layer(
    shared: &Shared,
    layer: &CALayer,
    key_path: &NSString,
    from: Option<&AnyObject>,
) {
    let Some(transaction) = shared.animating.get() else {
        return;
    };
    let animation = CABasicAnimation::animationWithKeyPath(Some(key_path));
    // SAFETY: `from` is the layer's previous value for the key path.
    unsafe { animation.setFromValue(from) };
    animation.setDuration(transaction.duration);
    animation.setTimingFunction(Some(&timing(transaction.curve)));
    // A new animation, copied by the layer.
    layer.addAnimation_forKey(&animation, Some(key_path));
}

fn timing(curve: AnimationCurve) -> Retained<CAMediaTimingFunction> {
    // SAFETY: the timing function names are immutable strings exported by
    // Core Animation.
    let name = unsafe {
        match curve {
            AnimationCurve::Linear => kCAMediaTimingFunctionLinear,
            AnimationCurve::EaseIn => kCAMediaTimingFunctionEaseIn,
            AnimationCurve::EaseOut => kCAMediaTimingFunctionEaseOut,
            _ => kCAMediaTimingFunctionEaseInEaseOut,
        }
    };
    CAMediaTimingFunction::functionWithName(name)
}

impl Shared {
    /// `Transaction { duration_ms, curve }`: animate what follows, or stop
    /// animating for a duration of 0.
    pub(super) fn set_transaction(&self, duration_ms: u32, curve: AnimationCurve) {
        self.state.borrow_mut().transaction = (duration_ms > 0).then(|| Transaction {
            duration: f64::from(duration_ms) / 1000.0,
            curve,
        });
    }

    /// Whether `SetFrame` for `id` animates: inside a transaction, for a
    /// widget that had a frame before this batch. Records that it has one.
    pub(super) fn frame_animates(&self, id: WidgetId) -> bool {
        let mut st = self.state.borrow_mut();
        let batch = st.batch;
        let transaction = st.transaction.is_some();
        let Some(entry) = st.widgets.get_mut(&id) else {
            return false;
        };
        let framed_before = entry.first_frame.is_some_and(|b| b < batch);
        entry.first_frame.get_or_insert(batch);
        transaction && framed_before
    }

    /// Run `f`, animated by the transaction in force when `animate`.
    pub(super) fn animated<R>(self: &Rc<Self>, animate: bool, f: impl FnOnce() -> R) -> R {
        let transaction = self.state.borrow().transaction.filter(|_| animate);
        let Some(transaction) = transaction else {
            return f();
        };
        let timing = timing(transaction.curve);
        NSAnimationContext::beginGrouping();
        let context = NSAnimationContext::currentContext();
        context.setDuration(transaction.duration);
        context.setTimingFunction(Some(&timing));
        context.setAllowsImplicitAnimation(true);
        CATransaction::begin();
        CATransaction::setAnimationDuration(transaction.duration);
        CATransaction::setAnimationTimingFunction(Some(&timing));
        let outer = self.animating.replace(Some(transaction));
        let result = f();
        self.animating.set(outer);
        CATransaction::commit();
        NSAnimationContext::endGrouping();
        result
    }
}
