//! Android AppleMusicWaveformSpectrum and AppleMusicBassPulse, using mono float input.
//! This code only processes blocks passed by a provider. It opens no audio device.
use rustfft::{Fft, FftPlanner, num_complex::Complex};
use std::sync::Arc;
fn median(mut v: [f64; 3]) -> f64 {
    v.sort_by(f64::total_cmp);
    v[1]
}
fn smooth(x: f64, a: f64, b: f64) -> f64 {
    let t = ((x - a) / (b - a)).clamp(0., 1.);
    t * t * (3. - 2. * t)
}
fn power(x: f64) -> f64 {
    let t = x.clamp(0., 1.);
    t.powi(3) * (t * (t * 6. - 15.) + 10.)
}
struct Spectrum {
    fft: Arc<dyn Fft<f64>>,
    window: Vec<f64>,
    bins: Vec<Complex<f64>>,
    scratch: Vec<Complex<f64>>,
}
impl Spectrum {
    fn new(n: usize) -> Self {
        let fft = FftPlanner::new().plan_fft_forward(n);
        let window = (0..n)
            .map(|i| 0.5 * (1. - (std::f64::consts::TAU * i as f64 / (n - 1) as f64).cos()))
            .collect();
        let scratch = vec![Complex::default(); fft.get_inplace_scratch_len()];
        Self {
            fft,
            window,
            bins: vec![Complex::default(); n],
            scratch,
        }
    }
    fn analyze(&mut self, mono: &[f32], hz: u32) -> [f64; 2] {
        let n = mono.len() as f64;
        let sample = |&x: &f32| if x.is_finite() { x as f64 } else { 0. };
        let mean = mono.iter().map(sample).sum::<f64>() / n;
        for ((bin, w), x) in self.bins.iter_mut().zip(&self.window).zip(mono) {
            *bin = Complex::new((sample(x) - mean) * w, 0.)
        }
        self.fft
            .process_with_scratch(&mut self.bins, &mut self.scratch);
        let band = |lo: f64, hi: f64| {
            let a = (lo * n / hz as f64).ceil().max(1.) as usize;
            let b = (hi * n / hz as f64).floor().min(n / 2. - 1.) as usize;
            if b < a {
                return 0.;
            }
            self.bins[a..=b]
                .iter()
                .map(|c| c.norm_sqr() * (4. / n).powi(2))
                .sum::<f64>()
                / (3. * (b - a + 1) as f64)
                * n
                / 2048.
        };
        let bass = band(30., 105.).max(0.9 * band(75., 155.));
        [
            bass + 0.2 * band(145., 210.).min(bass * 1.35),
            (band(155., 380.) * 2.3).max(band(380., 760.) * 1.6),
        ]
        .map(|p| 10. * p.max(1e-12).log10())
    }
}
#[derive(Default)]
struct Envelope {
    last: Option<f64>,
    frame: Option<f64>,
    levels: [[f64; 3]; 2],
    slow: [f64; 2],
    fast: [f64; 2],
    attack: f64,
    count: usize,
    history: [f64; 3],
    recent: [f64; 4],
    target: [f64; 2],
    filtered: [f64; 2],
}
#[derive(Default)]
pub struct BassPulse {
    rate: u32,
    spectrum: Option<Spectrum>,
    state: Envelope,
}
impl BassPulse {
    pub fn push(&mut self, mono: &[f32], rate: u32, now: f64) {
        if !(8..=65536).contains(&mono.len())
            || !mono.len().is_power_of_two()
            || rate == 0
            || !now.is_finite()
        {
            return;
        }
        if self
            .spectrum
            .as_ref()
            .is_none_or(|s| s.bins.len() != mono.len())
        {
            self.spectrum = Some(Spectrum::new(mono.len()));
            self.state = Envelope::default()
        }
        if self.rate != rate
            || self
                .state
                .last
                .is_some_and(|t| !(0.0..=0.25).contains(&(now - t)))
        {
            self.state = Envelope::default();
            self.rate = rate;
        }
        let s = &mut self.state;
        let v = self.spectrum.as_mut().unwrap().analyze(mono, rate);
        let Some(previous) = s.last.replace(now) else {
            s.fast = v.map(|x| x.max(-72.));
            s.slow = [s.fast[0], v[1]];
            s.levels = v.map(|x| [x; 3]);
            return;
        };
        let dt = (now - previous).clamp(0.001, 0.25);
        for (lane, sample) in s.levels.iter_mut().zip(v) {
            lane.rotate_left(1);
            lane[2] = sample
        }
        let v = s.levels.map(median);
        let dominance = smooth(v[0] - v[1], 0., 8.);
        let rise = |base: [f64; 2]| {
            (v[0] - base[0]).max(0.) - (v[1] - base[1]).max(0.) * (0.7 - 0.35 * dominance)
        };
        s.attack = smooth(rise(s.fast), 4., 10.).max(s.attack * (-dt / 0.09).exp());
        let response = smooth(v[0], -50., -18.)
            * dominance
            * s.attack
            * (0.1 + 0.9 * smooth(rise(s.slow), 1.2, 7.));
        for (i, x) in v.into_iter().enumerate() {
            let tau = if x > s.slow[i] { 1.1 } else { 0.16 };
            for (base, t) in [(&mut s.slow[i], tau), (&mut s.fast[i], 0.075)] {
                *base = (*base + (x - *base) * (1. - (-dt / t).exp())).max(-72.)
            }
        }
        s.history.rotate_left(1);
        s.history[2] = response;
        s.count = (s.count + 1).min(3);
        s.recent.rotate_left(1);
        s.recent[3] = match s.count {
            1 => 0.,
            2 => s.history[1].min(response),
            _ => median(s.history),
        }
    }
    pub fn image_scale(&mut self, now: f64, intensity: f64) -> f64 {
        if !now.is_finite() {
            return 1.;
        }
        let s = &mut self.state;
        let dt = s.frame.replace(now).map_or(1. / 60., |t| (now - t).max(0.));
        let input = if s.last.is_some_and(|t| now - t <= 0.25) {
            s.recent
                .iter()
                .zip([0.1, 0.2, 0.3, 0.4])
                .map(|(r, w)| r * w)
                .sum::<f64>()
        } else {
            0.
        };
        for (i, k) in [0.98_f64, 0.99].into_iter().enumerate() {
            s.target[i] = input.max(s.target[i] * k.powf(dt * 60.));
            s.filtered[i] += (s.target[i] - s.filtered[i]) * (1. - 0.5_f64.powf(dt * 60.));
        }
        let gain = if intensity.is_finite() {
            intensity.clamp(0., 10.)
        } else {
            1.
        };
        1. + 0.33 * (power(s.filtered[0]) * 0.9 + power(s.filtered[1]) * 0.1).powi(2) * gain
    }
}
#[test]
fn beats_and_silence() {
    let mut pulse = BassPulse::default();
    let samples: Vec<_> = (0..2048)
        .map(|i| (i as f32 * std::f32::consts::TAU * 80. / 48000.).sin())
        .collect();
    pulse.push(&[0.; 2048], 48000, 0.);
    assert_eq!(pulse.image_scale(0., 1.), 1.);
    let mut max = 1.0_f64;
    for i in 1..10 {
        let t = i as f64 / 60.;
        pulse.push(&samples, 48000, t);
        max = max.max(pulse.image_scale(t, 1.))
    }
    assert!(max > 1.05);
    assert!((pulse.image_scale(20., 1.) - 1.).abs() < 0.0001);
    pulse.push(&[f32::NAN; 2048], 44100, 20.1);
    assert_eq!(pulse.image_scale(20.1, 1.), 1.);
}
