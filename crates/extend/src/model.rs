//! Neural networks the user has put on this computer, run on the processor. The program ships none.
//!
//! Each model is a folder with `model.json` and an ONNX file taking and giving `1 × channels × height × width`.

use crate::Watch;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use tract_onnx::prelude::*;
use yarumi_document::Raster;
use yarumi_document::transform::resize;

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Task {
    /// The whole picture in, one channel of "how much this belongs to the subject" out: becomes the selection.
    Select,
    /// A picture in, a picture out, tile by tile: denoising, sharpening, enlarging.
    Image,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Model {
    pub name: String,
    pub task: Task,
    pub file: String,
    /// Width and height of the network's input.
    pub size: [usize; 2],
    /// Subtracted and divided by, per channel, after scaling to 0..1.
    #[serde(default)]
    pub mean: [f32; 3],
    #[serde(default = "ones")]
    pub std: [f32; 3],
    /// Input and output numbers run to this instead of 1.
    #[serde(default = "one")]
    pub range: f32,
    /// How much larger the output is than the input.
    #[serde(default = "scale")]
    pub scale: usize,
    /// The output still needs the logistic function.
    #[serde(default)]
    pub sigmoid: bool,
    /// Stretch the output to 0..1 by its smallest and largest value.
    #[serde(default)]
    pub normalize: bool,
    /// Which output to use when there are several.
    #[serde(default)]
    pub output: usize,
    #[serde(default)]
    pub license: String,
    #[serde(default)]
    pub source: String,
    #[serde(skip)]
    pub manifest: PathBuf,
}
fn ones() -> [f32; 3] {
    [1.0; 3]
}
fn one() -> f32 {
    1.0
}
fn scale() -> usize {
    1
}

pub enum Outcome {
    /// Same size as the picture, 0..1.
    Selection(Vec<f32>),
    Picture(Raster),
}

pub fn find(dir: &Path) -> (Vec<Model>, Vec<String>) {
    let (mut v, mut bad) = (Vec::new(), Vec::new());
    for f in crate::find(dir, "model.json") {
        match read(&f) {
            Ok(p) => v.push(p),
            Err(e) => bad.push(format!("{}: {e}", f.display())),
        }
    }
    (v, bad)
}

pub fn read(manifest: &Path) -> Result<Model, String> {
    let t = std::fs::read_to_string(manifest).map_err(|e| e.to_string())?;
    let mut m: Model = serde_json::from_str(&t).map_err(|e| e.to_string())?;
    if !m.size.iter().all(|s| (16..=4096).contains(s)) || !(1..=8).contains(&m.scale) {
        return Err("size must be 16 to 4096 and scale 1 to 8".into());
    }
    if m.std.contains(&0.0) || m.range <= 0.0 {
        return Err("std and range must not be zero".into());
    }
    if !crate::beside(manifest, &m.file)?.is_file() {
        return Err(format!("{} is missing", m.file));
    }
    m.manifest = manifest.to_path_buf();
    Ok(m)
}

type Plan = std::sync::Arc<TypedRunnableModel>;

impl Model {
    fn load(&self) -> TractResult<Plan> {
        let path = self.manifest.with_file_name(&self.file);
        let [w, h] = self.size;
        tract_onnx::onnx()
            .model_for_path(path)?
            .with_input_fact(0, f32::fact([1, 3, h, w]).into())?
            .into_optimized()?
            .into_runnable()
    }

    /// One pass; returns channels and their values, plane by plane.
    fn pass(&self, plan: &Plan, r: &Raster) -> Result<(usize, Vec<f32>), String> {
        let n = r.data.len();
        let mut v = vec![0.0f32; n * 3];
        for (i, p) in r.data.iter().enumerate() {
            for c in 0..3 {
                v[c * n + i] = (p[c].clamp(0.0, 1.0) * self.range - self.mean[c]) / self.std[c];
            }
        }
        let run = || -> TractResult<(Vec<usize>, Vec<f32>)> {
            let t = Tensor::from_shape(&[1, 3, r.height as usize, r.width as usize], &v)?;
            let out = plan.run(tvec!(t.into()))?;
            let o = out
                .get(self.output)
                .ok_or_else(|| TractError::msg(format!("it has no output {}", self.output)))?;
            let o = o.cast_to::<f32>()?;
            let a = o.to_plain_array_view::<f32>()?;
            Ok((a.shape().to_vec(), a.iter().copied().collect()))
        };
        let (shape, mut out) = run().map_err(|e| format!("{}: {e:#}", self.name))?;
        let want = n * self.scale * self.scale;
        let hw = [r.height as usize * self.scale, r.width as usize * self.scale];
        if out.len() % want != 0 || !shape.ends_with(&hw) {
            return Err(format!(
                "{} gave an output of {shape:?}, which does not fit its model.json",
                self.name
            ));
        }
        if self.sigmoid {
            out.iter_mut().for_each(|v| *v = 1.0 / (1.0 + (-*v).exp()));
        }
        if self.normalize {
            let (a, b) = out
                .iter()
                .fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(*v), b.max(*v)));
            out.iter_mut().for_each(|v| *v = (*v - a) / (b - a).max(1e-6));
        }
        Ok((out.len() / want, out))
    }

    /// Run on a picture in sRGB numbers.
    pub fn run(&self, r: &Raster, w: &dyn Watch) -> Result<Outcome, String> {
        let plan = self
            .load()
            .map_err(|e| format!("{} could not be loaded: {e:#}", self.name))?;
        w.step(0.1);
        let [mw, mh] = self.size.map(|v| v as u32);
        if self.task == Task::Select {
            // Averaged down with transparent parts as black, as such networks are trained on whole pictures.
            let mut small = resize(r, mw, mh);
            small
                .data
                .iter_mut()
                .for_each(|p| *p = [p[0] * p[3], p[1] * p[3], p[2] * p[3], 1.0]);
            let (_, v) = self.pass(&plan, &small)?;
            let s = self.scale as u32;
            let data = v[..(mw * mh * s * s) as usize]
                .iter()
                .map(|v| [v.clamp(0.0, 1.0), 0.0, 0.0, 1.0])
                .collect();
            let m = resize(
                &Raster {
                    width: mw * s,
                    height: mh * s,
                    data,
                },
                r.width,
                r.height,
            );
            return Ok(Outcome::Selection(
                m.data.iter().map(|p| p[0].clamp(0.0, 1.0)).collect(),
            ));
        }
        // Tiles overlap and only their middles are kept, so seams do not show.
        let pad = (mw.min(mh) / 8) as i32;
        let (sx, sy) = (mw as i32 - 2 * pad, mh as i32 - 2 * pad);
        let s = self.scale as i32;
        let mut out = Raster::new(r.width * s as u32, r.height * s as u32);
        let alpha = (r.data.iter().any(|p| p[3] < 1.0)).then(|| resize(r, out.width, out.height));
        let tiles: Vec<(i32, i32)> = (0..r.height as i32)
            .step_by(sy as usize)
            .flat_map(|y| (0..r.width as i32).step_by(sx as usize).map(move |x| (x, y)))
            .collect();
        for (i, (x, y)) in tiles.iter().enumerate() {
            if w.stopped() {
                return Err("Stopped".into());
            }
            let mut t = Raster::new(mw, mh);
            for (j, p) in t.data.iter_mut().enumerate() {
                *p = r.clamped(x - pad + (j as u32 % mw) as i32, y - pad + (j as u32 / mw) as i32);
            }
            let (ch, v) = self.pass(&plan, &t)?;
            if ch != 1 && ch != 3 {
                return Err(format!("{} gives {ch} channels; a picture has 1 or 3", self.name));
            }
            let (tw, n) = (mw as i32 * s, (mw * mh) as usize * (s * s) as usize);
            for oy in 0..(sy * s).min(out.height as i32 - y * s) {
                for ox in 0..(sx * s).min(out.width as i32 - x * s) {
                    let from = ((oy + pad * s) * tw + ox + pad * s) as usize;
                    let to = ((y * s + oy) * out.width as i32 + x * s + ox) as usize;
                    let c = |c: usize| (v[(c % ch) * n + from] / self.range).clamp(0.0, 1.0);
                    let a = alpha.as_ref().map_or(1.0, |a| a.data[to][3]);
                    out.data[to] = [c(0), c(1), c(2), a];
                }
            }
            w.step(0.1 + 0.9 * (i + 1) as f32 / tiles.len() as f32);
        }
        Ok(Outcome::Picture(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An ONNX file with one operator, written by hand in the protobuf wire format.
    fn onnx(op: &str, constant: Option<f32>) -> Vec<u8> {
        fn field(n: u8, data: &[u8]) -> Vec<u8> {
            let mut v = vec![n << 3 | 2];
            let mut l = data.len();
            while l > 127 {
                v.push(l as u8 | 128);
                l >>= 7;
            }
            v.push(l as u8);
            v.extend(data);
            v
        }
        let int = |n: u8, x: u8| vec![n << 3, x];
        let value = |name: &str| {
            let dims: Vec<u8> = [1u8, 3, 16, 16].iter().flat_map(|d| field(1, &int(1, *d))).collect();
            let tensor = [int(1, 1), field(2, &dims)].concat();
            [field(1, name.as_bytes()), field(2, &field(1, &tensor))].concat()
        };
        let mut node = field(1, b"x");
        if constant.is_some() {
            node.extend(field(1, b"k"));
        }
        node.extend([field(2, b"y"), field(4, op.as_bytes())].concat());
        let mut graph = [field(1, &node), field(2, b"g")].concat();
        if let Some(k) = constant {
            graph.extend(field(
                5,
                &[int(2, 1), field(8, b"k"), field(9, &k.to_le_bytes())].concat(),
            ));
        }
        graph.extend([field(11, &value("x")), field(12, &value("y"))].concat());
        [
            int(1, 8),
            field(7, &graph),
            field(8, &[field(1, b""), int(2, 13)].concat()),
        ]
        .concat()
    }

    #[test]
    fn a_small_network_runs_on_pictures_of_any_size() {
        let d = std::env::temp_dir().join(format!("yarumi-model-{}", std::process::id()));
        for (dir, op, k, extra) in [
            ("half", "Mul", Some(0.5), r#""task":"image""#),
            ("mask", "Identity", None, r#""task":"select""#),
            ("lost", "Identity", None, r#""task":"image","scale":2"#),
        ] {
            std::fs::create_dir_all(d.join(dir)).unwrap();
            std::fs::write(d.join(dir).join("n.onnx"), onnx(op, k)).unwrap();
            std::fs::write(
                d.join(dir).join("model.json"),
                format!(r#"{{"name":"{dir}","file":"n.onnx","size":[16,16],{extra}}}"#),
            )
            .unwrap();
        }
        let (v, bad) = find(&d);
        assert_eq!((v.len(), bad), (3, vec![]));
        let data = (0..50 * 37).map(|i| [(i % 50) as f32 / 50.0, 0.5, 1.0, 1.0]).collect();
        let r = Raster {
            width: 50,
            height: 37,
            data,
        };
        let by = |n: &str| v.iter().find(|m| m.name == n).unwrap().run(&r, &());
        let Ok(Outcome::Picture(p)) = by("half") else {
            panic!("no picture")
        };
        assert!(
            p.data
                .iter()
                .zip(&r.data)
                .all(|(a, b)| (a[0] - b[0] / 2.0).abs() < 1e-6 && (a[2] - 0.5).abs() < 1e-6)
        );
        let Ok(Outcome::Selection(m)) = by("mask") else {
            panic!("no selection")
        };
        assert_eq!(m.len(), r.data.len());
        assert!(m[2] < 0.1 && m[47] > 0.8);
        // A manifest that does not match its network is reported.
        assert!(by("lost").is_err_and(|e| e.contains("model.json")));
        std::fs::remove_dir_all(d).unwrap();
    }
}
