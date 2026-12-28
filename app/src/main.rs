mod engine;
mod eq;
mod hal;
mod presets;
mod router;

use std::error::Error;
use std::path::Path;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use presets::Library;
use router::Router;

const HELP: &str = "\
Enter              activar o desactivar el EQ
salidas            ver las salidas
salida N           cambiar de salida
presets            ver los presets
preset N           elegir un preset
importar RUTA      importar un .txt de AutoEQ
duplicar           copiar el preset elegido
renombrar NOMBRE   cambiar el nombre del preset elegido
borrar             borrar el preset elegido
q                  salir";

// Consola provisional hasta tener la UI
fn main() -> Result<(), Box<dyn Error>> {
    let mut library = Library::load(presets::default_path())?;
    let virtual_device = hal::device_with_uid(engine::VIRTUAL_UID)?
        .ok_or("El driver de eq-app no está instalado")?;
    let (change_sender, changes) = mpsc::channel();
    hal::notify_changes_to(change_sender);
    let mut router = Router::new(virtual_device, library.selected().settings(false))?;

    let (line_sender, lines) = mpsc::channel();
    thread::spawn(move || {
        for line in std::io::stdin().lines().map_while(Result::ok) {
            if line_sender.send(line).is_err() {
                return;
            }
        }
    });
    println!("{HELP}\n");
    print_outputs(&router)?;
    print_presets(&library);

    let mut pending = false;
    loop {
        match lines.recv_timeout(Duration::from_millis(100)) {
            Ok(line) if line.trim() == "q" => return Ok(()),
            Ok(line) => {
                if let Err(error) = run(line.trim(), &mut router, &mut library) {
                    println!("{error}");
                }
            }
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

fn run(line: &str, router: &mut Router, library: &mut Library) -> Result<(), Box<dyn Error>> {
    let (command, argument) = line.split_once(' ').unwrap_or((line, ""));
    let argument = argument.trim();
    let bypass = router.settings().bypass;
    match command {
        "" => {
            router.apply(library.selected().settings(!bypass));
            println!("EQ {}", if bypass { "activado" } else { "desactivado" });
            return Ok(());
        }
        "salidas" => return Ok(print_outputs(router)?),
        "salida" => {
            let outputs = router.outputs()?;
            let output = pick(&outputs, argument).ok_or("No existe esa salida")?;
            router.select(&output.uid)?;
            return Ok(print_outputs(router)?);
        }
        "presets" => {}
        "preset" => {
            let name = pick(library.presets(), argument)
                .ok_or("No existe ese preset")?
                .name
                .clone();
            library.select(&name)?;
        }
        "importar" => {
            // Terminal escapa los espacios al arrastrar un archivo
            let path = argument.trim_matches('\'').replace("\\ ", " ");
            let path = Path::new(&path);
            let name = path.file_stem().unwrap_or_default().to_string_lossy();
            library.import(
                name.trim_end_matches(" ParametricEQ"),
                &std::fs::read_to_string(path)?,
            )?;
        }
        "duplicar" => library.duplicate_selected()?,
        "renombrar" => library.rename_selected(argument)?,
        "borrar" => library.delete_selected()?,
        _ => {
            println!("{HELP}");
            return Ok(());
        }
    }
    router.apply(library.selected().settings(bypass));
    print_presets(library);
    Ok(())
}

fn pick<'a, T>(items: &'a [T], number: &str) -> Option<&'a T> {
    items.get(number.parse::<usize>().ok()?.checked_sub(1)?)
}

fn print_outputs(router: &Router) -> hal::Result<()> {
    println!("Salidas:");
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

fn print_presets(library: &Library) {
    println!("Presets:");
    for (index, preset) in library.presets().iter().enumerate() {
        let marker = if preset.name == library.selected().name {
            "▶"
        } else {
            " "
        };
        println!("{marker} {}. {}", index + 1, preset.name);
    }
}
