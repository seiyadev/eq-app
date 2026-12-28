mod engine;
mod hal;

use std::error::Error;

fn main() -> Result<(), Box<dyn Error>> {
    let virtual_device = hal::device_with_uid(engine::VIRTUAL_UID)?
        .ok_or("El driver de eq-app no está instalado")?;
    let output = hal::default_output()?;
    if output == virtual_device {
        return Err("Elige primero tu salida real en Ajustes de Sonido".into());
    }

    let engine = engine::Engine::start(virtual_device, output, |_| {})?;
    hal::set_default_output(virtual_device)?;
    println!(
        "Reproduciendo en {}. Presiona Enter para salir.",
        hal::name(output)?
    );
    std::io::stdin().read_line(&mut String::new())?;

    hal::set_default_output(output)?;
    drop(engine);
    Ok(())
}
