//! Lo que la app necesita del sistema: driver e inicio de sesión.

use std::ffi::{CStr, c_char, c_void};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use objc2::rc::Retained;
use objc2_app_kit::{NSImage, NSRunningApplication};
use objc2_foundation::NSBundle;
use objc2_service_management::{SMAppService, SMAppServiceStatus};

use crate::engine::VIRTUAL_UID;
use crate::hal::{self, DeviceId};
use crate::i18n::text;

const INSTALLED_DRIVER: &str = "/Library/Audio/Plug-Ins/HAL/eq-app.driver";
// `$1` llega ya entrecomillado; `-X` quita la cuarentena de la descarga
const INSTALL: &str = "set -e; d=/Library/Audio/Plug-Ins/HAL; mkdir -p $d; \
    rm -rf $d/eq-app.driver; cp -RX \"$1\" $d/eq-app.driver; \
    chown -R root:wheel $d/eq-app.driver; killall coreaudiod";
const UNINSTALL: &str = "rm -rf /Library/Audio/Plug-Ins/HAL/eq-app.driver && killall coreaudiod";

/// El driver que viaja dentro de la app; no existe al ejecutarla con `cargo run`.
fn bundled_driver() -> Option<PathBuf> {
    let resources = NSBundle::mainBundle().resourcePath()?.to_string();
    Some(Path::new(&resources).join("eq-app.driver")).filter(|path| path.exists())
}

/// Ruta del driver que hay que instalar, si falta o es de otra versión.
pub fn pending_driver() -> Option<PathBuf> {
    bundled_driver().filter(|bundled| !same_driver(bundled, Path::new(INSTALLED_DRIVER)))
}

fn same_driver(a: &Path, b: &Path) -> bool {
    ["Contents/MacOS/eq-app", "Contents/Info.plist"].iter().all(
        |file| matches!((fs::read(a.join(file)), fs::read(b.join(file))), (Ok(a), Ok(b)) if a == b),
    )
}

pub fn install_driver(source: &Path) -> Result<(), String> {
    run_as_admin(INSTALL, &source.to_string_lossy())
}

pub fn uninstall_driver() -> Result<(), String> {
    run_as_admin(UNINSTALL, "")
}

/// Muestra el diálogo de contraseña de macOS; la app nunca la ve.
fn run_as_admin(command: &str, argument: &str) -> Result<(), String> {
    let output = Command::new("/usr/bin/osascript")
        .args(["-e", "on run argv"])
        .args([
            "-e",
            "do shell script \"/bin/sh -c \" & quoted form of (item 1 of argv) & \" sh \" & \
             quoted form of (item 2 of argv) with administrator privileges",
        ])
        .args(["-e", "end run", command, argument])
        .output()
        .map_err(|error| error.to_string())?;
    if output.status.success() {
        return Ok(());
    }
    let error = String::from_utf8_lossy(&output.stderr);
    // -128 es "cancelado por el usuario"
    if error.contains("(-128)") {
        Err(text().canceled.into())
    } else {
        Err(error.trim().to_owned())
    }
}

/// Tras instalar el driver, el servicio de audio tarda en volver.
pub fn wait_for_virtual_device(timeout: Duration) -> Option<DeviceId> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Ok(Some(device)) = hal::device_with_uid(VIRTUAL_UID) {
            return Some(device);
        }
        if Instant::now() >= deadline {
            return None;
        }
        thread::sleep(Duration::from_millis(200));
    }
}

#[derive(Clone, PartialEq)]
pub struct App {
    pid: i32,
    pub name: String,
    pub icon: Option<Retained<NSImage>>,
}

/// Apps a las que pertenecen estos procesos, sin repetir.
pub fn apps(processes: &[i32]) -> Vec<App> {
    let mut apps: Vec<App> = Vec::new();
    for &process in processes {
        let pid = responsible_process(process);
        let app = NSRunningApplication::runningApplicationWithProcessIdentifier(pid);
        if let Some(app) = app
            && let Some(name) = app.localizedName()
            && !apps.iter().any(|known| known.pid == pid)
        {
            apps.push(App {
                pid,
                name: name.to_string(),
                icon: app.icon(),
            });
        }
    }
    apps.sort_by_key(|app| app.name.to_lowercase());
    apps
}

/// Los navegadores suenan desde un proceso auxiliar; macOS sabe qué app lo abrió.
/// La función no es pública: se busca al vuelo por si un día desaparece.
fn responsible_process(pid: i32) -> i32 {
    unsafe extern "C" {
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }
    const DEFAULT: *mut c_void = -2isize as *mut c_void;
    const NAME: &CStr = c"responsibility_get_pid_responsible_for_pid";
    let function = unsafe { dlsym(DEFAULT, NAME.as_ptr()) };
    if function.is_null() {
        return pid;
    }
    let function: extern "C" fn(i32) -> i32 = unsafe { std::mem::transmute(function) };
    match function(pid) {
        owner if owner > 0 => owner,
        _ => pid,
    }
}

pub fn opens_at_login() -> bool {
    unsafe { SMAppService::mainAppService().status() == SMAppServiceStatus::Enabled }
}

pub fn set_opens_at_login(enabled: bool) -> Result<(), String> {
    let service = unsafe { SMAppService::mainAppService() };
    let result = unsafe {
        if enabled {
            service.registerAndReturnError()
        } else {
            service.unregisterAndReturnError()
        }
    };
    result.map_err(|error| error.localizedDescription().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_missing_and_outdated_drivers() {
        let root = std::env::temp_dir().join(format!("eq-app-test-{}-driver", std::process::id()));
        let write = |name: &str, binary: &str| {
            let driver = root.join(name);
            fs::create_dir_all(driver.join("Contents/MacOS")).unwrap();
            fs::write(driver.join("Contents/MacOS/eq-app"), binary).unwrap();
            fs::write(driver.join("Contents/Info.plist"), "plist").unwrap();
            driver
        };
        let bundled = write("bundled", "v2");
        assert!(same_driver(&bundled, &write("same", "v2")));
        assert!(!same_driver(&bundled, &write("old", "v1")));
        assert!(!same_driver(&bundled, &root.join("missing")));
        fs::remove_dir_all(root).unwrap();
    }
}
