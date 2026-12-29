//! Ventana para buscar perfiles de AutoEQ y agregarlos como presets.

use std::cell::{Cell, OnceCell, RefCell};
use std::thread;

use dispatch2::{DispatchQueue, MainThreadBound};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send, sel};
use objc2_app_kit::*;
use objc2_foundation::{NSIndexSet, NSNotification, NSObject, NSObjectProtocol, NSSize, ns_string};

use super::panel::{label, rect};
use crate::autoeq::{self, Entry};
use crate::i18n::{ns, text};

const SIZE: NSSize = NSSize::new(520.0, 420.0);
const MARGIN: f64 = 16.0;
const INNER: f64 = SIZE.width - MARGIN * 2.0;

/// Recibe el nombre y el perfil descargado; devuelve el nombre final del preset.
type Handler = Box<dyn Fn(&str, &str) -> Result<String, String>>;

struct Views {
    window: Retained<NSWindow>,
    field: Retained<NSSearchField>,
    table: Retained<NSTableView>,
    status: Retained<NSTextField>,
    add: Retained<NSButton>,
}

pub struct Ivars {
    views: OnceCell<Views>,
    handler: Handler,
    entries: RefCell<Vec<Entry>>,
    found: RefCell<Vec<usize>>,
    busy: Cell<bool>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "EQSearchWindow"]
    #[ivars = Ivars]
    pub struct SearchWindow;

    unsafe impl NSObjectProtocol for SearchWindow {}

    unsafe impl NSControlTextEditingDelegate for SearchWindow {}

    unsafe impl NSTableViewDataSource for SearchWindow {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn row_count(&self, _table: &NSTableView) -> isize {
            self.ivars().found.borrow().len() as isize
        }
    }

    unsafe impl NSTableViewDelegate for SearchWindow {
        #[unsafe(method_id(tableView:viewForTableColumn:row:))]
        fn cell(
            &self,
            _table: &NSTableView,
            column: Option<&NSTableColumn>,
            row: isize,
        ) -> Option<Retained<NSView>> {
            self.new_cell(column, row)
        }

        #[unsafe(method(tableViewSelectionDidChange:))]
        fn selection_changed(&self, _notification: &NSNotification) {
            self.refresh_button();
        }
    }

    impl SearchWindow {
        #[unsafe(method(search:))]
        fn search(&self, _sender: Option<&AnyObject>) {
            self.show_results();
        }

        #[unsafe(method(add:))]
        fn add(&self, _sender: Option<&AnyObject>) {
            self.add_selected();
        }
    }
);

impl SearchWindow {
    pub fn new(mtm: MainThreadMarker, handler: Handler) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars {
            views: OnceCell::new(),
            handler,
            entries: RefCell::default(),
            found: RefCell::default(),
            busy: Cell::new(false),
        });
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        let views = this.build();
        assert!(this.ivars().views.set(views).is_ok(), "se crea una vez");
        this
    }

    pub fn open(&self) {
        let views = self.views();
        views.window.makeKeyAndOrderFront(None);
        views.window.makeFirstResponder(Some(&views.field));
        // La lista se descarga una vez por sesión; si falló, reabrir reintenta
        if self.ivars().entries.borrow().is_empty() && !self.ivars().busy.get() {
            self.start(
                text().autoeq_loading,
                autoeq::fetch_index,
                |this, index| match index {
                    Ok(entries) => this.set_entries(entries),
                    Err(error) => this.show_status(&error, true),
                },
            );
        }
    }

    pub fn set_entries(&self, entries: Vec<Entry>) {
        self.ivars().found.borrow_mut().clear();
        self.ivars().entries.replace(entries);
        self.show_results();
    }

    #[cfg(debug_assertions)]
    pub fn view(&self) -> Retained<NSView> {
        self.views().window.contentView().expect("hay contenido")
    }

    fn views(&self) -> &Views {
        self.ivars().views.get().expect("se crean en `new`")
    }

    fn build(&self) -> Views {
        let mtm = self.mtm();
        let target: &AnyObject = self;
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                rect(0.0, 0.0, SIZE.width, SIZE.height),
                NSWindowStyleMask::Titled | NSWindowStyleMask::Closable,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        unsafe { window.setReleasedWhenClosed(false) };
        window.setTitle(&ns(text().autoeq_title));
        window.center();
        let view = window.contentView().expect("hay contenido");

        let field = NSSearchField::initWithFrame(
            NSSearchField::alloc(mtm),
            rect(MARGIN, SIZE.height - 44.0, INNER, 28.0),
        );
        field.setPlaceholderString(Some(&ns(text().autoeq_placeholder)));
        field.setSendsSearchStringImmediately(true);
        unsafe {
            field.setTarget(Some(target));
            field.setAction(Some(sel!(search:)));
        }
        view.addSubview(&field);

        let table = NSTableView::new(mtm);
        for (identifier, title, width) in [
            (ns_string!("model"), text().autoeq_model, 290.0),
            (ns_string!("source"), text().autoeq_source, 160.0),
        ] {
            let column = NSTableColumn::initWithIdentifier(NSTableColumn::alloc(mtm), identifier);
            column.setTitle(&ns(title));
            column.setWidth(width);
            column.setEditable(false);
            table.addTableColumn(&column);
        }
        table.setRowHeight(20.0);
        table.setUsesAlternatingRowBackgroundColors(true);
        table.setAccessibilityLabel(Some(&ns(text().autoeq_title)));
        unsafe {
            table.setDataSource(Some(ProtocolObject::from_ref(self)));
            table.setDelegate(Some(ProtocolObject::from_ref(self)));
            table.setTarget(Some(target));
            table.setDoubleAction(Some(sel!(add:)));
        }
        let scroll = NSScrollView::initWithFrame(
            NSScrollView::alloc(mtm),
            rect(MARGIN, 56.0, INNER, SIZE.height - 112.0),
        );
        scroll.setHasVerticalScroller(true);
        scroll.setBorderType(NSBorderType::LineBorder);
        scroll.setDocumentView(Some(&table));
        view.addSubview(&scroll);

        let status = label(mtm, "", rect(MARGIN, 19.0, INNER - 120.0, 18.0));
        status.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        view.addSubview(&status);
        let add = unsafe {
            NSButton::buttonWithTitle_target_action(
                &ns(text().autoeq_add),
                Some(target),
                Some(sel!(add:)),
                mtm,
            )
        };
        add.setFrame(rect(SIZE.width - MARGIN - 110.0, 12.0, 110.0, 32.0));
        add.setKeyEquivalent(ns_string!("\r"));
        add.setEnabled(false);
        view.addSubview(&add);
        Views {
            window,
            field,
            table,
            status,
            add,
        }
    }

    fn new_cell(&self, column: Option<&NSTableColumn>, row: isize) -> Option<Retained<NSView>> {
        let entries = self.ivars().entries.borrow();
        let entry = &entries[*self.ivars().found.borrow().get(row as usize)?];
        let is_source = column?.identifier().to_string() == "source";
        let value = if is_source {
            &entry.source
        } else {
            &entry.model
        };
        let cell = label(self.mtm(), value, rect(0.0, 0.0, 0.0, 0.0));
        cell.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        cell.setToolTip(Some(&ns(value)));
        if is_source {
            cell.setTextColor(Some(&NSColor::secondaryLabelColor()));
        }
        Some(Retained::into_super(Retained::into_super(cell)))
    }

    fn show_results(&self) {
        let views = self.views();
        let query = views.field.stringValue().to_string();
        let found = autoeq::search(&self.ivars().entries.borrow(), &query);
        let count = found.len();
        self.ivars().found.replace(found);
        views.table.reloadData();
        // Con una búsqueda escrita, Intro agrega el primer resultado
        if count > 0 && !query.trim().is_empty() {
            let first = NSIndexSet::indexSetWithIndex(0);
            views
                .table
                .selectRowIndexes_byExtendingSelection(&first, false);
            views.table.scrollRowToVisible(0);
        }
        self.refresh_button();
        if !self.ivars().busy.get() && !self.ivars().entries.borrow().is_empty() {
            self.show_status(&(text().autoeq_count)(count), false);
        }
    }

    fn add_selected(&self) {
        let row = self.views().table.selectedRow();
        let index = self.ivars().found.borrow().get(row as usize).copied();
        let Some(index) = index.filter(|_| !self.ivars().busy.get()) else {
            return;
        };
        let entry = self.ivars().entries.borrow()[index].clone();
        self.start(
            text().autoeq_downloading,
            move || (entry.preset_name(), autoeq::fetch_profile(&entry)),
            |this, (name, profile)| match profile
                .and_then(|profile| (this.ivars().handler)(&name, &profile))
            {
                Ok(name) => this.show_status(&(text().autoeq_added)(&name), false),
                Err(error) => this.show_status(&error, true),
            },
        );
    }

    /// Ejecuta `work` en otro hilo y entrega el resultado en el principal.
    fn start<T: Send + 'static>(
        &self,
        status: &str,
        work: impl FnOnce() -> T + Send + 'static,
        done: fn(&Self, T),
    ) {
        self.ivars().busy.set(true);
        self.show_status(status, false);
        self.refresh_button();
        let this = MainThreadBound::new(self.retain(), self.mtm());
        thread::spawn(move || {
            let result = work();
            DispatchQueue::main().exec_async(move || {
                let mtm = MainThreadMarker::new().expect("es la cola principal");
                let this = this.get(mtm);
                this.ivars().busy.set(false);
                done(this, result);
                this.refresh_button();
            });
        });
    }

    fn refresh_button(&self) {
        let views = self.views();
        let ready = views.table.selectedRow() >= 0 && !self.ivars().busy.get();
        views.add.setEnabled(ready);
    }

    fn show_status(&self, message: &str, is_error: bool) {
        let color = if is_error {
            NSColor::systemRedColor()
        } else {
            NSColor::secondaryLabelColor()
        };
        let status = &self.views().status;
        status.setStringValue(&ns(message));
        status.setToolTip(Some(&ns(message)));
        status.setTextColor(Some(&color));
    }
}
