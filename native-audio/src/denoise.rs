//! Microphone processing on the Opus worker, after echo cancellation.
use super::{AudioProcessing, BLOCK, Block, DEEP, GAIN, GATE, NEURAL, RATE, processor};
use sonora::{
    Config,
    config::{AdaptiveDigital, GainController2},
};
use std::time::Duration;

const _: () = assert!(RATE == dfn3_rs::SAMPLE_RATE && BLOCK == dfn3_rs::FRAME_SIZE);

#[derive(Debug, Default, Clone, Copy, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoiseMode {
    Light,
    #[default]
    Smart,
    Strong,
}

impl NoiseMode {
    pub(super) fn flags(self) -> u8 {
        match self {
            Self::Light => NEURAL,
            Self::Smart => DEEP,
            Self::Strong => DEEP | GATE,
        }
    }
}

enum Model {
    Off,
    Light(Box<nnnoiseless::DenoiseState<'static>>),
    Deep(Box<dfn3_rs::Denoiser>),
}

pub(super) struct Denoiser {
    model: Model,
    gain: Option<AudioProcessing>,
    gate: Option<Gate>,
}

fn attenuation(flags: u8) -> f32 {
    // Keep some room sound in Smart. Strong uses the full model output.
    if flags & GATE == 0 { 24.0 } else { 100.0 }
}

impl Denoiser {
    pub(super) fn new(flags: u8) -> Self {
        let mut this = Self {
            model: Model::Off,
            gain: None,
            gate: None,
        };
        this.configure(0, flags);
        this
    }

    #[cfg(test)]
    pub(super) fn enabled(&self) -> bool {
        !matches!(self.model, Model::Off)
    }

    pub(super) fn configure(&mut self, previous: u8, flags: u8) {
        let changed = previous ^ flags;
        if changed & (DEEP | NEURAL) != 0 {
            self.model = if flags & DEEP != 0 {
                let mut model = Box::new(dfn3_rs::Denoiser::new());
                model.set_attenuation_limit(attenuation(flags));
                Model::Deep(model)
            } else if flags & NEURAL != 0 {
                Model::Light(nnnoiseless::DenoiseState::new())
            } else {
                Model::Off
            };
        } else if changed & GATE != 0
            && let Model::Deep(model) = &mut self.model
        {
            model.set_attenuation_limit_smooth(attenuation(flags), Duration::from_millis(20));
        }
        if changed & GATE != 0 {
            self.gate = (flags & GATE != 0).then(Gate::default);
        }
        // AEC needs the original capture timing. Run AGC2 separately on the
        // enhanced signal, so it cannot amplify the model's input noise.
        if changed & (DEEP | NEURAL | GAIN) != 0 {
            self.gain = (flags & GAIN != 0 && flags & (NEURAL | DEEP) != 0).then(|| {
                // Avoid the default 15 dB boost before the estimator has heard speech.
                processor(Config {
                    gain_controller2: Some(GainController2 {
                        adaptive_digital: Some(AdaptiveDigital {
                            initial_gain_db: 3.,
                            max_gain_db: 18.,
                            max_output_noise_level_dbfs: -55.,
                            ..Default::default()
                        }),
                        ..Default::default()
                    }),
                    ..Default::default()
                })
            });
        }
    }

    pub(super) fn process(&mut self, frame: &mut Block) {
        if matches!(self.model, Model::Off) {
            return;
        }
        for x in frame.iter_mut() {
            *x = if x.is_finite() { x.clamp(-1., 1.) } else { 0. };
        }
        match &mut self.model {
            Model::Off => return,
            Model::Light(model) => {
                let input = frame.map(|x| x * 32768.);
                model.process_frame(frame, &input);
                for x in frame.iter_mut() {
                    *x /= 32768.;
                }
            }
            Model::Deep(model) => {
                let snr = model.process_frame(frame);
                if let Some(gate) = &mut self.gate {
                    gate.observe(snr, frame);
                }
            }
        }
        if let Some(gain) = &mut self.gain {
            let input = *frame;
            if gain
                .process_capture_f32(&[&input], &mut [&mut frame[..]])
                .is_err()
            {
                *frame = input;
            }
        }
        if let Some(gate) = &mut self.gate {
            gate.apply(frame);
        }
    }
}

/// Hold through syllable gaps. The opening decision uses the model's local
/// SNR and pre-AGC energy, while attenuation is applied after AGC.
#[derive(Default)]
struct Gate {
    hold: u8,
    level: f32,
}

impl Gate {
    fn observe(&mut self, snr_db: f32, frame: &Block) {
        let power = frame.iter().map(|x| x * x).sum::<f32>() / BLOCK as f32;
        let threshold = if self.hold == 0 { 0.0 } else { -4.0 };
        if snr_db >= threshold && power > 0.000_3_f32.powi(2) {
            self.hold = 16; // 160 ms at 10 ms/frame
        } else {
            self.hold = self.hold.saturating_sub(1);
        }
    }

    fn apply(&mut self, frame: &mut Block) {
        // Ramp per sample: open in 3 ms, close in 80 ms, retain a quiet floor.
        let step = if self.hold > 0 {
            1. / 144.
        } else {
            -1. / 3840.
        };
        for x in frame {
            self.level = (self.level + step).clamp(0., 1.);
            *x *= 0.025 + 0.975 * self.level;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gate_holds_through_gaps_and_closes_gradually() {
        let mut gate = Gate::default();
        let mut block = [0.1; BLOCK];
        gate.observe(-12., &block);
        gate.apply(&mut block);
        assert!(block[0] < 0.003);
        gate.observe(5., &block);
        let mut voice = [0.1; BLOCK];
        gate.apply(&mut voice);
        assert!(voice[0] < voice[BLOCK - 1]);
        assert_eq!(voice[BLOCK - 1], 0.1);
        for i in 1..=25 {
            gate.observe(-12., &voice);
            voice.fill(0.1);
            gate.apply(&mut voice);
            if i < 16 {
                assert_eq!(voice, [0.1; BLOCK]);
            } else if i == 16 {
                assert!(voice[0] > voice[BLOCK - 1] && voice[BLOCK - 1] > 0.08);
            }
        }
        assert!(voice[BLOCK - 1] < 0.003);
    }
}
