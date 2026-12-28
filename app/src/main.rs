mod engine;
mod eq;
mod hal;

use std::error::Error;

use engine::Engine;
use eq::{Band, BandKind, Settings};

fn main() -> Result<(), Box<dyn Error>> {
    let virtual_device = hal::device_with_uid(engine::VIRTUAL_UID)?
        .ok_or("El driver de eq-app no está instalado")?;
    let output = hal::default_output()?;
    if output == virtual_device {
        return Err("Elige primero tu salida real en Ajustes de Sonido".into());
    }

    // Ajuste de demostración hasta tener la UI
    let mut settings = Settings {
        bypass: false,
        preamp_db: -6.0,
        bands: vec![Band {
            kind: BandKind::LowShelf,
            frequency: 105.0,
            gain_db: 6.0,
            q: 0.7,
        }],
    };
    let (mut controller, mut processor) = eq::create(&settings, hal::sample_rate(output)?);
    let engine = Engine::start(virtual_device, output, move |block| {
        processor.process(block)
    })?;
    hal::set_default_output(virtual_device)?;
    println!(
        "Reproduciendo en {}, con +6 dB en graves.",
        hal::name(output)?
    );
    println!("Enter: activar o desactivar el EQ. q y Enter: salir.");
    let mut line = String::new();
    while std::io::stdin().read_line(&mut line)? > 0 && line.trim() != "q" {
        settings.bypass = !settings.bypass;
        controller.apply(&settings);
        println!(
            "EQ {}",
            if settings.bypass {
                "desactivado"
            } else {
                "activado"
            }
        );
        line.clear();
    }

    hal::set_default_output(output)?;
    drop(engine);
    Ok(())
}
