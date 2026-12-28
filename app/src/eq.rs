//! EQ paramétrico: cada banda es un filtro biquad (Audio EQ Cookbook, R. Bristow-Johnson).

use std::f64::consts::PI;

use rtrb::{Consumer, Producer, RingBuffer};
use serde::{Deserialize, Serialize};

pub const MAX_BANDS: usize = 32;
const CHANNELS: usize = 2;
const FADE_SECONDS: f64 = 0.03;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BandKind {
    Peak,
    LowShelf,
    HighShelf,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Band {
    pub kind: BandKind,
    pub frequency: f64,
    pub gain_db: f64,
    pub q: f64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Settings {
    pub bypass: bool,
    pub preamp_db: f64,
    pub bands: Vec<Band>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
}

impl Biquad {
    const IDENTITY: Self = Self {
        b: [1.0, 0.0, 0.0],
        a: [0.0; 2],
    };

    fn new(band: &Band, rate: f64) -> Self {
        // Por encima de la mitad de la frecuencia de muestreo no hay audio que filtrar
        let w = 2.0 * PI * band.frequency.clamp(1.0, rate * 0.49) / rate;
        let (sin, cos) = w.sin_cos();
        let alpha = sin / (2.0 * band.q.max(0.01));
        let a = 10f64.powf(band.gain_db / 40.0);
        let (b, d) = match band.kind {
            BandKind::Peak => (
                [1.0 + alpha * a, -2.0 * cos, 1.0 - alpha * a],
                [1.0 + alpha / a, -2.0 * cos, 1.0 - alpha / a],
            ),
            BandKind::LowShelf => shelf(a, cos, alpha, 1.0),
            BandKind::HighShelf => shelf(a, cos, alpha, -1.0),
        };
        Self {
            b: b.map(|x| x / d[0]),
            a: [d[1] / d[0], d[2] / d[0]],
        }
    }

    fn gain(&self, w: f64) -> f64 {
        let magnitude = |c: [f64; 3]| {
            let re = c[0] + c[1] * w.cos() + c[2] * (2.0 * w).cos();
            let im = c[1] * w.sin() + c[2] * (2.0 * w).sin();
            re.hypot(im)
        };
        magnitude(self.b) / magnitude([1.0, self.a[0], self.a[1]])
    }
}

/// `side` es 1 para graves y -1 para agudos: una es el espejo de la otra.
fn shelf(a: f64, cos: f64, alpha: f64, side: f64) -> ([f64; 3], [f64; 3]) {
    let (plus, minus, slope) = (a + 1.0, a - 1.0, 2.0 * a.sqrt() * alpha);
    let c = side * cos;
    (
        [
            a * (plus - minus * c + slope),
            side * 2.0 * a * (minus - plus * c),
            a * (plus - minus * c - slope),
        ],
        [
            plus + minus * c + slope,
            side * -2.0 * (minus + plus * c),
            plus + minus * c - slope,
        ],
    )
}

/// Filtros ya calculados; tamaño fijo para enviarlos sin reservar memoria.
#[derive(Clone, Copy)]
struct Program {
    preamp: f64,
    count: usize,
    filters: [Biquad; MAX_BANDS],
}

impl Program {
    const FLAT: Self = Self {
        preamp: 1.0,
        count: 0,
        filters: [Biquad::IDENTITY; MAX_BANDS],
    };

    fn new(settings: &Settings, rate: f64) -> Self {
        let mut program = Self::FLAT;
        if settings.bypass {
            return program;
        }
        program.preamp = db_to_gain(settings.preamp_db);
        program.count = settings.bands.len().min(MAX_BANDS);
        for (filter, band) in program.filters.iter_mut().zip(&settings.bands) {
            *filter = Biquad::new(band, rate);
        }
        program
    }
}

fn db_to_gain(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

/// Respuesta total en dB a una frecuencia; es la curva que dibuja la UI.
#[cfg_attr(not(test), expect(dead_code, reason = "la usará la UI"))]
pub fn response_db(settings: &Settings, rate: f64, frequency: f64) -> f64 {
    let program = Program::new(settings, rate);
    let w = 2.0 * PI * frequency / rate;
    let gain: f64 = program.filters[..program.count]
        .iter()
        .map(|f| f.gain(w))
        .product();
    20.0 * (gain * program.preamp).log10()
}

/// Lado de la UI: calcula los filtros y los envía al hilo de audio.
pub struct Controller {
    rate: f64,
    sender: Producer<Program>,
}

impl Controller {
    /// Devuelve `false` si el hilo de audio aún no consume los cambios anteriores.
    pub fn apply(&mut self, settings: &Settings) -> bool {
        self.sender.push(Program::new(settings, self.rate)).is_ok()
    }
}

/// Filtros con su memoria por canal.
struct Bank {
    program: Program,
    state: [[[f64; 2]; CHANNELS]; MAX_BANDS],
}

impl Bank {
    fn new(program: Program) -> Self {
        Self {
            program,
            state: [[[0.0; 2]; CHANNELS]; MAX_BANDS],
        }
    }

    fn run(&mut self, frame: [f32; CHANNELS]) -> [f64; CHANNELS] {
        let mut channel = 0;
        frame.map(|sample| {
            let mut x = sample as f64 * self.program.preamp;
            let filters = &self.program.filters[..self.program.count];
            for (filter, state) in filters.iter().zip(&mut self.state) {
                let s = &mut state[channel];
                let y = filter.b[0] * x + s[0];
                s[0] = filter.b[1] * x - filter.a[0] * y + s[1];
                s[1] = filter.b[2] * x - filter.a[1] * y;
                x = y;
            }
            channel += 1;
            x
        })
    }
}

/// Lado de audio: no reserva memoria ni usa locks.
pub struct Processor {
    receiver: Consumer<Program>,
    active: Bank,
    // Filtros nuevos que entran con un fundido, para no generar clics
    next: Bank,
    fade_position: usize,
    fade_frames: usize,
}

pub fn create(settings: &Settings, rate: f64) -> (Controller, Processor) {
    let (sender, receiver) = RingBuffer::new(64);
    let program = Program::new(settings, rate);
    let fade_frames = (rate * FADE_SECONDS) as usize;
    let processor = Processor {
        receiver,
        active: Bank::new(program),
        next: Bank::new(program),
        fade_position: fade_frames,
        fade_frames,
    };
    (Controller { rate, sender }, processor)
}

impl Processor {
    pub fn process(&mut self, block: &mut [f32]) {
        // Un cambio que llega a mitad de un fundido espera a que termine
        if self.fade_position == self.fade_frames {
            let mut latest = None;
            while let Ok(program) = self.receiver.pop() {
                latest = Some(program);
            }
            if let Some(program) = latest {
                self.next = Bank::new(program);
                self.fade_position = 0;
            }
        }

        let frames = block.as_chunks_mut::<CHANNELS>().0;
        let fading = (self.fade_frames - self.fade_position).min(frames.len());
        let (fade, steady) = frames.split_at_mut(fading);
        for frame in fade {
            self.fade_position += 1;
            let progress = self.fade_position as f64 / self.fade_frames as f64;
            let mix = 0.5 - 0.5 * (PI * progress).cos();
            let (old, new) = (self.active.run(*frame), self.next.run(*frame));
            for (channel, sample) in frame.iter_mut().enumerate() {
                *sample = (old[channel] + (new[channel] - old[channel]) * mix) as f32;
            }
            if self.fade_position == self.fade_frames {
                std::mem::swap(&mut self.active, &mut self.next);
            }
        }
        for frame in steady {
            *frame = self.active.run(*frame).map(|sample| sample as f32);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48000.0;

    fn band(kind: BandKind, frequency: f64, gain_db: f64, q: f64) -> Band {
        Band {
            kind,
            frequency,
            gain_db,
            q,
        }
    }

    fn single(band: Band) -> Settings {
        Settings {
            bands: vec![band],
            ..Default::default()
        }
    }

    /// Curva del filtro analógico original, calculada sin usar los biquads.
    fn analog_db(band: &Band, rate: f64, frequency: f64) -> f64 {
        let warp = |f: f64| (PI * f / rate).tan();
        let w = warp(frequency) / warp(band.frequency);
        let a = 10f64.powf(band.gain_db / 40.0);
        let k = a.sqrt() / band.q;
        let (numerator, denominator) = match band.kind {
            BandKind::Peak => (
                (1.0 - w * w).hypot(w * a / band.q),
                (1.0 - w * w).hypot(w / (a * band.q)),
            ),
            BandKind::LowShelf => (a * (a - w * w).hypot(k * w), (1.0 - a * w * w).hypot(k * w)),
            BandKind::HighShelf => (a * (1.0 - a * w * w).hypot(k * w), (a - w * w).hypot(k * w)),
        };
        20.0 * (numerator / denominator).log10()
    }

    /// Mide la ganancia real pasando un tono por el procesador.
    fn measured_db(settings: &Settings, rate: f64, frequency: f64) -> f64 {
        let (_controller, mut processor) = create(settings, rate);
        let frames = rate as usize;
        let mut block: Vec<f32> = (0..frames)
            .flat_map(|i| [(0.1 * (2.0 * PI * frequency * i as f64 / rate).sin()) as f32; 2])
            .collect();
        processor.process(&mut block);
        // La segunda mitad ya no tiene el transitorio inicial
        let tail = &block.as_chunks::<2>().0[frames / 2..];
        let rms =
            (tail.iter().map(|f| (f[0] as f64).powi(2)).sum::<f64>() / tail.len() as f64).sqrt();
        20.0 * (rms / (0.1 / 2f64.sqrt())).log10()
    }

    #[test]
    fn matches_analog_curve_and_measured_audio() {
        for rate in [44100.0, 48000.0, 192000.0] {
            for kind in [BandKind::Peak, BandKind::LowShelf, BandKind::HighShelf] {
                for (center, gain, q) in
                    [(105.0, 6.5, 0.7), (3000.0, -8.0, 2.0), (9000.0, 4.0, 1.4)]
                {
                    let band = band(kind, center, gain, q);
                    let settings = single(band);
                    for frequency in [40.0, 100.0, 1000.0, 3000.0, 10000.0, 18000.0] {
                        let expected = analog_db(&band, rate, frequency);
                        let curve = response_db(&settings, rate, frequency);
                        assert!((curve - expected).abs() < 1e-6, "{band:?} {frequency} Hz");
                        let measured = measured_db(&settings, rate, frequency);
                        assert!(
                            (measured - expected).abs() < 0.01,
                            "{band:?} {frequency} Hz: {measured}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn shelves_and_peak_reach_their_gain() {
        let at =
            |kind, frequency| response_db(&single(band(kind, 1000.0, 6.0, 0.7)), RATE, frequency);
        assert!((at(BandKind::Peak, 1000.0) - 6.0).abs() < 1e-9);
        assert!((at(BandKind::LowShelf, 1.0) - 6.0).abs() < 0.01);
        assert!((at(BandKind::LowShelf, 1000.0) - 3.0).abs() < 1e-9);
        assert!(at(BandKind::LowShelf, 20000.0).abs() < 0.01);
        assert!((at(BandKind::HighShelf, 23900.0) - 6.0).abs() < 0.01);
        assert!(at(BandKind::HighShelf, 1.0).abs() < 0.01);
    }

    #[test]
    fn bands_and_preamp_add_up() {
        let peak = band(BandKind::Peak, 1000.0, 5.0, 1.0);
        let settings = Settings {
            preamp_db: -7.0,
            bands: vec![peak, peak],
            ..Default::default()
        };
        assert!((response_db(&settings, RATE, 1000.0) - 3.0).abs() < 1e-9);
        assert!((measured_db(&settings, RATE, 1000.0) - 3.0).abs() < 0.01);
    }

    #[test]
    fn bypass_is_bit_exact() {
        let settings = Settings {
            bypass: true,
            preamp_db: -6.0,
            bands: vec![band(BandKind::Peak, 1000.0, 9.0, 1.0)],
        };
        let original: Vec<f32> = (0..4096).map(|i| (i as f32 * 0.37).sin()).collect();
        let mut block = original.clone();
        create(&settings, RATE).1.process(&mut block);
        assert_eq!(block, original);
    }

    #[test]
    fn live_changes_do_not_click() {
        let tone = |i: usize| (0.25 * (2.0 * PI * 200.0 * i as f64 / RATE).sin()) as f32;
        let low = single(band(BandKind::LowShelf, 100.0, -12.0, 0.7));
        let high = Settings {
            preamp_db: -3.0,
            bands: vec![band(BandKind::Peak, 200.0, 12.0, 3.0); 2],
            ..Default::default()
        };
        // Referencia: el mayor salto entre muestras con el EQ más fuerte y sin cambios
        let steepest = |samples: &[f32]| {
            samples
                .windows(2)
                .map(|pair| (pair[1] - pair[0]).abs())
                .fold(0.0, f32::max)
        };
        let run = |switch: bool| {
            let (mut controller, mut processor) = create(&high, RATE);
            let mut output: Vec<f32> = Vec::new();
            for block_index in 0..400 {
                if switch && block_index % 7 == 0 {
                    let settings = if block_index % 2 == 0 { &low } else { &high };
                    assert!(controller.apply(settings));
                }
                let mut block: Vec<f32> = (0..512)
                    .flat_map(|i| [tone(block_index * 512 + i); 2])
                    .collect();
                processor.process(&mut block);
                output.extend(block.iter().step_by(2));
            }
            output
        };
        let changing = run(true);
        assert!(changing.iter().all(|sample| sample.is_finite()));
        assert!(steepest(&changing) <= steepest(&run(false)) * 1.1);
    }

    #[test]
    fn last_change_wins_after_a_fast_drag() {
        let settings = |gain| single(band(BandKind::Peak, 1000.0, gain, 1.0));
        let (mut controller, mut processor) = create(&settings(0.0), RATE);
        let mut index = 0;
        let mut output: Vec<f32> = Vec::new();
        for step in 0..200 {
            if step < 50 {
                assert!(controller.apply(&settings(step as f64 / 49.0 * 6.0)));
            }
            let mut block: Vec<f32> = (0..256)
                .flat_map(|i| {
                    [(0.1 * (2.0 * PI * 1000.0 * (index + i) as f64 / RATE).sin()) as f32; 2]
                })
                .collect();
            index += 256;
            processor.process(&mut block);
            output = block;
        }
        let peak = output
            .iter()
            .fold(0f32, |peak, sample| peak.max(sample.abs()));
        assert!((20.0 * (peak / 0.1).log10() - 6.0).abs() < 0.05);
    }

    #[test]
    fn full_program_runs_well_within_real_time() {
        let settings = Settings {
            bands: vec![band(BandKind::Peak, 1000.0, 3.0, 1.0); MAX_BANDS],
            ..Default::default()
        };
        let (_controller, mut processor) = create(&settings, 192000.0);
        let mut block = vec![0.1; 192000 * 2];
        let start = std::time::Instant::now();
        processor.process(&mut block);
        println!(
            "1 s de audio a 192 kHz con {MAX_BANDS} bandas: {:?}",
            start.elapsed()
        );
        assert!(start.elapsed().as_secs_f64() < 0.5);
    }
}
