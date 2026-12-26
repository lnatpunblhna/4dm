//! Streaming mono conversion between a device clock and the Opus clock.
//! Build the windowed-sinc kernels once, before starting the device.
use std::f64::consts::PI;

pub(super) struct Resample {
    source: u32,
    target: u32,
    phase: u32,
    phases: u32,
    taps: usize,
    kernels: Vec<f32>,
    history: Vec<f32>,
    cursor: usize,
}

impl Resample {
    pub fn new(source: u32, target: u32) -> Self {
        let mut this = Self {
            source,
            target,
            phase: 0,
            phases: 0,
            taps: 0,
            kernels: vec![],
            history: vec![],
            cursor: 0,
        };
        if source == target {
            return this;
        }
        // Only 160 distinct phases for 44.1 -> 48 kHz. Bound the table for
        // unusual device clocks without rounding the actual sample clock.
        let (mut a, mut b) = (source, target);
        while b != 0 {
            (a, b) = (b, a % b);
        }
        this.phases = (target / a).min(512);
        let ratio = (target as f64 / source as f64).min(1.);
        let radius = (32. / ratio).ceil().min(256.) as usize;
        this.taps = radius * 2 + 1;
        this.history = vec![0.; 2 * this.taps];
        this.kernels.reserve((this.phases as usize + 1) * this.taps);
        // Leave transition space below the lower Nyquist frequency. The
        // group delay is radius input samples, independent of phase.
        let cutoff = 0.9 * ratio;
        for p in 0..=this.phases {
            let start = this.kernels.len();
            let fraction = p as f64 / this.phases as f64;
            for i in 0..this.taps {
                let t = i as f64 - radius as f64 - fraction;
                let angle = PI * (t / radius as f64).clamp(-1., 1.);
                let window = 0.42 + 0.5 * angle.cos() + 0.08 * (2. * angle).cos();
                let sinc = if t == 0. {
                    cutoff
                } else {
                    (PI * cutoff * t).sin() / (PI * t)
                };
                this.kernels.push((sinc * window) as f32);
            }
            let kernel = &mut this.kernels[start..];
            let sum: f32 = kernel.iter().sum();
            for x in kernel {
                *x /= sum;
            }
        }
        this
    }

    fn feed(&mut self, x: f32) {
        // Mirror the delay line so the dot product never wraps.
        if self.cursor == 0 {
            self.cursor = self.taps;
        }
        self.cursor -= 1;
        self.history[self.cursor] = x;
        self.history[self.cursor + self.taps] = x;
        self.phase += self.target;
    }

    fn sample(&mut self) -> f32 {
        self.phase -= self.source;
        let p =
            (self.phase as u64 * self.phases as u64 + self.target as u64 / 2) / self.target as u64;
        let start = p as usize * self.taps;
        let weights = &self.kernels[start..start + self.taps];
        let input = &self.history[self.cursor..self.cursor + self.taps];
        input
            .iter()
            .zip(weights)
            .map(|(x, w)| x * w)
            .sum::<f32>()
            .clamp(-1., 1.)
    }

    pub fn push(&mut self, x: f32, mut emit: impl FnMut(f32)) {
        if self.source == self.target {
            emit(x);
            return;
        }
        self.feed(x);
        while self.phase >= self.source {
            emit(self.sample());
        }
    }

    pub fn pull(&mut self, mut next: impl FnMut() -> f32) -> f32 {
        if self.source == self.target {
            return next();
        }
        while self.phase < self.source {
            self.feed(next());
        }
        self.sample()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RATE;
    use std::f64::consts::TAU;

    #[test]
    fn capture_and_playout_agree_and_preserve_the_clock() {
        for device in [8000, 16000, 32000, 44100, 48000, 88200, 96000, 192000] {
            for (source, target) in [(device, RATE), (RATE, device)] {
                let input: Vec<_> = (0..source).map(|i| (i % 251) as f32 / 251.).collect();
                let mut capture = Resample::new(source, target);
                let mut output = vec![];
                for &x in &input {
                    capture.push(x, |v| output.push(v));
                }
                assert_eq!(output.len(), target as usize);
                if source == target {
                    assert_eq!(output, input);
                }
                let mut playout = Resample::new(source, target);
                let mut samples = input.into_iter();
                for y in output {
                    assert_eq!(playout.pull(|| samples.next().unwrap()), y);
                }
                assert!(samples.next().is_none());
            }
        }
    }

    #[test]
    fn preserves_speech_band_and_rejects_aliases() {
        for (source, target, hz, pass) in [
            (44100, RATE, 1000., true),
            (44100, RATE, 6000., true),
            (RATE, 44100, 15000., true),
            (RATE, 16000, 6000., true),
            (RATE, 16000, 12000., false),
            (96000, RATE, 30000., false),
        ] {
            let mut filter = Resample::new(source, target);
            let delay = (filter.taps / 2) as f64;
            let signal = |i: f64| (TAU * hz * i / source as f64).sin() * 0.5;
            let mut error = 0.;
            let mut linear_error = 0.;
            let mut n = 0;
            for i in 0..source {
                filter.push(signal(i as f64) as f32, |y| {
                    n += 1;
                    if n > 512 {
                        let t = n as f64 * source as f64 / target as f64 - 1.;
                        let reference = |x| if pass { signal(x) } else { 0. };
                        error += (y as f64 - reference(t - delay)).powi(2);
                        // Compare with the original two-point interpolator,
                        // removing each converter's own fixed delay.
                        let linear =
                            signal(t.floor()) * (1. - t.fract()) + signal(t.ceil()) * t.fract();
                        linear_error += (linear - reference(t)).powi(2);
                    }
                });
            }
            let rms = (error / (n - 512) as f64).sqrt();
            let linear_rms = (linear_error / (n - 512) as f64).sqrt();
            eprintln!("{source} -> {target} Hz, {hz} Hz: RMS error {linear_rms:.8} -> {rms:.8}");
            assert!(rms < 0.0001);
            // Integer decimation already samples a passband sinusoid at
            // exact positions. Its problem is folding out-of-band energy.
            if !pass || !source.is_multiple_of(target) {
                assert!(rms * 100. < linear_rms);
            }
        }
    }
}
