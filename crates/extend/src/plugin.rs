//! Filters as WebAssembly modules.
//!
//! A module exports `memory`, `alloc(bytes) -> address` and
//! `render(pixels, width, height, params, count) -> i32`. Pixels are RGBA `f32` with straight alpha, row by row, changed
//! in place; 0 means success. Modules get no imports, so they cannot see files, the network or the clock.

use crate::Watch;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use wasmi::{Config, Engine, Linker, Module, Store, StoreLimits, StoreLimitsBuilder, TypedResumableCall};
use yarumi_document::Raster;

pub const API: u32 = 1;
/// Work between looks at the stop button.
const SLICE: u64 = 50_000_000;
/// A filter that needs more than this per pixel is taken to be stuck.
const PER_PIXEL: u64 = 100_000;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Control {
    pub label: String,
    pub min: f32,
    pub max: f32,
    pub default: f32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Plugin {
    pub api: u32,
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub description: String,
    pub wasm: String,
    #[serde(default)]
    pub params: Vec<Control>,
    #[serde(skip)]
    pub manifest: PathBuf,
}

/// Read `plugin.json` files one folder below `dir`; broken ones come back as messages.
pub fn find(dir: &Path) -> (Vec<Plugin>, Vec<String>) {
    let (mut v, mut bad) = (Vec::new(), Vec::new());
    for f in crate::find(dir, "plugin.json") {
        match read(&f) {
            Ok(p) => v.push(p),
            Err(e) => bad.push(format!("{}: {e}", f.display())),
        }
    }
    (v, bad)
}

pub fn read(manifest: &Path) -> Result<Plugin, String> {
    let t = std::fs::read_to_string(manifest).map_err(|e| e.to_string())?;
    let mut p: Plugin = serde_json::from_str(&t).map_err(|e| e.to_string())?;
    if p.api != API {
        return Err(format!("made for plugin interface {}, this program has {API}", p.api));
    }
    if p.params
        .iter()
        .any(|c| !(c.min < c.max && (c.min..=c.max).contains(&c.default)))
    {
        return Err("a control's default must lie between its min and max".into());
    }
    if !crate::beside(manifest, &p.wasm)?.is_file() {
        return Err(format!("{} is missing", p.wasm));
    }
    p.manifest = manifest.to_path_buf();
    Ok(p)
}

impl Plugin {
    pub fn run(&self, r: &Raster, params: &[f32], w: &dyn Watch) -> Result<Raster, String> {
        let code =
            std::fs::read(crate::beside(&self.manifest, &self.wasm)?).map_err(|e| format!("{}: {e}", self.wasm))?;
        run(&code, r, params, w)
    }
}

pub fn run(code: &[u8], r: &Raster, params: &[f32], w: &dyn Watch) -> Result<Raster, String> {
    let err = |e: wasmi::Error| format!("The plugin failed: {e}");
    let bytes = r.data.len() * 16;
    let mut config = Config::default();
    config.consume_fuel(true);
    let engine = Engine::new(&config);
    let module = Module::new(&engine, code).map_err(err)?;
    // Room for the picture, one copy to work from, and as much again for tables.
    let limits = StoreLimitsBuilder::new()
        .memory_size((bytes * 3 + (64 << 20)).min(1 << 32))
        .instances(1)
        .memories(1)
        .tables(4)
        .build();
    let mut store: Store<StoreLimits> = Store::new(&engine, limits);
    store.limiter(|l| l);
    store.set_fuel(SLICE).map_err(err)?;
    let instance = Linker::new(&engine)
        .instantiate_and_start(&mut store, &module)
        .map_err(err)?;
    let memory = instance
        .get_memory(&store, "memory")
        .ok_or("The plugin exports no memory")?;
    let alloc = instance.get_typed_func::<i32, i32>(&store, "alloc").map_err(err)?;
    let render = instance
        .get_typed_func::<(i32, i32, i32, i32, i32), i32>(&store, "render")
        .map_err(err)?;

    let reserve = |store: &mut Store<StoreLimits>, n: usize| -> Result<i32, String> {
        let n = i32::try_from(n).map_err(|_| "The picture is too large for a plugin")?;
        let p = alloc.call(store, n).map_err(err)?;
        if p == 0 {
            Err("The plugin has no room for a picture this large".into())
        } else {
            Ok(p)
        }
    };
    let at = reserve(&mut store, bytes)?;
    let controls = reserve(&mut store, (params.len() * 4).max(4))?;
    let raw: Vec<u8> = params.iter().flat_map(|v| v.to_le_bytes()).collect();
    let outside = |e: wasmi::errors::MemoryError| format!("The plugin gave an address outside its memory: {e}");
    memory
        .write(&mut store, controls as u32 as usize, &raw)
        .map_err(outside)?;
    let row = r.width as usize;
    let mut line = Vec::with_capacity(row * 16);
    for (y, px) in r.data.chunks_exact(row).enumerate() {
        line.clear();
        line.extend(px.iter().flatten().flat_map(|v| v.to_le_bytes()));
        memory
            .write(&mut store, at as u32 as usize + y * row * 16, &line)
            .map_err(outside)?;
    }

    let mut left = (r.data.len() as u64).saturating_mul(PER_PIXEL).max(SLICE * 20);
    let args = (at, r.width as i32, r.height as i32, controls, params.len() as i32);
    let mut call = render.call_resumable(&mut store, args).map_err(err)?;
    let code = loop {
        call = match call {
            TypedResumableCall::Finished(v) => break v,
            TypedResumableCall::HostTrap(_) => return Err("The plugin stopped".into()),
            TypedResumableCall::OutOfFuel(c) => {
                if w.stopped() {
                    return Err("Stopped".into());
                }
                let more = SLICE.max(c.required_fuel());
                left = left
                    .checked_sub(more)
                    .ok_or("The plugin took far too long and was stopped")?;
                store.set_fuel(more).map_err(err)?;
                c.resume(&mut store).map_err(err)?
            }
        };
    };
    if code != 0 {
        return Err(format!("The plugin reported error {code}"));
    }
    let mut out = Raster::new(r.width, r.height);
    line.resize(row * 16, 0);
    for (y, px) in out.data.chunks_exact_mut(row).enumerate() {
        memory
            .read(&store, at as u32 as usize + y * row * 16, &mut line)
            .map_err(outside)?;
        for (p, b) in px.iter_mut().flatten().zip(line.chunks_exact(4)) {
            let v = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            // Not-a-number would spread through everything drawn on top.
            *p = if v.is_finite() { v } else { 0.0 };
        }
        for p in px {
            p[3] = p[3].clamp(0.0, 1.0);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODULE: &str = r#"(module
        (memory (export "memory") 1)
        (global $top (mut i32) (i32.const 1024))
        (func (export "alloc") (param $n i32) (result i32) (local $p i32) (local $need i32)
            (local.set $p (global.get $top))
            (global.set $top (i32.add (local.get $p) (local.get $n)))
            (local.set $need (i32.sub (i32.add (i32.shr_u (global.get $top) (i32.const 16)) (i32.const 1)) (memory.size)))
            (if (i32.gt_s (local.get $need) (i32.const 0))
                (then (if (i32.eq (memory.grow (local.get $need)) (i32.const -1)) (then (return (i32.const 0))))))
            (local.get $p))
        (func (export "render") (param $at i32) (param $w i32) (param $h i32) (param $c i32) (param $n i32) (result i32)
            (local $end i32)
            BODY
            (local.set $end (i32.add (local.get $at) (i32.mul (i32.const 16) (i32.mul (local.get $w) (local.get $h)))))
            (loop $l
                (f32.store (local.get $at) (f32.mul (f32.load (local.get $at)) (f32.load (local.get $c))))
                (local.set $at (i32.add (local.get $at) (i32.const 16)))
                (br_if $l (i32.lt_u (local.get $at) (local.get $end))))
            (i32.const 0)))"#;

    #[test]
    fn filters_run_and_cannot_harm() {
        let r = Raster {
            width: 300,
            height: 200,
            data: vec![[0.5, 0.25, 1.0, 1.0]; 60_000],
        };
        let good = wat::parse_str(MODULE.replace("BODY", "")).unwrap();
        let o = run(&good, &r, &[0.5], &()).unwrap();
        assert!(o.data.iter().all(|p| *p == [0.25, 0.25, 1.0, 1.0]));
        // An endless loop ends, by the stop button as well as by itself.
        let stuck = wat::parse_str(MODULE.replace("BODY", "(loop $f (br $f))")).unwrap();
        struct Stop;
        impl Watch for Stop {
            fn stopped(&self) -> bool {
                true
            }
        }
        assert_eq!(run(&stuck, &r, &[0.5], &Stop).unwrap_err(), "Stopped");
        let tiny = Raster {
            width: 1,
            height: 1,
            data: vec![[0.0; 4]],
        };
        assert!(run(&stuck, &tiny, &[0.5], &()).unwrap_err().contains("too long"));
        // Reaching outside its memory is an error, not a crash, and asking for host functions is refused.
        let wild = wat::parse_str(MODULE.replace("BODY", "(drop (i32.load (i32.const -8)))")).unwrap();
        assert!(run(&wild, &r, &[0.5], &()).is_err());
        let asks = wat::parse_str(r#"(module (import "env" "open" (func)) (memory (export "memory") 1))"#).unwrap();
        assert!(run(&asks, &r, &[], &()).is_err());
        assert!(run(b"not wasm", &r, &[], &()).is_err());
    }

    /// CI compiles the example first; see .github/workflows/ci.yml.
    #[test]
    #[ignore = "needs examples/plugin-fade/fade.wasm"]
    fn the_example_plugin_works() {
        let p = read(Path::new("../../examples/plugin-fade/plugin.json")).unwrap();
        let r = Raster {
            width: 500,
            height: 400,
            data: vec![[0.0, 1.0, 0.5, 0.7]; 200_000],
        };
        let o = p.run(&r, &[1.0], &()).unwrap();
        assert!((o.data[199_999][0] - 0.18).abs() < 1e-5 && (o.data[7][1] - 0.83).abs() < 1e-5 && o.data[7][3] == 0.7);
    }

    #[test]
    fn manifests_stay_in_their_folder() {
        let d = std::env::temp_dir().join(format!("yarumi-plugin-{}", std::process::id()));
        std::fs::create_dir_all(d.join("a")).unwrap();
        std::fs::create_dir_all(d.join("b")).unwrap();
        std::fs::write(d.join("a/x.wasm"), wat::parse_str(MODULE.replace("BODY", "")).unwrap()).unwrap();
        let m = |wasm: &str| {
            format!(
                r#"{{"api":1,"name":"Dim","wasm":"{wasm}","params":[{{"label":"By","min":0,"max":1,"default":0.5}}]}}"#
            )
        };
        std::fs::write(d.join("a/plugin.json"), m("x.wasm")).unwrap();
        std::fs::write(d.join("b/plugin.json"), m("../a/x.wasm")).unwrap();
        let (v, bad) = find(&d);
        assert_eq!((v.len(), bad.len()), (1, 1));
        let r = Raster {
            width: 2,
            height: 2,
            data: vec![[1.0; 4]; 4],
        };
        assert_eq!(v[0].run(&r, &[0.5], &()).unwrap().data[3], [0.5, 1.0, 1.0, 1.0]);
        std::fs::remove_dir_all(d).unwrap();
    }
}
