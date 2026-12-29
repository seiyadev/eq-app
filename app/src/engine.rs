//! Captura lo que suena en la salida virtual y lo lleva al dispositivo real.

use std::ffi::CStr;
use std::ptr::NonNull;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::thread::sleep;
use std::time::Duration;

use objc2::AllocAnyThread;
use objc2_core_audio::*;
use objc2_core_foundation::{CFArray, CFDictionary, CFNumber, CFString, CFType};
use objc2_foundation::{NSArray, NSString};

use crate::hal::{self, DeviceId, IoProc, Result, check};

pub const VIRTUAL_UID: &str = "dev.seiyadev.eq-app.device";
pub const BRIDGE_UID: &str = "dev.seiyadev.eq-app.bridge";
const CHANNELS: usize = 2;
const MAX_FRAMES: usize = 16384;
const MACH_RCV_TIMED_OUT: i32 = 0x1000_4003;
const PERMISSION_ATTEMPTS: u32 = 5;

pub struct Engine {
    // El orden importa: primero se detiene el audio y luego se destruye el dispositivo
    _io: IoProc,
    _aggregate: Aggregate,
    _tap: Tap,
}

impl Engine {
    /// `process` recibe estéreo intercalado y corre en el hilo de audio.
    pub fn start(
        virtual_device: DeviceId,
        output: DeviceId,
        rate: f64,
        process: impl FnMut(&mut [f32]) + Send + 'static,
    ) -> Result<Self> {
        Self::with_tap(Tap::new()?, virtual_device, output, rate, process)
    }

    fn with_tap(
        tap: Tap,
        virtual_device: DeviceId,
        output: DeviceId,
        rate: f64,
        mut process: impl FnMut(&mut [f32]) + Send + 'static,
    ) -> Result<Self> {
        match_sample_rate(virtual_device, rate)?;
        let aggregate = Aggregate::new(&hal::uid(output)?, &tap)?;
        let mut block = vec![0.0; MAX_FRAMES * CHANNELS];
        let io = IoProc::start(aggregate.0, move |inputs, outputs| {
            // El tap es la última entrada, tras las que tenga la salida real
            let (Some(input), Some(output)) = (inputs.last(), outputs.first_mut()) else {
                return;
            };
            let output_channels = output.mNumberChannels as usize;
            let (input, output) = unsafe { (hal::samples(input), hal::samples_mut(output)) };
            let length = input.len().min(block.len());
            let block = &mut block[..length];
            block.copy_from_slice(&input[..length]);
            process(block);
            write_output(block, output, output_channels);
        })?;
        Ok(Self {
            _io: io,
            _aggregate: aggregate,
            _tap: tap,
        })
    }
}

fn write_output(block: &[f32], output: &mut [f32], channels: usize) {
    if channels == 0 {
        return;
    }
    let frames = block.as_chunks::<CHANNELS>().0;
    for (frame, out) in frames.iter().zip(output.chunks_exact_mut(channels)) {
        if channels == 1 {
            out[0] = (frame[0] + frame[1]) / 2.0;
        } else {
            out[..CHANNELS].copy_from_slice(frame);
        }
    }
}

/// Con la misma frecuencia nominal, solo queda corregir la deriva entre relojes.
pub fn match_sample_rate(device: DeviceId, rate: f64) -> Result<()> {
    if hal::sample_rate(device)? == rate {
        return Ok(());
    }
    hal::set_sample_rate(device, rate)?;
    // El cambio es asíncrono
    for _ in 0..100 {
        if hal::sample_rate(device)? == rate {
            return Ok(());
        }
        sleep(Duration::from_millis(20));
    }
    Err(hal::Error(kAudioHardwareNotReadyError))
}

/// Copia de lo que las apps envían a la salida virtual. No usa el micrófono.
struct Tap {
    id: AudioObjectID,
    uid: String,
}

impl Tap {
    /// La primera vez espera a que la persona responda al aviso de permiso.
    fn new() -> Result<Self> {
        let description = unsafe {
            CATapDescription::initExcludingProcesses_andDeviceUID_withStream(
                CATapDescription::alloc(),
                &NSArray::new(),
                &NSString::from_str(VIRTUAL_UID),
                0,
            )
        };
        Self::create(&description)
    }

    fn create(description: &CATapDescription) -> Result<Self> {
        unsafe { description.setPrivate(true) };
        let uid = unsafe { description.UUID() }.UUIDString().to_string();
        let mut id = 0;
        check(unsafe { AudioHardwareCreateProcessTap(Some(description), &mut id) })?;
        Ok(Self { id, uid })
    }
}

impl Drop for Tap {
    fn drop(&mut self) {
        unsafe { AudioHardwareDestroyProcessTap(self.id) };
    }
}

/// Sin permiso, macOS entrega silencio en vez de un error. Para distinguirlo se
/// envía una señal a la salida virtual, que nadie oye, y se comprueba que vuelva.
pub fn can_capture(virtual_device: DeviceId, output: DeviceId) -> Result<bool> {
    let heard = Arc::new(AtomicBool::new(false));
    let flag = heard.clone();
    let rate = hal::sample_rate(output)?;
    let listen = move |block: &mut [f32]| {
        if block.iter().any(|sample| *sample != 0.0) {
            flag.store(true, Relaxed);
        }
        block.fill(0.0);
    };
    let mut attempts = 0;
    let _engine = loop {
        match Engine::start(virtual_device, output, rate, listen.clone()) {
            // El aviso de permiso sigue abierto
            Err(hal::Error(MACH_RCV_TIMED_OUT)) if attempts < PERMISSION_ATTEMPTS => attempts += 1,
            result => break result?,
        }
    };
    let _signal = IoProc::start(virtual_device, |_, outputs| {
        for output in outputs {
            unsafe { hal::samples_mut(output) }.fill(0.1);
        }
    })?;
    for _ in 0..100 {
        if heard.load(Relaxed) {
            return Ok(true);
        }
        sleep(Duration::from_millis(20));
    }
    Ok(false)
}

/// Dispositivo privado que une la salida real y el tap en un solo ciclo de audio.
struct Aggregate(DeviceId);

impl Aggregate {
    fn new(output_uid: &str, tap: &Tap) -> Result<Self> {
        let number = |value: u32| CFNumber::new_i32(value as i32);
        // Core Audio ignora en silencio los CFBoolean: aquí todo va como número
        let yes = number(1);
        let output_uid = CFString::from_str(output_uid);
        // Manda el reloj real: así el DAC recibe muestras a su propio ritmo
        let output = dictionary(&[
            (kAudioSubDeviceUIDKey, &output_uid),
            (kAudioSubDeviceInputChannelsKey, &number(0)),
        ]);
        let tap = dictionary(&[
            (kAudioSubTapUIDKey, &CFString::from_str(&tap.uid)),
            (kAudioSubTapDriftCompensationKey, &yes),
            (
                kAudioSubTapDriftCompensationQualityKey,
                &number(kAudioAggregateDriftCompensationMaxQuality),
            ),
        ]);
        let devices = CFArray::from_objects(&[&*output]);
        let taps = CFArray::from_objects(&[&*tap]);
        // Un UID por proceso evita chocar con otra instancia
        let uid = CFString::from_str(&format!("{BRIDGE_UID}.{}", std::process::id()));
        let description = dictionary(&[
            (kAudioAggregateDeviceUIDKey, &uid),
            (
                kAudioAggregateDeviceNameKey,
                &CFString::from_static_str("eq-app bridge"),
            ),
            (kAudioAggregateDeviceSubDeviceListKey, &devices),
            (kAudioAggregateDeviceTapListKey, &taps),
            (kAudioAggregateDeviceMainSubDeviceKey, &output_uid),
            (kAudioAggregateDeviceIsPrivateKey, &yes),
        ]);
        let mut id = 0;
        check(unsafe {
            AudioHardwareCreateAggregateDevice(description.as_opaque(), NonNull::from(&mut id))
        })?;
        Ok(Self(id))
    }
}

impl Drop for Aggregate {
    fn drop(&mut self) {
        unsafe { AudioHardwareDestroyAggregateDevice(self.0) };
    }
}

fn dictionary(
    entries: &[(&CStr, &CFType)],
) -> objc2_core_foundation::CFRetained<CFDictionary<CFString, CFType>> {
    let keys: Vec<_> = entries
        .iter()
        .map(|(key, _)| CFString::from_str(key.to_str().expect("las claves son ASCII")))
        .collect();
    let keys: Vec<&CFString> = keys.iter().map(|key| &**key).collect();
    let values: Vec<&CFType> = entries.iter().map(|(_, value)| *value).collect();
    CFDictionary::from_slices(&keys, &values)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicU64;

    use objc2_foundation::NSNumber;

    use super::*;

    /// Predice cada muestra de un tono puro; un salto o hueco rompe la predicción.
    struct ClickDetector {
        coefficient: f64,
        previous: [f64; 2],
        error: f64,
    }

    impl ClickDetector {
        fn new(frequency: f64, rate: f64) -> Self {
            let coefficient = 2.0 * (std::f64::consts::TAU * frequency / rate).cos();
            Self {
                coefficient,
                previous: [0.0; 2],
                error: 0.0,
            }
        }

        fn is_click(&mut self, sample: f64) -> bool {
            let expected = self.coefficient * self.previous[0] - self.previous[1];
            self.previous = [sample, self.previous[0]];
            self.error = (sample - expected).abs();
            self.error > 1e-4
        }
    }

    fn tone(index: u64, frequency: f64, rate: f64) -> f64 {
        0.1 * (std::f64::consts::TAU * frequency * index as f64 / rate).sin()
    }

    #[test]
    fn detector_finds_a_single_dropped_sample() {
        let clicks = |indices: &mut dyn Iterator<Item = u64>| {
            let mut detector = ClickDetector::new(997.0, 48000.0);
            indices
                .map(|i| detector.is_click(tone(i, 997.0, 48000.0)))
                .skip(2)
                .filter(|&click| click)
                .count()
        };
        assert_eq!(clicks(&mut (0..48000)), 0);
        for dropped in 1000..1048 {
            assert!(clicks(&mut (0..48000).filter(|&i| i != dropped)) > 0);
        }
    }

    #[test]
    fn output_adapts_to_channel_count() {
        let block = [0.5, 0.25, -0.5, -0.25];
        let mut mono = [0.0; 2];
        write_output(&block, &mut mono, 1);
        assert_eq!(mono, [0.375, -0.375]);
        let mut quad = [0.0; 8];
        write_output(&block, &mut quad, 4);
        assert_eq!(quad, [0.5, 0.25, 0.0, 0.0, -0.5, -0.25, 0.0, 0.0]);
    }

    /// Solo este proceso: una alerta de macOS sumada al tono parecería un clic.
    fn own_tap() -> Tap {
        let (pid, mut process, mut size) = (std::process::id(), 0u32, 4);
        check(unsafe {
            AudioObjectGetPropertyData(
                kAudioObjectSystemObject as u32,
                NonNull::from(&AudioObjectPropertyAddress {
                    mSelector: kAudioHardwarePropertyTranslatePIDToProcessObject,
                    mScope: kAudioObjectPropertyScopeGlobal,
                    mElement: kAudioObjectPropertyElementMain,
                }),
                4,
                (&raw const pid).cast(),
                NonNull::from(&mut size),
                NonNull::from(&mut process).cast(),
            )
        })
        .unwrap();
        let description = unsafe {
            CATapDescription::initWithProcesses_andDeviceUID_withStream(
                CATapDescription::alloc(),
                &NSArray::from_retained_slice(&[NSNumber::new_u32(process)]),
                &NSString::from_str(VIRTUAL_UID),
                0,
            )
        };
        Tap::create(&description).unwrap()
    }

    /// Usa el driver y la salida actual, en silencio.
    /// `EQ_APP_SECONDS=600 cargo test --release -- --ignored --nocapture`
    #[test]
    #[ignore = "requiere el driver instalado"]
    fn bridge_has_no_clicks() {
        let seconds: u64 =
            std::env::var("EQ_APP_SECONDS").map_or(20, |value| value.parse().unwrap());
        let virtual_device = hal::device_with_uid(VIRTUAL_UID).unwrap().unwrap();
        let output = hal::default_output().unwrap();
        hal::claim_virtual_output(virtual_device).unwrap();
        assert_ne!(output, virtual_device);
        let rate = hal::sample_rate(output).unwrap();

        let counters: Arc<[AtomicU64; 3]> = Arc::default();
        let shared = counters.clone();
        let (mut report, mut clicks_seen) = rtrb::RingBuffer::new(4096);
        let mut detector = ClickDetector::new(997.0, rate);
        let settle = rate as u64 * 2;
        let mut last_click = 0;
        let engine = Engine::with_tap(own_tap(), virtual_device, output, rate, move |block| {
            let [frames, clicks, audible] = &*shared;
            for frame in block.as_chunks::<CHANNELS>().0 {
                let click = detector.is_click(frame[0] as f64);
                let index = frames.fetch_add(1, Relaxed);
                if index > settle {
                    // Un mismo corte produce varios saltos seguidos: se anota uno
                    if click && index > last_click + rate as u64 / 10 {
                        let _ = report.push((index, detector.error));
                    }
                    if click {
                        last_click = index;
                    }
                    clicks.fetch_add(click as u64, Relaxed);
                    audible.fetch_add((frame[0].abs() > 1e-3) as u64, Relaxed);
                }
            }
            block.fill(0.0);
        })
        .unwrap();
        let mut index = 0;
        let player = IoProc::start(virtual_device, move |_, outputs| {
            for frame in unsafe { hal::samples_mut(&mut outputs[0]) }
                .as_chunks_mut::<CHANNELS>()
                .0
            {
                frame.fill(tone(index, 997.0, rate) as f32 * 9.0);
                index += 1;
            }
        })
        .unwrap();

        sleep(Duration::from_secs(seconds));
        // Primero deja de medir: cortar el tono también es un salto
        drop(engine);
        drop(player);
        let [frames, clicks, audible] = &*counters;
        let (frames, clicks, audible) = (
            frames.load(Relaxed),
            clicks.load(Relaxed),
            audible.load(Relaxed),
        );
        println!("{rate} Hz, {frames} frames, {clicks} clics, {audible} con señal");
        while let Ok((index, error)) = clicks_seen.pop() {
            println!("  evento en {:.4} s, salto {error:.5}", index as f64 / rate);
        }
        assert!(
            audible > (seconds - 4) * rate as u64 * 8 / 10,
            "no llegó la señal"
        );
        assert_eq!(clicks, 0);
    }
}
