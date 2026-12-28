//! Decide a qué salida real va el audio y reacciona cuando algo cambia.

use std::collections::HashMap;

use crate::engine::{Engine, VIRTUAL_UID, match_sample_rate};
use crate::eq::{self, Controller, Settings};
use crate::hal::{self, DeviceId, Listener, Output, Result};

// Para una salida nueva: audible, pero sin sobresaltos con audífonos
const INITIAL_VOLUME: f32 = 0.5;

pub struct Router {
    virtual_device: DeviceId,
    settings: Settings,
    /// La elegida; se conserva aunque se desconecte, para volver a ella.
    preferred: String,
    active: Option<Active>,
    volumes: HashMap<String, f32>,
    _listeners: [Listener; 3],
}

struct Active {
    output: Output,
    rate: f64,
    controller: Controller,
    _engine: Engine,
    _rate_listener: Listener,
}

impl Router {
    pub fn new(virtual_device: DeviceId, settings: Settings) -> Result<Self> {
        let default = hal::default_output()?;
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
            volumes: HashMap::new(),
            _listeners: [
                Listener::devices()?,
                Listener::default_output()?,
                Listener::sample_rate(virtual_device)?,
            ],
        };
        router.sync()?;
        Ok(router)
    }

    pub fn outputs(&self) -> Result<Vec<Output>> {
        let mut outputs = hal::outputs()?;
        outputs.retain(|output| !is_own(&output.uid));
        Ok(outputs)
    }

    pub fn active_output(&self) -> Option<&Output> {
        self.active.as_ref().map(|active| &active.output)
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
        if default != self.virtual_device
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
        Ok(())
    }

    fn start(&mut self, output: Output, rate: f64) -> Result<()> {
        let volume = self
            .volumes
            .get(&output.uid)
            .copied()
            .unwrap_or(INITIAL_VOLUME);
        hal::set_volume(self.virtual_device, volume)?;
        let rate_listener = Listener::sample_rate(output.id)?;
        let (controller, mut processor) = eq::create(&self.settings, rate);
        let engine = Engine::start(self.virtual_device, output.id, rate, move |block| {
            processor.process(block)
        })?;
        self.active = Some(Active {
            output,
            rate,
            controller,
            _engine: engine,
            _rate_listener: rate_listener,
        });
        Ok(())
    }

    fn stop(&mut self) {
        if let Some(active) = self.active.take()
            && let Ok(volume) = hal::volume(self.virtual_device)
        {
            self.volumes.insert(active.output.uid, volume);
        }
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
        let mut router = Router::new(virtual_device, Settings::default()).unwrap();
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

        drop(router);
        assert_eq!(hal::default_output().unwrap(), original);
    }
}
