//! Estado de la salida virtual: reloj, volumen y transporte de audio.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};

use crate::ring::{CHANNELS, FRAMES, Ring};

pub const SAMPLE_RATES: [f64; 6] = [44100.0, 48000.0, 88200.0, 96000.0, 176400.0, 192000.0];
pub const MIN_DB: f32 = -64.0;

pub struct Device {
    ring: Ring,
    sample_rate: AtomicU64,
    anchor: AtomicU64,
    clock_seed: AtomicU64,
    volume: AtomicU32,
    applied_gain: AtomicU32,
    pub muted: AtomicBool,
    running: Mutex<u32>,
}

pub static DEVICE: Device = Device::new();

impl Device {
    const fn new() -> Self {
        Self {
            ring: Ring::new(),
            sample_rate: AtomicU64::new(48000f64.to_bits()),
            anchor: AtomicU64::new(0),
            clock_seed: AtomicU64::new(1),
            // A la mitad: evita un susto con audífonos la primera vez
            volume: AtomicU32::new(0.5f32.to_bits()),
            applied_gain: AtomicU32::new(0),
            muted: AtomicBool::new(false),
            running: Mutex::new(0),
        }
    }

    pub fn sample_rate(&self) -> f64 {
        f64::from_bits(self.sample_rate.load(Relaxed))
    }

    /// Solo con el audio detenido por el host.
    pub fn set_sample_rate(&self, rate: f64) {
        self.sample_rate.store(rate.to_bits(), Relaxed);
        self.restart_clock();
        self.clock_seed.fetch_add(1, Relaxed);
    }

    pub fn volume(&self) -> f32 {
        f32::from_bits(self.volume.load(Relaxed))
    }

    pub fn set_volume(&self, scalar: f32) {
        if !scalar.is_nan() {
            self.volume.store(scalar.clamp(0.0, 1.0).to_bits(), Relaxed);
        }
    }

    pub fn is_running(&self) -> bool {
        *self.running.lock().unwrap() > 0
    }

    pub fn start(&self) {
        let mut running = self.running.lock().unwrap();
        if *running == 0 {
            self.restart_clock();
        }
        *running += 1;
    }

    pub fn stop(&self) {
        let mut running = self.running.lock().unwrap();
        *running = running.saturating_sub(1);
    }

    fn restart_clock(&self) {
        self.ring.reset();
        self.anchor.store(host_time(), Relaxed);
    }

    /// Último múltiplo del periodo que ya pasó: (muestra, hora del host, semilla).
    pub fn zero_timestamp(&self) -> (f64, u64, u64) {
        let anchor = self.anchor.load(Relaxed);
        let (sample, elapsed) = last_period(
            host_time().saturating_sub(anchor),
            host_ticks_per_second() / self.sample_rate(),
        );
        (sample, anchor + elapsed, self.clock_seed.load(Relaxed))
    }

    pub fn write(&self, start: i64, buffer: &mut [f32]) {
        let target = if self.muted.load(Relaxed) {
            0.0
        } else {
            scalar_to_gain(self.volume())
        };
        let previous = f32::from_bits(self.applied_gain.swap(target.to_bits(), Relaxed));
        ramp_gain(buffer, previous, target);
        self.ring.write(start, buffer);
    }

    pub fn read(&self, start: i64, buffer: &mut [f32]) {
        self.ring.read(start, buffer);
    }
}

fn last_period(elapsed_ticks: u64, ticks_per_frame: f64) -> (f64, u64) {
    let ticks_per_period = ticks_per_frame * FRAMES as f64;
    let periods = (elapsed_ticks as f64 / ticks_per_period).floor();
    (periods * FRAMES as f64, (periods * ticks_per_period) as u64)
}

/// Cambia el volumen de forma gradual; un salto brusco suena como clic.
fn ramp_gain(buffer: &mut [f32], from: f32, to: f32) {
    let frames = buffer.len() / CHANNELS;
    let step = (to - from) / frames.max(1) as f32;
    for (i, frame) in buffer.as_chunks_mut::<CHANNELS>().0.iter_mut().enumerate() {
        let gain = if from == to {
            to
        } else {
            from + step * (i + 1) as f32
        };
        for sample in frame {
            *sample *= gain;
        }
    }
}

// El oído percibe el volumen en escala logarítmica; la raíz da más recorrido útil
pub fn scalar_to_db(scalar: f32) -> f32 {
    MIN_DB * (1.0 - scalar.clamp(0.0, 1.0).sqrt())
}

pub fn db_to_scalar(db: f32) -> f32 {
    (1.0 - db.clamp(MIN_DB, 0.0) / MIN_DB).powi(2)
}

fn scalar_to_gain(scalar: f32) -> f32 {
    if scalar <= 0.0 {
        0.0
    } else {
        10f32.powf(scalar_to_db(scalar) / 20.0)
    }
}

#[repr(C)]
struct TimebaseInfo {
    numer: u32,
    denom: u32,
}

unsafe extern "C" {
    fn mach_absolute_time() -> u64;
    fn mach_timebase_info(info: *mut TimebaseInfo) -> i32;
}

fn host_time() -> u64 {
    unsafe { mach_absolute_time() }
}

fn host_ticks_per_second() -> f64 {
    let mut info = TimebaseInfo { numer: 0, denom: 0 };
    unsafe { mach_timebase_info(&mut info) };
    1e9 * info.denom as f64 / info.numer as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_volume_is_bit_exact() {
        let original: Vec<f32> = (0..1024).map(|i| (i as f32 * 0.1).sin()).collect();
        let mut buffer = original.clone();
        ramp_gain(&mut buffer, scalar_to_gain(1.0), scalar_to_gain(1.0));
        assert_eq!(buffer, original);
    }

    #[test]
    fn volume_curve_round_trips() {
        for scalar in [0.0, 0.1, 0.5, 0.9, 1.0] {
            assert!((db_to_scalar(scalar_to_db(scalar)) - scalar).abs() < 1e-5);
        }
        assert_eq!(scalar_to_gain(0.0), 0.0);
    }

    #[test]
    fn clock_does_not_accumulate_drift() {
        // 24 MHz a 44.1 kHz durante 10 horas
        let ticks_per_frame = 24e6 / 44100.0;
        let (sample, ticks) = last_period(24_000_000 * 36_000, ticks_per_frame);
        assert_eq!(sample % FRAMES as f64, 0.0);
        assert!((ticks as f64 / ticks_per_frame - sample).abs() < 0.01);
    }
}
