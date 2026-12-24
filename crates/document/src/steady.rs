//! Pointer samples and the filters that calm them.

use crate::brush::Steady;

/// One report from mouse, pen or finger, in canvas coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Sample {
    pub x: f32,
    pub y: f32,
    /// 1 for devices that do not report it.
    pub pressure: f32,
    /// 0 upright, 1 lying flat.
    pub tilt: f32,
    /// Degrees, where the pen leans to.
    pub tilt_direction: f32,
    /// Degrees around the pen's own axis.
    pub rotation: f32,
    /// Seconds from any fixed moment.
    pub time: f64,
    /// A turn that must stay sharp.
    pub corner: bool,
}

fn turn(a: f32, b: f32, t: f32) -> f32 {
    a + ((b - a + 180.0).rem_euclid(360.0) - 180.0) * t
}

impl Sample {
    pub fn lerp(&self, o: &Self, t: f32) -> Self {
        let f = |a: f32, b: f32| a + (b - a) * t;
        Self {
            x: f(self.x, o.x),
            y: f(self.y, o.y),
            pressure: f(self.pressure, o.pressure),
            tilt: f(self.tilt, o.tilt),
            tilt_direction: turn(self.tilt_direction, o.tilt_direction, t),
            rotation: turn(self.rotation, o.rotation, t),
            time: self.time + (o.time - self.time) * t as f64,
            corner: false,
        }
    }
    pub fn far(&self, o: &Self) -> f32 {
        (o.x - self.x).hypot(o.y - self.y)
    }
}

pub struct Steadier {
    kind: Steady,
    strength: f32,
    corners: bool,
    /// Canvas pixels per screen pixel: the hand shakes on the screen, whatever the zoom.
    unit: f32,
    raw: Vec<Sample>,
    now: Option<Sample>,
    velocity: (f32, f32),
    /// Where in `raw` the current run between corners began.
    from: usize,
}

impl Steadier {
    pub fn new(kind: Steady, strength: f32, corners: bool, unit: f32) -> Self {
        Self {
            kind,
            strength: strength.clamp(0.0, 1.0),
            corners,
            unit: unit.max(0.01),
            raw: Vec::new(),
            now: None,
            velocity: (0.0, 0.0),
            from: 0,
        }
    }

    /// The last place where the hand turned sharply, once it has gone on far enough to be sure.
    fn corner(&self) -> Option<usize> {
        let leg = 7.0 * self.unit;
        let last = self.raw.last()?;
        let i = (self.from + 1..self.raw.len())
            .rev()
            .find(|i| self.raw[*i].far(last) >= leg)?;
        // The point furthest off the way between a leg before and a leg after is the tip of the turn.
        let a = (self.from..i)
            .rev()
            .find(|k| self.raw[*k].far(&self.raw[i]) >= leg * 1.5)?;
        let (p, q) = (self.raw[a], *last);
        let len = p.far(&q).max(1e-3);
        let off = |s: &Sample| {
            if len < leg * 0.5 {
                p.far(s)
            } else {
                ((s.x - p.x) * (q.y - p.y) - (s.y - p.y) * (q.x - p.x)).abs() / len
            }
        };
        let k = (a + 1..self.raw.len() - 1).max_by(|i, j| off(&self.raw[*i]).total_cmp(&off(&self.raw[*j])))?;
        let c = self.raw[k];
        let (u, v) = ((c.x - p.x, c.y - p.y), (q.x - c.x, q.y - c.y));
        let (lu, lv) = (u.0.hypot(u.1), v.0.hypot(v.1));
        let cos = (u.0 * v.0 + u.1 * v.1) / (lu * lv).max(1e-6);
        (lu >= leg * 0.8 && lv >= leg * 0.8 && cos < 0.5).then_some(k)
    }

    pub fn push(&mut self, s: Sample, out: &mut Vec<Sample>) {
        self.raw.push(s);
        if self.strength <= 0.0 {
            out.push(s);
            return;
        }
        if self.corners
            && self.raw.len() > 3
            && let Some(k) = self.corner()
        {
            // Go to the corner itself, then start afresh from there.
            let c = self.raw[k];
            out.push(Sample { corner: true, ..c });
            (self.now, self.velocity, self.from) = (Some(c), (0.0, 0.0), k);
            for i in k + 1..self.raw.len() {
                let s = self.step(self.raw[i], i);
                out.extend(s);
            }
            return;
        }
        let i = self.raw.len() - 1;
        let s = self.step(s, i);
        out.extend(s);
    }

    fn step(&mut self, p: Sample, i: usize) -> Option<Sample> {
        let Some(s) = self.now else {
            self.now = Some(p);
            return Some(p);
        };
        let k = self.strength;
        // Sensors other than position and pressure pass unchanged: delaying them only makes the tip feel stuck.
        let put = |x: f32, y: f32, pressure: f32| Sample { x, y, pressure, ..p };
        let n = match self.kind {
            Steady::Basic | Steady::Bezier => {
                let k = 1.0 - if self.kind == Steady::Bezier { 0.3 } else { k * 0.93 };
                put(
                    s.x + (p.x - s.x) * k,
                    s.y + (p.y - s.y) * k,
                    s.pressure + (p.pressure - s.pressure) * k,
                )
            }
            Steady::Weighted => {
                // Everything nearby on the path counts, the nearest most.
                let sigma = (k * 45.0 * self.unit).max(1e-3);
                let (mut x, mut y, mut f, mut sum, mut gone) = (0.0, 0.0, 0.0, 0.0f32, 0.0);
                for j in (self.from..=i).rev() {
                    let q = self.raw[j];
                    if j < i {
                        gone += q.far(&self.raw[j + 1]);
                    }
                    let w = (-gone * gone / (2.0 * sigma * sigma)).exp();
                    if w < 0.01 {
                        break;
                    }
                    (x, y, f, sum) = (x + q.x * w, y + q.y * w, f + q.pressure * w, sum + w);
                }
                put(x / sum, y / sum, f / sum)
            }
            Steady::Dynamic => {
                // A weight on a spring, damped just enough not to swing.
                let stiff = 0.5 * (1.0 - k * 0.95).powi(2) + 0.004;
                let damp = 1.0 - (2.0 * stiff.sqrt()).min(0.98);
                self.velocity.0 = self.velocity.0 * damp + (p.x - s.x) * stiff;
                self.velocity.1 = self.velocity.1 * damp + (p.y - s.y) * stiff;
                let f = 1.0 - k * 0.8;
                put(
                    s.x + self.velocity.0,
                    s.y + self.velocity.1,
                    s.pressure + (p.pressure - s.pressure) * f,
                )
            }
            Steady::Predictive => {
                // Smooth position and speed together; the speed makes up for most of the delay.
                let a = 1.0 - k * 0.9;
                let guess = (s.x + self.velocity.0, s.y + self.velocity.1);
                let x = guess.0 + (p.x - guess.0) * a;
                let y = guess.1 + (p.y - guess.1) * a;
                let b = a * a / (2.0 - a);
                self.velocity.0 += (p.x - guess.0) * b;
                self.velocity.1 += (p.y - guess.1) * b;
                put(x, y, s.pressure + (p.pressure - s.pressure) * a)
            }
            Steady::Lazy => {
                // The brush hangs on a string and moves only when the string is taut.
                let rope = k * 80.0 * self.unit;
                let d = s.far(&p);
                if d <= rope {
                    return None;
                }
                let t = (d - rope) / d;
                put(
                    s.x + (p.x - s.x) * t,
                    s.y + (p.y - s.y) * t,
                    s.pressure + (p.pressure - s.pressure) * 0.4,
                )
            }
            Steady::Trailing => {
                let n = 1 + (k * 40.0) as usize;
                let run = &self.raw[self.from.max((i + 1).saturating_sub(n))..=i];
                // Until enough came in, the start of the run stands in for what is missing.
                let missing = (n - run.len()) as f32;
                let first = run[0];
                let sum = |f: fn(&Sample) -> f32| (run.iter().map(f).sum::<f32>() + f(&first) * missing) / n as f32;
                put(sum(|q| q.x), sum(|q| q.y), sum(|q| q.pressure))
            }
        };
        self.now = Some(n);
        Some(n)
    }

    /// The pointer was released: some filters still have a way to go.
    pub fn finish(&mut self, out: &mut Vec<Sample>) {
        let (Some(now), Some(last)) = (self.now, self.raw.last().copied()) else {
            return;
        };
        if self.strength > 0.0 && !matches!(self.kind, Steady::Lazy) && now.far(&last) > 0.1 {
            // Along what is left of the hand's own path, so catching up adds no straight line.
            let n = 12;
            for i in 1..=n {
                let t = i as f32 / n as f32;
                let near = self.raw[self.from..]
                    .iter()
                    .rev()
                    .find(|q| q.far(&last) >= now.far(&last) * (1.0 - t))
                    .copied()
                    .unwrap_or(last);
                let straight = now.lerp(&last, t);
                out.push(straight.lerp(&near.lerp(&last, t), 0.5));
            }
            out.push(last);
        }
    }

    /// The whole stroke again as fitted curves, for [`Steady::Bezier`].
    pub fn fitted(&self) -> Vec<Sample> {
        let tol = (self.strength * 9.0 * self.unit) as f64;
        let mut out: Vec<Sample> = Vec::new();
        let mut from = 0;
        let mut ends = Vec::new();
        if self.corners {
            let mut probe = Steadier::new(Steady::Basic, 1.0, true, self.unit);
            let mut k0 = 0;
            for s in &self.raw {
                probe.raw.push(*s);
                if probe.raw.len() > 3
                    && let Some(k) = probe.corner()
                    && k > k0
                {
                    ends.push(k);
                    (probe.from, k0) = (k, k);
                }
            }
        }
        ends.push(self.raw.len().saturating_sub(1));
        for (n, end) in ends.iter().enumerate() {
            let run = &self.raw[from..=*end];
            let pts: Vec<[f64; 2]> = run.iter().map(|s| [s.x as f64, s.y as f64]).collect();
            let curves = fit(&pts, tol.max(0.05));
            if curves.is_empty() {
                out.extend_from_slice(run);
            }
            let total: f32 = run.windows(2).map(|w| w[0].far(&w[1])).sum::<f32>().max(1e-3);
            let lens: Vec<f32> = curves.iter().map(length).collect();
            let all: f32 = lens.iter().sum::<f32>().max(1e-3);
            let (mut j, mut raw_len, mut gone) = (0, 0.0, 0.0);
            for (c, l) in curves.iter().zip(&lens) {
                let steps = (l / (3.0 * self.unit)).ceil().clamp(2.0, 400.0) as usize;
                for i in usize::from(!out.is_empty())..=steps {
                    let t = i as f64 / steps as f64;
                    let p = point(c, t);
                    // Pressure and the rest come from the same share of the way in the original.
                    let want = (gone + l * t as f32) / all * total;
                    while j + 2 < run.len() && raw_len + run[j].far(&run[j + 1]) < want {
                        raw_len += run[j].far(&run[j + 1]);
                        j += 1;
                    }
                    let b = run[(j + 1).min(run.len() - 1)];
                    let seg = run[j].far(&b).max(1e-3);
                    let s = run[j].lerp(&b, ((want - raw_len) / seg).clamp(0.0, 1.0));
                    out.push(Sample {
                        x: p[0] as f32,
                        y: p[1] as f32,
                        ..s
                    });
                }
                gone += l;
            }
            if n + 1 < ends.len()
                && let Some(l) = out.last_mut()
            {
                l.corner = true;
            }
            from = *end;
        }
        out
    }
}

type V = [f64; 2];
pub type Cubic = [V; 4];

fn point(c: &Cubic, t: f64) -> V {
    let u = 1.0 - t;
    let w = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
    std::array::from_fn(|k| (0..4).map(|i| w[i] * c[i][k]).sum())
}
fn length(c: &Cubic) -> f32 {
    let mut last = c[0];
    let mut sum = 0.0;
    for i in 1..=16 {
        let p = point(c, i as f64 / 16.0);
        sum += (p[0] - last[0]).hypot(p[1] - last[1]);
        last = p;
    }
    sum as f32
}

/// Cubic curves that stay within `tolerance` of the points (after Schneider, Graphics Gems 1990).
pub fn fit(points: &[V], tolerance: f64) -> Vec<Cubic> {
    let mut p: Vec<V> = Vec::with_capacity(points.len());
    for q in points {
        if p.last().is_none_or(|l| (l[0] - q[0]).hypot(l[1] - q[1]) > 1e-6) {
            p.push(*q);
        }
    }
    let mut out = Vec::new();
    if p.len() >= 2 {
        let n = p.len();
        // Directions at the ends from a few points, so the first tremble does not decide.
        let reach = 4.min(n - 1);
        run(
            &p,
            unit(sub(p[reach], p[0])),
            unit(sub(p[n - 1 - reach], p[n - 1])),
            tolerance,
            &mut out,
        );
    }
    out
}
fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1]]
}
fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn unit(a: V) -> V {
    let l = a[0].hypot(a[1]).max(1e-12);
    [a[0] / l, a[1] / l]
}
fn along(p: V, d: V, k: f64) -> V {
    [p[0] + d[0] * k, p[1] + d[1] * k]
}

fn run(p: &[V], t0: V, t1: V, tol: f64, out: &mut Vec<Cubic>) {
    let n = p.len();
    let (a, b) = (p[0], p[n - 1]);
    let chord = dot(sub(b, a), sub(b, a)).sqrt();
    if n == 2 {
        out.push([a, along(a, t0, chord / 3.0), along(b, t1, chord / 3.0), b]);
        return;
    }
    let mut u = vec![0.0; n];
    for i in 1..n {
        u[i] = u[i - 1] + dot(sub(p[i], p[i - 1]), sub(p[i], p[i - 1])).sqrt();
    }
    let all = u[n - 1];
    u.iter_mut().for_each(|v| *v /= all);
    let mut split = n / 2;
    for round in 0..5 {
        let c = curve(p, &u, t0, t1, chord);
        let mut worst = 0.0;
        for i in 1..n - 1 {
            let d = sub(point(&c, u[i]), p[i]);
            if dot(d, d) > worst {
                (worst, split) = (dot(d, d), i);
            }
        }
        if worst <= tol * tol {
            out.push(c);
            return;
        }
        // Far off: better parameters will not save it.
        if worst > 36.0 * tol * tol || round == 4 {
            break;
        }
        for i in 1..n - 1 {
            u[i] = closer(&c, p[i], u[i]);
        }
        if u.windows(2).any(|w| w[1] <= w[0]) {
            break;
        }
    }
    let split = split.clamp(1, n - 2);
    let (l, r) = (split.saturating_sub(2), (split + 2).min(n - 1));
    let mid = unit(sub(p[l], p[r]));
    run(&p[..=split], t0, mid, tol, out);
    run(&p[split..], [-mid[0], -mid[1]], t1, tol, out);
}

fn curve(p: &[V], u: &[f64], t0: V, t1: V, chord: f64) -> Cubic {
    let (a, b) = (p[0], p[p.len() - 1]);
    let (mut c00, mut c01, mut c11, mut x0, mut x1) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for (q, &t) in p.iter().zip(u) {
        let v = 1.0 - t;
        let (b0, b1, b2, b3) = (v * v * v, 3.0 * v * v * t, 3.0 * v * t * t, t * t * t);
        let (a0, a1) = ([t0[0] * b1, t0[1] * b1], [t1[0] * b2, t1[1] * b2]);
        c00 += dot(a0, a0);
        c01 += dot(a0, a1);
        c11 += dot(a1, a1);
        let rest = [
            q[0] - a[0] * (b0 + b1) - b[0] * (b2 + b3),
            q[1] - a[1] * (b0 + b1) - b[1] * (b2 + b3),
        ];
        x0 += dot(a0, rest);
        x1 += dot(a1, rest);
    }
    let det = c00 * c11 - c01 * c01;
    let (mut k0, mut k1) = ((x0 * c11 - x1 * c01) / det, (c00 * x1 - c01 * x0) / det);
    if det.abs() < 1e-12 || k0 < chord * 1e-3 || k1 < chord * 1e-3 || k0 > chord * 3.0 || k1 > chord * 3.0 {
        (k0, k1) = (chord / 3.0, chord / 3.0);
    }
    [a, along(a, t0, k0), along(b, t1, k1), b]
}

/// One Newton step towards the parameter of the nearest point.
fn closer(c: &Cubic, p: V, t: f64) -> f64 {
    let d1: [V; 3] = std::array::from_fn(|i| sub(c[i + 1], c[i]).map(|v| v * 3.0));
    let d2: [V; 2] = std::array::from_fn(|i| sub(d1[i + 1], d1[i]).map(|v| v * 2.0));
    let u = 1.0 - t;
    let v1: V = std::array::from_fn(|k| u * u * d1[0][k] + 2.0 * u * t * d1[1][k] + t * t * d1[2][k]);
    let v2: V = std::array::from_fn(|k| u * d2[0][k] + t * d2[1][k]);
    let off = sub(point(c, t), p);
    let den = dot(v1, v1) + dot(off, v2);
    if den.abs() < 1e-12 {
        t
    } else {
        (t - dot(off, v1) / den).clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f32, y: f32) -> Sample {
        Sample {
            x,
            y,
            pressure: 1.0,
            ..Default::default()
        }
    }
    fn shaky() -> Vec<Sample> {
        (0..120)
            .map(|i| {
                let x = i as f32 * 4.0;
                at(
                    x,
                    100.0 + (x / 60.0).sin() * 40.0 + (crate::brush::hash(i, 0, 1) - 0.5) * 6.0,
                )
            })
            .collect()
    }
    fn through(kind: Steady, strength: f32, corners: bool, pts: &[Sample]) -> Vec<Sample> {
        let mut s = Steadier::new(kind, strength, corners, 1.0);
        let mut out = Vec::new();
        pts.iter().for_each(|p| s.push(*p, &mut out));
        s.finish(&mut out);
        if kind == Steady::Bezier { s.fitted() } else { out }
    }
    /// Mean change of direction from step to step.
    fn wobble(v: &[Sample]) -> f32 {
        let v: Vec<Sample> = v.iter().fold(Vec::new(), |mut o: Vec<Sample>, p| {
            if o.last().is_none_or(|l| l.far(p) >= 6.0) {
                o.push(*p);
            }
            o
        });
        let d: Vec<f32> = v.windows(2).map(|w| (w[1].y - w[0].y).atan2(w[1].x - w[0].x)).collect();
        d.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f32>() / d.len() as f32
    }

    #[test]
    fn every_filter_calms_without_gaps_or_leaving_the_path() {
        let pts = shaky();
        let before = wobble(&pts);
        for kind in Steady::ALL {
            let out = through(*kind, 0.6, false, &pts);
            assert!(wobble(&out) < before * 0.75, "{kind:?}: {} of {before}", wobble(&out));
            assert!(
                out.iter().all(|p| pts.iter().any(|q| q.far(p) < 30.0)),
                "{kind:?} left the path"
            );
            assert!(out.windows(2).all(|w| w[0].far(&w[1]) < 45.0), "{kind:?} has a gap");
            // Lazy stops where the string goes slack; everything else arrives.
            let end = out.last().unwrap().far(pts.last().unwrap());
            assert!(
                end < if *kind == Steady::Lazy { 49.0 } else { 1.0 },
                "{kind:?} ends {end} short"
            );
            if *kind != Steady::Bezier {
                assert_eq!(
                    through(*kind, 0.0, false, &pts),
                    pts,
                    "{kind:?} at zero changes something"
                );
            }
        }
    }

    #[test]
    fn corners_stay_sharp_when_asked() {
        let mut pts: Vec<Sample> = (0..40).map(|i| at(i as f32 * 5.0, 0.0)).collect();
        pts.extend((1..40).map(|i| at(195.0, i as f32 * 5.0)));
        for kind in Steady::ALL {
            let near = |v: Vec<Sample>| v.iter().map(|p| p.far(&at(195.0, 0.0))).fold(f32::MAX, f32::min);
            assert!(near(through(*kind, 0.8, true, &pts)) < 1.0, "{kind:?} lost the corner");
        }
        assert!(
            through(Steady::Weighted, 0.8, false, &pts)
                .iter()
                .all(|p| p.far(&at(195.0, 0.0)) > 3.0)
        );
        // A gentle curve has no corners.
        let arc: Vec<Sample> = (0..100)
            .map(|i| (i as f32 * 0.03).sin_cos())
            .map(|(s, c)| at(c * 100.0, s * 100.0))
            .collect();
        assert!(through(Steady::Basic, 0.5, true, &arc).iter().all(|p| !p.corner));
    }

    #[test]
    fn prediction_lags_less_than_plain_smoothing() {
        let line: Vec<Sample> = (0..60).map(|i| at(i as f32 * 6.0, 0.0)).collect();
        let lag = |k: Steady| {
            let mut s = Steadier::new(k, 0.8, false, 1.0);
            let mut out = Vec::new();
            line.iter().for_each(|p| s.push(*p, &mut out));
            line[59].x - out.last().unwrap().x
        };
        assert!(lag(Steady::Predictive).abs() < lag(Steady::Basic) * 0.4);
    }

    #[test]
    fn fitting_a_circle_needs_few_curves() {
        let pts: Vec<V> = (0..=200)
            .map(|i| (i as f64 * std::f64::consts::TAU / 200.0).sin_cos())
            .map(|(s, c)| [c * 100.0, s * 100.0])
            .collect();
        let c = fit(&pts, 0.5);
        assert!((2..=12).contains(&c.len()), "{}", c.len());
        assert!(c.iter().all(|c| (0..=10).all(|i| {
            let p = point(c, i as f64 / 10.0);
            (p[0].hypot(p[1]) - 100.0).abs() < 1.0
        })));
        assert_eq!(fit(&[[1.0, 1.0]], 1.0).len(), 0);
    }
}
