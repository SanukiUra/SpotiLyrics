//! Time-domain functions shared by native hosts. Input times in seconds unless named ms.
use std::f64::consts::{PI, TAU};
pub mod bass;
pub mod words;

#[derive(Clone, Copy, Debug)]
pub struct Spring {
    pub mass: f64,
    pub stiffness: f64,
    pub damping: f64,
}
impl Spring {
    pub const PRESS: Self = Self::new(1., 322., 24.);
    pub const RELEASE: Self = Self::new(2., 300., 50.);
    pub const VOCALS_IN: Self = Self::new(1., 30., 9.);
    pub const VOCALS_OUT: Self = Self::new(1., 100. * PI * PI, 20. * PI);
    const fn new(mass: f64, stiffness: f64, damping: f64) -> Self {
        Self {
            mass,
            stiffness,
            damping,
        }
    }
    pub fn line(gap: f64) -> Self {
        let q = ((gap - 0.2) / 0.55).clamp(0., 1.);
        let w = TAU / (0.48 + 0.27 * q);
        Self::new(1., w * w, 2. * (0.9 - 0.12 * q) * w)
    }
    /// Exact displacement from rest for under-, critical- and over-damped responses.
    pub fn progress(self, t: f64) -> f64 {
        if t <= 0. {
            return 0.;
        }
        let a = self.damping / (2. * self.mass);
        let d = self.stiffness / self.mass - a * a;
        let b = d.abs().sqrt();
        let rest = if b < 1e-6 {
            (-a * t).exp() * (1. + a * t)
        } else if d > 0. {
            (-a * t).exp() * ((b * t).cos() + a / b * (b * t).sin())
        } else {
            ((a + b) * ((b - a) * t).exp() - (a - b) * (-(a + b) * t).exp()) / (2. * b)
        };
        1. - rest
    }
    pub fn settle_ms(self) -> u64 {
        let w = (self.stiffness / self.mass).sqrt();
        let z = self.damping / (2. * self.mass * w);
        if z >= 1. {
            return 580;
        }
        (1000. * (1000. / (1. - z * z).max(1e-6).sqrt()).ln() / (z * w))
            .round_ties_even()
            .max(1.) as u64
    }
}
#[allow(
    clippy::approx_constant,
    reason = "The recovered easing exponent is exactly 3.14"
)]
pub fn legacy_scroll(t: f64) -> f64 {
    let g = |x: f64| 1. - ((1. - x) * 0.75 / 0.118 + 0.25).powf(3.14) * 0.164;
    let x = 1. - t.clamp(0., 1.);
    1. - (if x <= 0.882 {
        (x / 0.882).powf(3.08) * 0.836
    } else {
        g(x)
    }) / g(1.)
}
pub fn follow(elapsed_ms: f64, steps: usize, gap: f64, advanced: bool) -> f64 {
    if !advanced {
        return legacy_scroll((elapsed_ms - 42. * steps as f64) / 580.);
    }
    let s = Spring::line(gap);
    let t = elapsed_ms - 50. * steps as f64;
    if t >= s.settle_ms() as f64 {
        1.
    } else {
        s.progress(t / 1000.)
    }
}
pub fn glow(elapsed: f64, duration: f64) -> f64 {
    let peak = 0.43 * ((duration - 0.5) / 1.2).clamp(0., 1.);
    let end = 0.85 + (duration - 0.7).max(0.);
    peak * ((elapsed - 0.15) / 0.7)
        .min(1. - (elapsed - end) / 0.7)
        .clamp(0., 1.)
}
pub fn floating_progress(t: f64) -> f64 {
    let x = 1. - t.clamp(0., 1.);
    if x <= 0.864 {
        1. - (x / 0.864).powf(2.5) * 0.775
    } else {
        ((1. - x) * 0.75 / 0.136 + 0.25).powf(1.84) * 0.225
    }
}
pub fn critical(elapsed: f64, response: f64) -> f64 {
    if elapsed >= (response * 1.5).max(0.0001) {
        return 1.;
    }
    let x = TAU * elapsed.max(0.) / response.max(0.0001);
    1. - (-x).exp() * (1. + x)
}
pub fn bezier(x: f64, p: [f64; 4]) -> f64 {
    let curve = |t: f64, a: f64, b: f64| {
        3. * (1. - t) * (1. - t) * t * a + 3. * (1. - t) * t * t * b + t * t * t
    };
    if x <= 0. || x >= 1. {
        return x.clamp(0., 1.);
    }
    let (mut lo, mut hi) = (0., 1.);
    for _ in 0..25 {
        let t = (lo + hi) * 0.5;
        if curve(t, p[0], p[2]) < x {
            lo = t
        } else {
            hi = t
        }
    }
    curve((lo + hi) * 0.5, p[1], p[3])
}
pub fn blur_radius(level: usize) -> f64 {
    [0., 7., 12., 16., 16.][level.min(4)]
}
pub fn blur_progress(ms: f64) -> f64 {
    bezier(ms / 120., [0.33, 0., 0.2, 0.1])
}
pub fn warp(t: f64) -> f64 {
    let p = (t * PI / 5.).sin().acos() / PI;
    p * p * (3. - 2. * p)
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Layout {
    Portrait,
    PhoneLandscape,
    TabletLandscape,
}
pub fn layout(w: f64, h: f64, tablet: bool, enabled: bool) -> Layout {
    if !enabled || w <= h || (tablet && w < 1024.) {
        Layout::Portrait
    } else if h >= 700. {
        Layout::TabletLandscape
    } else {
        Layout::PhoneLandscape
    }
}
pub fn marquee(width: f64, viewport: f64, scale: f64, group_max: f64, rtl: bool, t: f64) -> f64 {
    if (width * scale).round() <= (viewport * scale).round() {
        return 0.;
    }
    let cycle = 3. + (width.max(group_max) + 40.) / 30.;
    let at = bezier(t.rem_euclid(cycle) / cycle, [0.42, 0., 0.58, 1.]) * cycle;
    ((at - 3.) * 30.).clamp(0., width + 40.) * if rtl { 1. } else { -1. }
}
#[derive(Debug, Clone, Copy)]
pub struct Dots {
    pub scale: f64,
    pub opacity: f64,
    pub lights: [f64; 3],
}
pub fn breathing_ms(start: i64, next: i64, switch: i64, now: i64, advanced: bool) -> Option<Dots> {
    if next - start <= 5000 {
        return None;
    }
    let t = now - start - 500;
    let d = switch + if advanced { 50 } else { 42 } - start - 500 - 1270;
    if d <= 0 || t < 0 {
        return None;
    }
    let n = ((d as f64 / 5500. + 0.25) as i64).max(1);
    let b = d / n;
    let tail = t - b * n;
    if tail >= 1275 {
        return None;
    }
    let mut opacity = ((t - 100) as f64 / 1000.).clamp(0., 1.);
    let scale = if tail >= 975 {
        opacity = 1. - (tail - 975) as f64 / 300.;
        1.13 - 0.83 * ((tail - 975) as f64 / 400.).powi(3)
    } else if tail >= 0 {
        0.8 + 0.33 * (1. - (1. - tail.min(900) as f64 / 900.).powi(3))
    } else {
        let half = t * 2 / b;
        let p = ((t - half * b / 2) as f64 / (b as f64 / 2.05).floor().max(1.)).clamp(0., 1.);
        0.95 - if half % 2 == 0 { 0.15 } else { -0.15 } * (PI * p).cos()
    };
    let l = (d as f64 / 3.3).floor();
    let lights = std::array::from_fn(|i| {
        0.2 + 0.8 * ((t as f64 - (i as f64 + 0.3) * l) / (0.85 * l).floor().max(1.)).clamp(0., 1.)
    });
    Some(Dots {
        scale,
        opacity,
        lights,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn curves() {
        for s in [
            Spring::PRESS,
            Spring::RELEASE,
            Spring::VOCALS_IN,
            Spring::VOCALS_OUT,
            Spring::line(0.75),
        ] {
            assert_eq!(s.progress(0.), 0.);
            assert!((s.progress(10.) - 1.).abs() < 1e-7)
        }
        assert_eq!(follow(49., 1, 0.2, true), 0.);
        assert_eq!(follow(1000., 1, 0.2, false), 1.);
        assert_eq!(Spring::line(0.).stiffness, Spring::line(0.2).stiffness);
        assert!(Spring::line(0.8).settle_ms() > Spring::line(0.2).settle_ms());
    }
    #[test]
    fn dots() {
        let at = |ms| breathing_ms(500, 8500, 8500, ms, true);
        assert!(breathing_ms(0, 5000, 5000, 1000, true).is_none());
        assert!(at(999).is_none());
        assert!((at(1000).unwrap().scale - 0.8).abs() < 1e-6);
        assert_eq!(at(1000).unwrap().lights, [0.2; 3]);
        assert!(at(3400).unwrap().lights[0] > 0.99);
        assert!(at(8900).is_none());
        assert!(at(2500).is_some())
    }
    #[test]
    fn emphasis() {
        assert_eq!(glow(0.15, 2.), 0.);
        assert_eq!(glow(1., 2.), 0.43);
        assert_eq!(glow(3., 2.), 0.);
    }
    #[test]
    fn adaptive() {
        assert_eq!(layout(1023., 701., true, true), Layout::Portrait);
        assert_eq!(layout(1024., 700., true, true), Layout::TabletLandscape);
        assert_eq!(layout(900., 500., false, true), Layout::PhoneLandscape);
        assert_eq!(marquee(40., 50., 1., 80., false, 5.), 0.);
        assert_eq!(
            marquee(200., 50., 1., 200., false, 5.),
            -marquee(200., 50., 1., 200., true, 5.)
        )
    }
}
