//! Mixing colours the way paint mixes: by absorption and scattering (Kubelka–Munk) over a coarse spectrum, so blue and
//! yellow give green. The spectra are smooth stand-ins built here from the RGB values, not measurements of real paint.

use crate::edit::{linear_to_srgb, srgb_to_linear};
use std::sync::OnceLock;

const BANDS: usize = 12;
type Spectrum = [f32; BANDS];

struct Tables {
    /// Reflectance of pure red, green and blue. They add up to white in every band.
    basis: [Spectrum; 3],
    /// From a reflectance back to linear RGB; exactly undoes `basis`.
    back: [Spectrum; 3],
}

fn tables() -> &'static Tables {
    static T: OnceLock<Tables> = OnceLock::new();
    T.get_or_init(|| {
        let nm = |i: usize| 400.0 + 300.0 * (i as f64 + 0.5) / BANDS as f64;
        let step = |x: f64| 1.0 / (1.0 + (-x).exp());
        let mut basis = [[0.0f64; BANDS]; 3];
        for i in 0..BANDS {
            let red = step((nm(i) - 588.0) / 9.0);
            let blue = step((497.0 - nm(i)) / 15.0);
            basis[0][i] = red;
            basis[2][i] = blue;
            basis[1][i] = 1.0 - red - blue;
        }
        // Colour matching functions as sums of Gaussian lobes (Wyman, Sloan and Shirley 2013).
        let lobe = |x: f64, m: f64, a: f64, b: f64| {
            let t = (x - m) * if x < m { a } else { b };
            (-0.5 * t * t).exp()
        };
        let xyz = |l: f64| {
            [
                0.362 * lobe(l, 442.0, 0.0624, 0.0374) + 1.056 * lobe(l, 599.8, 0.0264, 0.0323)
                    - 0.065 * lobe(l, 501.1, 0.0490, 0.0382),
                0.821 * lobe(l, 568.8, 0.0213, 0.0247) + 0.286 * lobe(l, 530.9, 0.0613, 0.0322),
                1.217 * lobe(l, 437.0, 0.0845, 0.0278) + 0.681 * lobe(l, 459.0, 0.0385, 0.0725),
            ]
        };
        // XYZ of each basis spectrum, then the inverse of that matrix applied to the matching functions.
        let mut m = [[0.0f64; 3]; 3];
        for i in 0..BANDS {
            let c = xyz(nm(i));
            for (r, row) in m.iter_mut().enumerate() {
                for (k, v) in row.iter_mut().enumerate() {
                    *v += c[r] * basis[k][i];
                }
            }
        }
        let minor = |a: usize, b: usize, c: usize, d: usize| m[a][c] * m[b][d] - m[a][d] * m[b][c];
        let det = m[0][0] * minor(1, 2, 1, 2) - m[0][1] * minor(1, 2, 0, 2) + m[0][2] * minor(1, 2, 0, 1);
        let inv = [
            [minor(1, 2, 1, 2), -minor(0, 2, 1, 2), minor(0, 1, 1, 2)],
            [-minor(1, 2, 0, 2), minor(0, 2, 0, 2), -minor(0, 1, 0, 2)],
            [minor(1, 2, 0, 1), -minor(0, 2, 0, 1), minor(0, 1, 0, 1)],
        ];
        Tables {
            basis: basis.map(|s| s.map(|v| v as f32)),
            back: std::array::from_fn(|r| {
                std::array::from_fn(|i| {
                    let c = xyz(nm(i));
                    ((0..3).map(|k| inv[r][k] * c[k]).sum::<f64>() / det) as f32
                })
            }),
        }
    })
}

/// Absorption over scattering in each band.
#[inline]
fn paint(t: &Tables, c: [f32; 3]) -> Spectrum {
    std::array::from_fn(|i| {
        let r = c[0] * t.basis[0][i] + c[1] * t.basis[1][i] + c[2] * t.basis[2][i];
        // Real paint is never perfectly black or white; this also keeps one black speck from swallowing everything.
        let r = 0.012 + 0.976 * r.clamp(0.0, 1.0);
        (1.0 - r) * (1.0 - r) / (2.0 * r)
    })
}
#[inline]
fn seen(t: &Tables, ks: &Spectrum) -> [f32; 3] {
    let mut out = [0.0f32; 3];
    for i in 0..BANDS {
        let k = ks[i];
        let r = ((1.0 + k - (k * k + 2.0 * k).sqrt()) - 0.012) / 0.976;
        for (o, b) in out.iter_mut().zip(&t.back) {
            *o += r * b[i];
        }
    }
    out.map(|v| v.clamp(0.0, 1.0))
}

/// `t` parts of `b` in `a`. `linear` says the values are linear light, as in 32-bit documents.
pub fn mix(a: [f32; 3], b: [f32; 3], t: f32, linear: bool) -> [f32; 3] {
    if t <= 0.0 || a == b {
        return a;
    }
    if t >= 1.0 {
        return b;
    }
    let lin = |c: [f32; 3]| if linear { c } else { c.map(srgb_to_linear) };
    // Light brighter than white has no pigment.
    if a.iter().chain(&b).any(|v| *v > 1.0) {
        return std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t);
    }
    let tab = tables();
    let (ka, kb) = (paint(tab, lin(a)), paint(tab, lin(b)));
    let ks = std::array::from_fn(|i| ka[i] + (kb[i] - ka[i]) * t);
    let c = seen(tab, &ks);
    if linear { c } else { c.map(linear_to_srgb) }
}

/// A see-through coat of `top`, `density` thick, over `under`: watercolour and glazes, which only ever darken paper.
pub fn glaze(under: [f32; 3], top: [f32; 3], density: f32, linear: bool) -> [f32; 3] {
    if density <= 0.0 {
        return under;
    }
    let lin = |c: [f32; 3]| if linear { c } else { c.map(srgb_to_linear) };
    let tab = tables();
    let (u, p) = (lin(under), lin(top));
    let mut out = [0.0f32; 3];
    for i in 0..BANDS {
        let at = |c: [f32; 3]| c[0] * tab.basis[0][i] + c[1] * tab.basis[1][i] + c[2] * tab.basis[2][i];
        // Light passes the coat, meets what is below and passes the coat again.
        let r = at(u) * at(p).clamp(0.003, 1.0).powf(density);
        for (o, b) in out.iter_mut().zip(&tab.back) {
            *o += r * b[i];
        }
    }
    let out = out.map(|v| if linear { v.max(0.0) } else { v.clamp(0.0, 1.0) });
    if linear { out } else { out.map(linear_to_srgb) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blue_and_yellow_make_green_and_nothing_drifts() {
        let (blue, yellow) = ([0.05, 0.2, 0.75], [1.0, 0.86, 0.05]);
        let g = mix(blue, yellow, 0.5, false);
        assert!(g[1] > g[0] * 1.25 && g[1] > g[2] * 1.25, "{g:?}");
        // Mixing a colour with itself, or nothing of another, changes nothing.
        for c in [blue, yellow, [0.5; 3], [0.0; 3], [1.0; 3], [0.9, 0.1, 0.3]] {
            let almost = mix(c, [c[0], c[1], (c[2] + 1e-6).min(1.0)], 0.5, false);
            for i in 0..3 {
                assert!((almost[i] - c[i]).abs() < 0.003, "{c:?} became {almost:?}");
            }
            assert_eq!(mix(c, blue, 0.0, false), c);
        }
        // White with a little red is a pink, not a grey.
        let p = mix([1.0; 3], [0.8, 0.05, 0.1], 0.2, false);
        assert!(p[0] > 0.85 && p[1] < p[0] - 0.15, "{p:?}");
    }

    #[test]
    fn a_glaze_only_darkens() {
        let g = glaze([1.0; 3], [0.2, 0.4, 0.9], 0.6, false);
        assert!(g[2] > g[0] && g.iter().all(|v| *v <= 1.0), "{g:?}");
        let two = glaze(g, [1.0, 0.85, 0.1], 0.6, false);
        assert!((0..3).all(|i| two[i] <= g[i] + 1e-3), "{two:?}");
        assert!(
            two[1] >= two[0] && two[1] >= two[2],
            "a yellow glaze over blue is green: {two:?}"
        );
        assert_eq!(glaze([0.3, 0.2, 0.1], [0.0; 3], 0.0, false), [0.3, 0.2, 0.1]);
    }
}
