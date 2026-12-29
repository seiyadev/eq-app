//! Une la interfaz con el audio y los presets.

use std::cell::{Cell, OnceCell, RefCell};
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{
    AllocAnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class,
    msg_send, sel,
};
use objc2_app_kit::*;
use objc2_foundation::{
    NSData, NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRect, NSRectEdge, NSRunLoop,
    NSRunLoopCommonModes, NSSize, NSString, NSTimer,
};

use crate::eq::{Band, BandKind, MAX_BANDS};
use crate::hal::{self, Output};
use crate::i18n::{ns, text};
use crate::presets::{self, Library, Preset};
use crate::router::Router;
use crate::spectrum::POINTS;
use crate::system;
use crate::ui::curve::CurveEvent;
use crate::ui::panel::{KINDS, Panel, Snapshot, format_frequency, format_gain, format_q};
use crate::ui::search::SearchWindow;

const DEFAULT_RATE: f64 = 48000.0;
const FRAMES_PER_SECOND: u32 = 30;

struct State {
    library: Library,
    /// Copia editable del preset elegido; se guarda al terminar cada gesto.
    draft: Preset,
    bypass: bool,
    router: Router,
    outputs: Vec<Output>,
    selected_band: Option<usize>,
    message: Option<String>,
    opens_at_login: bool,
}

struct Interface {
    panel: Panel,
    popover: Retained<NSPopover>,
    status_item: Retained<NSStatusItem>,
}

#[derive(Default)]
struct Ivars {
    state: RefCell<Option<State>>,
    interface: OnceCell<Interface>,
    search: OnceCell<Retained<SearchWindow>>,
    timer: RefCell<Option<Retained<NSTimer>>>,
    ticks: Cell<u32>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "EQController"]
    #[ivars = Ivars]
    struct Controller;

    unsafe impl NSObjectProtocol for Controller {}

    unsafe impl NSApplicationDelegate for Controller {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn did_finish_launching(&self, _notification: &NSNotification) {
            if let Err(error) = self.prepare_driver() {
                return self.fail(&error);
            }
            if let Err(error) = self.launch() {
                self.fail(&error.to_string());
            }
        }

        #[unsafe(method(applicationWillTerminate:))]
        fn will_terminate(&self, _notification: &NSNotification) {
            // AppKit no ejecuta destructores al salir; esto devuelve la salida real
            drop(self.ivars().state.take());
        }
    }

    impl Controller {
        #[unsafe(method(togglePanel:))]
        fn toggle_panel(&self, _sender: Option<&AnyObject>) {
            let Some(interface) = self.ivars().interface.get() else { return };
            let event = NSApplication::sharedApplication(self.mtm()).currentEvent();
            if event.is_some_and(|event| event.r#type() == NSEventType::RightMouseUp) {
                return self.show_quit_menu(&interface.status_item);
            }
            if interface.popover.isShown() {
                interface.popover.close();
            } else if let Some(button) = interface.status_item.button(self.mtm()) {
                self.refresh();
                self.start_meter();
                // Sin activar la app, los campos no reciben el teclado
                NSApplication::sharedApplication(self.mtm()).activate();
                interface.popover.showRelativeToRect_ofView_preferredEdge(
                    button.bounds(),
                    &button,
                    NSRectEdge::MinY,
                );
            }
        }

        #[unsafe(method(updateMeter:))]
        fn update_meter(&self, timer: &NSTimer) {
            let Some(interface) = self.ivars().interface.get() else { return };
            if !interface.popover.isShown() {
                timer.invalidate();
                self.ivars().timer.take();
                return;
            }
            let Ok(mut state) = self.ivars().state.try_borrow_mut() else { return };
            let Some(state) = state.as_mut() else { return };
            let levels = state.router.spectrum().unwrap_or([0.0; POINTS]);
            interface.panel.curve.set_spectrum(&levels);
            let tick = self.ivars().ticks.get();
            self.ivars().ticks.set((tick + 1) % FRAMES_PER_SECOND);
            if tick == 0 {
                // Una app en pausa puede seguir conectada: sin sonido no se muestra
                let silent = levels.iter().all(|level| *level == 0.0);
                let processes = if silent { Vec::new() } else { state.router.playing_processes() };
                interface.panel.set_playing(system::apps(&processes));
            }
        }

        #[unsafe(method(selectOutput:))]
        fn select_output(&self, sender: &NSPopUpButton) {
            let index = sender.indexOfSelectedItem() as usize;
            self.update(|state| {
                if let Some(output) = state.outputs.get(index) {
                    state.router.select(&output.uid).map_err(|error| error.to_string())?;
                }
                Ok(())
            });
        }

        #[unsafe(method(toggleEnabled:))]
        fn toggle_enabled(&self, sender: &NSSwitch) {
            let bypass = sender.state() == NSControlStateValueOff;
            self.update(|state| {
                state.bypass = bypass;
                Ok(())
            });
        }

        #[unsafe(method(selectPreset:))]
        fn select_preset(&self, sender: &NSPopUpButton) {
            let index = sender.indexOfSelectedItem() as usize;
            self.end_editing();
            self.edit_library(|library| match library.presets().get(index) {
                Some(preset) => library.select(&preset.name.clone()),
                None => Ok(()),
            });
        }

        #[unsafe(method(duplicatePreset:))]
        fn duplicate_preset(&self, _sender: Option<&AnyObject>) {
            self.end_editing();
            self.edit_library(Library::duplicate_selected);
        }

        #[unsafe(method(renamePreset:))]
        fn rename_preset(&self, _sender: Option<&AnyObject>) {
            self.end_editing();
            let Some(name) = self.preset_name() else { return };
            let alert = self.alert(text().rename_title, "");
            alert.addButtonWithTitle(&ns(text().rename));
            alert.addButtonWithTitle(&ns(text().cancel));
            let field = NSTextField::initWithFrame(
                NSTextField::alloc(self.mtm()),
                NSRect::new(NSPoint::ZERO, NSSize::new(240.0, 24.0)),
            );
            field.setStringValue(&NSString::from_str(&name));
            alert.setAccessoryView(Some(&field));
            alert.window().setInitialFirstResponder(Some(&field));
            if alert.runModal() == NSAlertFirstButtonReturn {
                let name = field.stringValue().to_string();
                self.edit_library(|library| library.rename_selected(&name));
            }
        }

        #[unsafe(method(searchPresets:))]
        fn search_presets(&self, _sender: Option<&AnyObject>) {
            self.end_editing();
            let window = self.ivars().search.get_or_init(|| {
                let controller = self.retain();
                let add = move |name: &str, profile: &str| controller.add_preset(name, profile);
                SearchWindow::new(self.mtm(), Box::new(add))
            });
            NSApplication::sharedApplication(self.mtm()).activate();
            window.open();
        }

        #[unsafe(method(importPreset:))]
        fn import_preset(&self, _sender: Option<&AnyObject>) {
            self.end_editing();
            let dialog = NSOpenPanel::openPanel(self.mtm());
            dialog.setMessage(Some(&ns(text().import_help)));
            if dialog.runModal() != NSModalResponseOK {
                return;
            }
            let Some(path) = dialog.URL().and_then(|url| url.path()) else { return };
            let path = PathBuf::from(path.to_string());
            self.edit_library(|library| library.import_file(&path));
        }

        #[unsafe(method(deletePreset:))]
        fn delete_preset(&self, _sender: Option<&AnyObject>) {
            self.end_editing();
            let Some(name) = self.preset_name() else { return };
            let alert = self.alert(&(text().delete_title)(&name), text().delete_detail);
            alert.addButtonWithTitle(&ns(text().delete));
            alert.addButtonWithTitle(&ns(text().cancel));
            if alert.runModal() == NSAlertFirstButtonReturn {
                self.edit_library(Library::delete_selected);
            }
        }

        #[unsafe(method(toggleOpenAtLogin:))]
        fn toggle_open_at_login(&self, _sender: Option<&AnyObject>) {
            self.update(|state| {
                system::set_opens_at_login(!state.opens_at_login)?;
                state.opens_at_login = system::opens_at_login();
                Ok(())
            });
        }

        #[unsafe(method(uninstallDriver:))]
        fn uninstall_driver(&self, _sender: Option<&AnyObject>) {
            let alert = self.alert(
                text().uninstall_title,
                text().uninstall_detail,
            );
            alert.addButtonWithTitle(&ns(text().uninstall));
            alert.addButtonWithTitle(&ns(text().cancel));
            if alert.runModal() != NSAlertFirstButtonReturn {
                return;
            }
            match system::uninstall_driver() {
                Ok(()) => {
                    // Sin driver, abrirla al iniciar sesión solo mostraría un aviso
                    if system::opens_at_login() {
                        let _ = system::set_opens_at_login(false);
                    }
                    NSApplication::sharedApplication(self.mtm()).terminate(None);
                }
                Err(error) => self.update(|_| Err(error)),
            }
        }

        #[unsafe(method(quit:))]
        fn quit(&self, _sender: Option<&AnyObject>) {
            self.end_editing();
            NSApplication::sharedApplication(self.mtm()).terminate(None);
        }

        #[unsafe(method(changePreamp:))]
        fn change_preamp(&self, sender: &NSSlider) {
            let preamp_db = (sender.doubleValue() * 10.0).round() / 10.0;
            // Mientras se arrastra solo suena; al soltar se guarda
            let dragging = NSApplication::sharedApplication(self.mtm())
                .currentEvent()
                .is_some_and(|event| {
                    [NSEventType::LeftMouseDown, NSEventType::LeftMouseDragged]
                        .contains(&event.r#type())
                });
            self.update(|state| {
                state.draft.preamp_db = preamp_db;
                if dragging { Ok(()) } else { state.save() }
            });
        }

        #[unsafe(method(addBand:))]
        fn add_band(&self, _sender: Option<&AnyObject>) {
            self.end_editing();
            self.update(|state| {
                state.add_band(1000.0, 0.0)?;
                state.save()
            });
        }

        #[unsafe(method(removeBand:))]
        fn remove_band(&self, sender: &NSButton) {
            let index = sender.tag() as usize;
            self.end_editing();
            self.update(|state| {
                state.remove_band(index);
                state.save()
            });
        }

        #[unsafe(method(changeKind:))]
        fn change_kind(&self, sender: &NSPopUpButton) {
            let kind = KINDS[sender.indexOfSelectedItem().clamp(0, 2) as usize];
            self.edit_band(sender.tag(), |band| band.kind = kind);
        }

        #[unsafe(method(changeFrequency:))]
        fn change_frequency(&self, sender: &NSTextField) {
            self.edit_number(sender, (10.0, 22000.0), format_frequency, |band| &mut band.frequency);
        }

        #[unsafe(method(changeGain:))]
        fn change_gain(&self, sender: &NSTextField) {
            self.edit_number(sender, (-30.0, 30.0), format_gain, |band| &mut band.gain_db);
        }

        #[unsafe(method(changeQ:))]
        fn change_q(&self, sender: &NSTextField) {
            self.edit_number(sender, (0.1, 20.0), format_q, |band| &mut band.q);
        }
    }
);

impl State {
    fn add_band(&mut self, frequency: f64, gain_db: f64) -> Result<(), String> {
        if self.draft.bands.len() == MAX_BANDS {
            return Err((text().too_many_bands)(MAX_BANDS));
        }
        self.draft.bands.push(Band {
            kind: BandKind::Peak,
            frequency,
            gain_db,
            q: 1.0,
        });
        self.selected_band = Some(self.draft.bands.len() - 1);
        Ok(())
    }

    fn remove_band(&mut self, index: usize) {
        if index < self.draft.bands.len() {
            self.draft.bands.remove(index);
            self.selected_band = None;
        }
    }

    fn save(&mut self) -> Result<(), String> {
        let selected = self.library.selected();
        if (selected.preamp_db, &selected.bands) == (self.draft.preamp_db, &self.draft.bands) {
            return Ok(());
        }
        self.library
            .save_selected(self.draft.preamp_db, self.draft.bands.clone())
            .map_err(|error| error.to_string())?;
        self.draft = self.library.selected().clone();
        Ok(())
    }

    fn snapshot(&self) -> Snapshot {
        let active = self.router.active_output().map(|output| output.id);
        let presets = self.library.presets();
        Snapshot {
            outputs: self
                .outputs
                .iter()
                .map(|output| output.name.clone())
                .collect(),
            active_output: self
                .outputs
                .iter()
                .position(|output| Some(output.id) == active),
            presets: presets.iter().map(|preset| preset.name.clone()).collect(),
            selected_preset: presets
                .iter()
                .position(|preset| preset.name == self.library.selected().name)
                .unwrap_or(0),
            settings: self.draft.settings(self.bypass),
            rate: active
                .and_then(|id| hal::sample_rate(id).ok())
                .unwrap_or(DEFAULT_RATE),
            selected_band: self.selected_band,
            message: self.message.clone(),
            opens_at_login: self.opens_at_login,
        }
    }
}

impl Controller {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars::default());
        unsafe { msg_send![super(this), init] }
    }

    /// Instala el driver si falta o cambió con una actualización.
    fn prepare_driver(&self) -> Result<(), String> {
        let Some(driver) = system::pending_driver() else {
            return Ok(());
        };
        let alert = self.alert(text().install_title, text().install_detail);
        alert.addButtonWithTitle(&ns(text().install));
        alert.addButtonWithTitle(&ns(text().quit));
        if alert.runModal() != NSAlertFirstButtonReturn {
            return Err(text().driver_required.into());
        }
        system::install_driver(&driver)
    }

    fn fail(&self, reason: &str) {
        self.alert(text().cannot_open, reason).runModal();
        NSApplication::sharedApplication(self.mtm()).terminate(None);
    }

    fn launch(&self) -> Result<(), Box<dyn std::error::Error>> {
        let library = Library::load(presets::default_path())?;
        let virtual_device = system::wait_for_virtual_device(Duration::from_secs(10))
            .ok_or(text().driver_missing)?;
        self.watch_changes();
        let draft = library.selected().clone();
        let router = Router::new(virtual_device, draft.settings(false))?
            .ok_or(text().audio_access_denied)?;
        let outputs = router.outputs()?;
        *self.ivars().state.borrow_mut() = Some(State {
            library,
            draft,
            bypass: false,
            router,
            outputs,
            selected_band: None,
            message: None,
            opens_at_login: system::opens_at_login(),
        });
        self.build_interface();
        self.refresh();
        Ok(())
    }

    fn build_interface(&self) {
        let mtm = self.mtm();
        let target: Retained<AnyObject> = self.retain().into();
        let panel = Panel::new(mtm, target.clone());
        let controller = self.retain();
        panel
            .curve
            .set_handler(move |event| controller.curve_event(event));

        let content = NSViewController::new(mtm);
        content.setView(&panel.view);
        let popover = NSPopover::new(mtm);
        popover.setContentViewController(Some(&content));
        popover.setContentSize(panel.view.frame().size);
        popover.setBehavior(NSPopoverBehavior::Transient);

        let status_item =
            NSStatusBar::systemStatusBar().statusItemWithLength(NSSquareStatusItemLength);
        if let Some(button) = status_item.button(mtm) {
            button.setImage(menu_bar_icon().as_deref());
            unsafe {
                button.setTarget(Some(&target));
                button.setAction(Some(sel!(togglePanel:)));
            }
            button.sendActionOn(NSEventMask::LeftMouseUp | NSEventMask::RightMouseUp);
        }
        let interface = Interface {
            panel,
            popover,
            status_item,
        };
        assert!(
            self.ivars().interface.set(interface).is_ok(),
            "la interfaz se crea una vez"
        );
    }

    /// Solo trabaja con el panel abierto; `updateMeter:` lo detiene al cerrarse.
    fn start_meter(&self) {
        let mut timer = self.ivars().timer.borrow_mut();
        if timer.is_some() {
            return;
        }
        self.ivars().ticks.set(0);
        let new = unsafe {
            NSTimer::timerWithTimeInterval_target_selector_userInfo_repeats(
                1.0 / FRAMES_PER_SECOND as f64,
                self,
                sel!(updateMeter:),
                None,
                true,
            )
        };
        // En los modos comunes sigue activo mientras se arrastra un control
        unsafe { NSRunLoop::mainRunLoop().addTimer_forMode(&new, NSRunLoopCommonModes) };
        *timer = Some(new);
    }

    fn show_quit_menu(&self, status_item: &NSStatusItem) {
        let mtm = self.mtm();
        let menu = NSMenu::new(mtm);
        unsafe {
            menu.addItemWithTitle_action_keyEquivalent(
                &ns(text().quit_app),
                Some(sel!(terminate:)),
                &ns("q"),
            )
        };
        // Con un menú asignado, el ícono dejaría de abrir el panel: solo se presta
        status_item.setMenu(Some(&menu));
        if let Some(button) = status_item.button(mtm) {
            unsafe { button.performClick(None) };
        }
        status_item.setMenu(None);
    }

    /// Los avisos de Core Audio llegan en otro hilo; aquí se agrupan y pasan al principal.
    fn watch_changes(&self) {
        let (sender, changes) = mpsc::channel();
        hal::notify_changes_to(sender.clone());
        let controller = MainThreadBound(self.retain());
        let controller = std::sync::Arc::new(controller);
        thread::spawn(move || {
            while changes.recv().is_ok() {
                // Un cambio físico genera varios avisos seguidos
                thread::sleep(Duration::from_millis(100));
                while changes.try_recv().is_ok() {}
                let (controller, sender) = (controller.clone(), sender.clone());
                DispatchQueue::main().exec_async(move || {
                    let controller = &controller;
                    if !controller.0.sync_outputs() {
                        // Un dispositivo recién conectado puede no estar listo: se reintenta
                        let _ = DispatchQueue::main().after(
                            dispatch2::DispatchTime::try_from(Duration::from_millis(500))
                                .unwrap_or(dispatch2::DispatchTime::NOW),
                            move || {
                                let _ = sender.send(());
                            },
                        );
                    }
                });
            }
        });
    }

    fn sync_outputs(&self) -> bool {
        let mut ready = true;
        self.update(|state| {
            let result = state.router.sync();
            ready = result.is_ok();
            state.outputs = state.router.outputs().map_err(|error| error.to_string())?;
            result.map_err(|error| (text().output_failed)(&error.to_string()))
        });
        ready
    }

    /// Cambia el estado, aplica el sonido y redibuja.
    fn update(&self, change: impl FnOnce(&mut State) -> Result<(), String>) {
        {
            let mut guard = self.ivars().state.borrow_mut();
            let Some(state) = guard.as_mut() else { return };
            state.message = change(state).err();
            let settings = state.draft.settings(state.bypass);
            if settings != *state.router.settings() {
                state.router.apply(settings);
            }
        }
        self.refresh();
    }

    fn refresh(&self) {
        // El préstamo termina aquí: redibujar puede disparar otras acciones
        let snapshot = self.ivars().state.borrow().as_ref().map(State::snapshot);
        if let (Some(snapshot), Some(interface)) = (snapshot, self.ivars().interface.get()) {
            interface.panel.refresh(&snapshot);
        }
    }

    fn edit_library(&self, change: impl FnOnce(&mut Library) -> presets::Result<()>) {
        self.update(|state| {
            change(&mut state.library).map_err(|error| error.to_string())?;
            state.draft = state.library.selected().clone();
            state.selected_band = None;
            Ok(())
        });
    }

    /// Agrega un perfil de AutoEQ, lo pone en uso y devuelve su nombre final.
    fn add_preset(&self, name: &str, profile: &str) -> Result<String, String> {
        self.end_editing();
        let mut result = Ok(());
        self.edit_library(|library| {
            let imported = library.import(name, profile);
            // El error se muestra en la ventana de búsqueda, no en el panel
            result = imported.map_err(|error| error.to_string());
            Ok(())
        });
        result.map(|()| self.preset_name().unwrap_or_default())
    }

    fn edit_band(&self, index: isize, change: impl FnOnce(&mut Band)) {
        self.update(|state| {
            let Some(band) = state.draft.bands.get_mut(index as usize) else {
                return Ok(());
            };
            change(band);
            state.selected_band = Some(index as usize);
            state.save()
        });
    }

    fn edit_number(
        &self,
        field: &NSTextField,
        range: (f64, f64),
        format: fn(f64) -> String,
        value: fn(&mut Band) -> &mut f64,
    ) {
        let text = field.stringValue().to_string();
        let number = text
            .trim()
            .replace(',', ".")
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite());
        self.edit_band(field.tag(), |band| {
            let value = value(band);
            // Salir del campo sin editar no debe redondear el valor original
            if let Some(number) = number
                && text != format(*value)
            {
                *value = number.clamp(range.0, range.1);
            }
        });
        // Si el texto no era un número, vuelve a mostrar el valor vigente
        self.refresh();
    }

    fn curve_event(&self, event: CurveEvent) {
        if matches!(event, CurveEvent::Select(_) | CurveEvent::Remove(_)) {
            self.end_editing();
        }
        self.update(|state| {
            match event {
                CurveEvent::Select(index) => state.selected_band = Some(index),
                CurveEvent::Add { frequency, gain_db } => state.add_band(frequency, gain_db)?,
                CurveEvent::Move {
                    index,
                    frequency,
                    gain_db,
                } => {
                    if let Some(band) = state.draft.bands.get_mut(index) {
                        band.frequency = frequency;
                        band.gain_db = gain_db;
                    }
                }
                CurveEvent::SetQ { index, q } => {
                    if let Some(band) = state.draft.bands.get_mut(index) {
                        band.q = q;
                    }
                }
                CurveEvent::Remove(index) => state.remove_band(index),
                CurveEvent::Commit => state.save()?,
            }
            Ok(())
        });
    }

    /// Confirma el campo en edición antes de que cambien las filas.
    fn end_editing(&self) {
        if let Some(interface) = self.ivars().interface.get()
            && let Some(window) = interface.panel.view.window()
        {
            window.makeFirstResponder(Some(&interface.panel.curve));
        }
    }

    fn preset_name(&self) -> Option<String> {
        let state = self.ivars().state.borrow();
        state
            .as_ref()
            .map(|state| state.library.selected().name.clone())
    }

    fn alert(&self, title: &str, detail: &str) -> Retained<NSAlert> {
        let alert = NSAlert::new(self.mtm());
        alert.setMessageText(&NSString::from_str(title));
        alert.setInformativeText(&NSString::from_str(detail));
        NSApplication::sharedApplication(self.mtm()).activate();
        alert
    }
}

/// Permite llevar el controlador a otro hilo sin usarlo en él.
struct MainThreadBound(Retained<Controller>);
unsafe impl Send for MainThreadBound {}
unsafe impl Sync for MainThreadBound {}

pub fn run() {
    let mtm = MainThreadMarker::new().expect("main corre en el hilo principal");
    let app = NSApplication::sharedApplication(mtm);
    // Solo en la barra de menús, sin ícono en el Dock
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    app.setMainMenu(Some(&edit_menu(mtm)));
    let controller = Controller::new(mtm);
    app.setDelegate(Some(ProtocolObject::from_ref(&*controller)));
    app.run();
}

/// Como plantilla, macOS le da el color que toca según la barra de menús.
fn menu_bar_icon() -> Option<Retained<NSImage>> {
    let svg = NSData::with_bytes(include_bytes!("../../assets/menubar.svg"));
    let icon = NSImage::initWithData(NSImage::alloc(), &svg)?;
    icon.setTemplate(true);
    icon.setAccessibilityDescription(Some(&ns("eqApp")));
    Some(icon)
}

/// Invisible, pero sin él no funcionan los atajos de edición en los campos.
fn edit_menu(mtm: MainThreadMarker) -> Retained<NSMenu> {
    let edit = NSMenu::new(mtm);
    for (title, action, key) in [
        (text().cut, sel!(cut:), "x"),
        (text().copy, sel!(copy:), "c"),
        (text().paste, sel!(paste:), "v"),
        (text().select_all, sel!(selectAll:), "a"),
        (text().quit_app, sel!(terminate:), "q"),
    ] {
        unsafe {
            edit.addItemWithTitle_action_keyEquivalent(
                &NSString::from_str(title),
                Some(action),
                &NSString::from_str(key),
            )
        };
    }
    let main = NSMenu::new(mtm);
    let item = NSMenuItem::new(mtm);
    item.setSubmenu(Some(&edit));
    main.addItem(&item);
    main
}

/// Dibuja el panel con datos de ejemplo, sin tocar el audio.
#[cfg(debug_assertions)]
pub fn save_snapshots(folder: &std::path::Path) {
    let mtm = MainThreadMarker::new().expect("main corre en el hilo principal");
    let app = NSApplication::sharedApplication(mtm);
    let band = |kind, frequency, gain_db, q| Band {
        kind,
        frequency,
        gain_db,
        q,
    };
    let snapshot = Snapshot {
        outputs: vec!["MacBook Air Speakers".into(), "DAC USB".into()],
        active_output: Some(1),
        presets: vec!["Flat".into(), "Sennheiser HD 600".into()],
        selected_preset: 1,
        settings: crate::eq::Settings {
            bypass: false,
            preamp_db: -6.3,
            bands: vec![
                band(BandKind::LowShelf, 105.0, 6.5, 0.7),
                band(BandKind::Peak, 125.0, -2.7, 0.55),
                band(BandKind::Peak, 8445.0, 3.3, 1.61),
                band(BandKind::Peak, 1298.0, -1.2, 2.14),
                band(BandKind::HighShelf, 10000.0, -3.1, 0.7),
                band(BandKind::Peak, 3158.0, -1.8, 3.67),
            ],
        },
        rate: DEFAULT_RATE,
        selected_band: Some(2),
        message: None,
        opens_at_login: false,
    };
    let empty = Snapshot {
        presets: vec!["Flat".into()],
        selected_preset: 0,
        settings: Default::default(),
        selected_band: None,
        message: Some((text().import_error)(2, &(text().unsupported_filter)("LP"))),
        ..Snapshot {
            outputs: snapshot.outputs.clone(),
            rate: DEFAULT_RATE,
            ..Default::default()
        }
    };
    let safari =
        NSRunningApplication::runningApplicationsWithBundleIdentifier(&ns("com.apple.Safari"));
    let processes: Vec<i32> = safari.iter().map(|app| app.processIdentifier()).collect();
    let example_apps = system::apps(&processes);
    // macOS carga los íconos en segundo plano, a partir del primer uso
    for icon in example_apps.iter().filter_map(|app| app.icon.as_ref()) {
        icon.TIFFRepresentation();
    }
    thread::sleep(Duration::from_secs(1));
    for (name, appearance, data) in [
        ("light", unsafe { NSAppearanceNameAqua }, &snapshot),
        ("dark", unsafe { NSAppearanceNameDarkAqua }, &snapshot),
        ("empty", unsafe { NSAppearanceNameAqua }, &empty),
    ] {
        app.setAppearance(NSAppearance::appearanceNamed(appearance).as_deref());
        let target: Retained<AnyObject> = NSObject::new().into();
        let panel = Panel::new(mtm, target);
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                panel.view.frame(),
                NSWindowStyleMask::Titled,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        window.setContentView(Some(&panel.view));
        panel.refresh(data);
        let mut playing = Vec::new();
        if data.selected_band.is_some() {
            let level = |i: usize| {
                let x = i as f64 / POINTS as f64;
                0.62 - 0.35 * x + 0.05 * (i as f64 * 1.7).sin() + 0.04 * (i as f64 * 0.6).cos()
            };
            panel
                .curve
                .set_spectrum(&std::array::from_fn::<_, POINTS, _>(level));
            playing = example_apps.clone();
        }
        panel.set_playing(playing);
        save_png(&window, &folder.join(format!("{name}.png")));
    }
    let search = SearchWindow::new(mtm, Box::new(|_, _| Ok(String::new())));
    search.set_entries(crate::autoeq::fetch_index().expect("hay internet"));
    let window = search.view().window().expect("hay ventana");
    save_png(&window, &folder.join("search.png"));
}

#[cfg(debug_assertions)]
fn save_png(window: &NSWindow, path: &std::path::Path) {
    let frame = window
        .contentView()
        .and_then(|view| unsafe { view.superview() })
        .expect("hay ventana");
    frame.layoutSubtreeIfNeeded();
    let bounds = frame.bounds();
    let image = frame
        .bitmapImageRepForCachingDisplayInRect(bounds)
        .expect("hay imagen");
    frame.cacheDisplayInRect_toBitmapImageRep(bounds, &image);
    let png = unsafe {
        image.representationUsingType_properties(
            NSBitmapImageFileType::PNG,
            &objc2_foundation::NSDictionary::new(),
        )
    };
    std::fs::write(path, png.expect("hay PNG").to_vec()).expect("se puede escribir");
}
