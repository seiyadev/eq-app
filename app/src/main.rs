mod engine;
mod eq;
mod hal;
mod router;

use std::error::Error;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use eq::{Band, BandKind, Settings};
use router::Router;

// Consola provisional hasta tener la UI
fn main() -> Result<(), Box<dyn Error>> {
    let virtual_device = hal::device_with_uid(engine::VIRTUAL_UID)?
        .ok_or("El driver de eq-app no está instalado")?;
    let (change_sender, changes) = mpsc::channel();
    hal::notify_changes_to(change_sender);
    let settings = Settings {
        bypass: false,
        preamp_db: -6.0,
        bands: vec![Band {
            kind: BandKind::LowShelf,
            frequency: 105.0,
            gain_db: 6.0,
            q: 0.7,
        }],
    };
    let mut router = Router::new(virtual_device, settings)?;

    let (line_sender, lines) = mpsc::channel();
    thread::spawn(move || {
        for line in std::io::stdin().lines().map_while(Result::ok) {
            if line_sender.send(line).is_err() {
                return;
            }
        }
    });
    println!("Enter: activar o desactivar el EQ. Número: cambiar de salida. q: salir.");
    print_outputs(&router)?;

    let mut pending = false;
    loop {
        match lines.recv_timeout(Duration::from_millis(100)) {
            Ok(line) => match line.trim() {
                "q" => return Ok(()),
                "" => {
                    let mut settings = router.settings().clone();
                    settings.bypass = !settings.bypass;
                    println!(
                        "EQ {}",
                        if settings.bypass {
                            "desactivado"
                        } else {
                            "activado"
                        }
                    );
                    router.apply(settings);
                }
                number => {
                    let outputs = router.outputs()?;
                    let index = number.parse::<usize>().ok().and_then(|n| n.checked_sub(1));
                    match index.and_then(|index| outputs.get(index)) {
                        Some(output) => {
                            router.select(&output.uid)?;
                            print_outputs(&router)?;
                        }
                        None => println!("No existe esa salida"),
                    }
                }
            },
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
        // Un cambio físico genera varios avisos: se atienden juntos
        let changed = changes.try_iter().count() > 0;
        if changed || pending {
            let before = router.active_output().cloned();
            // Un dispositivo recién conectado puede no estar listo: se reintenta
            let result = router.sync();
            pending = result.is_err();
            if let Err(error) = result
                && changed
            {
                eprintln!("No se pudo actualizar la salida, reintentando: {error}");
            }
            if router.active_output() != before.as_ref() {
                print_outputs(&router)?;
            }
        }
    }
}

fn print_outputs(router: &Router) -> hal::Result<()> {
    let active = router.active_output().map(|output| output.id);
    for (index, output) in router.outputs()?.iter().enumerate() {
        let marker = if active == Some(output.id) {
            "▶"
        } else {
            " "
        };
        println!("{marker} {}. {}", index + 1, output.name);
    }
    Ok(())
}
