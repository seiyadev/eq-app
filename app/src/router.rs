//! Decide a qué salida real va el audio y reacciona cuando algo cambia.

use crate::engine::{self, Engine, VIRTUAL_UID, match_sample_rate};
use crate::eq::{self, Controller, Settings};
use crate::hal::{self, DeviceId, Listener, Output, Result, Volume};
use crate::spectrum::{self, Analyzer, POINTS};

pub struct Router {
    virtual_device: DeviceId,
    settings: Settings,
    /// La elegida; se conserva aunque se desconecte, para volver a ella.
    preferred: String,
    active: Option<Active>,
    _listeners: [Listener; 5],
}

struct Active {
    output: Output,
    rate: f64,
    controller: Controller,
    analyzer: Analyzer,
    _engine: Engine,
    /// Último volumen visto en la salida virtual y en la real.
    volumes: Option<(Volume, Volume)>,
    _listeners: Vec<Listener>,
}

impl Router {
    /// `None` si falta el permiso para capturar el audio.
    pub fn new(virtual_device: DeviceId, settings: Settings) -> Result<Option<Self>> {
        // Antes de reclamarla: al aparecer podría cambiar la salida predeterminada
        let default = hal::default_output()?;
        hal::claim_virtual_output(virtual_device)?;
        let preferred = if default == virtual_device {
            String::new()
        } else {
            hal::uid(default)?
        };
        let mut router = Self {
            virtual_device,
            settings,
            preferred,
            active: None,
            _listeners: [
                Listener::devices()?,
                Listener::default_output()?,
                Listener::sample_rate(virtual_device)?,
                Listener::volume(virtual_device)?,
                Listener::mute(virtual_device)?,
            ],
        };
        // Se comprueba antes de tomar el audio del Mac, para no dejarlo mudo
        let outputs = router.outputs()?;
        if let Some(output) = choose(&outputs, &router.preferred)
            && !engine::can_capture(virtual_device, output.id)?
        {
            return Ok(None);
        }
        router.sync()?;
        Ok(Some(router))
    }

    pub fn outputs(&self) -> Result<Vec<Output>> {
        let mut outputs = hal::outputs()?;
        outputs.retain(|output| !is_own(&output.uid));
        Ok(outputs)
    }

    pub fn active_output(&self) -> Option<&Output> {
        self.active.as_ref().map(|active| &active.output)
    }

    /// Espectro del audio ya ecualizado; `None` si no hay salida.
    pub fn spectrum(&mut self) -> Option<[f64; POINTS]> {
        self.active.as_mut().map(|active| active.analyzer.update())
    }

    pub fn playing_processes(&self) -> Vec<i32> {
        hal::processes_playing_on(self.virtual_device).unwrap_or_default()
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn apply(&mut self, settings: Settings) {
        self.settings = settings;
        if let Some(active) = &mut self.active {
            active.controller.apply(&self.settings);
        }
    }

    pub fn select(&mut self, uid: &str) -> Result<()> {
        self.preferred = uid.to_owned();
        self.sync()
    }

    /// Lleva el estado real al deseado. Repetirla sin cambios no hace nada.
    pub fn sync(&mut self) -> Result<()> {
        let default = hal::default_output()?;
        let hidden = hal::is_hidden(self.virtual_device)?;
        if hidden {
            hal::claim_virtual_output(self.virtual_device)?;
        }
        // Si estaba oculta, el cambio lo hizo macOS y no la persona
        if !hidden
            && default != self.virtual_device
            && let Ok(uid) = hal::uid(default)
            && !is_own(&uid)
        {
            // Elegir una salida en Ajustes de Sonido equivale a elegirla aquí
            self.preferred = uid;
        }

        let outputs = self.outputs()?;
        let Some(target) = choose(&outputs, &self.preferred) else {
            self.stop();
            return Ok(());
        };
        let rate = hal::sample_rate(target.id)?;
        let unchanged = self
            .active
            .as_ref()
            .is_some_and(|active| active.output.id == target.id && active.rate == rate);
        if !unchanged {
            self.stop();
            self.start(target.clone(), rate)?;
        } else if hal::sample_rate(self.virtual_device)? != rate {
            match_sample_rate(self.virtual_device, rate)?;
        }
        if default != self.virtual_device {
            hal::set_default_output(self.virtual_device)?;
        }
        self.sync_volume()
    }

    fn start(&mut self, output: Output, rate: f64) -> Result<()> {
        let mut listeners = vec![Listener::sample_rate(output.id)?];
        let volumes = match hal::volume(output.id) {
            Some(volume) => {
                hal::set_volume(self.virtual_device, volume)?;
                listeners.extend(Listener::volume(output.id));
                listeners.extend(Listener::mute(output.id));
                Some((volume, volume))
            }
            None => None,
        };
        let (controller, mut processor) = eq::create(&self.settings, rate);
        let (mut probe, analyzer) = spectrum::create(rate);
        let engine = Engine::start(self.virtual_device, output.id, rate, move |block| {
            processor.process(block);
            probe.listen(block);
        })?;
        self.active = Some(Active {
            output,
            rate,
            controller,
            analyzer,
            _engine: engine,
            volumes,
            _listeners: listeners,
        });
        Ok(())
    }

    fn stop(&mut self) {
        self.active = None;
    }

    /// La app nunca atenúa: evita un doble volumen. Las teclas mueven el de la
    /// salida real; si macOS no puede controlarlo, la virtual queda al 100 %.
    fn sync_volume(&mut self) -> Result<()> {
        let Some(active) = &mut self.active else {
            return Ok(());
        };
        let Some(shown) = hal::volume(self.virtual_device) else {
            return Ok(());
        };
        let (Some(seen), Some(real)) = (active.volumes, hal::volume(active.output.id)) else {
            const FULL: Volume = Volume {
                level: 1.0,
                muted: false,
            };
            return if shown == FULL {
                Ok(())
            } else {
                hal::set_volume(self.virtual_device, FULL)
            };
        };
        if shown != seen.0 {
            hal::set_volume(active.output.id, shown)?;
        } else if real != seen.1 {
            hal::set_volume(self.virtual_device, real)?;
        } else {
            return Ok(());
        }
        // Se relee: el dispositivo puede redondear el valor
        active.volumes = hal::volume(self.virtual_device).zip(hal::volume(active.output.id));
        Ok(())
    }
}

impl Drop for Router {
    /// Devuelve al sistema la salida real.
    fn drop(&mut self) {
        let output = self
            .outputs()
            .ok()
            .and_then(|all| choose(&all, &self.preferred).cloned());
        if let Some(output) = output {
            let _ = hal::set_default_output(output.id);
        }
    }
}

fn is_own(uid: &str) -> bool {
    uid.starts_with(VIRTUAL_UID) || uid.starts_with(crate::engine::BRIDGE_UID)
}

/// La preferida si está conectada; si no, la integrada o la primera que haya.
fn choose<'a>(outputs: &'a [Output], preferred: &str) -> Option<&'a Output> {
    outputs
        .iter()
        .find(|output| output.uid == preferred)
        .or_else(|| outputs.iter().find(|output| output.built_in))
        .or_else(|| outputs.first())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output(uid: &str, built_in: bool) -> Output {
        Output {
            id: 0,
            uid: uid.into(),
            name: uid.into(),
            built_in,
        }
    }

    #[test]
    fn falls_back_to_built_in_and_returns_to_preferred() {
        let (hdmi, speakers, dac) = (
            output("hdmi", false),
            output("speakers", true),
            output("dac", false),
        );
        let connected = [hdmi.clone(), speakers.clone(), dac.clone()];
        assert_eq!(choose(&connected, "dac"), Some(&dac));
        assert_eq!(choose(&connected[..2], "dac"), Some(&speakers));
        assert_eq!(choose(&connected[..1], "dac"), Some(&hdmi));
        assert_eq!(choose(&[], "dac"), None);
        assert_eq!(choose(&connected, "dac"), Some(&dac));
    }

    #[test]
    fn recognizes_its_own_devices() {
        assert!(is_own(VIRTUAL_UID));
        assert!(is_own("dev.seiyadev.eq-app.bridge.123"));
        assert!(!is_own("BuiltInSpeakerDevice"));
    }

    /// Cambia un momento la frecuencia de la salida actual y la restaura.
    #[test]
    #[ignore = "requiere el driver instalado"]
    fn follows_sample_rate_and_default_output() {
        use std::sync::mpsc;
        use std::time::{Duration, Instant};

        let virtual_device = hal::device_with_uid(VIRTUAL_UID).unwrap().unwrap();
        let original = hal::default_output().unwrap();
        assert_ne!(original, virtual_device);
        let original_rate = hal::sample_rate(original).unwrap();
        let (sender, changes) = mpsc::channel();
        hal::notify_changes_to(sender);
        let mut router = Router::new(virtual_device, Settings::default())
            .unwrap()
            .expect("falta el permiso");
        assert_eq!(hal::default_output().unwrap(), virtual_device);

        // Atiende avisos hasta cumplir la condición, como hace la app
        let mut settle = |done: &dyn Fn(&Router) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(5);
            while !done(&router) {
                assert!(Instant::now() < deadline, "la app no siguió el cambio");
                if changes.recv_timeout(Duration::from_millis(100)).is_ok() {
                    let _ = router.sync();
                }
            }
        };
        let other_rate = if original_rate == 48000.0 {
            44100.0
        } else {
            48000.0
        };
        for rate in [other_rate, original_rate] {
            hal::set_sample_rate(original, rate).unwrap();
            settle(&|router| {
                router
                    .active
                    .as_ref()
                    .is_some_and(|active| active.rate == rate)
                    && hal::sample_rate(virtual_device) == Ok(rate)
            });
        }
        // Otra app cambia la frecuencia de la salida virtual
        hal::set_sample_rate(virtual_device, 96000.0).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        settle(&|_| hal::sample_rate(virtual_device) == Ok(original_rate));
        // Alguien elige la salida real en Ajustes de Sonido
        hal::set_default_output(original).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        settle(&|_| hal::default_output() == Ok(virtual_device));

        // Las teclas mueven el volumen real, y al revés
        if let Some(volume) = hal::volume(original) {
            let near = |device, level: f32| {
                hal::volume(device).is_some_and(|volume| (volume.level - level).abs() < 0.02)
            };
            for (from, to, level) in [
                (virtual_device, original, 0.4),
                (original, virtual_device, 0.3),
            ] {
                hal::set_volume(from, Volume { level, ..volume }).unwrap();
                settle(&|_| near(to, level));
                assert!(near(from, level));
            }
            hal::set_volume(original, volume).unwrap();
            settle(&|_| near(virtual_device, volume.level));
        }

        drop(router);
        assert_eq!(hal::default_output().unwrap(), original);
    }
}
