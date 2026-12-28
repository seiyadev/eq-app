//! Buffer circular entre quien escribe (el sistema) y quien lee (la app).

use std::sync::atomic::{AtomicI64, AtomicU32, Ordering};

pub const CHANNELS: usize = 2;
pub const FRAMES: usize = 16384;

pub struct Ring {
    samples: [AtomicU32; FRAMES * CHANNELS],
    // Primer frame que aún no se ha escrito
    end: AtomicI64,
}

impl Ring {
    pub const fn new() -> Self {
        Self {
            samples: [const { AtomicU32::new(0) }; FRAMES * CHANNELS],
            end: AtomicI64::new(0),
        }
    }

    pub fn reset(&self) {
        for sample in &self.samples {
            sample.store(0, Ordering::Relaxed);
        }
        self.end.store(0, Ordering::Release);
    }

    pub fn write(&self, start: i64, input: &[f32]) {
        let end = self.end.load(Ordering::Relaxed);
        // Silencia los huecos para no repetir audio viejo
        for frame in end.max(start - FRAMES as i64)..start {
            for channel in 0..CHANNELS {
                self.samples[index(frame, channel)].store(0, Ordering::Relaxed);
            }
        }
        for (i, frame) in input.as_chunks::<CHANNELS>().0.iter().enumerate() {
            for (channel, sample) in frame.iter().enumerate() {
                self.samples[index(start + i as i64, channel)]
                    .store(sample.to_bits(), Ordering::Relaxed);
            }
        }
        let new_end = start + (input.len() / CHANNELS) as i64;
        self.end.store(end.max(new_end), Ordering::Release);
    }

    pub fn read(&self, start: i64, output: &mut [f32]) {
        let end = self.end.load(Ordering::Acquire);
        for (i, frame) in output.as_chunks_mut::<CHANNELS>().0.iter_mut().enumerate() {
            let position = start + i as i64;
            let available = position < end && position >= end - FRAMES as i64;
            for (channel, sample) in frame.iter_mut().enumerate() {
                *sample = if available {
                    f32::from_bits(self.samples[index(position, channel)].load(Ordering::Relaxed))
                } else {
                    0.0
                };
            }
        }
    }
}

fn index(frame: i64, channel: usize) -> usize {
    frame.rem_euclid(FRAMES as i64) as usize * CHANNELS + channel
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ramp(start: i64, frames: usize) -> Vec<f32> {
        (0..frames * CHANNELS)
            .map(|i| (start * CHANNELS as i64) as f32 + i as f32 + 1.0)
            .collect()
    }

    #[test]
    fn preserves_samples_across_wraparound() {
        let ring = Ring::new();
        let mut out = vec![0.0; 512 * CHANNELS];
        for block in 0..100 {
            let input = ramp(block * 512, 512);
            ring.write(block * 512, &input);
            ring.read(block * 512, &mut out);
            assert_eq!(out, input);
        }
    }

    #[test]
    fn returns_silence_when_writer_stops() {
        let ring = Ring::new();
        ring.write(0, &ramp(0, 512));
        let mut out = vec![1.0; 512 * CHANNELS];
        ring.read(512, &mut out);
        assert!(out.iter().all(|&s| s == 0.0));
    }

    #[test]
    fn clears_gap_when_writer_resumes() {
        let ring = Ring::new();
        ring.write(0, &ramp(0, FRAMES));
        ring.write(FRAMES as i64 + 1000, &ramp(0, 512));
        let mut out = vec![1.0; 1000 * CHANNELS];
        ring.read(FRAMES as i64, &mut out);
        assert!(out.iter().all(|&s| s == 0.0));
    }
}
