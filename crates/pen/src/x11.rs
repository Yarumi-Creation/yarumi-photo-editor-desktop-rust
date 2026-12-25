//! X11: a connection of its own that reads the pen's valuators through XInput 2, while the toolkit handles the pointer.
//!
//! shortcut: under Wayland there is no such second look at a window, so pens act as a mouse there unless the program
//! runs through XWayland; upgrade by binding `zwp_tablet_manager_v2` on the toolkit's connection.

use crate::{Event, Report, lean, push};
use raw_window_handle::RawWindowHandle;
use std::collections::HashMap;
use x11rb::connection::Connection;
use x11rb::protocol::Event as XEvent;
use x11rb::protocol::xinput::{self, ConnectionExt as _, DeviceClassData, Fp3232, XIEventMask};
use x11rb::protocol::xproto::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;

/// Where a device keeps one of its values, and the range of it.
type Axis = Option<(u16, f64, f64)>;

#[derive(Default, Clone, Copy)]
struct Device {
    pressure: Axis,
    tilt_x: Axis,
    tilt_y: Axis,
    wheel: Axis,
    eraser: bool,
    last: [f64; 4],
    down: bool,
}

fn number(v: Fp3232) -> f64 {
    v.integral as f64 + v.frac as f64 / 4_294_967_296.0
}

pub fn attach(h: RawWindowHandle) -> Result<&'static str, String> {
    let window = match h {
        RawWindowHandle::Xlib(h) => h.window as u32,
        RawWindowHandle::Xcb(h) => h.window.get(),
        _ => {
            return Err("Under Wayland this version reads pens as a mouse. Pressure needs X11 (or XWayland).".into());
        }
    };
    let (c, _) = x11rb::connect(None).map_err(|e| format!("The X server cannot be reached: {e}"))?;
    let v = c
        .xinput_xi_query_version(2, 2)
        .map_err(|e| e.to_string())?
        .reply()
        .map_err(|e| format!("The X server has no XInput 2: {e}"))?;
    if v.major_version < 2 {
        return Err("The X server has no XInput 2".into());
    }
    let mut pens = find(&c)?;
    listen(&c, window, &pens)?;
    std::thread::Builder::new()
        .name("pen".into())
        .spawn(move || {
            // The connection ends with the program or with the X server.
            while let Ok(e) = c.wait_for_event() {
                handle(&c, window, &mut pens, e);
            }
        })
        .map_err(|e| e.to_string())?;
    Ok("XInput 2")
}

fn find(c: &RustConnection) -> Result<HashMap<u16, Device>, String> {
    let reply = c
        .xinput_xi_query_device(0u16)
        .map_err(|e| e.to_string())?
        .reply()
        .map_err(|e| e.to_string())?;
    let label = |a: u32| -> String {
        c.get_atom_name(a)
            .ok()
            .and_then(|r| r.reply().ok())
            .map(|r| String::from_utf8_lossy(&r.name).into_owned())
            .unwrap_or_default()
    };
    let mut out = HashMap::new();
    for i in reply.infos {
        // Masters repeat what their devices say.
        if i.type_ == xinput::DeviceType::MASTER_POINTER || i.type_ == xinput::DeviceType::MASTER_KEYBOARD {
            continue;
        }
        let name = String::from_utf8_lossy(&i.name).to_lowercase();
        let mut d = Device {
            eraser: name.contains("eraser"),
            ..Default::default()
        };
        for class in &i.classes {
            let DeviceClassData::Valuator(v) = &class.data else {
                continue;
            };
            let axis = Some((v.number, number(v.min), number(v.max)));
            match label(v.label).as_str() {
                "Abs Pressure" => d.pressure = axis,
                "Abs Tilt X" => d.tilt_x = axis,
                "Abs Tilt Y" => d.tilt_y = axis,
                "Abs Wheel" | "Abs Rotary Z" => d.wheel = axis,
                _ => {}
            }
        }
        if d.pressure.is_some() {
            tracing::info!("pen found: {name}");
            out.insert(i.deviceid, d);
        }
    }
    Ok(out)
}

fn listen(c: &RustConnection, window: u32, pens: &HashMap<u16, Device>) -> Result<(), String> {
    let mut masks: Vec<xinput::EventMask> = pens
        .keys()
        .map(|id| xinput::EventMask {
            deviceid: *id,
            mask: vec![XIEventMask::MOTION | XIEventMask::LEAVE],
        })
        .collect();
    // A tablet plugged in later.
    masks.push(xinput::EventMask {
        deviceid: 0,
        mask: vec![XIEventMask::HIERARCHY],
    });
    for m in &masks {
        let _ = c.xinput_xi_select_events(window, std::slice::from_ref(m));
    }
    c.flush().map_err(|e| e.to_string())
}

fn handle(c: &RustConnection, window: u32, pens: &mut HashMap<u16, Device>, e: XEvent) {
    match e {
        XEvent::XinputHierarchy(_) => {
            if let Ok(p) = find(c) {
                *pens = p;
                let _ = listen(c, window, pens);
            }
        }
        XEvent::XinputLeave(e) if pens.contains_key(&e.sourceid) => push(Event::Away),
        XEvent::XinputMotion(e) => {
            let Some(d) = pens.get_mut(&e.sourceid).or(None) else {
                return;
            };
            // Only values that changed are sent, in the order of their numbers.
            let mut values = e.axisvalues.iter();
            let mut set: HashMap<u16, f64> = HashMap::new();
            for (word, bits) in e.valuator_mask.iter().enumerate() {
                for b in 0..32 {
                    if bits >> b & 1 == 1
                        && let Some(v) = values.next()
                    {
                        set.insert(word as u16 * 32 + b, number(*v));
                    }
                }
            }
            let axes = [d.pressure, d.tilt_x, d.tilt_y, d.wheel];
            for (slot, axis) in d.last.iter_mut().zip(axes) {
                if let Some(v) = axis.and_then(|a| set.get(&a.0)) {
                    *slot = *v;
                }
            }
            let share = |a: Axis, v: f64| a.map_or(0.0, |(_, lo, hi)| ((v - lo) / (hi - lo).max(1e-9)) as f32);
            let pressure = share(d.pressure, d.last[0]).clamp(0.0, 1.0);
            // Tilt axes are in degrees with the drivers in use (libinput, wacom).
            let (tilt, tilt_direction) = lean(d.last[1] as f32, d.last[2] as f32);
            d.down = pressure > 0.0;
            let fixed = |v: i32| v as f64 / 65536.0;
            push(Event::Move(Report {
                x: fixed(e.event_x),
                y: fixed(e.event_y),
                pressure,
                tilt,
                tilt_direction,
                rotation: share(d.wheel, d.last[3]) * 360.0,
                time: e.time as f64 / 1000.0,
                down: d.down,
                eraser: d.eraser,
                button: false,
            }));
        }
        _ => {}
    }
}
