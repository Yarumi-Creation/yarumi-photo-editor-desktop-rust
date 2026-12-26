//! Plugins as WebAssembly modules. They get no imports, so they cannot see files, the network or the clock.
//!
//! All export `memory` and `alloc(bytes) -> address`. Filters export `render(pixels, width, height, params, count) ->
//! i32`: pixels are RGBA `f32` with straight alpha, row by row, changed in place; 0 means success. The others export
//! `convert(data, length, params, count) -> i64`: the address of what they made in the upper half and its length in the
//! lower one; 0 means failure.

use crate::Watch;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use wasmi::{
    Config, Engine, Instance, Linker, Memory, Module, Store, StoreLimits, StoreLimitsBuilder, TypedFunc,
    TypedResumableCall, WasmParams, WasmResults,
};
use yarumi_document::Raster;

/// The newest interface. 1 had filters only.
pub const API: u32 = 2;
/// Results larger than this are refused.
const MOST: usize = 512 << 20;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Does {
    /// Changes pixels.
    #[default]
    Filter,
    /// Gets objects as SVG and gives others in their place.
    Objects,
    /// Makes an SVG out of nothing but its controls; it is given an empty one of the canvas's size.
    Shapes,
    /// Turns a file of another format into SVG.
    Import,
    /// Turns SVG into a file of another format.
    Export,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Plugin {
    pub api: u32,
    #[serde(default)]
    pub kind: Does,
    /// Of the files it reads or writes, without the dot.
    #[serde(default)]
    pub extension: String,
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
    if !(1..=API).contains(&p.api) {
        return Err(format!("made for plugin interface {}, this program has {API}", p.api));
    }
    if p.api == 1 && p.kind != Does::Filter {
        return Err("kinds other than filters need \"api\": 2".into());
    }
    let plain = (1..=12).contains(&p.extension.len()) && p.extension.bytes().all(|b| b.is_ascii_alphanumeric());
    if matches!(p.kind, Does::Import | Does::Export) && !plain {
        return Err("the extension of its files is missing or has other characters than letters and digits".into());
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
    fn code(&self) -> Result<Vec<u8>, String> {
        std::fs::read(crate::beside(&self.manifest, &self.wasm)?).map_err(|e| format!("{}: {e}", self.wasm))
    }
    pub fn run(&self, r: &Raster, params: &[f32], w: &dyn Watch) -> Result<Raster, String> {
        run(&self.code()?, r, params, w)
    }
    pub fn convert(&self, data: &[u8], params: &[f32], w: &dyn Watch) -> Result<Vec<u8>, String> {
        convert(&self.code()?, data, params, w)
    }
}

fn err(e: wasmi::Error) -> String {
    format!("The plugin failed: {e}")
}
fn outside(e: wasmi::errors::MemoryError) -> String {
    format!("The plugin gave an address outside its memory: {e}")
}

/// A module in memory, for one run.
struct Running {
    store: Store<StoreLimits>,
    instance: Instance,
    memory: Memory,
    alloc: TypedFunc<i32, i32>,
}
impl Running {
    /// `bytes` is what it will be given.
    fn new(code: &[u8], bytes: usize) -> Result<Self, String> {
        let mut config = Config::default();
        config.consume_fuel(true);
        let engine = Engine::new(&config);
        let module = Module::new(&engine, code).map_err(err)?;
        // Room for what it gets, one copy to work from, and as much again for tables.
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
        let alloc = instance.get_typed_func(&store, "alloc").map_err(err)?;
        Ok(Self {
            store,
            instance,
            memory,
            alloc,
        })
    }
    fn reserve(&mut self, n: usize) -> Result<i32, String> {
        let n = i32::try_from(n).map_err(|_| "This is too large for a plugin")?;
        match self.alloc.call(&mut self.store, n).map_err(err)? {
            0 => Err("The plugin has no room for something this large".into()),
            p => Ok(p),
        }
    }
    fn write(&mut self, at: usize, data: &[u8]) -> Result<(), String> {
        self.memory.write(&mut self.store, at, data).map_err(outside)
    }
    fn controls(&mut self, params: &[f32]) -> Result<i32, String> {
        let at = self.reserve((params.len() * 4).max(4))?;
        let raw: Vec<u8> = params.iter().flat_map(|v| v.to_le_bytes()).collect();
        self.write(at as u32 as usize, &raw)?;
        Ok(at)
    }
    /// Run an exported function in slices, so that it can be stopped, and no longer than `left`.
    fn call<P: WasmParams, R: WasmResults>(
        &mut self,
        name: &str,
        args: P,
        mut left: u64,
        w: &dyn Watch,
    ) -> Result<R, String> {
        let f = self.instance.get_typed_func::<P, R>(&self.store, name).map_err(err)?;
        let mut call = f.call_resumable(&mut self.store, args).map_err(err)?;
        loop {
            call = match call {
                TypedResumableCall::Finished(v) => return Ok(v),
                TypedResumableCall::HostTrap(_) => return Err("The plugin stopped".into()),
                TypedResumableCall::OutOfFuel(c) => {
                    if w.stopped() {
                        return Err("Stopped".into());
                    }
                    let more = SLICE.max(c.required_fuel());
                    left = left
                        .checked_sub(more)
                        .ok_or("The plugin took far too long and was stopped")?;
                    self.store.set_fuel(more).map_err(err)?;
                    c.resume(&mut self.store).map_err(err)?
                }
            };
        }
    }
}

/// Hand over text or a file and get back what the module made of it.
pub fn convert(code: &[u8], data: &[u8], params: &[f32], w: &dyn Watch) -> Result<Vec<u8>, String> {
    let mut m = Running::new(code, data.len())?;
    let at = m.reserve(data.len().max(1))?;
    m.write(at as u32 as usize, data)?;
    let controls = m.controls(params)?;
    let left = (data.len() as u64).saturating_mul(PER_PIXEL).max(SLICE * 200);
    let args = (at, data.len() as i32, controls, params.len() as i32);
    let made: i64 = m.call("convert", args, left, w)?;
    if made == 0 {
        return Err("The plugin could not do this".into());
    }
    let (from, n) = ((made as u64 >> 32) as usize, made as u32 as usize);
    if n > MOST {
        return Err("The plugin made more than 512 MB".into());
    }
    // Looked up first: the length is only the module's word.
    let all = m.memory.data(&m.store);
    let got = from.checked_add(n).and_then(|end| all.get(from..end));
    Ok(got.ok_or("The plugin gave an address outside its memory")?.to_vec())
}

pub fn run(code: &[u8], r: &Raster, params: &[f32], w: &dyn Watch) -> Result<Raster, String> {
    let bytes = r.data.len() * 16;
    let mut m = Running::new(code, bytes)?;
    let at = m.reserve(bytes)?;
    let controls = m.controls(params)?;
    let row = r.width as usize;
    let mut line = Vec::with_capacity(row * 16);
    for (y, px) in r.data.chunks_exact(row).enumerate() {
        line.clear();
        line.extend(px.iter().flatten().flat_map(|v| v.to_le_bytes()));
        m.write(at as u32 as usize + y * row * 16, &line)?;
    }
    let left = (r.data.len() as u64).saturating_mul(PER_PIXEL).max(SLICE * 20);
    let args = (at, r.width as i32, r.height as i32, controls, params.len() as i32);
    let code: i32 = m.call("render", args, left, w)?;
    if code != 0 {
        return Err(format!("The plugin reported error {code}"));
    }
    let mut out = Raster::new(r.width, r.height);
    line.resize(row * 16, 0);
    for (y, px) in out.data.chunks_exact_mut(row).enumerate() {
        m.memory
            .read(&m.store, at as u32 as usize + y * row * 16, &mut line)
            .map_err(outside)?;
        for (p, b) in px.iter_mut().flatten().zip(line.as_chunks::<4>().0) {
            let v = f32::from_le_bytes(*b);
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

    #[test]
    fn text_goes_in_and_out() {
        let module = |body: &str| {
            let end = r#"(i32.const 0)))"#;
            let more = format!(
                r#"(i32.const 0))
                (func (export "convert") (param $at i32) (param $n i32) (param $c i32) (param $k i32) (result i64)
                    {body}))"#
            );
            let t = MODULE.replace("BODY", "");
            wat::parse_str(t.strip_suffix(end).unwrap().to_owned() + &more).unwrap()
        };
        // Everything but the first byte.
        let good = module(
            "(i64.or (i64.shl (i64.extend_i32_u (i32.add (local.get $at) (i32.const 1))) (i64.const 32)) (i64.extend_i32_u (i32.sub (local.get $n) (i32.const 1))))",
        );
        assert_eq!(convert(&good, b"<svg/>", &[1.0], &()).unwrap(), b"svg/>");
        for (bad, why) in [
            ("(i64.const 0)", "could not"),
            ("(i64.const 0x10_ffff_0000)", "more than"),
            ("(i64.const 0x7fff_ffff_0000_0100)", "outside"),
            ("(i64.const -1)", "more than"),
        ] {
            let e = convert(&module(bad), b"x", &[], &()).unwrap_err();
            assert!(e.contains(why), "{bad}: {e}");
        }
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
    #[ignore = "needs examples/plugin-echo/echo.wasm"]
    fn the_example_for_objects_works() {
        let p = read(Path::new("../../examples/plugin-echo/plugin.json")).unwrap();
        assert_eq!(p.kind, Does::Objects);
        let svg = b"<svg xmlns='http://www.w3.org/2000/svg'><path d='M0 0h9'/></svg>";
        let o = String::from_utf8(p.convert(svg, &[3.0, 5.0, 0.0], &()).unwrap()).unwrap();
        assert_eq!(
            (o.matches("<path").count(), o.matches("translate(15 0)").count()),
            (4, 1)
        );
        assert!(p.convert(b"no drawing", &[3.0, 5.0, 0.0], &()).is_err());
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
        // Other kinds need the newer interface, and files an extension.
        let other =
            |api: u32, kind: &str| m("x.wasm").replace(r#""api":1,"#, &format!(r#""api":{api},"kind":"{kind}","#));
        for (i, t) in [other(1, "objects"), other(2, "import"), other(3, "filter")]
            .iter()
            .enumerate()
        {
            let own = d.join(format!("c{i}"));
            std::fs::create_dir_all(&own).unwrap();
            std::fs::copy(d.join("a/x.wasm"), own.join("x.wasm")).unwrap();
            std::fs::write(own.join("plugin.json"), t).unwrap();
        }
        let (v, bad) = find(&d);
        assert_eq!((v.len(), bad.len()), (1, 4));
        let r = Raster {
            width: 2,
            height: 2,
            data: vec![[1.0; 4]; 4],
        };
        assert_eq!(v[0].run(&r, &[0.5], &()).unwrap().data[3], [0.5, 1.0, 1.0, 1.0]);
        std::fs::remove_dir_all(d).unwrap();
    }
}
