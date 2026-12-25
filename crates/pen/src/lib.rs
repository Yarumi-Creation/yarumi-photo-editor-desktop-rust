//! What a drawing tablet's pen reports beyond a mouse. The window toolkit passes on positions only, so this listens to
//! the window's own messages beside it: Windows Ink on Windows, XInput 2 on X11, tablet events on macOS.
//!
//! Positions are in physical pixels from the top left of the window's content.

use raw_window_handle::HasWindowHandle;
use std::sync::Mutex;

#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod system;
#[cfg(windows)]
#[path = "windows.rs"]
mod system;
#[cfg(all(unix, not(target_os = "macos")))]
#[path = "x11.rs"]
mod system;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Report {
    pub x: f64,
    pub y: f64,
    /// 0 to 1.
    pub pressure: f32,
    /// 0 upright, 1 lying flat.
    pub tilt: f32,
    /// Degrees clockwise from the right, where the upper end of the pen leans to.
    pub tilt_direction: f32,
    /// Degrees around the pen's own axis, for pens that know it.
    pub rotation: f32,
    /// Seconds from any fixed moment.
    pub time: f64,
    /// Touching the tablet, not just hovering over it.
    pub down: bool,
    pub eraser: bool,
    /// The button on the side of the pen.
    pub button: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Event {
    Move(Report),
    /// The pen left the reach of the tablet.
    Away,
}

static QUEUE: Mutex<Vec<Event>> = Mutex::new(Vec::new());
static KEEP_PALMS_OUT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

fn queue() -> std::sync::MutexGuard<'static, Vec<Event>> {
    QUEUE.lock().unwrap_or_else(|e| e.into_inner())
}
fn push(e: Event) {
    let mut q = queue();
    // Nobody is asking: drop the oldest instead of growing for ever.
    if q.len() > 4096 {
        q.drain(..2048);
    }
    q.push(e);
}

/// Everything reported since the last call, in order.
pub fn take() -> Vec<Event> {
    std::mem::take(&mut *queue())
}

/// Ignore fingers and the hand while the pen is near, where the system tells them apart.
pub fn reject_palms(on: bool) {
    KEEP_PALMS_OUT.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Start listening to the pen in this window. Returns how it is done, or why it is not possible.
pub fn attach(window: &impl HasWindowHandle) -> Result<&'static str, String> {
    let h = window.window_handle().map_err(|e| e.to_string())?;
    system::attach(h.as_raw())
}

/// Tilt as two angles towards right and down (degrees) to how far and where to.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn lean(tx: f32, ty: f32) -> (f32, f32) {
    let (x, y) = (
        tx.clamp(-89.0, 89.0).to_radians().tan(),
        ty.clamp(-89.0, 89.0).to_radians().tan(),
    );
    let flat = x.hypot(y).atan().to_degrees() / 90.0;
    let to = if flat < 1e-4 {
        0.0
    } else {
        y.atan2(x).to_degrees().rem_euclid(360.0)
    };
    (flat, to)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaning() {
        assert_eq!(lean(0.0, 0.0), (0.0, 0.0));
        let (t, d) = lean(45.0, 0.0);
        assert!((t - 0.5).abs() < 1e-3 && d.abs() < 1e-3);
        let (_, d) = lean(-30.0, 30.0);
        assert!((d - 135.0).abs() < 1e-2);
    }
}
