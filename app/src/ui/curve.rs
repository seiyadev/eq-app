//! Curva de respuesta con un punto arrastrable por banda.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSBezierPath, NSColor, NSEvent, NSEventPhase, NSFont, NSFontAttributeName,
    NSForegroundColorAttributeName, NSResponder, NSStringDrawing, NSView,
};
use objc2_foundation::{NSCopying, NSDictionary, NSPoint, NSRect, NSSize, NSString};

use crate::eq::{Settings, response_db};

pub const MIN_FREQUENCY: f64 = 20.0;
pub const MAX_FREQUENCY: f64 = 20000.0;
const RANGE_DB: f64 = 18.0;
const POINT_RADIUS: f64 = 6.0;
const HIT_RADIUS: f64 = 12.0;
const Q_RANGE: (f64, f64) = (0.1, 20.0);

pub enum CurveEvent {
    Select(usize),
    Add {
        frequency: f64,
        gain_db: f64,
    },
    Move {
        index: usize,
        frequency: f64,
        gain_db: f64,
    },
    SetQ {
        index: usize,
        q: f64,
    },
    Remove(usize),
    /// Terminó el gesto: hay que guardar.
    Commit,
}

#[derive(Default, Clone)]
pub struct CurveModel {
    pub settings: Settings,
    pub rate: f64,
    pub selected: Option<usize>,
}

type Handler = Rc<dyn Fn(CurveEvent)>;

#[derive(Default)]
pub struct Ivars {
    model: RefCell<CurveModel>,
    handler: RefCell<Option<Handler>>,
    dragged: Cell<Option<usize>>,
    /// Niveles de 0 a 1 repartidos a lo ancho.
    spectrum: RefCell<Vec<f64>>,
}

define_class!(
    #[unsafe(super(NSView, NSResponder))]
    #[thread_kind = MainThreadOnly]
    #[name = "EQCurveView"]
    #[ivars = Ivars]
    pub struct CurveView;

    impl CurveView {
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            self.draw();
        }

        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            if let Some(window) = self.window() {
                window.makeFirstResponder(Some(self));
            }
            let point = self.location(event);
            let hit = self.band_at(point);
            self.ivars().dragged.set(hit);
            match hit {
                Some(index) => self.send(CurveEvent::Select(index)),
                None if event.clickCount() == 2 => {
                    let (frequency, gain_db) = value_at(self.size(), point);
                    self.send(CurveEvent::Add { frequency, gain_db });
                    self.send(CurveEvent::Commit);
                }
                None => {}
            }
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            if let Some(index) = self.ivars().dragged.get() {
                let (frequency, gain_db) = value_at(self.size(), self.location(event));
                self.send(CurveEvent::Move { index, frequency, gain_db });
            }
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, _event: &NSEvent) {
            if self.ivars().dragged.take().is_some() {
                self.send(CurveEvent::Commit);
            }
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, event: &NSEvent) {
            // Sin inercia: Q debe parar cuando paran los dedos
            if event.momentumPhase() != NSEventPhase::None {
                return;
            }
            let current = {
                let model = self.ivars().model.borrow();
                model
                    .selected
                    .and_then(|index| Some((index, model.settings.bands.get(index)?.q)))
            };
            let Some((index, q)) = current else { return };
            let q = (q * (event.scrollingDeltaY() * 0.01).exp()).clamp(Q_RANGE.0, Q_RANGE.1);
            self.send(CurveEvent::SetQ { index, q });
            if event.phase() == NSEventPhase::None || event.phase() == NSEventPhase::Ended {
                self.send(CurveEvent::Commit);
            }
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            const DELETE: u16 = 51;
            const FORWARD_DELETE: u16 = 117;
            let selected = self.ivars().model.borrow().selected;
            match selected {
                Some(index) if [DELETE, FORWARD_DELETE].contains(&event.keyCode()) => {
                    self.send(CurveEvent::Remove(index));
                    self.send(CurveEvent::Commit);
                }
                _ => unsafe { msg_send![super(self), keyDown: event] },
            }
        }
    }
);

impl CurveView {
    pub fn new(mtm: MainThreadMarker, frame: NSRect) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars::default());
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }

    pub fn set_handler(&self, handler: impl Fn(CurveEvent) + 'static) {
        *self.ivars().handler.borrow_mut() = Some(Rc::new(handler));
    }

    pub fn set_model(&self, model: CurveModel) {
        *self.ivars().model.borrow_mut() = model;
        self.setNeedsDisplay(true);
    }

    pub fn set_spectrum(&self, levels: &[f64]) {
        let mut spectrum = self.ivars().spectrum.borrow_mut();
        // En silencio no hay nada que redibujar
        if *spectrum != levels {
            *spectrum = levels.to_vec();
            self.setNeedsDisplay(true);
        }
    }

    fn send(&self, event: CurveEvent) {
        // Se suelta el préstamo antes de llamar: el handler vuelve a entrar en la vista
        let handler = self.ivars().handler.borrow().clone();
        if let Some(handler) = handler {
            handler(event);
        }
    }

    fn size(&self) -> NSSize {
        self.bounds().size
    }

    fn location(&self, event: &NSEvent) -> NSPoint {
        self.convertPoint_fromView(event.locationInWindow(), None)
    }

    fn band_at(&self, point: NSPoint) -> Option<usize> {
        let model = self.ivars().model.borrow();
        let size = self.size();
        let distance = |index: usize| {
            let band = &model.settings.bands[index];
            let center = point_at(size, band.frequency, band.gain_db);
            (center.x - point.x).hypot(center.y - point.y)
        };
        (0..model.settings.bands.len())
            .filter(|&index| distance(index) <= HIT_RADIUS)
            .min_by(|&a, &b| distance(a).total_cmp(&distance(b)))
    }

    fn draw(&self) {
        let model = self.ivars().model.borrow();
        let bounds = self.bounds();
        let size = bounds.size;

        NSColor::quaternarySystemFillColor().setFill();
        let background =
            NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(bounds, 12.0, 12.0);
        background.fill();
        background.addClip();
        draw_spectrum(size, &self.ivars().spectrum.borrow());
        draw_grid(size);

        let accent = if model.settings.bypass {
            NSColor::tertiaryLabelColor()
        } else {
            NSColor::controlAccentColor()
        };
        // Sin preamp ni bypass: así los puntos quedan sobre su curva
        let shape = Settings {
            bypass: false,
            preamp_db: 0.0,
            bands: model.settings.bands.clone(),
        };
        let curve = NSBezierPath::bezierPath();
        for step in 0..=(size.width as usize / 2) {
            let x = step as f64 * 2.0;
            let (frequency, _) = value_at(size, NSPoint::new(x, 0.0));
            let y = unclamped_y(size, response_db(&shape, model.rate, frequency));
            let point = NSPoint::new(x, y);
            if step == 0 {
                curve.moveToPoint(point)
            } else {
                curve.lineToPoint(point)
            }
        }
        let area = curve.copy();
        let zero = unclamped_y(size, 0.0);
        area.lineToPoint(NSPoint::new(size.width, zero));
        area.lineToPoint(NSPoint::new(0.0, zero));
        area.closePath();
        accent.colorWithAlphaComponent(0.18).setFill();
        area.fill();
        accent.setStroke();
        curve.setLineWidth(2.0);
        curve.stroke();

        for (index, band) in model.settings.bands.iter().enumerate() {
            let center = point_at(size, band.frequency, band.gain_db);
            let selected = model.selected == Some(index);
            let circle = |radius: f64| {
                NSBezierPath::bezierPathWithOvalInRect(NSRect::new(
                    NSPoint::new(center.x - radius, center.y - radius),
                    NSSize::new(radius * 2.0, radius * 2.0),
                ))
            };
            if selected {
                accent.colorWithAlphaComponent(0.3).setFill();
                circle(POINT_RADIUS + 4.0).fill();
            }
            let dot = circle(POINT_RADIUS);
            if selected {
                accent.setFill()
            } else {
                NSColor::controlBackgroundColor().setFill()
            }
            dot.fill();
            dot.setLineWidth(2.0);
            dot.stroke();
        }
    }
}

/// Comparte el eje de frecuencias con la curva; la altura es el nivel, de -80 a 0 dB.
fn draw_spectrum(size: NSSize, levels: &[f64]) {
    let step = size.width / levels.len().max(1) as f64;
    let path = NSBezierPath::bezierPath();
    path.moveToPoint(NSPoint::ZERO);
    for (index, level) in levels.iter().enumerate() {
        let x = (index as f64 + 0.5) * step;
        path.lineToPoint(NSPoint::new(x, level * size.height));
    }
    path.lineToPoint(NSPoint::new(size.width, 0.0));
    path.closePath();
    NSColor::secondaryLabelColor()
        .colorWithAlphaComponent(0.14)
        .setFill();
    path.fill();
}

fn draw_grid(size: NSSize) {
    let line = |from: NSPoint, to: NSPoint, strong: bool| {
        let path = NSBezierPath::bezierPath();
        path.moveToPoint(from);
        path.lineToPoint(to);
        path.setLineWidth(1.0);
        let color = NSColor::separatorColor();
        if strong {
            color.setStroke()
        } else {
            color.colorWithAlphaComponent(0.06).setStroke()
        }
        path.stroke();
    };
    let font = NSFont::systemFontOfSize(9.0);
    let color = NSColor::secondaryLabelColor();
    let attributes: Retained<NSDictionary<NSString, AnyObject>> = unsafe {
        NSDictionary::from_slices(
            &[NSFontAttributeName, NSForegroundColorAttributeName],
            &[font.as_ref() as &AnyObject, color.as_ref() as &AnyObject],
        )
    };
    let label = |text: &str, point: NSPoint| unsafe {
        NSString::from_str(text).drawAtPoint_withAttributes(point, Some(&attributes));
    };
    for frequency in [50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0, 10000.0] {
        let x = point_at(size, frequency, 0.0).x;
        line(NSPoint::new(x, 0.0), NSPoint::new(x, size.height), false);
        let text = if frequency < 1000.0 {
            format!("{frequency}")
        } else {
            format!("{}k", frequency / 1000.0)
        };
        label(&text, NSPoint::new(x + 3.0, 3.0));
    }
    for gain in [-12.0, -6.0, 0.0, 6.0, 12.0] {
        let y = unclamped_y(size, gain);
        line(
            NSPoint::new(0.0, y),
            NSPoint::new(size.width, y),
            gain == 0.0,
        );
        let sign = if gain > 0.0 { "+" } else { "" };
        label(&format!("{sign}{gain}"), NSPoint::new(5.0, y + 1.0));
    }
}

/// El oído percibe la frecuencia por octavas; por eso el eje es logarítmico.
fn value_at(size: NSSize, point: NSPoint) -> (f64, f64) {
    let position = (point.x / size.width).clamp(0.0, 1.0);
    let frequency = MIN_FREQUENCY * (MAX_FREQUENCY / MIN_FREQUENCY).powf(position);
    let gain_db = ((point.y / size.height).clamp(0.0, 1.0) * 2.0 - 1.0) * RANGE_DB;
    (frequency, gain_db)
}

fn point_at(size: NSSize, frequency: f64, gain_db: f64) -> NSPoint {
    let position = (frequency / MIN_FREQUENCY).ln() / (MAX_FREQUENCY / MIN_FREQUENCY).ln();
    // Un punto fuera de rango queda en el borde, para poder agarrarlo
    let y = unclamped_y(size, gain_db.clamp(-RANGE_DB, RANGE_DB));
    NSPoint::new(position.clamp(0.0, 1.0) * size.width, y)
}

fn unclamped_y(size: NSSize, gain_db: f64) -> f64 {
    (gain_db / RANGE_DB + 1.0) / 2.0 * size.height
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_and_values_are_inverse() {
        let size = NSSize::new(408.0, 190.0);
        for (frequency, gain_db) in [(20.0, -18.0), (105.0, 6.5), (1000.0, 0.0), (20000.0, 18.0)] {
            let (f, g) = value_at(size, point_at(size, frequency, gain_db));
            assert!((f / frequency - 1.0).abs() < 1e-9 && (g - gain_db).abs() < 1e-9);
        }
        assert_eq!(point_at(size, 1000.0, 40.0).y, size.height);
        assert_eq!(point_at(size, 5.0, 0.0).x, 0.0);
    }
}
