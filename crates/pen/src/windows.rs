//! Windows Ink: the pointer messages every current tablet driver sends. The window procedure is wrapped, everything
//! still reaches the toolkit.

use crate::{Event, KEEP_PALMS_OUT, Report, lean, push};
use raw_window_handle::RawWindowHandle;
use std::cell::Cell;
use std::sync::atomic::Ordering::Relaxed;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::UI::Input::Pointer::{
    GetPointerDeviceRects, GetPointerPenInfoHistory, GetPointerType, POINTER_FLAG_INCONTACT, POINTER_FLAG_INRANGE,
    POINTER_PEN_INFO,
};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, PEN_FLAG_BARREL, PEN_FLAG_ERASER, PEN_FLAG_INVERTED, PEN_MASK_PRESSURE, PEN_MASK_ROTATION,
    PEN_MASK_TILT_X, PEN_MASK_TILT_Y, POINTER_INPUT_TYPE, PT_PEN, PT_TOUCH, WM_POINTERDOWN, WM_POINTERLEAVE,
    WM_POINTERUP, WM_POINTERUPDATE,
};

thread_local! {
    /// The pen is near, or was until this moment.
    static NEAR: Cell<bool> = const { Cell::new(false) };
    static LEFT_AT: Cell<f64> = const { Cell::new(f64::MIN) };
}

fn frequency() -> f64 {
    let mut f = 0i64;
    // SAFETY: writes one integer.
    let _ = unsafe { QueryPerformanceFrequency(&mut f) };
    f.max(1) as f64
}
fn now() -> f64 {
    let mut c = 0i64;
    // SAFETY: writes one integer.
    let _ = unsafe { QueryPerformanceCounter(&mut c) };
    c as f64 / frequency()
}

pub fn attach(h: RawWindowHandle) -> Result<&'static str, String> {
    let RawWindowHandle::Win32(h) = h else {
        return Err("This window is not a Windows window".into());
    };
    let hwnd = HWND(h.hwnd.get() as *mut _);
    // SAFETY: the handle belongs to a live window of this thread, and the procedure is a plain function.
    match unsafe { SetWindowSubclass(hwnd, Some(wrapped), 0x59_41, 0) }.as_bool() {
        true => Ok("Windows Ink"),
        false => Err("Windows did not allow listening to the pen".into()),
    }
}

fn reports(id: u32, hwnd: HWND) -> Vec<Report> {
    let mut n = 0u32;
    // SAFETY: the first call only asks for the count, the second fills at most that many entries.
    let list = unsafe {
        if GetPointerPenInfoHistory(id, &mut n, None).is_err() || n == 0 {
            return Vec::new();
        }
        let mut v = vec![POINTER_PEN_INFO::default(); n as usize];
        if GetPointerPenInfoHistory(id, &mut n, Some(v.as_mut_ptr())).is_err() {
            return Vec::new();
        }
        v.truncate(n as usize);
        v
    };
    let (mut device, mut display) = (RECT::default(), RECT::default());
    // SAFETY: both rectangles live through the call.
    let rects = unsafe { GetPointerDeviceRects(list[0].pointerInfo.sourceDevice, &mut device, &mut display) }.is_ok()
        && device.right > device.left
        && device.bottom > device.top;
    let f = frequency();
    // Newest first in the history.
    list.iter()
        .rev()
        .map(|p| {
            let i = &p.pointerInfo;
            // The tablet's own units are much finer than pixels.
            let (sx, sy) = if rects {
                let at = |v: i32, a: i32, b: i32, c: i32, d: i32| {
                    c as f64 + (v - a) as f64 * (d - c) as f64 / (b - a) as f64
                };
                (
                    at(
                        i.ptHimetricLocation.x,
                        device.left,
                        device.right,
                        display.left,
                        display.right,
                    ),
                    at(
                        i.ptHimetricLocation.y,
                        device.top,
                        device.bottom,
                        display.top,
                        display.bottom,
                    ),
                )
            } else {
                (i.ptPixelLocation.x as f64, i.ptPixelLocation.y as f64)
            };
            let mut o = POINT::default();
            // SAFETY: a valid window and point.
            let _ = unsafe { ScreenToClient(hwnd, &mut o) };
            let has = |m: u32| p.penMask & m != 0;
            let angle = |m: u32, v: i32| if has(m) { v as f32 } else { 0.0 };
            let (tilt, tilt_direction) = lean(angle(PEN_MASK_TILT_X, p.tiltX), angle(PEN_MASK_TILT_Y, p.tiltY));
            let down = i.pointerFlags.0 & POINTER_FLAG_INCONTACT.0 != 0;
            Report {
                x: sx + o.x as f64,
                y: sy + o.y as f64,
                pressure: match (has(PEN_MASK_PRESSURE), down) {
                    (true, _) => p.pressure as f32 / 1024.0,
                    (false, d) => f32::from(d),
                },
                tilt,
                tilt_direction,
                rotation: if has(PEN_MASK_ROTATION) { p.rotation as f32 } else { 0.0 },
                time: i.PerformanceCount as f64 / f,
                down,
                eraser: p.penFlags & (PEN_FLAG_ERASER | PEN_FLAG_INVERTED) != 0,
                button: p.penFlags & PEN_FLAG_BARREL != 0,
            }
        })
        .collect()
}

unsafe extern "system" fn wrapped(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM, _: usize, _: usize) -> LRESULT {
    if matches!(msg, WM_POINTERDOWN | WM_POINTERUPDATE | WM_POINTERUP | WM_POINTERLEAVE) {
        let id = (w.0 & 0xFFFF) as u32;
        let mut kind = POINTER_INPUT_TYPE::default();
        // SAFETY: writes one value; an unknown id is an error, not a fault.
        if unsafe { GetPointerType(id, &mut kind) }.is_ok() {
            if kind == PT_PEN {
                let list = if msg == WM_POINTERLEAVE {
                    Vec::new()
                } else {
                    reports(id, hwnd)
                };
                let hovering = msg == WM_POINTERUPDATE && list.last().is_some_and(|r| !r.down);
                list.into_iter().for_each(|r| push(Event::Move(r)));
                let in_range = (w.0 >> 16) as u32 & POINTER_FLAG_INRANGE.0 != 0;
                if msg == WM_POINTERLEAVE || (msg == WM_POINTERUP && !in_range) {
                    push(Event::Away);
                    NEAR.set(false);
                    LEFT_AT.set(now());
                } else {
                    NEAR.set(true);
                }
                if hovering {
                    // The toolkit swallows hovering; Windows' own handling moves the pointer along.
                    // SAFETY: the message is passed on unchanged.
                    return unsafe { DefWindowProcW(hwnd, msg, w, l) };
                }
            } else if kind == PT_TOUCH && KEEP_PALMS_OUT.load(Relaxed) && (NEAR.get() || now() - LEFT_AT.get() < 0.4) {
                return LRESULT(0);
            }
        }
    }
    // SAFETY: the message is passed on unchanged.
    unsafe { DefSubclassProc(hwnd, msg, w, l) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Controls::{
        CreateSyntheticPointerDevice, DestroySyntheticPointerDevice, POINTER_FEEDBACK_DEFAULT, POINTER_TYPE_INFO,
        POINTER_TYPE_INFO_0,
    };
    use windows::Win32::UI::Input::Pointer::{
        InjectSyntheticPointerInput, POINTER_FLAG_DOWN, POINTER_FLAG_UP, POINTER_FLAG_UPDATE, POINTER_FLAGS,
        POINTER_INFO,
    };
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::w;

    /// Lets Windows itself produce pen input over a small window of our own. Needs a desktop, so it is not run by
    /// default: `cargo test -p yarumi-pen -- --ignored`.
    #[test]
    #[ignore = "opens a window and moves a synthetic pen over it"]
    fn windows_ink_reports_everything() {
        const N: i32 = 200;
        // SAFETY: plain window calls on one thread; every handle is used while it lives.
        unsafe {
            unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
                unsafe { DefWindowProcW(h, m, w, l) }
            }
            let class = WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: GetModuleHandleW(None).unwrap().into(),
                lpszClassName: w!("yarumi-pen-test"),
                ..Default::default()
            };
            RegisterClassW(&class);
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                class.lpszClassName,
                w!("pen test"),
                WS_POPUP | WS_VISIBLE,
                40,
                40,
                N,
                N,
                None,
                None,
                Some(class.hInstance),
                None,
            )
            .unwrap();
            let h = std::num::NonZeroIsize::new(hwnd.0 as isize).unwrap();
            attach(RawWindowHandle::Win32(raw_window_handle::Win32WindowHandle::new(h))).unwrap();
            let pump = || {
                for _ in 0..6 {
                    let mut m = MSG::default();
                    while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                        let _ = TranslateMessage(&m);
                        DispatchMessageW(&m);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            };
            pump();
            let device = CreateSyntheticPointerDevice(PT_PEN, 1, POINTER_FEEDBACK_DEFAULT).unwrap();
            let send = |x: i32, pressure: u32, tilt: (i32, i32), flags: POINTER_FLAGS, pen: u32| {
                let at = POINT { x: 40 + x, y: 140 };
                // Never touch anybody else's window.
                assert_eq!(
                    WindowFromPoint(at),
                    hwnd,
                    "something else is in front of the test window"
                );
                let info = POINTER_PEN_INFO {
                    pointerInfo: POINTER_INFO {
                        pointerType: PT_PEN,
                        pointerFlags: flags,
                        ptPixelLocation: at,
                        ..Default::default()
                    },
                    penMask: PEN_MASK_PRESSURE | PEN_MASK_TILT_X | PEN_MASK_TILT_Y | PEN_MASK_ROTATION,
                    penFlags: pen,
                    pressure,
                    tiltX: tilt.0,
                    tiltY: tilt.1,
                    rotation: 70,
                };
                InjectSyntheticPointerInput(
                    device,
                    &[POINTER_TYPE_INFO {
                        r#type: PT_PEN,
                        Anonymous: POINTER_TYPE_INFO_0 { penInfo: info },
                    }],
                )
                .unwrap();
                pump();
            };
            crate::take();
            let on = POINTER_FLAG_INRANGE;
            let touch = POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT;
            send(20, 0, (0, 0), on | POINTER_FLAG_UPDATE, 0);
            send(20, 256, (0, 0), touch | POINTER_FLAG_DOWN, 0);
            for i in 1..=8 {
                send(
                    20 + i * 15,
                    256 + i as u32 * 64,
                    (30, 0),
                    touch | POINTER_FLAG_UPDATE,
                    0,
                );
            }
            send(140, 0, (0, 0), on | POINTER_FLAG_UP, 0);
            // Turned around: away first, then hovering upside down, then rubbing.
            send(140, 0, (0, 0), POINTER_FLAG_UPDATE, 0);
            send(150, 0, (0, 0), on | POINTER_FLAG_UPDATE, PEN_FLAG_INVERTED);
            send(
                150,
                512,
                (0, 45),
                touch | POINTER_FLAG_DOWN,
                PEN_FLAG_INVERTED | PEN_FLAG_ERASER,
            );
            send(150, 0, (0, 0), POINTER_FLAG_UP, 0);
            let all = crate::take();
            DestroySyntheticPointerDevice(device);
            let _ = DestroyWindow(hwnd);
            let moves: Vec<Report> = all
                .iter()
                .filter_map(|e| if let Event::Move(r) = e { Some(*r) } else { None })
                .collect();

            let drawn: Vec<&Report> = moves.iter().filter(|r| r.down && !r.eraser).collect();
            assert!(drawn.len() >= 9, "{}", drawn.len());
            assert!((drawn[0].pressure - 0.25).abs() < 0.01);
            let last = drawn.last().unwrap();
            assert!(
                (last.pressure - 0.75).abs() < 0.01 && (last.tilt - 30.0 / 90.0).abs() < 0.02,
                "{last:?}"
            );
            assert!(
                last.tilt_direction < 2.0 && (last.x - 140.0).abs() < 1.5 && (last.y - 100.0).abs() < 1.5,
                "{last:?}"
            );
            assert_eq!(last.rotation, 70.0);
            assert!(moves.iter().any(|r| r.eraser && (r.tilt_direction - 90.0).abs() < 2.0));
            assert!(moves.iter().any(|r| !r.down), "hovering is reported");
            assert_eq!(all.last(), Some(&Event::Away));
            assert!(moves.windows(2).all(|w| w[1].time >= w[0].time));
        }
    }
}
