//! Mono, 48 kHz. One state per capture stream, never shared with loopback.
use std::f32::consts::TAU;

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Effect {
    preset: u8,
    pitch: i8,
    mix: u8,
}

impl Effect {
    pub fn new(preset: u8, pitch: i8, mix: u8) -> Self {
        if preset > 5 || mix == 0 || (preset == 0 && pitch == 0) {
            return Self::default();
        }
        Self {
            preset,
            pitch: pitch.clamp(-12, 12),
            mix: mix.min(100),
        }
    }
    pub fn active(self) -> bool {
        self.mix != 0
    }
    pub(crate) fn pack(self) -> u32 {
        u32::from_le_bytes([self.preset, self.pitch as u8, self.mix, 0])
    }
    pub(crate) fn unpack(word: u32) -> Self {
        let [preset, pitch, mix, _] = word.to_le_bytes();
        Self::new(preset, pitch as i8, mix)
    }
}

const SIZE: usize = 4096;
const FADE: usize = 160;
struct Shifter {
    ring: [f32; SIZE],
    cursor: usize,
    delay: f32,
    previous: f32,
    fade: usize,
}
impl Default for Shifter {
    fn default() -> Self {
        Self {
            ring: [0.; SIZE],
            cursor: 0,
            delay: 760.,
            previous: 0.,
            fade: 0,
        }
    }
}

impl Shifter {
    fn past(&self, n: usize) -> f32 {
        self.ring[(self.cursor + SIZE - n) & (SIZE - 1)]
    }
    fn read(&self, delay: f32) -> f32 {
        let i = delay as usize;
        self.past(i) + (self.past(i + 1) - self.past(i)) * delay.fract()
    }
    // Find an in-phase splice by normalized correlation. Search a 15 ms
    // interval, coarse then fine, only when a read head reaches its boundary.
    fn splice(&self, start: usize) -> f32 {
        let old = self.delay.round() as usize;
        let score = |k| {
            let (mut dot, mut energy) = (0., 1e-8);
            for i in (0..240).step_by(4) {
                let b = self.past(k + i);
                dot += b * self.past(old + i);
                energy += b * b;
            }
            dot / energy.sqrt()
        };
        let mut best = start;
        let mut peak = f32::NEG_INFINITY;
        for k in (start..start + 720).step_by(4) {
            let s = score(k);
            if s > peak {
                best = k;
                peak = s;
            }
        }
        for k in best - 3..=best + 3 {
            let s = score(k);
            if s > peak {
                best = k;
                peak = s;
            }
        }
        best as f32 + self.delay - old as f32
    }
    fn push(&mut self, input: f32, step: f32) -> f32 {
        self.cursor = (self.cursor + 1) & (SIZE - 1);
        self.ring[self.cursor] = input;
        if step == 0. {
            return input;
        }
        if self.fade == 0 && !(224.0..=1440.0).contains(&self.delay) {
            self.previous = self.delay;
            self.delay = self.splice(if step < 0. { 680 } else { 240 });
            self.fade = FADE;
        }
        let mut value = self.read(self.delay);
        if self.fade != 0 {
            let t = self.fade as f32 / FADE as f32;
            value += (self.read(self.previous) - value) * t * t * (3. - 2. * t);
            self.previous = (self.previous + step).max(0.);
            self.fade -= 1;
        }
        self.delay += step;
        value
    }
}

pub(crate) struct Processor {
    setting: Effect,
    shift: Shifter,
    phase: f32,
    low: f32,
    high: f32,
    echo: Box<[f32]>,
    cursor: usize,
    last: f32,
}
impl Default for Processor {
    fn default() -> Self {
        Self {
            setting: Effect::default(),
            shift: Shifter::default(),
            phase: 0.,
            low: 0.,
            high: 0.,
            echo: vec![0.; 6577].into_boxed_slice(),
            cursor: 0,
            last: 0.,
        }
    }
}
impl Processor {
    pub fn process(&mut self, block: &mut [f32], setting: Effect) {
        let changed =
            self.setting.preset != setting.preset || self.setting.active() != setting.active();
        if changed {
            self.low = 0.;
            self.high = 0.;
            self.echo.fill(0.);
            self.shift = Shifter::default();
        }
        self.setting = setting;
        if !setting.active() {
            self.last = 0.;
            return;
        }
        let step = 1. - 2.0f32.powf(setting.pitch as f32 / 12.);
        let mix = setting.mix as f32 / 100.;
        let previous = self.last;
        for (i, sample) in block.iter_mut().enumerate() {
            let x = self.shift.push(*sample, step);
            self.low += 0.072 * (x - self.low);
            self.high += 0.35 * (x - self.high);
            let wet = match setting.preset {
                1 => x * 0.74 + self.low * 0.52,
                2 => x + 0.24 * (x - self.low),
                3 => {
                    self.phase = (self.phase + TAU * 74. / 48000.) % TAU;
                    x * (0.25 + 1.12 * self.phase.sin())
                }
                4 => ((self.high - self.low) * 4.).tanh() * 0.68,
                5 => {
                    let tail = self.echo[self.cursor];
                    self.echo[self.cursor] = x + 0.38 * tail;
                    self.cursor = (self.cursor + 1) % self.echo.len();
                    0.87 * x + 0.36 * tail
                }
                _ => x,
            };
            let out = (*sample + (wet - *sample) * mix).clamp(-1., 1.);
            *sample = if changed && i < 96 {
                previous + (out - previous) * i as f32 / 96.
            } else {
                out
            };
            self.last = *sample;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tone() -> Vec<f32> {
        (0..48000)
            .map(|i| (i as f32 * TAU * 220. / 48000.).sin() * 0.3)
            .collect()
    }
    #[test]
    fn preserves_duration_and_shifts_fundamental() {
        for pitch in [-12, -5, 4, 12] {
            let mut pcm = tone();
            let mut fx = Processor::default();
            for block in pcm.chunks_mut(480) {
                fx.process(block, Effect::new(0, pitch, 100));
            }
            let hz = pcm[4800..]
                .windows(2)
                .filter(|p| p[0] < 0. && p[1] >= 0.)
                .count() as f32
                / 0.9;
            let expected = 220. * 2f32.powf(pitch as f32 / 12.);
            println!("{pitch} st: {hz:.1} Hz");
            assert!((hz - expected).abs() < 3.);
        }
    }
    #[test]
    fn all_presets_are_bounded_and_bypass_clears_history() {
        let mut fx = Processor::default();
        let original = tone();
        for id in 1..=5 {
            let setting = Effect::new(id, 4, 100);
            assert_eq!(Effect::unpack(setting.pack()), setting);
            let mut pcm = original.clone();
            fx.process(&mut pcm, setting);
            assert_ne!(pcm, original);
            assert!(pcm.iter().all(|v| v.abs() <= 1.));
            fx.process(&mut pcm, Effect::new(id, 4, 0));
            let mut silent = vec![0.; 12000];
            fx.process(&mut silent, setting);
            assert!(silent.iter().all(|&v| v == 0.));
        }
        let mut bypass = original.clone();
        fx.process(&mut bypass, Effect::default());
        assert_eq!(original, bypass);
    }
}
