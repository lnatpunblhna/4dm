use super::{BLOCK, MAX_DECODED, RATE, SAMPLES};
use std::collections::VecDeque;

const RESERVE: usize = 2 * BLOCK; // 20 ms
const MAX_QUEUE: usize = 10 * BLOCK;
const FADE: usize = BLOCK / 5; // 2 ms

// Leave normal speech untouched. Round loud peaks gradually toward full
// scale instead of flattening every sample above it to the same value.
pub(super) fn limit(x: f32) -> f32 {
    let excess = x.abs() - 0.8;
    if excess <= 0. {
        x
    } else {
        (1. - 0.2 / (1. + 5. * excess)).copysign(x)
    }
}

pub(super) struct Track {
    samples: VecDeque<f32>,
    pub gain: f32,
    pub missing: usize,
    wait: usize,
    low_water: usize,
    window: usize,
    last: f32,
    fade_in: usize,
    fade_from: f32,
}

impl Track {
    pub fn new(gain: f32) -> Self {
        Self {
            samples: VecDeque::with_capacity(MAX_QUEUE + MAX_DECODED + 2 * SAMPLES),
            gain,
            missing: 0,
            wait: RESERVE,
            low_water: usize::MAX,
            window: 0,
            last: 0.,
            fade_in: 0,
            fade_from: 0.,
        }
    }

    pub fn enqueue(&mut self, pcm: &[f32]) {
        if self.missing >= MAX_QUEUE {
            // A new talk spurt after a mute gets its own startup reserve.
            self.wait = RESERVE;
            self.window = 0;
            self.low_water = usize::MAX;
        }
        if self.missing != 0 {
            self.fade_in = FADE;
            self.fade_from = self.last;
            self.missing = 0;
        }
        // Use the minimum depth *before* arrivals, so transient bursts and
        // different Opus frame sizes don't look like sustained clock drift.
        self.low_water = self.low_water.min(self.samples.len());
        self.window += pcm.len();
        self.samples.extend(pcm);
        if self.samples.len() > MAX_QUEUE.max(RESERVE + pcm.len()) {
            self.skip(self.samples.len() - RESERVE - pcm.len());
            self.wait = 0;
            self.window = 0;
            self.low_water = usize::MAX;
        } else if self.window >= RATE as usize {
            // Reclaim at most 5 ms per second once the network settles.
            let extra = self.low_water.saturating_sub(RESERVE);
            self.skip(extra.min(BLOCK / 2));
            self.window = 0;
            self.low_water = usize::MAX;
        }
    }

    fn skip(&mut self, count: usize) {
        if count == 0 {
            return;
        }
        // Blend across the splice. Copy the old head first because the
        // regions can overlap for sub-millisecond drift corrections.
        let mut head = [0.; FADE];
        for (dst, src) in head.iter_mut().zip(&self.samples) {
            *dst = *src;
        }
        self.samples.drain(..count);
        for (i, (x, old)) in self.samples.iter_mut().zip(head).enumerate() {
            *x = old + (*x - old) * (i as f32 / FADE as f32);
        }
    }

    pub fn next(&mut self) -> f32 {
        if self.wait > 0 {
            self.wait -= 1;
            return 0.;
        }
        if let Some(mut x) = self.samples.pop_front() {
            if self.fade_in > 0 {
                x += (self.fade_from - x) * (self.fade_in as f32 / FADE as f32);
                self.fade_in -= 1;
            }
            self.last = x;
        } else {
            if self.missing < FADE {
                self.last -= self.last / (FADE - self.missing) as f32;
            }
            self.missing = (self.missing + 1).min(MAX_QUEUE);
        }
        self.last * self.gain
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absorbs_jitter_without_losing_samples_or_waiting_for_another_packet() {
        let mut track = Track::new(1.);
        let delays_ms = [0, 5, 13, 3, 18, 0, 4, 15, 10, 1];
        let mut sent = 0;
        let mut played = 0;
        // Each packet carries a unique level so skips/repeats are visible.
        for tick in 0..(100 * SAMPLES + RESERVE) {
            if sent < 100 && tick == sent * SAMPLES + delays_ms[sent % delays_ms.len()] * 48 {
                sent += 1;
                track.enqueue(&[sent as f32 / 128.; SAMPLES]);
            }
            let sample = track.next();
            if tick < RESERVE {
                assert_eq!(sample, 0.);
            } else {
                assert_eq!(sample, (played / SAMPLES + 1) as f32 / 128.);
                played += 1;
            }
        }
        assert_eq!(played, 96_000);
        assert!(track.samples.is_empty());
    }

    #[test]
    fn underrun_and_resume_fade_without_replaying_stale_audio() {
        let mut track = Track::new(1.);
        track.enqueue(&[0.7; SAMPLES]);
        for _ in 0..RESERVE + SAMPLES {
            track.next();
        }
        let mut prev = 0.7;
        for _ in 0..FADE {
            let x = track.next();
            assert!((prev - x).abs() < 0.01);
            prev = x;
        }
        assert_eq!(prev, 0.);
        track.enqueue(&[-0.7; SAMPLES]);
        for _ in 0..=FADE {
            let x = track.next();
            assert!((prev - x).abs() < 0.01);
            prev = x;
        }
        assert_eq!(prev, -0.7);
        for _ in 0..SAMPLES + MAX_QUEUE {
            track.next();
        }
        track.enqueue(&[0.25; SAMPLES]);
        assert!((0..RESERVE).all(|_| track.next() == 0.));
        for _ in 0..FADE {
            track.next();
        }
        assert_eq!(track.next(), 0.25);
    }

    #[test]
    fn bounds_bursts_and_gradually_recovers_the_reserve() {
        let mut track = Track::new(1.);
        for i in 1..=20 {
            track.enqueue(&[i as f32 / 32.; SAMPLES]);
            assert!(track.samples.len() <= MAX_QUEUE);
        }
        assert_eq!(track.samples.back(), Some(&(20. / 32.)));
        for _ in 0..700 {
            for _ in 0..SAMPLES {
                assert!(track.next() > 0.);
            }
            track.enqueue(&[0.25; SAMPLES]);
        }
        assert_eq!(track.samples.len(), SAMPLES + RESERVE);
        track.enqueue(&[0.5; MAX_DECODED]);
        assert!(track.samples.len() <= RESERVE + MAX_DECODED);
        assert!(
            track
                .samples
                .iter()
                .rev()
                .take(MAX_DECODED)
                .all(|&x| x == 0.5)
        );
    }

    #[test]
    fn loud_peaks_remain_distinct_and_in_range() {
        assert_eq!(limit(0.75), 0.75);
        let mut last = 0.8;
        for peak in [0.81, 1., 1.25, 2., 4., 8., 32.] {
            let x = limit(peak);
            assert!(x > last && x < 1.);
            assert_eq!(limit(-peak), -x);
            last = x;
        }
    }
}
