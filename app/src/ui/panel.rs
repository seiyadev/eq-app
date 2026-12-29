//! Panel que se abre desde la barra de menús. Solo muestra estado; las acciones van a `target`.

use std::cell::{Cell, RefCell};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::*;
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString, ns_string};

use super::curve::{CurveModel, CurveView};
use crate::eq::{Band, BandKind, Settings};
use crate::i18n::{ns, text};
use crate::system::App;

pub const SIZE: NSSize = NSSize::new(440.0, 592.0);
const MARGIN: f64 = 16.0;
const INNER: f64 = SIZE.width - MARGIN * 2.0;
const ROW: f64 = 32.0;
pub const PREAMP_RANGE: (f64, f64) = (-24.0, 6.0);
pub const KINDS: [BandKind; 3] = [BandKind::Peak, BandKind::LowShelf, BandKind::HighShelf];

/// Todo lo que el panel necesita para dibujarse.
#[derive(Default)]
pub struct Snapshot {
    pub outputs: Vec<String>,
    pub active_output: Option<usize>,
    pub presets: Vec<String>,
    pub selected_preset: usize,
    pub settings: Settings,
    pub rate: f64,
    pub selected_band: Option<usize>,
    pub message: Option<String>,
    pub opens_at_login: bool,
}

#[derive(Default)]
struct RowsIvars {
    selected: Cell<Option<usize>>,
}

define_class!(
    // Con el origen arriba, las posiciones se leen de arriba abajo
    #[unsafe(super(NSView, NSResponder))]
    #[thread_kind = MainThreadOnly]
    #[name = "EQRowsView"]
    #[ivars = RowsIvars]
    struct RowsView;

    impl RowsView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            if let Some(index) = self.ivars().selected.get() {
                let row = rect(0.0, index as f64 * ROW, self.bounds().size.width, ROW);
                NSColor::controlAccentColor().colorWithAlphaComponent(0.14).setFill();
                NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(row, 8.0, 8.0).fill();
            }
        }
    }
);

impl RowsView {
    fn new(mtm: MainThreadMarker, frame: NSRect) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(RowsIvars::default());
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }
}

struct BandRow {
    view: Retained<NSView>,
    kind: Retained<NSPopUpButton>,
    frequency: Retained<NSTextField>,
    gain: Retained<NSTextField>,
    q: Retained<NSTextField>,
}

pub struct Panel {
    mtm: MainThreadMarker,
    target: Retained<AnyObject>,
    pub view: Retained<NSView>,
    pub curve: Retained<CurveView>,
    outputs: Retained<NSPopUpButton>,
    enabled: Retained<NSSwitch>,
    presets: Retained<NSPopUpButton>,
    preamp: Retained<NSSlider>,
    preamp_value: Retained<NSTextField>,
    bands: Retained<RowsView>,
    empty: Retained<NSTextField>,
    message: Retained<NSTextField>,
    login: Option<Retained<NSMenuItem>>,
    playing: Retained<NSView>,
    apps: RefCell<Option<Vec<App>>>,
    rows: RefCell<Vec<BandRow>>,
}

impl Panel {
    /// `target` debe implementar los selectores que se usan aquí.
    pub fn new(mtm: MainThreadMarker, target: Retained<AnyObject>) -> Self {
        let view = RowsView::new(mtm, NSRect::new(NSPoint::ZERO, SIZE));
        let popup = |frame, action| {
            let popup =
                NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), frame, false);
            unsafe {
                popup.setTarget(Some(&target));
                popup.setAction(Some(action));
            }
            view.addSubview(&popup);
            popup
        };

        let outputs = popup(rect(MARGIN, 14.0, 300.0, 26.0), sel!(selectOutput:));
        outputs.setAccessibilityLabel(Some(&ns(text().output)));
        let enabled = NSSwitch::new(mtm);
        enabled.setAccessibilityLabel(Some(&ns(text().enable_eq)));
        unsafe {
            enabled.setTarget(Some(&target));
            enabled.setAction(Some(sel!(toggleEnabled:)));
        }
        let switch_size = enabled.fittingSize();
        let switch_x = SIZE.width - MARGIN - switch_size.width;
        enabled.setFrame(rect(
            switch_x,
            27.0 - switch_size.height / 2.0,
            switch_size.width,
            switch_size.height,
        ));
        view.addSubview(&enabled);
        let eq_label = label(mtm, "EQ", rect(switch_x - 36.0, 18.0, 30.0, 18.0));
        eq_label.setAlignment(NSTextAlignment::Right);
        view.addSubview(&eq_label);

        let curve = CurveView::new(mtm, rect(MARGIN, 52.0, INNER, 190.0));
        curve.setAccessibilityLabel(Some(&ns(text().curve)));
        curve.setToolTip(Some(&ns(text().curve_help)));
        view.addSubview(&curve);

        let playing = NSView::initWithFrame(NSView::alloc(mtm), rect(MARGIN, 249.0, INNER, 18.0));
        view.addSubview(&playing);

        let presets = popup(rect(MARGIN, 278.0, INNER - 60.0, 26.0), sel!(selectPreset:));
        presets.setAccessibilityLabel(Some(ns_string!("Preset")));
        let actions = actions_menu(mtm, &target);
        let login = actions.itemWithTitle(&ns(text().open_at_login));
        view.addSubview(&actions);

        view.addSubview(&label(mtm, "Preamp", rect(MARGIN, 318.0, 56.0, 18.0)));
        let preamp = unsafe {
            NSSlider::sliderWithValue_minValue_maxValue_target_action(
                0.0,
                PREAMP_RANGE.0,
                PREAMP_RANGE.1,
                Some(&target),
                Some(sel!(changePreamp:)),
                mtm,
            )
        };
        preamp.setFrame(rect(MARGIN + 62.0, 314.0, INNER - 62.0 - 70.0, 26.0));
        preamp.setAccessibilityLabel(Some(ns_string!("Preamp")));
        view.addSubview(&preamp);
        let preamp_value = label(mtm, "", rect(SIZE.width - MARGIN - 64.0, 318.0, 64.0, 18.0));
        preamp_value.setAlignment(NSTextAlignment::Right);
        view.addSubview(&preamp_value);

        let title = label(mtm, text().bands, rect(MARGIN, 354.0, 200.0, 18.0));
        title.setFont(Some(&NSFont::boldSystemFontOfSize(13.0)));
        view.addSubview(&title);
        let add = symbol_button(mtm, "plus", text().add_band, &target, sel!(addBand:));
        add.setFrame(rect(SIZE.width - MARGIN - 32.0, 349.0, 32.0, 28.0));
        view.addSubview(&add);

        let scroll = NSScrollView::initWithFrame(
            NSScrollView::alloc(mtm),
            rect(MARGIN, 382.0, INNER, ROW * 5.5),
        );
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        scroll.setScrollerStyle(NSScrollerStyle::Overlay);
        scroll.setDrawsBackground(false);
        let bands = RowsView::new(mtm, rect(0.0, 0.0, INNER, 0.0));
        scroll.setDocumentView(Some(&bands));
        view.addSubview(&scroll);
        let empty = label(mtm, text().no_bands, rect(MARGIN, 456.0, INNER, 18.0));
        empty.setAlignment(NSTextAlignment::Center);
        empty.setTextColor(Some(&NSColor::secondaryLabelColor()));
        view.addSubview(&empty);

        let message = label(mtm, "", rect(MARGIN, 566.0, INNER, 16.0));
        message.setFont(Some(&NSFont::systemFontOfSize(11.0)));
        message.setTextColor(Some(&NSColor::systemRedColor()));
        message.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        view.addSubview(&message);

        Self {
            mtm,
            target,
            view: Retained::into_super(view),
            curve,
            outputs,
            enabled,
            presets,
            preamp,
            preamp_value,
            bands,
            empty,
            message,
            login,
            playing,
            apps: RefCell::default(),
            rows: RefCell::default(),
        }
    }

    pub fn refresh(&self, snapshot: &Snapshot) {
        fill(&self.outputs, &snapshot.outputs, snapshot.active_output);
        fill(
            &self.presets,
            &snapshot.presets,
            Some(snapshot.selected_preset),
        );
        let settings = &snapshot.settings;
        self.enabled.setState(if settings.bypass {
            NSControlStateValueOff
        } else {
            NSControlStateValueOn
        });
        self.preamp.setDoubleValue(settings.preamp_db);
        set_text(&self.preamp_value, &format!("{:.1} dB", settings.preamp_db));
        self.curve.set_model(CurveModel {
            settings: settings.clone(),
            rate: snapshot.rate,
            selected: snapshot.selected_band,
        });
        self.refresh_bands(&settings.bands, snapshot.selected_band);
        if let Some(login) = &self.login {
            login.setState(if snapshot.opens_at_login {
                NSControlStateValueOn
            } else {
                NSControlStateValueOff
            });
        }
        let message = snapshot.message.as_deref().unwrap_or_default();
        set_text(&self.message, message);
        self.message.setToolTip(Some(&NSString::from_str(message)));
    }

    /// Muestra las apps que suenan; si no caben todas, indica cuántas faltan.
    pub fn set_playing(&self, apps: Vec<App>) {
        if self.apps.borrow().as_ref() == Some(&apps) {
            return;
        }
        for view in self.playing.subviews().iter() {
            view.removeFromSuperview();
        }
        let mut x = 0.0;
        let add_text = |text: &str, x: &mut f64| {
            let field = label(self.mtm, text, rect(*x, 0.0, 0.0, 18.0));
            field.setTextColor(Some(&NSColor::secondaryLabelColor()));
            field.setFont(Some(&NSFont::systemFontOfSize(12.0)));
            field.sizeToFit();
            *x += field.frame().size.width;
            self.playing.addSubview(&field);
        };
        if apps.is_empty() {
            add_text(text().nothing_playing, &mut x);
        } else {
            add_text(text().playing, &mut x);
        }
        for (index, app) in apps.iter().enumerate() {
            if x > INNER - 130.0 {
                add_text(&format!("+{}", apps.len() - index), &mut x);
                break;
            }
            if let Some(icon) = &app.icon {
                let image = NSImageView::imageViewWithImage(icon, self.mtm);
                image.setFrame(rect(x + 4.0, 0.0, 16.0, 16.0));
                self.playing.addSubview(&image);
                x += 21.0;
            }
            add_text(&app.name, &mut x);
            x += 4.0;
        }
        self.apps.replace(Some(apps));
    }

    fn refresh_bands(&self, bands: &[Band], selected: Option<usize>) {
        let mut rows = self.rows.borrow_mut();
        while rows.len() > bands.len() {
            rows.pop()
                .expect("hay filas de más")
                .view
                .removeFromSuperview();
        }
        while rows.len() < bands.len() {
            let row = self.new_row(rows.len());
            self.bands.addSubview(&row.view);
            rows.push(row);
        }
        self.bands
            .setFrameSize(NSSize::new(INNER, bands.len() as f64 * ROW));
        for (row, band) in rows.iter().zip(bands) {
            let kind = KINDS
                .iter()
                .position(|kind| *kind == band.kind)
                .unwrap_or(0);
            row.kind.selectItemAtIndex(kind as isize);
            set_text(&row.frequency, &format_frequency(band.frequency));
            set_text(&row.gain, &format_gain(band.gain_db));
            set_text(&row.q, &format_q(band.q));
        }
        self.empty.setHidden(!bands.is_empty());
        let previous = self.bands.ivars().selected.replace(selected);
        self.bands.setNeedsDisplay(true);
        if previous != selected
            && let Some(index) = selected
        {
            self.bands
                .scrollRectToVisible(rect(0.0, index as f64 * ROW, INNER, ROW));
        }
    }

    fn new_row(&self, index: usize) -> BandRow {
        let mtm = self.mtm;
        let view = NSView::initWithFrame(
            NSView::alloc(mtm),
            rect(0.0, index as f64 * ROW, INNER, ROW),
        );
        let kind = NSPopUpButton::initWithFrame_pullsDown(
            NSPopUpButton::alloc(mtm),
            rect(6.0, 4.0, 112.0, 24.0),
            false,
        );
        for title in text().kinds {
            kind.addItemWithTitle(&NSString::from_str(title));
        }
        kind.setTag(index as isize);
        kind.setAccessibilityLabel(Some(&ns(text().filter_kind)));
        unsafe {
            kind.setTarget(Some(&self.target));
            kind.setAction(Some(sel!(changeKind:)));
        }
        view.addSubview(&kind);

        let field = |x: f64, width: f64, name: &str, action: Sel| {
            let field =
                NSTextField::initWithFrame(NSTextField::alloc(mtm), rect(x, 5.0, width, 22.0));
            field.setAlignment(NSTextAlignment::Right);
            field.setBezelStyle(NSTextFieldBezelStyle::RoundedBezel);
            field.setTag(index as isize);
            field.setAccessibilityLabel(Some(&NSString::from_str(name)));
            unsafe {
                field.setTarget(Some(&self.target));
                field.setAction(Some(action));
            }
            if let Some(cell) = field.cell() {
                cell.setSendsActionOnEndEditing(true);
            }
            view.addSubview(&field);
            field
        };
        let frequency = field(126.0, 64.0, text().frequency, sel!(changeFrequency:));
        let gain = field(220.0, 54.0, text().gain, sel!(changeGain:));
        let q = field(318.0, 50.0, "Q", sel!(changeQ:));
        for (text, x) in [("Hz", 193.0), ("dB", 277.0), ("Q", 303.0)] {
            let unit = label(mtm, text, rect(x, 8.0, 24.0, 16.0));
            unit.setTextColor(Some(&NSColor::secondaryLabelColor()));
            view.addSubview(&unit);
        }
        let remove = symbol_button(
            mtm,
            "minus",
            text().remove_band,
            &self.target,
            sel!(removeBand:),
        );
        remove.setTag(index as isize);
        remove.setBordered(false);
        remove.setFrame(rect(376.0, 4.0, 24.0, 24.0));
        view.addSubview(&remove);
        BandRow {
            view,
            kind,
            frequency,
            gain,
            q,
        }
    }
}

fn actions_menu(mtm: MainThreadMarker, target: &AnyObject) -> Retained<NSPopUpButton> {
    let menu = NSPopUpButton::initWithFrame_pullsDown(
        NSPopUpButton::alloc(mtm),
        rect(SIZE.width - MARGIN - 52.0, 278.0, 52.0, 26.0),
        true,
    );
    menu.setAccessibilityLabel(Some(&ns(text().actions)));
    // En un menú desplegable, el primer elemento es el título del botón
    menu.addItemWithTitle(ns_string!(""));
    if let Some(title) = menu.itemAtIndex(0) {
        title.setImage(symbol("ellipsis", text().actions).as_deref());
    }
    let items = [
        (text().duplicate, sel!(duplicatePreset:)),
        (text().rename_menu, sel!(renamePreset:)),
        (text().search_menu, sel!(searchPresets:)),
        (text().import_menu, sel!(importPreset:)),
        (text().delete_menu, sel!(deletePreset:)),
        (text().open_at_login, sel!(toggleOpenAtLogin:)),
        (text().uninstall_menu, sel!(uninstallDriver:)),
        (text().quit_app, sel!(quit:)),
    ];
    for (title, action) in items {
        if title == text().open_at_login
            && let Some(menu) = menu.menu()
        {
            menu.addItem(&NSMenuItem::separatorItem(mtm));
        }
        menu.addItemWithTitle(&NSString::from_str(title));
        if let Some(item) = menu.lastItem() {
            unsafe {
                item.setTarget(Some(target));
                item.setAction(Some(action));
            }
        }
    }
    menu
}

pub fn symbol(name: &str, description: &str) -> Option<Retained<NSImage>> {
    NSImage::imageWithSystemSymbolName_accessibilityDescription(
        &NSString::from_str(name),
        Some(&NSString::from_str(description)),
    )
}

fn symbol_button(
    mtm: MainThreadMarker,
    name: &str,
    description: &str,
    target: &AnyObject,
    action: Sel,
) -> Retained<NSButton> {
    let button = NSButton::new(mtm);
    button.setTitle(ns_string!(""));
    button.setImage(symbol(name, description).as_deref());
    button.setBezelStyle(NSBezelStyle::Automatic);
    button.setToolTip(Some(&NSString::from_str(description)));
    unsafe {
        button.setTarget(Some(target));
        button.setAction(Some(action));
    }
    button
}

pub fn label(mtm: MainThreadMarker, text: &str, frame: NSRect) -> Retained<NSTextField> {
    let label = NSTextField::labelWithString(&NSString::from_str(text), mtm);
    label.setFrame(frame);
    label
}

fn fill(popup: &NSPopUpButton, titles: &[String], selected: Option<usize>) {
    popup.removeAllItems();
    // Por menú y no por título: dos salidas pueden llamarse igual
    if let Some(menu) = popup.menu() {
        for title in titles {
            unsafe {
                menu.addItemWithTitle_action_keyEquivalent(
                    &NSString::from_str(title),
                    None,
                    ns_string!(""),
                )
            };
        }
    }
    popup.selectItemAtIndex(selected.map_or(-1, |index| index as isize));
}

/// No reescribe un campo igual, para no mover el cursor mientras se edita.
fn set_text(field: &NSTextField, text: &str) {
    if field.stringValue().to_string() != text {
        field.setStringValue(&NSString::from_str(text));
    }
}

pub fn format_frequency(value: f64) -> String {
    format!("{value:.0}")
}

pub fn format_gain(value: f64) -> String {
    format!("{value:.1}")
}

pub fn format_q(value: f64) -> String {
    format!("{value:.2}")
}

pub fn rect(x: f64, y: f64, width: f64, height: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(width, height))
}
