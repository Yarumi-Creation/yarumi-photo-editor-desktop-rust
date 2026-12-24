//! What users can add to the program: filters as WebAssembly ([`plugin`]) and local AI models as ONNX ([`model`]).
//! Neither can reach files or the network, and nothing is ever downloaded or uploaded.

pub mod model;
pub mod plugin;

/// Progress and cancelling of a long run.
pub trait Watch: Sync {
    fn stopped(&self) -> bool;
    fn step(&self, _part: f32) {}
}
impl Watch for () {
    fn stopped(&self) -> bool {
        false
    }
}

/// Folders below `dir` that hold `file`, in order of name.
fn find(dir: &std::path::Path, file: &str) -> Vec<std::path::PathBuf> {
    let mut v: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path().join(file))
        .filter(|p| p.is_file())
        .collect();
    v.sort();
    v
}

/// Files named in a manifest stay inside its folder.
fn beside(manifest: &std::path::Path, name: &str) -> Result<std::path::PathBuf, String> {
    let plain =
        std::path::Path::new(name).components().count() == 1 && !name.contains(['/', '\\', ':']) && name != "..";
    if !plain {
        return Err(format!("{name} is not a plain file name"));
    }
    Ok(manifest.with_file_name(name))
}
