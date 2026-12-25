//! macOS: mouse events carry the pen's values; a local monitor looks at them on their way to the window.

use crate::{Event, Report, push};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{
    NSEvent, NSEventButtonMask, NSEventMask, NSEventSubtype, NSEventType, NSPointingDeviceType, NSView,
};
use raw_window_handle::RawWindowHandle;
use std::cell::{Cell, RefCell};
use std::ptr::NonNull;

thread_local! {
    static ERASER: Cell<bool> = const { Cell::new(false) };
    /// Dropping it would end the listening.
    static MONITOR: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
}

pub fn attach(h: RawWindowHandle) -> Result<&'static str, String> {
    let RawWindowHandle::AppKit(h) = h else {
        return Err("This window is not a macOS window".into());
    };
    // SAFETY: the handle comes from a live view of this program, on the main thread, and is retained here.
    let view: Retained<NSView> =
        unsafe { Retained::retain(h.ns_view.as_ptr().cast()) }.ok_or("The window has no view")?;
    let mask = NSEventMask::LeftMouseDown
        | NSEventMask::LeftMouseUp
        | NSEventMask::LeftMouseDragged
        | NSEventMask::MouseMoved
        | NSEventMask::TabletPoint
        | NSEventMask::TabletProximity;
    let look = RcBlock::new(move |e: NonNull<NSEvent>| -> *mut NSEvent {
        // SAFETY: AppKit passes a valid event for the length of the call.
        see(unsafe { e.as_ref() }, &view);
        e.as_ptr()
    });
    // SAFETY: the block returns the event it was given.
    let m = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &look) };
    let ok = m.is_some();
    MONITOR.with(|s| *s.borrow_mut() = m);
    if ok {
        Ok("macOS tablet events")
    } else {
        Err("macOS did not allow listening to the pen".into())
    }
}

fn see(e: &NSEvent, view: &NSView) {
    let kind = e.r#type();
    // Asking an event for values its kind does not have raises an exception, so the kind is checked first.
    let mouse = matches!(
        kind,
        NSEventType::LeftMouseDown | NSEventType::LeftMouseUp | NSEventType::LeftMouseDragged | NSEventType::MouseMoved
    );
    let proximity = kind == NSEventType::TabletProximity || (mouse && e.subtype() == NSEventSubtype::TabletProximity);
    if proximity {
        if e.isEnteringProximity() {
            ERASER.set(e.pointingDeviceType() == NSPointingDeviceType::Eraser);
        } else {
            push(Event::Away);
        }
        return;
    }
    if kind != NSEventType::TabletPoint && !(mouse && e.subtype() == NSEventSubtype::TabletPoint) {
        return;
    }
    let at = view.convertPoint_fromView(e.locationInWindow(), None);
    let bounds = view.bounds();
    let scale = view.window().map_or(1.0, |w| w.backingScaleFactor());
    let y = if view.isFlipped() {
        at.y
    } else {
        bounds.size.height - at.y
    };
    let tilt = e.tilt();
    let (tx, ty) = (tilt.x as f32, tilt.y as f32);
    push(Event::Move(Report {
        x: at.x * scale,
        y: y * scale,
        pressure: e.pressure().clamp(0.0, 1.0),
        // From -1 to 1 in each direction, up being positive.
        tilt: tx.hypot(ty).min(1.0),
        tilt_direction: (-ty).atan2(tx).to_degrees().rem_euclid(360.0),
        rotation: e.rotation(),
        time: e.timestamp(),
        down: e.pressure() > 0.0 && kind != NSEventType::MouseMoved && kind != NSEventType::LeftMouseUp,
        eraser: ERASER.get(),
        button: e.buttonMask().contains(NSEventButtonMask::PenLowerSide),
    }));
}
