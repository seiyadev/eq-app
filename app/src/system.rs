//! Lo que la app necesita del sistema: driver, permiso de audio e inicio de sesión.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use block2::RcBlock;
use objc2::runtime::Bool;
use objc2_av_foundation::{AVAuthorizationStatus, AVCaptureDevice, AVMediaTypeAudio};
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

/// macOS trata la salida virtual como un micrófono. `done` puede llegar en otro hilo.
pub fn request_audio_access(done: impl Fn(bool) + 'static) {
    let audio = unsafe { AVMediaTypeAudio }.expect("AVFoundation define el tipo de audio");
    match unsafe { AVCaptureDevice::authorizationStatusForMediaType(audio) } {
        AVAuthorizationStatus::Authorized => done(true),
        AVAuthorizationStatus::NotDetermined => {
            let handler = RcBlock::new(move |granted: Bool| done(granted.as_bool()));
            unsafe {
                AVCaptureDevice::requestAccessForMediaType_completionHandler(audio, &handler)
            };
        }
        _ => done(false),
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
