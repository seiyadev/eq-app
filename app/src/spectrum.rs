//! Espectro de lo que se escucha: cuánta energía hay en cada zona de frecuencias.

use std::f64::consts::PI;

use rtrb::{Consumer, Producer, RingBuffer};

use crate::ui::curve::{MAX_FREQUENCY, MIN_FREQUENCY};

pub const POINTS: usize = 96;
const FLOOR_DB: f64 = -80.0;
/// Bajada por actualización: sin ella, el dibujo parpadea.
const RELEASE_DB: f64 = 1.5;
const QUEUE: usize = 1 << 16;

/// Lado de audio: no reserva memoria ni espera.
pub struct Probe(Producer<f32>);

impl Probe {
    /// Con el panel cerrado nadie lee; al llenarse la cola, lo nuevo se descarta.
    pub fn listen(&mut self, block: &[f32]) {
        for frame in block.as_chunks::<2>().0 {
            if self.0.push((frame[0] + frame[1]) / 2.0).is_err() {
                return;
            }
        }
    }
}

/// Lado de la UI.
pub struct Analyzer {
    receiver: Consumer<f32>,
    rate: f64,
    window: Vec<f64>,
    recent: Vec<f32>,
    levels_db: [f64; POINTS],
}

pub fn create(rate: f64) -> (Probe, Analyzer) {
    let (sender, receiver) = RingBuffer::new(QUEUE);
    // Unos 170 ms: distingue los graves sin que el dibujo se retrase
    let size = ((rate * 0.12) as usize).next_power_of_two();
    let analyzer = Analyzer {
        receiver,
        rate,
        window: (0..size)
            .map(|i| 0.5 - 0.5 * (2.0 * PI * i as f64 / size as f64).cos())
            .collect(),
        recent: vec![0.0; size],
        levels_db: [FLOOR_DB; POINTS],
    };
    (Probe(sender), analyzer)
}

impl Analyzer {
    /// Niveles de 0 a 1, repartidos por octavas entre 20 Hz y 20 kHz.
    pub fn update(&mut self) -> [f64; POINTS] {
        let available = self.receiver.slots();
        if let Ok(chunk) = self.receiver.read_chunk(available) {
            let size = self.recent.len();
            self.recent.extend(chunk);
            self.recent.drain(..self.recent.len() - size);
        }
        let power = self.power();
        let ratio = MAX_FREQUENCY / MIN_FREQUENCY;
        let bin = |edge: usize| {
            let frequency = MIN_FREQUENCY * ratio.powf(edge as f64 / POINTS as f64);
            frequency * self.recent.len() as f64 / self.rate
        };
        for (index, level) in self.levels_db.iter_mut().enumerate() {
            let energy = energy_between(&power, bin(index), bin(index + 1));
            let now = 10.0 * energy.max(1e-12).log10();
            *level = now.max(*level - RELEASE_DB).max(FLOOR_DB);
        }
        self.levels_db
            .map(|level| (1.0 - level / FLOOR_DB).clamp(0.0, 1.0))
    }

    /// Energía por frecuencia; un tono a volumen máximo suma 1.
    fn power(&self) -> Vec<f64> {
        let mut data: Vec<[f64; 2]> = self
            .recent
            .iter()
            .zip(&self.window)
            .map(|(sample, window)| [*sample as f64 * window, 0.0])
            .collect();
        fft(&mut data);
        let size = data.len() as f64;
        let scale = 4.0 / (size * self.window.iter().map(|w| w * w).sum::<f64>());
        data[..data.len() / 2]
            .iter()
            .map(|[re, im]| (re * re + im * im) * scale)
            .collect()
    }
}

/// En graves, una zona es más angosta que una frecuencia medida: se toma su fracción.
fn energy_between(power: &[f64], from: f64, to: f64) -> f64 {
    // Cada medición `i` cubre desde `i - 0.5` hasta `i + 0.5`
    let (from, to) = (from + 0.5, (to + 0.5).min(power.len() as f64));
    (from as usize..to.ceil() as usize)
        .map(|i| power[i] * (to.min(i as f64 + 1.0) - from.max(i as f64)).max(0.0))
        .sum()
}

/// Transformada de Fourier (Cooley-Tukey); el tamaño debe ser potencia de 2.
fn fft(data: &mut [[f64; 2]]) {
    let size = data.len();
    let shift = usize::BITS - size.trailing_zeros();
    for i in 0..size {
        let j = i.reverse_bits() >> shift;
        if i < j {
            data.swap(i, j);
        }
    }
    let mut half = 1;
    while half < size {
        let turns: Vec<[f64; 2]> = (0..half)
            .map(|i| {
                let (sin, cos) = (-PI * i as f64 / half as f64).sin_cos();
                [cos, sin]
            })
            .collect();
        for group in data.chunks_exact_mut(half * 2) {
            let (low, high) = group.split_at_mut(half);
            for ((a, b), [cos, sin]) in low.iter_mut().zip(high).zip(&turns) {
                let turned = [b[0] * cos - b[1] * sin, b[0] * sin + b[1] * cos];
                *b = [a[0] - turned[0], a[1] - turned[1]];
                *a = [a[0] + turned[0], a[1] + turned[1]];
            }
        }
        half *= 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn levels(rate: f64, signal: impl Fn(f64) -> f64) -> [f64; POINTS] {
        let (mut probe, mut analyzer) = create(rate);
        let block: Vec<f32> = (0..analyzer.recent.len())
            .flat_map(|i| [signal(i as f64 / rate) as f32; 2])
            .collect();
        probe.listen(&block);
        analyzer.update()
    }

    #[test]
    fn a_tone_shows_at_its_frequency_and_level() {
        for rate in [44100.0, 48000.0, 192000.0] {
            for (frequency, gain) in [(60.0, 1.0), (1000.0, 0.1), (15000.0, 0.5)] {
                let levels = levels(rate, |t| gain * (2.0 * PI * frequency * t).sin());
                let peak = (0..POINTS)
                    .max_by(|&a, &b| levels[a].total_cmp(&levels[b]))
                    .unwrap();
                let position = (frequency / MIN_FREQUENCY).ln()
                    / (MAX_FREQUENCY / MIN_FREQUENCY).ln()
                    * POINTS as f64;
                assert!((peak as f64 + 0.5 - position).abs() <= 1.5, "{frequency}");
                // Un tono grave se reparte entre varias zonas
                let db = (levels[peak] - 1.0) * -FLOOR_DB;
                let expected = 20.0 * f64::log10(gain);
                let tolerance = if frequency < 100.0 { 9.0 } else { 3.5 };
                assert!((db - expected).abs() < tolerance, "{frequency} Hz: {db}");
            }
        }
    }

    #[test]
    fn silence_is_empty_and_levels_fall_smoothly() {
        assert_eq!(levels(48000.0, |_| 0.0), [0.0; POINTS]);
        let (mut probe, mut analyzer) = create(48000.0);
        let peak = |levels: [f64; POINTS]| levels.into_iter().fold(0.0, f64::max);
        let tone: Vec<f32> = (0..20000)
            .flat_map(|i| [(i as f32 * 0.13).sin(); 2])
            .collect();
        probe.listen(&tone);
        let loud = peak(analyzer.update());
        assert!(loud > 0.9);
        probe.listen(&[0.0; 40000]);
        let next = peak(analyzer.update());
        assert!(next < loud && next > loud - 0.03);
    }

    #[test]
    fn a_full_queue_does_not_block() {
        let (mut probe, _analyzer) = create(48000.0);
        probe.listen(&vec![0.1; QUEUE * 4]);
    }
}
