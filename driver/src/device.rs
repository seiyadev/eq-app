//! Estado de la salida virtual: reloj, volumen y dueño.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering::Relaxed};

/// Frames entre dos marcas de tiempo del reloj.
pub const CLOCK_PERIOD: u32 = 16384;
pub const SAMPLE_RATES: [f64; 6] = [44100.0, 48000.0, 88200.0, 96000.0, 176400.0, 192000.0];
pub const MIN_DB: f32 = -64.0;

pub struct Device {
    sample_rate: AtomicU64,
    anchor: AtomicU64,
    clock_seed: AtomicU64,
    volume: AtomicU32,
    pub muted: AtomicBool,
    running: Mutex<u32>,
    /// Proceso de la app que lee el audio; 0 si no hay ninguno.
    owner: AtomicI32,
    /// Clientes conectados: (cliente, proceso). Un proceso puede tener varios.
    clients: Mutex<Vec<(u32, i32)>>,
}

pub static DEVICE: Device = Device::new();

impl Device {
    const fn new() -> Self {
        Self {
            sample_rate: AtomicU64::new(48000f64.to_bits()),
            anchor: AtomicU64::new(0),
            clock_seed: AtomicU64::new(1),
            volume: AtomicU32::new(1f32.to_bits()),
            muted: AtomicBool::new(false),
            running: Mutex::new(0),
            owner: AtomicI32::new(0),
            clients: Mutex::new(Vec::new()),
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

    /// Sin la app nadie reproduce el audio, así que la salida se oculta.
    pub fn is_visible(&self) -> bool {
        self.owner.load(Relaxed) != 0
    }

    pub fn claim(&self, pid: i32) {
        self.owner.store(pid, Relaxed);
    }

    pub fn add_client(&self, client: u32, pid: i32) {
        self.clients.lock().unwrap().push((client, pid));
    }

    pub fn remove_client(&self, client: u32) {
        self.clients.lock().unwrap().retain(|&(id, _)| id != client);
    }

    /// El dueño, si ya no tiene ningún cliente conectado.
    pub fn missing_owner(&self) -> Option<i32> {
        let owner = self.owner.load(Relaxed);
        let connected = self
            .clients
            .lock()
            .unwrap()
            .iter()
            .any(|&(_, pid)| pid == owner);
        (owner != 0 && !connected).then_some(owner)
    }

    /// Devuelve `true` si `pid` seguía siendo el dueño ausente.
    pub fn release(&self, pid: i32) -> bool {
        self.missing_owner() == Some(pid)
            && self
                .owner
                .compare_exchange(pid, 0, Relaxed, Relaxed)
                .is_ok()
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
}

fn last_period(elapsed_ticks: u64, ticks_per_frame: f64) -> (f64, u64) {
    let ticks_per_period = ticks_per_frame * CLOCK_PERIOD as f64;
    let periods = (elapsed_ticks as f64 / ticks_per_period).floor();
    (
        periods * CLOCK_PERIOD as f64,
        (periods * ticks_per_period) as u64,
    )
}

// El oído percibe el volumen en escala logarítmica; la raíz da más recorrido útil
pub fn scalar_to_db(scalar: f32) -> f32 {
    MIN_DB * (1.0 - scalar.clamp(0.0, 1.0).sqrt())
}

pub fn db_to_scalar(db: f32) -> f32 {
    (1.0 - db.clamp(MIN_DB, 0.0) / MIN_DB).powi(2)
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
    fn volume_curve_round_trips() {
        for scalar in [0.0, 0.1, 0.5, 0.9, 1.0] {
            assert!((db_to_scalar(scalar_to_db(scalar)) - scalar).abs() < 1e-5);
        }
    }

    #[test]
    fn clock_does_not_accumulate_drift() {
        // 24 MHz a 44.1 kHz durante 10 horas
        let ticks_per_frame = 24e6 / 44100.0;
        let (sample, ticks) = last_period(24_000_000 * 36_000, ticks_per_frame);
        assert_eq!(sample % CLOCK_PERIOD as f64, 0.0);
        assert!((ticks as f64 / ticks_per_frame - sample).abs() < 0.01);
    }
}
